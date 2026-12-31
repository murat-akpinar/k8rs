use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::{
    ContainerStatus, EnvVar, Event, ExecAction, HTTPGetAction, Lifecycle, Node, NodeCondition, Pod,
    PodCondition, PodReadinessGate, PodSpec, Probe, ResourceRequirements,
};
use k8s_openapi::api::networking::v1::NetworkPolicy;
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta};
use k8s_openapi::jiff::Timestamp;

use crate::audit::told_name;
use crate::k8s::{
    BETA_CLASS, CUT_MARK, KindLoaded, MAX_ERROR_CHARS, NodeRow, PodRow, cut_text, event_time,
    message_text, selects_pod,
};
use crate::rules::{explain_pod, is_passing_through, never_started};
use crate::ui::format_age;

pub const LAST_APPLIED: &str = "kubectl.kubernetes.io/last-applied-configuration";
// Other tools keep such a copy too; Rancher's and Banzai Cloud's are compressed, so their content
// does not give them away. `kubectl --record` writes its own command line, `set env A=…` included.
const HIDDEN_ANNOTATIONS: [&str; 7] = [
    LAST_APPLIED,
    "kapp.k14s.io/original",
    "kapp.k14s.io/original-diff",
    "kapp.k14s.io/original-diff-full",
    "objectset.rio.cattle.io/applied",
    "banzaicloud.com/last-applied",
    "kubernetes.io/change-cause",
];
// kopf's own name for its copy; an operator picks the prefix, and a ReplicaSet's key ends in `-ofDRS`.
const KOPF_COPY: &str = "/last-handled-configuration";
// Behind a long prefix kopf cuts that name and ends the key with a hash of the whole name, without
// and with `-ofDRS` (`make_v1_key` in its `conventions.py`).
const KOPF_CUT_COPIES: [&str; 2] = ["-a.A3qw", "-Fut6wg"];
// Base64 of the first bytes of a zip and of a gzip file.
const COMPRESSED: [&str; 2] = ["UEsDB", "H4sI"];
// What gives a copy in JSON away. kopf's has no `apiVersion`; CloudNativePG and Istio repeat only
// the containers, and a list of their names (`"containers":["a"]`) is harmless.
const COPY_MARKS: [&str; 8] = [
    "\"apiVersion\"",
    "\"spec\"",
    "\"containers\":[{",
    "\"initContainers\":[{",
    // One container, or a list of them without a name for it.
    "\"env\":[{",
    "\"command\":[",
    "\"args\":[",
    "\"httpHeaders\":[{",
];
// On what a controller makes from a Gateway; Istio copies the Gateway's own annotations there too.
const MADE_FROM_GATEWAY: &str = "gateway.networking.k8s.io/gateway-name";
const NONE: &str = "none";
const NOT_STARTING: [&str; 2] = ["ContainerCreating", "PodInitializing"];
// A node condition that is bad when it is "True"; Ready is the other way round.
const NODE_CONDITIONS: [&str; 5] = [
    "Ready",
    "MemoryPressure",
    "DiskPressure",
    "PIDPressure",
    "NetworkUnavailable",
];

// The column of a key, before its value.
pub const KEY_WIDTH: usize = 14;

pub type Row = (String, String);
pub type Section = (String, Vec<Row>);

// An empty key is a free line (indented two columns); a key is padded to one column of values.
// A value may hold several lines, split by `\n`: only `wrap` and the row `Metrics` of an HPA put one in, API text has none.
// An empty section title is the unlabelled block at the top.
#[derive(Debug, Default, PartialEq)]
pub struct Describe {
    pub title: String,
    pub sections: Vec<Section>,
    pub events: Vec<EventRow>,
}

#[derive(Debug, Default, PartialEq)]
pub struct EventRow {
    pub kind: String,
    pub reason: String,
    pub age: String,
    pub from: String,
    pub message: String,
}

fn row(key: &str, value: &str) -> Row {
    (key.to_owned(), cut_text(value))
}

