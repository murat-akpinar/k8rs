use k8s_openapi::api::apps::v1::{DaemonSet, DaemonSetSpec, Deployment, StatefulSet};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job, JobCondition};
use k8s_openapi::api::core::v1::{
    Event, PersistentVolumeClaim, Pod, PodTemplateSpec, Service, TypedLocalObjectReference,
};
use k8s_openapi::api::networking::v1::{
    IPBlock, Ingress, IngressBackend, IngressRule, IngressTLS, NetworkPolicy, NetworkPolicyPeer,
    NetworkPolicyPort, NetworkPolicySpec,
};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use k8s_openapi::jiff::Timestamp;
use ratatui::text::Span;

use super::{
    Describe, KEY_WIDTH, NONE, ObjectMeta, Row, Section, event_rows, insert_after, mask_env,
    meta_section, pairs, resources_text, row, selector_text, trim_meta,
};
use crate::app::hard_wrap;
use crate::audit::{told_name, told_object, told_part, told_path, told_target};
use crate::k8s::{
    ConfigMapKeys, IngressRow, KindRow, MAX_ERROR_CHARS, PvcRow, bytes_text, cut_text,
    external_ip_text, fit_item, message_text, raw_class, strip_control,
};
use crate::ui::fit_text;
use crate::yaml::Shown;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;

// One long ConfigMap key or condition name must not push the text of the others away.
pub(super) const MAX_KEY_COLUMN: usize = 50;

fn count(n: Option<i32>) -> i32 {
    n.unwrap_or(0)
}

pub(crate) fn limit_text(limit: Option<&IntOrString>) -> String {
    match limit {
        Some(IntOrString::Int(n)) => n.to_string(),
        Some(IntOrString::String(s)) => s.clone(),
        None => "0".into(),
    }
}

fn title(kind: &str, meta: &ObjectMeta) -> String {
    let namespace = meta.namespace.as_ref().map(|ns| format!("{ns}/"));
    let name = meta.name.as_deref().unwrap_or_default();
    cut_text(&format!("{kind} · {}{name}", namespace.unwrap_or_default()))
}

// Name, namespace, created and labels, then `facts` after them.
pub(super) fn head(meta: &ObjectMeta, facts: Vec<Row>, now: Timestamp) -> Section {
    let (_, mut rows) = meta_section(meta, now);
    insert_after(&mut rows, &["Created", "Labels"], facts);
    (String::new(), rows)
}

// For a kind whose annotation values are hidden (`Shown::HIDES_ANNOTATIONS`).
pub(super) fn head_with_note_keys(meta: &ObjectMeta, facts: Vec<Row>, now: Timestamp) -> Section {
    let (title, mut rows) = head(meta, facts, now);
    for (_, note) in rows.iter_mut().filter(|(key, _)| key == "Annotation") {
        note.truncate(note.find('=').unwrap_or(note.len()));
    }
    (title, rows)
}

// Images and sizes only: env values are never read here, and the stored object has them blanked.
fn template_section(template: &PodTemplateSpec) -> Section {
    let spec = template.spec.as_ref();
    let init = spec
        .and_then(|s| s.init_containers.as_deref())
        .unwrap_or_default();
    let main = spec.map_or(&[][..], |s| s.containers.as_slice());
    let init = init.iter().map(|c| ("Init", c));
    let main = main.iter().map(|c| ("Container", c));
    let mut rows = Vec::new();
    for (label, c) in init.chain(main) {
        let image = told_name(c.image.as_deref().unwrap_or(NONE));
        rows.push(row("", &format!("  {label}   {}   {image}", c.name)));
        rows.push(row(
            "",
            &format!("    {}", resources_text(c.resources.as_ref())),
        ));
    }
    ("Pod template".into(), rows)
}

// `(type, status, reason, message)`.
type Cond = (String, String, Option<String>, Option<String>);

fn cond(
    kind: Option<String>,
    status: Option<String>,
    reason: Option<String>,
    message: Option<String>,
) -> Cond {
    (
        cut_text(&kind.unwrap_or_default()),
        status.unwrap_or_default(),
        reason,
        message.map(|m| message_text(Some(&m))),
    )
}

// The types whose meaning is known: good when True, and bad when True.
pub(super) type Known = (&'static [&'static str], &'static [&'static str]);

// `·` for a type that is not known: its name does not say whether True is good.
pub(super) fn condition_mark(kind: &str, status: &str, (good, bad): Known) -> char {
    match (good.contains(&kind), bad.contains(&kind)) {
        (false, false) => '·',
        (true, _) if status == "True" => '✓',
        (_, true) if status == "False" => '✓',
        _ => '×',
    }
}

