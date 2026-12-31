use k8s_openapi::api::core::v1::Pod;
use ratatui::crossterm::event::KeyCode;

use super::login::login_notice;
use super::search::{Search, finder, has_prompt, next_match, step_from, step_match};
use super::{App, Tab, denied_nodes, moved, visible_pods};
use crate::k8s::{
    ApiFailure, Failure, LOG_STREAMS_MAX, LogBuffer, LogSpec, LogTarget, Origin, RunState,
    default_container, log_targets, tail_for,
};
use crate::rules::Kind;

// Rows of the screen that are not the log body: header, tabs, two rules, the `$` line, the key
// line and the block's own two borders.
const LOG_CHROME_ROWS: u16 = 8;

pub enum LogState {
    Reading,
    NotStarted,
    Ready(LogBuffer),
    Failed(Failure),
}

// One container of a read of all.
#[derive(Clone, Debug, PartialEq)]
pub enum SourceState {
    Reading,
    NotStarted,
    Over,
    Failed(Failure),
}

pub enum LogEvent {
    Open,
    Lines(LogBuffer),
    // One container of a read of all, by its place in `targets`.
    Over(usize, Result<(), Failure>),
    End(Result<(), Failure>),
    // The server gave no log, which can also happen when a quiet one is opened again.
    Refused(Failure),
}

#[derive(Clone, Debug, PartialEq)]
pub enum EndReason {
    PodDeleted,
    PodMadeAgain,
    Restarted,
    Exited(i32),
    Dropped,
    AllStopped,
    OneRestarted,
    // Whose log failed, while the others have stopped.
    SomeFailed(String),
    Denied,
    Refused(String),
}

impl EndReason {
    // A deleted pod has nothing left to read and a 403 does not fix itself; every other end may be
    // followed by a new run.
    pub fn can_resume(&self) -> bool {
        !matches!(self, Self::PodDeleted | Self::Denied)
    }

    pub fn text(&self) -> String {
        match self {
            Self::PodDeleted => "the pod was deleted".into(),
            Self::PodMadeAgain => "the pod was deleted and made again".into(),
            Self::Restarted => "the container restarted".into(),
            Self::Exited(code) => format!("the container exited with code {code}"),
            Self::Dropped => "the connection to the API server dropped".into(),
            Self::AllStopped => "every container has stopped".into(),
            Self::OneRestarted => "a container restarted".into(),
            Self::SomeFailed(whose) => format!("{whose} failed, the others have stopped"),
            Self::Denied => "you may not read this log any more (get pods/log)".into(),
            Self::Refused(why) => why.clone(),
        }
    }
}

// How far back a read goes, counted from the moment it is asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LogWindow {
    #[default]
    All,
    FiveMinutes,
    QuarterHour,
    Hour,
    Day,
}

impl LogWindow {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::FiveMinutes,
            Self::FiveMinutes => Self::QuarterHour,
            Self::QuarterHour => Self::Hour,
            Self::Hour => Self::Day,
            Self::Day => Self::All,
        }
    }

    pub fn seconds(self) -> Option<i64> {
        match self {
            Self::All => None,
            Self::FiveMinutes => Some(300),
            Self::QuarterHour => Some(900),
            Self::Hour => Some(3600),
            Self::Day => Some(86400),
        }
    }

    // As `kubectl logs --since` takes it.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::FiveMinutes => Some("5m"),
            Self::QuarterHour => Some("15m"),
            Self::Hour => Some("1h"),
            Self::Day => Some("24h"),
        }
    }
}

pub struct LogView {
    pub namespace: String,
    pub pod: String,
    // Of the pod this read is about; a pod made again has another one.
    pub uid: Option<String>,
    pub targets: Vec<LogTarget>,
    pub current: usize,
    // Every container is read at once; `current` is then only the one to go back to.
    pub all: bool,
    // One for each of `targets`; empty unless all are read.
    pub sources: Vec<SourceState>,
    pub previous: bool,
    pub state: LogState,
    // Lines hidden below the window; 0 is the newest line.
    pub from_end: usize,
    pub picker: Option<usize>,
    pub id: u64,
    // A running container's current run is followed; any other read ends by itself.
    pub live: bool,
    pub follow: bool,
    pub ended: bool,
    // The stream failed in the middle, which is a dropped connection whatever the pod says.
    pub broke: bool,
    // Why it broke, when the server refused to go on.
    pub refused: Option<Failure>,
    pub search: Search,
    // The lines the search finds, numbered as `Search.line`. Kept, because looking through a full
    // buffer can take over 0.1 s, too long for each draw.
    pub matches: Vec<u64>,
    // The time of each line is shown. Stays over another read, ends with the view.
    pub stamps: bool,
    // Stays over another read, ends with the view.
    pub window: LogWindow,
}

