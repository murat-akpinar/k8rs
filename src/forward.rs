use std::error::Error;
use std::io::Result;
use std::sync::Arc;
use std::time::Duration;

use kube::api::Portforwarder;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy, split};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, watch};
use tokio::task::{JoinError, JoinSet};
use tokio::time::sleep;

use crate::k8s::{ContextId, Mark, bounded_message};
use crate::ops::{Op, Ops, no_line};

const BUFFER: usize = 16 * 1024;
// A client that closed its side may still read, or be gone: only a write to it would tell. So the
// pod may go on until it was quiet for this long.
const LINGER: Duration = Duration::from_secs(10);
// Without it a computer that is out of file handles would keep the accept loop spinning.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);
// containerd and CRI-O: "failed to connect to localhost:80 inside namespace …: connection refused".
const NOBODY_LISTENS: &str = "connection refused";

// kube closes a connection once more after the pod closed it, which fails: that is a normal end.
const CLOSED: &str = "Sending after closing is not allowed";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    Stopped,
    PodGone,
    ContextLeft,
    // k8rs itself goes.
    Quit,
}

impl End {
    fn mark(self) -> Mark {
        match self {
            Self::PodGone => Mark::Error,
            Self::Stopped | Self::ContextLeft | Self::Quit => Mark::Ok,
        }
    }

    fn text(self, op: &Op) -> String {
        let name = op.object().label();
        let why = match self {
            Self::Stopped => "",
            Self::PodGone => ": the pod is gone",
            Self::ContextLeft => ": the context was left",
            Self::Quit => ": k8rs ended",
        };
        format!("The forward to {name} is closed{why}.")
    }
}

// Why one connection did not reach the pod.
#[derive(Debug, PartialEq)]
pub enum Trouble {
    PodGone,
    Failed(String),
}

// The connection to the pod goes with it: kube's own task would outlive a drop.
pub struct Tunnel(Option<Portforwarder>);

impl Tunnel {
    pub fn new(made: Portforwarder) -> Self {
        Self(Some(made))
    }

    // Why it broke, if it was over before this ended it.
    async fn end(mut self) -> Option<String> {
        let made = self.0.take()?;
        made.abort();
        let err = made.join().await.err()?;
        let aborted = err.source().is_some_and(|why| why.is::<JoinError>());
        let why = err.to_string();
        (!aborted && !why.contains(CLOSED)).then_some(why)
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        if let Some(made) = &self.0 {
            made.abort();
        }
    }
}

// --- START FEATURE: port-forward ---
// A port of 127.0.0.1 only, never of another address: whoever reaches it reaches the pod. Each
// connection checks the pod's uid, so a new pod with the same name gets nothing of a client.
pub struct Forward {
    ops: Arc<Ops>,
    op: Op,
    listener: TcpListener,
}

impl Forward {
    pub fn new(ops: Arc<Ops>, op: Op, listener: TcpListener) -> Self {
        Self { ops, op, listener }
    }

    // As the kubeconfig names it, not cleaned.
    pub fn context(&self) -> &ContextId {
        self.ops.context()
    }

    // Until `stop` has an end or the pod is gone. The port is closed before the audit log gets its
    // line. What `tell` gets is why a connection failed; the forward goes on.
    pub async fn run(
        self,
        mut stop: watch::Receiver<Option<End>>,
        tell: impl Fn(String),
    ) -> (Mark, String) {
        let Self { ops, op, listener } = self;
        let mut open = JoinSet::new();
        let end = loop {
            // In this order: once it is over no client that waits is taken.
            tokio::select! {
                biased;
                end = asked(&mut stop) => break end,
                Some(done) = open.join_next() => match done {
                    Ok(Err(Trouble::PodGone)) => break End::PodGone,
                    Ok(Err(Trouble::Failed(why))) => tell(why),
                    Ok(Ok(())) | Err(_) => {}
                },
                client = listener.accept() => match client {
                    Ok((client, _)) => {
                        open.spawn(carry(ops.clone(), op.clone(), client));
                    }
                    Err(_) => sleep(ACCEPT_PAUSE).await,
                },
            }
        };
        drop((listener, open));
        let text = end.text(&op);
        match ops.ended(&op, &text) {
            Ok(()) => (end.mark(), text),
            Err(err) => (Mark::Warn, format!("{text} {}", no_line(&err))),
        }
    }
}