fn pairs(map: &BTreeMap<String, String>) -> String {
    let all: Vec<String> = map.iter().map(|(k, v)| format!("{k}={v}")).collect();
    cut_text(&all.join(", "))
}

fn created_text(created: Option<Timestamp>, now: Timestamp) -> String {
    created.map_or_else(
        || "<unknown>".into(),
        |at| {
            let when = at.strftime("%Y-%m-%d %H:%M");
            format!("{when} UTC ({} ago)", format_age(at, now))
        },
    )
}

// An annotation that repeats the object or a command repeats hidden values: known by its key, by
// what its JSON holds, or by being compressed.
pub fn is_hidden_annotation(key: &str, value: &str) -> bool {
    let value = value.trim_start();
    HIDDEN_ANNOTATIONS.contains(&key)
        || key.contains(KOPF_COPY)
        || KOPF_CUT_COPIES.iter().any(|end| key.ends_with(end))
        || COMPRESSED.iter().any(|start| value.starts_with(start))
        || (value.starts_with(['{', '[']) && holds_copy(value))
}

// Whether the annotation values need `v`, as they do on the Gateway itself.
pub fn is_made_from_gateway(meta: &ObjectMeta) -> bool {
    let labels = meta.labels.as_ref();
    labels.is_some_and(|l| l.contains_key(MADE_FROM_GATEWAY))
}

// Many JSON writers put spaces or line breaks between the tokens; the marks have none.
fn holds_copy(json: &str) -> bool {
    let json: String = json.split_ascii_whitespace().collect();
    COPY_MARKS.iter().any(|mark| json.contains(mark))
}

// --- START FEATURE: describe-meta ---
// Name, namespace, creation time, labels and annotations of any object. An annotation that
// can repeat a hidden value (`is_hidden_annotation`) is never shown, and of what a Gateway made
// only the keys are.
pub fn meta_section(meta: &ObjectMeta, now: Timestamp) -> Section {
    let name = meta.name.as_deref().unwrap_or_default();
    let mut rows = vec![row("Name", name)];
    if let Some(namespace) = &meta.namespace {
        rows.push(row("Namespace", namespace));
    }
    let created = meta.creation_timestamp.as_ref().map(|t| t.0);
    rows.push(row("Created", &created_text(created, now)));
    if let Some(labels) = meta.labels.as_ref().filter(|l| !l.is_empty()) {
        rows.push(row("Labels", &pairs(labels)));
    }
    let keys_only = is_made_from_gateway(meta);
    let annotations = meta.annotations.iter().flatten();
    for (key, value) in annotations.filter(|(k, v)| !is_hidden_annotation(k, v)) {
        let note = if keys_only {
            key.clone()
        } else {
            format!("{key}={value}")
        };
        rows.push(row("Annotation", &note));
    }
    (String::new(), rows)
}
// --- END FEATURE: describe-meta ---

// Puts `new` after the last row whose key is one of `keys`, or at the end when none is.
fn insert_after(rows: &mut Vec<Row>, keys: &[&str], new: Vec<Row>) {
    let at = rows
        .iter()
        .rposition(|(k, _)| keys.contains(&k.as_str()))
        .map_or(rows.len(), |i| i + 1);
    rows.splice(at..at, new);
}

// A selector as kubectl prints it: `a=b,key in (x,y),!other`, `<none>` when it selects by nothing.
pub fn selector_text(selector: &LabelSelector) -> String {
    let labels = selector.match_labels.iter().flatten();
    let mut parts: Vec<(String, String)> = labels
        .map(|(k, v)| (k.clone(), format!("{k}={v}")))
        .collect();
    for e in selector.match_expressions.iter().flatten() {
        let mut values = e.values.clone().unwrap_or_default();
        values.sort();
        let list = values.join(",");
        let text = match e.operator.as_str() {
            "In" => format!("{} in ({list})", e.key),
            "NotIn" => format!("{} notin ({list})", e.key),
            "DoesNotExist" => format!("!{}", e.key),
            _ => e.key.clone(),
        };
        parts.push((e.key.clone(), text));
    }
    if parts.is_empty() {
        return "<none>".into();
    }
    parts.sort();
    let texts: Vec<String> = parts.into_iter().map(|(_, t)| t).collect();
    cut_text(&texts.join(","))
}

