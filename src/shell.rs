use std::fs::File;
use std::io::Result;
use std::sync::Arc;
use std::time::Duration;

use futures::SinkExt;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Status;
use kube::api::{AttachedProcess, TerminalSize};
use ratatui::crossterm::terminal::size;
use tokio::io::{
    AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, SimplexStream, WriteHalf,
};
use tokio::net::unix::pipe::Receiver;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::watch;

use crate::k8s::{ContextId, Mark, bounded, bounded_message};
use crate::ops::{Op, Ops, no_line};

const BUFFER: usize = 8 * 1024;
// The server says how it ended right before it closes the output.
const STATUS_WAIT: Duration = Duration::from_secs(1);
// Ctrl+U, because half a command keeps the Ctrl+D after it from ending the shell.
const END_OF_INPUT: &[u8] = b"\x15\x04";
const NON_ZERO: &str = "NonZeroExitCode";
const EXIT_CODE: &str = "ExitCode";
// 128 + SIGKILL: what the shell of a pod that is deleted gets, because it ignores SIGTERM.
const KILLED: &str = "137";
// runc: `exec: "sh": executable file not found`, crun: "executable file `sh` not found". Not "no such
// file", which is said of a missing working directory too.
const NO_PROGRAM: [&str; 2] = ["executable file", "not found"];

#[derive(Clone, Debug, PartialEq)]
pub enum End {
    Exited,
    CutOff,
    NoProgram,
    Failed(String),
    // k8rs itself has to go.
    Stopped,
    HalfKey,
    NotOpened,
    // The pod is not the chosen one, or cannot be read.
    Refused(String),
    // Also by a new login in the same context.
    ContextLeft,
    // Dropped while it ran, which only a panic does.
    Crashed,
}

impl End {
    // No status: the connection went before the server could say one.
    pub fn of(status: Option<&Status>) -> Self {
        let Some(status) = status else {
            return Self::CutOff;
        };
        if status.status.as_deref() == Some("Success") {
            return Self::Exited;
        }
        if status.reason.as_deref() == Some(NON_ZERO) {
            let mut causes = status
                .details
                .iter()
                .flat_map(|d| d.causes.iter().flatten());
            let code = causes.find(|c| c.reason.as_deref() == Some(EXIT_CODE));
            let killed = code.is_some_and(|c| c.message.as_deref() == Some(KILLED));
            return if killed { Self::CutOff } else { Self::Exited };
        }
        let message = status.message.as_deref().unwrap_or_default();
        if NO_PROGRAM.iter().all(|text| message.contains(text)) {
            return Self::NoProgram;
        }
        Self::Failed(bounded_message(Some(message)))
    }

    fn mark(&self) -> Mark {
        match self {
            Self::Exited | Self::Stopped => Mark::Ok,
            Self::CutOff | Self::HalfKey | Self::NotOpened | Self::ContextLeft => Mark::Warn,
            Self::NoProgram | Self::Failed(_) | Self::Refused(_) | Self::Crashed => Mark::Error,
        }
    }

    fn text(&self, op: &Op) -> String {
        let name = op.object().label();
        let container = container_of(op);
        let program = match op {
            Op::Exec { command, .. } => command.first().map_or("", |c| c),
            _ => "",
        };
        match self {
            Self::Exited => format!("The shell in {name} ended."),
            Self::CutOff => {
                format!("The shell in {name} was cut off: the pod is gone or the connection broke.")
            }
            Self::NoProgram => {
                format!("The container {container} has no {program}, so no shell can open in it.")
            }
            Self::Failed(why) => format!("The shell in {name} failed: {why}"),
            Self::Stopped => format!("The shell in {name} ended with k8rs."),
            Self::HalfKey => "The shell did not open: a key was half read. Press e again.".into(),
            Self::NotOpened => "The shell did not open.".into(),
            Self::Refused(why) => format!("The shell did not open. {why}"),
            Self::ContextLeft => {
                format!("The shell in {name} did not open: its connection was left meanwhile.")
            }
            Self::Crashed => format!("The shell in {name} was cut off: k8rs failed."),
        }
    }
}

