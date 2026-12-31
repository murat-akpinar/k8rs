use k8s_openapi::serde_json::{self, Value};
use kube::api::ApiResource;
use kube::core::DynamicObject;
use kube::{Api, Client};

use super::kinds::{Mark, TableRow, mark_deleted};
use super::label_filter::bounded_labels;
use super::services::NONE;
use super::summary::{list, plain};
use super::workloads::identity;
use super::{bounded_message, cut_text, is_ambiguous};
use crate::audit::{told_name, told_object, told_target};

const GROUP: &str = "gateway.networking.k8s.io";
const VERSION: &str = "v1";
// The limits of the v1 CRDs. Each list is matched against its status, so neither may grow freely.
const MAX_PARENTS: usize = 32;
pub(crate) const MAX_LISTENERS: usize = 64;
// The conditions of the Gateway API types that name a problem when they are "True".
const GOOD_WHEN_TRUE: [&str; 6] = [
    "Accepted",
    "Programmed",
    "Ready",
    "ResolvedRefs",
    "Scheduled",
    "SupportedVersion",
];
const BAD_WHEN_TRUE: [&str; 5] = [
    "Conflicted",
    "Detached",
    "InsecureFrontendValidationMode",
    "OverlappingTLSConfig",
    "PartiallyInvalid",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GatewayKind {
    Class,
    Gateway,
    Route,
}

impl GatewayKind {
    pub fn columns(self) -> &'static [&'static str] {
        match self {
            Self::Class => &["NAME", "CONTROLLER", "ACCEPTED", "AGE"],
            Self::Gateway => &["NAMESPACE", "NAME", "CLASS", "ADDRESS", "PROGRAMMED", "AGE"],
            Self::Route => &["NAMESPACE", "NAME", "HOSTNAMES", "AGE"],
        }
    }

    pub fn api_kind(self) -> &'static str {
        match self {
            Self::Class => "GatewayClass",
            Self::Gateway => "Gateway",
            Self::Route => "HTTPRoute",
        }
    }
}

fn api_resource(kind: GatewayKind) -> ApiResource {
    let plural = match kind {
        GatewayKind::Class => "gatewayclasses",
        GatewayKind::Gateway => "gateways",
        GatewayKind::Route => "httproutes",
    };
    ApiResource {
        group: GROUP.into(),
        version: VERSION.into(),
        api_version: format!("{GROUP}/{VERSION}"),
        kind: kind.api_kind().into(),
        plural: plural.into(),
    }
}

// A GatewayClass has no namespace, so one that is asked for is ignored.
pub fn gateway_api(
    client: &Client,
    kind: GatewayKind,
    namespace: Option<&str>,
) -> Api<DynamicObject> {
    let resource = api_resource(kind);
    match namespace.filter(|_| kind != GatewayKind::Class) {
        Some(ns) => Api::namespaced_with(client.clone(), ns, &resource),
        None => Api::all_with(client.clone(), &resource),
    }
}

pub(crate) fn text_at<'a>(value: &'a Value, path: &str) -> Option<&'a str> {
    value.pointer(path)?.as_str().filter(|s| !s.is_empty())
}

pub(crate) fn items<'a>(value: &'a Value, path: &str) -> &'a [Value] {
    let found = value.pointer(path).and_then(Value::as_array);
    found.map_or(&[], Vec::as_slice)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Good,
    Bad,
    Unknown,
    // A type that is not known, so its status says neither.
    Neutral,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    pub kind: String,
    pub health: Health,
    pub reason: String,
    // The controller's message, else its reason.
    pub why: String,
    // Given for an earlier version of the object than the one now shown.
    pub stale: bool,
    pub status: String,
}

