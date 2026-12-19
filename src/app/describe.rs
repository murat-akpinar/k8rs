use k8s_openapi::api::core::v1::{Event, Node, Pod};
use k8s_openapi::jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;

use super::logs::selected_pod;
use super::{App, Tab, log_rows, pod_object};
use crate::describe::{Describe, describe_node, describe_pod};
use crate::k8s::{Failure, KindUpdate, apply_update, trim_events};
use crate::rules::Kind;

#[derive(Clone, Debug, PartialEq)]
pub enum Subject {
    Pod { namespace: String, name: String },
    Node { name: String },
}

impl Subject {
    pub fn name(&self) -> &str {
        match self {
            Self::Pod { name, .. } | Self::Node { name } => name,
        }
    }

    // The events of this object: a pod by its uid; a node by kind and name, because kubelet
    // writes some node events with no uid at all.
    pub fn event_selector(&self, uid: &str) -> String {
        match self {
            Self::Pod { .. } => format!("involvedObject.uid={uid}"),
            Self::Node { name } => format!("involvedObject.kind=Node,involvedObject.name={name}"),
        }
    }

    // Node events are written in `default`.
    pub fn event_namespace(&self) -> &str {
        match self {
            Self::Pod { namespace, .. } => namespace,
            Self::Node { .. } => "default",
        }
    }

    pub fn yaml_command(&self) -> String {
        match self {
            Self::Pod { namespace, name } => {
                format!("kubectl get pod {name} -n {namespace} -o yaml")
            }
            Self::Node { name } => format!("kubectl get node {name} -o yaml"),
        }
    }

    pub fn command(&self) -> String {
        match self {
            Self::Pod { namespace, name } => format!("kubectl describe pod {name} -n {namespace}"),
            Self::Node { name } => format!("kubectl describe node {name}"),
        }
    }
}

pub enum Object {
    Pod(Box<Pod>),
    Node(Box<Node>),
}

pub enum EventsState {
    Reading,
    Ready,
    Failed(Failure),
}

pub struct DescribeView {
    pub id: u64,
    pub subject: Subject,
    pub object: Option<Object>,
    pub object_error: Option<Failure>,
    pub events: Vec<Event>,
    pub events_state: EventsState,
    pub deleted: bool,
    pub top: usize,
}

pub struct DescribeRequest {
    pub id: u64,
    pub subject: Subject,
    pub uid: String,
}

pub enum DescribeEvent {
    Object(Box<KindUpdate<Object>>),
    Events(Box<KindUpdate<Event>>),
}

// What the view shows now; pure, so keys and drawing agree on its length.
pub fn describe_of(app: &App, view: &DescribeView, now: Timestamp) -> Option<Describe> {
    match (&view.object, &view.subject) {
        (Some(Object::Pod(pod)), _) => Some(describe_pod(pod, &view.events, now)),
        (Some(Object::Node(node)), Subject::Node { name }) => {
            // A pod list that is one namespace cannot say how many pods a node has.
            let on = |p: &&Pod| p.spec.as_ref().and_then(|s| s.node_name.as_deref()) == Some(name);
            let count = app
                .fallback
                .is_none()
                .then(|| app.pod_objs.iter().filter(on).count());
            Some(describe_node(node, count, &view.events, now))
        }
        _ => None,
    }
}

// Lines the view takes: a blank line between sections, a title for a named one, then the
// Events heading and, when there are events, their header and rows.
pub fn line_count(d: &Describe, events: &EventsState) -> usize {
    let sections: usize = d
        .sections
        .iter()
        .enumerate()
        .map(|(i, (title, rows))| usize::from(i > 0) + usize::from(!title.is_empty()) + rows.len())
        .sum();
    let table = match events {
        EventsState::Ready if !d.events.is_empty() => 1 + d.events.len(),
        _ => 0,
    };
    sections + 2 + table
}

