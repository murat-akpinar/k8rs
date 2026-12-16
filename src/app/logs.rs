use k8s_openapi::api::core::v1::Pod;
use ratatui::crossterm::event::KeyCode;

use super::{App, Tab, moved, visible_pods};
use crate::k8s::{
    ApiFailure, Failure, LogBuffer, LogTarget, RunState, default_container, log_targets,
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
}

pub struct LogRequest {
    pub id: u64,
    pub namespace: String,
    pub pod: String,
    pub container: String,
    pub previous: bool,
}

impl LogView {
    pub fn target(&self) -> &LogTarget {
        &self.targets[self.current]
    }

    // The previous run exists only for a container that has restarted.
    pub fn can_previous(&self) -> bool {
        self.target().restarts > 0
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

    // Lines on screen: the buffer, plus the closing line of a previous run.
    pub fn shown_len(&self) -> usize {
        match &self.state {
            LogState::Ready(buffer) => buffer.lines().len() + usize::from(self.previous),
            _ => 0,
        }
    }

    fn begin(&mut self) -> Option<LogRequest> {
        self.from_end = 0;
        if self.never_ran() {
            self.state = LogState::NotStarted;
            return None;
        }
        self.state = LogState::Reading;
        Some(LogRequest {
            id: self.id,
            namespace: self.namespace.clone(),
            pod: self.pod.clone(),
            container: self.target().name.clone(),
            previous: self.previous,
        })
    }
}

pub fn log_rows(app: &App) -> usize {
    usize::from(app.height.saturating_sub(LOG_CHROME_ROWS))
}

fn selected_pod(app: &App) -> Option<(String, String)> {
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
    };
    app.log_request = view.begin();
    app.log = Some(view);
}

pub fn apply_log(app: &mut App, id: u64, result: Result<LogBuffer, Failure>) {
    if let Some(view) = app.log.as_mut().filter(|v| v.id == id) {
        view.state = match result {
            Ok(buffer) => LogState::Ready(buffer),
            Err(failure) => LogState::Failed(failure),
        };
    }
}

pub fn close_log(app: &mut App) {
    match app.log.as_mut() {
        Some(view) if view.picker.is_some() => view.picker = None,
        _ => app.log = None,
    }
}

fn restart(app: &mut App, change: impl FnOnce(&mut LogView)) {
    app.log_ids += 1;
    let id = app.log_ids;
    if let Some(view) = app.log.as_mut() {
        change(view);
        view.id = id;
        app.log_request = view.begin();
    }
}

pub fn log_key(app: &mut App, code: KeyCode) {
    let rows = log_rows(app);
    let Some(view) = app.log.as_mut() else { return };
    if let Some(at) = view.picker {
        return picker_key(app, code, at);
    }
    let room = view.shown_len().saturating_sub(rows);
    match code {
        KeyCode::Char('k') | KeyCode::Up => view.from_end = (view.from_end + 1).min(room),
        KeyCode::Char('j') | KeyCode::Down => view.from_end = view.from_end.saturating_sub(1),
        KeyCode::Char('g') => view.from_end = room,
        KeyCode::Char('G') => view.from_end = 0,
        KeyCode::Char('p') if view.can_previous() => restart(app, |v| v.previous = !v.previous),
        KeyCode::Char('c') if view.can_pick() => view.picker = Some(view.current),
        KeyCode::Char('r') if view.can_retry() => restart(app, |_| {}),
        _ => {}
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