async fn asked(stop: &mut watch::Receiver<Option<End>>) -> End {
    let end = stop.wait_for(Option::is_some).await;
    end.ok().and_then(|end| *end).unwrap_or(End::Quit)
}

// One connection of a client, over a connection to the pod of its own.
async fn carry(ops: Arc<Ops>, op: Op, client: TcpStream) -> std::result::Result<(), Trouble> {
    let Op::PortForward { remote, .. } = op else {
        return Ok(());
    };
    let mut tunnel = ops.tunnel(&op).await?;
    let Some(made) = &mut tunnel.0 else {
        return Ok(());
    };
    let (Some(pod), Some(error)) = (made.take_stream(remote), made.take_error(remote)) else {
        return Ok(());
    };
    let relayed = relay(client, pod, LINGER);
    tokio::pin!(error, relayed);
    let first = tokio::select! {
        biased;
        said = &mut error => Some(said),
        _ = &mut relayed => None,
    };
    let said = match first {
        // The answer may be ahead of it and not with the client yet: the connection ends after that.
        Some(Some(why)) => {
            drop(tunnel);
            let _ = relayed.await;
            Some(why)
        }
        // The connection broke: the client still gets what came before.
        Some(None) => {
            let _ = relayed.await;
            tunnel.end().await
        }
        // Closed by one side, or it broke just now.
        None => {
            let broke = tunnel.end().await;
            // It ended with the task, so this does not wait.
            error.await.or(broke)
        }
    };
    said.map_or(Ok(()), |why| {
        Err(Trouble::Failed(reason(&op, remote, &why)))
    })
}

fn reason(op: &Op, remote: u16, why: &str) -> String {
    let name = op.object().label();
    match why.contains(NOBODY_LISTENS) {
        true => format!("Nothing in {name} answers on port {remote}."),
        false => format!(
            "A connection to {name} failed: {}",
            bounded_message(Some(why))
        ),
    }
}