pub struct LogRequest {
    pub id: u64,
    pub spec: LogSpec,
    // The other containers of a read of all.
    pub others: Vec<LogSpec>,
}

impl LogView {
    pub fn target(&self) -> &LogTarget {
        &self.targets[self.current]
    }

    // A 403 does not fix itself, so it never offers another try.
    pub fn can_retry(&self) -> bool {
        matches!(&self.state, LogState::Failed(f) if f.kind != ApiFailure::Denied)
    }

    pub fn can_pick(&self) -> bool {
        self.targets.len() > 1
    }

    pub fn can_all(&self) -> bool {
        (2..=LOG_STREAMS_MAX).contains(&self.targets.len())
    }

    // The pod may have been made again with other containers. A read of one goes on with its own.
    fn take_targets(&mut self, fresh: Vec<LogTarget>) {
        let same = fresh.iter().position(|t| t.name == self.target().name);
        let others = !self.all && same.is_none() && fresh.len() != self.targets.len();
        if fresh.is_empty() || others {
            return;
        }
        self.current = same.unwrap_or(self.current.min(fresh.len() - 1));
        self.targets = fresh;
        self.all &= self.can_all();
    }

    pub fn is_made_again(&self, now: &Pod) -> bool {
        self.uid != now.metadata.uid
    }

    // The row of the container list that is shown now. The first one is that of all containers.
    pub fn picked_row(&self) -> usize {
        if self.all { 0 } else { self.current + 1 }
    }

    // The containers this read is about that have a log, by their place in `targets`.
    fn readable(&self) -> Vec<usize> {
        if !self.all {
            let reads = self.previous || self.target().has_run();
            return Vec::from_iter(reads.then_some(self.current));
        }
        let all = self.targets.iter().enumerate();
        all.filter(|(_, t)| t.has_run()).map(|(i, _)| i).collect()
    }

    fn is_live(&self, source: usize) -> bool {
        self.targets[source].state == RunState::Running && !self.previous
    }

    fn spec(&self, source: usize) -> LogSpec {
        LogSpec {
            namespace: self.namespace.clone(),
            pod: self.pod.clone(),
            container: self.targets[source].name.clone(),
            previous: self.previous,
            follow: self.is_live(source),
            since: self.window.seconds(),
            tail: self.tail(),
            source,
            run: self.targets[source].run.clone(),
        }
    }

    // Lines of the first read of each container.
    pub fn tail(&self) -> i64 {
        tail_for(if self.all { self.targets.len() } else { 1 })
    }

    // A followed stream that ended, or any read that broke part-way: the screen says so.
    pub fn stream_over(&self) -> bool {
        self.ended && (self.live || self.broke || self.failed().next().is_some())
    }

    fn failed(&self) -> impl Iterator<Item = usize> {
        let failed = |s: &SourceState| matches!(s, SourceState::Failed(_));
        let sources = self.sources.iter().enumerate();
        sources.filter(move |(_, s)| failed(s)).map(|(i, _)| i)
    }

    // The containers a closing line is about, the failed ones first. The end of one that had
    // finished before the read is no news.
    pub fn notable(&self) -> Vec<usize> {
        let is_news = |(i, s): &(usize, &SourceState)| match s {
            SourceState::Reading | SourceState::Failed(_) => false,
            SourceState::NotStarted => true,
            SourceState::Over => self.targets[*i].state == RunState::Running,
        };
        let sources = self.sources.iter().enumerate();
        let rest = sources.filter(is_news).map(|(i, _)| i);
        self.failed().chain(rest).collect()
    }