// --- START FEATURE: pod-shell ---
// A shell in a container, with the terminal in its hands. The audit log gets a line for its end on
// every path, also when it is dropped unopened, and never what was typed.
pub struct Shell {
    ops: Arc<Ops>,
    pub op: Op,
    process: AttachedProcess,
    input: Option<WriteHalf<SimplexStream>>,
    output: Option<ReadHalf<SimplexStream>>,
    ran: bool,
    told: bool,
    // Until its status says that it ended.
    left: bool,
}

pub struct Over {
    pub mark: Mark,
    pub text: String,
    // Why the audit log took no line; the mark is a warning for other ends too.
    pub lost: Option<String>,
    // Where a sh may still be, for the terminal when k8rs is left.
    pub left: Option<String>,
}

impl Shell {
    pub fn new(ops: Arc<Ops>, op: Op, mut process: AttachedProcess) -> Self {
        Self {
            ops,
            op,
            input: process.stdin(),
            output: process.stdout(),
            process,
            ran: false,
            told: false,
            left: true,
        }
    }

    // As the kubeconfig names it, not cleaned.
    pub fn context(&self) -> &ContextId {
        self.ops.context()
    }

    // Until it ends, the terminal is gone, or `stop` turns true. The terminal is in raw mode.
    pub async fn run(
        &mut self,
        keys: File,
        screen: impl AsyncWrite + Unpin,
        mut stop: watch::Receiver<bool>,
    ) -> End {
        self.ran = true;
        let (Some(input), Some(output)) = (&mut self.input, &mut self.output) else {
            return End::CutOff;
        };
        let p = &mut self.process;
        let (Some(sizes), Some(status)) = (p.terminal_size(), p.take_status()) else {
            return End::CutOff;
        };
        let Ok(keys) = waiting(keys) else {
            self.close(status).await;
            return End::NotOpened;
        };
        let wrote = tokio::select! {
            // An error is of our own screen.
            shown = copy(output, screen) => shown.ok(),
            _ = copy(keys, input) => None,
            _ = stop.wait_for(|stop| *stop) => None,
            () = tell_sizes(sizes) => None,
        };
        let Some(wrote) = wrote else {
            self.close(status).await;
            return End::Stopped;
        };
        let status = tokio::time::timeout(STATUS_WAIT, status).await;
        let status = status.ok().flatten();
        let end = End::of(status.as_ref());
        // A program that could not start wrote nothing, not even a prompt.
        self.left = status.is_none() || (wrote && matches!(end, End::Failed(_)));
        match end {
            // Killed: with the pod, or only the last command in it was.
            End::CutOff if status.is_some() && !self.ops.is_leaving(&self.op).await => End::Exited,
            end => end,
        }
    }

    // A shell whose connection only goes away stays in the container, also with its input closed.
    // This ends one that waits for a command; a program in it goes on, as with kubectl.
    // Only its status tells that it ended: the output is over when the connection breaks too.
    async fn close(&mut self, status: impl Future<Output = Option<Status>>) {
        let (Some(input), Some(output)) = (&mut self.input, &mut self.output) else {
            return;
        };
        let leave = async {
            // One that ended before takes no input, but has a status.
            let _ = input.write_all(END_OF_INPUT).await;
            let _ = copy(output, tokio::io::sink()).await;
            status.await
        };
        let ended = tokio::time::timeout(STATUS_WAIT, leave).await;
        // The server also has a status for its own trouble with the node.
        self.left = match ended.ok().flatten() {
            Some(status) => matches!(End::of(Some(&status)), End::Failed(_)),
            None => true,
        };
    }

    // Connected, but it never gets the terminal.
    pub async fn give_up(mut self, end: &End) -> Over {
        if let Some(status) = self.process.take_status() {
            self.close(status).await;
        }
        self.end(end)
    }

    // The line in the audit log, and what the user reads.
    pub fn end(mut self, end: &End) -> Over {
        self.told = true;
        let text = said(&self.op, end, self.left);
        let left = self.left.then(|| left_in(&self.op));
        let mark = if self.left { Mark::Warn } else { end.mark() };
        match self.ops.ended(&self.op, &text) {
            Ok(()) => Over {
                mark,
                text,
                lost: None,
                left,
            },
            Err(err) => Over {
                mark: Mark::Warn,
                text: format!("{text} {}", no_line(&err)),
                lost: Some(bounded(&format!("{err:#}"))),
                left,
            },
        }
    }
}

