use std::io;
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result};
use futures::io::{AsyncBufRead, AsyncBufReadExt};
use k8s_openapi::api::core::v1::{Container, ContainerState, ContainerStatus, Pod};
use k8s_openapi::jiff::Timestamp;
use kube::api::LogParams;
use kube::{Api, Client};

use super::{bounded, strip_control};

pub const LOG_TAIL: i64 = 1000;
pub const LOG_LINE_MAX: usize = 4096;
pub const LOG_LINES_MAX: usize = 5000;
// Containers that are read at once, those that have not run yet counted too.
pub const LOG_STREAMS_MAX: usize = 10;
const CUT: char = '…';

// Untrusted text for one screen line: control characters stripped, cut at LOG_LINE_MAX bytes.
pub fn cut_line(line: &str) -> String {
    let mut line = strip_control(line);
    if line.len() > LOG_LINE_MAX {
        let end = (0..=LOG_LINE_MAX)
            .rev()
            .find(|&i| line.is_char_boundary(i))
            .unwrap_or(0);
        line = strip_control(&line[..end]);
        line.push(CUT);
    }
    line
}

// Where a line comes from, kept beside its text so that a search never finds it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Origin {
    pub at: Option<Timestamp>,
    // The place of its container in `LogView.targets`.
    pub source: usize,
}

// The RFC 3339 time the runtime put before a line. jiff reads more forms than that, so the shape is
// checked first: a line that starts with a date of its own stays whole.
fn split_stamp(line: &str) -> (Option<Timestamp>, &str) {
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    let b = word.as_bytes();
    let has = |at: usize, wanted: u8| b.get(at) == Some(&wanted);
    let zone = b.len().checked_sub(6).and_then(|i| b.get(i));
    let is_stamp = has(4, b'-')
        && has(10, b'T')
        && has(16, b':')
        && !word.contains('[')
        && (b.ends_with(b"Z") || matches!(zone, Some(b'+' | b'-')));
    match word.parse().ok().filter(|_| is_stamp) {
        Some(at) => (Some(at), rest),
        None => (None, line),
    }
}

// --- START FEATURE: log-buffer ---
// Log text is untrusted and unbounded: a line is stripped and cut, the count is capped, and
// what falls off the top is counted so the screen can say so.
#[derive(Debug, Default)]
pub struct LogBuffer {
    lines: Vec<String>,
    origins: Vec<Origin>,
    dropped: u64,
}

impl LogBuffer {
    #[cfg(test)]
    pub fn push(&mut self, line: &str) {
        self.push_from(line, Origin::default());
    }

    pub fn push_from(&mut self, line: &str, origin: Origin) {
        self.add(cut_line(line), origin);
    }

    fn add(&mut self, line: String, origin: Origin) {
        // ponytail: remove(0) moves up to 5000 pointers per line once full; a VecDeque if a flood ever shows it.
        if self.lines.len() >= LOG_LINES_MAX {
            self.lines.remove(0);
            self.origins.remove(0);
            self.dropped += 1;
        }
        self.lines.push(line);
        self.origins.push(origin);
    }