    pub fn has_note(&self) -> bool {
        self.previous || self.stream_over() || !self.notable().is_empty()
    }

    // Lines on screen: the buffer, plus the closing line of a previous run or an ended stream.
    pub fn shown_len(&self) -> usize {
        match &self.state {
            LogState::Ready(buffer) => buffer.lines().len() + usize::from(self.has_note()),
            _ => 0,
        }
    }

    pub fn can_follow(&self) -> bool {
        self.live && !self.ended && matches!(self.state, LogState::Ready(_))
    }

    // Looks for the search text from the line at `first` on, counted from the oldest one kept. The
    // matches above it are kept, and so is the current line.
    pub(super) fn find_from(&mut self, first: usize) {
        let LogState::Ready(buffer) = &self.state else {
            return self.matches.clear();
        };
        let finds = finder(&self.search.text);
        let kept = buffer.dropped()..buffer.dropped() + first as u64;
        let numbers = (buffer.dropped()..).zip(buffer.lines()).skip(first);
        let found = numbers.filter(|(_, line)| finds(line)).map(|(n, _)| n);
        self.matches.retain(|n| kept.contains(n));
        self.matches.extend(found);
        self.search.line = self.search.line.filter(|n| kept.contains(n));
    }

    pub fn dropped(&self) -> u64 {
        match &self.state {
            LogState::Ready(buffer) => buffer.dropped(),
            _ => 0,
        }
    }

    pub fn has_lines(&self) -> bool {
        matches!(&self.state, LogState::Ready(b) if !b.is_empty())
    }

    // The first of the lines on screen, counted from the oldest one kept.
    pub fn top(&self, rows: usize) -> usize {
        let room = self.shown_len().saturating_sub(rows);
        room.saturating_sub(self.from_end)
    }

    // A paused window stays on the same lines while new ones, or a closing line, come below it.
    fn keep_paused(&mut self, added: usize, rows: usize) {
        if !self.follow {
            let room = self.shown_len().saturating_sub(rows);
            self.from_end = (self.from_end + added).min(room);
        }
    }

    fn take_buffer(&mut self) -> LogBuffer {
        match std::mem::replace(&mut self.state, LogState::Reading) {
            LogState::Ready(buffer) => buffer,
            _ => LogBuffer::default(),
        }
    }

    fn take_lines(&mut self, lines: LogBuffer, rows: usize) {
        let top = self.top(rows);
        let mut buffer = self.take_buffer();
        let (first, below) = if self.all {
            merge_around(&mut buffer, lines, top)
        } else {
            let added = lines.lines().len();
            buffer.append(lines);
            (buffer.lines().len() - added, added)
        };
        self.state = LogState::Ready(buffer);
        self.find_from(first);
        self.keep_paused(below, rows);
    }

    fn begin(&mut self) -> Option<LogRequest> {
        self.from_end = 0;
        self.search.line = None;
        self.matches.clear();
        let readable = self.readable();
        let first = |t: &LogTarget| match t.has_run() {
            true => SourceState::Reading,
            false => SourceState::NotStarted,
        };
        let read = self.targets.iter().filter(|_| self.all);
        self.sources = read.map(first).collect();
        self.live = readable.iter().any(|&source| self.is_live(source));
        (self.follow, self.ended, self.broke) = (true, false, false);
        self.refused = None;
        let mut specs = readable.into_iter().map(|source| self.spec(source));
        let Some(spec) = specs.next() else {
            self.state = LogState::NotStarted;
            return None;
        };
        let others = specs.collect();
        self.state = LogState::Reading;
        Some(LogRequest {
            id: self.id,
            spec,
            others,
        })
    }
}