pub(crate) fn conditions(holder: &Value, path: &str, generation: Option<i64>) -> Vec<Condition> {
    let read = |c: &Value| {
        let kind = text_at(c, "/type").unwrap_or_default();
        let status = text_at(c, "/status").unwrap_or_default();
        let reason = cut_text(text_at(c, "/reason").unwrap_or_default());
        let good = if BAD_WHEN_TRUE.contains(&kind) {
            "False"
        } else {
            "True"
        };
        let known = GOOD_WHEN_TRUE.contains(&kind) || BAD_WHEN_TRUE.contains(&kind);
        let health = match status {
            _ if !known => Health::Neutral,
            "True" | "False" if status == good => Health::Good,
            "True" | "False" => Health::Bad,
            _ => Health::Unknown,
        };
        let seen = c.get("observedGeneration").and_then(Value::as_i64);
        let message = bounded_message(text_at(c, "/message"));
        let why = if message.is_empty() {
            reason.clone()
        } else {
            message
        };
        Condition {
            kind: cut_text(kind),
            health,
            reason,
            why,
            // A controller may leave the field out, which says nothing.
            stale: seen.zip(generation).is_some_and(|(seen, now)| seen < now),
            status: cut_text(status),
        }
    };
    items(holder, path).iter().map(read).collect()
}

fn find<'a>(all: &'a [Condition], kind: &str) -> Option<&'a Condition> {
    all.iter().find(|c| c.kind == kind)
}

fn because(start: &str, c: &Condition) -> String {
    match c.why.trim_end_matches('.') {
        "" => format!("{start}."),
        why => format!("{start}: {why}."),
    }
}

// What the object at `/spec/parametersRef` is, as an IngressClass names its own.
pub(crate) fn parameters(data: &Value) -> Option<String> {
    let at = |key: &str| text_at(data, &format!("/spec/parametersRef/{key}"));
    Some(told_object(at("kind")?, at("group"), at("name")?))
}

pub(crate) fn addresses(data: &Value) -> Vec<&str> {
    let all = items(data, "/status/addresses").iter();
    all.filter_map(|a| text_at(a, "/value")).collect()
}

pub(crate) fn listener_text(listener: &Value) -> String {
    let name = text_at(listener, "/name").unwrap_or(NONE);
    let protocol = text_at(listener, "/protocol").unwrap_or(NONE);
    let port = listener.get("port").and_then(Value::as_i64);
    let port = port.map(|p| format!(" on port {p}")).unwrap_or_default();
    format!("{name} · {protocol}{port}")
}

pub(crate) fn hostnames(data: &Value) -> impl Iterator<Item = String> {
    let all = items(data, "/spec/hostnames").iter();
    all.filter_map(Value::as_str).map(str::to_owned)
}

#[derive(Clone, Debug, PartialEq)]
enum Answer {
    Refused(Condition),
    Broken(Condition),
    Partial(Condition),
    Stale,
    Waiting,
    Accepted,
}

pub struct Parent {
    // `Gateway lab/front`; `Gateway.networking.istio.io lab/front` for one of another API group.
    pub name: String,
    // ` · listener https`, when the route asks for one.
    pub part: String,
    pub conditions: Vec<Condition>,
    answer: Answer,
}

#[derive(PartialEq)]
struct ParentKey<'a> {
    group: &'a str,
    kind: &'a str,
    namespace: &'a str,
    name: &'a str,
    section: Option<&'a str>,
    port: Option<i64>,
}

// The API leaves out what has a default, and the controller may write it out in its answer.
fn parent_key<'a>(reference: &'a Value, namespace: &'a str) -> ParentKey<'a> {
    let group = reference.get("group").and_then(Value::as_str);
    ParentKey {
        group: group.unwrap_or(GROUP),
        kind: text_at(reference, "/kind").unwrap_or("Gateway"),
        namespace: text_at(reference, "/namespace").unwrap_or(namespace),
        name: text_at(reference, "/name").unwrap_or_default(),
        section: text_at(reference, "/sectionName"),
        port: reference.get("port").and_then(Value::as_i64),
    }
}