// A state that somebody chose or that is a normal part of scaling, though its status alone looks bad.
fn at_rest(kind: &str, status: &str, reason: Option<&str>) -> bool {
    matches!(
        (kind, status, reason.unwrap_or_default()),
        (
            "Progressing",
            "Unknown",
            "DeploymentPaused" | "DeploymentResumed"
        ) | (
            "ScalingLimited",
            "True",
            "TooFewReplicas" | "ScaleUpLimit" | "ScaleDownLimit"
        ) | ("ScalingActive", "False", "ScalingDisabled")
            | ("Unused", "True", "NoPodsUsingPVC")
    )
}

fn conditions_section(conditions: Vec<Cond>, known: Known) -> Option<Section> {
    let width = conditions.iter().map(|c| c.0.chars().count()).max()?;
    let width = width.min(MAX_KEY_COLUMN);
    let rows = conditions
        .iter()
        .map(|(kind, status, reason, message)| {
            let mark = match condition_mark(kind, status, known) {
                '×' if at_rest(kind, status, reason.as_deref()) => '·',
                mark => mark,
            };
            let detail = match (mark, message.as_deref().filter(|m| !m.is_empty())) {
                ('×' | '·', Some(m)) => m,
                _ => reason.as_deref().unwrap_or_default(),
            };
            let detail = if mark == '·' {
                neutral_text(status, detail)
            } else {
                detail.to_owned()
            };
            let pad = " ".repeat(width.saturating_sub(kind.chars().count()));
            long_row("  ", format!("{mark} {kind}{pad}  {detail}").trim_end())
        })
        .collect();
    Some(("Conditions".into(), rows))
}

pub(super) fn neutral_text(status: &str, detail: &str) -> String {
    let sep = if detail.is_empty() { "" } else { " · " };
    format!("{}{sep}{detail}", cut_text(status))
}

fn selector(selector: &LabelSelector) -> Row {
    row("Selector", &selector_text(selector))
}

pub(super) fn finish(
    kind: &str,
    meta: &ObjectMeta,
    sections: Vec<Option<Section>>,
    events: &[Event],
    now: Timestamp,
) -> Describe {
    Describe {
        title: title(kind, meta),
        sections: sections.into_iter().flatten().collect(),
        events: event_rows(events, now),
    }
}

// What a describe view keeps of a workload: env values blanked before the object is held at
// all (security.md), the hidden annotations dropped, the others bounded (the template's too).
pub fn whole<K: Shown>(obj: &K) -> K {
    let mut obj = obj.clone();
    obj.pod_spec_mut().into_iter().for_each(mask_env);
    trim_meta(obj.meta_mut());
    if K::HIDES_ANNOTATIONS {
        let notes = obj.meta_mut().annotations.iter_mut().flatten();
        notes.for_each(|(_, value)| value.clear());
    }
    obj.inner_metas_mut().into_iter().for_each(trim_meta);
    obj
}

// --- START FEATURE: describe-workloads ---
// Facts of a workload object and its pod template, in plain words. The template's env is not
// read; the object is also masked where the watch delivers it (`whole`).
pub fn describe_deployment(obj: &Deployment, events: &[Event], now: Timestamp) -> Describe {
    let spec = &obj.spec;
    let status = obj.status.clone().unwrap_or_default();
    let rolling = spec
        .strategy
        .as_ref()
        .and_then(|s| s.rolling_update.as_ref());
    let kind = spec.strategy.as_ref().and_then(|s| s.type_.as_deref());
    let strategy = match kind.unwrap_or("RollingUpdate") {
        "RollingUpdate" => format!(
            "RollingUpdate · at most {} unavailable, {} extra",
            limit_text(rolling.and_then(|r| r.max_unavailable.as_ref())),
            limit_text(rolling.and_then(|r| r.max_surge.as_ref()))
        ),
        other => other.to_owned(),
    };
    let replicas = format!(
        "{} wanted · {} updated · {} ready · {} available",
        spec.replicas.unwrap_or(1),
        count(status.updated_replicas),
        count(status.ready_replicas),
        count(status.available_replicas)
    );
    let facts = vec![
        selector(&spec.selector),
        row("Replicas", &replicas),
        row("Strategy", &strategy),
    ];
    let conditions = status.conditions.into_iter().flatten();
    let conditions = conditions.map(|c| cond(c.type_, c.status, c.reason, c.message));
    let sections = vec![
        Some(head(&obj.metadata, facts, now)),
        Some(template_section(&spec.template)),
        conditions_section(conditions.collect(), DEPLOYMENT_CONDITIONS),
    ];
    finish("Deployment", &obj.metadata, sections, events, now)
}