// The first line that is new or moved, and how many of the new ones stand below the line at `top`.
// A container's lines keep their order, so that line is found again by how many of its own follow it.
fn merge_around(buffer: &mut LogBuffer, lines: LogBuffer, top: usize) -> (usize, usize) {
    let added = lines.lines().len();
    let Some(source) = buffer.origins().get(top).map(|o| o.source) else {
        return (buffer.merge(lines), added);
    };
    let is_own = |o: &&Origin| o.source == source;
    let own_after = buffer.origins()[top + 1..].iter().filter(is_own).count()
        + lines.origins().iter().filter(is_own).count();
    let was_below = buffer.lines().len() - top - 1;
    let first = buffer.merge(lines);
    let from_end = buffer.origins().iter().rev().enumerate();
    let mut own = from_end.filter(|(_, o)| is_own(o));
    // Without it the line fell off the top, and the window goes to the oldest one kept.
    let now_below = own.nth(own_after).map(|(i, _)| i);
    (first, now_below.map_or(added, |now| now - was_below))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RunStage {
    // The last one of its container, running or finished.
    Last,
    // Its container waits to start again. The server then gives this run with and without
    // `--previous`.
    BackOff,
    // Another run began after this read.
    Passed,
}

// The run that a read of one container shows, as the pod is now.
pub struct ShownRun {
    pub stage: RunStage,
    // How it ended, once the read is over.
    pub exit: Option<i32>,
}

pub fn shown_run(app: &App, view: &LogView) -> ShownRun {
    let read = view.target();
    let pod = pod_object(app, &view.namespace, &view.pod);
    let now = pod.and_then(|pod| log_targets(pod).into_iter().find(|t| t.name == read.name));
    let waits = |t: &LogTarget| t.state == RunState::Waiting;
    let has_new_id = |t: &LogTarget| t.run.is_some() && t.run != read.run;
    let is_other = |t: &LogTarget| has_new_id(t) || t.restarts > read.restarts;
    let stage = if now.as_ref().is_some_and(is_other) {
        RunStage::Passed
    } else if waits(read) || now.as_ref().is_some_and(waits) {
        RunStage::BackOff
    } else {
        RunStage::Last
    };
    let exit = if view.previous {
        read.last_exit
    } else if view.live {
        let same = now.filter(|_| view.ended && stage != RunStage::Passed);
        same.and_then(|t| t.stopped_with())
    } else {
        read.stopped_with()
    };
    ShownRun { stage, exit }
}

// The previous run exists only for a container that has restarted, and only the last run has one
// that the server still gives. A deleted pod has none to give. The way back stays, also for a pod
// made again or deleted.
pub fn offers_previous(app: &App, view: &LogView) -> bool {
    let has_previous = || {
        view.target().restarts > 0
            && pod_object(app, &view.namespace, &view.pod).is_some()
            && shown_run(app, view).stage == RunStage::Last
    };
    !view.all && (view.previous || has_previous())
}

// Another window is another read. A log that never was or a deleted pod has none to give, and a
// failed read is asked again with `r`.
pub fn offers_window(app: &App, view: &LogView) -> bool {
    matches!(view.state, LogState::Reading | LogState::Ready(_))
        && pod_object(app, &view.namespace, &view.pod).is_some()
}

// Why a followed stream is over, read from the pod as it is now.
pub fn end_reason(app: &App, view: &LogView) -> Option<EndReason> {
    if !view.stream_over() {
        return None;
    }
    let Some(pod) = pod_object(app, &view.namespace, &view.pod) else {
        return Some(EndReason::PodDeleted);
    };
    if view.broke {
        return Some(match &view.refused {
            Some(f) if f.kind == ApiFailure::Denied => EndReason::Denied,
            Some(f) => EndReason::Refused(f.text.clone()),
            None => EndReason::Dropped,
        });
    }
    if view.is_made_again(pod) {
        return Some(EndReason::PodMadeAgain);
    }
    if view.all {
        return Some(all_ended(view, &log_targets(pod)));
    }
    let run = shown_run(app, view);
    Some(match run.stage {
        RunStage::Passed => EndReason::Restarted,
        _ => run.exit.map_or(EndReason::Dropped, EndReason::Exited),
    })
}

// Only a container that was running was followed; what the others do is no reason.
fn all_ended(view: &LogView, now: &[LogTarget]) -> EndReason {
    let failed: Vec<_> = view.failed().collect();
    let followed = view.targets.iter().enumerate();
    let followed = followed.filter(|(i, t)| t.state == RunState::Running && !failed.contains(i));
    let pairs: Vec<_> = followed
        .map(|(_, old)| (old, now.iter().find(|t| t.name == old.name)))
        .collect();
    let restarted = |(old, now): &(&LogTarget, Option<&LogTarget>)| {
        now.is_some_and(|now| now.restarts > old.restarts)
    };
    let stopped = |(_, now): &(&LogTarget, Option<&LogTarget>)| {
        now.is_some_and(|now| now.stopped_with().is_some())
    };
    let over = |pair: &(&LogTarget, Option<&LogTarget>)| restarted(pair) || stopped(pair);
    let whose = match failed[..] {
        [] => None,
        [one] => Some(format!("the log of {}", view.targets[one].name)),
        _ => Some(format!("the logs of {} containers", failed.len())),
    };
    if let Some(whose) = whose.filter(|_| pairs.iter().all(over)) {
        EndReason::SomeFailed(whose)
    } else if pairs.iter().any(restarted) {
        EndReason::OneRestarted
    } else if pairs.iter().all(stopped) {
        EndReason::AllStopped
    } else {
        EndReason::Dropped
    }
}

// Whether the container has another run by now than the one a read that is not followed gave. From
// a previous run `p` leads to it.
fn has_newer_run(app: &App, view: &LogView) -> bool {
    let target = view.target();
    let is_newer = |now: &LogTarget| {
        now.name == target.name && now.has_run() && now.run.is_some() && now.run != target.run
    };
    let is_over = matches!(view.state, LogState::Ready(_) | LogState::NotStarted);
    is_over
        && !view.live
        && !view.previous
        && pod_object(app, &view.namespace, &view.pod)
            .is_some_and(|pod| log_targets(pod).iter().any(is_newer))
}

// Whether `r` reads again: after a failure or an end that another read may get past, and for a run
// that began since.
pub fn can_reread(app: &App, view: &LogView) -> bool {
    if view.can_retry() {
        return true;
    }
    if !view.all {
        return end_reason(app, view).map_or_else(|| has_newer_run(app, view), |r| r.can_resume());
    }
    let pod = pod_object(app, &view.namespace, &view.pod);
    let Some(now) = pod.map(log_targets) else {
        return false;
    };
    let is_worth_it = |(old, source): (&LogTarget, &SourceState)| match source {
        SourceState::Reading => false,
        SourceState::NotStarted => has_run_by(&now, &old.name),
        SourceState::Over => old.state == RunState::Running,
        SourceState::Failed(f) => f.kind != ApiFailure::Denied,
    };
    matches!(view.state, LogState::Ready(_) | LogState::NotStarted)
        && view.targets.iter().zip(&view.sources).any(is_worth_it)
}

pub fn has_run_by(now: &[LogTarget], name: &str) -> bool {
    now.iter().any(|t| t.name == name && t.has_run())
}

// A watch the server refused after its list was read. Its notice takes a row above the tab's body.
pub fn stale_failure(app: &App) -> Option<&Failure> {
    let denied = |f: &&Failure| f.kind == ApiFailure::Denied;
    let read = denied_nodes(app).is_none();
    let nodes = app.nodes_error.as_ref().filter(denied).filter(|_| read);
    let pods = app.pods_error.as_ref().filter(denied);
    match app.tab {
        Tab::Nodes => nodes,
        Tab::Pods => pods,
        Tab::Problems => pods.or(nodes),
        Tab::Overview | Tab::Analysis | Tab::Resources => None,
    }
}

pub fn log_rows(app: &App) -> usize {
    let login = u16::try_from(login_notice(app).len()).unwrap_or(u16::MAX);
    let notice = login.max(u16::from(stale_failure(app).is_some()));
    let taken = LOG_CHROME_ROWS + notice + u16::from(has_prompt(app));
    usize::from(app.height.saturating_sub(taken))
}

pub(super) fn selected_pod(app: &App) -> Option<(String, String)> {
    match app.tab {
        Tab::Pods => visible_pods(app)
            .get(app.selected)
            .map(|p| (p.namespace.clone(), p.name.clone())),
        Tab::Problems => {
            let f = app.problems.findings.get(app.selected)?;
            let namespace = f.namespace.clone().filter(|_| f.kind == Kind::Pod)?;
            Some((namespace, f.name.clone()))
        }
        _ => None,
    }
}

pub fn pod_object<'a>(app: &'a App, namespace: &str, name: &str) -> Option<&'a Pod> {
    let is = |p: &&Pod| {
        p.metadata.namespace.as_deref() == Some(namespace)
            && p.metadata.name.as_deref() == Some(name)
    };
    app.pod_objs.iter().find(is)
}