// A controller that falls back to the last good version of a route leaves its `Accepted` at that
// version, so a fresh `PartiallyInvalid` counts before a stale answer.
fn answer(conditions: &[Condition]) -> Answer {
    let bad = |kinds: &[&str]| {
        let hit = |c: &&Condition| {
            kinds.contains(&c.kind.as_str()) && c.health == Health::Bad && !c.stale
        };
        conditions.iter().find(hit).cloned()
    };
    if let Some(c) = bad(&["Accepted"]) {
        return Answer::Refused(c);
    }
    if let Some(c) = bad(&["ResolvedRefs"]) {
        return Answer::Broken(c);
    }
    if let Some(c) = bad(&["PartiallyInvalid"]) {
        return Answer::Partial(c);
    }
    if conditions.iter().any(|c| c.stale) {
        return Answer::Stale;
    }
    let mut accepted = conditions
        .iter()
        .filter(|c| c.kind == "Accepted")
        .peekable();
    if accepted.peek().is_some() && accepted.all(|c| c.health == Health::Good) {
        Answer::Accepted
    } else {
        Answer::Waiting
    }
}

// Every parent the route names now, with what its controllers answered.
pub(crate) fn parents(obj: &DynamicObject) -> Vec<Parent> {
    let namespace = obj.metadata.namespace.as_deref().unwrap_or_default();
    let answers = items(&obj.data, "/status/parents");
    let read = |reference: &Value| {
        let key = parent_key(reference, namespace);
        let theirs = |a: &&Value| {
            let named = a.get("parentRef");
            named.is_some_and(|r| parent_key(r, namespace) == key)
        };
        let conditions: Vec<Condition> = answers
            .iter()
            .take(MAX_PARENTS)
            .filter(theirs)
            .flat_map(|a| conditions(a, "/conditions", obj.metadata.generation))
            .collect();
        let section = key.section.map(|s| format!(" · listener {s}"));
        let port = key.port.map(|p| format!(" · port {p}"));
        let group = match key.group {
            GROUP | "" => String::new(),
            other => format!(".{}", told_target(other)),
        };
        Parent {
            name: cut_text(&format!(
                "{}{group} {}/{}",
                told_target(key.kind),
                told_target(key.namespace),
                told_target(key.name)
            )),
            part: section.unwrap_or_default() + &port.unwrap_or_default(),
            answer: answer(&conditions),
            conditions,
        }
    };
    items(&obj.data, "/spec/parentRefs")
        .iter()
        .take(MAX_PARENTS)
        .map(read)
        .collect()
}

// `web:80`; with its namespace when it is not the namespace of the object that names it, with its
// kind when it is not the usual one (a Service for a route, a Secret for a certificate). Both usual
// kinds are of the core group, so any group makes it another kind: `Service.example.io web:80`.
// Told as it stands: a name that could be read as another target is in quotes.
pub(crate) fn target_text(target: &Value, namespace: &str, usual: &str) -> String {
    let name = text_at(target, "/name").map_or_else(|| NONE.into(), told_target);
    let elsewhere = text_at(target, "/namespace").filter(|&ns| ns != namespace);
    let elsewhere = elsewhere
        .map(|ns| format!("{}/", told_target(ns)))
        .unwrap_or_default();
    let kind = text_at(target, "/kind").unwrap_or(usual);
    let kind = match text_at(target, "/group") {
        Some(group) => format!("{}.{} ", told_target(kind), told_target(group)),
        None if kind == usual => String::new(),
        None => format!("{} ", told_target(kind)),
    };
    let port = target.get("port").and_then(Value::as_i64);
    let port = port.map(|p| format!(":{p}")).unwrap_or_default();
    cut_text(&format!("{kind}{elsewhere}{name}{port}"))
}

// The API's default is 1; a target with 0 gets no traffic.
pub(crate) fn target_weight(target: &Value) -> i64 {
    target.get("weight").and_then(Value::as_i64).unwrap_or(1)
}

fn distinct(all: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    all.filter(|s| seen.insert(s.clone())).collect()
}

fn list_or(items: impl Iterator<Item = String>, missing: &str) -> String {
    Some(list(items))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| missing.into())
}

const STALE: &str = "Changed since its controller last answered.";
const BROKEN: &str = "Something it points to does not work";

fn class_answer(obj: &DynamicObject) -> (Mark, String) {
    let all = conditions(&obj.data, "/status/conditions", obj.metadata.generation);
    let controller = text_at(&obj.data, "/spec/controllerName").unwrap_or("none");
    match find(&all, "Accepted") {
        Some(c) if c.stale => (Mark::Warn, STALE.into()),
        Some(c) if c.health == Health::Good => (
            Mark::Ok,
            format!("Gateways of this class are handled by {controller}."),
        ),
        Some(c) if c.health == Health::Bad => {
            (Mark::Error, because("Its controller refused it", c))
        }
        _ => (
            Mark::Warn,
            "No controller has taken it yet, so its Gateways do nothing.".into(),
        ),
    }
}

