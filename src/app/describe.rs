use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{Event, Node, PersistentVolumeClaim, Pod, Service};
use k8s_openapi::api::networking::v1::{Ingress, NetworkPolicy};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::jiff::Timestamp;
use kube::core::DynamicObject;
use ratatui::crossterm::event::KeyCode;
use ratatui::text::Span;

use super::logs::selected_pod;
use super::search::{Search, matching_lines, next_match, step_from, step_match};
use super::{App, Tab, entry, log_rows, pod_object, pods_known, visible_nodes, visible_rows};
use crate::describe::{
    Describe, EventRow, KEY_WIDTH, RULE_WIDTH, describe_configmap, describe_cronjob,
    describe_daemonset, describe_deployment, describe_gateway_api, describe_hpa, describe_ingress,
    describe_job, describe_network_policy, describe_node, describe_pod, describe_pvc,
    describe_service, describe_statefulset, pods_of_job, policies_section, used_by_section, wrap,
};
use crate::k8s::{
    ApiFailure, ConfigMapKeys, Failure, GatewayKind, KindId, KindUpdate, ReportList, ShellCommand,
    Used, apply_update, named_command, pods_using, strip_control, trim_events,
};
use crate::rules::Kind;
use crate::ui::fit_text;

const INDENT: &str = " ";
// What is under a row of the events table.
const BELOW: &str = "    ";
// Room for `59m59s (x9999)`: an age that grows must not move the lines under the reader.
const AGE_ROOM: usize = 16;
const TYPE_WIDTH: usize = 8;
const COLUMN_GAP: usize = 2;
// The longest name of Kubernetes' own controllers fits; a provisioner's can be 98 characters.
const FROM_MAX: usize = 28;

#[derive(Clone, Debug, PartialEq)]
pub enum Subject {
    Pod {
        namespace: String,
        name: String,
    },
    Node {
        name: String,
    },
    // A Resources row: its objects are found by kind and name, not by uid.
    // A cluster-wide kind has no namespace.
    Kind {
        kind: KindId,
        namespace: Option<String>,
        name: String,
    },
}

// The API kind of a Resources kind, as `involvedObject.kind` and the title name it.
pub(super) fn api_kind(id: KindId) -> &'static str {
    match id {
        KindId::Deployment => "Deployment",
        KindId::StatefulSet => "StatefulSet",
        KindId::DaemonSet => "DaemonSet",
        KindId::Job => "Job",
        KindId::CronJob => "CronJob",
        KindId::Hpa => "HorizontalPodAutoscaler",
        KindId::Service => "Service",
        KindId::Ingress => "Ingress",
        KindId::IngressClass => "IngressClass",
        KindId::NetworkPolicy => "NetworkPolicy",
        KindId::GatewayClass => GatewayKind::Class.api_kind(),
        KindId::Gateway => GatewayKind::Gateway.api_kind(),
        KindId::HttpRoute => GatewayKind::Route.api_kind(),
        KindId::Pvc => "PersistentVolumeClaim",
        KindId::Pv => "PersistentVolume",
        KindId::StorageClass => "StorageClass",
        KindId::ConfigMap => "ConfigMap",
        KindId::ServiceAccount => "ServiceAccount",
        KindId::Role => "Role",
        KindId::RoleBinding => "RoleBinding",
        KindId::ClusterRole => "ClusterRole",
        KindId::ClusterRoleBinding => "ClusterRoleBinding",
        KindId::Event => "Event",
    }
}

impl Subject {
    pub fn name(&self) -> &str {
        match self {
            Self::Pod { name, .. } | Self::Node { name } | Self::Kind { name, .. } => name,
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::Pod { namespace, name } => format!("Pod · {namespace}/{name}"),
            Self::Node { name } => format!("Node · {name}"),
            Self::Kind {
                kind,
                namespace,
                name,
            } => {
                let prefix = namespace.as_ref().map(|ns| format!("{ns}/"));
                format!("{} · {}{name}", api_kind(*kind), prefix.unwrap_or_default())
            }
        }
    }