fn container_of(op: &Op) -> String {
    match op {
        Op::Exec { container, .. } => bounded(container),
        _ => String::new(),
    }
}

// For the terminal, when k8rs is left.
pub fn left_in(op: &Op) -> String {
    let (container, name) = (container_of(op), op.object().label());
    format!("a sh may be left in the container {container} of {name}")
}

// That a sh may be left comes first, because one row of the status may cut the rest off.
fn said(op: &Op, end: &End, left: bool) -> String {
    let text = end.text(op);
    if left {
        let container = container_of(op);
        return format!("A sh may be left in the container {container}. {text}");
    }
    text
}

// What the user reads of a shell whose end panicked, so nothing is known of its sh.
pub fn crashed(op: &Op) -> (Mark, String) {
    (Mark::Warn, said(op, &End::Crashed, true))
}

impl Drop for Shell {
    fn drop(&mut self) {
        if !self.told {
            let end = if self.ran {
                End::Crashed
            } else {
                End::NotOpened
            };
            // Nobody is left to tell when the log takes no line.
            let _ = self.ops.ended(&self.op, &said(&self.op, &end, self.left));
        }
    }
}

// A read that is dropped takes no key, unlike one of `tokio::io::stdin` (decision 019).
fn waiting(keys: File) -> Result<Receiver> {
    // It is no pipe, but only has to be a file whose reads do not wait.
    Receiver::from_file_unchecked(keys)
}

// Whether there was anything to copy.
async fn copy(mut from: impl AsyncRead + Unpin, mut to: impl AsyncWrite + Unpin) -> Result<bool> {
    let mut buffer = vec![0; BUFFER];
    let mut any = false;
    loop {
        match from.read(&mut buffer).await? {
            0 => return Ok(any),
            n => to.write_all(&buffer[..n]).await?,
        }
        any = true;
        to.flush().await?;
    }
}