// How many of the listeners the Gateway has now are in trouble; the others may still work.
fn listener_problem(obj: &DynamicObject) -> Option<String> {
    let listeners = items(&obj.data, "/spec/listeners");
    let named = |status: &Value| {
        let name = status.get("name");
        let mut now = listeners.iter().take(MAX_LISTENERS);
        now.any(|l| l.get("name") == name)
    };
    let wrong = |status: &&Value| {
        let all = conditions(status, "/conditions", obj.metadata.generation);
        named(status) && all.iter().any(|c| c.health == Health::Bad && !c.stale)
    };
    let statuses = items(&obj.data, "/status/listeners").iter();
    let wrong = statuses.take(MAX_LISTENERS).filter(wrong).count();
    match (wrong, listeners.len()) {
        (0, _) => None,
        (_, 1) => Some("its only listener has a problem".into()),
        (1, all) => Some(format!("1 of its {all} listeners has a problem")),
        (n, all) => Some(format!("{n} of its {all} listeners have a problem")),
    }
}

fn programmed_answer(obj: &DynamicObject, all: &[Condition]) -> (Mark, String) {
    let at = list(addresses(&obj.data).into_iter().map(str::to_owned));
    let text = if at.is_empty() {
        "Ready for traffic".into()
    } else {
        format!("Takes traffic at {at}")
    };
    if let Some(problem) = listener_problem(obj) {
        return (Mark::Warn, format!("{text}, but {problem}."));
    }
    match find(all, "ResolvedRefs") {
        Some(c) if c.health == Health::Bad => (Mark::Warn, because(BROKEN, c)),
        _ => (Mark::Ok, format!("{text}.")),
    }
}

fn gateway_answer(obj: &DynamicObject) -> (Mark, String) {
    let all = conditions(&obj.data, "/status/conditions", obj.metadata.generation);
    let (accepted, programmed) = (find(&all, "Accepted"), find(&all, "Programmed"));
    if [accepted, programmed].iter().flatten().any(|c| c.stale) {
        return (Mark::Warn, STALE.into());
    }
    match (accepted, programmed) {
        (Some(c), _) if c.health == Health::Bad => {
            (Mark::Error, because("Its controller refused it", c))
        }
        (_, Some(c)) if c.health == Health::Bad && c.reason == "AddressNotAssigned" => {
            (Mark::Warn, because("Waiting for an address", c))
        }
        (_, Some(c)) if c.health == Health::Bad => {
            (Mark::Error, because("Not ready for traffic", c))
        }
        (_, Some(c)) if c.health == Health::Good => programmed_answer(obj, &all),
        (Some(c), _) if c.health == Health::Good => {
            (Mark::Warn, "Accepted, but not set up yet.".into())
        }
        _ => (Mark::Warn, "No controller has taken it yet.".into()),
    }
}

// The worst answer of the parents speaks for the route, in the name of the one that gave it.
fn route_answer(parents: &[Parent]) -> (Mark, String) {
    for p in parents {
        if let Answer::Refused(c) = &p.answer {
            return (Mark::Error, because(&format!("{} refused it", p.name), c));
        }
    }
    for p in parents {
        if let Answer::Broken(c) = &p.answer {
            return (Mark::Error, because(BROKEN, c));
        }
    }
    for p in parents {
        if let Answer::Partial(c) = &p.answer {
            return (Mark::Warn, because("Part of it is not valid", c));
        }
    }
    if parents.iter().any(|p| p.answer == Answer::Stale) {
        return (Mark::Warn, STALE.into());
    }
    let named = |waiting: bool| {
        let these = parents
            .iter()
            .filter(|p| (p.answer == Answer::Waiting) == waiting);
        let names = distinct(these.map(|p| p.name.clone()));
        let more = names.len().saturating_sub(1);
        let first = names.into_iter().next()?;
        Some(match more {
            0 => (first, "has"),
            n => (format!("{first} and {n} more"), "have"),
        })
    };
    if let Some((who, has)) = named(true) {
        return (Mark::Warn, format!("{who} {has} not taken it yet."));
    }
    match named(false) {
        Some((who, _)) => (Mark::Ok, format!("Accepted by {who}.")),
        None => (
            Mark::None,
            "It names no Gateway, so it gets no traffic.".into(),
        ),
    }
}