    // The events of this object: a pod by its uid; a node by kind and name, because kubelet
    // writes some node events with no uid at all.
    pub fn event_selector(&self, uid: &str) -> String {
        match self {
            Self::Pod { .. } => format!("involvedObject.uid={uid}"),
            Self::Node { name } => format!("involvedObject.kind=Node,involvedObject.name={name}"),
            Self::Kind { kind, name, .. } => {
                format!(
                    "involvedObject.kind={},involvedObject.name={name}",
                    api_kind(*kind)
                )
            }
        }
    }

    // Events of a cluster-wide object are written in `default`.
    pub fn event_namespace(&self) -> &str {
        match self {
            Self::Pod { namespace, .. } => namespace,
            Self::Kind { namespace, .. } => namespace.as_deref().unwrap_or("default"),
            Self::Node { .. } => "default",
        }
    }

    // `kubectl` writes the kind in lower case: `deployment`, `statefulset`.
    fn kubectl(&self, verb: &'static str, output: &'static str) -> ShellCommand {
        let (noun, namespace) = match self {
            Self::Pod { namespace, .. } => ("pod".into(), Some(namespace)),
            Self::Node { .. } => ("node".into(), None),
            Self::Kind {
                kind, namespace, ..
            } => (api_kind(*kind).to_lowercase(), namespace.as_ref()),
        };
        let base = ShellCommand::from("kubectl").word(verb).word(&noun);
        let flags = ShellCommand::default()
            .namespace(namespace.map(String::as_str))
            .then(output);
        named_command(base, &[self.name()], flags)
    }

    pub fn yaml_command(&self) -> ShellCommand {
        self.kubectl("get", " -o yaml")
    }

    pub fn command(&self) -> ShellCommand {
        self.kubectl("describe", "")
    }
}

pub enum Object {
    Pod(Box<Pod>),
    Node(Box<Node>),
    Deployment(Box<Deployment>),
    StatefulSet(Box<StatefulSet>),
    DaemonSet(Box<DaemonSet>),
    Job(Box<Job>),
    CronJob(Box<CronJob>),
    Hpa(Box<HorizontalPodAutoscaler>),
    Service(Box<Service>),
    Ingress(Box<Ingress>),
    NetworkPolicy(Box<NetworkPolicy>),
    GatewayApi(GatewayKind, Box<DynamicObject>),
    Pvc(Box<PersistentVolumeClaim>),
    ConfigMap(Box<ConfigMapKeys>),
}

pub enum EventsState {
    Reading,
    Ready,
    Failed(Failure),
}

pub struct DescribeView {
    pub id: u64,
    pub subject: Subject,
    pub uid: String,
    pub object: Option<Object>,
    pub object_error: Option<Failure>,
    pub events: Vec<Event>,
    pub events_state: EventsState,
    // Filled for a pod only.
    pub policies: ReportList<NetworkPolicy>,
    pub deleted: bool,
    pub top: usize,
    // Its line is the place in the view: another text can come to stand there.
    pub search: Search,
}

pub struct DescribeRequest {
    pub id: u64,
    pub subject: Subject,
    pub uid: String,
}

pub enum DescribeEvent {
    Object(Box<KindUpdate<Object>>),
    Events(Box<KindUpdate<Event>>),
    Policies(Box<KindUpdate<NetworkPolicy>>),
}

impl DescribeEvent {
    pub fn failure(&self) -> Option<&Failure> {
        match self {
            Self::Object(update) => update.failure(),
            Self::Events(update) => update.failure(),
            Self::Policies(update) => update.failure(),
        }
    }
}