pub fn describe_statefulset(obj: &StatefulSet, events: &[Event], now: Timestamp) -> Describe {
    let spec = &obj.spec;
    let status = obj.status.clone().unwrap_or_default();
    let replicas = format!(
        "{} wanted · {} current · {} updated · {} ready",
        spec.replicas.unwrap_or(1),
        count(status.current_replicas),
        count(status.updated_replicas),
        count(status.ready_replicas)
    );
    let update = spec
        .update_strategy
        .as_ref()
        .and_then(|s| s.type_.as_deref());
    let mut facts = vec![
        selector(&spec.selector),
        row("Replicas", &replicas),
        row("Strategy", update.unwrap_or("RollingUpdate")),
    ];
    if let Some(service) = spec.service_name.as_deref().filter(|s| !s.is_empty()) {
        facts.push(row("Service", service));
    }
    let conditions = status.conditions.into_iter().flatten();
    let conditions = conditions.map(|c| cond(c.type_, c.status, c.reason, c.message));
    let sections = vec![
        Some(head(&obj.metadata, facts, now)),
        Some(template_section(&spec.template)),
        conditions_section(conditions.collect(), (&[], &[])),
    ];
    finish("StatefulSet", &obj.metadata, sections, events, now)
}

fn daemonset_strategy(spec: &DaemonSetSpec) -> String {
    let strategy = spec.update_strategy.as_ref();
    let rolling = strategy.and_then(|s| s.rolling_update.as_ref());
    match strategy
        .and_then(|s| s.type_.as_deref())
        .unwrap_or("RollingUpdate")
    {
        "RollingUpdate" => format!(
            "RollingUpdate · at most {} unavailable",
            limit_text(rolling.and_then(|r| r.max_unavailable.as_ref()))
        ),
        other => other.to_owned(),
    }
}

pub fn describe_daemonset(obj: &DaemonSet, events: &[Event], now: Timestamp) -> Describe {
    let spec = &obj.spec;
    let status = obj.status.clone().unwrap_or_default();
    let nodes = format!(
        "{} wanted · {} running · {} ready · {} updated · {} available",
        status.desired_number_scheduled,
        status.current_number_scheduled,
        status.number_ready,
        count(status.updated_number_scheduled),
        count(status.number_available)
    );
    let how = daemonset_strategy(spec);
    let node_selector = spec
        .template
        .spec
        .as_ref()
        .and_then(|p| p.node_selector.as_ref());
    let on = node_selector.map_or_else(|| NONE.to_owned(), pairs);
    let mut facts = vec![
        selector(&spec.selector),
        row("Nodes", &nodes),
        row("Node selector", &on),
        row("Strategy", &how),
    ];
    if status.number_misscheduled > 0 {
        let text = format!(
            "{} on nodes that should not run it",
            status.number_misscheduled
        );
        facts.insert(2, row("Misscheduled", &text));
    }
    let conditions = status.conditions.into_iter().flatten();
    let conditions = conditions.map(|c| cond(c.type_, c.status, c.reason, c.message));
    let sections = vec![
        Some(head(&obj.metadata, facts, now)),
        Some(template_section(&spec.template)),
        conditions_section(conditions.collect(), (&[], &[])),
    ];
    finish("DaemonSet", &obj.metadata, sections, events, now)
}

// Server defaults of the batch API, shown when the object leaves a field unset.
const DEFAULT_BACKOFF_LIMIT: i32 = 6;
const DEFAULT_PARALLELISM: i32 = 1;
const DEFAULT_SUCCESS_HISTORY: i32 = 3;
const DEFAULT_FAILED_HISTORY: i32 = 1;
const DEFAULT_CONCURRENCY: &str = "Allow";

const JOB_CONDITIONS: Known = (
    &["Complete", "SuccessCriteriaMet"],
    &["Failed", "FailureTarget"],
);
const DEPLOYMENT_CONDITIONS: Known = (&["Available", "Progressing"], &["ReplicaFailure"]);

// `ScalingLimited`: the HPA is pinned at its maximum; `at_rest` has the other reasons.
const HPA_CONDITIONS: Known = (&["AbleToScale", "ScalingActive"], &["ScalingLimited"]);

fn job_conditions(conditions: Option<Vec<JobCondition>>) -> Option<Section> {
    let all = conditions
        .into_iter()
        .flatten()
        .map(|c| cond(Some(c.type_), Some(c.status), c.reason, c.message));
    conditions_section(all.collect(), JOB_CONDITIONS)
}

