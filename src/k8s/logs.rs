use std::collections::HashMap;
use std::error::Error;
use std::io;
use std::iter::successors;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use futures::io::{AsyncBufRead, AsyncBufReadExt};
use k8s_openapi::api::core::v1::{Container, ContainerState, ContainerStatus, Pod};
use k8s_openapi::jiff::Timestamp;
use kube::api::{ListParams, LogParams};
use kube::{Api, Client};

use super::pods::is_sidecar;
use super::{API_TIMEOUT, bounded, strip_control, within};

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

    // Puts the lines of several containers in the order of their time, and gives the place of the
    // first one that is new or moved. A line never passes an earlier one of its own container, whose
    // clock may step back: it counts as at least as late as that one. The lines here are sorted
    // already, so the newest time down to a line is also the one it counts as.
    // ponytail: when the node's clock steps back, a container that was quiet stands above the others
    // until the clock is past them; hold all to the newest time if it shows.
    pub fn merge(&mut self, other: LogBuffer) -> usize {
        let (mut newest, mut last) = (None, HashMap::new());
        let mut times = Vec::with_capacity(self.lines.len());
        for origin in &self.origins {
            newest = newest.max(origin.at);
            last.insert(origin.source, newest);
            times.push(newest);
        }
        let mut fresh = Vec::with_capacity(other.lines.len());
        for origin in &other.origins {
            let time = match last.get(&origin.source) {
                Some(&before) => origin.at.max(before),
                None => origin.at.or(newest),
            };
            newest = newest.max(time);
            last.insert(origin.source, time);
            fresh.push(time);
        }
        let oldest = fresh.iter().min();
        let first = oldest.map_or(times.len(), |new| times.partition_point(|old| old <= new));
        times.drain(..first);
        times.extend(fresh);
        let lines = self.lines.split_off(first).into_iter().chain(other.lines);
        let origins = self.origins.split_off(first).into_iter();
        let origins = origins.chain(other.origins);
        let mut rest: Vec<_> = times.into_iter().zip(lines.zip(origins)).collect();
        rest.sort_by_key(|(time, _)| *time);
        for (_, (line, origin)) in rest {
            self.lines.push(line);
            self.origins.push(origin);
        }
        let over = self.lines.len().saturating_sub(LOG_LINES_MAX);
        self.lines.drain(..over);
        self.origins.drain(..over);
        self.dropped += other.dropped + over as u64;
        // Lines lost before they came give every line another number.
        match other.dropped {
            0 => first.saturating_sub(over),
            _ => 0,
        }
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
    pub run: Option<String>,
}

pub enum Signal {
    Open,
    Lines,
}

// The first read of a container, or one that goes on from the newest line of the reads before it.
// `open_for` is the time since the first: the server counts a window back from each request.
fn log_params(spec: &LogSpec, newest: Option<Timestamp>, open_for: Duration) -> LogParams {
    let first = newest.is_none();
    let open_for = i64::try_from(open_for.as_secs()).unwrap_or(i64::MAX);
    let since = spec.since.map(|s| s.saturating_add(open_for));
    LogParams {
        container: Some(spec.container.clone()),
        previous: spec.previous,
        follow: spec.follow,
        tail_lines: first.then_some(spec.tail),
        since_seconds: since.filter(|_| first),
        since_time: newest,
        timestamps: true,
        ..LogParams::default()
    }
}

