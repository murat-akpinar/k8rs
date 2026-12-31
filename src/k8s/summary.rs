use std::collections::HashSet;
use std::hash::Hash;

use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{
    ConfigMap, Event, PersistentVolume, PersistentVolumeClaim, PodTemplateSpec, Service,
    ServiceAccount,
};
use k8s_openapi::api::networking::v1::{Ingress, IngressClass, NetworkPolicy};
use k8s_openapi::api::rbac::v1::{PolicyRule, RoleRef, Subject};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use k8s_openapi::jiff::Timestamp;

use super::config_maps::{bytes_text, key_sizes};
use super::events::EventListRow;
use super::hpas::{HpaRow, targets_text};
use super::ingresses::{IngressClassRow, IngressRow};
use super::jobs::{CronJobRow, JobRow};
use super::kinds::{KindRow, Mark};
use super::services::{MAX_SELECTOR_LABELS, NONE, PENDING, ServicePods, ServiceRow};
use super::storage::{PvRow, PvcRow, StorageClassRow, raw_class, storage};
use super::{cut_text, strip_control};
use crate::audit::{told_before_group, told_name, told_object, told_part, told_target};
use crate::describe::{backend_text, limit_text, policy_types, selector_text, selects_all};
use crate::rules::hpa_findings;
use crate::ui::{fit_text, format_age};

const NOT_SET: &str = "not set";
const DEFAULT_RETRIES: i32 = 6;
// Three lists and the words between them fit in what `bounded` keeps.
const LIST_MAX: usize = 120;
const RULE_LABELS: [&str; 4] = ["Rule 1", "Rule 2", "Rule 3", "Rule 4"];

// --- START FEATURE: row-summary ---
// What the box under the Resources table says about one object: a sentence and up to four facts.
// Built only through `sentence` and `fact`, which strip and cut API text; env values are never read,
// and of the annotations only those a table column shows (the class names, the default marks).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    text: String,
    // Drawn as ` <age> ago` after the text, at draw time.
    since: Option<Timestamp>,
    end: &'static str,
}