// The pods whose controller owner is this Job, by uid (a name could belong to an older Job).
pub fn pods_of_job<'a>(job: &Job, pods: &'a [Pod]) -> Vec<&'a Pod> {
    let uid = job.metadata.uid.as_deref().filter(|u| !u.is_empty());
    let owned = |p: &&Pod| {
        let mut owners = p.metadata.owner_references.iter().flatten();
        owners.any(|o| o.controller == Some(true) && Some(o.uid.as_str()) == uid)
    };
    pods.iter().filter(owned).collect()
}

fn sorted_names<'a>(pods: &[&'a Pod]) -> Vec<&'a str> {
    let names = pods.iter().filter_map(|p| p.metadata.name.as_deref());
    let mut names: Vec<&str> = names.collect();
    names.sort_unstable();
    names
}

fn pods_section(pods: &[&Pod]) -> Section {
    let names = sorted_names(pods);
    let rows = names.into_iter().map(|n| row("", n)).collect::<Vec<_>>();
    let rows = if rows.is_empty() {
        vec![row("", NONE)]
    } else {
        rows
    };
    ("Pods".into(), rows)
}

const MAX_USERS: usize = 20;

pub fn used_by_section(pods: &[&Pod]) -> Section {
    let names = sorted_names(pods);
    let shown = names.iter().take(MAX_USERS);
    let mut rows: Vec<Row> = shown.map(|n| row("", &format!("  {n}"))).collect();
    if rows.is_empty() {
        rows.push(row("", "  no pod right now"));
    }
    if names.len() > MAX_USERS {
        rows.push(row("", &format!("  +{} more", names.len() - MAX_USERS)));
    }
    ("Used by".into(), rows)
}

// `pods` are the Job's own; None when the pod list cannot say, and the section is left out.
pub fn describe_job(
    job: &Job,
    pods: Option<Vec<&Pod>>,
    events: &[Event],
    now: Timestamp,
) -> Describe {
    let spec = job.spec.clone().unwrap_or_default();
    let status = job.status.clone().unwrap_or_default();
    let wanted = spec
        .completions
        .map_or_else(|| NONE.to_owned(), |n| n.to_string());
    let mut facts = Vec::new();
    facts.extend(spec.selector.as_ref().map(selector));
    facts.push(row(
        "Completions",
        &format!("{} succeeded · {wanted} wanted", count(status.succeeded)),
    ));
    facts.push(row(
        "Parallelism",
        &spec.parallelism.unwrap_or(DEFAULT_PARALLELISM).to_string(),
    ));
    facts.push(row(
        "Backoff limit",
        &spec
            .backoff_limit
            .unwrap_or(DEFAULT_BACKOFF_LIMIT)
            .to_string(),
    ));
    facts.push(row(
        "Pods",
        &format!(
            "{} active · {} succeeded · {} failed",
            count(status.active),
            count(status.succeeded),
            count(status.failed)
        ),
    ));
    if spec.suspend == Some(true) {
        facts.push(row("Suspended", "yes"));
    }
    let template = Some(template_section(&spec.template));
    let sections = vec![
        Some(head(&job.metadata, facts, now)),
        pods.map(|p| pods_section(&p)),
        template,
        job_conditions(status.conditions),
    ];
    finish("Job", &job.metadata, sections, events, now)
}

fn cronjob_facts(cj: &CronJob, now: Timestamp) -> Vec<Row> {
    let spec = &cj.spec;
    let status = cj.status.clone().unwrap_or_default();
    let active: Vec<&str> = status
        .active
        .iter()
        .flatten()
        .filter_map(|r| r.name.as_deref())
        .collect();
    let active = if active.is_empty() {
        NONE.to_owned()
    } else {
        active.join(", ")
    };
    let last = status.last_schedule_time.as_ref().map_or_else(
        || NONE.to_owned(),
        |t| format!("{} ago", crate::ui::format_age(t.0, now)),
    );
    let kept = format!(
        "{} successful · {} failed",
        spec.successful_jobs_history_limit
            .unwrap_or(DEFAULT_SUCCESS_HISTORY),
        spec.failed_jobs_history_limit
            .unwrap_or(DEFAULT_FAILED_HISTORY)
    );
    let mut facts = vec![row("Schedule", &spec.schedule)];
    facts.extend(spec.time_zone.as_deref().map(|z| row("Time zone", z)));
    facts.extend([
        row(
            "Suspended",
            if spec.suspend == Some(true) {
                "yes"
            } else {
                "no"
            },
        ),
        row(
            "Concurrency",
            spec.concurrency_policy
                .as_deref()
                .unwrap_or(DEFAULT_CONCURRENCY),
        ),
        row("Active jobs", &active),
        row("Last schedule", &last),
        row("History kept", &kept),
    ]);
    facts
}