pub fn open_log(app: &mut App) {
    let Some((namespace, pod)) = selected_pod(app) else {
        return;
    };
    let Some(object) = pod_object(app, &namespace, &pod) else {
        return;
    };
    let (targets, uid) = (log_targets(object), object.metadata.uid.clone());
    let Some(current) = default_container(&targets) else {
        return;
    };
    app.log_ids += 1;
    let mut view = LogView {
        namespace,
        pod,
        uid,
        targets,
        current,
        all: false,
        sources: Vec::new(),
        previous: false,
        state: LogState::Reading,
        from_end: 0,
        picker: None,
        id: app.log_ids,
        live: false,
        follow: true,
        ended: false,
        broke: false,
        refused: None,
        search: Search::default(),
        matches: Vec::new(),
        stamps: false,
        window: LogWindow::default(),
    };
    app.log_request = view.begin();
    app.log = Some(view);
}

pub fn apply_log(app: &mut App, id: u64, event: LogEvent) {
    let rows = log_rows(app);
    let Some(view) = app.log.as_mut().filter(|v| v.id == id) else {
        return;
    };
    let had_note = view.has_note();
    match event {
        LogEvent::Open => {
            let buffer = view.take_buffer();
            view.state = LogState::Ready(buffer);
        }
        LogEvent::Lines(lines) if lines.is_empty() && matches!(view.state, LogState::Reading) => {}
        LogEvent::Lines(lines) => {
            view.take_lines(lines, rows);
        }
        LogEvent::Over(source, result) => {
            if let Some(state) = view.sources.get_mut(source) {
                *state = result.map_or_else(SourceState::Failed, |()| SourceState::Over);
            }
        }
        LogEvent::End(Ok(())) => {
            let buffer = view.take_buffer();
            (view.state, view.ended) = (LogState::Ready(buffer), true);
        }
        // One of several containers opens the view, so without a line another one may have failed.
        LogEvent::End(Err(_)) if matches!(&view.state, LogState::Ready(b) if !view.all || !b.is_empty()) =>
        {
            (view.ended, view.broke) = (true, true);
        }
        LogEvent::Refused(failure) if matches!(&view.state, LogState::Ready(b) if !view.all || !b.is_empty()) =>
        {
            (view.ended, view.broke, view.refused) = (true, true, Some(failure));
        }
        LogEvent::End(Err(failure)) | LogEvent::Refused(failure) => {
            view.state = LogState::Failed(failure);
        }
    }
    if !had_note && view.has_note() {
        view.keep_paused(1, rows);
    }
}