impl Live {
    pub fn text(&self, now: Timestamp) -> String {
        match self.since {
            Some(since) => format!("{}{} ago{}", self.text, format_age(since, now), self.end),
            None => self.text.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    pub label: &'static str,
    pub value: Live,
    // `(part, whole)` of the bar before the value.
    pub gauge: Option<(i32, i32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub sentence: Live,
    pub facts: Vec<Fact>,
}

fn sentence(text: &str) -> Live {
    Live {
        text: cut_text(text),
        ..Live::default()
    }
}

fn fact(label: &'static str, value: &str) -> Fact {
    Fact {
        label,
        value: sentence(value),
        gauge: None,
    }
}

fn gauge(label: &'static str, part: i32, whole: i32) -> Fact {
    Fact {
        gauge: Some((part, whole)),
        ..fact(label, &format!("{part} / {whole}"))
    }
}

// A bar that is `percent` full; the value says the rest.
pub(crate) fn gauge_fact(label: &'static str, percent: u64, value: &str) -> Fact {
    Fact {
        gauge: Some((i32::try_from(percent).unwrap_or(i32::MAX), 100)),
        ..fact(label, value)
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

pub(crate) fn plain(text: &str, facts: &[(&'static str, String)]) -> Summary {
    Summary {
        sentence: sentence(text),
        facts: facts.iter().map(|(l, v)| fact(l, v)).collect(),
    }
}

pub(super) fn being_deleted() -> Live {
    sentence("Being deleted.")
}

fn images(template: &PodTemplateSpec) -> Fact {
    let containers = template.spec.iter().flat_map(|s| &s.containers);
    let images: Vec<String> = containers
        .filter_map(|c| c.image.as_deref().map(told_name))
        .collect();
    fact("Image", &images.join(", "))
}

fn selector(selector: &LabelSelector) -> Fact {
    fact("Selector", &selector_text(selector))
}

fn rolling(kind: Option<&String>, limits: &[(&str, Option<&IntOrString>)]) -> Fact {
    let kind = kind.map_or("RollingUpdate", String::as_str);
    let mut parts = vec![kind.to_owned()];
    if kind == "RollingUpdate" {
        let set = limits.iter().filter_map(|(name, l)| Some((name, (*l)?)));
        parts.extend(set.map(|(name, l)| format!("{name} {}", limit_text(Some(l)))));
    }
    fact("Strategy", &parts.join(" · "))
}

// `exist` leaves out a pod that failed or is being deleted.
fn pods_ready(mark: Mark, (ready, desired): (i32, i32), exist: i32) -> Live {
    sentence(&match (mark, desired) {
        (Mark::Error, 1) if exist == 0 => "No pod is running or starting; 1 is wanted.".into(),
        (Mark::Error, n) if exist == 0 => {
            format!("No pod is running or starting; {n} are wanted.")
        }
        (Mark::None, _) => "Scaled to zero: it runs no pods.".into(),
        (Mark::Ok, 1) => "The one pod is ready.".into(),
        (Mark::Ok, n) => format!("All {n} pods are ready."),
        (Mark::Error, 1) => "The one pod is not ready.".into(),
        (Mark::Error, n) => format!("None of the {n} pods is ready."),
        (Mark::Warn, n) if ready == 1 => format!("1 of {n} pods is ready."),
        (Mark::Warn, n) => format!("{ready} of {n} pods are ready."),
    })
}

pub(super) fn deployment(obj: &Deployment, mark: Mark, ready: (i32, i32)) -> Summary {
    let strategy = obj.spec.strategy.as_ref();
    let limits = strategy.and_then(|s| s.rolling_update.as_ref());
    let limits = [
        ("max surge", limits.and_then(|r| r.max_surge.as_ref())),
        (
            "max unavailable",
            limits.and_then(|r| r.max_unavailable.as_ref()),
        ),
    ];
    let exist = obj.status.as_ref().and_then(|s| s.replicas).unwrap_or(0);
    Summary {
        sentence: pods_ready(mark, ready, exist),
        facts: vec![
            gauge("Ready", ready.0, ready.1),
            images(&obj.spec.template),
            rolling(strategy.and_then(|s| s.type_.as_ref()), &limits),
            selector(&obj.spec.selector),
        ],
    }
}

pub(super) fn statefulset(obj: &StatefulSet, mark: Mark, ready: (i32, i32)) -> Summary {
    let service = obj.spec.service_name.as_deref().filter(|s| !s.is_empty());
    let exist = obj.status.as_ref().map_or(0, |s| s.replicas);
    Summary {
        sentence: pods_ready(mark, ready, exist),
        facts: vec![
            gauge("Ready", ready.0, ready.1),
            images(&obj.spec.template),
            fact("Service", service.unwrap_or(NOT_SET)),
            selector(&obj.spec.selector),
        ],
    }
}

pub(super) fn daemonset(
    obj: &DaemonSet,
    mark: Mark,
    (ready, desired): (i32, i32),
    nodes: &str,
) -> Summary {
    let text = match (mark, desired) {
        (Mark::None, _) => "No node matches it.".into(),
        (Mark::Ok, 1) => "Ready on the one node it should run on.".into(),
        (Mark::Ok, n) => format!("Ready on all {n} nodes it should run on."),
        (Mark::Error, 1) => "Not ready on the one node it should run on.".into(),
        (Mark::Error, n) => format!("Ready on none of the {n} nodes."),
        (Mark::Warn, n) => format!("Ready on {ready} of {n} nodes."),
    };
    let strategy = obj.spec.update_strategy.as_ref();
    let limits = strategy.and_then(|s| s.rolling_update.as_ref());
    let limits = [
        ("max surge", limits.and_then(|r| r.max_surge.as_ref())),
        (
            "max unavailable",
            limits.and_then(|r| r.max_unavailable.as_ref()),
        ),
    ];
    Summary {
        sentence: sentence(&text),
        facts: vec![
            gauge("Ready", ready, desired),
            images(&obj.spec.template),
            fact("Node selector", nodes),
            rolling(strategy.and_then(|s| s.type_.as_ref()), &limits),
        ],
    }
}

pub(super) fn job(obj: &Job, row: &JobRow) -> Summary {
    let (spec, status) = (obj.spec.as_ref(), obj.status.as_ref());
    let done = status.and_then(|s| s.succeeded).unwrap_or(0);
    // A work queue (`parallelism` without `completions`) ends when its pods say so: no total.
    let queue = spec.is_some_and(|s| s.completions.is_none() && s.parallelism > Some(1));
    let wanted = spec.and_then(|s| s.completions).unwrap_or(1);
    let started = status.and_then(|s| s.start_time.as_ref()).map(|t| t.0);
    let ended = status.and_then(|s| s.completion_time.as_ref()).map(|t| t.0);
    let text = match row.status {
        "Complete" => match (started, ended) {
            (Some(from), Some(to)) => format!("Finished in {}.", format_age(from, to)),
            _ => "Finished.".into(),
        },
        "Failed" => "Failed; it will not run again.".into(),
        "Suspended" => "Suspended: it starts no pods.".into(),
        "FailureTarget" => "Failing: its pods are being stopped.".into(),
        "SuccessCriteriaMet" => "Finishing: its pods are being stopped.".into(),
        _ if queue => format!("Running: {done} done so far."),
        _ => format!("Running: {done} of {wanted} done."),
    };
    let retries = spec
        .and_then(|s| s.backoff_limit)
        .unwrap_or(DEFAULT_RETRIES);
    let mut since = fact("Started", if started.is_some() { "" } else { "not yet" });
    since.value.since = started;
    let mut facts = vec![if queue {
        fact("Done", &done.to_string())
    } else {
        gauge("Done", done, wanted)
    }];
    facts.extend(spec.map(|s| images(&s.template)));
    facts.extend([since, fact("Retries allowed", &retries.to_string())]);
    Summary {
        sentence: sentence(&text),
        facts,
    }
}

pub(super) fn cronjob(obj: &CronJob, row: &CronJobRow) -> Summary {
    let last = obj.status.as_ref();
    let last = last
        .and_then(|s| s.last_schedule_time.as_ref())
        .map(|t| t.0);
    let text = match (row.mark(), last) {
        (Mark::Warn, _) => sentence("Suspended: it starts no new Jobs."),
        (_, None) => sentence("It has not started a Job yet."),
        (_, since) => Live {
            text: "Last started a Job ".into(),
            since,
            end: ".",
        },
    };
    let zone = obj.spec.time_zone.as_deref().unwrap_or(NOT_SET);
    let mut facts = vec![
        fact("Schedule", &row.schedule),
        fact("Time zone", zone),
        fact("Running now", &row.active.to_string()),
    ];
    let job = obj.spec.job_template.spec.as_ref();
    facts.extend(job.map(|j| images(&j.template)));
    Summary {
        sentence: text,
        facts,
    }
}

pub(super) fn hpa(obj: &HorizontalPodAutoscaler, row: &HpaRow) -> Summary {
    let (now, max) = (row.replicas, row.max_pods);
    let min = obj.spec.min_replicas.unwrap_or(1);
    let conditions = obj.status.as_ref().and_then(|s| s.conditions.as_deref());
    let off = conditions.unwrap_or_default().iter().any(|c| {
        c.type_ == "ScalingActive"
            && c.status == "False"
            && c.reason.as_deref() == Some("ScalingDisabled")
    });
    let pods = if now == 1 { "pod" } else { "pods" };
    let target = &obj.spec.scale_target_ref;
    let target = told_object(&target.kind, None, &target.name);
    let text = match (hpa_findings(obj).pop(), row.mark()) {
        (Some(finding), _) => finding.why,
        (None, Mark::Ok) => format!("Scaling works: {now} {pods} now, between {min} and {max}."),
        _ if off => "Scaling is off: its target is scaled to zero.".into(),
        _ => "Cannot tell whether scaling works; d shows its conditions.".into(),
    };
    Summary {
        sentence: sentence(&text),
        facts: vec![
            fact("Target", &target),
            fact("Metrics", &targets_text(obj, told_part)),
            fact("Pods", &format!("{now} now · {min} to {max}")),
        ],
    }
}

// The pods behind a Service are not known here: this is what it says until `with_pods` knows them.
pub(super) fn service(obj: &Service, row: &ServiceRow) -> Summary {
    let spec = obj.spec.as_ref();
    let labels = spec.and_then(|s| s.selector.clone()).unwrap_or_default();
    let chosen = selector_text(&LabelSelector {
        match_labels: Some(labels.clone()),
        ..LabelSelector::default()
    });
    let text = if row.kind == "ExternalName" {
        format!("Another name for {}.", row.external_ip)
    } else if labels.is_empty() {
        "It has no selector: something else decides where its traffic goes.".into()
    } else if labels.len() > MAX_SELECTOR_LABELS {
        "Cannot tell which pods answer: its selector is too long to check.".into()
    } else {
        "Cannot tell which pods answer: k8rs has no pod list for this namespace.".into()
    };
    let ports = spec.and_then(|s| s.ports.as_deref()).unwrap_or_default();
    let ports: Vec<String> = ports
        .iter()
        .map(|p| {
            let protocol = p.protocol.as_deref().unwrap_or("TCP");
            let target = p.target_port.as_ref();
            let target = target.map_or_else(|| p.port.to_string(), |t| limit_text(Some(t)));
            format!("{}/{protocol} → pod port {target}", p.port)
        })
        .collect();
    let reach = match row.kind.as_str() {
        "ClusterIP" => " · reachable only inside the cluster",
        "NodePort" => " · reachable on a port of every node",
        "LoadBalancer" if row.external_ip == PENDING => " · no address yet",
        "LoadBalancer" => " · reachable through a load balancer",
        _ => "",
    };
    Summary {
        sentence: sentence(&text),
        facts: vec![
            fact("Selector", &chosen),
            fact("Ports", &ports.join(", ")),
            fact("Type", &format!("{}{reach}", row.kind)),
        ],
    }
}

pub fn pods_mark(pods: &ServicePods) -> Mark {
    match pods.ready {
        // Its workload may be scaled to 0 on purpose, which is not known here.
        _ if pods.matching == 0 => Mark::Warn,
        _ if !pods.has_port => Mark::Error,
        _ if !pods.lacking.is_empty() => Mark::Warn,
        _ if pods.unready_too && pods.matching > 0 => Mark::Ok,
        0 => Mark::Error,
        n if n < pods.matching => Mark::Warn,
        _ => Mark::Ok,
    }
}

// The summary of a Service whose pods are known.
pub fn with_pods(summary: &Summary, pods: &ServicePods) -> Summary {
    let (matching, ready) = (pods.matching, pods.ready);
    let text = match (matching, ready) {
        (0, _) => "No pod matches this Service, so traffic sent to it goes nowhere.".into(),
        (all, ready) if !pods.lacking.is_empty() => {
            let names = pods.lacking.join(" or ");
            let (n, kind) = if pods.unready_too {
                (all, "")
            } else {
                (ready, "ready ")
            };
            match n {
                1 => format!("1 {kind}pod matches, but it has no {names}."),
                n => format!("{n} {kind}pods match, but none has a {names}."),
            }
        }
        (1, _) if pods.unready_too => "1 pod answers for it, ready or not.".into(),
        (n, _) if pods.unready_too => format!("{n} pods answer for it, ready or not."),
        (1, 0) => "1 pod matches, but it is not ready.".into(),
        (n, 0) => format!("{n} pods match, but none is ready."),
        (1, 1) => "1 ready pod answers for it.".into(),
        (n, r) if n == r => format!("{n} ready pods answer for it."),
        (n, 1) => format!("1 of {n} matching pods is ready."),
        (n, r) => format!("{r} of {n} matching pods are ready."),
    };
    let count = match matching {
        0 => "0 match".into(),
        1 => format!("1 matches · {ready} ready"),
        n => format!("{n} match · {ready} ready"),
    };
    let mut facts = summary.facts.clone();
    facts.insert(facts.len().min(1), fact("Pods", &count));
    Summary {
        sentence: sentence(&text),
        facts,
    }
}

pub(super) fn ingress(obj: &Ingress, row: &IngressRow) -> Summary {
    let spec = obj.spec.as_ref();
    let default = spec.and_then(|s| s.default_backend.as_ref());
    let rules = spec.and_then(|s| s.rules.as_deref()).unwrap_or_default();
    let paths = rules.iter().filter_map(|r| r.http.as_ref());
    let paths = paths.flat_map(|http| &http.paths).map(|p| &p.backend);
    let mut seen = HashSet::new();
    let backends: Vec<String> = default
        .into_iter()
        .chain(paths)
        .map(backend_text)
        .filter(|text| seen.insert(text.clone()))
        .collect();
    let tls = spec.and_then(|s| s.tls.as_deref()).unwrap_or_default();
    let secrets: Vec<&str> = tls
        .iter()
        .filter_map(|t| t.secret_name.as_deref())
        .collect();
    let tls = match (tls.is_empty(), secrets.is_empty()) {
        (true, _) => "none".into(),
        (false, true) => "yes".into(),
        (false, false) => format!("certificate from Secret {}", secrets.join(", ")),
    };
    let text = if row.address.is_empty() {
        "No address yet.".into()
    } else {
        format!("Reachable at {}.", row.address)
    };
    Summary {
        sentence: sentence(&text),
        facts: vec![
            fact("Class", &row.class),
            fact("Hosts", &row.hosts),
            fact("Sends to", &backends.join(", ")),
            fact("TLS", &tls),
        ],
    }
}

pub(super) fn ingress_class(obj: &IngressClass, row: &IngressClassRow) -> Summary {
    let parameters = obj.spec.as_ref().and_then(|s| s.parameters.as_ref());
    let parameters = parameters.map(|p| told_object(&p.kind, p.api_group.as_deref(), &p.name));
    let text = format!("Ingresses of this class are handled by {}.", row.controller);
    Summary {
        sentence: sentence(&text),
        facts: vec![
            fact("Controller", &row.controller),
            fact("Parameters", parameters.as_deref().unwrap_or(NONE)),
            fact("Default", yes_no(row.default)),
        ],
    }
}

fn traffic(affected: bool, rules: usize) -> String {
    match (affected, rules) {
        (false, _) => "not limited by this policy".into(),
        (true, 0) => "this policy allows nothing".into(),
        (true, 1) => "1 rule".into(),
        (true, n) => format!("{n} rules"),
    }
}

pub(super) fn network_policy(obj: &NetworkPolicy) -> Summary {
    let spec = obj.spec.clone().unwrap_or_default();
    let types = policy_types(&spec);
    let affects = |name: &str| types.iter().any(|t| t == name);
    let pods = spec.pod_selector.unwrap_or_default();
    let text = if selects_all(&pods) {
        "Applies to every pod in its namespace.".into()
    } else {
        format!("Applies to pods with {}.", selector_text(&pods))
    };
    let (incoming, outgoing) = (spec.ingress, spec.egress);
    let incoming = traffic(affects("Ingress"), incoming.map_or(0, |r| r.len()));
    let outgoing = traffic(affects("Egress"), outgoing.map_or(0, |r| r.len()));
    Summary {
        sentence: sentence(&text),
        facts: vec![fact("Incoming", &incoming), fact("Outgoing", &outgoing)],
    }
}

fn released(policy: &str) -> Fact {
    let text = match policy {
        "Delete" => "Delete · the disk is deleted too",
        "Retain" => "Retain · the disk is kept",
        other => other,
    };
    fact("When released", text)
}

pub(super) fn claim(obj: &PersistentVolumeClaim, row: &PvcRow) -> Summary {
    let text = match row.mark() {
        Mark::Ok => "It has a disk.",
        Mark::Warn => "Waiting for a disk; d shows the events that say why.",
        Mark::Error => "Its disk is gone.",
        Mark::None => "It has no state yet.",
    };
    let spec = obj.spec.as_ref();
    let class = raw_class(
        &obj.metadata,
        spec.and_then(|s| s.storage_class_name.as_ref()),
    );
    let volume = spec.and_then(|s| s.volume_name.as_deref());
    let requests = spec.and_then(|s| s.resources.as_ref());
    let wanted = storage(requests.and_then(|r| r.requests.as_ref()));
    let given = obj.status.as_ref().and_then(|s| s.capacity.as_ref());
    let size = given.map_or_else(|| format!("{wanted} asked for"), |c| storage(Some(c)));
    let or_none = |text: &str| fact_text(text, "none yet");
    Summary {
        sentence: sentence(text),
        facts: vec![
            fact("Size", &size),
            fact("Access", &or_none(&row.access_modes)),
            fact("Class", &fact_text(&told_name(class), NOT_SET)),
            fact("Volume", &or_none(&told_name(volume.unwrap_or_default()))),
        ],
    }
}

fn fact_text(text: &str, missing: &str) -> String {
    if text.is_empty() { missing } else { text }.to_owned()
}

pub(super) fn volume(obj: &PersistentVolume, row: &PvRow) -> Summary {
    let spec = obj.spec.as_ref();
    let class = raw_class(
        &obj.metadata,
        spec.and_then(|s| s.storage_class_name.as_ref()),
    );
    let claim = spec.and_then(|s| s.claim_ref.as_ref());
    let claim = claim.map_or_else(String::new, |c| {
        let part = |s: &Option<String>| told_target(s.as_deref().unwrap_or_default());
        cut_text(&format!("{}/{}", part(&c.namespace), part(&c.name)))
    });
    let text = match row.status.as_str() {
        "Bound" => format!("Used by {claim}."),
        "Available" => "Free: no claim uses it.".into(),
        "Released" => "Its claim was deleted; the disk is not reused by itself.".into(),
        "Failed" => "Cleaning it up failed.".into(),
        "Pending" => "Not ready to use yet.".into(),
        _ => "It has no state yet.".into(),
    };
    Summary {
        sentence: sentence(&text),
        facts: vec![
            fact("Size", &row.capacity),
            fact("Access", &row.access_modes),
            fact("Class", &fact_text(&told_name(class), NOT_SET)),
            released(&row.reclaim_policy),
        ],
    }
}

pub(super) fn storage_class(row: &StorageClassRow) -> Summary {
    let when = if row.volume_binding_mode == "WaitForFirstConsumer" {
        "when a pod first needs one"
    } else {
        "as soon as they are claimed"
    };
    Summary {
        sentence: sentence(&format!("Makes disks with {} {when}.", row.provisioner)),
        facts: vec![
            fact("Provisioner", &row.provisioner),
            released(&row.reclaim_policy),
            fact("Can grow", yes_no(row.allow_volume_expansion)),
            fact("Default", yes_no(row.default)),
        ],
    }
}

pub(super) fn config_map(obj: &ConfigMap) -> Summary {
    let keys = key_sizes(obj);
    let text = match keys.len() {
        0 => "It is empty: it has no keys.".into(),
        1 => "Holds 1 key; its value stays hidden.".into(),
        n => format!("Holds {n} keys; their values stay hidden."),
    };
    let names: Vec<&str> = keys.iter().map(|k| k.name.as_str()).collect();
    let size = keys.iter().map(|k| k.bytes).sum();
    Summary {
        sentence: sentence(&text),
        facts: vec![
            fact("Keys", &fact_text(&names.join(", "), "none")),
            fact("Size", &bytes_text(size)),
            fact("Can change", yes_no(!obj.immutable.unwrap_or(false))),
        ],
    }
}

// The Secrets are only counted or named, never read.
pub(super) fn service_account(obj: &ServiceAccount) -> Summary {
    let text = if obj.automount_service_account_token.unwrap_or(true) {
        "Pods that run as it get an API token, unless the pod says no."
    } else {
        "Pods that run as it get no API token, unless the pod asks for one."
    };
    let pull = obj.image_pull_secrets.iter().flatten();
    let pull = list(pull.map(|s| told_or_none(&s.name)));
    let secrets = match obj.secrets.as_ref().map_or(0, Vec::len) {
        0 => "none".into(),
        n => n.to_string(),
    };
    Summary {
        sentence: sentence(text),
        facts: vec![
            fact("Pull secrets", &fact_text(&pull, "none")),
            fact("Secrets", &secrets),
        ],
    }
}

// For a list that reads `none` when it is empty.
fn told_or_none(raw: &str) -> String {
    match raw {
        "none" => "\"none\"".into(),
        raw => told_part(raw),
    }
}

fn has_open_quote(text: &str) -> bool {
    let mut open = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if open => drop(chars.next()),
            '"' => open = !open,
            _ => {}
        }
    }
    open
}

// A name that `told_part` put in quotes keeps its closing one, or the text after it would read as
// quoted and the next quoted name as ours.
pub(crate) fn fit_item(item: &str, max: usize) -> String {
    let item = &strip_control(item);
    let cut = fit_text(item, max);
    if cut == *item || !has_open_quote(&cut) {
        return cut;
    }
    let shorter = fit_text(item, max - 1);
    match has_open_quote(&shorter) {
        true => shorter + "\"",
        false => shorter,
    }
}

// Stops at `LIST_MAX` and says so with `…`, so a huge list costs no more than its shown part.
pub(super) fn list(items: impl Iterator<Item = String>) -> String {
    let mut out = String::new();
    for item in items {
        let item = fit_item(&item, LIST_MAX);
        if out.is_empty() {
            out = item;
        } else if out.chars().count() + item.chars().count() > LIST_MAX {
            out.push_str(", …");
            break;
        } else {
            out.push_str(", ");
            out.push_str(&item);
        }
    }
    out
}

fn distinct(items: Option<&Vec<String>>) -> Vec<&str> {
    let mut seen = HashSet::new();
    let items = items.into_iter().flatten().map(String::as_str);
    items.filter(|item| seen.insert(*item)).collect()
}

// As `kubectl describe role` names it: `deployments.apps/scale`; only `*` alone is put in words.
fn resource_text(group: &str, (base, part): &ToldResource) -> String {
    match (base.as_str(), part.as_str(), group) {
        ("*", "", "*") => "every resource".into(),
        ("*", "", "") => "every resource in the core group".into(),
        ("*", "", _) => format!("every resource in {group}"),
        (_, _, "") => format!("{base}{part}"),
        _ => format!("{base}.{group}{part}"),
    }
}

// Distinct as told, too: long names can be cut to the same text.
fn told_distinct<T: Clone + Eq + Hash>(items: Option<&Vec<String>>, tell: fn(&str) -> T) -> Vec<T> {
    let mut seen = HashSet::new();
    let told = distinct(items).into_iter().map(tell);
    told.filter(|name| seen.insert(name.clone())).collect()
}

// `pods` and `/log`, or nothing: `resource_text` puts the group between them.
type ToldResource = (String, String);

// Without a base it is no part of a resource: `/healthz` would read as a URL.
fn told_resource(raw: &str) -> ToldResource {
    match raw.split_once('/').filter(|(base, _)| !base.is_empty()) {
        Some((base, part)) => (told_before_group(base), format!("/{}", told_part(part))),
        None => (told_before_group(raw), String::new()),
    }
}

// Groups and resources are made distinct first: repeated ones would multiply without end.
// Each text is built only when asked for: `list` stops early, and one name can be very long. That is
// also why a name is told once here and not for every pair.
fn resources(rule: &PolicyRule) -> impl Iterator<Item = String> {
    let groups = told_distinct(rule.api_groups.as_ref(), told_target);
    let names = told_distinct(rule.resources.as_ref(), told_resource);
    let pairs = 0..names.len() * groups.len();
    pairs.map(move |i| resource_text(&groups[i % groups.len()], &names[i / groups.len()]))
}

fn url_text(url: &str) -> String {
    if url == "*" {
        return "every URL".into();
    }
    let told = told_part(url);
    // Without the word it would read as a resource, also in quotes.
    match told.starts_with('/') {
        true => told,
        false => format!("URL {told}"),
    }
}

fn targets(rule: &PolicyRule) -> impl Iterator<Item = String> {
    let urls = distinct(rule.non_resource_urls.as_ref());
    resources(rule).chain(urls.into_iter().map(url_text))
}

fn rule_text(rule: &PolicyRule) -> String {
    let verbs = if rule.verbs.iter().any(|v| v == "*") {
        "every action".into()
    } else {
        list(rule.verbs.iter().map(|verb| told_part(verb)))
    };
    let what = fact_text(&list(targets(rule)), "nothing");
    match rule.resource_names.as_deref().unwrap_or_default() {
        [] => format!("{verbs} on {what}"),
        only => format!(
            "{verbs} on {what} named {}",
            list(only.iter().map(|name| told_part(name)))
        ),
    }
}

pub(super) fn role(rules: &[PolicyRule]) -> Summary {
    let text = match rules {
        [] => "Allows nothing: it has no rules.".into(),
        [rule] => format!("Allows {}.", rule_text(rule)),
        _ => {
            let mut seen = HashSet::new();
            let all = rules.iter().flat_map(targets);
            let all = list(all.filter(|name| seen.insert(name.clone())));
            format!("Its {} rules cover {all}.", rules.len())
        }
    };
    let shown = if rules.len() > RULE_LABELS.len() {
        RULE_LABELS.len() - 1
    } else {
        rules.len()
    };
    let facts = RULE_LABELS.into_iter().zip(&rules[..shown]);
    let mut facts: Vec<Fact> = facts.map(|(l, r)| fact(l, &rule_text(r))).collect();
    if shown < rules.len() {
        facts.push(fact("More", &format!("{} more rules", rules.len() - shown)));
    }
    Summary {
        sentence: sentence(&text),
        facts,
    }
}

fn account_text(subject: &Subject) -> String {
    match subject.namespace.as_deref() {
        Some(namespace) => format!("{}/{}", told_target(namespace), told_target(&subject.name)),
        None => told_target(&subject.name),
    }
}

fn subject_text(subject: &Subject) -> String {
    let name = told_part(&subject.name);
    match subject.kind.as_str() {
        "ServiceAccount" => account_text(subject),
        "User" => format!("user {name}"),
        "Group" => format!("group {name}"),
        kind => format!("{kind} {name}"),
    }
}

pub(super) fn role_binding(subjects: &[Subject], role: &RoleRef, reach: &str) -> Summary {
    let short = |text: &str| fit_item(text, LIST_MAX);
    let role_name = told_part(&role.name);
    let given = short(&format!("{} {role_name}", role.kind));
    let gives = format!("what {given} allows, {reach}.");
    let text = match subjects {
        [] => "Gives nothing to anyone: it names no account, user or group.".into(),
        [one] => format!("{} gets {gives}", short(&subject_text(one))),
        [first, rest @ ..] => {
            format!(
                "{} and {} more get {gives}",
                short(&subject_text(first)),
                rest.len()
            )
        }
    };
    let named = |label, kind: &str, text: fn(&Subject) -> String| {
        let of_kind = subjects.iter().filter(|s| s.kind == kind).map(text);
        fact(label, &fact_text(&list(of_kind), "none"))
    };
    let name = |s: &Subject| told_or_none(&s.name);
    Summary {
        sentence: sentence(&text),
        facts: vec![
            fact("Role", &short(&format!("{}/{role_name}", role.kind))),
            named("Service accounts", "ServiceAccount", account_text),
            named("Users", "User", name),
            named("Groups", "Group", name),
        ],
    }
}

pub(super) fn event(obj: &Event, row: &EventListRow, count: i32, from: &str) -> Summary {
    let involved = &obj.involved_object;
    let kind = involved.kind.as_deref().unwrap_or_default().to_lowercase();
    let name = involved.name.as_deref().unwrap_or_default();
    Summary {
        sentence: sentence(&row.message),
        facts: vec![
            fact("Object", &told_object(&kind, None, name)),
            fact("Reason", &row.reason),
            fact("Count", &count.to_string()),
            fact("Source", from),
        ],
    }
}
// --- END FEATURE: row-summary ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::access::{
        ClusterRoleBindingRow, ClusterRoleRow, RoleBindingRow, RoleRow, ServiceAccountRow,
    };
    use crate::k8s::config_maps::ConfigMapRow;
    use crate::k8s::kinds::row_of;
    use crate::k8s::network_policies::NetworkPolicyRow;
    use crate::k8s::tests::assert_linear;
    use crate::k8s::workloads::{DaemonSetRow, DeploymentRow, StatefulSetRow};
    use k8s_openapi::serde_json::{Value, from_value, json};

    fn lines<R: KindRow>(object: Value) -> Vec<String> {
        let now = "2026-12-23T00:10:00Z".parse().unwrap();
        let summary = row_of::<R>(&from_value(object).unwrap()).summary;
        assert!(summary.facts.len() <= 4);
        let facts = summary.facts.iter();
        let facts = facts.map(|f| format!("{}: {}", f.label, f.value.text(now)));
        [summary.sentence.text(now)]
            .into_iter()
            .chain(facts)
            .collect()
    }

    fn says<R: KindRow>(object: Value) -> String {
        lines::<R>(object).remove(0)
    }

    fn template() -> Value {
        json!({"spec": {"containers": [
            {"name": "a", "image": "busybox:1", "env": [{"name": "P", "value": "hunter2"}]},
            {"name": "b", "image": "nginx:2"}]}})
    }

    fn replicas(ready: i32, desired: i32) -> Value {
        json!({"metadata": {"annotations": {"note": "hunter2"}},
            "spec": {"replicas": desired, "serviceName": "db", "template": template(),
                "selector": {"matchLabels": {"app": "web"}},
                "strategy": {"type": "RollingUpdate",
                    "rollingUpdate": {"maxSurge": "25%", "maxUnavailable": 1}}},
            "status": {"replicas": desired, "readyReplicas": ready}})
    }

    #[test]
    fn a_replicated_workload_says_how_many_pods_are_ready() {
        for (ready, desired, want) in [
            (2, 2, "All 2 pods are ready."),
            (1, 1, "The one pod is ready."),
            (1, 2, "1 of 2 pods is ready."),
            (2, 3, "2 of 3 pods are ready."),
            (0, 1, "The one pod is not ready."),
            (0, 2, "None of the 2 pods is ready."),
            (0, 0, "Scaled to zero: it runs no pods."),
        ] {
            assert_eq!(says::<DeploymentRow>(replicas(ready, desired)), want);
            assert_eq!(says::<StatefulSetRow>(replicas(ready, desired)), want);
        }
        assert_eq!(
            lines::<DeploymentRow>(replicas(1, 2))[1..],
            [
                "Ready: 1 / 2",
                "Image: busybox:1, nginx:2",
                "Strategy: RollingUpdate · max surge 25% · max unavailable 1",
                "Selector: app=web"
            ]
        );
        assert_eq!(lines::<StatefulSetRow>(replicas(1, 2))[3], "Service: db");
    }

    #[test]
    fn a_workload_without_a_pod_does_not_speak_of_one() {
        for (desired, want) in [
            (1, "No pod is running or starting; 1 is wanted."),
            (3, "No pod is running or starting; 3 are wanted."),
        ] {
            let mut none = replicas(0, desired);
            // The API server leaves a zero out.
            none["status"] = json!({"observedGeneration": 1});
            assert_eq!(says::<DeploymentRow>(none.clone()), want);
            none["status"] = json!({"replicas": 0});
            assert_eq!(says::<StatefulSetRow>(none), want);
        }
    }

    #[test]
    fn a_daemonset_counts_nodes() {
        let set = |ready: i32, desired: i32| {
            json!({"spec": {"selector": {}, "template": template(),
                    "updateStrategy": {"type": "OnDelete"}},
                "status": {"desiredNumberScheduled": desired, "currentNumberScheduled": desired,
                    "numberMisscheduled": 0, "numberReady": ready}})
        };
        for (ready, desired, want) in [
            (3, 3, "Ready on all 3 nodes it should run on."),
            (1, 1, "Ready on the one node it should run on."),
            (1, 3, "Ready on 1 of 3 nodes."),
            (0, 1, "Not ready on the one node it should run on."),
            (0, 3, "Ready on none of the 3 nodes."),
            (0, 0, "No node matches it."),
        ] {
            assert_eq!(says::<DaemonSetRow>(set(ready, desired)), want);
        }
        assert_eq!(
            lines::<DaemonSetRow>(set(1, 3))[3..],
            ["Node selector: <none>", "Strategy: OnDelete"]
        );
    }

    #[test]
    fn a_job_says_how_far_it_is_and_counts_its_age_at_draw_time() {
        let job = |kind: &str| {
            json!({"spec": {"completions": 3, "template": template()},
                "status": {"succeeded": 1, "startTime": "2026-12-23T00:05:00Z",
                    "completionTime": "2026-12-23T00:05:17Z",
                    "conditions": [{"type": kind, "status": "True"}]}})
        };
        for (kind, want) in [
            ("Complete", "Finished in 17s."),
            ("Failed", "Failed; it will not run again."),
            ("Suspended", "Suspended: it starts no pods."),
            ("FailureTarget", "Failing: its pods are being stopped."),
            (
                "SuccessCriteriaMet",
                "Finishing: its pods are being stopped.",
            ),
            ("Other", "Running: 1 of 3 done."),
        ] {
            assert_eq!(says::<JobRow>(job(kind)), want);
        }
        assert_eq!(
            lines::<JobRow>(job("Other"))[1..],
            [
                "Done: 1 / 3",
                "Image: busybox:1, nginx:2",
                "Started: 5m ago",
                "Retries allowed: 6"
            ]
        );
        assert_eq!(lines::<JobRow>(json!({}))[2], "Started: not yet");
    }

    #[test]
    fn a_cronjob_says_when_it_last_ran() {
        let cron = |suspend: bool, status: Value| {
            json!({"spec": {"schedule": "*/5 * * * *", "suspend": suspend,
                "jobTemplate": {"spec": {"template": template()}}}, "status": status})
        };
        let ran = json!({"lastScheduleTime": "2026-12-23T00:05:00Z"});
        assert_eq!(
            lines::<CronJobRow>(cron(false, ran.clone())),
            [
                "Last started a Job 5m ago.",
                "Schedule: */5 * * * *",
                "Time zone: not set",
                "Running now: 0",
                "Image: busybox:1, nginx:2"
            ]
        );
        assert_eq!(
            says::<CronJobRow>(cron(false, json!({}))),
            "It has not started a Job yet."
        );
        assert_eq!(
            says::<CronJobRow>(cron(true, ran)),
            "Suspended: it starts no new Jobs."
        );
    }

    #[test]
    fn an_hpa_and_a_job_row_never_show_the_query_of_an_address() {
        let status = |kind: &str, status: &str| {
            json!({"conditions": [{"type": kind, "status": status, "reason": "R",
                "message": "Get \"http://a/h?token=dummy\": eof"}]})
        };
        let spec = json!({"maxReplicas": 1, "scaleTargetRef": {"kind": "Deployment", "name": "w"}});
        let mut active = status("ScalingActive", "False");
        active["desiredReplicas"] = 1.into();
        assert_eq!(
            says::<HpaRow>(json!({"spec": spec, "status": active})),
            "the HPA is not scaling: Get \"http://a/h?…\": eof"
        );
        let job = lines::<JobRow>(json!({"status": status("Failed", "True")}));
        assert!(!job.join("\n").contains("token"), "{job:?}");
    }

    #[test]
    fn an_hpa_repeats_its_problems_text() {
        let hpa = |status: &str, reason: &str| {
            json!({"spec": {"maxReplicas": 10, "minReplicas": 1,
                    "scaleTargetRef": {"kind": "Deployment", "name": "web"}},
                "status": {"desiredReplicas": 2, "currentReplicas": 2, "conditions": [
                    {"type": "ScalingActive", "status": status, "reason": reason, "message": "m"}]}})
        };
        assert_eq!(
            lines::<HpaRow>(hpa("True", "ValidMetricFound")),
            [
                "Scaling works: 2 pods now, between 1 and 10.",
                "Target: Deployment/web",
                "Metrics: <none>",
                "Pods: 2 now · 1 to 10"
            ]
        );
        let stuck = hpa("False", "FailedGetResourceMetric");
        let finding = hpa_findings(&from_value(stuck.clone()).unwrap()).remove(0);
        assert_eq!(says::<HpaRow>(stuck), finding.why);
        assert_eq!(
            says::<HpaRow>(hpa("False", "ScalingDisabled")),
            "Scaling is off: its target is scaled to zero."
        );
        let mut gone = hpa("False", "ScalingDisabled");
        gone["status"]["conditions"].as_array_mut().unwrap().push(
            json!({"type": "AbleToScale", "status": "False", "reason": "FailedGetScale", "message": "m"}),
        );
        assert_eq!(
            says::<HpaRow>(gone),
            "the HPA cannot read its target, so it does nothing: m"
        );
        assert_eq!(
            says::<HpaRow>(hpa("Unknown", "")),
            "Cannot tell whether scaling works; d shows its conditions."
        );
    }

    #[test]
    fn a_configmap_names_its_keys_and_never_a_value() {
        assert_eq!(
            lines::<ConfigMapRow>(json!({"data": {"a": "secret", "b": "x"},
                "binaryData": {"c": "AAEC"}, "immutable": true})),
            [
                "Holds 3 keys; their values stay hidden.",
                "Keys: a, b, c",
                "Size: 10 bytes",
                "Can change: no"
            ]
        );
        assert_eq!(
            lines::<ConfigMapRow>(json!({"data": {"a": "s"}})),
            [
                "Holds 1 key; its value stays hidden.",
                "Keys: a",
                "Size: 1 byte",
                "Can change: yes"
            ]
        );
        assert_eq!(
            lines::<ConfigMapRow>(json!({})),
            [
                "It is empty: it has no keys.",
                "Keys: none",
                "Size: 0 bytes",
                "Can change: yes"
            ]
        );
    }

    #[test]
    fn a_service_names_where_its_traffic_goes() {
        let orphan = json!({"spec": {"type": "ClusterIP", "selector": {"app": "nothing"},
            "ports": [{"port": 80}, {"port": 53, "protocol": "UDP", "targetPort": "dns"}]}});
        assert_eq!(
            lines::<ServiceRow>(orphan),
            [
                "Cannot tell which pods answer: k8rs has no pod list for this namespace.",
                "Selector: app=nothing",
                "Ports: 80/TCP → pod port 80, 53/UDP → pod port dns",
                "Type: ClusterIP · reachable only inside the cluster"
            ]
        );
        assert_eq!(
            says::<ServiceRow>(json!({"spec": {}})),
            "It has no selector: something else decides where its traffic goes."
        );
        let named = json!({"spec": {"type": "ExternalName", "externalName": "db.example.com"}});
        assert_eq!(
            says::<ServiceRow>(named),
            "Another name for db.example.com."
        );
    }

    #[test]
    fn a_service_whose_pods_are_known_counts_them() {
        for (pods, mark, want, count) in [
            (
                (0, 0),
                Mark::Warn,
                "No pod matches this Service, so traffic sent to it goes nowhere.",
                "0 match",
            ),
            (
                (1, 0),
                Mark::Error,
                "1 pod matches, but it is not ready.",
                "1 matches · 0 ready",
            ),
            (
                (2, 0),
                Mark::Error,
                "2 pods match, but none is ready.",
                "2 match · 0 ready",
            ),
            (
                (2, 1),
                Mark::Warn,
                "1 of 2 matching pods is ready.",
                "2 match · 1 ready",
            ),
            (
                (3, 2),
                Mark::Warn,
                "2 of 3 matching pods are ready.",
                "3 match · 2 ready",
            ),
            (
                (1, 1),
                Mark::Ok,
                "1 ready pod answers for it.",
                "1 matches · 1 ready",
            ),
            (
                (2, 2),
                Mark::Ok,
                "2 ready pods answer for it.",
                "2 match · 2 ready",
            ),
        ] {
            let stored = row_of::<ServiceRow>(
                &from_value(json!({"spec": {"selector": {"app": "web"}}})).unwrap(),
            );
            let pods = ServicePods {
                matching: pods.0,
                ready: pods.1,
                has_port: true,
                ..ServicePods::default()
            };
            let all = with_pods(&stored.summary, &pods);
            let labels: Vec<_> = all.facts.iter().map(|f| f.label).collect();
            assert_eq!(labels, ["Selector", "Pods", "Ports", "Type"]);
            assert_eq!(pods_mark(&pods), mark);
            assert_eq!(all.sentence.text, want);
            assert_eq!(all.facts[1].value.text, count);
        }
    }

    #[test]
    fn the_network_kinds_say_who_handles_them_and_what_they_limit() {
        let backend = json!({"service": {"name": "web", "port": {"number": 80}}});
        let path = json!({"path": "/", "pathType": "Prefix", "backend": backend});
        let ingress = json!({"spec": {"ingressClassName": "nginx",
                "tls": [{"secretName": "cert"}],
                "rules": [{"host": "a.io", "http": {"paths": [path, path]}}]},
            "status": {"loadBalancer": {"ingress": [{"ip": "10.0.0.5"}]}}});
        assert_eq!(
            lines::<IngressRow>(ingress),
            [
                "Reachable at 10.0.0.5.",
                "Class: nginx",
                "Hosts: a.io",
                "Sends to: web:80",
                "TLS: certificate from Secret cert"
            ]
        );
        assert_eq!(says::<IngressRow>(json!({})), "No address yet.");
        assert_eq!(
            lines::<IngressClassRow>(json!({"spec": {"controller": "k8s.io/ingress-nginx"}})),
            [
                "Ingresses of this class are handled by k8s.io/ingress-nginx.",
                "Controller: k8s.io/ingress-nginx",
                "Parameters: <none>",
                "Default: no"
            ]
        );
        let policy = json!({"spec": {"podSelector": {"matchLabels": {"app": "web"}},
            "policyTypes": ["Ingress", "Egress"], "ingress": [{}]}});
        assert_eq!(
            lines::<NetworkPolicyRow>(policy),
            [
                "Applies to pods with app=web.",
                "Incoming: 1 rule",
                "Outgoing: this policy allows nothing"
            ]
        );
        assert_eq!(
            lines::<NetworkPolicyRow>(json!({"spec": {"podSelector": {}, "ingress": [{}, {}]}})),
            [
                "Applies to every pod in its namespace.",
                "Incoming: 2 rules",
                "Outgoing: not limited by this policy"
            ]
        );
    }

    #[test]
    fn the_storage_kinds_say_what_happens_to_the_disk() {
        let claim = |phase: &str| {
            json!({"spec": {"resources": {"requests": {"storage": "1Gi"}}},
                "status": {"phase": phase}})
        };
        for (phase, want) in [
            ("Bound", "It has a disk."),
            (
                "Pending",
                "Waiting for a disk; d shows the events that say why.",
            ),
            ("Lost", "Its disk is gone."),
            ("", "It has no state yet."),
        ] {
            assert_eq!(says::<PvcRow>(claim(phase)), want);
        }
        assert_eq!(
            lines::<PvcRow>(claim("Pending"))[1..],
            [
                "Size: 1Gi asked for",
                "Access: none yet",
                "Class: not set",
                "Volume: none yet"
            ]
        );
        let volume = |phase: &str| {
            json!({"spec": {"capacity": {"storage": "1Gi"}, "accessModes": ["ReadWriteOnce"],
                    "persistentVolumeReclaimPolicy": "Delete",
                    "claimRef": {"namespace": "lab", "name": "data"}},
                "status": {"phase": phase}})
        };
        for (phase, want) in [
            ("Bound", "Used by lab/data."),
            ("Available", "Free: no claim uses it."),
            (
                "Released",
                "Its claim was deleted; the disk is not reused by itself.",
            ),
            ("Failed", "Cleaning it up failed."),
            ("Pending", "Not ready to use yet."),
        ] {
            assert_eq!(says::<PvRow>(volume(phase)), want);
        }
        let facts = &lines::<PvRow>(volume("Bound"))[1..];
        assert_eq!(facts[3], "When released: Delete · the disk is deleted too");
        let class = |mode: &str| json!({"provisioner": "x/y", "volumeBindingMode": mode});
        assert_eq!(
            says::<StorageClassRow>(class("WaitForFirstConsumer")),
            "Makes disks with x/y when a pod first needs one."
        );
        assert_eq!(
            says::<StorageClassRow>(class("Immediate")),
            "Makes disks with x/y as soon as they are claimed."
        );
    }

    #[test]
    fn a_service_account_says_whether_its_pods_get_a_token_and_names_its_pull_secrets() {
        let gets = "Pods that run as it get an API token, unless the pod says no.";
        let gets_none = "Pods that run as it get no API token, unless the pod asks for one.";
        assert_eq!(
            lines::<ServiceAccountRow>(json!({})),
            [gets, "Pull secrets: none", "Secrets: none"]
        );
        assert_eq!(
            lines::<ServiceAccountRow>(json!({"automountServiceAccountToken": false,
                "imagePullSecrets": [{"name": "reg-a"}, {"name": "reg-b"}],
                "secrets": [{"name": "old-token"}]})),
            [gets_none, "Pull secrets: reg-a, reg-b", "Secrets: 1"]
        );
        let on = json!({"automountServiceAccountToken": true});
        assert_eq!(says::<ServiceAccountRow>(on), gets);
    }

    fn rule(groups: &[&str], resources: &[&str], verbs: &[&str]) -> Value {
        json!({"apiGroups": groups, "resources": resources, "verbs": verbs})
    }

    #[test]
    fn a_role_says_what_its_rules_allow() {
        let of = |rules: Value| lines::<RoleRow>(json!({"rules": rules}));
        let nothing = "Allows nothing: it has no rules.";
        assert_eq!(of(json!([])), [nothing]);
        assert_eq!(lines::<RoleRow>(json!({})), [nothing]);
        assert_eq!(
            of(json!([rule(&[""], &["pods"], &["get", "list"])])),
            ["Allows get, list on pods.", "Rule 1: get, list on pods"]
        );
        let mut limited = rule(&[""], &["configmaps"], &["get"]);
        limited["resourceNames"] = json!(["kube-proxy"]);
        assert_eq!(
            of(json!([limited]))[0],
            "Allows get on configmaps named kube-proxy."
        );
        assert_eq!(
            of(json!([
                rule(&[""], &["secrets"], &["get"]),
                rule(&["", "events.k8s.io"], &["events"], &["create"]),
                rule(&[""], &["secrets"], &["delete"]),
            ])),
            [
                "Its 3 rules cover secrets, events, events.events.k8s.io.",
                "Rule 1: get on secrets",
                "Rule 2: create on events, events.events.k8s.io",
                "Rule 3: delete on secrets"
            ]
        );
    }

    #[test]
    fn a_role_with_more_than_four_rules_counts_the_rest() {
        let of = |n: usize| {
            let rules = vec![rule(&[""], &["pods"], &["get"]); n];
            lines::<RoleRow>(json!({ "rules": rules }))
        };
        assert_eq!(of(4)[4], "Rule 4: get on pods");
        assert_eq!(of(5)[3..], ["Rule 3: get on pods", "More: 2 more rules"]);
    }

    #[test]
    fn a_rule_puts_wildcards_in_words_and_names_resources_as_kubectl_describe() {
        for (group, resource, want) in [
            ("*", "*", "every resource"),
            ("", "*", "every resource in the core group"),
            ("apps", "*", "every resource in apps"),
            ("", "pods/log", "pods/log"),
            ("apps", "deployments/scale", "deployments.apps/scale"),
            (
                "coordination.k8s.io",
                "leases",
                "leases.coordination.k8s.io",
            ),
        ] {
            assert_eq!(resource_text(group, &told_resource(resource)), want);
        }
        let all = json!({"rules": [rule(&["*"], &["*"], &["get", "*"])]});
        assert_eq!(
            says::<RoleRow>(all),
            "Allows every action on every resource."
        );
        let none = json!({"rules": [rule(&[""], &[], &["get"])]});
        assert_eq!(says::<RoleRow>(none), "Allows get on nothing.");
    }

    #[test]
    fn a_star_with_a_hidden_character_is_no_wildcard() {
        let of = |rule: Value| says::<ClusterRoleRow>(json!({"rules": [rule]}));
        let star = "*\u{200b}";
        assert_eq!(
            of(rule(&[star], &["*", star, "pods/log\u{200b}"], &[star])),
            r"Allows *\u{200b} on every resource in *\u{200b}, *\u{200b}.*\u{200b}, pods.*\u{200b}/log\u{200b}."
        );
        assert_eq!(
            of(json!({"nonResourceURLs": [star], "verbs": ["get"]})),
            r"Allows get on URL *\u{200b}."
        );
    }

    #[test]
    fn a_name_in_a_rule_cannot_imitate_a_wildcard_a_list_or_a_limit() {
        let of = |rule: Value| says::<ClusterRoleRow>(json!({"rules": [rule]}));
        assert_eq!(
            of(rule(&[""], &["every resource"], &["every action"])),
            r#"Allows "every action" on "every resource"."#
        );
        assert_eq!(
            of(rule(&["apps, b"], &["*", "a b/c,d"], &["get, list"])),
            r#"Allows "get, list" on every resource in "apps, b", "a b"."apps, b"/"c,d"."#
        );
        let mut limited = rule(&[""], &["pods named a"], &["get"]);
        assert_eq!(of(limited.clone()), r#"Allows get on "pods named a"."#);
        limited["resourceNames"] = json!(["a, b", "system:node", r#"c", "d"#]);
        assert_eq!(
            of(limited),
            r#"Allows get on "pods named a" named "a, b", system:node, "c\", \"d"."#
        );
        assert_eq!(
            of(json!({"nonResourceURLs": ["every URL", "/a,/b"], "verbs": ["get"]})),
            r#"Allows get on URL "every URL", URL "/a,/b"."#
        );
    }

    #[test]
    fn a_quoted_name_still_writes_out_what_it_hides_and_keeps_its_quotes() {
        let of = |verb: &str| says::<RoleRow>(json!({"rules": [rule(&[""], &["pods"], &[verb])]}));
        assert_eq!(of(" get"), r"Allows \u{20}get on pods.");
        assert_eq!(of("a b\u{200b}\\"), r#"Allows "a b\u{200b}\\" on pods."#);
        assert_eq!(of(r"a b\u{200b}"), r#"Allows "a b\\u{200b}" on pods."#);
    }

    #[test]
    fn a_long_quoted_name_keeps_its_closing_quote() {
        let of = |rule: Value| says::<RoleRow>(json!({"rules": [rule]}));
        let long = format!("a {}", "b".repeat(130));
        let cut = |n: usize| format!("\"a {}…\"", "b".repeat(n));
        assert_eq!(
            of(rule(&[""], &["every resource"], &[&long])),
            format!(r#"Allows {} on "every resource"."#, cut(115))
        );
        let mut limited = rule(&["g h"], &[&long], &["get"]);
        limited["resourceNames"] = json!(["a, b"]);
        assert_eq!(
            of(limited),
            format!(r#"Allows get on {} named "a, b"."#, cut(115))
        );
        // The cut falls right behind an opening quote.
        let edge = list([format!("{}\"a b\"", "x".repeat(118))].into_iter());
        assert_eq!(edge, format!("{}…", "x".repeat(118)));
    }

    #[test]
    fn a_group_with_a_slash_is_not_told_as_a_part_of_a_resource() {
        let of = |group: &str, resource: &str| {
            says::<RoleRow>(json!({"rules": [rule(&[group], &[resource], &["get"])]}))
        };
        assert_eq!(
            of("apps", "deployments/scale"),
            "Allows get on deployments.apps/scale."
        );
        assert_eq!(
            of("apps/scale", "deployments"),
            r#"Allows get on deployments."apps/scale"."#
        );
    }

    #[test]
    fn a_name_in_a_binding_cannot_imitate_a_list_or_a_sentence() {
        let of = |subjects: Value, role: &str| {
            lines::<RoleBindingRow>(json!({"subjects": subjects,
                "roleRef": {"kind": "Role", "name": role}}))
        };
        let user = |name: &str| json!({"kind": "User", "name": name});
        let group = |name: &str| json!({"kind": "Group", "name": name});
        let told = of(json!([user("jane and 2 more"), user("jane, bob")]), "r");
        assert_eq!(
            told[0],
            r#"user "jane and 2 more" and 1 more get what Role r allows, in this namespace only."#
        );
        assert_eq!(told[3], r#"Users: "jane and 2 more", "jane, bob""#);
        let told = of(
            json!([group("Domain Admins"), group("devs")]),
            "a allows, b",
        );
        assert_eq!(
            told[0],
            r#"group "Domain Admins" and 1 more get what Role "a allows, b" allows, in this namespace only."#
        );
        assert_eq!(told[1], r#"Role: Role/"a allows, b""#);
        assert_eq!(told[4], r#"Groups: "Domain Admins", devs"#);
        let account = json!([{"kind": "ServiceAccount", "name": "a", "namespace": "x/y, lab"}]);
        assert_eq!(of(account, "r")[2], r#"Service accounts: "x/y, lab"/a"#);
        let long = of(json!([user(&format!("a {}", "b".repeat(500)))]), "r");
        assert!(
            long[0].contains("…\" gets what Role r allows"),
            "{}",
            long[0]
        );
    }

    #[test]
    fn a_name_that_is_our_word_for_an_empty_list_is_in_quotes() {
        let subjects = json!([{"kind": "User", "name": "none"}, {"kind": "Group", "name": "none"}]);
        let told = lines::<RoleBindingRow>(json!({"subjects": subjects,
            "roleRef": {"kind": "Role", "name": "r"}}));
        assert_eq!(told[3..], [r#"Users: "none""#, r#"Groups: "none""#]);
        let secrets = json!({"imagePullSecrets": [{"name": "none"}]});
        assert_eq!(
            lines::<ServiceAccountRow>(secrets)[1],
            r#"Pull secrets: "none""#
        );
    }

    #[test]
    fn a_pull_secret_cannot_imitate_a_second_one() {
        let secrets = json!({"imagePullSecrets": [{"name": "a, b"}, {"name": "c"}]});
        assert_eq!(
            lines::<ServiceAccountRow>(secrets)[1],
            r#"Pull secrets: "a, b", c"#
        );
    }

    #[test]
    fn a_resource_cannot_imitate_one_of_another_group_or_a_url() {
        let of = |rule: Value| says::<ClusterRoleRow>(json!({"rules": [rule]}));
        assert_eq!(
            of(rule(&["", "b"], &["deployments.apps", "a.b/c"], &["get"])),
            r#"Allows get on "deployments.apps", "deployments.apps".b, "a.b"/c, "a.b".b/c."#
        );
        assert_eq!(
            of(rule(&["", "apps"], &["/healthz"], &["get"])),
            r#"Allows get on "/healthz", "/healthz".apps."#
        );
        assert_eq!(
            of(json!({"nonResourceURLs": ["secrets", "/healthz"], "verbs": ["get"]})),
            "Allows get on URL secrets, /healthz."
        );
        let two = json!({"rules": [rule(&[""], &["/a b"], &["get"]),
            {"nonResourceURLs": ["/a b"], "verbs": ["get"]}]});
        assert_eq!(
            says::<ClusterRoleRow>(two),
            r#"Its 2 rules cover "/a b", URL "/a b"."#
        );
    }

    #[test]
    fn backends_of_two_groups_are_two() {
        let path = |group: &str, kind: &str| {
            json!({"backend": {"resource":
            {"apiGroup": group, "kind": kind, "name": "a"}}})
        };
        let paths = [
            path("a.io", "Bucket"),
            path("b.io", "Bucket"),
            path("", "Bucket.a.io"),
        ];
        let ingress = json!({"spec": {"rules": [{"http": {"paths": paths}}]}});
        assert_eq!(
            lines::<IngressRow>(ingress)[3],
            r#"Sends to: Bucket.a.io/a, Bucket.b.io/a, "Bucket.a.io"/a"#
        );
    }

    #[test]
    fn a_backend_of_an_ingress_cannot_imitate_a_list() {
        let backend = |name: &str| {
            json!({"spec": {"defaultBackend": {"resource":
            {"apiGroup": "example.io", "kind": "Bucket", "name": name}}}})
        };
        let sends_to = |name: &str| lines::<IngressRow>(backend(name)).remove(3);
        assert_eq!(sends_to("a"), "Sends to: Bucket.example.io/a");
        assert_eq!(
            sends_to("a, web:80"),
            r#"Sends to: Bucket.example.io/"a, web:80""#
        );
        assert_eq!(sends_to(" a"), r"Sends to: Bucket.example.io/\u{20}a");
    }

    #[test]
    fn the_parameters_of_a_class_cannot_imitate_another_group() {
        let told = |parameters: Value| {
            let spec = json!({"controller": "a.io/x", "parameters": parameters});
            lines::<IngressClassRow>(json!({"spec": spec})).remove(2)
        };
        let of_group = json!({"apiGroup": "a.io", "kind": "Bucket", "name": "x"});
        assert_eq!(told(of_group), "Parameters: Bucket.a.io/x");
        let dotted = json!({"kind": "Bucket.a.io", "name": "x"});
        assert_eq!(told(dotted), r#"Parameters: "Bucket.a.io"/x"#);
        let listed = json!({"kind": "Bucket", "name": "x, Bucket/y"});
        assert_eq!(told(listed), r#"Parameters: Bucket/"x, Bucket/y""#);
        assert_eq!(
            told(json!({"kind": "Bucket", "name": "x"})),
            "Parameters: Bucket/x"
        );
    }

    #[test]
    fn the_target_of_an_hpa_cannot_imitate_another_group() {
        let told = |kind: &str, name: &str| {
            let target = json!({"apiVersion": "apps/v1", "kind": kind, "name": name});
            let hpa = json!({"spec": {"maxReplicas": 2, "scaleTargetRef": target}});
            lines::<crate::k8s::hpas::HpaRow>(hpa).remove(1)
        };
        assert_eq!(told("Deployment", "web"), "Target: Deployment/web");
        assert_eq!(
            told("Deployment.apps", "web"),
            r#"Target: "Deployment.apps"/web"#
        );
        assert_eq!(told("Deployment", "a, b"), r#"Target: Deployment/"a, b""#);
    }

    #[test]
    fn the_claim_of_a_volume_cannot_imitate_one_of_another_namespace() {
        let says = |namespace: &str, name: &str| {
            let claim = json!({"namespace": namespace, "name": name});
            says::<PvRow>(json!({"spec": {"claimRef": claim}, "status": {"phase": "Bound"}}))
        };
        assert_eq!(says("lab", "data"), "Used by lab/data.");
        assert_eq!(says("a", "b/c"), r#"Used by a/"b/c"."#);
        assert_eq!(says("a/b", "c"), r#"Used by "a/b"/c."#);
        assert_eq!(says("lab", "a, lab/b"), r#"Used by lab/"a, lab/b"."#);
    }

    #[test]
    fn the_object_of_an_event_cannot_imitate_another_one() {
        let told = |kind: &str, name: &str| {
            let object = json!({"kind": kind, "name": name});
            lines::<EventListRow>(json!({"metadata": {}, "involvedObject": object})).remove(1)
        };
        assert_eq!(told("Pod", "web-0.a"), "Object: pod/web-0.a");
        assert_eq!(told("Pod.a.io", "web"), r#"Object: "pod.a.io"/web"#);
        assert_eq!(told("Pod/a", "web"), r#"Object: "pod/a"/web"#);
        assert_eq!(told("Pod", "a/web"), r#"Object: pod/"a/web""#);
    }

    #[test]
    fn a_metric_cannot_imitate_a_second_one() {
        let hpa = json!({"spec": {"maxReplicas": 2,
            "scaleTargetRef": {"kind": "Deployment", "name": "web"},
            "metrics": [{"type": "Resource", "resource": {"name": "cpu: 10%/50%, memory",
                "target": {"type": "Utilization", "averageUtilization": 80}}}]}});
        assert_eq!(
            lines::<crate::k8s::hpas::HpaRow>(hpa)[2],
            r#"Metrics: "cpu: 10%/50%, memory": <unknown>/80%"#
        );
    }

    #[test]
    fn a_cluster_role_names_the_urls_it_allows() {
        let of = |rules: Value| lines::<ClusterRoleRow>(json!({"rules": rules}));
        let urls = |urls: &[&str], verb: &str| json!({"nonResourceURLs": urls, "verbs": [verb]});
        assert_eq!(
            of(json!([urls(&["/healthz", "/api/*", "/healthz"], "get")])),
            [
                "Allows get on /healthz, /api/*.",
                "Rule 1: get on /healthz, /api/*"
            ]
        );
        assert_eq!(
            of(json!([rule(&["*"], &["*"], &["*"]), urls(&["*"], "*")])),
            [
                "Its 2 rules cover every resource, every URL.",
                "Rule 1: every action on every resource",
                "Rule 2: every action on every URL"
            ]
        );
        assert_eq!(
            lines::<ClusterRoleRow>(json!({})),
            ["Allows nothing: it has no rules."]
        );
    }

    #[test]
    fn a_cluster_role_binding_reaches_the_whole_cluster() {
        let of = |subjects: Value| {
            lines::<ClusterRoleBindingRow>(json!({"subjects": subjects,
                "roleRef": {"kind": "ClusterRole", "name": "limited"}}))
        };
        let account = json!({"kind": "ServiceAccount", "name": "limited", "namespace": "lab"});
        assert_eq!(
            of(json!([account])),
            [
                "lab/limited gets what ClusterRole limited allows, in the whole cluster.",
                "Role: ClusterRole/limited",
                "Service accounts: lab/limited",
                "Users: none",
                "Groups: none"
            ]
        );
        assert_eq!(
            of(json!(null))[0],
            "Gives nothing to anyone: it names no account, user or group."
        );
    }

    #[test]
    fn a_role_binding_says_who_gets_which_role() {
        let of = |kind: &str, subjects: Value| {
            lines::<RoleBindingRow>(json!({"subjects": subjects,
                "roleRef": {"apiGroup": "rbac.authorization.k8s.io", "kind": kind, "name": "r"}}))
        };
        let account = json!({"kind": "ServiceAccount", "name": "limited", "namespace": "lab"});
        let user = json!({"kind": "User", "name": "jane"});
        let group = json!({"kind": "Group", "name": "system:nodes"});
        assert_eq!(
            of("Role", json!([account])),
            [
                "lab/limited gets what Role r allows, in this namespace only.",
                "Role: Role/r",
                "Service accounts: lab/limited",
                "Users: none",
                "Groups: none"
            ]
        );
        assert_eq!(
            of("ClusterRole", json!([group, user, account])),
            [
                "group system:nodes and 2 more get what ClusterRole r allows, in this namespace only.",
                "Role: ClusterRole/r",
                "Service accounts: lab/limited",
                "Users: jane",
                "Groups: system:nodes"
            ]
        );
        let long = json!({"kind": "User", "name": "x".repeat(5_000)});
        let long = lines::<RoleBindingRow>(json!({"subjects": [long, long],
            "roleRef": {"kind": "Role", "name": "y".repeat(5_000)}}));
        assert!(
            long[0].contains("… and 1 more get what Role y"),
            "{}",
            long[0]
        );
        assert!(long[0].ends_with("… allows, in this namespace only."));
        assert_eq!(
            of("Role", json!([user]))[0],
            "user jane gets what Role r allows, in this namespace only."
        );
        assert_eq!(
            of("Role", json!([]))[0],
            "Gives nothing to anyone: it names no account, user or group."
        );
    }

    #[test]
    fn a_role_or_binding_with_very_long_lists_is_summarised_in_linear_time() {
        let build = |size| {
            let same = vec![""; size * 5];
            let many: Vec<String> = (0..size).map(|i| format!("r{i}")).collect();
            let many: Vec<&str> = many.iter().map(String::as_str).collect();
            let rules = json!({"rules": [rule(&same, &same, &same), rule(&many, &many, &many),
                {"nonResourceURLs": same, "verbs": same}, {"nonResourceURLs": many, "verbs": many}]});
            let subject = json!({"kind": "User", "name": "jane"});
            let binding = json!({"roleRef": {"kind": "Role", "name": "r"},
                "subjects": vec![subject; size]});
            (from_value(rules).unwrap(), from_value(binding).unwrap())
        };
        assert_linear(build, |(rules, binding)| {
            let summaries = [
                row_of::<RoleRow>(rules).summary,
                row_of::<RoleBindingRow>(binding).summary,
            ];
            assert!(format!("{summaries:?}").len() < 5000);
        });
    }

    #[test]
    fn a_long_resource_list_never_hides_that_a_rule_is_limited_to_some_objects() {
        let kinds: Vec<String> = (0..40).map(|i| format!("certificates{i}")).collect();
        let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
        let mut long = rule(&["cert-manager.io"], &kinds, &["get"]);
        long["resourceNames"] = json!(["app"]);
        let all = lines::<RoleRow>(json!({"rules": [long]}));
        assert!(all[0].ends_with(", … named app."), "{}", all[0]);
        assert!(all[1].ends_with(", … named app"), "{}", all[1]);
        let mut blank = rule(&[""], &["pods"], &["get"]);
        blank["resourceNames"] = json!(["\u{1b}"]);
        let blank = says::<RoleRow>(json!({"rules": [blank]}));
        assert!(blank.starts_with("Allows get on pods named"), "{blank}");
        let one = list(["x".repeat(5_000)].into_iter());
        assert!(one.chars().count() == LIST_MAX && one.ends_with('…'));
    }

    #[test]
    fn names_that_are_cut_to_the_same_text_do_not_multiply() {
        let many: Vec<String> = (0..50).map(|i| "x".repeat(400) + &i.to_string()).collect();
        let rule = PolicyRule {
            api_groups: Some(many.clone()),
            resources: Some(many),
            ..PolicyRule::default()
        };
        assert_eq!(resources(&rule).count(), 1);
    }

    #[test]
    fn a_cut_list_of_pull_secrets_never_ends_in_a_name_without_what_it_hides() {
        let secrets = json!([{"name": "x".repeat(391)}, {"name": "regcred\u{200b}"}]);
        let told = lines::<ServiceAccountRow>(json!({"imagePullSecrets": secrets}));
        assert!(told[1].ends_with('…'), "{}", told[1]);
    }

    #[test]
    fn a_cut_role_of_a_binding_never_ends_as_if_nothing_were_hidden() {
        let role = |name: String| {
            let role = json!({"roleRef": {"kind": "Role", "name": name}});
            lines::<RoleBindingRow>(role).remove(1)
        };
        let told = role("x".repeat(388) + "\u{200b}");
        assert!(told.ends_with('…'), "{told}");
        assert_eq!(role("reader\u{200b}".into()), r"Role: Role/reader\u{200b}");
    }

    #[test]
    fn a_long_resource_name_is_not_built_for_every_group_at_once() {
        let groups: Vec<String> = (0..5_000).map(|i| format!("g{i}")).collect();
        let rule = PolicyRule {
            api_groups: Some(groups),
            resources: Some(vec!["x".repeat(100_000)]),
            ..PolicyRule::default()
        };
        let mut all = resources(&rule);
        let start = std::time::Instant::now();
        assert!(all.next().is_some());
        assert!(start.elapsed().as_millis() < 50, "{:?}", start.elapsed());
        assert_eq!(all.count(), 4_999);
    }

    #[test]
    fn an_event_is_its_message_and_a_deleted_object_says_so() {
        let event = json!({"metadata": {}, "involvedObject": {"kind": "Pod", "name": "x"},
            "type": "Warning", "reason": "BackOff", "message": "Back-off", "count": 3,
            "source": {"component": "kubelet"}});
        assert_eq!(
            lines::<EventListRow>(event),
            [
                "Back-off",
                "Object: pod/x",
                "Reason: BackOff",
                "Count: 3",
                "Source: kubelet"
            ]
        );
        let mut gone = replicas(2, 2);
        gone["metadata"] = json!({"deletionTimestamp": "2026-12-23T00:00:00Z"});
        assert_eq!(says::<DeploymentRow>(gone), "Being deleted.");
    }

    #[test]
    fn a_claim_with_a_named_volume_that_is_not_bound_shows_the_size_it_asked_for() {
        let claim = json!({"spec": {"volumeName": "pv-1",
                "resources": {"requests": {"storage": "10Gi"}}},
            "status": {"phase": "Pending"}});
        assert_eq!(lines::<PvcRow>(claim)[1], "Size: 10Gi asked for");
    }

    #[test]
    fn a_work_queue_job_has_no_total_to_measure_against() {
        let queue = json!({"spec": {"parallelism": 3, "template": template()},
            "status": {"succeeded": 2}});
        let all = lines::<JobRow>(queue.clone());
        assert_eq!(all[..2], ["Running: 2 done so far.", "Done: 2"]);
        let row = row_of::<JobRow>(&from_value(queue).unwrap());
        assert_eq!(row.summary.facts[0].gauge, None);
    }

    #[test]
    fn a_load_balancer_without_an_address_is_not_called_reachable() {
        let service = |status: Value| json!({"spec": {"type": "LoadBalancer", "selector": {"a": "b"}}, "status": status});
        let kind = |status| lines::<ServiceRow>(service(status)).remove(3);
        assert_eq!(kind(json!({})), "Type: LoadBalancer · no address yet");
        assert_eq!(
            kind(json!({"loadBalancer": {"ingress": [{"ip": "10.0.0.5"}]}})),
            "Type: LoadBalancer · reachable through a load balancer"
        );
    }

    #[test]
    fn an_ingress_with_very_many_backends_is_summarised_in_linear_time() {
        let build = |size| {
            let paths: Vec<Value> = (0..size)
                .map(|i| {
                    json!({"pathType": "Prefix", "backend":
                        {"service": {"name": format!("service-{i}"), "port": {"number": 80}}}})
                })
                .collect();
            from_value(json!({"spec": {"rules": [{"http": {"paths": paths}}]}})).unwrap()
        };
        assert_linear(build, |object| {
            let summary = row_of::<IngressRow>(object).summary;
            let sent_to = summary.facts[2].value.text(Timestamp::UNIX_EPOCH);
            assert!(sent_to.chars().count() <= 400);
        });
    }

    #[test]
    fn a_cut_sentence_or_fact_always_ends_in_a_mark() {
        use crate::k8s::events::EventListRow;
        use crate::k8s::storage::StorageClassRow;
        type Told<'a> = (&'a str, &'a str, &'a dyn Fn(&str) -> String);
        let hosts = |x: &str| {
            let object = json!({"spec": {"rules": [{"host": x}]}});
            lines::<IngressRow>(object).remove(2)
        };
        let address = |x: &str| {
            let at = json!({"loadBalancer": {"ingress": [{"hostname": x}]}});
            says::<IngressRow>(json!({"status": at}))
        };
        let image = |x: &str| {
            let mut object = replicas(1, 1);
            object["spec"]["template"] =
                json!({"spec": {"containers": [{"name": "a", "image": x}]}});
            lines::<DeploymentRow>(object).remove(2)
        };
        let nodes = |x: &str| {
            let mut object = replicas(1, 1);
            object["spec"]["template"]["spec"]["nodeSelector"] = json!({"k": x});
            lines::<DaemonSetRow>(object).remove(3)
        };
        let schedule = |x: &str| {
            let spec = json!({"schedule": x, "jobTemplate": {}});
            lines::<CronJobRow>(json!({"spec": spec})).remove(1)
        };
        let event = |field: &str, line: usize, x: &str| {
            let mut object = json!({"metadata": {}, "involvedObject": {}});
            object[field] = x.into();
            lines::<EventListRow>(object).remove(line)
        };
        let provisioner = |x: &str| lines::<StorageClassRow>(json!({"provisioner": x})).remove(1);
        let handler =
            |x: &str| lines::<IngressClassRow>(json!({"spec": {"controller": x}})).remove(1);
        let service = |x: &str| lines::<ServiceRow>(json!({"spec": {"type": x}})).remove(3);
        let told: [Told; 12] = [
            ("", "", &|x| sentence(x).text),
            ("Hosts: ", "", &hosts),
            ("Reachable at ", ".", &address),
            ("Image: ", "", &image),
            ("Node selector: k=", "", &nodes),
            ("Schedule: ", "", &schedule),
            ("", "", &|x| event("message", 0, x)),
            ("Reason: ", "", &|x| event("reason", 2, x)),
            ("Source: ", "", &|x| event("reportingComponent", 4, x)),
            ("Provisioner: ", "", &provisioner),
            ("Controller: ", "", &handler),
            ("Type: ", "", &service),
        ];
        let wrong = told.iter().filter_map(|(before, after, tell)| {
            // What is in the text besides the letters: a label is no part of it.
            let label = before.find(": ").map_or(0, |at| at + 2);
            let room = 400 - (before.len() - label) - after.len();
            let whole = tell(&"x".repeat(room));
            let cut = tell(&"x".repeat(room + 1));
            let fits = whole == format!("{before}{}{after}", "x".repeat(room));
            let marked = cut.ends_with('…') && cut.chars().count() == label + 400;
            (!fits || !marked).then_some((*before, fits, marked))
        });
        let wrong: Vec<_> = wrong.collect();
        assert!(
            wrong.is_empty(),
            "(text, whole fits, cut is marked): {wrong:#?}"
        );
    }

    // Lower case like the cell, so it has no row in `no_sentence_tells_a_hidden_name_as_another`.
    #[test]
    fn the_kind_of_an_event_object_is_told_with_what_it_hides() {
        let event = json!({"metadata": {}, "involvedObject": {"kind": "Pod\u{200b}", "name": "a"}});
        let row = row_of::<EventListRow>(&from_value(event).unwrap());
        assert_eq!(row.summary.facts[0].value.text, r"pod\u{200b}/a");
        assert_eq!(row.cells[3], "pod/a", "the cell keeps the cleaned name");
    }

    #[test]
    fn api_text_is_stripped_and_cut_and_no_env_value_or_annotation_is_read() {
        let mut object = replicas(1, 2);
        object["spec"]["template"]["spec"]["containers"][0]["image"] =
            format!("evil\u{1b}[2J{}", "x".repeat(5000)).into();
        object["spec"]["selector"]["matchLabels"] = json!({"a\u{7}": "y".repeat(5000)});
        let all = lines::<DeploymentRow>(object);
        assert!(all.iter().all(|l| l.chars().count() < 450), "{all:?}");
        assert!(!all.iter().any(|l| l.contains(['\u{1b}', '\u{7}'])));
        assert!(!format!("{:?}", lines::<DeploymentRow>(replicas(1, 2))).contains("hunter2"));
        let event = json!({"metadata": {}, "involvedObject": {}, "message": "a\u{1b}b"});
        assert!(!says::<EventListRow>(event).contains('\u{1b}'));
    }
}