pub fn describe_cronjob(cj: &CronJob, events: &[Event], now: Timestamp) -> Describe {
    let facts = cronjob_facts(cj, now);
    let template = cj
        .spec
        .job_template
        .spec
        .as_ref()
        .map(|j| template_section(&j.template));
    let sections = vec![Some(head(&cj.metadata, facts, now)), template, None];
    finish("CronJob", &cj.metadata, sections, events, now)
}

const MAX_METRICS: usize = 20;

// One metric a line. A line is not cut again: `told_part` has cut the name, and a second cut would
// take the value after it. It breaks by width alone and goes on deeper: a name may hold spaces, and
// a break at one would hide how many there are, or let its end read as the next metric.
fn metric_lines(text: &str) -> Vec<String> {
    let width = RULE_WIDTH - KEY_WIDTH;
    let parts = hard_wrap(text, width, width - 2).into_iter().enumerate();
    parts
        .map(|(i, part)| format!("{}{part}", if i > 0 { "  " } else { "" }))
        .collect()
}

fn metrics_row(hpa: &HorizontalPodAutoscaler) -> Row {
    let all = crate::k8s::metric_texts(hpa, told_part);
    if all.is_empty() {
        return row("Metrics", NONE);
    }
    let shown = all.iter().take(MAX_METRICS);
    let mut lines: Vec<String> = shown.flat_map(|m| metric_lines(m)).collect();
    if all.len() > MAX_METRICS {
        lines.push(format!("+{} more", all.len() - MAX_METRICS));
    }
    ("Metrics".to_owned(), lines.join("\n"))
}

pub fn describe_hpa(hpa: &HorizontalPodAutoscaler, events: &[Event], now: Timestamp) -> Describe {
    let spec = &hpa.spec;
    let status = hpa.status.clone().unwrap_or_default();
    let target = &spec.scale_target_ref;
    let min = spec
        .min_replicas
        .map_or_else(|| "<unset>".to_owned(), |n| n.to_string());
    let facts = vec![
        row("Reference", &told_object(&target.kind, None, &target.name)),
        metrics_row(hpa),
        row("Min replicas", &min),
        row("Max replicas", &spec.max_replicas.to_string()),
        row(
            "Replicas",
            &format!(
                "{} current · {} desired",
                count(status.current_replicas),
                status.desired_replicas
            ),
        ),
    ];
    let conditions = status.conditions.into_iter().flatten();
    let conditions = conditions.map(|c| cond(Some(c.type_), Some(c.status), c.reason, c.message));
    let sections = vec![
        Some(head(&hpa.metadata, facts, now)),
        conditions_section(conditions.collect(), HPA_CONDITIONS),
    ];
    finish(
        "HorizontalPodAutoscaler",
        &hpa.metadata,
        sections,
        events,
        now,
    )
}

// `Unused` is True when no pod uses the claim (`at_rest`); `FileSystemResizePending` waits for the
// user to restart a pod, and only a `×` shows its message; the others report a failed resize or change.
const PVC_CONDITIONS: Known = (
    &[],
    &[
        "Unused",
        "FileSystemResizePending",
        "ControllerResizeError",
        "NodeResizeError",
        "ModifyVolumeError",
    ],
);

// The facts are the table's own cells, so the two views cannot disagree; but the two names the
// API does not check are read again, because a cell has lost what they hide.
pub fn describe_pvc(pvc: &PersistentVolumeClaim, events: &[Event], now: Timestamp) -> Describe {
    let cells = PvcRow::from_obj(pvc);
    let spec = pvc.spec.as_ref();
    let mode = spec.and_then(|s| s.volume_mode.as_deref());
    let class = raw_class(
        &pvc.metadata,
        spec.and_then(|s| s.storage_class_name.as_ref()),
    );
    let volume = spec.and_then(|s| s.volume_name.as_deref());
    let or_none = |key: &str, value: &str| row(key, if value.is_empty() { NONE } else { value });
    let facts = vec![
        or_none("StorageClass", &told_name(class)),
        or_none("Status", &cells.status),
        or_none("Volume", &told_name(volume.unwrap_or_default())),
        or_none("Capacity", &cells.capacity),
        or_none("Access modes", &cells.access_modes),
        or_none("Volume mode", mode.unwrap_or_default()),
    ];
    let conditions = pvc
        .status
        .iter()
        .flat_map(|s| s.conditions.iter().flatten());
    let conditions = conditions
        .cloned()
        .map(|c| cond(Some(c.type_), Some(c.status), c.reason, c.message));
    let sections = vec![
        Some(head(&pvc.metadata, facts, now)),
        conditions_section(conditions.collect(), PVC_CONDITIONS),
    ];
    finish(
        "PersistentVolumeClaim",
        &pvc.metadata,
        sections,
        events,
        now,
    )
}