fn node_subject(app: &App) -> Option<Subject> {
    let name = match app.tab {
        Tab::Nodes => app.nodes.get(app.selected)?.name.clone(),
        Tab::Problems => {
            let f = app.problems.findings.get(app.selected)?;
            (f.kind == Kind::Node).then(|| f.name.clone())?
        }
        _ => return None,
    };
    Some(Subject::Node { name })
}

pub(super) fn subject_and_uid(app: &App) -> Option<(Subject, String)> {
    let subject = match selected_pod(app) {
        Some((namespace, name)) => Subject::Pod { namespace, name },
        None => node_subject(app)?,
    };
    let uid = match &subject {
        Subject::Pod { namespace, name } => pod_object(app, namespace, name)?.metadata.uid.clone(),
        Subject::Node { name } => {
            let is = |n: &&Node| n.metadata.name.as_deref() == Some(name);
            app.node_objs.iter().find(is)?.metadata.uid.clone()
        }
    };
    Some((subject, uid.unwrap_or_default()))
}

pub fn open_describe(app: &mut App) {
    let Some((subject, uid)) = subject_and_uid(app) else {
        return;
    };
    // An empty uid would select the events of every object.
    if uid.is_empty() && matches!(subject, Subject::Pod { .. }) {
        return;
    }
    app.describe_ids += 1;
    let id = app.describe_ids;
    app.describe_request = Some(DescribeRequest {
        id,
        subject: subject.clone(),
        uid,
    });
    app.describe = Some(DescribeView {
        id,
        subject,
        object: None,
        object_error: None,
        events: Vec::new(),
        events_state: EventsState::Reading,
        deleted: false,
        top: 0,
    });
}

fn apply_object(view: &mut DescribeView, update: KindUpdate<Object>) {
    match update {
        KindUpdate::Listed(mut found) => {
            view.deleted = found.is_empty();
            view.object = found.pop().or(view.object.take());
            view.object_error = None;
        }
        KindUpdate::Applied(object) => (view.object, view.deleted) = (Some(object), false),
        KindUpdate::Deleted(_) => view.deleted = true,
        KindUpdate::Failed(failure) => view.object_error = Some(failure),
    }
}

fn apply_events(view: &mut DescribeView, update: KindUpdate<Event>) {
    let listed = matches!(update, KindUpdate::Listed(_));
    let by_name = |a: &Event, b: &Event| a.metadata.name.cmp(&b.metadata.name);
    match apply_update(&mut view.events, update, by_name) {
        Some(failure) => view.events_state = EventsState::Failed(failure),
        None if listed => view.events_state = EventsState::Ready,
        None => {}
    }
    trim_events(&mut view.events);
}

pub fn apply_describe(app: &mut App, id: u64, event: DescribeEvent) {
    let Some(view) = app.describe.as_mut().filter(|v| v.id == id) else {
        return;
    };
    match event {
        DescribeEvent::Object(update) => apply_object(view, *update),
        DescribeEvent::Events(update) => apply_events(view, *update),
    }
}

pub fn close_describe(app: &mut App) {
    app.describe = None;
}

fn max_top(app: &App, view: &DescribeView) -> usize {
    let lines = describe_of(app, view, app.now).map_or(0, |d| line_count(&d, &view.events_state));
    lines.saturating_sub(log_rows(app))
}

pub fn describe_key(app: &mut App, code: KeyCode) {
    let Some(view) = app.describe.as_ref() else {
        return;
    };
    let max = max_top(app, view);
    let Some(view) = app.describe.as_mut() else {
        return;
    };
    let top = view.top.min(max);
    view.top = match code {
        KeyCode::Char('j') | KeyCode::Down => (top + 1).min(max),
        KeyCode::Char('k') | KeyCode::Up => top.saturating_sub(1),
        KeyCode::Char('g') => 0,
        KeyCode::Char('G') => max,
        _ => top,
    };
}