fn cut_raw(text: &str) -> String {
    let mut kept: String = text.chars().take(MAX_ERROR_CHARS).collect();
    if kept.len() < text.len() {
        kept.push('…');
    }
    kept
}

// What a describe view keeps of an object's metadata: an annotation that can
// repeat a hidden value is dropped, and the others are cut to a bounded size, or emptied on what a
// Gateway made, all but the class name a claim's `StorageClass` row is read from.
pub fn trim_meta(meta: &mut ObjectMeta) {
    let empty = is_made_from_gateway(meta);
    let Some(annotations) = meta.annotations.as_mut() else {
        return;
    };
    annotations.retain(|k, v| !is_hidden_annotation(k, v));
    for (key, value) in annotations {
        *value = match key.as_str() {
            // A name: only cut, so the row can write out what it hides.
            BETA_CLASS => cut_raw(value),
            _ if empty => String::new(),
            _ => cut_text(value),
        };
    }
}

// --- START FEATURE: mask-env ---
// Env values, commands, arguments, HTTP header values and HTTP path queries can be secrets: blanked as
// soon as an object is taken, shown only on an explicit reveal (security.md). Names and `valueFrom` stay.
// The volumes go too: describe draws none, and their driver settings can hold a password.
pub fn mask_env(spec: &mut PodSpec) {
    mask_env_with(spec, "");
    spec.volumes = None;
}

// The YAML view shows `with` where a value was, so a hidden value is told from an empty one.
pub fn mask_env_with(spec: &mut PodSpec, with: &str) {
    let init = spec.init_containers.iter_mut().flatten();
    for c in spec.containers.iter_mut().chain(init) {
        let probes = [
            &mut c.liveness_probe,
            &mut c.readiness_probe,
            &mut c.startup_probe,
        ];
        mask_vars(&mut c.env, with);
        mask_list(c.command.as_mut(), with);
        mask_list(c.args.as_mut(), with);
        mask_handlers(probes, &mut c.lifecycle, with);
    }
    for c in spec.ephemeral_containers.iter_mut().flatten() {
        let probes = [
            &mut c.liveness_probe,
            &mut c.readiness_probe,
            &mut c.startup_probe,
        ];
        mask_vars(&mut c.env, with);
        mask_list(c.command.as_mut(), with);
        mask_list(c.args.as_mut(), with);
        mask_handlers(probes, &mut c.lifecycle, with);
    }
}

fn mask_vars(env: &mut Option<Vec<EnvVar>>, with: &str) {
    for var in env.iter_mut().flatten() {
        var.value = var.value.as_ref().map(|_| with.to_owned());
    }
}

pub fn mask_list(list: Option<&mut Vec<String>>, with: &str) {
    list.into_iter()
        .flatten()
        .for_each(|v| *v = with.to_owned());
}

fn mask_handlers(probes: [&mut Option<Probe>; 3], hooks: &mut Option<Lifecycle>, with: &str) {
    for probe in probes.into_iter().flatten() {
        mask_exec(&mut probe.exec, with);
        mask_http(&mut probe.http_get, with);
    }
    let hooks = hooks
        .iter_mut()
        .flat_map(|l| [&mut l.post_start, &mut l.pre_stop]);
    for hook in hooks.flatten() {
        mask_exec(&mut hook.exec, with);
        mask_http(&mut hook.http_get, with);
    }
}

fn mask_exec(exec: &mut Option<ExecAction>, with: &str) {
    mask_list(exec.as_mut().and_then(|e| e.command.as_mut()), with);
}