pub fn describe_configmap(cm: &ConfigMapKeys, events: &[Event], now: Timestamp) -> Describe {
    let can_change = row("Can change", if cm.immutable { "no" } else { "yes" });
    let names: Vec<String> = cm
        .keys
        .iter()
        .map(|k| fit_text(&strip_control(&k.name), MAX_KEY_COLUMN))
        .collect();
    let width = names.iter().map(|n| n.chars().count()).max().unwrap_or(0);
    let sized = cm.keys.iter().zip(&names).map(|(key, name)| {
        let binary = if key.binary { " · binary" } else { "" };
        row(
            "",
            &format!("  {name:width$}  {}{binary}", bytes_text(key.bytes)),
        )
    });
    let mut data: Vec<Row> = sized.collect();
    if data.is_empty() {
        data.push(row("", "  no keys"));
    }
    let sections = vec![
        Some(head(&cm.metadata, vec![can_change], now)),
        Some(("Data".into(), data)),
    ];
    finish("ConfigMap", &cm.metadata, sections, events, now)
}

// Told as it stands, as `target_text` for the Gateway API.
pub(crate) fn backend_text(backend: &IngressBackend) -> String {
    if let Some(service) = &backend.service {
        let port = service.port.as_ref();
        let number = port.and_then(|p| p.number).filter(|&n| n != 0);
        let port = number
            .map(|n| n.to_string())
            .or_else(|| port.and_then(|p| p.name.as_deref().map(told_target)));
        let port = port.map(|p| format!(":{p}")).unwrap_or_default();
        return cut_text(&format!("{}{port}", told_target(&service.name)));
    }
    let resource = backend.resource.as_ref();
    let told =
        |r: &TypedLocalObjectReference| told_object(&r.kind, r.api_group.as_deref(), &r.name);
    resource.map_or_else(|| NONE.into(), told)
}

const INDENT: &str = "  ";

fn rule_lines(rule: &IngressRule) -> Vec<Row> {
    let host = rule.host.as_deref().filter(|h| !h.is_empty());
    let host = host.unwrap_or("*");
    let paths = rule.http.iter().flat_map(|http| &http.paths);
    paths
        .map(|p| {
            let path = told_path(p.path.as_deref().unwrap_or_default());
            let to = format!(" → {}", backend_text(&p.backend));
            // A long path is cut itself: `row` would cut its closing quote and the target away.
            let room = MAX_ERROR_CHARS.saturating_sub(INDENT.len() + to.chars().count());
            let from = fit_item(&format!("{host}{path}"), room.max(MAX_ERROR_CHARS / 2));
            row("", &format!("{INDENT}{from}{to}"))
        })
        .collect()
}

// The Secret is only named; it is never read.
fn tls_line(tls: &IngressTLS) -> Row {
    let secret = tls.secret_name.as_deref().unwrap_or(NONE);
    let hosts = tls.hosts.as_deref().unwrap_or_default().join(", ");
    let hosts = if hosts.is_empty() { "*" } else { &hosts };
    row("", &format!("  {secret} → {hosts}"))
}

pub fn describe_ingress(ing: &Ingress, events: &[Event], now: Timestamp) -> Describe {
    let cells = IngressRow::from_obj(ing);
    let spec = ing.spec.clone().unwrap_or_default();
    let address = Some(cells.address.as_str()).filter(|a| !a.is_empty());
    // The table's own text, but broken after a comma.
    let (key, address) = long_fact("Address", &address.unwrap_or(NONE).replace(',', ", "));
    let backend = spec.default_backend.as_ref().map(backend_text);
    let facts = vec![
        row("Class", spec.ingress_class_name.as_deref().unwrap_or(NONE)),
        (key, address.replace(", ", ",")),
        row("Backend", backend.as_deref().unwrap_or(NONE)),
    ];
    let rules: Vec<Row> = spec.rules.iter().flatten().flat_map(rule_lines).collect();
    let tls: Vec<Row> = spec.tls.iter().flatten().map(tls_line).collect();
    let section = |name: &str, rows: Vec<Row>| (!rows.is_empty()).then(|| (name.to_owned(), rows));
    let sections = vec![
        Some(head_with_note_keys(&ing.metadata, facts, now)),
        section("Rules", rules),
        section("TLS", tls),
    ];
    finish("Ingress", &ing.metadata, sections, events, now)
}

pub(crate) fn selects_all(selector: &LabelSelector) -> bool {
    let labels = selector.match_labels.as_ref();
    let expressions = selector.match_expressions.as_ref();
    labels.is_none_or(|l| l.is_empty()) && expressions.is_none_or(|e| e.is_empty())
}