pub fn close_log(app: &mut App) {
    match app.log.as_mut() {
        Some(view) if view.picker.is_some() => view.picker = None,
        _ => app.log = None,
    }
}

// Every new read starts from the pod as it is now, so restarts and states are not those of the first look.
fn restart(app: &mut App, change: impl FnOnce(&mut LogView)) {
    app.log_ids += 1;
    let id = app.log_ids;
    let fresh = app
        .log
        .as_ref()
        .and_then(|v| pod_object(app, &v.namespace, &v.pod))
        .map(|pod| (log_targets(pod), pod.metadata.uid.clone()));
    if let Some(view) = app.log.as_mut() {
        change(view);
        if let Some((targets, uid)) = fresh {
            view.uid = uid;
            view.take_targets(targets);
        }
        view.id = id;
        app.log_request = view.begin();
    }
}

// After a new login. A log with lines keeps them until `r`: the new login may be refused too.
pub(super) fn resume_log(app: &mut App) {
    let of_login = |v: &LogView| matches!(&v.state, LogState::Failed(f) if f.waits_for_login());
    if app.log.as_ref().is_some_and(of_login) {
        // The containers may be others by now.
        restart(app, |view| view.picker = None);
    }
}

pub fn log_key(app: &mut App, code: KeyCode) {
    let rows = log_rows(app);
    let can_reread = app.log.as_ref().is_some_and(|v| can_reread(app, v));
    let can_window = app.log.as_ref().is_some_and(|v| offers_window(app, v));
    let can_previous = app.log.as_ref().is_some_and(|v| offers_previous(app, v));
    let Some(view) = app.log.as_mut() else { return };
    if let Some(at) = view.picker {
        return picker_key(app, code, at);
    }
    let room = view.shown_len().saturating_sub(rows);
    match code {
        KeyCode::Char('k') | KeyCode::Up => scroll_up(view, (view.from_end + 1).min(room)),
        KeyCode::Char('j') | KeyCode::Down => view.from_end = view.from_end.saturating_sub(1),
        KeyCode::Char('g') => scroll_up(view, room),
        KeyCode::Char('G') => (view.from_end, view.follow) = (0, true),
        KeyCode::Char('f') if view.can_follow() => {
            view.follow = !view.follow;
            if view.follow {
                view.from_end = 0;
            }
        }
        KeyCode::Char('/') if view.has_lines() => keep_top(app, |app| app.typing = true),
        KeyCode::Char('T') if view.has_lines() => view.stamps = !view.stamps,
        KeyCode::Char('S') if can_window => restart(app, |v| v.window = v.window.next()),
        KeyCode::Char('n') => step_match(app, true),
        KeyCode::Char('N') => step_match(app, false),
        KeyCode::Char('p') if can_previous => restart(app, |v| v.previous = !v.previous),
        KeyCode::Char('c') if view.can_pick() => view.picker = Some(view.picked_row()),
        KeyCode::Char('r') if can_reread => restart(app, |_| {}),
        _ => {}
    }
}