type Facts = Vec<(&'static str, String)>;

fn class_cells(data: &Value) -> (Vec<String>, Facts) {
    let controller = cut_text(text_at(data, "/spec/controllerName").unwrap_or_default());
    let facts = vec![
        ("Controller", controller.clone()),
        (
            "Parameters",
            parameters(data).unwrap_or_else(|| "none".into()),
        ),
        (
            "Description",
            text_at(data, "/spec/description").unwrap_or("none").into(),
        ),
    ];
    (vec![controller, status_cell(data, "Accepted")], facts)
}

fn status_cell(data: &Value, kind: &str) -> String {
    let all = conditions(data, "/status/conditions", None);
    find(&all, kind)
        .map(|c| c.status.clone())
        .unwrap_or_default()
}

fn gateway_cells(data: &Value) -> (Vec<String>, Facts) {
    let class = text_at(data, "/spec/gatewayClassName").unwrap_or_default();
    let address = cut_text(&addresses(data).join(","));
    let listeners = items(data, "/spec/listeners").iter().map(listener_text);
    let shown = if address.is_empty() { "none" } else { &address };
    let facts = vec![
        ("Class", told_name(class)),
        ("Address", shown.to_owned()),
        ("Listeners", list_or(listeners, "none")),
    ];
    (
        vec![cut_text(class), address, status_cell(data, "Programmed")],
        facts,
    )
}

fn route_cells(obj: &DynamicObject, parents: &[Parent]) -> (Vec<String>, Facts) {
    let data = &obj.data;
    let namespace = obj.metadata.namespace.as_deref().unwrap_or_default();
    // kubectl prints the list as JSON.
    let hosts = data.pointer("/spec/hostnames");
    let hosts = hosts.and_then(|h| serde_json::to_string(h).ok());
    let rules = items(data, "/spec/rules").iter();
    let targets = rules.flat_map(|r| items(r, "/backendRefs"));
    let targets = targets.filter(|t| target_weight(t) > 0);
    let targets = distinct(targets.map(|t| target_text(t, namespace, "Service")));
    let names = distinct(parents.iter().map(|p| p.name.clone()));
    let facts = vec![
        ("Hostnames", list_or(hostnames(data), "any")),
        ("Attached to", list_or(names.into_iter(), "none")),
        ("Sends to", list_or(targets.into_iter(), "none")),
    ];
    (vec![cut_text(&hosts.unwrap_or_default())], facts)
}

// --- START FEATURE: gateway-api-row ---
// k8s-openapi has no Gateway API types, so the fields are read from the JSON; one that is
// missing or of another type is an empty cell, never a panic.
pub fn gateway_row(kind: GatewayKind, obj: &DynamicObject) -> TableRow {
    let id = identity(&obj.metadata);
    let ((mark, text), (cells, facts)) = match kind {
        GatewayKind::Class => (class_answer(obj), class_cells(&obj.data)),
        GatewayKind::Gateway => (gateway_answer(obj), gateway_cells(&obj.data)),
        GatewayKind::Route => {
            let parents = parents(obj);
            (route_answer(&parents), route_cells(obj, &parents))
        }
    };
    let mut row = TableRow {
        namespace: (kind != GatewayKind::Class).then_some(id.namespace),
        name_changed: is_ambiguous(obj.metadata.name.as_deref().unwrap_or_default()),
        name: id.name,
        created: id.created,
        mark,
        summary: plain(&text, &facts),
        cells,
        labels: bounded_labels(obj.metadata.labels.as_ref()),
        ..TableRow::default()
    };
    mark_deleted(&mut row, &obj.metadata);
    row
}
// --- END FEATURE: gateway-api-row ---

#[cfg(test)]
mod tests;