// `all pods`, or `pods <selector>`; the same for namespaces.
fn chosen(noun: &str, selector: &LabelSelector) -> String {
    if selects_all(selector) {
        format!("all {noun}")
    } else {
        format!("{noun} {}", selector_text(selector))
    }
}

fn peer_text(peer: &NetworkPolicyPeer) -> String {
    if let Some(IPBlock { cidr, except }) = &peer.ip_block {
        let except = except.as_deref().unwrap_or_default();
        return if except.is_empty() {
            cidr.clone()
        } else {
            format!("{cidr} except {}", except.join(", "))
        };
    }
    match (&peer.pod_selector, &peer.namespace_selector) {
        (Some(pods), None) => format!("{} in the namespace", chosen("pods", pods)),
        (pods, Some(namespaces)) => {
            let pods = pods.clone().unwrap_or_default();
            format!(
                "{} in {}",
                chosen("pods", &pods),
                chosen("namespaces", namespaces)
            )
        }
        (None, None) => NONE.to_owned(),
    }
}

fn policy_port_text(port: &NetworkPolicyPort) -> String {
    let protocol = port.protocol.as_deref().unwrap_or("TCP");
    match (&port.port, port.end_port) {
        (None, _) => format!("all {protocol} ports"),
        (Some(IntOrString::Int(from)), Some(to)) => format!("{from}-{to}/{protocol}"),
        (Some(IntOrString::Int(n)), None) => format!("{n}/{protocol}"),
        (Some(IntOrString::String(name)), _) => format!("{name}/{protocol}"),
    }
}

// What an 80-column terminal draws of a row: borders, scrollbar column and indent take five.
pub(crate) const RULE_WIDTH: usize = 75;

fn cells(text: &str) -> usize {
    Span::raw(text).width()
}

// Breaks at spaces, or inside a word that is longer than a line; `width` counts cells.
pub(crate) fn wrap(text: &str, indent: &str, deeper: &str, width: usize) -> Vec<String> {
    wrap_words(text.split(' '), indent, deeper, width)
}

fn wrap_words<'a>(
    words: impl Iterator<Item = &'a str>,
    indent: &str,
    deeper: &str,
    width: usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = indent.to_owned();
    let mut fresh = true;
    for word in words {
        if !fresh && cells(&line) + 1 + cells(word) > width {
            lines.push(std::mem::replace(&mut line, deeper.to_owned()));
            fresh = true;
        } else if !fresh {
            line.push(' ');
        }
        let first = width.saturating_sub(cells(&line));
        let rest = width.saturating_sub(cells(deeper));
        for (i, part) in hard_wrap(word, first, rest).into_iter().enumerate() {
            if i > 0 {
                lines.push(std::mem::replace(&mut line, deeper.to_owned()));
            }
            line.push_str(part);
        }
        fresh = fresh && word.is_empty();
    }
    lines.push(line);
    lines
}

// A rule goes on in deeper lines instead of losing its end, where the ports are.
pub(super) fn wrap_rule(text: &str) -> Vec<String> {
    let (mut quoted, mut escaped) = (false, false);
    // A name in quotes is one word: broken at a space, its end would read as a rule of its own.
    // One longer than a line is still broken by width; only the deeper lines tell it then.
    let words = text.split(move |c| {
        let plain = !std::mem::replace(&mut escaped, false);
        escaped = quoted && plain && c == '\\';
        quoted ^= plain && c == '"';
        c == ' ' && !quoted
    });
    wrap_words(words, "  ", "    ", RULE_WIDTH)
}

// One free row that goes on in deeper lines; they stay one row, so they keep its mark's colour.
pub(super) fn long_row(indent: &str, text: &str) -> Row {
    let deeper = format!("{indent}    ");
    let lines = wrap(&cut_text(text), indent, &deeper, RULE_WIDTH);
    (String::new(), lines.join("\n"))
}

// A list that goes on under its own column.
pub(super) fn long_fact(key: &str, list: &str) -> Row {
    let lines = wrap(&cut_text(list), "", "", RULE_WIDTH - KEY_WIDTH);
    (key.to_owned(), lines.join("\n"))
}

// Cut here, before the per-peer loop: the work must not grow as peers × ports.
pub(super) fn ports_text(ports: &[NetworkPolicyPort]) -> String {
    if ports.is_empty() {
        return "all ports".to_owned();
    }
    let all: Vec<String> = ports.iter().map(policy_port_text).collect();
    cut_text(&all.join(", "))
}