// Scrolling up pauses following, but only when there was somewhere to go.
fn scroll_up(view: &mut LogView, to: usize) {
    if to > view.from_end {
        (view.from_end, view.follow) = (to, false);
    }
}

// The search prompt takes a row or gives it back. A paused window keeps its first line; one that
// follows keeps its last.
pub(super) fn keep_top(app: &mut App, change: impl FnOnce(&mut App)) {
    let rows = log_rows(app);
    let top = app.log.as_ref().map(|v| v.top(rows));
    change(app);
    let rows = log_rows(app);
    if let (Some(view), Some(top)) = (app.log.as_mut().filter(|v| !v.follow), top) {
        view.from_end = view.shown_len().saturating_sub(rows).saturating_sub(top);
    }
}

// From the current line, or from the top of the window without one. A match that is not on screen
// is put in the middle.
pub(super) fn go_to_match(view: &mut LogView, rows: usize, forward: bool) {
    let (dropped, top) = (view.dropped(), view.top(rows));
    let current = view.search.line.filter(|&line| line >= dropped);
    let from = step_from(current, dropped + top as u64, forward);
    let Some(line) = next_match(&view.matches, from, forward) else {
        view.search.line = None;
        return;
    };
    (view.search.line, view.follow) = (Some(line), false);
    let at = usize::try_from(line - dropped).unwrap_or(usize::MAX);
    if !(top..top + rows).contains(&at) {
        let room = view.shown_len().saturating_sub(rows);
        view.from_end = room.saturating_sub(at.saturating_sub(rows / 2));
    }
}

fn picker_key(app: &mut App, code: KeyCode, at: usize) {
    let Some(view) = app.log.as_mut() else { return };
    let len = view.targets.len() + 1;
    match code {
        KeyCode::Char('j') | KeyCode::Down => view.picker = Some(moved(at, len, 1)),
        KeyCode::Char('k') | KeyCode::Up => view.picker = Some(moved(at, len, -1)),
        KeyCode::Char('g') => view.picker = Some(0),
        KeyCode::Char('G') => view.picker = Some(len - 1),
        KeyCode::Enter if at > 0 || view.can_all() => restart(app, |v| {
            (v.all, v.previous, v.picker) = (at == 0, false, None);
            v.current = at.checked_sub(1).unwrap_or(v.current);
        }),
        _ => {}
    }
}