// Events are selected by kind and name, so those of an object that was deleted and created
// again under the same name are dropped by the uid of the object now shown.
pub(super) fn own_events(events: &[Event], uid: Option<&String>) -> Vec<Event> {
    let keep = |e: &&Event| match (e.involved_object.uid.as_ref(), uid) {
        (Some(theirs), Some(mine)) if !theirs.is_empty() => theirs == mine,
        _ => true,
    };
    events.iter().filter(keep).cloned().collect()
}

// `find` picks pods of `namespace`; None when the pod list cannot say, also without a match while
// it is out of date.
fn told_pods<'a>(
    app: &'a App,
    namespace: Option<&String>,
    find: impl FnOnce(&str, &'a [Pod]) -> Vec<&'a Pod>,
) -> Option<Vec<&'a Pod>> {
    let namespace = namespace.map(String::as_str).unwrap_or_default();
    pods_known(app, namespace)
        .then(|| find(namespace, &app.pod_objs))
        .filter(|pods| app.pods_error.is_none() || !pods.is_empty())
}

fn with_users(mut d: Describe, app: &App, used: Used, meta: &ObjectMeta) -> Describe {
    let find = |namespace: &str, pods| pods_using(used, namespace, pods);
    let users = told_pods(app, meta.namespace.as_ref(), find);
    d.sections.extend(users.map(|pods| used_by_section(&pods)));
    d
}