// Ends never: without it the shell only keeps the size it has.
async fn tell_sizes(mut to: futures::channel::mpsc::Sender<TerminalSize>) {
    if let Ok(mut changed) = signal(SignalKind::window_change()) {
        loop {
            if let Ok((width, height)) = size()
                && to.send(TerminalSize { width, height }).await.is_err()
            {
                break;
            }
            if changed.recv().await.is_none() {
                break;
            }
        }
    }
    std::future::pending().await
}
// --- END FEATURE: pod-shell ---

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::audit::AuditLog;
    use crate::evict::Halt;
    use crate::k8s::shell_config;
    use crate::ops::Outcome;
    use crate::ops::tests::{clean, outcomes, scratch};
    use k8s_openapi::serde_json::from_str;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Instant;
    use tokio::runtime::Runtime;

    pub fn op() -> Op {
        Op::Exec {
            namespace: "lab".into(),
            pod: "web-1".into(),
            uid: "u".into(),
            container: "c".into(),
            command: vec!["sh".into()],
        }
    }

    fn exit(code: &str) -> Status {
        let text = format!(
            r#"{{"status":"Failure","reason":"NonZeroExitCode","message":"command terminated with non-zero exit code: exit status {code}","details":{{"causes":[{{"reason":"ExitCode","message":"{code}"}}]}}}}"#
        );
        from_str(&text).unwrap()
    }

    pub const CONNECTS: Duration = Duration::from_millis(400);

    // A pod's end of each WebSocket: it takes an exec, says `$ `, and then does what `Pod` says.
    #[derive(Clone, Copy, PartialEq)]
    pub enum Pod {
        EndsAtCtrlD,
        // Its shell gets SIGKILL, and the pod itself is on its way out or not.
        Killed { leaving: bool },
        Silent,
        // The connection goes at Ctrl+D, without a word about the shell.
        BreaksAtCtrlD,
        // The server loses the node at Ctrl+D, and says so.
        FailsAtCtrlD,
        // The server cannot start the program: no `$ `, only its reason.
        NeverStarts,
        // As `EndsAtCtrlD`, but it takes `CONNECTS` to answer.
        Slow,
        // As `EndsAtCtrlD`, but another pod got its name before the exec reached it.
        MadeAnew,
        // As `EndsAtCtrlD`, but the read after the exec takes `HANGS`.
        ReadHangs,
    }

    const HANGS: Duration = Duration::from_secs(3);

    fn sha1(text: &[u8]) -> [u8; 20] {
        let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
        let mut data = text.to_vec();
        data.push(0x80);
        data.resize(data.len().next_multiple_of(64), 0);
        if data.len() - text.len() < 9 {
            data.resize(data.len() + 64, 0);
        }
        let end = data.len();
        data[end - 8..].copy_from_slice(&(text.len() as u64 * 8).to_be_bytes());
        for block in data.chunks(64) {
            let mut w: Vec<u32> = block
                .chunks(4)
                .map(|b| u32::from_be_bytes(b.try_into().unwrap()))
                .collect();
            for i in 16..80 {
                w.push((w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1));
            }
            let [mut a, mut b, mut c, mut d, mut e] = h;
            for (i, word) in w.iter().enumerate() {
                let (f, k) = match i {
                    0..20 => ((b & c) | (!b & d), 0x5A827999),
                    20..40 => (b ^ c ^ d, 0x6ED9EBA1),
                    40..60 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                    _ => (b ^ c ^ d, 0xCA62C1D6u32),
                };
                let next = [a.rotate_left(5), f, e, k, *word];
                let next = next.into_iter().fold(0, u32::wrapping_add);
                (e, d, c, b, a) = (d, c, b.rotate_left(30), a, next);
            }
            for (to, from) in h.iter_mut().zip([a, b, c, d, e]) {
                *to = to.wrapping_add(from);
            }
        }
        let bytes: Vec<u8> = h.iter().flat_map(|w| w.to_be_bytes()).collect();
        bytes.try_into().unwrap()
    }

    fn base64(bytes: &[u8]) -> String {
        const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let group = |three: &[u8]| {
            let bits = (0..3).fold(0, |all, i| {
                all << 8 | u32::from(*three.get(i).unwrap_or(&0))
            });
            (0..4)
                .map(|i| match i <= three.len() {
                    true => LETTERS[(bits >> (18 - 6 * i) & 63) as usize] as char,
                    false => '=',
                })
                .collect::<String>()
        };
        bytes.chunks(3).map(group).collect()
    }

    // What the server has to say to the key of a handshake.
    pub fn accept(key: &str) -> String {
        base64(&sha1(
            format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
        ))
    }

    // The payload of the next frame of a client, whose frames are masked.
    pub fn frame(from: &mut impl Read) -> Option<Vec<u8>> {
        let mut head = [0; 6];
        from.read_exact(&mut head[..2]).ok()?;
        let len = usize::from(head[1] & 127);
        assert!(len < 126, "the test sends short frames only");
        from.read_exact(&mut head[2..]).ok()?;
        let mut data = vec![0; len];
        from.read_exact(&mut data).ok()?;
        let mask = head[2..].iter().cycle();
        Some(
            data.iter()
                .zip(mask)
                .map(|(byte, mask)| byte ^ mask)
                .collect(),
        )
    }

    pub fn say(to: &mut impl Write, channel: u8, text: &[u8]) {
        let len = u8::try_from(text.len() + 1).unwrap();
        let frame = [&[0x82, len, channel], text].concat();
        let _ = to.write_all(&frame);
    }

    // What was typed into the pod arrives at the receiver.
    pub fn pod(does: Pod) -> (String, mpsc::Receiver<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, typed) = mpsc::channel();
        let taken = Arc::new(AtomicBool::new(false));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, tx) = (stream.unwrap(), tx.clone());
                let taken = taken.clone();
                std::thread::spawn(move || {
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
                        if does == Pod::ReadHangs && taken.load(Ordering::SeqCst) {
                            std::thread::sleep(HANGS);
                        }
                        let body = match does {
                            Pod::Killed { leaving: true } => {
                                r#"{"metadata":{"name":"web-1","uid":"u","deletionTimestamp":"2026-12-28T19:00:00Z"}}"#
                            }
                            Pod::MadeAnew if taken.load(Ordering::SeqCst) => {
                                r#"{"metadata":{"name":"web-1","uid":"u-2"}}"#
                            }
                            _ => r#"{"metadata":{"name":"web-1","uid":"u"}}"#,
                        };
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        return;
                    };
                    let accept = accept(key);
                    taken.store(true, Ordering::SeqCst);
                    if does == Pod::Slow {
                        std::thread::sleep(CONNECTS);
                    }
                    let _ = write!(
                        stream,
                        "HTTP/1.1 101 X\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {accept}\r\nsec-websocket-protocol: v5.channel.k8s.io\r\n\r\n"
                    );
                    if does == Pod::NeverStarts {
                        say(&mut stream, 3, br#"{"status":"Failure","reason":"InternalError","message":"permission denied"}"#);
                        return;
                    }
                    say(&mut stream, 1, b"$ ");
                    if matches!(does, Pod::Killed { .. }) {
                        say(&mut stream, 3, br#"{"status":"Failure","reason":"NonZeroExitCode","details":{"causes":[{"reason":"ExitCode","message":"137"}]}}"#);
                        return;
                    }
                    while let Some(data) = frame(&mut stream) {
                        let Some((0, keys)) = data.split_first() else {
                            continue;
                        };
                        let _ = tx.send(keys.to_vec());
                        if does == Pod::BreaksAtCtrlD && keys.contains(&4) {
                            break;
                        }
                        if does == Pod::FailsAtCtrlD && keys.contains(&4) {
                            say(&mut stream, 3, br#"{"status":"Failure","reason":"InternalError","message":"broken pipe"}"#);
                            break;
                        }
                        if does != Pod::Silent && keys.contains(&4) {
                            say(&mut stream, 3, br#"{"status":"Success"}"#);
                            break;
                        }
                    }
                });
            }
        });
        (url, typed)
    }

    pub struct Try {
        pub runtime: Runtime,
        typed: mpsc::Receiver<Vec<u8>>,
        pub log: PathBuf,
        pub shell: Shell,
    }

    fn open(name: &str, does: Pod) -> Try {
        open_with(name, does, Duration::ZERO)
    }

    // The disk takes `stall` for the line of its end.
    pub fn open_on_slow_disk(name: &str, stall: Duration) -> Try {
        open_with(name, Pod::EndsAtCtrlD, stall)
    }

    // Its pod never says that the shell ended.
    pub fn open_deaf(name: &str) -> Try {
        open_deaf_on_slow_disk(name, Duration::ZERO)
    }

    pub fn open_deaf_on_slow_disk(name: &str, stall: Duration) -> Try {
        open_with(name, Pod::Silent, stall)
    }

    fn open_with(name: &str, does: Pod, stall: Duration) -> Try {
        let (runtime, typed, log, opened) = try_open(name, does, stall, Halt::Go);
        let Ok(shell) = opened else {
            panic!("no shell");
        };
        Try {
            runtime,
            typed,
            log,
            shell,
        }
    }

    type Tried = (
        Runtime,
        mpsc::Receiver<Vec<u8>>,
        PathBuf,
        std::result::Result<Shell, Outcome>,
    );

    fn try_open(name: &str, does: Pod, stall: Duration, halt: Halt) -> Tried {
        let runtime = Runtime::new().unwrap();
        let (url, typed) = pod(does);
        let log = scratch(name);
        let config = kube::Config::new(url.parse().unwrap());
        let config = shell_config(&config, Duration::from_secs(1));
        let client = {
            let _guard = runtime.enter();
            kube::Client::try_from(config).unwrap()
        };
        let audit = AuditLog::new(Some(log.clone()));
        *audit.stalls.lock().unwrap() = [Duration::ZERO, stall].into();
        let ops = Arc::new(Ops::new("kind".into(), client, audit));
        let opened = runtime
            .block_on(ops.open_shell(&op(), &watch::channel(halt).1))
            .unwrap();
        (runtime, typed, log, opened)
    }

    #[test]
    fn a_shell_that_reached_a_pod_made_anew_is_ended_and_never_gets_the_terminal() {
        let (_runtime, typed, log, opened) =
            try_open("anew", Pod::MadeAnew, Duration::ZERO, Halt::Go);
        let Err(outcome) = opened else {
            panic!("a shell opened in another pod");
        };
        let says = "The shell did not open. \
            lab/web-1 was deleted and made again since you chose it. \
            Close this and choose it again.";
        assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
        assert_eq!(outcomes(&log), ["sending", says]);
        let typed: Vec<u8> = typed.try_iter().flatten().collect();
        assert_eq!(typed, END_OF_INPUT);
        clean(&log);
    }

    // Keys as from a terminal; what is written into the other end is typed.
    pub fn keys() -> (UnixStream, File) {
        let (hand, keys) = UnixStream::pair().unwrap();
        keys.set_nonblocking(true).unwrap();
        (hand, File::from(OwnedFd::from(keys)))
    }

    #[test]
    fn a_shell_whose_pod_is_still_read_when_k8rs_is_left_can_be_ended() {
        let began = Instant::now();
        let (runtime, typed, log, opened) =
            try_open("left-read", Pod::ReadHangs, Duration::ZERO, Halt::Quit);
        assert!(began.elapsed() < HANGS, "leaving waits for the read");
        let Ok(shell) = opened else {
            panic!("nobody can end the shell");
        };
        let over = runtime.block_on(shell.give_up(&End::NotOpened));
        assert_eq!(over.text, "The shell did not open.");
        assert_eq!(typed.try_iter().flatten().collect::<Vec<_>>(), END_OF_INPUT);
        clean(&log);
    }

    #[test]
    fn a_shell_gets_every_key_and_ends_with_its_line() {
        let mut t = open("run", Pod::EndsAtCtrlD);
        let (mut hand, keys) = keys();
        let (_halt, stop) = watch::channel(false);
        hand.write_all(b"ls\x04").unwrap();
        let end = t
            .runtime
            .block_on(t.shell.run(keys, tokio::io::sink(), stop));
        assert_eq!(end, End::Exited);
        let typed: Vec<u8> = t.typed.try_iter().flatten().collect();
        assert_eq!(typed, b"ls\x04");
        let Over { mark, text, .. } = t.shell.end(&end);
        assert_eq!(
            (mark, text.as_str()),
            (Mark::Ok, "The shell in lab/web-1 ended.")
        );
        assert_eq!(
            outcomes(&t.log),
            ["sending", "The shell in lab/web-1 ended."]
        );
        clean(&t.log);
    }

    #[test]
    fn a_kill_is_only_a_lost_pod_when_the_pod_goes() {
        for (leaving, wanted) in [(true, End::CutOff), (false, End::Exited)] {
            let mut t = open(&format!("killed-{leaving}"), Pod::Killed { leaving });
            let (_hand, keys) = keys();
            let (_halt, stop) = watch::channel(false);
            let end = t
                .runtime
                .block_on(t.shell.run(keys, tokio::io::sink(), stop));
            assert_eq!(end, wanted, "leaving {leaving}");
            let text = t.shell.end(&end).text;
            assert!(text.starts_with("The shell in lab/web-1 "), "{text}");
            clean(&t.log);
        }
    }

    #[test]
    fn a_shell_that_is_given_up_is_told_to_end() {
        let t = open("give-up", Pod::EndsAtCtrlD);
        let Over { text, .. } = t.runtime.block_on(t.shell.give_up(&End::HalfKey));
        assert!(text.starts_with("The shell did not open: a key was half read."));
        assert_eq!(t.typed.try_iter().flatten().collect::<Vec<_>>(), [21, 4]);
        assert_eq!(outcomes(&t.log).len(), 2);
        clean(&t.log);
    }

    #[test]
    fn a_shell_that_does_not_say_that_it_ended_may_be_left_in_the_container() {
        for (name, does) in [
            ("deaf", Pod::Silent),
            ("breaks", Pod::BreaksAtCtrlD),
            ("fails", Pod::FailsAtCtrlD),
        ] {
            let t = open(&format!("{name}-unopened"), does);
            let over = t.runtime.block_on(t.shell.give_up(&End::NotOpened));
            let says = "A sh may be left in the container c. The shell did not open.";
            assert_eq!(
                (over.mark, over.text.as_str()),
                (Mark::Warn, says),
                "{name}"
            );
            assert_eq!(outcomes(&t.log), ["sending", says], "{name}");
            clean(&t.log);

            let mut t = open(&format!("{name}-stopped"), does);
            let (_hand, keys) = keys();
            let (_halt, stop) = watch::channel(true);
            let end = t
                .runtime
                .block_on(t.shell.run(keys, tokio::io::sink(), stop));
            assert_eq!(end, End::Stopped);
            let over = t.shell.end(&end);
            let says =
                "A sh may be left in the container c. The shell in lab/web-1 ended with k8rs.";
            assert_eq!(
                (over.mark, over.text.as_str()),
                (Mark::Warn, says),
                "{name}"
            );
            assert_eq!(outcomes(&t.log), ["sending", says], "{name}");
            clean(&t.log);
        }
    }

    #[test]
    fn a_shell_whose_connection_breaks_while_it_is_open_may_be_left_in_the_container() {
        let mut t = open("breaks-open", Pod::BreaksAtCtrlD);
        let (mut hand, keys) = keys();
        let (_halt, stop) = watch::channel(false);
        hand.write_all(b"\x04").unwrap();
        let end = t
            .runtime
            .block_on(t.shell.run(keys, tokio::io::sink(), stop));
        assert_eq!(end, End::CutOff);
        let over = t.shell.end(&end);
        let says = "A sh may be left in the container c. The shell in lab/web-1 was cut off: \
            the pod is gone or the connection broke.";
        assert_eq!((over.mark, over.text.as_str()), (Mark::Warn, says));
        assert_eq!(outcomes(&t.log), ["sending", says]);
        clean(&t.log);
    }

    #[test]
    fn a_shell_that_fails_may_be_left_in_the_container_only_when_it_was_open() {
        for (name, does, mark, says) in [
            (
                "fails-open",
                Pod::FailsAtCtrlD,
                Mark::Warn,
                "A sh may be left in the container c. The shell in lab/web-1 failed: broken pipe",
            ),
            (
                "never-starts",
                Pod::NeverStarts,
                Mark::Error,
                "The shell in lab/web-1 failed: permission denied",
            ),
        ] {
            let mut t = open(name, does);
            let (mut hand, keys) = keys();
            let (_halt, stop) = watch::channel(false);
            hand.write_all(b"\x04").unwrap();
            let end = t
                .runtime
                .block_on(t.shell.run(keys, tokio::io::sink(), stop));
            let over = t.shell.end(&end);
            assert_eq!((over.mark, over.text.as_str()), (mark, says), "{name}");
            assert_eq!(over.left.is_some(), mark == Mark::Warn, "{name}");
            assert_eq!(outcomes(&t.log), ["sending", says], "{name}");
            clean(&t.log);
        }
    }

    #[test]
    fn a_shell_that_said_that_it_ended_is_not_said_to_be_left() {
        let t = open("ended-unopened", Pod::EndsAtCtrlD);
        let over = t.runtime.block_on(t.shell.give_up(&End::NotOpened));
        assert_eq!(over.text, "The shell did not open.");
        clean(&t.log);

        // It ended before anyone told it to.
        let t = open("ended-before", Pod::Killed { leaving: false });
        std::thread::sleep(Duration::from_millis(100));
        let over = t.runtime.block_on(t.shell.give_up(&End::NotOpened));
        assert_eq!(over.text, "The shell did not open.");
        clean(&t.log);

        let mut t = open("ended-stopped", Pod::EndsAtCtrlD);
        let (_hand, keys) = keys();
        let (_halt, stop) = watch::channel(true);
        let end = t
            .runtime
            .block_on(t.shell.run(keys, tokio::io::sink(), stop));
        let over = t.shell.end(&end);
        let says = "The shell in lab/web-1 ended with k8rs.";
        assert_eq!((over.mark, over.text.as_str()), (Mark::Ok, says));
        clean(&t.log);
    }

    #[test]
    fn a_stop_or_a_lost_terminal_ends_the_shell_in_the_pod_too() {
        for lost in [false, true] {
            let mut t = open(&format!("stop-{lost}"), Pod::EndsAtCtrlD);
            let (hand, keys) = keys();
            let (halt, stop) = watch::channel(false);
            let _hand = (!lost).then_some(hand);
            halt.send_replace(!lost);
            let end = t
                .runtime
                .block_on(t.shell.run(keys, tokio::io::sink(), stop));
            assert_eq!(end, End::Stopped);
            assert_eq!(t.typed.try_iter().flatten().collect::<Vec<_>>(), [21, 4]);
            drop(t.shell.end(&end));
            clean(&t.log);
        }
    }

    #[test]
    fn a_screen_that_takes_nothing_more_ends_the_shell_in_the_pod_too() {
        let mut t = open("screen", Pod::EndsAtCtrlD);
        let (_hand, keys) = keys();
        let (_halt, stop) = watch::channel(false);
        let (screen, gone) = tokio::io::duplex(64);
        drop(gone);
        let end = t.runtime.block_on(t.shell.run(keys, screen, stop));
        assert_eq!(end, End::Stopped);
        assert_eq!(t.typed.try_iter().flatten().collect::<Vec<_>>(), [21, 4]);
        drop(t.shell.end(&end));
        clean(&t.log);
    }

    #[test]
    fn a_connection_that_went_silent_ends_the_shell_although_keys_are_typed() {
        let mut t = open("silent", Pod::Silent);
        let (mut hand, keys) = keys();
        let (_halt, stop) = watch::channel(false);
        std::thread::spawn(move || {
            while hand.write_all(b"x").is_ok() {
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        let run = t.shell.run(keys, tokio::io::sink(), stop);
        let end = t
            .runtime
            .block_on(async { tokio::time::timeout(Duration::from_secs(4), run).await });
        assert_eq!(end.ok(), Some(End::CutOff));
        drop(t.shell.end(&End::CutOff));
        clean(&t.log);
    }

    #[test]
    fn a_shell_that_is_dropped_says_whether_it_ran() {
        let t = open("dropped", Pod::Silent);
        drop(t.shell);
        let says = "A sh may be left in the container c. The shell did not open.";
        assert_eq!(outcomes(&t.log), ["sending", says]);
        clean(&t.log);

        let mut t = open("dropped-late", Pod::Silent);
        let (_hand, keys) = keys();
        let (_halt, stop) = watch::channel(false);
        let run = t.shell.run(keys, tokio::io::sink(), stop);
        let _ = t
            .runtime
            .block_on(async { tokio::time::timeout(Duration::from_millis(100), run).await });
        drop(t.shell);
        let last = outcomes(&t.log).pop().unwrap();
        let says = "A sh may be left in the container c. \
            The shell in lab/web-1 was cut off: k8rs failed.";
        assert_eq!(last, says);
        clean(&t.log);
    }

    #[test]
    fn an_exit_code_of_the_last_command_is_a_normal_end_and_a_kill_is_not() {
        let success: Status = from_str(r#"{"status":"Success"}"#).unwrap();
        assert_eq!(End::of(Some(&success)), End::Exited);
        assert_eq!(End::of(Some(&exit("1"))), End::Exited);
        assert_eq!(End::of(Some(&exit("127"))), End::Exited);
        assert_eq!(End::of(Some(&exit("137"))), End::CutOff);
        assert_eq!(End::of(None), End::CutOff);
    }

    #[test]
    fn a_container_without_the_program_is_told_from_any_other_failure() {
        let failed = |message: &str| Status {
            status: Some("Failure".into()),
            message: Some(message.into()),
            reason: Some("InternalError".into()),
            ..Status::default()
        };
        let missing = failed(
            "Internal error occurred: Internal error occurred: error executing command in container: failed to exec in container: failed to start exec \"0f\": OCI runtime exec failed: exec failed: unable to start container process: exec: \"sh\": executable file not found in $PATH",
        );
        assert_eq!(End::of(Some(&missing)), End::NoProgram);
        let crun = failed(
            "crun: executable file `sh` not found in $PATH: No such file or directory: OCI runtime attempted to invoke a command that was not found",
        );
        assert_eq!(End::of(Some(&crun)), End::NoProgram);
        let folder =
            "chdir to cwd (\"/data\") set in config.json failed: no such file or directory";
        assert_eq!(End::of(Some(&failed(folder))), End::Failed(folder.into()));
        let other = failed("container\u{1b}[2J is not running");
        let text = "container[2J is not running".to_owned();
        assert_eq!(End::of(Some(&other)), End::Failed(text));
        let repeats = failed("command \"sh made-up\" timed out");
        let text = "command \"…\" timed out".to_owned();
        assert_eq!(End::of(Some(&repeats)), End::Failed(text));
    }

    #[test]
    fn each_end_has_its_sentence() {
        let says = |end: End| end.text(&op());
        assert_eq!(says(End::Exited), "The shell in lab/web-1 ended.");
        assert_eq!(
            says(End::CutOff),
            "The shell in lab/web-1 was cut off: the pod is gone or the connection broke."
        );
        assert_eq!(
            says(End::NoProgram),
            "The container c has no sh, so no shell can open in it."
        );
        assert_eq!(
            says(End::HalfKey),
            "The shell did not open: a key was half read. Press e again."
        );
    }
}
