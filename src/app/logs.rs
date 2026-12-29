use k8s_openapi::api::core::v1::Pod;
use ratatui::crossterm::event::KeyCode;

use super::login::login_notice;
use super::search::{Search, finder, has_prompt, next_match, step_from, step_match};
use super::{App, Tab, moved, visible_pods};
use crate::k8s::{
    ApiFailure, Failure, LogBuffer, LogSpec, LogTarget, RunState, default_container, log_targets,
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

pub enum LogEvent {
    Open,
    Lines(LogBuffer),
    End(Result<(), Failure>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EndReason {
    PodDeleted,
    Restarted,
    Exited(i32),
    Dropped,
}

impl EndReason {
    // A deleted pod has nothing left to read; every other end may be followed by a new run.
    pub fn can_resume(self) -> bool {
        self != Self::PodDeleted
    }

    pub fn text(self) -> String {
        match self {
            Self::PodDeleted => "the pod was deleted".into(),
            Self::Restarted => "the container restarted".into(),
            Self::Exited(code) => format!("the container exited with code {code}"),
            Self::Dropped => "the connection to the API server dropped".into(),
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
    pub targets: Vec<LogTarget>,
    pub current: usize,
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
}

impl LogView {
    pub fn target(&self) -> &LogTarget {
        &self.targets[self.current]
    }

    // The previous run exists only for a container that has restarted. A pod made again has none, but
    // the way back from it stays.
    pub fn can_previous(&self) -> bool {
        self.previous || self.target().restarts > 0
    }

    // A 403 does not fix itself, so it never offers another try.
    pub fn can_retry(&self) -> bool {
        matches!(&self.state, LogState::Failed(f) if f.kind != ApiFailure::Denied)
    }

    pub fn can_pick(&self) -> bool {
        self.targets.len() > 1
    }

    // A container that never ran has no log; one that is waiting after a crash still has the last run's.
    fn never_ran(&self) -> bool {
        let t = self.target();
        t.state == RunState::Waiting && t.restarts == 0 && !self.previous
    }

    // A followed stream that ended, or any read that broke part-way: the screen says so.
    pub fn stream_over(&self) -> bool {
        self.ended && (self.live || self.broke)
    }

    pub fn has_note(&self) -> bool {
        self.previous || self.stream_over()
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

    // Looks for the search text in the newest `count` lines; the matches in older ones are kept.
    pub(super) fn find_in_newest(&mut self, count: usize) {
        let LogState::Ready(buffer) = &self.state else {
            return self.matches.clear();
        };
        let finds = finder(&self.search.text);
        let old = buffer.lines().len().saturating_sub(count);
        let numbers = (buffer.dropped()..).zip(buffer.lines()).skip(old);
        let found = numbers.filter(|(_, line)| finds(line)).map(|(n, _)| n);
        self.matches.retain(|&n| n >= buffer.dropped());
        self.matches.extend(found);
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

    fn take_buffer(&mut self) -> LogBuffer {
        match std::mem::replace(&mut self.state, LogState::Reading) {
            LogState::Ready(buffer) => buffer,
            _ => LogBuffer::default(),
        }
    }

    fn begin(&mut self) -> Option<LogRequest> {
        self.from_end = 0;
        self.search.line = None;
        self.matches.clear();
        self.live = self.target().state == RunState::Running && !self.previous;
        (self.follow, self.ended, self.broke) = (true, false, false);
        if self.never_ran() {
            self.state = LogState::NotStarted;
            return None;
        }
        self.state = LogState::Reading;
        Some(LogRequest {
            id: self.id,
            spec: LogSpec {
                namespace: self.namespace.clone(),
                pod: self.pod.clone(),
                container: self.target().name.clone(),
                previous: self.previous,
                follow: self.live,
                since: self.window.seconds(),
            },
        })
    }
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
        return Some(EndReason::Dropped);
    }
    let name = &view.target().name;
    let now = log_targets(pod).into_iter().find(|t| &t.name == name);
    Some(match now {
        Some(t) if t.restarts > view.target().restarts => EndReason::Restarted,
        Some(LogTarget {
            state: RunState::Ended(code),
            ..
        }) => EndReason::Exited(code),
        _ => EndReason::Dropped,
    })
}

// A watch the server refused after the first load worked. Its notice takes a row above the tab's body.
pub fn stale_failure(app: &App) -> Option<&Failure> {
    let denied = |f: &&Failure| f.kind == ApiFailure::Denied;
    let nodes = app.nodes_error.as_ref().filter(denied);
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
    let targets = pod_object(app, &namespace, &pod).map(log_targets);
    let Some((targets, current)) = targets.and_then(|t| Some((t.clone(), default_container(&t)?)))
    else {
        return;
    };
    app.log_ids += 1;
    let mut view = LogView {
        namespace,
        pod,
        targets,
        current,
        previous: false,
        state: LogState::Reading,
        from_end: 0,
        picker: None,
        id: app.log_ids,
        live: false,
        follow: true,
        ended: false,
        broke: false,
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
    match event {
        LogEvent::Open => {
            let buffer = view.take_buffer();
            view.state = LogState::Ready(buffer);
        }
        LogEvent::Lines(lines) if lines.is_empty() && matches!(view.state, LogState::Reading) => {}
        LogEvent::Lines(lines) => {
            let added = lines.lines().len();
            let mut buffer = view.take_buffer();
            buffer.append(lines);
            view.state = LogState::Ready(buffer);
            view.find_in_newest(added);
            // A paused window stays on the same lines while new ones arrive below it.
            if !view.follow {
                let room = view.shown_len().saturating_sub(rows);
                view.from_end = (view.from_end + added).min(room);
            }
        }
        LogEvent::End(Ok(())) => {
            let buffer = view.take_buffer();
            (view.state, view.ended) = (LogState::Ready(buffer), true);
        }
        LogEvent::End(Err(_)) if matches!(view.state, LogState::Ready(_)) => {
            (view.ended, view.broke) = (true, true);
        }
        LogEvent::End(Err(failure)) => view.state = LogState::Failed(failure),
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
        .map(log_targets);
    if let Some(view) = app.log.as_mut() {
        if let Some(targets) = fresh.filter(|t| t.len() == view.targets.len()) {
            view.targets = targets;
        }
        change(view);
        view.id = id;
        app.log_request = view.begin();
    }
}

pub fn log_key(app: &mut App, code: KeyCode) {
    let rows = log_rows(app);
    let can_resume = app
        .log
        .as_ref()
        .is_some_and(|v| end_reason(app, v).is_some_and(EndReason::can_resume));
    let can_window = app.log.as_ref().is_some_and(|v| offers_window(app, v));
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
        KeyCode::Char('p') if view.can_previous() => restart(app, |v| v.previous = !v.previous),
        KeyCode::Char('c') if view.can_pick() => view.picker = Some(view.current),
        KeyCode::Char('r') if view.can_retry() || can_resume => restart(app, |_| {}),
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
    let len = view.targets.len();
    match code {
        KeyCode::Char('j') | KeyCode::Down => view.picker = Some(moved(at, len, 1)),
        KeyCode::Char('k') | KeyCode::Up => view.picker = Some(moved(at, len, -1)),
        KeyCode::Char('g') => view.picker = Some(0),
        KeyCode::Char('G') => view.picker = Some(len - 1),
        KeyCode::Enter => restart(app, |v| {
            (v.current, v.previous, v.picker) = (at, false, None);
        }),
        _ => {}
    }
}