// One line per peer; a rule without peers allows every one, and without ports every port.
fn policy_lines(
    word: &str,
    peers: Option<&[NetworkPolicyPeer]>,
    ports: Option<&[NetworkPolicyPort]>,
) -> Vec<Row> {
    let ports = ports_text(ports.unwrap_or_default());
    let mut peers: Vec<String> = peers.unwrap_or_default().iter().map(peer_text).collect();
    if peers.is_empty() {
        peers.push("anywhere".into());
    }
    let line = |peer: &String| cut_text(&format!("{word} {peer} · {ports}"));
    let lines = peers.iter().flat_map(|p| wrap_rule(&line(p)));
    lines.map(|l| (String::new(), l)).collect()
}

// The API server's own default when the policy names no type.
pub(crate) fn policy_types(spec: &NetworkPolicySpec) -> Vec<String> {
    let named = spec.policy_types.clone().unwrap_or_default();
    if !named.is_empty() {
        return named;
    }
    let egress = spec.egress.as_ref().is_some_and(|e| !e.is_empty());
    let types = if egress {
        &["Ingress", "Egress"][..]
    } else {
        &["Ingress"]
    };
    types.iter().map(|t| (*t).to_owned()).collect()
}

fn direction(title: &str, affected: bool, lines: Vec<Row>) -> Section {
    let rows = match (affected, lines.is_empty()) {
        (false, _) => vec![row("", "  not affected by this policy")],
        (true, true) => vec![row("", "  this policy allows nothing")],
        (true, false) => lines,
    };
    (title.to_owned(), rows)
}

pub fn describe_network_policy(np: &NetworkPolicy, events: &[Event], now: Timestamp) -> Describe {
    let spec = np.spec.clone().unwrap_or_default();
    let types = policy_types(&spec);
    let affects = |name: &str| types.iter().any(|t| t == name);
    let pods = spec.pod_selector.clone().unwrap_or_default();
    let applies = if selects_all(&pods) {
        "all pods in the namespace".to_owned()
    } else {
        cut_text(&chosen("pods", &pods))
    };
    let facts = vec![
        ("Applies to".to_owned(), applies),
        row("Policy types", &types.join(", ")),
    ];
    let ingress = spec.ingress.iter().flatten();
    let ingress = ingress.flat_map(|r| policy_lines("from", r.from.as_deref(), r.ports.as_deref()));
    let egress = spec.egress.iter().flatten();
    let egress = egress.flat_map(|r| policy_lines("to", r.to.as_deref(), r.ports.as_deref()));
    let sections = vec![
        Some(head(&np.metadata, facts, now)),
        Some(direction(
            "Ingress (incoming)",
            affects("Ingress"),
            ingress.collect(),
        )),
        Some(direction(
            "Egress (outgoing)",
            affects("Egress"),
            egress.collect(),
        )),
    ];
    finish("NetworkPolicy", &np.metadata, sections, events, now)
}

fn port_line(p: &k8s_openapi::api::core::v1::ServicePort) -> String {
    let target = match &p.target_port {
        Some(IntOrString::Int(n)) => n.to_string(),
        Some(IntOrString::String(s)) => s.clone(),
        None => p.port.to_string(),
    };
    let protocol = p.protocol.as_deref().unwrap_or("TCP");
    let node = p.node_port.filter(|&n| n > 0);
    let node = node.map_or_else(String::new, |n| format!("   node port {n}"));
    let name = p.name.as_deref().unwrap_or("-");
    format!("  {name}   {}/{protocol} → {target}{node}", p.port)
}

pub fn describe_service(obj: &Service, events: &[Event], now: Timestamp) -> Describe {
    let spec = obj.spec.clone().unwrap_or_default();
    let kind = spec.type_.clone().unwrap_or_else(|| "ClusterIP".into());
    let chosen = match &spec.selector {
        Some(map) if !map.is_empty() => pairs(map),
        _ => NONE.to_owned(),
    };
    let ips = match spec.cluster_ips.as_deref() {
        Some(all) if all.len() > 1 => all.join(", "),
        _ => spec.cluster_ip.clone().unwrap_or_else(|| NONE.into()),
    };
    let facts = vec![
        row("Type", &kind),
        row("Selector", &chosen),
        row("Cluster IP", &ips),
        row("External IP", &external_ip_text(obj)),
        row(
            "Affinity",
            spec.session_affinity.as_deref().unwrap_or("None"),
        ),
    ];
    let lines: Vec<Row> = spec
        .ports
        .iter()
        .flatten()
        .map(|p| row("", &port_line(p)))
        .collect();
    let ports = (!lines.is_empty()).then(|| ("Ports".to_owned(), lines));
    let sections = vec![Some(head_with_note_keys(&obj.metadata, facts, now)), ports];
    finish("Service", &obj.metadata, sections, events, now)
}
// --- END FEATURE: describe-workloads ---