fn mask_http(get: &mut Option<HTTPGetAction>, with: &str) {
    let Some(get) = get else {
        return;
    };
    let headers = get.http_headers.iter_mut().flatten();
    headers.for_each(|h| h.value = with.to_owned());
    if let Some((path, _)) = get.path.as_deref().and_then(|p| p.split_once('?')) {
        get.path = Some(format!("{path}?{with}"));
    }
}
// --- END FEATURE: mask-env ---

fn quantities(list: Option<&BTreeMap<String, Quantity>>) -> String {
    let all: Vec<String> = list
        .into_iter()
        .flatten()
        .map(|(k, q)| format!("{k} {}", q.0))
        .collect();
    if all.is_empty() {
        NONE.into()
    } else {
        all.join(", ")
    }
}

fn resources_text(r: Option<&ResourceRequirements>) -> String {
    let requests = quantities(r.and_then(|r| r.requests.as_ref()));
    let limits = quantities(r.and_then(|r| r.limits.as_ref()));
    format!("requests {requests}   limits {limits}")
}

fn state_text(status: Option<&ContainerStatus>) -> String {
    let state = status.and_then(|s| s.state.as_ref());
    let reason = |r: &Option<String>| r.as_deref().filter(|r| !r.is_empty()).map(str::to_owned);
    if let Some(t) = state.and_then(|s| s.terminated.as_ref()) {
        return match (t.exit_code, reason(&t.reason)) {
            (0, _) => "✓ completed".into(),
            (code, Some(r)) => format!("× terminated · {r} · exit code {code}"),
            (code, None) => format!("× terminated · exit code {code}"),
        };
    }
    if state.is_some_and(|s| s.running.is_some()) {
        return "● running".into();
    }
    match state
        .and_then(|s| s.waiting.as_ref())
        .and_then(|w| reason(&w.reason))
    {
        Some(r) if !NOT_STARTING.contains(&r.as_str()) => format!("× waiting · {r}"),
        Some(r) => format!("◷ waiting · {r}"),
        None => "◷ waiting".into(),
    }
}

fn last_run_text(status: &ContainerStatus) -> Option<String> {
    let t = status.last_state.as_ref()?.terminated.as_ref()?;
    let reason = t.reason.as_deref().filter(|r| !r.is_empty());
    let mut text = String::from("Terminated");
    if let Some(r) = reason {
        text.push_str(&format!(" · {r}"));
    }
    text.push_str(&format!(" · exit code {}", t.exit_code));
    let start = t.started_at.as_ref().filter(|_| !never_started(t));
    if let (Some(start), Some(end)) = (start, &t.finished_at) {
        text.push_str(&format!(" · ran {}", format_age(start.0, end.0)));
    }
    Some(text)
}

fn container_rows(
    c: &k8s_openapi::api::core::v1::Container,
    status: Option<&ContainerStatus>,
    init: bool,
) -> Vec<Row> {
    let kind = if init { " (init)" } else { "" };
    let image = told_name(c.image.as_deref().unwrap_or(NONE));
    let head = format!(
        "  {}{kind}   {image}   {}",
        c.name,
        resources_text(c.resources.as_ref())
    );
    let ready = if status.is_some_and(|s| s.ready) {
        "yes"
    } else {
        "no"
    };
    let restarts = status.map_or(0, |s| s.restart_count);
    let mut rows = vec![row("", &head), row("    state", &state_text(status))];
    if let Some(run) = status.and_then(last_run_text) {
        rows.push(row("    last run", &run));
    }
    rows.push(row("    restarts", &format!("{restarts}   ready {ready}")));
    rows
}

fn containers_section(pod: &Pod) -> Section {
    let spec = pod.spec.clone().unwrap_or_default();
    let status = pod.status.clone().unwrap_or_default();
    let init_status = status.init_container_statuses.unwrap_or_default();
    let main_status = status.container_statuses.unwrap_or_default();
    let find = |all: &[ContainerStatus], name: &str| all.iter().position(|s| s.name == name);
    let init = spec.init_containers.unwrap_or_default();
    let mut rows = Vec::new();
    for c in &init {
        let s = find(&init_status, &c.name).map(|i| &init_status[i]);
        rows.extend(container_rows(c, s, true));
    }
    for c in &spec.containers {
        let s = find(&main_status, &c.name).map(|i| &main_status[i]);
        rows.extend(container_rows(c, s, false));
    }
    ("Containers".into(), rows)
}