    // Lines already stripped and cut by `push` are added as they are.
    pub fn append(&mut self, other: LogBuffer) {
        self.dropped += other.dropped;
        let lines = other.lines.into_iter().zip(other.origins);
        lines.for_each(|(line, origin)| self.add(line, origin));
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    // As many as `lines`, in the same order.
    pub fn origins(&self) -> &[Origin] {
        &self.origins
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}
// --- END FEATURE: log-buffer ---

// Reads newline-terminated lines without ever holding more than LOG_LINE_MAX bytes of one:
// the rest of a long line is skipped, and the line ends with `…`.
pub async fn read_lines(
    mut reader: impl AsyncBufRead + Unpin,
    mut on_line: impl FnMut(&str),
) -> io::Result<()> {
    let (mut line, mut cut) = (Vec::new(), false);
    loop {
        let buf = reader.fill_buf().await?;
        if buf.is_empty() {
            if !line.is_empty() {
                on_line(&finish(&line, cut));
            }
            return Ok(());
        }
        let end = buf.iter().position(|&b| b == b'\n');
        let chunk = &buf[..end.unwrap_or(buf.len())];
        let room = LOG_LINE_MAX - line.len();
        line.extend_from_slice(&chunk[..chunk.len().min(room)]);
        cut |= chunk.len() > room;
        let used = chunk.len() + usize::from(end.is_some());
        reader.consume_unpin(used);
        if end.is_some() {
            on_line(&finish(&line, cut));
            (line, cut) = (Vec::new(), false);
        }
    }
}

fn finish(bytes: &[u8], cut: bool) -> String {
    // The cut can fall inside a character, whose half would be drawn as U+FFFD.
    let half = bytes.utf8_chunks().last().filter(|_| cut);
    let end = bytes.len() - half.map_or(0, |chunk| chunk.invalid().len());
    let mut text = String::from_utf8_lossy(&bytes[..end])
        .trim_end_matches('\r')
        .to_owned();
    if cut {
        text.push(CUT);
    }
    text
}

// Lines of the first read of each container, so that all of them fit in one buffer together.
pub fn tail_for(containers: usize) -> i64 {
    let share = LOG_LINES_MAX / containers.max(1);
    i64::try_from(share).map_or(LOG_TAIL, |share| share.min(LOG_TAIL))
}

#[derive(Clone, Debug)]
pub struct LogSpec {
    pub namespace: String,
    pub pod: String,
    pub container: String,
    pub previous: bool,
    pub follow: bool,
    // Only lines newer than this many seconds.
    pub since: Option<i64>,
    pub tail: i64,
    pub source: usize,
}

pub enum Signal {
    Open,
    Lines,
}

// --- START FEATURE: stream-logs ---
// Lines go into a bounded sink, not one message each: a container that floods can cost the
// sink its oldest lines, never the memory. `notify(Lines)` fires only when the sink was empty,
// so at most one wake-up is pending however fast the lines come.
pub async fn stream_logs(
    client: &Client,
    spec: &LogSpec,
    sink: &Mutex<LogBuffer>,
    notify: impl Fn(Signal),
) -> Result<()> {
    let params = LogParams {
        container: Some(spec.container.clone()),
        previous: spec.previous,
        follow: spec.follow,
        tail_lines: Some(spec.tail),
        since_seconds: spec.since,
        timestamps: true,
        ..LogParams::default()
    };
    let api: Api<Pod> = Api::namespaced(client.clone(), &spec.namespace);
    let stream = api.log_stream(&spec.pod, &params).await?;
    if spec.follow {
        notify(Signal::Open);
    }
    read_lines(stream, |line| {
        let (at, text) = split_stamp(line);
        let first = {
            let mut sink = sink.lock().unwrap_or_else(PoisonError::into_inner);
            let first = sink.is_empty();
            let source = spec.source;
            sink.push_from(text, Origin { at, source });
            first
        };
        if first {
            notify(Signal::Lines);
        }
    })
    .await
    .context("the log stream broke")
}
// --- END FEATURE: stream-logs ---

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RunState {
    Running,
    Waiting,
    Ended(i32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct LogTarget {
    pub name: String,
    pub init: bool,
    pub state: RunState,
    pub reason: Option<String>,
    pub restarts: i32,
    pub last_exit: Option<i32>,
}

impl LogTarget {
    // One that never ran has no log; one that is waiting after a crash still has the last run's.
    pub fn has_run(&self) -> bool {
        self.state != RunState::Waiting || self.restarts > 0
    }
}

fn run_state(status: Option<&ContainerStatus>) -> (RunState, Option<String>) {
    let state = status.and_then(|s| s.state.as_ref());
    match state {
        Some(ContainerState {
            running: Some(_), ..
        }) => (RunState::Running, None),
        Some(ContainerState {
            terminated: Some(t),
            ..
        }) => (RunState::Ended(t.exit_code), t.reason.clone()),
        Some(ContainerState {
            waiting: Some(w), ..
        }) => (RunState::Waiting, w.reason.clone()),
        _ => (RunState::Waiting, None),
    }
}

fn target(spec: &Container, statuses: &[ContainerStatus], init: bool) -> LogTarget {
    let status = statuses.iter().find(|s| s.name == spec.name);
    let (state, reason) = run_state(status);
    LogTarget {
        name: bounded(&spec.name),
        init,
        state,
        reason: reason.map(|r| bounded(&r)),
        restarts: status.map_or(0, |s| s.restart_count),
        last_exit: status
            .and_then(|s| s.last_state.as_ref()?.terminated.as_ref())
            .map(|t| t.exit_code),
    }
}

// Init containers first, then the regular ones, as the container picker lists them.
pub fn log_targets(pod: &Pod) -> Vec<LogTarget> {
    let spec = pod.spec.clone().unwrap_or_default();
    let status = pod.status.clone().unwrap_or_default();
    let init_status = status.init_container_statuses.unwrap_or_default();
    let main_status = status.container_statuses.unwrap_or_default();
    let init = spec.init_containers.unwrap_or_default();
    let init = init.iter().map(|c| target(c, &init_status, true));
    let main = spec
        .containers
        .iter()
        .map(|c| target(c, &main_status, false));
    init.chain(main).collect()
}

// The first regular container, or, while the pod is still initialising, the init container
// that is running or failing.
pub fn default_container(targets: &[LogTarget]) -> Option<usize> {
    let main = targets.iter().position(|t| !t.init);
    let stuck_init = || {
        let unready = |t: &LogTarget| t.init && !matches!(t.state, RunState::Ended(0));
        let in_init = targets
            .iter()
            .any(|t| !t.init && t.state == RunState::Waiting);
        targets.iter().position(unready).filter(|_| in_init)
    };
    stuck_init().or(main)
}

// `lab/two` with the containers given as `name state` or `init name state`: `run`, `wait` or an
// exit code.
#[cfg(test)]
pub fn pod_of(containers: &[&str]) -> Pod {
    use k8s_openapi::serde_json::{Value, from_value, json};
    let (mut specs, mut statuses) = ([vec![], vec![]], [vec![], vec![]]);
    for text in containers {
        let init = text.starts_with("init ");
        let (name, state) = text.trim_start_matches("init ").split_once(' ').unwrap();
        let state: Value = match state {
            "run" => json!({"running": {}}),
            "wait" => json!({"waiting": {"reason": "PodInitializing"}}),
            code => json!({"terminated": {"exitCode": code.parse::<i32>().unwrap()}}),
        };
        specs[usize::from(init)].push(json!({"name": name}));
        statuses[usize::from(init)].push(json!({"name": name, "restartCount": 0, "image": "i",
            "imageID": "", "ready": false, "state": state}));
    }
    let ([main, init], [main_status, init_status]) = (specs, statuses);
    from_value(json!({
        "metadata": {"namespace": "lab", "name": "two", "uid": "u"},
        "spec": {"initContainers": init, "containers": main},
        "status": {"initContainerStatuses": init_status, "containerStatuses": main_status},
    }))
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::io::Cursor;

    fn lines_of(bytes: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(read_lines(Cursor::new(bytes.to_vec()), |l| {
                out.push(l.to_owned())
            }))
            .unwrap();
        out
    }

    #[test]
    fn the_buffer_keeps_the_newest_lines_and_counts_the_rest() {
        let mut b = LogBuffer::default();
        for i in 0..LOG_LINES_MAX + 3 {
            b.push(&i.to_string());
        }
        assert_eq!(b.lines().len(), LOG_LINES_MAX);
        assert_eq!(b.dropped(), 3);
        assert_eq!(b.lines()[0], "3");
        assert_eq!(b.lines().last().unwrap(), &(LOG_LINES_MAX + 2).to_string());
    }

    #[test]
    fn appending_keeps_the_newest_lines_and_adds_the_dropped_counts() {
        let (mut a, mut b) = (LogBuffer::default(), LogBuffer::default());
        for i in 0..LOG_LINES_MAX {
            a.push(&i.to_string());
        }
        b.push("new");
        b.dropped = 4;
        a.append(b);
        assert_eq!(a.lines().len(), LOG_LINES_MAX);
        assert_eq!(a.dropped(), 5);
        assert_eq!(a.lines().last().unwrap(), "new");
    }

    // Seconds and nanoseconds since 1970, worked out with `date -u -d … +%s`.
    fn at(seconds: i64, nanos: i32) -> Option<Timestamp> {
        Some(Timestamp::new(seconds, nanos).unwrap())
    }

    #[test]
    fn the_stamp_of_the_runtime_is_split_off_the_line() {
        let split = |line| split_stamp(line);
        assert_eq!(
            split("2026-12-29T10:15:03.123456789Z line 1"),
            (at(1_798_539_303, 123_456_789), "line 1")
        );
        assert_eq!(
            split("2026-12-29T10:15:03Z  two  spaces"),
            (at(1_798_539_303, 0), " two  spaces")
        );
        assert_eq!(
            split("2026-12-29T13:15:03.5+03:00 offset"),
            (at(1_798_539_303, 500_000_000), "offset")
        );
        assert_eq!(split("2026-12-29T10:15:03Z "), (at(1_798_539_303, 0), ""));
        assert_eq!(split("2026-12-29T10:15:03Z"), (at(1_798_539_303, 0), ""));
    }

    #[test]
    fn a_line_without_a_stamp_stays_whole() {
        for line in [
            "",
            " 2026-12-29T10:15:03Z after a space",
            "unable to retrieve container logs",
            "2026-12-29 10:15:03 its own date",
            "2026-12-29T10:15:03 no zone",
            "2026-13-29T10:15:03Z no such month",
            "20261229T101503Z basic format",
            "2026-12-29T10:15:03Z[UTC] zone name",
            "2026-12-29T10:15:03Z[Etc/GMT-5678] long zone name",
            "2026-12-29T10:15:03+03:00[Etc/GMT-3:00] offset and zone name",
            "2026-12-29T10:15:03Zé glued",
        ] {
            assert_eq!(split_stamp(line), (None, line));
        }
    }

    #[test]
    fn every_line_keeps_its_own_stamp_also_when_old_ones_drop_out() {
        let from = |n: usize| Origin {
            at: at(i64::try_from(n).unwrap(), 0),
            source: n % 3,
        };
        let (mut a, mut b) = (LogBuffer::default(), LogBuffer::default());
        for i in 0..LOG_LINES_MAX + 3 {
            a.push_from(&i.to_string(), from(i));
        }
        (9000..9002).for_each(|i| b.push_from(&i.to_string(), from(i)));
        a.append(b);
        assert_eq!(a.origins().len(), a.lines().len());
        assert_eq!((a.lines()[0].as_str(), a.origins()[0]), ("5", from(5)));
        assert_eq!(a.lines().last().unwrap(), "9001");
        assert_eq!(a.origins().last(), Some(&from(9001)));
    }

    #[test]
    fn a_line_cut_while_reading_is_not_cut_again_by_the_buffer() {
        let text = format!("a{}", "é".repeat(LOG_LINE_MAX));
        let got = lines_of(text.as_bytes());
        let mut b = LogBuffer::default();
        b.push(&got[0]);
        let line = &b.lines()[0];
        assert!(!line.contains('\u{fffd}'), "{line:?}");
        assert_eq!(line.matches('…').count(), 1);
        assert_eq!(
            line.chars().filter(|&c| c == 'é').count(),
            (LOG_LINE_MAX - 1) / 2
        );
    }

    #[test]
    fn a_stamped_line_cut_inside_a_character_does_not_show_half_of_it() {
        let text = format!("2026-12-29T10:15:03.123456789Z {}", "é".repeat(3000));
        let got = lines_of(text.as_bytes());
        let mut b = LogBuffer::default();
        b.push_from(split_stamp(&got[0]).1, Origin::default());
        // 4096 bytes less 31 of the stamp: 2032 characters of two bytes and a half one.
        assert_eq!(b.lines()[0].trim_start_matches('é'), "…");
        assert_eq!(b.lines()[0].chars().count(), 2033);
    }

    #[test]
    fn a_long_line_is_cut_and_ends_with_an_ellipsis() {
        let mut b = LogBuffer::default();
        b.push(&"a".repeat(LOG_LINE_MAX));
        b.push(&"a".repeat(LOG_LINE_MAX + 1));
        assert_eq!(b.lines()[0].len(), LOG_LINE_MAX);
        assert_eq!(b.lines()[1], format!("{}…", "a".repeat(LOG_LINE_MAX)));
    }

    #[test]
    fn the_cut_never_splits_a_multibyte_character() {
        let mut b = LogBuffer::default();
        b.push(&format!("a{}", "é".repeat(LOG_LINE_MAX)));
        let line = &b.lines()[0];
        assert!(line.ends_with('…'));
        assert!(line.len() <= LOG_LINE_MAX + CUT.len_utf8());
        assert_eq!(
            line.trim_end_matches('…').chars().count(),
            1 + (LOG_LINE_MAX - 1) / 2
        );
    }

    #[test]
    fn control_characters_are_stripped() {
        let mut b = LogBuffer::default();
        b.push("ok\x1b[31m red\x07\t!");
        assert_eq!(b.lines()[0], "ok[31m red!");
    }

    #[test]
    fn the_reader_splits_lines_and_keeps_an_unterminated_last_one() {
        assert_eq!(lines_of(b"a\r\nb\n\nc"), ["a", "b", "", "c"]);
        assert!(lines_of(b"").is_empty());
    }

    #[test]
    fn the_reader_skips_the_rest_of_an_endless_line_and_goes_on() {
        let mut data = vec![b'x'; LOG_LINE_MAX * 3];
        data.extend_from_slice(b"\nnext\n");
        let got = lines_of(&data);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], format!("{}…", "x".repeat(LOG_LINE_MAX)));
        assert_eq!(got[1], "next");
    }

    #[test]
    fn invalid_utf8_does_not_stop_the_reader() {
        assert_eq!(lines_of(b"a\xffb\n"), ["a\u{fffd}b"]);
    }

    // The request line of one log read, and the lines it gave.
    fn read_from_stub(since: Option<i64>) -> (String, LogBuffer) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let head: Vec<String> = lines
                .map_while(Result::ok)
                .take_while(|l| !l.is_empty())
                .collect();
            let body = "2026-12-29T10:15:03Z hello\n";
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            head[0].clone()
        });
        let spec = LogSpec {
            namespace: "lab".into(),
            pod: "web".into(),
            container: "app".into(),
            previous: false,
            follow: false,
            since,
            tail: 700,
            source: 2,
        };
        let sink = Mutex::new(LogBuffer::default());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let client = Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
            stream_logs(&client, &spec, &sink, |_| {}).await.unwrap();
        });
        (server.join().unwrap(), sink.into_inner().unwrap())
    }

    #[test]
    fn a_time_window_is_sent_beside_the_line_limit() {
        let (request, lines) = read_from_stub(Some(300));
        for wanted in ["sinceSeconds=300", "tailLines=700", "timestamps=true"] {
            assert!(request.contains(wanted), "no {wanted} in {request}");
        }
        assert_eq!(lines.lines(), ["hello"]);
        assert_eq!(lines.origins()[0].source, 2);
        let (request, _) = read_from_stub(None);
        assert!(!request.contains("since"), "{request}");
        assert!(request.contains("tailLines=700"), "{request}");
    }

    #[test]
    fn the_first_reads_of_all_containers_fit_in_the_buffer_together() {
        assert_eq!([1, 5, 6, 10].map(tail_for), [1000, 1000, 833, 500]);
    }

    fn pod(json: &str) -> Pod {
        k8s_openapi::serde_json::from_str(json).unwrap()
    }

    const INIT_POD: &str = r#"{"spec":{"initContainers":[{"name":"init"}],"containers":[{"name":"app"}]},
      "status":{"initContainerStatuses":[{"name":"init","restartCount":3,"image":"i","imageID":"",
        "ready":false,"state":{"waiting":{"reason":"CrashLoopBackOff"}}}],
        "containerStatuses":[{"name":"app","restartCount":0,"image":"i","imageID":"","ready":false,
        "state":{"waiting":{"reason":"PodInitializing"}}}]}}"#;

    #[test]
    fn targets_list_init_containers_first_with_their_state() {
        let t = log_targets(&pod(INIT_POD));
        assert_eq!(t.len(), 2);
        assert!(t[0].init && t[0].name == "init" && t[0].restarts == 3);
        assert_eq!(t[0].reason.as_deref(), Some("CrashLoopBackOff"));
        assert!(!t[1].init && t[1].state == RunState::Waiting);
    }

    #[test]
    fn the_default_is_the_stuck_init_container_while_initialising() {
        assert_eq!(default_container(&log_targets(&pod(INIT_POD))), Some(0));
    }

    #[test]
    fn the_default_is_the_first_regular_container_once_init_is_done() {
        let done = INIT_POD.replace(
            r#""waiting":{"reason":"CrashLoopBackOff"}"#,
            r#""terminated":{"exitCode":0}"#,
        );
        assert_eq!(default_container(&log_targets(&pod(&done))), Some(1));
        assert_eq!(default_container(&[]), None);
    }
}
