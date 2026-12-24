use std::collections::HashSet;

use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{
    ConfigMap, PersistentVolumeClaim, PodTemplateSpec, Service, ServiceAccount,
};
use k8s_openapi::api::networking::v1::{Ingress, NetworkPolicy};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use k8s_openapi::jiff::Timestamp;

use super::bounded;
use super::config_maps::{bytes_text, key_sizes};
use super::events::EventListRow;
use super::hpas::HpaRow;
use super::ingresses::{IngressClassRow, IngressRow};
use super::jobs::{CronJobRow, JobRow};
use super::kinds::{KindRow, Mark};
use super::services::{MAX_SELECTOR_LABELS, PENDING, ServicePods, ServiceRow};
use super::storage::{PvRow, PvcRow, StorageClassRow, storage};
use crate::describe::{backend_text, limit_text, policy_types, selector_text, selects_all};
use crate::rules::hpa_findings;
use crate::ui::format_age;

const NOT_SET: &str = "not set";
const DEFAULT_RETRIES: i32 = 6;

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
        text: bounded(text),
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

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

pub(super) fn being_deleted() -> Live {
    sentence("Being deleted.")
}

fn images(template: &PodTemplateSpec) -> Fact {
    let containers = template.spec.iter().flat_map(|s| &s.containers);
    let images: Vec<String> = containers
        .filter_map(|c| c.image.as_deref().map(bounded))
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

fn pods_ready(mark: Mark, (ready, desired): (i32, i32)) -> Live {
    sentence(&match (mark, desired) {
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
    Summary {
        sentence: pods_ready(mark, ready),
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
    Summary {
        sentence: pods_ready(mark, ready),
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
    let text = match (hpa_findings(obj).pop(), row.mark()) {
        (Some(finding), _) => finding.why,
        (None, Mark::Ok) => format!("Scaling works: {now} {pods} now, between {min} and {max}."),
        _ if off => "Scaling is off: its target is scaled to zero.".into(),
        _ => "Cannot tell whether scaling works; d shows its conditions.".into(),
    };
    Summary {
        sentence: sentence(&text),
        facts: vec![
            fact("Target", &row.reference),
            fact("Metrics", &row.targets),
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

pub fn pods_mark(pods: ServicePods) -> Mark {
    match pods.ready {
        _ if pods.unready_too && pods.matching > 0 => Mark::Ok,
        0 => Mark::Error,
        n if n < pods.matching => Mark::Warn,
        _ => Mark::Ok,
    }
}

// The summary of a Service whose pods are known.
pub fn with_pods(summary: &Summary, pods: ServicePods) -> Summary {
    let ServicePods {
        matching, ready, ..
    } = pods;
    let text = match (matching, ready) {
        (0, _) => "No pod matches this Service, so traffic sent to it goes nowhere.".into(),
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
        "No address yet: no controller has taken it.".into()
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

pub(super) fn ingress_class(row: &IngressClassRow) -> Summary {
    let text = format!("Ingresses of this class are handled by {}.", row.controller);
    Summary {
        sentence: sentence(&text),
        facts: vec![
            fact("Controller", &row.controller),
            fact("Parameters", &row.parameters),
            fact("Default", yes_no(row.default)),
        ],
    }
}

fn traffic(affected: bool, rules: usize) -> String {
    match (affected, rules) {
        (false, _) => "not limited".into(),
        (true, 0) => "nothing allowed".into(),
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
    let requests = obj.spec.as_ref().and_then(|s| s.resources.as_ref());
    let wanted = storage(requests.and_then(|r| r.requests.as_ref()));
    let given = obj.status.as_ref().and_then(|s| s.capacity.as_ref());
    let size = given.map_or_else(|| format!("{wanted} asked for"), |c| storage(Some(c)));
    let or_none = |text: &str| fact_text(text, "none yet");
    Summary {
        sentence: sentence(text),
        facts: vec![
            fact("Size", &size),
            fact("Access", &or_none(&row.access_modes)),
            fact("Class", &fact_text(&row.storage_class, NOT_SET)),
            fact("Volume", &or_none(&row.volume)),
        ],
    }
}

fn fact_text(text: &str, missing: &str) -> String {
    if text.is_empty() { missing } else { text }.to_owned()
}

pub(super) fn volume(row: &PvRow) -> Summary {
    let text = match row.status.as_str() {
        "Bound" => format!("Used by {}.", row.claim),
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
            fact("Class", &fact_text(&row.storage_class, NOT_SET)),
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
    let pull: Vec<String> = pull.map(|s| bounded(&s.name)).collect();
    let secrets = match obj.secrets.as_ref().map_or(0, Vec::len) {
        0 => "none".into(),
        n => n.to_string(),
    };
    Summary {
        sentence: sentence(text),
        facts: vec![
            fact("Pull secrets", &fact_text(&pull.join(", "), "none")),
            fact("Secrets", &secrets),
        ],
    }
}

pub(super) fn event(row: &EventListRow, count: i32, from: &str) -> Summary {
    Summary {
        sentence: sentence(&row.message),
        facts: vec![
            fact("Object", &row.object),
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
    use crate::k8s::access::ServiceAccountRow;
    use crate::k8s::config_maps::ConfigMapRow;
    use crate::k8s::kinds::row_of;
    use crate::k8s::network_policies::NetworkPolicyRow;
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
                Mark::Error,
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
                unready_too: false,
            };
            let all = with_pods(&stored.summary, pods);
            let labels: Vec<_> = all.facts.iter().map(|f| f.label).collect();
            assert_eq!(labels, ["Selector", "Pods", "Ports", "Type"]);
            assert_eq!(pods_mark(pods), mark);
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
        assert_eq!(
            says::<IngressRow>(json!({})),
            "No address yet: no controller has taken it."
        );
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
                "Outgoing: nothing allowed"
            ]
        );
        assert_eq!(
            lines::<NetworkPolicyRow>(json!({"spec": {"podSelector": {}, "ingress": [{}, {}]}})),
            [
                "Applies to every pod in its namespace.",
                "Incoming: 2 rules",
                "Outgoing: not limited"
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
        let paths: Vec<Value> = (0..40_000)
            .map(|i| {
                json!({"pathType": "Prefix",
                    "backend": {"service": {"name": format!("service-{i}"), "port": {"number": 80}}}})
            })
            .collect();
        let object = from_value(json!({"spec": {"rules": [{"http": {"paths": paths}}]}})).unwrap();
        let start = std::time::Instant::now();
        let summary = row_of::<IngressRow>(&object).summary;
        assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
        assert!(summary.facts[2].value.text(Timestamp::UNIX_EPOCH).len() <= 400);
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