const POD_CONDITIONS: Known = (
    &[
        "PodScheduled",
        "PodReadyToStartContainers",
        "Initialized",
        "ContainersReady",
        "Ready",
    ],
    &["DisruptionTarget", "PodResizePending"],
);

// False for a while in the life of every pod; one without a node has a problem.
const FOLLOW_READY: [&str; 4] = [
    "PodReadyToStartContainers",
    "Initialized",
    "ContainersReady",
    "Ready",
];

fn pod_conditions(
    conditions: &[PodCondition],
    gates: &[PodReadinessGate],
    // The pod completed, starts or is being deleted: it is not ready, and need not be.
    at_rest: bool,
) -> Section {
    let mark = |c: &PodCondition| {
        // A gate keeps the pod from being ready until it is True.
        let holds = c.status != "True" && gates.iter().any(|g| g.condition_type == c.type_);
        match condition_mark(&c.type_, &c.status, POD_CONDITIONS) {
            '×' if at_rest && c.status == "False" && FOLLOW_READY.contains(&c.type_.as_str()) => {
                '·'
            }
            '·' if holds && !at_rest => '×',
            mark => mark,
        }
    };
    let (ok, rest): (Vec<_>, Vec<_>) = conditions
        .iter()
        .map(|c| (mark(c), c))
        .partition(|(mark, _)| *mark == '✓');
    // The space that does not break keeps a mark and its name on one line.
    let ok: Vec<String> = ok
        .iter()
        .map(|(_, c)| format!("✓\u{a0}{}", c.type_))
        .collect();
    let mut rows = Vec::new();
    if !ok.is_empty() {
        let (key, lines) = long_row("  ", &ok.join("   "));
        rows.push((key, lines.replace('\u{a0}', " ")));
    }
    for (mark, c) in rest {
        let mut message = message_text(c.message.as_deref().or(c.reason.as_deref()));
        if mark == '·' {
            message = neutral_text(&c.status, &message);
        }
        let text = format!("{mark} {}  {message}", c.type_);
        rows.push(long_row("  ", text.trim_end()));
    }
    ("Conditions".into(), rows)
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

fn why_section(pod: &Pod, events: &[Event], now: Timestamp) -> Option<Section> {
    let events: Vec<&Event> = events.iter().collect();
    let found = explain_pod(pod, &events, now).into_iter();
    let mut why: Vec<String> = found.map(|f| f.why).collect();
    why.dedup();
    if why.is_empty() {
        return None;
    }
    let rows = why
        .iter()
        .map(|w| long_row("  ", &capitalised(w)))
        .collect();
    Some(("What it means".into(), rows))
}

fn event_from(e: &Event) -> &str {
    let source = e.source.as_ref().and_then(|s| s.component.as_deref());
    source
        .or(e.reporting_component.as_deref())
        .unwrap_or_default()
}

fn event_row(e: &Event, now: Timestamp) -> EventRow {
    let count = e.series.as_ref().and_then(|s| s.count).or(e.count);
    let age = event_time(e).map_or_else(|| "<unknown>".into(), |t| format_age(t, now));
    let age = match count {
        Some(n) if n > 1 => format!("{age} (x{n})"),
        _ => age,
    };
    let kept = e.message.as_deref().unwrap_or_default();
    let (kept, is_cut) = kept
        .strip_suffix(CUT_MARK)
        .map_or((kept, false), |first| (first, true));
    let mut message = cut_text(message_text(Some(kept)).lines().next().unwrap_or_default());
    // A hidden end has its `…` already.
    if is_cut && !message.ends_with('…') {
        message.push('…');
    }
    EventRow {
        kind: cut_text(e.type_.as_deref().unwrap_or_default()),
        reason: cut_text(e.reason.as_deref().unwrap_or_default()),
        age,
        from: cut_text(event_from(e)),
        message,
    }
}

// Oldest first, like kubectl.
pub fn event_rows(events: &[Event], now: Timestamp) -> Vec<EventRow> {
    let mut sorted: Vec<&Event> = events.iter().collect();
    sorted.sort_by_key(|e| event_time(e));
    sorted.into_iter().map(|e| event_row(e, now)).collect()
}

// --- START FEATURE: describe-pod ---
// Facts first, in plain words. Env values never appear: describe does not read them.
pub fn describe_pod(pod: &Pod, events: &[Event], now: Timestamp) -> Describe {
    let summary = PodRow::from(pod);
    let status = pod.status.clone().unwrap_or_default();
    let qos = status.qos_class.as_deref().unwrap_or("<unknown>");
    let (_, mut rows) = meta_section(&pod.metadata, now);
    let node = format!("{}   pod IP {}", summary.node, summary.ip);
    insert_after(&mut rows, &["Namespace"], vec![row("Node", &node)]);
    let state = format!("{}   QoS {qos}", summary.status);
    insert_after(
        &mut rows,
        &["Created", "Labels"],
        vec![row("Status", &state)],
    );
    let conditions = status.conditions.unwrap_or_default();
    let mut sections = vec![(String::new(), rows)];
    sections.extend(why_section(pod, events, now));
    sections.push(containers_section(pod));
    if !conditions.is_empty() {
        let gates = pod.spec.as_ref().and_then(|s| s.readiness_gates.as_deref());
        let at_rest =
            status.phase.as_deref() == Some("Succeeded") || is_passing_through(pod, events, now);
        let gates = gates.unwrap_or_default();
        sections.push(pod_conditions(&conditions, gates, at_rest));
    }
    Describe {
        title: cut_text(&format!("Pod · {}/{}", summary.namespace, summary.name)),
        sections,
        events: event_rows(events, now),
    }
}
// --- END FEATURE: describe-pod ---

// The policies that select the pod; `policies` is None until the first answer.
pub fn policies_section(pod: &Pod, policies: Option<KindLoaded<&[NetworkPolicy]>>) -> Section {
    let cannot = |why: &str| vec![long_row("  ", &format!("× cannot be read: {why}"))];
    let rows = match policies {
        None => vec![row("", "  ◌ reading…")],
        Some(KindLoaded::Ready(all)) => {
            let selecting = all.iter().filter(|np| selects_pod(np, pod));
            let rows: Vec<Row> = selecting.map(policy_row).collect();
            if rows.is_empty() {
                vec![row("", &format!("  {NONE}"))]
            } else {
                rows
            }
        }
        Some(KindLoaded::Denied { verb, resource }) => {
            let namespace = pod.metadata.namespace.as_deref().unwrap_or_default();
            let missing = format!("{verb} + watch {resource} in {namespace}");
            cannot(&format!("403 Forbidden ({missing})"))
        }
        Some(KindLoaded::NotInstalled) => cannot("this cluster has no networkpolicies"),
        Some(KindLoaded::LoginExpired) => cannot("login expired"),
        Some(KindLoaded::Failed(text)) => cannot(&text),
    };
    ("Network policies".into(), rows)
}

fn policy_row(np: &NetworkPolicy) -> Row {
    let namespace = np.metadata.namespace.as_deref().unwrap_or_default();
    let name = np.metadata.name.as_deref().unwrap_or_default();
    let types = np.spec.as_ref().map(policy_types).unwrap_or_default();
    long_row("  ", &format!("{namespace}/{name} ({})", types.join(", ")))
}

fn condition_state(c: &NodeCondition) -> (bool, String) {
    let bad_when_true = c.type_ != "Ready";
    let ok = (c.status == "True") != bad_when_true;
    let reason = c.reason.as_deref().unwrap_or_default();
    let detail = match (ok, c.message.as_deref()) {
        (false, Some(m)) if !m.is_empty() => format!("{reason} · {}", message_text(Some(m))),
        _ => reason.to_owned(),
    };
    if c.type_ == "Ready" {
        return (ok, detail);
    }
    let answer = match c.status.as_str() {
        "True" => "yes",
        "False" => "no",
        _ => "unknown",
    };
    (ok, format!("{answer} · {detail}"))
}

fn node_conditions(conditions: &[NodeCondition]) -> Section {
    let find = |kind: &&str| conditions.iter().find(|c| c.type_ == **kind);
    let shown: Vec<&NodeCondition> = NODE_CONDITIONS.iter().filter_map(find).collect();
    let width = shown.iter().map(|c| c.type_.chars().count()).max();
    let rows = shown
        .iter()
        .map(|c| {
            let (ok, detail) = condition_state(c);
            let mark = if ok { '✓' } else { '×' };
            let pad = width.unwrap_or(0) - c.type_.chars().count();
            let text = format!("{mark} {}{}  {detail}", c.type_, " ".repeat(pad));
            long_row("  ", text.trim_end())
        })
        .collect();
    ("Conditions".into(), rows)
}

fn capacity_text(row: &NodeRow) -> String {
    let (c, a) = (&row.capacity, &row.allocatable);
    let text = |r: &crate::k8s::NodeResources| {
        format!("{} CPU · {} memory · {} pods", r.cpu, r.memory, r.pods)
    };
    if c == a {
        format!("{}   (allocatable is the same)", text(c))
    } else {
        format!("{}   allocatable {}", text(c), text(a))
    }
}

// --- START FEATURE: describe-node ---
// `pods_on` is None when the pod list is only one namespace, so a count would be wrong.
pub fn describe_node(
    node: &Node,
    pods_on: Option<usize>,
    events: &[Event],
    now: Timestamp,
) -> Describe {
    let summary = NodeRow::from(node);
    let (_, meta) = meta_section(&node.metadata, now);
    let mut rows: Vec<Row> = meta
        .into_iter()
        .filter(|(k, _)| k == "Name" || k == "Created")
        .collect();
    insert_after(&mut rows, &["Name"], vec![row("Roles", &summary.roles)]);
    let taints = if summary.taints.is_empty() {
        NONE.to_owned()
    } else {
        summary.taints.join(", ")
    };
    let system = format!(
        "{} · kernel {} · {}",
        summary.os_image, summary.kernel, summary.runtime
    );
    let facts = vec![
        row(
            "Status",
            &format!("{}   kubelet {}", summary.status, summary.version),
        ),
        row("Addresses", &summary.addresses.join("   ")),
        row("System", &system),
        row("Taints", &taints),
    ];
    insert_after(&mut rows, &["Created"], facts);
    let mut sizes = vec![row("Capacity", &capacity_text(&summary))];
    if let Some(n) = pods_on {
        sizes.push(row("Pods", &format!("{n} on this node")));
    }
    let conditions = node.status.as_ref().and_then(|s| s.conditions.as_deref());
    Describe {
        title: cut_text(&format!("Node · {}", summary.name)),
        sections: vec![
            (String::new(), rows),
            (String::new(), sizes),
            node_conditions(conditions.unwrap_or_default()),
        ],
        events: event_rows(events, now),
    }
}
// --- END FEATURE: describe-node ---

mod gateway;
mod workloads;
pub use gateway::describe_gateway_api;
use workloads::{Known, condition_mark, long_row, neutral_text};
pub(crate) use workloads::{RULE_WIDTH, backend_text, limit_text, policy_types, selects_all, wrap};
pub use workloads::{
    describe_configmap, describe_cronjob, describe_daemonset, describe_deployment, describe_hpa,
    describe_ingress, describe_job, describe_network_policy, describe_pvc, describe_service,
    describe_statefulset, pods_of_job, used_by_section, whole,
};

#[cfg(test)]
mod tests;