fn is_timeout(err: &io::Error) -> bool {
    successors(Some(err as &(dyn Error + 'static)), |e| (*e).source())
        .filter_map(|e| e.downcast_ref::<io::Error>())
        .any(|e| e.kind() == io::ErrorKind::TimedOut)
}

// A connection can be dead for minutes before it is noticed. A run that began meanwhile must not
// pass for the one on screen. A list, because the rows need that permission already.
async fn is_same_run(api: &Api<Pod>, spec: &LogSpec) -> kube::Result<bool> {
    let only = ListParams::default().fields(&format!("metadata.name={}", spec.pod));
    let pods = match within(API_TIMEOUT, api.list(&only)).await {
        // The log is a permission of its own, and its answer names that one.
        Err(kube::Error::Api(status)) if status.code == 403 => return Ok(true),
        pods => pods?,
    };
    let targets = pods.items.first().map(log_targets).unwrap_or_default();
    let now = targets.into_iter().find(|t| t.name == spec.container);
    Ok(now.is_some_and(|t| t.run == spec.run))
}

// What the reads of one container have brought so far.
#[derive(Default)]
struct Progress {
    newest: Option<Timestamp>,
    // A line came without a time, so a new read could not tell which lines are old.
    unstamped: bool,
}

async fn read_into(
    stream: impl AsyncBufRead + Unpin,
    source: usize,
    sink: &Mutex<LogBuffer>,
    progress: &mut Progress,
    notify: &impl Fn(Signal),
) -> io::Result<()> {
    let seen = progress.newest;
    read_lines(stream, |line| {
        let (at, text) = split_stamp(line);
        // The server goes back to the whole second. A line after the silence is always newer.
        if at.is_some() && at <= seen {
            return;
        }
        progress.newest = progress.newest.max(at);
        progress.unstamped |= at.is_none();
        let first = {
            let mut sink = sink.lock().unwrap_or_else(PoisonError::into_inner);
            let first = sink.is_empty();
            sink.push_from(text, Origin { at, source });
            first
        };
        if first {
            notify(Signal::Lines);
        }
    })
    .await
}

// --- START FEATURE: stream-logs ---
// Lines go into a bounded sink: a flood costs its oldest lines, never the memory. `notify(Lines)`
// fires only when the sink was empty, so at most one wake-up is pending. A followed stream that was
// quiet for the client's read timeout is opened again; only a server that is gone fails that (025).
pub async fn stream_logs(
    client: &Client,
    spec: &LogSpec,
    sink: &Mutex<LogBuffer>,
    notify: impl Fn(Signal),
) -> Result<()> {
    let api: Api<Pod> = Api::namespaced(client.clone(), &spec.namespace);
    let mut progress = Progress::default();
    // Not `Instant`, which stands still while the computer sleeps.
    let began = SystemTime::now();
    let mut stream = api
        .log_stream(&spec.pod, &log_params(spec, None, Duration::ZERO))
        .await?;
    if spec.follow {
        notify(Signal::Open);
    }
    loop {
        match read_into(stream, spec.source, sink, &mut progress, &notify).await {
            Err(err) if spec.follow && !progress.unstamped && is_timeout(&err) => {}
            read => return read.context("the log stream broke"),
        }
        if !is_same_run(&api, spec).await? {
            return Ok(());
        }
        let open_for = began.elapsed().unwrap_or_default();
        let params = log_params(spec, progress.newest, open_for);
        stream = api.log_stream(&spec.pod, &params).await?;
    }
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
    // A native sidecar that has started: the pod no longer waits for it.
    pub started_sidecar: bool,
    pub state: RunState,
    pub reason: Option<String>,
    pub restarts: i32,
    pub last_exit: Option<i32>,
    // The id of its run: another one after a restart, and in a pod made again.
    pub run: Option<String>,
}

impl LogTarget {
    // One that never ran has no log; one that is waiting after a crash still has the last run's.
    pub fn has_run(&self) -> bool {
        self.state != RunState::Waiting || self.restarts > 0
    }

    // Between a crash and the next start it waits, with the end in its last state.
    pub fn stopped_with(&self) -> Option<i32> {
        match self.state {
            RunState::Running => None,
            RunState::Waiting => self.last_exit,
            RunState::Ended(code) => Some(code),
        }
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
        started_sidecar: init
            && is_sidecar(spec)
            && status.is_some_and(|s| s.started == Some(true)),
        state,
        reason: reason.map(|r| bounded(&r)),
        restarts: status.map_or(0, |s| s.restart_count),
        last_exit: status
            .and_then(|s| s.last_state.as_ref()?.terminated.as_ref())
            .map(|t| t.exit_code),
        run: status.and_then(|s| s.container_id.as_deref()).map(bounded),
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
// that is running or failing. A sidecar that has started runs on beside the app.
pub fn default_container(targets: &[LogTarget]) -> Option<usize> {
    let main = targets.iter().position(|t| !t.init);
    let stuck_init = || {
        let done = |t: &LogTarget| t.started_sidecar || t.state == RunState::Ended(0);
        let unready = |t: &LogTarget| t.init && !done(t);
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
    use std::sync::atomic::{AtomicUsize, Ordering};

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

    // Each line is `source time text`, with `-` for no time; the times are on 2026-12-29.
    fn buffer(lines: &[&str]) -> LogBuffer {
        let mut b = LogBuffer::default();
        for line in lines {
            let mut parts = line.splitn(3, ' ');
            let mut part = || parts.next().unwrap();
            let source = part().parse().unwrap();
            let at = format!("2026-12-29T{}Z", part()).parse().ok();
            b.push_from(part(), Origin { at, source });
        }
        b
    }

    fn merged(first: &[&str], then: &[&str]) -> (Vec<String>, usize) {
        let mut b = buffer(first);
        let changed = b.merge(buffer(then));
        assert_eq!(b.origins().len(), b.lines().len());
        (b.lines().to_vec(), changed)
    }

    #[test]
    fn lines_of_two_containers_stand_in_the_order_of_their_time() {
        let web = ["0 10:15:01 w1", "0 10:15:03 w3", "0 10:15:05 w5"];
        let side = ["1 10:15:02 s2", "1 10:15:04 s4", "1 10:15:06 s6"];
        let wanted = ["w1", "s2", "w3", "s4", "w5", "s6"];
        assert_eq!(merged(&web, &side).0, wanted);
        assert_eq!(merged(&side, &web).0, wanted);
        assert_eq!(merged(&[], &[web, side].concat()).0, wanted);
        let mut b = buffer(&web);
        b.merge(buffer(&side));
        let sources: Vec<_> = b.origins().iter().map(|o| o.source).collect();
        assert_eq!(sources, [0, 1, 0, 1, 0, 1]);
    }

    #[test]
    fn a_merge_tells_the_first_line_that_is_new_or_moved() {
        let old = ["0 10:15:01 a", "0 10:15:03 b", "0 10:15:05 c"];
        assert_eq!(merged(&old, &["1 10:15:04 x"]).1, 2);
        assert_eq!(merged(&old, &["1 10:15:06 x", "1 10:15:07 y"]).1, 3);
        assert_eq!(merged(&old, &["0 10:15:06 x", "1 10:15:00 y"]).1, 0);
        assert_eq!(merged(&old, &[]).1, 3);
    }

    #[test]
    fn times_are_compared_as_times_and_not_as_text() {
        let (half, whole) = (["0 10:15:03.5 half"], ["1 10:15:03 whole"]);
        assert_eq!(merged(&half, &whole).0, ["whole", "half"]);
        assert_eq!(merged(&whole, &half).0, ["whole", "half"]);
    }

    #[test]
    fn lines_of_the_same_time_stay_in_the_order_they_came() {
        let old = ["1 10:15:03 a", "0 10:15:03 b", "0 10:15:04 later"];
        let new = ["2 10:15:03 c", "1 10:15:03 d"];
        assert_eq!(merged(&old, &new).0, ["a", "b", "c", "d", "later"]);
    }

    #[test]
    fn a_line_without_a_time_stays_under_the_line_before_it() {
        let web = ["0 10:15:01 w1", "0 - none", "0 10:15:05 w5"];
        let side = ["1 10:15:00 s0", "1 10:15:03 s3"];
        let wanted = ["s0", "w1", "none", "s3", "w5"];
        assert_eq!(merged(&web, &side).0, wanted);
        assert_eq!(merged(&side, &web).0, wanted);
        // The first line of its container has only its arrival.
        let first = merged(
            &["0 10:15:01 a", "0 10:15:05 b"],
            &["1 - x", "0 10:15:06 c"],
        );
        assert_eq!(first.0, ["a", "b", "x", "c"]);
        assert_eq!(merged(&["1 - x"], &["0 10:15:01 a"]).0, ["x", "a"]);
    }

    #[test]
    fn a_clock_that_steps_back_does_not_turn_a_container_round() {
        let web = ["0 10:15:05 w1", "0 10:15:02 w2", "0 10:15:06 w3"];
        let side = ["1 10:15:03 s3", "1 10:15:05.5 s5"];
        let wanted = ["s3", "w1", "w2", "s5", "w3"];
        assert_eq!(merged(&web, &side).0, wanted);
        assert_eq!(merged(&side, &web).0, wanted);
        // Also when the step comes with a later batch.
        let late = merged(&["0 10:15:05 w1", "1 10:15:06 s6"], &["0 10:15:02 w2"]);
        assert_eq!(late, (vec!["w1".into(), "w2".into(), "s6".into()], 1));
    }

    #[test]
    fn a_full_buffer_drops_its_oldest_lines_after_the_sort() {
        let second = |s: usize| at(1_798_539_300 + i64::try_from(s).unwrap(), 0);
        let mut b = LogBuffer::default();
        for i in 0..LOG_LINES_MAX {
            let at = second(10 + i);
            b.push_from(&i.to_string(), Origin { at, source: 0 });
        }
        let one = |source: usize, s: usize, text: &str| {
            let mut b = LogBuffer::default();
            let at = second(s);
            b.push_from(text, Origin { at, source });
            b
        };
        // 0 and 1 stand before it; 0 goes.
        assert_eq!(b.merge(one(1, 11, "late")), 1);
        assert_eq!(b.lines()[..3], ["1", "late", "2"]);
        assert_eq!((b.lines().len(), b.dropped()), (LOG_LINES_MAX, 1));
        // Older than all: it goes itself, and every line has another number.
        assert_eq!(b.merge(one(2, 0, "oldest")), 0);
        assert_eq!(b.lines()[..3], ["1", "late", "2"]);
        assert_eq!((b.lines().len(), b.dropped()), (LOG_LINES_MAX, 2));
        // Lines lost before they came are counted, which renumbers every line.
        let mut flood = one(1, 9000, "new");
        flood.dropped = 4;
        assert_eq!(b.merge(flood), 0);
        assert_eq!(b.lines().last().unwrap(), "new");
        assert_eq!(b.dropped(), 7);
        assert_eq!(b.origins().len(), LOG_LINES_MAX);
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

    // In a name they could pass for another one; in a log line they are text.
    #[test]
    fn spaces_and_blank_letters_of_a_log_line_stay() {
        let mut b = LogBuffer::default();
        b.push("10\u{a0}000 rows\u{3164} ");
        assert_eq!(b.lines()[0], "10\u{a0}000 rows\u{3164} ");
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
            run: None,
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

    const QUIET: Duration = Duration::from_millis(300);

    struct Followed {
        requests: Vec<String>,
        lines: Vec<String>,
        opened: usize,
        result: Result<()>,
    }

    // The pod `web`, with the id of the run that `app` is in; without one the pod is gone.
    fn pod_list(run: &str) -> String {
        let pod = format!(
            r#"{{"metadata":{{"name":"web"}},"spec":{{"containers":[{{"name":"app"}}]}},"status":{{
            "containerStatuses":[{{"name":"app","restartCount":1,"image":"i","imageID":"","ready":true,
            "containerID":"containerd://{run}","state":{{"running":{{}}}}}}]}}}}"#
        );
        let pod = if run.is_empty() { "" } else { &pod };
        let body =
            format!(r#"{{"kind":"PodList","apiVersion":"v1","metadata":{{}},"items":[{pod}]}}"#);
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn followed(since: Option<i64>) -> LogSpec {
        LogSpec {
            namespace: "lab".into(),
            pod: "web".into(),
            container: "app".into(),
            previous: false,
            follow: true,
            since,
            tail: 700,
            source: 0,
            run: Some("containerd://a".into()),
        }
    }

    // A followed read whose client gives up after QUIET. Each connection gets the next answer and
    // stays open; after the last one the server is gone.
    fn follow_from_stub(
        since: Option<i64>,
        run_now: &'static str,
        answers: Vec<String>,
    ) -> Followed {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, requests) = std::sync::mpsc::channel();
        let _held = std::thread::spawn(move || {
            let mut open = Vec::new();
            let mut answers = answers.into_iter().peekable();
            while answers.peek().is_some() {
                let (mut stream, _) = listener.accept().unwrap();
                let lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let head = lines.map_while(Result::ok).take_while(|l| !l.is_empty());
                let asked = head.collect::<Vec<_>>()[0].clone();
                if asked.contains("/log?") {
                    tx.send(asked).unwrap();
                    let answer = answers.next().unwrap();
                    stream.write_all(answer.as_bytes()).unwrap();
                    open.push(stream);
                } else {
                    assert!(asked.contains("/namespaces/lab/pods?"), "{asked}");
                    assert!(asked.contains("metadata.name%3Dweb"), "{asked}");
                    let list = match run_now {
                        "denied" => DENIED.into(),
                        run => pod_list(run),
                    };
                    stream.write_all(list.as_bytes()).unwrap();
                }
            }
            open
        });
        let spec = followed(since);
        let (sink, opened) = (Mutex::new(LogBuffer::default()), AtomicUsize::new(0));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let result = runtime.block_on(async {
            let mut config = kube::Config::new(url.parse().unwrap());
            (config.read_timeout, config.default_retry) = (Some(QUIET), false);
            let client = Client::try_from(config).unwrap();
            let notify = |signal| {
                if matches!(signal, Signal::Open) {
                    opened.fetch_add(1, Ordering::Relaxed);
                }
            };
            let read = stream_logs(&client, &spec, &sink, notify);
            tokio::time::timeout(Duration::from_secs(10), read)
                .await
                .expect("the read ends")
        });
        Followed {
            requests: requests.try_iter().collect(),
            lines: sink.into_inner().unwrap().lines().to_vec(),
            opened: opened.into_inner(),
            result,
        }
    }

    const OPEN: &str = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n";
    const OVER: &str = "0\r\n\r\n";

    fn chunk(lines: &[&str]) -> String {
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        format!("{:x}\r\n{text}\r\n", text.len())
    }

    #[test]
    fn a_quiet_stream_goes_on_from_its_last_line_and_repeats_none() {
        let old = [
            "2026-12-29T10:15:03.1Z one",
            "2026-12-29T10:15:03.5Z two",
            "2026-12-29T10:15:03.5Z three",
        ];
        let new = chunk(&["2026-12-29T10:20:09.25Z four"]);
        let got = follow_from_stub(
            Some(300),
            "a",
            vec![
                format!("{OPEN}{}", chunk(&old)),
                format!("{OPEN}{}{new}{OVER}", chunk(&old)),
            ],
        );
        assert!(got.result.is_ok(), "{:?}", got.result);
        assert_eq!(got.lines, ["one", "two", "three", "four"]);
        assert_eq!((got.requests.len(), got.opened), (2, 1));
        // Whole seconds: the API takes no finer time.
        let again = &got.requests[1];
        assert!(
            again.contains("sinceTime=2026-12-29T10%3A15%3A03Z"),
            "{again}"
        );
        for limit in ["sinceSeconds", "tailLines"] {
            assert!(!again.contains(limit), "{again}");
        }
    }

    #[test]
    fn a_stream_quiet_from_the_start_is_asked_for_as_before() {
        let first = chunk(&["2026-12-29T10:15:03Z first"]);
        let got = follow_from_stub(
            Some(300),
            "a",
            vec![OPEN.into(), OPEN.into(), format!("{OPEN}{first}{OVER}")],
        );
        assert!(got.result.is_ok(), "{:?}", got.result);
        assert_eq!(got.lines, ["first"]);
        assert_eq!((got.requests.len(), got.opened), (3, 1));
        assert_eq!(got.requests[0], got.requests[2]);
    }

    // The last answer is held back: a request for it would leave lines of another run.
    #[test]
    fn another_run_or_a_deleted_pod_ends_a_quiet_stream() {
        let line = |text| chunk(&[text]);
        for now in ["b", ""] {
            let old = format!("{OPEN}{}", line("2026-12-29T10:15:03Z old run"));
            let new = format!("{OPEN}{}{OVER}", line("2026-12-29T10:18:00Z new run"));
            let got = follow_from_stub(None, now, vec![old, new]);
            assert_eq!(got.lines, ["old run"], "{now}");
            assert!(got.result.is_ok(), "{:?}", got.result);
        }
    }

    const DENIED: &str = "HTTP/1.1 403 X\r\ncontent-type: application/json\r\n\
        content-length: 85\r\nconnection: close\r\n\r\n\
        {\"kind\":\"Status\",\"apiVersion\":\"v1\",\"status\":\"Failure\",\"message\":\"pods no\",\"code\":403}";

    // The log is another permission, so its own answer counts.
    #[test]
    fn a_pod_that_may_not_be_listed_leaves_the_log_going() {
        let line = |text| chunk(&[text]);
        let old = format!("{OPEN}{}", line("2026-12-29T10:15:03Z one"));
        let new = format!("{OPEN}{}{OVER}", line("2026-12-29T10:20:09Z two"));
        let got = follow_from_stub(None, "denied", vec![old, new]);
        assert!(got.result.is_ok(), "{:?}", got.result);
        assert_eq!(got.lines, ["one", "two"]);
    }

    #[test]
    fn lines_without_a_stamp_are_not_asked_for_twice() {
        let plain = format!("{OPEN}{}", chunk(&["no stamp"]));
        let got = follow_from_stub(None, "a", vec![plain.clone(), format!("{plain}{OVER}")]);
        assert_eq!(got.lines, ["no stamp"]);
        assert!(got.result.is_err());
    }

    #[test]
    fn a_window_reaches_back_to_where_it_began() {
        let mut spec = followed(Some(300));
        assert_eq!(
            log_params(&spec, None, Duration::ZERO).since_seconds,
            Some(300)
        );
        let hour = Duration::from_secs(3600);
        assert_eq!(log_params(&spec, None, hour).since_seconds, Some(3900));
        spec.since = None;
        assert_eq!(log_params(&spec, None, hour).since_seconds, None);
    }

    #[test]
    fn a_server_that_is_gone_or_silent_after_a_quiet_stream_is_noticed() {
        for answers in [vec![OPEN], vec![OPEN, ""]] {
            let asked = answers.len();
            let got = follow_from_stub(None, "a", answers.into_iter().map(String::from).collect());
            assert!(got.result.is_err());
            assert_eq!(got.requests.len(), asked);
        }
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

    // `proxy` is a native sidecar, `second` an init container after it.
    fn default_beside_a_sidecar(started: bool, proxy: &str, second: &str, app: &str) -> String {
        let status = |name: &str, started: bool, state: &str| {
            format!(
                r#"{{"name":"{name}","restartCount":3,"image":"i","imageID":"","ready":{started},
                "started":{started},"state":{state}}}"#
            )
        };
        let json = format!(
            r#"{{"spec":{{"initContainers":[{{"name":"proxy","restartPolicy":"Always"}},
            {{"name":"second"}}],"containers":[{{"name":"app"}}]}},
            "status":{{"initContainerStatuses":[{},{}],"containerStatuses":[{}]}}}}"#,
            status("proxy", started, proxy),
            status("second", false, second),
            status("app", false, app),
        );
        let targets = log_targets(&pod(&json));
        targets[default_container(&targets).unwrap()].name.clone()
    }

    #[test]
    fn a_sidecar_that_has_started_is_not_the_default() {
        let (run, done) = (r#"{"running":{}}"#, r#"{"terminated":{"exitCode":0}}"#);
        let crash = r#"{"waiting":{"reason":"CrashLoopBackOff"}}"#;
        let pull = r#"{"waiting":{"reason":"ImagePullBackOff"}}"#;
        let init = r#"{"waiting":{"reason":"PodInitializing"}}"#;
        for (started, proxy, second, app, expected) in [
            (true, run, done, crash, "app"),
            (true, run, done, pull, "app"),
            (true, run, crash, init, "second"),
            (true, run, run, init, "second"),
            (false, run, init, init, "proxy"),
            (false, crash, init, init, "proxy"),
        ] {
            assert_eq!(
                default_beside_a_sidecar(started, proxy, second, app),
                expected,
                "started {started}: {proxy} {second} {app}"
            );
        }
    }
}