// What the view shows now; pure, so keys and drawing agree on its length.
pub fn describe_of(app: &App, view: &DescribeView, now: Timestamp) -> Option<Describe> {
    let own = |meta: &ObjectMeta| own_events(&view.events, meta.uid.as_ref());
    match (&view.object, &view.subject) {
        (Some(Object::Pod(pod)), _) => {
            let mut d = describe_pod(pod, &view.events, now);
            let policies = view.policies.state("networkpolicies");
            d.sections.push(policies_section(pod, policies));
            Some(d)
        }
        (Some(Object::Node(node)), Subject::Node { name }) => {
            // A pod list that is one namespace cannot say how many pods a node has.
            let on = |p: &&Pod| p.spec.as_ref().and_then(|s| s.node_name.as_deref()) == Some(name);
            let count = app
                .fallback
                .is_none()
                .then(|| app.pod_objs.iter().filter(on).count());
            Some(describe_node(node, count, &view.events, now))
        }
        (Some(Object::Deployment(o)), _) => Some(describe_deployment(o, &own(&o.metadata), now)),
        (Some(Object::StatefulSet(o)), _) => Some(describe_statefulset(o, &own(&o.metadata), now)),
        (Some(Object::DaemonSet(o)), _) => Some(describe_daemonset(o, &own(&o.metadata), now)),
        (Some(Object::Job(o)), _) => {
            let pods = told_pods(app, o.metadata.namespace.as_ref(), |_, all| {
                pods_of_job(o, all)
            });
            Some(describe_job(o, pods, &own(&o.metadata), now))
        }
        (Some(Object::CronJob(o)), _) => Some(describe_cronjob(o, &own(&o.metadata), now)),
        (Some(Object::Hpa(o)), _) => Some(describe_hpa(o, &own(&o.metadata), now)),
        (Some(Object::Service(o)), _) => Some(describe_service(o, &own(&o.metadata), now)),
        (Some(Object::Ingress(o)), _) => Some(describe_ingress(o, &own(&o.metadata), now)),
        (Some(Object::NetworkPolicy(o)), _) => {
            Some(describe_network_policy(o, &own(&o.metadata), now))
        }
        (Some(Object::GatewayApi(kind, o)), _) => {
            Some(describe_gateway_api(*kind, o, &own(&o.metadata), now))
        }
        (Some(Object::Pvc(o)), _) => {
            let used = Used::Claim(o.metadata.name.as_deref().unwrap_or_default());
            let d = describe_pvc(o, &own(&o.metadata), now);
            Some(with_users(d, app, used, &o.metadata))
        }
        (Some(Object::ConfigMap(o)), _) => {
            let used = Used::ConfigMap(o.metadata.name.as_deref().unwrap_or_default());
            let d = describe_configmap(o, &own(&o.metadata), now);
            Some(with_users(d, app, used, &o.metadata))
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
        .map(|(i, (title, rows))| {
            let lines: usize = rows.iter().map(|(_, v)| v.split('\n').count()).sum();
            usize::from(i > 0) + usize::from(!title.is_empty()) + lines
        })
        .sum();
    let table = match events {
        EventsState::Ready if !d.events.is_empty() => event_lines(&d.events).len(),
        _ => 0,
    };
    sections + 2 + table
}

// How a line of the view is coloured.
#[derive(Clone, Copy)]
pub enum Tone {
    Text,
    Title,
    Header,
    Warn,
    Error,
}

fn value_tone(text: &str) -> Tone {
    match text.trim_start().chars().next() {
        Some('×') => Tone::Error,
        Some('◷') => Tone::Warn,
        _ => Tone::Text,
    }
}

// The lines that go on keep the colour of the row's mark.
fn row_lines(key: &str, value: &str) -> Vec<(Tone, String)> {
    let tone = value_tone(value);
    let pad = if key.is_empty() { 0 } else { KEY_WIDTH };
    let line = |(i, part): (usize, &str)| {
        let key = if i == 0 { key } else { "" };
        (tone, format!("{INDENT}{key:<pad$}{part}"))
    };
    value.split('\n').enumerate().map(line).collect()
}

fn section_lines(d: &Describe) -> Vec<(Tone, String)> {
    let mut lines = Vec::new();
    for (i, (title, rows)) in d.sections.iter().enumerate() {
        if i > 0 {
            lines.push((Tone::Text, String::new()));
        }
        if !title.is_empty() {
            lines.push((Tone::Title, format!("{INDENT}{title}")));
        }
        lines.extend(rows.iter().flat_map(|(k, v)| row_lines(k, v)));
    }
    lines
}

fn events_heading(d: &Describe, state: &EventsState, namespace: &str) -> String {
    match state {
        EventsState::Reading => "Events  ◌ reading…".into(),
        EventsState::Failed(f) if f.kind == ApiFailure::Denied => {
            let missing = format!("list + watch events in {}", strip_control(namespace));
            format!("Events  × cannot be read: 403 Forbidden ({missing})")
        }
        EventsState::Failed(f) => format!("Events  × cannot be read: {}", f.text),
        EventsState::Ready if d.events.is_empty() => "Events  none".into(),
        EventsState::Ready => format!("Events ({})", d.events.len()),
    }
}

fn column(rows: &[EventRow], f: fn(&EventRow) -> &str, head: &str) -> usize {
    rows.iter()
        .map(|r| f(r).chars().count())
        .chain([head.len()])
        .max()
        .unwrap_or(0)
}

fn event_lines(rows: &[EventRow]) -> Vec<(Tone, String)> {
    let reason = column(rows, |r| &r.reason, "REASON") + COLUMN_GAP;
    let age = column(rows, |r| &r.age, "AGE") + COLUMN_GAP;
    let from = column(rows, |r| &r.from, "FROM").min(FROM_MAX) + 1;
    let line = |[kind, why, seen, source, message]: [&str; 5]| {
        format!(
            "{INDENT}{kind:<TYPE_WIDTH$}{why:<reason$}{seen:<age$}{:<from$}{message}",
            fit_text(source, FROM_MAX)
        )
    };
    let head = line(["TYPE", "REASON", "AGE", "FROM", "MESSAGE"]);
    let event = |r: &EventRow| {
        let whole = |message| line([&r.kind, &r.reason, &r.age, &r.from, message]);
        let text = whole(&r.message);
        if r.kind != "Warning" {
            return vec![(Tone::Text, text)];
        }
        if Span::raw(&text).width() - age + AGE_ROOM.max(age) <= RULE_WIDTH + INDENT.len() {
            return vec![(Tone::Warn, text)];
        }
        // It says why, so its end counts: it goes on below the row, over the full width.
        let below = wrap(&r.message, BELOW, BELOW, RULE_WIDTH).into_iter();
        let below = below.map(|part| format!("{INDENT}{part}"));
        let row = whole("").trim_end().to_owned();
        let lines = std::iter::once(row).chain(below);
        lines.map(|text| (Tone::Warn, text)).collect()
    };
    let head = std::iter::once((Tone::Header, head));
    head.chain(rows.iter().flat_map(event)).collect()
}

// The lines of the view, as many as `line_count` says, before they are cut to the screen's width.
pub fn describe_lines(d: &Describe, events: &EventsState, namespace: &str) -> Vec<(Tone, String)> {
    let mut lines = section_lines(d);
    lines.push((Tone::Text, String::new()));
    let heading = events_heading(d, events, namespace);
    lines.push((Tone::Title, format!("{INDENT}{heading}")));
    if matches!(events, EventsState::Ready) && !d.events.is_empty() {
        lines.extend(event_lines(&d.events));
    }
    lines
}

// What a search looks through.
pub fn describe_texts(d: &Describe, events: &EventsState, namespace: &str) -> Vec<String> {
    let lines = describe_lines(d, events, namespace);
    lines.into_iter().map(|(_, text)| text).collect()
}

fn node_subject(app: &App) -> Option<Subject> {
    let name = match app.tab {
        Tab::Nodes => visible_nodes(app).get(app.selected)?.name.clone(),
        Tab::Problems => {
            let f = app.problems.findings.get(app.selected)?;
            (f.kind == Kind::Node).then(|| f.name.clone())?
        }
        _ => return None,
    };
    Some(Subject::Node { name })
}

// The row under the cursor of a Resources table.
fn kind_subject(app: &App) -> Option<Subject> {
    if app.tab != Tab::Resources {
        return None;
    }
    if app.resources.kind == KindId::Event {
        return None;
    }
    let row = *visible_rows(&app.resources).get(app.selected)?;
    // The event selector needs the name; an empty one would match every object of the kind.
    if row.name.is_empty() {
        return None;
    }
    // Without its namespace, a namespaced object would be looked up in all of them.
    if entry(app.resources.kind).namespaced && row.namespace.is_none() {
        return None;
    }
    Some(Subject::Kind {
        kind: app.resources.kind,
        namespace: row.namespace.clone(),
        name: row.name.clone(),
    })
}

// What `d` and `y` open: the object of the selected row, which is also the one a popup shows.
pub fn selected_subject(app: &App) -> Option<Subject> {
    match selected_pod(app) {
        Some((namespace, name)) => Some(Subject::Pod { namespace, name }),
        None => node_subject(app).or_else(|| kind_subject(app)),
    }
}

pub(super) fn subject_and_uid(app: &App) -> Option<(Subject, String)> {
    let subject = selected_subject(app)?;
    let uid = match &subject {
        Subject::Pod { namespace, name } => pod_object(app, namespace, name)?.metadata.uid.clone(),
        Subject::Node { name } => {
            let is = |n: &&Node| n.metadata.name.as_deref() == Some(name);
            app.node_objs.iter().find(is)?.metadata.uid.clone()
        }
        Subject::Kind { .. } => None,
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
        uid: uid.clone(),
    });
    app.describe = Some(DescribeView {
        id,
        subject,
        uid,
        object: None,
        object_error: None,
        events: Vec::new(),
        events_state: EventsState::Reading,
        policies: ReportList::default(),
        deleted: false,
        top: 0,
        search: Search::default(),
    });
}

// New watches for the open view; what it shows stays until they answer.
pub(super) fn resume_describe(app: &mut App) {
    let Some(view) = app.describe.as_mut() else {
        return;
    };
    app.describe_ids += 1;
    view.id = app.describe_ids;
    app.describe_request = Some(DescribeRequest {
        id: view.id,
        subject: view.subject.clone(),
        uid: view.uid.clone(),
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
        DescribeEvent::Policies(update) => view.policies.apply(*update),
    }
}

pub fn close_describe(app: &mut App) {
    app.describe = None;
}

fn max_top(app: &App, view: &DescribeView) -> usize {
    let lines = describe_of(app, view, app.now).map_or(0, |d| line_count(&d, &view.events_state));
    lines.saturating_sub(log_rows(app))
}

// A match that is not on screen is put in the middle.
pub(super) fn step_describe(app: &mut App, forward: bool) {
    let rows = log_rows(app);
    let texts = app.describe.as_ref().and_then(|view| {
        let d = describe_of(app, view, app.now)?;
        let namespace = view.subject.event_namespace();
        Some(describe_texts(&d, &view.events_state, namespace))
    });
    let (Some(texts), Some(view)) = (texts, app.describe.as_mut()) else {
        return;
    };
    let room = texts.len().saturating_sub(rows);
    let top = view.top.min(room);
    let from = step_from(view.search.line, top as u64, forward);
    let line = next_match(&matching_lines(&texts, &view.search.text), from, forward);
    let at = line.and_then(|line| usize::try_from(line).ok());
    if let Some(at) = at.filter(|at| !(top..top + rows).contains(at)) {
        view.top = at.saturating_sub(rows / 2).min(room);
    }
    view.search.line = line;
}

pub fn describe_key(app: &mut App, code: KeyCode) {
    let Some(view) = app.describe.as_ref() else {
        return;
    };
    match code {
        KeyCode::Char('/') => {
            app.typing = view.object.is_some();
            return;
        }
        KeyCode::Char('n') => return step_match(app, true),
        KeyCode::Char('N') => return step_match(app, false),
        _ => {}
    }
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

#[cfg(test)]
mod tests {
    use k8s_openapi::api::core::v1::ConfigMap;
    use k8s_openapi::serde_json::{from_str, from_value, json};

    use super::*;

    fn events() -> Vec<Event> {
        let event = |reason: &str| {
            from_value(
                json!({"metadata": {"name": reason}, "reason": reason, "type": "Warning",
                "message": "m".repeat(300)}),
            )
            .unwrap()
        };
        vec![event("BackOff"), event("Failed")]
    }

    fn denied() -> EventsState {
        EventsState::Failed(Failure {
            kind: crate::k8s::ApiFailure::Denied,
            text: "forbidden".into(),
        })
    }

    #[test]
    fn a_describe_has_one_text_for_each_line_it_takes() {
        let pod: Pod = from_str(include_str!("../../tests/fixtures/pods/crash.json")).unwrap();
        let node: Node = from_str(include_str!("../../tests/fixtures/nodes/ready.json")).unwrap();
        let map = include_str!("../../tests/fixtures/configmaps/app-settings.json");
        let map = ConfigMapKeys::of(&from_str::<ConfigMap>(map).unwrap());
        let now = "2026-12-14T20:00:00Z".parse().unwrap();
        for events in [vec![], events()] {
            let all = [
                (describe_pod(&pod, &events, now), "Name          crash"),
                (
                    describe_node(&node, Some(3), &events, now),
                    "Pods          3 on this node",
                ),
                (describe_configmap(&map, &events, now), "greeting  16 bytes"),
            ];
            for (d, line) in &all {
                for state in [EventsState::Reading, EventsState::Ready, denied()] {
                    let texts = describe_texts(d, &state, "lab");
                    assert_eq!(texts.len(), line_count(d, &state), "{}", d.title);
                    assert!(texts.iter().any(|t| t.trim() == *line), "{texts:#?}");
                }
            }
        }
    }

    #[test]
    fn a_warning_that_does_not_fit_its_row_goes_on_below_it() {
        let now = "2026-12-14T20:00:00Z".parse().unwrap();
        let d = describe_pod(&Pod::default(), &events(), now);
        let texts = describe_texts(&d, &EventsState::Ready, "lab");
        let row = texts.iter().rposition(|t| t.contains("Warning Failed"));
        let below = &texts[row.unwrap() + 1..];
        assert!(
            below
                .iter()
                .all(|t| t.starts_with("     m") && t.chars().count() <= 76)
        );
        let message: String = below.iter().map(|t| t.trim()).collect();
        assert_eq!(message, "m".repeat(300));
        assert!(!texts[row.unwrap()].contains('m'), "{texts:#?}");
        let heading = describe_texts(&d, &denied(), "lab").pop();
        let want = "Events  × cannot be read: 403 Forbidden (list + watch events in lab)";
        assert_eq!(heading.as_deref().map(str::trim), Some(want));
    }

    #[test]
    fn only_a_long_warning_goes_below_its_row() {
        let event = |kind: &str, message: &str| EventRow {
            kind: kind.into(),
            reason: "BackOff".into(),
            age: "5m7s (x795)".into(),
            from: "kubelet".into(),
            message: message.into(),
        };
        let long = "Back-off restarting failed container api in pod api_demo(55356fc3-9b8c-415a)";
        let d = Describe {
            events: vec![
                event("Normal", long),
                event("Warning", long),
                event("Warning", "short"),
            ],
            ..Default::default()
        };
        let lines = describe_lines(&d, &EventsState::Ready, "lab");
        assert_eq!(lines.len(), line_count(&d, &EventsState::Ready));
        let table: Vec<&str> = lines.iter().skip(3).map(|(_, l)| l.as_str()).collect();
        assert_eq!(
            table,
            [
                format!(" Normal  BackOff  5m7s (x795)  kubelet {long}").as_str(),
                " Warning BackOff  5m7s (x795)  kubelet",
                "     Back-off restarting failed container api in pod",
                "     api_demo(55356fc3-9b8c-415a)",
                " Warning BackOff  5m7s (x795)  kubelet short",
            ]
        );
        let warn = |i: usize| matches!(lines[i].0, Tone::Warn);
        assert!(
            !warn(3) && (4..=7).all(warn),
            "a line that goes on keeps the colour"
        );
    }

    #[test]
    fn time_alone_does_not_change_the_lines_of_the_events() {
        let lines = |age: &str, message: usize| {
            let event = EventRow {
                kind: "Warning".into(),
                reason: "BackOff".into(),
                age: age.into(),
                from: "kubelet".into(),
                message: "m".repeat(message),
            };
            let d = Describe {
                events: vec![event],
                ..Default::default()
            };
            line_count(&d, &EventsState::Ready)
        };
        for message in 20..70 {
            let of = ["9s", "5m10s", "10m", "5m10s (x1217)"].map(|age| lines(age, message));
            assert!(of.iter().all(|n| *n == of[0]), "{message}: {of:?}");
        }
        assert!(lines("9s", 20) < lines("9s", 69));
    }

    #[test]
    fn a_long_event_source_is_cut_so_the_message_stays_on_screen() {
        let event = |from: &str| EventRow {
            kind: "Normal".into(),
            reason: "ProvisioningSucceeded".into(),
            age: "18s".into(),
            from: from.into(),
            message: "provisioned volume".into(),
        };
        let rows = [
            event("persistentvolume-controller"),
            event(&"rancher.io/local-path_".repeat(5)),
        ];
        let d = Describe {
            events: rows.into(),
            ..Default::default()
        };
        let lines = describe_lines(&d, &EventsState::Ready, "lab");
        // A blank line and the heading stand before the table.
        let shown = lines.iter().skip(2).map(|(_, line)| fit_text(line, 117));
        let text: Vec<String> = shown.collect();
        assert!(text[0].contains("MESSAGE"), "{text:?}");
        assert!(text[1].contains("persistentvolume-controller  provisioned volume"));
        assert!(text[2].contains("… provisioned volume"), "{text:?}");
    }
}