// Not `copy_bidirectional`: kube ends the whole connection once the client's side is closed, and
// the rest of the pod's answer would be lost.
async fn relay(
    mut client: impl AsyncRead + AsyncWrite + Unpin,
    pod: impl AsyncRead + AsyncWrite,
    linger: Duration,
) -> Result<()> {
    let (mut from_client, mut to_client) = split(&mut client);
    let (mut from_pod, mut to_pod) = split(pod);
    let (closed, gone) = watch::channel(false);
    let quiet = Notify::new();
    let up = async {
        let _ = copy(&mut from_client, &mut to_pod).await;
        closed.send_replace(true);
        quiet.notified().await;
        // kube first sends what it still holds, and then ends the pod's side too.
        let _ = to_pod.shutdown().await;
        std::future::pending().await
    };
    let down = async {
        let mut buffer = vec![0; BUFFER];
        let mut waiting = true;
        loop {
            let mut gone = gone.clone();
            let lingered = async {
                let _ = gone.wait_for(|gone| *gone).await;
                sleep(linger).await;
            };
            let read = tokio::select! {
                read = from_pod.read(&mut buffer) => read?,
                () = lingered, if waiting => {
                    waiting = false;
                    quiet.notify_one();
                    continue;
                }
            };
            if read == 0 {
                return to_client.shutdown().await;
            }
            to_client.write_all(&buffer[..read]).await?;
        }
    };
    tokio::select! {
        done = down => done,
        () = up => Ok(()),
    }
}
// --- END FEATURE: port-forward ---

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::audit::AuditLog;
    use crate::evict::Halt;
    use crate::k8s::watch_config;
    use crate::ops::tests::{clean, ops, outcomes, scratch};
    use crate::shell::tests::{accept, frame, say};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Ipv4Addr, TcpListener as Listener, TcpStream as Client, UdpSocket};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Instant;
    use tokio::net::TcpSocket;
    use tokio::runtime::Runtime;
    use tokio::task::JoinHandle;

    const REMOTE: u16 = 80;
    // What the client of any other call would wait for an answer.
    const QUIET: Duration = Duration::from_millis(200);
    const LONG: usize = 60_000;
    const REFUSED: &str = "failed to connect to localhost:80 inside namespace \"x\", IPv4: dial tcp4 127.0.0.1:80: connect: connection refused";

    #[derive(Clone, Copy, PartialEq)]
    enum Pod {
        // Says back what it gets.
        Echo,
        NobodyListens,
        // Another pod has its name from this read on.
        NewAfter(usize),
        // As `NewAfter`, from this connection on: it is already one to the new pod.
        NewAtConnection(usize),
        Denied,
        // The connection breaks after the first answer.
        Breaks,
        // Closes as it should after the first answer.
        Closes,
        // Its error comes right behind a long answer.
        Resets,
    }

    fn answer(mut stream: &Client, code: u16, body: &str) {
        let _ = write!(
            stream,
            "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
    }

    // `seen` counts the reads and the connections.
    fn serve(mut stream: Client, does: Pod, seen: &[AtomicUsize; 2]) {
        let [reads, connections] = seen;
        let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
        let head: Vec<String> = lines
            .by_ref()
            .map_while(std::io::Result::ok)
            .take_while(|line| !line.is_empty())
            .collect();
        let key = head.iter().find_map(|line| {
            let (name, value) = line.split_once(": ")?;
            name.eq_ignore_ascii_case("sec-websocket-key")
                .then_some(value)
        });
        let Some(key) = key else {
            let read = reads.fetch_add(1, Ordering::SeqCst);
            let uid = match does {
                Pod::NewAfter(n) if read >= n => "u-2",
                Pod::NewAtConnection(n) if connections.load(Ordering::SeqCst) >= n => "u-2",
                _ => "u",
            };
            let body = format!(r#"{{"metadata":{{"name":"web-1","uid":"{uid}"}}}}"#);
            return answer(&stream, 200, &body);
        };
        connections.fetch_add(1, Ordering::SeqCst);
        assert!(head[0].contains("/namespaces/lab/pods/web-1/portforward?"));
        assert!(head[0].contains("ports=80"), "{}", head[0]);
        if does == Pod::Denied {
            let no = r#"{"kind":"Status","status":"Failure","reason":"Forbidden","message":"pods \"web-1\" is forbidden: User \"u\" cannot create resource \"pods/portforward\" in API group \"\" in the namespace \"lab\"","code":403}"#;
            return answer(&stream, 403, no);
        }
        let _ = write!(
            stream,
            "HTTP/1.1 101 X\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {}\r\nsec-websocket-protocol: v4.channel.k8s.io\r\n\r\n",
            accept(key)
        );
        for channel in [0, 1] {
            say(&mut stream, channel, &REMOTE.to_le_bytes());
        }
        if does == Pod::NobodyListens {
            let _ = stream.write_all(&long_frame(1, REFUSED.as_bytes()));
        }
        talk(&mut stream, does);
    }

    fn talk(stream: &mut Client, does: Pod) {
        while let Some(data) = frame(stream) {
            if let Some((0, sent)) = data.split_first() {
                if does == Pod::Resets {
                    let reset = long_frame(1, b"read: connection reset by peer");
                    let all = [long_frame(0, &[b'x'; LONG]), reset].concat();
                    let _ = stream.write_all(&all);
                    continue;
                }
                say(stream, 0, sent);
                if does == Pod::Closes {
                    let _ = stream.write_all(&[0x88, 0]);
                }
                if does == Pod::Breaks {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    return;
                }
            }
        }
    }

    fn long_frame(channel: u8, text: &[u8]) -> Vec<u8> {
        let length = u16::try_from(text.len() + 1).unwrap().to_be_bytes();
        [&[0x82, 126], &length[..], &[channel], text].concat()
    }

    fn api(does: Pod) -> String {
        let listener = Listener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let seen = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
            for stream in listener.incoming() {
                let (stream, seen) = (stream.unwrap(), seen.clone());
                std::thread::spawn(move || serve(stream, does, &seen));
            }
        });
        url
    }

    // The system gives no port of this range to a socket that asks for any. The UDP socket stays
    // until the process ends and keeps the same port from every other test, also of another run.
    pub fn free_port() -> u16 {
        let free = |port: &u16| {
            let Ok(held) = UdpSocket::bind(("127.0.0.1", *port)) else {
                return false;
            };
            std::mem::forget(held);
            is_free(*port)
        };
        (20_000..30_000).find(free).expect("no free port")
    }

    // It never listens there itself: a copy of that listener (see `comes_free`) would take the port.
    pub fn is_free(port: u16) -> bool {
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_reuseaddr(true).unwrap();
        socket.bind((Ipv4Addr::LOCALHOST, port).into()).is_ok()
    }

    // A program that another test starts holds a copy of every open listener until its `exec`, so
    // a port that was closed may be taken for a moment more.
    pub fn comes_free(port: u16) -> bool {
        let end = Instant::now() + Duration::from_secs(1);
        while !is_free(port) {
            if Instant::now() > end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    #[test]
    fn a_port_that_stays_open_does_not_come_free() {
        let held = Listener::bind("127.0.0.1:0").unwrap();
        assert!(!comes_free(held.local_addr().unwrap().port()));
    }

    fn to_web(local: u16) -> Op {
        Op::PortForward {
            namespace: "lab".into(),
            pod: "web-1".into(),
            uid: "u".into(),
            remote: REMOTE,
            local,
        }
    }

    struct Try {
        runtime: Runtime,
        log: PathBuf,
        local: u16,
        stop: watch::Sender<Option<End>>,
        said: mpsc::Receiver<String>,
        run: JoinHandle<(Mark, String)>,
    }

    fn open(name: &str, does: Pod) -> Try {
        let runtime = Runtime::new().unwrap();
        let (log, local, url) = (scratch(name), free_port(), api(does));
        let client = {
            let _guard = runtime.enter();
            let mut config = kube::Config::new(url.parse().unwrap());
            config.read_timeout = Some(QUIET);
            kube::Client::try_from(watch_config(&config)).unwrap()
        };
        let ops = Ops::new("kind".into(), client, AuditLog::new(Some(log.clone())));
        let opened = runtime
            .block_on(Arc::new(ops).open_forward(&to_web(local), &watch::channel(Halt::Go).1));
        let Some(Ok(forward)) = opened.unwrap() else {
            panic!("no forward");
        };
        let (stop, stopped) = watch::channel(None);
        let (tx, said) = mpsc::channel();
        let run = runtime.spawn(forward.run(stopped, move |why| {
            let _ = tx.send(why);
        }));
        Try {
            runtime,
            log,
            local,
            stop,
            said,
            run,
        }
    }

    fn client(local: u16) -> Client {
        let client = Client::connect(("127.0.0.1", local)).unwrap();
        let limit = Some(Duration::from_secs(5));
        client.set_read_timeout(limit).unwrap();
        client
    }

    fn says_back(client: &mut Client, text: &[u8]) {
        client.write_all(text).unwrap();
        let mut back = vec![0; text.len()];
        client.read_exact(&mut back).unwrap();
        assert_eq!(back, text);
    }

    // Its context was left while it opened, and its port took clients from the start.
    #[test]
    fn a_forward_that_is_over_from_the_start_asks_nothing_for_a_waiting_client() {
        let runtime = Runtime::new().unwrap();
        let server = Listener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let ops = Arc::new(ops(&runtime, &url, AuditLog::new(None)));
        for _ in 0..20 {
            let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
            let at = listener.local_addr().unwrap();
            let _waiting: Vec<_> = (0..20).map(|_| Client::connect(at).unwrap()).collect();
            let stopped = watch::channel(Some(End::ContextLeft)).1;
            let forward = Forward::new(ops.clone(), to_web(at.port()), listener);
            runtime.block_on(forward.run(stopped, |_| {}));
        }
        std::thread::sleep(QUIET);
        assert!(server.accept().is_err(), "the cluster was asked");
    }

    #[test]
    fn connections_reach_the_pod_until_it_is_stopped_and_then_nothing_listens() {
        let t = open("forward", Pod::Echo);
        let (mut one, mut two) = (client(t.local), client(t.local));
        says_back(&mut one, b"first");
        says_back(&mut two, b"second");
        says_back(&mut one, b"again");
        drop(two);
        let silent = t.said.recv_timeout(Duration::from_millis(100));
        assert!(silent.is_err(), "the client left by itself: {silent:?}");
        t.stop.send_replace(Some(End::Stopped));
        let (mark, text) = t.runtime.block_on(t.run).unwrap();
        let ended = "The forward to lab/web-1 is closed.";
        assert_eq!((mark, text.as_str()), (Mark::Ok, ended));
        assert!(comes_free(t.local));
        assert!(!matches!(one.read(&mut [0; 9]), Ok(n) if n > 0), "cut off");
        assert_eq!(outcomes(&t.log), ["sending", ended]);
        clean(&t.log);
    }

    #[test]
    fn a_connection_that_is_only_quiet_is_not_cut() {
        let t = open("quiet", Pod::Echo);
        let mut client = client(t.local);
        says_back(&mut client, b"before");
        std::thread::sleep(3 * QUIET);
        says_back(&mut client, b"after");
        clean(&t.log);
    }

    #[test]
    fn a_connection_that_breaks_ends_for_the_client_too_and_says_why() {
        let runtime = Runtime::new().unwrap();
        let log = scratch("breaks");
        let ops = Arc::new(ops(&runtime, &api(Pod::Breaks), AuditLog::new(Some(log))));
        let listener = Listener::bind("127.0.0.1:0").unwrap();
        let mut near = client(listener.local_addr().unwrap().port());
        let (far, _) = listener.accept().unwrap();
        far.set_nonblocking(true).unwrap();
        let done = runtime.spawn(async move {
            let far = TcpStream::from_std(far).unwrap();
            carry(ops, to_web(1), far).await
        });
        near.write_all(b"one").unwrap();
        // kube may lose what came right before the break.
        let _ = near.read_to_end(&mut Vec::new()).unwrap();
        let Err(Trouble::Failed(why)) = runtime.block_on(done).unwrap() else {
            panic!("it is not said");
        };
        let lead = "A connection to lab/web-1 failed: failed to receive a WebSocket message: ";
        assert!(why.starts_with(lead), "{why}");
    }

    #[test]
    fn a_failed_connection_hides_the_password_of_an_address() {
        assert_eq!(
            reason(
                &to_web(1),
                80,
                "no route to https://a:made-up@nas.example/x"
            ),
            "A connection to lab/web-1 failed: no route to https://…@nas.example/x"
        );
    }

    #[test]
    fn a_connection_that_the_pod_closes_is_no_failure() {
        let t = open("closes", Pod::Closes);
        for _ in 0..50 {
            let mut client = client(t.local);
            client.write_all(b"ask").unwrap();
            let mut all = Vec::new();
            client.read_to_end(&mut all).unwrap();
            assert_eq!(all, b"ask");
        }
        let said = t.said.recv_timeout(Duration::from_millis(100));
        assert!(said.is_err(), "{said:?}");
        clean(&t.log);
    }

    #[test]
    fn an_answer_is_whole_also_when_an_error_comes_right_behind_it() {
        let t = open("resets", Pod::Resets);
        for _ in 0..20 {
            let mut client = client(t.local);
            client.write_all(b"ask").unwrap();
            let mut all = Vec::new();
            let _ = client.read_to_end(&mut all);
            assert_eq!(all.len(), LONG);
            let said = t.said.recv_timeout(Duration::from_secs(5)).unwrap();
            let why = "A connection to lab/web-1 failed: read: connection reset by peer";
            assert_eq!(said, why);
        }
        clean(&t.log);
    }

    #[test]
    fn it_listens_on_the_loopback_address_only() {
        let t = open("loopback", Pod::Echo);
        let elsewhere = Client::connect(("127.0.0.2", t.local));
        assert!(elsewhere.is_err(), "0.0.0.0 would answer there too");
        t.stop.send_replace(Some(End::Quit));
        let (_, text) = t.runtime.block_on(t.run).unwrap();
        assert_eq!(text, "The forward to lab/web-1 is closed: k8rs ended.");
        clean(&t.log);
    }

    #[test]
    fn a_port_nobody_listens_on_in_the_pod_is_said_and_the_forward_goes_on() {
        let t = open("nobody", Pod::NobodyListens);
        for _ in 0..2 {
            let mut client = client(t.local);
            assert_eq!(client.read(&mut [0; 9]).unwrap_or(0), 0);
            let said = t.said.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(said, "Nothing in lab/web-1 answers on port 80.");
        }
        assert!(!t.run.is_finished());
        clean(&t.log);
    }

    #[test]
    fn a_new_pod_with_the_same_name_gets_nothing() {
        // One read is for opening it, one for the first connection.
        let t = open("anew", Pod::NewAfter(2));
        says_back(&mut client(t.local), b"old");
        let mut late = client(t.local);
        let _ = late.write_all(b"new");
        assert_eq!(late.read(&mut [0; 9]).unwrap_or(0), 0);
        let (mark, text) = t.runtime.block_on(t.run).unwrap();
        let gone = "The forward to lab/web-1 is closed: the pod is gone.";
        assert_eq!((mark, text.as_str()), (Mark::Error, gone));
        clean(&t.log);
    }

    #[test]
    fn a_pod_made_again_while_a_connection_is_made_gets_nothing_from_the_client() {
        // The first connection is the try when it opens.
        let t = open("race", Pod::NewAtConnection(2));
        let mut client = client(t.local);
        let _ = client.write_all(b"secret");
        assert_eq!(client.read(&mut [0; 9]).unwrap_or(0), 0, "it said it back");
        let (mark, _) = t.runtime.block_on(t.run).unwrap();
        assert_eq!(mark, Mark::Error);
        clean(&t.log);
    }

    // What `open_forward` said, and the audit lines.
    fn refused(name: &str, does: Pod, local: u16) -> (String, Vec<String>) {
        let runtime = Runtime::new().unwrap();
        let log = scratch(name);
        let ops = ops(&runtime, &api(does), AuditLog::new(Some(log.clone())));
        let opened = runtime
            .block_on(Arc::new(ops).open_forward(&to_web(local), &watch::channel(Halt::Go).1));
        let Some(Err(outcome)) = opened.unwrap() else {
            panic!("it opened");
        };
        let lines = outcomes(&log);
        clean(&log);
        (outcome.message, lines)
    }

    #[test]
    fn what_stands_in_the_way_is_said_before_anything_opens() {
        let taken = Listener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        let (said, lines) = refused("taken", Pod::Echo, port);
        let text = format!("Port {port} is already in use on this computer. Type another one.");
        assert_eq!(said, text);
        assert_eq!(lines, ["sending".to_owned(), format!("refused: {text}")]);

        let local = free_port();
        let (said, lines) = refused("denied", Pod::Denied, local);
        let text = "Not allowed: your user needs create on pods/portforward.";
        assert_eq!(said, text);
        assert_eq!(lines, ["sending", text]);
        assert!(comes_free(local), "closed");

        let (said, _) = refused("anew-open", Pod::NewAfter(0), local);
        let anew = "lab/web-1 was deleted and made again";
        assert!(said.starts_with(anew), "{said}");
    }

    #[test]
    fn a_forward_whose_pod_was_made_again_while_it_opened_does_not_open() {
        let local = free_port();
        let (said, lines) = refused("race-open", Pod::NewAtConnection(1), local);
        let anew = "lab/web-1 was deleted and made again since you chose it. \
            Close this and choose it again.";
        assert_eq!(said, anew);
        assert_eq!(lines, ["sending".to_owned(), format!("refused: {anew}")]);
        assert!(comes_free(local), "closed");
    }

    #[test]
    fn the_answer_goes_on_after_the_client_closed_its_side() {
        let runtime = Runtime::new().unwrap();
        runtime.block_on(async {
            let (mut client, near) = tokio::io::duplex(64);
            let (mut pod, far) = tokio::io::duplex(64);
            let run = tokio::spawn(relay(near, far, Duration::from_millis(300)));
            client.write_all(b"ask").await.unwrap();
            client.shutdown().await.unwrap();
            let mut asked = [0; 3];
            pod.read_exact(&mut asked).await.unwrap();
            for _ in 0..4 {
                // Longer than the limit together, and never quiet for that long.
                sleep(Duration::from_millis(150)).await;
                pod.write_all(b"part").await.unwrap();
            }
            let mut all = String::new();
            // Then the pod's side is ended, and kube closes the connection.
            assert_eq!(pod.read(&mut [0; 9]).await.unwrap(), 0);
            drop(pod);
            client.read_to_string(&mut all).await.unwrap();
            assert_eq!((&asked, all.as_str()), (b"ask", "partpartpartpart"));
            assert!(run.await.unwrap().is_ok());
        });
    }

    #[test]
    fn an_upload_that_is_still_on_its_way_is_not_cut_when_the_client_is_done() {
        let runtime = Runtime::new().unwrap();
        runtime.block_on(async {
            let (mut client, near) = tokio::io::duplex(64);
            let (mut pod, far) = tokio::io::duplex(64);
            let run = tokio::spawn(relay(near, far, Duration::from_millis(50)));
            client.write_all(b"the end").await.unwrap();
            client.shutdown().await.unwrap();
            sleep(Duration::from_millis(300)).await;
            assert!(!run.is_finished(), "nobody took it yet");
            let mut all = String::new();
            pod.read_to_string(&mut all).await.unwrap();
            assert_eq!(all, "the end");
            drop(pod);
            assert!(run.await.unwrap().is_ok());
        });
    }

    #[test]
    fn a_forward_shows_its_kubectl_command_once_both_ports_are_known() {
        let shown = to_web(8080).kubectl().to_string();
        assert_eq!(shown, "kubectl port-forward pod/web-1 8080:80 -n lab");
        let shown = to_web(0).kubectl().to_string();
        assert_eq!(shown, "kubectl port-forward pod/web-1 -n lab");
    }
}
