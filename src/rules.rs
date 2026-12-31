use std::collections::{BTreeMap, HashMap, HashSet};

use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{Job, JobCondition};
use k8s_openapi::api::core::v1::{
    Container, ContainerStateTerminated, ContainerStatus, Event as CoreEvent, Node, NodeCondition,
    Pod, PodSpec, PodStatus,
};
use k8s_openapi::jiff::{SignedDuration, Timestamp};

use crate::audit::told_name;
use crate::follow::HASH_LABEL;
use crate::k8s::{
    PRESSURES, ShellCommand, bounded, bounded_message, condition_true, cut_text, init_reason,
    message_text, named_command, strip_control,
};
use crate::owner::controller;

mod creates;
mod volumes;
pub use creates::{CREATE_EVENTS, drop_answered, is_create_event};
pub use volumes::{is_reported_once, is_volume_event};

const UNSCHEDULABLE: &str = "Unschedulable";
pub const EVICTED: &str = "Evicted";
// The kubelet's reason for a pod it stopped because its node shuts down.
const NODE_SHUT_DOWN: &str = "Terminated";
const OOM_KILLED: &str = "OOMKilled";
// Before the cause runc writes who called whom, which fills a small popup.
const RUNTIME_LEAD: &str = "unable to start container process: ";
const STATUS_UNKNOWN: &str = "ContainerStatusUnknown";

// The runtime could not run the program: there is no log, and the start time is 1970.
pub fn never_started(t: &ContainerStateTerminated) -> bool {
    matches!(
        t.reason.as_deref(),
        Some("StartError" | "ContainerCannotRun")
    )
}

pub fn explain_exit(code: i32, reason: Option<&str>) -> Option<&'static str> {
    Some(match (code, reason) {
        (0, _) => "it ended without an error",
        (1 | 2, _) => "it crashed",
        (126, _) => "the command was found but could not be run",
        (127, _) => "the command was not found",
        (137, Some(OOM_KILLED)) => "it ran out of memory and was stopped",
        (137, Some(STATUS_UNKNOWN)) => "no exit status was read: Kubernetes lost track of it",
        (137, _) => "it was killed; the code does not say by whom",
        (143, _) => "it was stopped",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pod,
    Node,
    Job,
    Hpa,
    // What should make pods and cannot: a ReplicaSet, a Job and so on.
    Workload(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub kind: Kind,
    pub namespace: Option<String>,
    pub name: String,
    pub container: Option<String>,
    pub status: String,
    pub why: String,
    pub commands: Vec<ShellCommand>,
}

pub const CRASH_LOOP: &str = "CrashLoopBackOff";
const CONFIG_ERROR: &str = "CreateContainerConfigError";
const STARTING_REASONS: [&str; 2] = ["ContainerCreating", "PodInitializing"];
const RESTART_WARN: i32 = 5;
const IMAGE_REASONS: [&str; 7] = [
    "ErrImagePull",
    "ImagePullBackOff",
    "InvalidImageName",
    "ErrImageNeverPull",
    "ImageInspectError",
    "RegistryUnavailable",
    "SignatureValidationFailed",
];
const NOT_READY_AFTER: SignedDuration = SignedDuration::from_mins(5);
// Memory, disk and PID pressure; NetworkUnavailable is not a pressure.
const PRESSURE_RULES: usize = 3;
const BACK_OFF_NOTE: &str = "Kubernetes waits longer before each restart";
pub const INIT_LEAD: &str = "init container ";

// --- START FEATURE: pod-rules ---
// Every string from the API goes through bounded or cut_text before it reaches a Finding.
pub fn pod_findings(pod: &Pod, now: Timestamp) -> Vec<Finding> {
    let Some(status) = &pod.status else {
        return Vec::new();
    };
    if let Some(deadline) = deletion_deadline(pod) {
        return if deadline <= now {
            vec![stuck_finding(pod)]
        } else {
            Vec::new()
        };
    }
    if status.phase.as_deref() == Some("Succeeded") {
        return Vec::new();
    }
    if let Some(d) = unschedulable_diagnosis(status) {
        return vec![pod_finding(pod, d, None)];
    }
    let init = status.init_container_statuses.iter().flatten();
    let main = status.container_statuses.iter().flatten();
    let named = init.clone().count() + main.clone().count() > 1;
    let mut found: Vec<Finding> = init
        .filter(|cs| !exited_cleanly(cs))
        .chain(main)
        .filter_map(|cs| container_finding(pod, cs, named))
        .collect();
    if found.is_empty() {
        let slow = volumes::slow_start_diagnosis(pod, now);
        let d = slow.or_else(|| rejected_diagnosis(status));
        found.extend(d.map(|d| pod_finding(pod, d, None)));
    }
    found
}

// With the pod's own events: a missing volume is told by them only, and says more than the rest.
pub fn explain_pod(pod: &Pod, events: &[&CoreEvent], now: Timestamp) -> Vec<Finding> {
    volumes::volume_finding(pod, events, now).map_or_else(|| pod_findings(pod, now), |f| vec![f])
}

// The moment a pod is no longer new; None when a container of it restarted.
fn new_until(pod: &Pod) -> Option<Timestamp> {
    let status = pod.status.as_ref()?;
    let init = status.init_container_statuses.iter().flatten();
    let mut all = init.chain(status.container_statuses.iter().flatten());
    let created = pod.metadata.creation_timestamp.as_ref();
    let started = status.start_time.as_ref().or(created)?;
    let until = started.0.checked_add(NOT_READY_AFTER).ok()?;
    all.all(|cs| cs.restart_count == 0).then_some(until)
}

// Not ready yet, or not any more, as every pod is for a while: it started or is being deleted, and
// Problems has no row for it. `events` are its own.
pub fn is_passing_through(pod: &Pod, events: &[CoreEvent], now: Timestamp) -> bool {
    let phase = pod.status.as_ref().and_then(|s| s.phase.as_deref());
    let refs: Vec<&CoreEvent> = events.iter().collect();
    matches!(phase, Some("Pending" | "Running"))
        && (pod.metadata.deletion_timestamp.is_some() || new_until(pod).is_some_and(|t| now < t))
        && explain_pod(pod, &refs, now).is_empty()
        && events_of_listed_pods(events, &pods_by_uid(&[pod]), now).is_empty()
}

pub fn pod_deadline(pod: &Pod, now: Timestamp) -> Option<Timestamp> {
    let problem = deletion_deadline(pod).or_else(|| volumes::slow_start_deadline(pod));
    // Describe marks a pod that is not ready differently from then on.
    let is_going = pod.metadata.deletion_timestamp.is_some();
    let settled = new_until(pod).filter(|_| !is_going && !is_ready(pod));
    let all = problem.into_iter().chain(settled);
    all.filter(|d| *d > now).min()
}

// What `problems` reads; a new source is one field here and one line at the app's call site.
#[derive(Clone, Copy, Default)]
pub struct Sources<'a> {
    pub pods: &'a [Pod],
    pub nodes: &'a [Node],
    pub events: &'a [CoreEvent],
    // Only those that `drop_answered` left.
    pub creates: &'a [CoreEvent],
    pub jobs: &'a [Job],
    pub hpas: &'a [HorizontalPodAutoscaler],
}

#[derive(Debug, Default, PartialEq)]
pub struct Problems {
    pub findings: Vec<Finding>,
    pub next_wake: Option<Timestamp>,
}

// Errors first, then warnings, then namespace and name. `next_wake` is the soonest moment a
// finding appears without any cluster event: the caller sleeps until then.
pub fn problems(src: &Sources<'_>, now: Timestamp) -> Problems {
    let Sources {
        pods,
        nodes,
        events,
        creates,
        jobs,
        hpas,
    } = *src;
    let over = ended_job_uids(jobs);
    let newest = newest_running(pods);
    let is_over = |p: &Pod| is_told_by_job(p, &over) || is_replaced(p, &newest);
    let kept: Vec<&Pod> = pods.iter().filter(|p| !is_over(p)).collect();
    let volume_events = volume_events_by_pod(events);
    let of_pod = |p: &&Pod| {
        let uid = p.metadata.uid.as_deref();
        let events = uid.and_then(|u| volume_events.get(u));
        explain_pod(p, events.map_or(&[], Vec::as_slice), now)
    };
    let mut findings: Vec<Finding> = kept.iter().flat_map(of_pod).collect();
    findings.extend(nodes.iter().flat_map(|n| node_findings(n, now)));
    let by_uid = pods_by_uid(&kept);
    let ready_now = |e: &CoreEvent| {
        let pod = e.involved_object.uid.as_deref().and_then(|u| by_uid.get(u));
        pod.is_some_and(|p| is_ready(p))
    };
    let probes = events_of_listed_pods(events, &by_uid, now);
    findings.extend(event_findings(&probes, ready_now));
    findings.extend(jobs.iter().flat_map(job_findings));
    findings.extend(hpas.iter().flat_map(hpa_findings));
    let (refused, refused_until) = creates::create_findings(creates);
    findings.extend(refused);
    let key = |f: &Finding| (f.severity, f.namespace.clone(), f.name.clone());
    findings.sort_by_cached_key(key);
    let quiet = volume_events.values().flatten();
    let quiet = quiet.filter_map(|e| volumes::quiet_at(e));
    Problems {
        findings,
        next_wake: pods
            .iter()
            .filter_map(|p| pod_deadline(p, now))
            .chain(nodes.iter().filter_map(|n| node_deadline(n, now)))
            .chain(quiet.filter(|t| *t > now))
            .chain(refused_until)
            .min(),
    }
}

fn volume_events_by_pod(events: &[CoreEvent]) -> HashMap<&str, Vec<&CoreEvent>> {
    let mut by_pod: HashMap<&str, Vec<&CoreEvent>> = HashMap::new();
    for e in events.iter().filter(|e| is_volume_event(e)) {
        if let Some(uid) = e.involved_object.uid.as_deref() {
            by_pod.entry(uid).or_default().push(e);
        }
    }
    by_pod
}

fn ended_job_uids(jobs: &[Job]) -> HashSet<&str> {
    let is = |j: &Job, kind| job_condition(j, kind).is_some();
    let over = jobs.iter().filter(|j| is(j, "Failed") || is(j, "Complete"));
    over.filter_map(|j| j.metadata.uid.as_deref()).collect()
}

fn job_condition<'a>(job: &'a Job, kind: &str) -> Option<&'a JobCondition> {
    let conditions = job.status.as_ref().and_then(|s| s.conditions.as_deref());
    let mut all = conditions.unwrap_or_default().iter();
    all.find(|c| c.type_ == kind && c.status == "True")
}

// A failed Job's row already says why its pods ended, and one that succeeded got over it. Neither
// says why a pod does not go away.
fn is_told_by_job(pod: &Pod, job_uids: &HashSet<&str>) -> bool {
    let mut owners = pod.metadata.owner_references.iter().flatten();
    pod.metadata.deletion_timestamp.is_none()
        && owners.any(|o| o.kind == "Job" && job_uids.contains(o.uid.as_str()))
}

// Namespace and name of the Deployment that a pod is a replica of (true), or of a ReplicaSet without
// one. Not by the ReplicaSet itself: after a new version the replacement belongs to another one.
type Replicas<'a> = (&'a str, &'a str, bool);

fn replicas_of(pod: &Pod) -> Option<Replicas<'_>> {
    let owner = controller(&pod.metadata).filter(|o| o.kind == "ReplicaSet")?;
    let labels = pod.metadata.labels.as_ref();
    let hash = labels.and_then(|l| l.get(HASH_LABEL));
    let deployment = hash.and_then(|h| owner.name.strip_suffix(h.as_str())?.strip_suffix('-'));
    let namespace = pod.metadata.namespace.as_deref()?;
    let name = deployment.unwrap_or(&owner.name);
    Some((namespace, name, deployment.is_some()))
}

fn is_in(pod: &Pod, phase: &str) -> bool {
    let of = pod.status.as_ref().and_then(|s| s.phase.as_deref());
    pod.metadata.deletion_timestamp.is_none() && of == Some(phase)
}

// When the newest running pod of each was made.
fn newest_running(pods: &[Pod]) -> HashMap<Replicas<'_>, Timestamp> {
    let mut newest = HashMap::new();
    for p in pods.iter().filter(|p| is_in(p, "Running")) {
        if let (Some(of), Some(made)) = (replicas_of(p), &p.metadata.creation_timestamp) {
            let at = newest.entry(of).or_insert(made.0);
            *at = made.0.max(*at);
        }
    }
    newest
}

// The clock of a node may be ahead of the one that dates the replacement.
const CLOCK_SKEW: SignedDuration = SignedDuration::from_secs(5);

// Kubernetes does not tell it: the latest time that the pod carries. A pod that its node rejected
// has only the start.
fn failed_at(pod: &Pod) -> Option<Timestamp> {
    let status = pod.status.as_ref();
    let conditions = status
        .into_iter()
        .flat_map(|s| s.conditions.iter().flatten());
    let changed = conditions.filter_map(|c| c.last_transition_time.as_ref());
    let started = status.and_then(|s| s.start_time.as_ref());
    let made = pod.metadata.creation_timestamp.as_ref();
    changed.chain(started).chain(made).map(|t| t.0).max()
}

// A failed pod stays behind until somebody deletes it. A replacement in trouble has its own row.
fn is_replaced(pod: &Pod, newest: &HashMap<Replicas<'_>, Timestamp>) -> bool {
    let made = replicas_of(pod).and_then(|of| newest.get(&of));
    let since = failed_at(pod);
    let own = pod.metadata.creation_timestamp.as_ref();
    // One made together with it is a replica beside it, not its replacement.
    let is_later = |made: Timestamp| own.is_some_and(|own| made > own.0);
    let follows = |(made, since): (&Timestamp, Timestamp)| {
        *made >= since || (is_later(*made) && *made >= since - CLOCK_SKEW)
    };
    is_in(pod, "Failed") && made.zip(since).is_some_and(follows)
}

// The Overview's "Needs attention" counts what `summarise` counts: pods and nodes, not Jobs or HPAs.
pub fn overview_findings(p: &Problems) -> impl Iterator<Item = &Finding> {
    p.findings
        .iter()
        .filter(|f| matches!(f.kind, Kind::Pod | Kind::Node))
}

// --- START FEATURE: job-rules ---
// Status is the condition's own reason, read and never recomputed. API text goes through bounded or cut_text.
pub fn job_findings(job: &Job) -> Vec<Finding> {
    let Some(condition) = job_condition(job, "Failed") else {
        return Vec::new();
    };
    let name = bounded(job.metadata.name.as_deref().unwrap_or_default());
    let namespace = job.metadata.namespace.as_deref().map(bounded);
    let mut why = "the Job failed and will not run again".to_owned();
    let message = bounded_message(condition.message.as_deref());
    if !message.is_empty() {
        why += &format!("; {message}");
    }
    let flags = namespace_flag(namespace.as_deref());
    let status = condition
        .reason
        .as_deref()
        .map(cut_text)
        .filter(|r| !r.is_empty());
    vec![Finding {
        severity: Severity::Error,
        kind: Kind::Job,
        namespace,
        status: status.unwrap_or_else(|| "Failed".to_owned()),
        why,
        commands: vec![
            named_command("kubectl describe job", &[&name], flags.clone()),
            named_command("kubectl logs", &[format!("job/{name}")], flags),
        ],
        name,
        container: None,
    }]
}
// --- END FEATURE: job-rules ---

// --- START FEATURE: hpa-rules ---
// Status is the False condition's own reason. AbleToScale goes first: when the target cannot be read the
// controller stops there and leaves an old ScalingActive. ScalingDisabled (target at 0) is not a problem.
pub fn hpa_findings(hpa: &HorizontalPodAutoscaler) -> Vec<Finding> {
    let conditions = hpa.status.as_ref().and_then(|s| s.conditions.as_deref());
    let failed = |kind: &str| {
        let mut all = conditions.unwrap_or_default().iter();
        all.find(|c| c.type_ == kind && c.status == "False")
    };
    let Some(condition) = failed("AbleToScale").or_else(|| failed("ScalingActive")) else {
        return Vec::new();
    };
    let reason = cut_text(condition.reason.as_deref().unwrap_or_default());
    if reason == "ScalingDisabled" {
        return Vec::new();
    }
    let lead = match reason.as_str() {
        "FailedGetScale" => "the HPA cannot read its target, so it does nothing: ",
        "FailedUpdateScale" => "the HPA cannot change its target's pod count: ",
        r if r.starts_with("FailedGet") && r.ends_with("Metric") => {
            "metrics not available, the HPA does nothing: "
        }
        _ => "the HPA is not scaling: ",
    };
    let name = bounded(hpa.metadata.name.as_deref().unwrap_or_default());
    let namespace = hpa.metadata.namespace.as_deref().map(bounded);
    let flags = namespace_flag(namespace.as_deref());
    vec![Finding {
        severity: Severity::Warn,
        kind: Kind::Hpa,
        namespace,
        status: if reason.is_empty() {
            condition.type_.clone()
        } else {
            reason
        },
        why: format!("{lead}{}", bounded_message(condition.message.as_deref())),
        commands: vec![named_command("kubectl describe hpa", &[&name], flags)],
        name,
        container: None,
    }]
}
// --- END FEATURE: hpa-rules ---

// --- START FEATURE: node-rules ---
// Every string from the API goes through bounded or cut_text before it reaches a Finding.
pub fn node_findings(node: &Node, now: Timestamp) -> Vec<Finding> {
    let conditions = node_conditions(node);
    let not_ready = not_ready_since(conditions)
        .filter(|since| *since <= now)
        .map(|_| not_ready_finding(node, conditions));
    let pressures = PRESSURES[..PRESSURE_RULES]
        .iter()
        .filter(|(kind, _)| {
            conditions
                .iter()
                .any(|c| c.type_ == *kind && c.status == "True")
        })
        .map(|(kind, words)| pressure_finding(node, kind, words));
    not_ready.into_iter().chain(pressures).collect()
}

pub fn node_deadline(node: &Node, now: Timestamp) -> Option<Timestamp> {
    not_ready_since(node_conditions(node)).filter(|d| *d > now)
}

fn node_conditions(node: &Node) -> &[NodeCondition] {
    node.status
        .as_ref()
        .and_then(|s| s.conditions.as_deref())
        .unwrap_or_default()
}

// The moment a Ready condition that is not True has lasted NOT_READY_AFTER.
fn not_ready_since(conditions: &[NodeCondition]) -> Option<Timestamp> {
    let ready = conditions.iter().find(|c| c.type_ == "Ready")?;
    let changed = ready.last_transition_time.as_ref()?.0;
    if ready.status == "True" {
        return None;
    }
    changed.checked_add(NOT_READY_AFTER).ok()
}

fn node_finding(node: &Node, severity: Severity, status: &str, why: String) -> Finding {
    let name = bounded(node.metadata.name.as_deref().unwrap_or_default());
    Finding {
        severity,
        kind: Kind::Node,
        namespace: None,
        commands: vec![named_command(
            "kubectl describe node",
            &[&name],
            ShellCommand::default(),
        )],
        name,
        container: None,
        status: status.to_owned(),
        why: strip_control(&why),
    }
}

fn not_ready_finding(node: &Node, conditions: &[NodeCondition]) -> Finding {
    let ready = conditions.iter().find(|c| c.type_ == "Ready");
    let message = bounded_message(ready.and_then(|c| c.message.as_deref()));
    let mut why = format!(
        "the kubelet has not reported it ready for over {} minutes",
        NOT_READY_AFTER.as_mins()
    );
    if !message.is_empty() {
        why += &format!("; {message}");
    }
    node_finding(node, Severity::Error, "NotReady", why)
}

fn pressure_finding(node: &Node, kind: &str, words: &str) -> Finding {
    let why = format!("{words}; evictions are coming");
    node_finding(node, Severity::Warn, kind, why)
}

// --- END FEATURE: node-rules ---

// --- START FEATURE: event-rules ---
// Every string from the API goes through bounded or cut_text before it reaches a Finding.
const PROBE_FAILED: &str = "Unhealthy";
const FLAP_MIN: i32 = 3;
const FLAP_WINDOW: SignedDuration = SignedDuration::from_hours(1);
// What the watch asks for. A field selector has no "or", so it leaves out the frequent reasons no
// rule reads; `is_rule_event` drops the rest.
pub const POD_EVENTS: &str = "type=Warning,involvedObject.kind=Pod,reason!=BackOff,reason!=Failed,reason!=FailedScheduling,reason!=PolicyViolation";

pub fn is_probe_event(e: &CoreEvent) -> bool {
    e.reason.as_deref() == Some(PROBE_FAILED) && e.involved_object.kind.as_deref() == Some("Pod")
}

pub fn is_rule_event(e: &CoreEvent) -> bool {
    is_probe_event(e) || is_volume_event(e)
}

// Probe events only. Events of a pod that is gone (or was replaced under the same name) are
// dropped. So are those of a pod that has recovered, unless its probe failed FLAP_MIN times in the
// last hour: that pod is flapping, and a readiness probe stops nothing, so `recovered` cannot tell.
// The failures of a slow start are no flapping.
fn events_of_listed_pods(
    events: &[CoreEvent],
    by_uid: &HashMap<&str, &Pod>,
    now: Timestamp,
) -> Vec<CoreEvent> {
    let recent_since = now.checked_sub(FLAP_WINDOW).ok();
    let in_window =
        |e: &CoreEvent| crate::k8s::event_time(e).is_some_and(|t| Some(t) >= recent_since);
    let slow = |e: &CoreEvent| {
        let pod = e.involved_object.uid.as_deref().and_then(|u| by_uid.get(u));
        pod.is_some_and(|p| is_slow_start(p, e))
    };
    let counts = |e: &CoreEvent| in_window(e) && !slow(e);
    let mut recent: HashMap<&str, i32> = HashMap::new();
    for e in events.iter().filter(|e| is_probe_event(e) && counts(e)) {
        if let Some(uid) = e.involved_object.uid.as_deref() {
            let sum = recent.entry(uid).or_insert(0);
            *sum = sum.saturating_add(event_count(e));
        }
    }
    let flapping = |uid: &str| recent.get(uid).is_some_and(|n| *n >= FLAP_MIN);
    let current = |e: &&CoreEvent| match e.involved_object.uid.as_deref() {
        None => true,
        Some(uid) => by_uid.get(uid).is_some_and(|p| {
            let over = recovered(p, crate::k8s::event_time(e));
            !(is_ready(p) && slow(e)) && (!over || (flapping(uid) && in_window(e)))
        }),
    };
    let probes = events.iter().filter(|e| is_probe_event(e));
    probes.filter(current).cloned().collect()
}

fn pods_by_uid<'a>(pods: &[&'a Pod]) -> HashMap<&'a str, &'a Pod> {
    let all = pods.iter();
    all.filter_map(|p| Some((p.metadata.uid.as_deref()?, *p)))
        .collect()
}

// A startup probe can fail only before its first success. Every liveness failure counts: one that
// kills the container again and again always comes soon after a start.
fn is_slow_start(pod: &Pod, e: &CoreEvent) -> bool {
    match probe_of(e) {
        Some("startup") => true,
        Some("readiness") => {
            let start = started_at(pod, e);
            let settled = start.and_then(|t| t.checked_add(NOT_READY_AFTER).ok());
            let first = e.first_timestamp.as_ref().map(|t| t.0);
            // One event counts on over a restart, and what failed before that is no start.
            first.is_none_or(|first| Some(first) >= start)
                && crate::k8s::event_time(e)
                    .zip(settled)
                    .is_some_and(|(at, settled)| at <= settled)
        }
        _ => false,
    }
}

// Of the container that the event names, else the newest one.
fn started_at(pod: &Pod, e: &CoreEvent) -> Option<Timestamp> {
    let path = e.involved_object.field_path.as_deref().unwrap_or_default();
    let name = path.split_once('{').and_then(|(_, n)| n.strip_suffix('}'));
    let status = pod.status.as_ref()?;
    let init = status.init_container_statuses.iter().flatten();
    let all = init.chain(status.container_statuses.iter().flatten());
    let of = all.filter(|cs| name.is_none_or(|n| n == cs.name));
    let running = of.filter_map(|cs| cs.state.as_ref()?.running.as_ref()?.started_at.as_ref());
    running.map(|t| t.0).max()
}

// Ready now and no container stopped since the event: a liveness failure that kills the
// container leaves a stop after it, so a pod that keeps failing never counts as recovered.
fn recovered(pod: &Pod, since: Option<Timestamp>) -> bool {
    let Some(since) = since else {
        return false;
    };
    let status = pod.status.iter();
    let statuses = status.flat_map(|s| s.container_statuses.iter().flatten());
    let mut stops = statuses.filter_map(|cs| cs.last_state.as_ref()?.terminated.as_ref());
    is_ready(pod) && !stops.any(|t| t.finished_at.as_ref().is_some_and(|f| f.0 >= since))
}

fn is_ready(pod: &Pod) -> bool {
    let conditions = pod.status.as_ref().and_then(|s| s.conditions.as_deref());
    condition_true(conditions.unwrap_or_default(), "Ready")
}

fn event_count(e: &CoreEvent) -> i32 {
    let series = e.series.as_ref().and_then(|s| s.count);
    i32::max(series.or(e.count).unwrap_or(1), 1)
}

// One finding per pod, however many probe events it has: the counts add up and the message
// is the newest event's first line.
fn event_findings(events: &[CoreEvent], ready_now: impl Fn(&CoreEvent) -> bool) -> Vec<Finding> {
    let mut by_pod: BTreeMap<(Option<&str>, &str), Vec<&CoreEvent>> = BTreeMap::new();
    for e in events {
        let o = &e.involved_object;
        if is_probe_event(e) {
            let key = (
                o.namespace.as_deref(),
                o.name.as_deref().unwrap_or_default(),
            );
            by_pod.entry(key).or_default().push(e);
        }
    }
    by_pod
        .into_iter()
        .map(|((namespace, name), mut group)| {
            group.sort_by_key(|e| crate::k8s::event_time(e));
            let times = group
                .iter()
                .fold(0i32, |sum, e| sum.saturating_add(event_count(e)));
            let message = group.last().and_then(|e| event_message(e));
            let probes = probe_names(&group);
            probe_finding(
                (namespace, name),
                &probes,
                (times, group.last().is_some_and(|e| ready_now(e))),
                message.unwrap_or_default(),
            )
        })
        .collect()
}

const PROBES: [(&str, &str); 3] = [
    ("startup", "Startup probe "),
    ("liveness", "Liveness probe "),
    ("readiness", "Readiness probe "),
];

// The message of an event without what Kubernetes puts before it once many events differ only in,
// say, a port or the name of a pod.
fn event_message(e: &CoreEvent) -> Option<&str> {
    const COMBINED: &str = "(combined from similar events): ";
    let message = e.message.as_deref()?;
    Some(message.strip_prefix(COMBINED).unwrap_or(message))
}

// The kubelet starts its message with the kind of the probe.
fn probe_of(e: &CoreEvent) -> Option<&'static str> {
    let message = event_message(e)?;
    let mut all = PROBES.iter();
    all.find(|(_, lead)| message.starts_with(lead))
        .map(|(name, _)| *name)
}

fn probe_names(events: &[&CoreEvent]) -> String {
    let failed = |name: &str| events.iter().any(|e| probe_of(e) == Some(name));
    let names = PROBES.iter().map(|(name, _)| *name);
    let names: Vec<&str> = names.filter(|name| failed(name)).collect();
    if names.is_empty() {
        return "liveness/readiness".to_owned();
    }
    names.join("/")
}

fn probe_finding(
    (namespace, name): (Option<&str>, &str),
    probes: &str,
    (times, ready_now): (i32, bool),
    message: &str,
) -> Finding {
    let first_line = message.lines().next().unwrap_or_default().trim();
    let mut why = if ready_now {
        format!("{probes} probe failed {times}x · ready now")
    } else {
        format!("{probes} probe failing ({times}x)")
    };
    let line = cut_text(first_line);
    if !line.is_empty() {
        why += &format!("; {line}");
    }
    let namespace = namespace.map(bounded);
    Finding {
        severity: Severity::Warn,
        kind: Kind::Pod,
        namespace: namespace.clone(),
        name: bounded(name),
        container: None,
        status: PROBE_FAILED.to_owned(),
        why,
        commands: vec![
            ShellCommand::from("kubectl get events")
                .join(&namespace_flag(namespace.as_deref()))
                .then(" --field-selector type=Warning"),
        ],
    }
}
// --- END FEATURE: event-rules ---

fn deletion_deadline(pod: &Pod) -> Option<Timestamp> {
    pod.metadata.deletion_timestamp.as_ref().map(|t| t.0)
}

struct Diagnosis {
    severity: Severity,
    status: String,
    why: String,
    describe: bool,
}

fn container_finding(pod: &Pod, cs: &ContainerStatus, named: bool) -> Option<Finding> {
    let exit = exit_diagnosis(pod, cs);
    let has_ended = exit.is_some();
    let d = exit
        .or_else(|| waiting_diagnosis(pod, cs))
        .or_else(|| restart_diagnosis(cs))?;
    let d = told_as_init(d, pod, cs, has_ended);
    let container = named.then(|| bounded(&cs.name));
    let logs = (!d.describe).then(|| {
        logs_command(
            &bounded(pod.metadata.name.as_deref().unwrap_or_default()),
            pod.metadata.namespace.as_deref().map(bounded).as_deref(),
            container.as_deref(),
            cs.restart_count > 0,
        )
    });
    Some(Finding {
        container,
        ..pod_finding(pod, d, logs)
    })
}

// The app waits for an init container until the pod is Initialized; a sidecar can still crash later.
fn told_as_init(d: Diagnosis, pod: &Pod, cs: &ContainerStatus, has_ended: bool) -> Diagnosis {
    let status = pod.status.as_ref();
    let all = status.and_then(|s| s.init_container_statuses.as_deref());
    let index = all.and_then(|all| all.iter().position(|c| c.name == cs.name));
    let conditions = status.and_then(|s| s.conditions.as_deref());
    let (Some(index), false) = (
        index,
        condition_true(conditions.unwrap_or_default(), "Initialized"),
    ) else {
        return d;
    };
    let total = all.map_or(0, <[_]>::len);
    let end = format!("; {BACK_OFF_NOTE}");
    let told = d.why.strip_suffix(&end).unwrap_or(&d.why);
    let name = bounded(&cs.name);
    let named = match told.strip_prefix("it ") {
        Some(rest) => Some(format!("{name} {rest}")),
        None => has_ended.then(|| format!("{name}: {told}")),
    };
    let why = named.map(|n| format!("{INIT_LEAD}{n}; the app has not started"));
    Diagnosis {
        status: init_reason(&cs.state.clone().unwrap_or_default(), index, total),
        why: why.unwrap_or(d.why),
        ..d
    }
}

fn pod_finding(pod: &Pod, d: Diagnosis, command: Option<ShellCommand>) -> Finding {
    let name = bounded(pod.metadata.name.as_deref().unwrap_or_default());
    let namespace = pod.metadata.namespace.as_deref().map(bounded);
    let command = command.unwrap_or_else(|| describe_command(&name, namespace.as_deref()));
    Finding {
        severity: d.severity,
        kind: Kind::Pod,
        commands: vec![command],
        namespace,
        name,
        container: None,
        status: cut_text(&d.status),
        why: strip_control(&d.why),
    }
}

fn unschedulable_diagnosis(status: &PodStatus) -> Option<Diagnosis> {
    let c = status.conditions.iter().flatten().find(|c| {
        c.type_ == "PodScheduled"
            && c.status == "False"
            && c.reason.as_deref() == Some(UNSCHEDULABLE)
    })?;
    let message = bounded_message(c.message.as_deref());
    Some(Diagnosis {
        severity: Severity::Warn,
        status: "Pending".to_owned(),
        why: format!("no node can accept it: {message}"),
        describe: true,
    })
}

// Why a pod failed as a whole, when Kubernetes says so.
fn failed_reason(status: &PodStatus) -> Option<&str> {
    let reason = status.reason.as_deref().filter(|r| !r.is_empty())?;
    // Both stay behind after their replacement runs; Waste tells of the evicted ones that pile up.
    let is_told = status.phase.as_deref() == Some("Failed");
    (is_told && ![EVICTED, NODE_SHUT_DOWN].contains(&reason)).then_some(reason)
}

// A pod that ended without a container to blame, most often because the node did not take it.
fn rejected_diagnosis(status: &PodStatus) -> Option<Diagnosis> {
    let reason = failed_reason(status)?;
    let message = bounded_message(status.message.as_deref());
    Some(Diagnosis {
        severity: Severity::Error,
        status: reason.to_owned(),
        why: if message.is_empty() {
            "the pod failed; Kubernetes gives no message".to_owned()
        } else {
            message
        },
        describe: true,
    })
}

fn stuck_finding(pod: &Pod) -> Finding {
    let finalizers = pod.metadata.finalizers.iter().flatten().collect::<Vec<_>>();
    let holder = match finalizers.as_slice() {
        [] => "the kubelet has not confirmed that it stopped".to_owned(),
        [one] => format!("finalizer {} holds it", cut_text(one)),
        many => format!(
            "finalizers {} hold it",
            cut_text(
                &many
                    .iter()
                    .map(|f| f.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        ),
    };
    let name = bounded(pod.metadata.name.as_deref().unwrap_or_default());
    let namespace = pod.metadata.namespace.as_deref().map(bounded);
    let flags = namespace_flag(namespace.as_deref()).then(" -o jsonpath='{.metadata.finalizers}'");
    let command = named_command("kubectl get pod", &[&name], flags);
    let d = Diagnosis {
        severity: Severity::Warn,
        status: "Terminating".to_owned(),
        why: format!("still shutting down after its grace period; {holder}"),
        describe: false,
    };
    pod_finding(pod, d, Some(command))
}

// An init container that was retried and then finished is done, not a problem.
fn exited_cleanly(cs: &ContainerStatus) -> bool {
    cs.state
        .as_ref()
        .and_then(|s| s.terminated.as_ref())
        .is_some_and(|t| t.exit_code == 0)
}

// With OnFailure a container that ends well after a retry is done. Its own policy goes before the pod's.
pub fn always_restarts(pod: &Pod, container: &str) -> bool {
    let spec = pod.spec.as_ref();
    let own = spec_container(spec, container).and_then(|c| c.restart_policy.as_deref());
    let policy = own.or_else(|| spec?.restart_policy.as_deref());
    policy.is_none_or(|p| p == "Always")
}

// The containers still running when a pod is stopped end within its grace period of each other.
fn ended_with_pod(pod: &Pod, run: &ContainerStateTerminated) -> bool {
    const DEFAULT_GRACE: i64 = 30;
    let grace = pod.spec.as_ref();
    let grace = grace.and_then(|s| s.termination_grace_period_seconds);
    let grace = SignedDuration::from_secs(grace.unwrap_or(DEFAULT_GRACE));
    let all = pod.status.iter().flat_map(|s| &s.container_statuses);
    let ends = all.flatten().filter_map(|cs| {
        let ended = cs.state.as_ref()?.terminated.as_ref()?;
        Some(ended.finished_at.as_ref()?.0)
    });
    let end = run.finished_at.as_ref().map(|t| t.0);
    end.is_some_and(|end| {
        ends.max()
            .is_none_or(|last| last.duration_since(end) <= grace)
    })
}

// The exit code of a container that was stopped does not say by whom; the pod can.
fn with_pod_message(why: String, pod: &Pod, run: &ContainerStateTerminated) -> String {
    let status = pod.status.as_ref().filter(|s| failed_reason(s).is_some());
    let message = bounded_message(status.and_then(|s| s.message.as_deref()));
    if message.is_empty() {
        return why;
    }
    let by_itself = [Some(OOM_KILLED), Some(STATUS_UNKNOWN)].contains(&run.reason.as_deref());
    match run.exit_code {
        code @ (137 | 143) if !by_itself && ended_with_pod(pod, run) => {
            format!("it was stopped (exit code {code}): {message}")
        }
        _ => format!("{why}; {message}"),
    }
}

fn exit_diagnosis(pod: &Pod, cs: &ContainerStatus) -> Option<Diagnosis> {
    let waiting = cs.state.as_ref().and_then(|s| s.waiting.as_ref());
    let looping = waiting.and_then(|w| w.reason.as_deref()) == Some(CRASH_LOOP);
    let run = if looping {
        cs.last_state.as_ref().and_then(|s| s.terminated.as_ref())
    } else {
        let t = cs.state.as_ref()?.terminated.as_ref()?;
        let is_again = cs.restart_count > 0 && always_restarts(pod, &cs.name);
        Some(Some(t).filter(|t| t.exit_code != 0 || is_again)?)
    };
    let status = if looping {
        CRASH_LOOP.to_owned()
    } else {
        run.and_then(|t| t.reason.as_deref())
            .map_or_else(|| "Terminated".to_owned(), cut_text)
    };
    let mut why = run.map_or_else(
        || "it keeps crashing".to_owned(),
        |t| run_sentence(t, memory_limit(pod.spec.as_ref(), &cs.name)),
    );
    if looping {
        why = match run {
            Some(t) if t.exit_code == 0 => format!("{why} and is started again"),
            _ => format!("{why}; {BACK_OFF_NOTE}"),
        };
    } else if let Some(run) = run {
        why = with_pod_message(why, pod, run);
    }
    Some(Diagnosis {
        severity: Severity::Error,
        status,
        why,
        describe: run.is_some_and(never_started),
    })
}

fn waiting_diagnosis(pod: &Pod, cs: &ContainerStatus) -> Option<Diagnosis> {
    let waiting = cs.state.as_ref()?.waiting.as_ref()?;
    let reason = cut_text(waiting.reason.as_deref()?);
    let reason = reason.as_str();
    let message = start_failure(waiting.message.as_deref());
    let why = if IMAGE_REASONS.contains(&reason) {
        let image = told_name(
            spec_container(pod.spec.as_ref(), &cs.name)
                .and_then(|c| c.image.as_deref())
                .unwrap_or(&cs.image),
        );
        let lead = if reason == "InvalidImageName" {
            format!("the image name {image} is not valid")
        } else {
            format!("the image {image} could not be pulled")
        };
        format!("{lead}; kubelet says: {message}")
    } else if reason == CONFIG_ERROR {
        missing_object(&message).unwrap_or_else(|| format!("its configuration is wrong: {message}"))
    } else if STARTING_REASONS.contains(&reason) {
        return None;
    } else {
        format!("it cannot start ({reason}); kubelet says: {message}")
    };
    Some(Diagnosis {
        severity: Severity::Error,
        status: reason.to_owned(),
        why,
        describe: true,
    })
}

fn restart_diagnosis(cs: &ContainerStatus) -> Option<Diagnosis> {
    let running = cs.state.as_ref()?.running.is_some();
    (running && cs.restart_count >= RESTART_WARN).then(|| Diagnosis {
        severity: Severity::Warn,
        status: "Running".to_owned(),
        why: format!("it has restarted {} times", cs.restart_count),
        describe: false,
    })
}

fn missing_object(message: &str) -> Option<String> {
    let (kind, rest) = message.split_once(' ')?;
    let name = rest.strip_prefix('"')?.strip_suffix("\" not found")?;
    let kind = match kind {
        "configmap" => "ConfigMap",
        "secret" => "Secret",
        _ => return None,
    };
    Some(format!("the {kind} {name} does not exist"))
}

// Hidden before it is cut (hide-in-message).
fn start_failure(message: Option<&str>) -> String {
    let whole = message_text(message);
    cut_text(whole.split_once(RUNTIME_LEAD).map_or(&*whole, |(_, c)| c))
}

fn run_sentence(t: &ContainerStateTerminated, limit: Option<String>) -> String {
    if never_started(t) {
        let message = start_failure(t.message.as_deref());
        return if message.is_empty() {
            "it could not be started".to_owned()
        } else {
            format!("it could not be started; kubelet says: {message}")
        };
    }
    let code = t.exit_code;
    let reason = t.reason.as_deref();
    let Some(meaning) = explain_exit(code, reason) else {
        return format!("it exited with code {code}");
    };
    let tail = match (code, reason, limit) {
        (137, Some(OOM_KILLED), Some(l)) => format!("; resources.limits.memory is {l}"),
        (137, Some(OOM_KILLED), None) => "; no resources.limits.memory is set".to_owned(),
        _ => String::new(),
    };
    format!("{meaning} (exit code {code}){tail}")
}

fn spec_container<'a>(spec: Option<&'a PodSpec>, name: &str) -> Option<&'a Container> {
    let spec = spec?;
    spec.containers
        .iter()
        .chain(spec.init_containers.iter().flatten())
        .find(|c| c.name == name)
}

fn memory_limit(spec: Option<&PodSpec>, container: &str) -> Option<String> {
    let limits = spec_container(spec, container)?
        .resources
        .as_ref()?
        .limits
        .as_ref()?;
    limits.get("memory").map(|q| cut_text(&q.0))
}

fn namespace_flag(namespace: Option<&str>) -> ShellCommand {
    ShellCommand::default().namespace(namespace)
}

fn describe_command(pod: &str, namespace: Option<&str>) -> ShellCommand {
    named_command("kubectl describe pod", &[pod], namespace_flag(namespace))
}

fn logs_command(
    pod: &str,
    namespace: Option<&str>,
    container: Option<&str>,
    previous: bool,
) -> ShellCommand {
    let mut flags = namespace_flag(namespace);
    if let Some(c) = container {
        flags = flags.then(" -c").word(c);
    }
    if previous {
        flags = flags.then(" --previous");
    }
    named_command("kubectl logs", &[pod], flags)
}
// --- END FEATURE: pod-rules ---

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_table_rows() {
        let cases: [(i32, Option<&str>, Option<&str>); 9] = [
            (0, None, Some("it ended without an error")),
            (1, Some("Error"), Some("it crashed")),
            (2, None, Some("it crashed")),
            (
                126,
                None,
                Some("the command was found but could not be run"),
            ),
            (127, None, Some("the command was not found")),
            (
                137,
                Some("OOMKilled"),
                Some("it ran out of memory and was stopped"),
            ),
            (
                137,
                Some("ContainerStatusUnknown"),
                Some("no exit status was read: Kubernetes lost track of it"),
            ),
            (
                137,
                Some("Error"),
                Some("it was killed; the code does not say by whom"),
            ),
            (143, Some("Error"), Some("it was stopped")),
        ];
        for (code, reason, want) in cases {
            assert_eq!(
                explain_exit(code, reason),
                want,
                "code {code} reason {reason:?}"
            );
        }
        assert_eq!(explain_exit(42, Some("Error")), None);
    }

    use k8s_openapi::serde_json;

    fn fixture(name: &str) -> Pod {
        let path = format!(
            "{}/tests/fixtures/pods/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn findings(pod: &Pod) -> Vec<Finding> {
        pod_findings(pod, Timestamp::UNIX_EPOCH)
    }

    fn one(name: &str) -> Finding {
        let mut f = findings(&fixture(name));
        assert_eq!(f.len(), 1, "{name}: {f:?}");
        f.remove(0)
    }

    fn ended(phase: &str, reason: &str, message: &str) -> Pod {
        serde_json::from_value(serde_json::json!({
            "metadata": {"name": "greedy", "namespace": "lab"},
            "status": {"phase": phase, "reason": reason, "message": message}}))
        .unwrap()
    }

    #[test]
    fn a_pod_the_node_rejected_is_an_error_with_the_message_of_the_server() {
        let message = "Pod was rejected: Node didn't have enough resource: cpu, requested: 1000000, used: 950, capacity: 16000";
        let found = findings(&crate::k8s::slim(&ended("Failed", "OutOfcpu", message)));
        assert_eq!(found.len(), 1, "{found:?}");
        let f = &found[0];
        assert_eq!(
            (f.severity, f.kind, f.status.as_str(), f.why.as_str()),
            (Severity::Error, Kind::Pod, "OutOfcpu", message)
        );
        assert_eq!(f.commands, ["kubectl describe pod greedy -n lab"]);
        let silent = findings(&ended("Failed", "NodeAffinity", ""));
        assert_eq!(silent[0].why, "the pod failed; Kubernetes gives no message");
    }

    #[test]
    fn a_pod_moved_off_its_node_and_one_that_did_not_fail_get_no_row_from_their_reason() {
        for (phase, reason) in [
            ("Failed", "Evicted"),
            ("Failed", "Terminated"),
            ("Failed", ""),
            ("Running", "OutOfcpu"),
            ("Succeeded", "OutOfcpu"),
        ] {
            let found = findings(&ended(phase, reason, "m"));
            assert!(found.is_empty(), "{phase} {reason}: {found:?}");
        }
    }

    #[test]
    fn a_container_that_failed_says_more_than_the_reason_of_its_pod() {
        let mut pod = fixture("crash");
        let status = pod.status.as_mut().unwrap();
        status.phase = Some("Failed".into());
        status.reason = Some("DeadlineExceeded".into());
        let found = findings(&pod);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].why, "it crashed (exit code 1)");
    }

    #[test]
    fn a_pod_stopped_at_its_deadline_says_who_stopped_its_container() {
        let why = |reason: &str, code: i32, of_run: &str| {
            let mut v = serde_json::to_value(fixture("killed")).unwrap();
            v["status"]["phase"] = "Failed".into();
            v["status"]["reason"] = reason.into();
            v["status"]["message"] =
                "Pod was active on the node longer than the specified deadline".into();
            let run = serde_json::json!({"exitCode": code, "reason": of_run,
                "finishedAt": "2026-12-31T12:45:27Z"});
            v["status"]["containerStatuses"][0]["state"] = serde_json::json!({"terminated": run});
            findings(&serde_json::from_value(v).unwrap()).remove(0).why
        };
        const LATE: &str = "Pod was active on the node longer than the specified deadline";
        for code in [137, 143] {
            assert_eq!(
                why("DeadlineExceeded", code, "Error"),
                format!("it was stopped (exit code {code}): {LATE}")
            );
        }
        // What the container did by itself comes first.
        assert_eq!(
            why("DeadlineExceeded", 1, "Error"),
            format!("it crashed (exit code 1); {LATE}")
        );
        let oom = why("DeadlineExceeded", 137, "OOMKilled");
        assert!(oom.starts_with("it ran out of memory"), "{oom}");
        let evicted = why("Evicted", 143, "Error");
        assert_eq!(evicted, "it was stopped (exit code 143)");
    }

    #[test]
    fn a_container_killed_long_before_the_deadline_was_not_stopped_by_it() {
        let whys = |grace: Option<i64>, early: Option<&str>| -> Vec<String> {
            let mut v = serde_json::to_value(fixture("killed")).unwrap();
            v["spec"]["terminationGracePeriodSeconds"] = serde_json::json!(grace);
            v["status"]["phase"] = "Failed".into();
            v["status"]["reason"] = "DeadlineExceeded".into();
            v["status"]["message"] = "too late".into();
            let status = |name: &str, end: Option<&str>| {
                serde_json::json!({"name": name, "image": "", "imageID": "", "ready": false,
                    "restartCount": 0, "state": {"terminated":
                        {"exitCode": 137, "reason": "Error", "finishedAt": end}}})
            };
            v["status"]["containerStatuses"] = serde_json::json!([
                status("a", early),
                status("b", Some("2026-12-31T12:45:27Z"))
            ]);
            let found = findings(&serde_json::from_value(v).unwrap());
            found.into_iter().map(|f| f.why).collect()
        };
        let by_deadline = "it was stopped (exit code 137): too late";
        let unknown = "it was killed; the code does not say by whom (exit code 137); too late";
        let early = Some("2026-12-31T12:44:50Z");
        assert_eq!(whys(None, early), [unknown, by_deadline]);
        assert_eq!(whys(Some(60), early), [by_deadline, by_deadline]);
        assert_eq!(whys(None, None), [unknown, by_deadline]);
    }

    #[test]
    fn crash_names_the_exit_and_the_logs_command() {
        let f = one("crash");
        assert_eq!(f.severity, Severity::Error);
        assert_eq!(f.kind, Kind::Pod);
        assert_eq!(f.namespace.as_deref(), Some("lab"));
        assert_eq!(
            (f.name.as_str(), f.container, f.status.as_str()),
            ("crash", None, "Error")
        );
        assert_eq!(f.why, "it crashed (exit code 1)");
        assert_eq!(f.commands, ["kubectl logs crash -n lab --previous"]);
    }

    #[test]
    fn clean_exit_stopped_and_killed_each_get_their_sentence() {
        assert_eq!(
            one("clean-exit").why,
            "it ended without an error (exit code 0)"
        );
        assert_eq!(one("stopped").why, "it was stopped (exit code 143)");
        assert_eq!(
            one("killed").why,
            "it was killed; the code does not say by whom (exit code 137)"
        );
    }

    #[test]
    fn oom_names_the_memory_limit() {
        let f = one("oom");
        assert_eq!(f.status, "OOMKilled");
        assert_eq!(
            f.why,
            "it ran out of memory and was stopped (exit code 137); resources.limits.memory is 32Mi"
        );
    }

    #[test]
    fn oom_without_a_limit_says_so() {
        let mut v = serde_json::to_value(fixture("oom")).unwrap();
        v["spec"]["containers"][0]["resources"] = serde_json::json!({});
        let f = findings(&serde_json::from_value(v).unwrap()).remove(0);
        assert!(
            f.why.ends_with("no resources.limits.memory is set"),
            "{}",
            f.why
        );
    }

    #[test]
    fn status_unknown_says_no_status_was_read() {
        let f = one("hand-status-unknown");
        assert_eq!(f.status, "ContainerStatusUnknown");
        assert!(f.why.starts_with("no exit status was read"), "{}", f.why);
    }

    #[test]
    fn an_unlisted_exit_code_gets_no_meaning() {
        let mut v = serde_json::to_value(fixture("crash")).unwrap();
        v["status"]["containerStatuses"][0]["state"]["terminated"]["exitCode"] = 42.into();
        let f = findings(&serde_json::from_value(v).unwrap()).remove(0);
        assert_eq!(f.why, "it exited with code 42");
    }

    #[test]
    fn crash_loop_back_off_adds_the_wait_sentence_and_uses_the_last_run() {
        let mut v = serde_json::to_value(fixture("crash")).unwrap();
        let cs = &mut v["status"]["containerStatuses"][0];
        cs["state"] = serde_json::json!({"waiting": {"reason": "CrashLoopBackOff"}});
        let f = findings(&serde_json::from_value(v).unwrap()).remove(0);
        assert_eq!(f.status, "CrashLoopBackOff");
        assert_eq!(
            f.why,
            "it crashed (exit code 1); Kubernetes waits longer before each restart"
        );
    }

    // The status as `kind-k8rs` (v1.37.0, containerd) gives it for `command: ["/nope"]`.
    #[test]
    fn a_container_that_could_not_be_started_is_not_told_as_one_that_ended() {
        let finding = |looping: bool, reason: &str, message: &str| {
            let mut v = serde_json::to_value(fixture("crash")).unwrap();
            let run = serde_json::json!({"terminated": {
                "exitCode": 128, "reason": reason, "message": message,
                "startedAt": "1970-01-01T00:00:00Z", "finishedAt": "2026-12-31T12:02:03Z"}});
            let cs = &mut v["status"]["containerStatuses"][0];
            if looping {
                cs["state"] = serde_json::json!({"waiting": {"reason": "CrashLoopBackOff"}});
                cs["lastState"] = run;
            } else {
                cs["state"] = run;
            }
            findings(&serde_json::from_value(v).unwrap()).remove(0)
        };
        let message = "failed to create containerd task: failed to create shim task: OCI runtime create failed: runc create failed: unable to start container process: error during container init: exec: \"/nope\": stat /nope: no such file or directory";
        let told = "it could not be started; kubelet says: error during container init: \
                    exec: \"…\": stat …: no such file or directory";
        let f = finding(true, "StartError", message);
        assert_eq!(f.status, "CrashLoopBackOff");
        assert_eq!(
            f.why,
            format!("{told}; Kubernetes waits longer before each restart")
        );
        assert_eq!(f.commands, ["kubectl describe pod crash -n lab"]);
        let f = finding(false, "StartError", message);
        assert_eq!((f.status.as_str(), f.why.as_str()), ("StartError", told));
        assert_eq!(f.commands, ["kubectl describe pod crash -n lab"]);
        let f = finding(
            false,
            "StartError",
            "failed to create containerd task: no space left",
        );
        assert!(
            f.why
                .ends_with("says: failed to create containerd task: no space left")
        );
        let f = finding(false, "ContainerCannotRun", "");
        assert_eq!(f.why, "it could not be started");
        let f = finding(
            false,
            "StartError",
            &format!("\u{1b}[2J{}", "x".repeat(5000)),
        );
        assert!(!f.why.chars().any(char::is_control));
        assert!(f.why.chars().count() < 500, "{}", f.why.chars().count());
    }

    #[test]
    fn a_clean_exit_in_crash_loop_back_off_is_started_again_and_not_a_crash() {
        let mut v = serde_json::to_value(fixture("crash")).unwrap();
        let cs = &mut v["status"]["containerStatuses"][0];
        cs["state"] = serde_json::json!({"waiting": {"reason": "CrashLoopBackOff"}});
        cs["lastState"] = serde_json::json!({"terminated": {"exitCode": 0, "reason": "Completed"}});
        let f = findings(&serde_json::from_value(v).unwrap()).remove(0);
        assert_eq!(f.status, "CrashLoopBackOff");
        assert_eq!(
            f.why,
            "it ended without an error (exit code 0) and is started again"
        );
    }

    #[test]
    fn init_container_is_named_and_the_waiting_app_container_is_not_reported() {
        let f = one("init-crash");
        assert_eq!(f.container.as_deref(), Some("init"));
        assert_eq!(
            f.why,
            "init container init crashed (exit code 1); the app has not started"
        );
        assert_eq!(
            f.commands,
            ["kubectl logs init-crash -n lab -c init --previous"]
        );
    }

    #[test]
    fn a_finding_of_an_init_container_has_the_status_of_kubectl_and_says_the_app_waits() {
        let of = |initialized: &str, restarts: i32, state: serde_json::Value| {
            let mut v = serde_json::to_value(fixture("init-crash")).unwrap();
            for c in v["status"]["conditions"].as_array_mut().unwrap() {
                if c["type"] == "Initialized" {
                    c["status"] = serde_json::json!(initialized);
                }
            }
            let ended = serde_json::json!({"terminated": {"exitCode": 1, "reason": "Error"}});
            let init = &mut v["status"]["initContainerStatuses"][0];
            init["restartCount"] = serde_json::json!(restarts);
            init["lastState"] = ended;
            init["state"] = state;
            let f = findings(&serde_json::from_value(v).unwrap()).remove(0);
            (f.status, f.why)
        };
        let waiting = |reason: &str, message: &str| serde_json::json!({"waiting": {"reason": reason, "message": message}});
        let crashed = "init container init crashed (exit code 1); the app has not started";
        for (state, status, why) in [
            (waiting(CRASH_LOOP, ""), "Init:CrashLoopBackOff", crashed),
            (
                serde_json::json!({"terminated": {"exitCode": 1}}),
                "Init:ExitCode:1",
                crashed,
            ),
            (
                serde_json::json!({"terminated": {"exitCode": 127, "reason": "Error"}}),
                "Init:Error",
                "init container init: the command was not found (exit code 127); the app has not started",
            ),
            (
                serde_json::json!({"running": {}}),
                "Init:0/1",
                "init container init has restarted 6 times; the app has not started",
            ),
            (
                waiting(CONFIG_ERROR, "configmap \"c\" not found"),
                "Init:CreateContainerConfigError",
                "the ConfigMap c does not exist",
            ),
        ] {
            assert_eq!(of("False", 6, state), (status.into(), why.into()));
        }
        // A sidecar that crashes after the app started keeps nothing waiting.
        assert_eq!(
            of("True", 6, waiting(CRASH_LOOP, "")),
            (
                CRASH_LOOP.into(),
                format!("it crashed (exit code 1); {BACK_OFF_NOTE}")
            )
        );
    }

    #[test]
    fn an_init_container_that_was_retried_and_finished_is_not_a_problem() {
        let mut v = serde_json::to_value(fixture("web")).unwrap();
        v["status"]["initContainerStatuses"] = serde_json::json!([{
            "name": "wait-for-db", "image": "busybox", "imageID": "", "ready": true,
            "restartCount": 2,
            "state": {"terminated": {"exitCode": 0, "reason": "Completed"}}}]);
        assert!(findings(&serde_json::from_value(v).unwrap()).is_empty());
    }

    #[test]
    fn a_waiting_reason_and_an_image_from_the_api_are_clean_and_bounded() {
        let long = format!("\x1b[2J{}", "X".repeat(5000));
        let waiting = |reason: &str, image: &str| {
            let mut v = serde_json::to_value(fixture("web")).unwrap();
            v["spec"]["containers"][0]["image"] = serde_json::json!(image);
            v["status"]["containerStatuses"][0]["state"] =
                serde_json::json!({"waiting": {"reason": reason, "message": "boom"}});
            findings(&serde_json::from_value(v).unwrap()).remove(0)
        };
        let max = bounded(&long).chars().count();
        for f in [waiting(&long, "web:1"), waiting("ErrImagePull", &long)] {
            assert!(!f.status.chars().chain(f.why.chars()).any(char::is_control));
            assert!(f.status.chars().count() <= max);
            assert!(f.why.chars().count() <= 2 * max + 100);
        }
    }

    #[test]
    fn a_terminated_reason_and_a_memory_limit_from_the_api_are_clean_and_bounded() {
        let long = format!("\x1b[2J{}", "X".repeat(5000));
        let max = bounded(&long).chars().count();
        let finding = |mutate: &dyn Fn(&mut serde_json::Value)| {
            let mut v = serde_json::to_value(fixture("killed")).unwrap();
            mutate(&mut v);
            findings(&serde_json::from_value(v).unwrap()).remove(0)
        };
        let running = finding(&|v| {
            v["status"]["containerStatuses"][0]["state"]["terminated"]["reason"] =
                serde_json::json!(long)
        });
        let looping = finding(&|v| {
            v["status"]["containerStatuses"][0]["state"] =
                serde_json::json!({"waiting": {"reason": "CrashLoopBackOff"}});
            v["status"]["containerStatuses"][0]["lastState"]["terminated"]["reason"] =
                serde_json::json!(long);
        });
        let oom = finding(&|v| {
            v["status"]["containerStatuses"][0]["state"]["terminated"]["reason"] =
                serde_json::json!("OOMKilled");
            v["spec"]["containers"][0]["resources"] =
                serde_json::json!({"limits": {"memory": long}});
        });
        for f in [running, looping, oom] {
            assert!(!f.status.chars().chain(f.why.chars()).any(char::is_control));
            assert!(f.status.chars().count() <= max);
            assert!(f.why.chars().count() <= 2 * max + 100);
        }
    }

    #[test]
    fn an_unlisted_waiting_reason_is_an_error_but_starting_up_is_not() {
        let waiting = |reason: &str| {
            let mut v = serde_json::to_value(fixture("web")).unwrap();
            v["status"]["containerStatuses"][0]["state"] =
                serde_json::json!({"waiting": {"reason": reason, "message": "boom"}});
            findings(&serde_json::from_value(v).unwrap())
        };
        let f = waiting("CreateContainerError").remove(0);
        assert_eq!(f.severity, Severity::Error);
        assert_eq!(f.status, "CreateContainerError");
        assert_eq!(
            f.why,
            "it cannot start (CreateContainerError); kubelet says: boom"
        );
        assert!(waiting("ContainerCreating").is_empty());
        assert!(waiting("PodInitializing").is_empty());
    }

    // Between two waits the kubelet says it this way.
    #[test]
    fn a_container_that_is_tried_again_and_does_not_start_names_the_cause_first() {
        let mut v = serde_json::to_value(fixture("web")).unwrap();
        v["status"]["containerStatuses"][0]["state"] = serde_json::json!({"waiting": {
            "reason": "RunContainerError", "message": "failed to create containerd task: \
             failed to create shim task: OCI runtime create failed: runc create failed: \
             unable to start container process: error during container init: \
             exec: \"/nope\": stat /nope: no such file or directory"}});
        let f = findings(&serde_json::from_value(v).unwrap()).remove(0);
        assert_eq!(
            f.why,
            "it cannot start (RunContainerError); kubelet says: error during container init: \
             exec: \"…\": stat …: no such file or directory"
        );
    }

    #[test]
    fn healthy_and_completed_pods_give_nothing() {
        assert!(findings(&fixture("web")).is_empty());
        assert!(findings(&fixture("migrate")).is_empty());
    }

    #[test]
    fn image_family_gives_one_finding_with_the_kubelet_message() {
        let f = one("bad-image");
        assert_eq!(f.severity, Severity::Error);
        assert_eq!(f.status, "ImagePullBackOff");
        assert!(
            f.why
                .starts_with("the image busybox:doesnotexist could not be pulled; kubelet says: "),
            "{}",
            f.why
        );
        assert_eq!(f.commands, ["kubectl describe pod bad-image -n lab"]);
        let f = one("bad-name");
        assert_eq!(f.status, "InvalidImageName");
        assert!(
            f.why
                .starts_with("the image name NGINX:::latest is not valid")
        );
    }

    #[test]
    fn missing_config_names_the_object() {
        let f = one("bad-config");
        assert_eq!(f.status, "CreateContainerConfigError");
        assert_eq!(f.why, "the ConfigMap no-such-config does not exist");
        assert_eq!(
            missing_object("secret \"s\" not found").unwrap(),
            "the Secret s does not exist"
        );
        assert_eq!(missing_object("couldn't find key k"), None);
    }

    #[test]
    fn many_restarts_warn_only_while_running() {
        let f = one("hand-restarts");
        assert_eq!(f.severity, Severity::Warn);
        assert_eq!(f.why, "it has restarted 12 times");
        assert_eq!(
            f.commands,
            ["kubectl logs web-55ff88695f-6v7jr -n lab --previous"]
        );
        let mut v = serde_json::to_value(fixture("hand-restarts")).unwrap();
        v["status"]["containerStatuses"][0]["restartCount"] = (RESTART_WARN - 1).into();
        assert!(findings(&serde_json::from_value(v).unwrap()).is_empty());
    }

    #[test]
    fn a_huge_kubelet_message_is_cut() {
        let mut v = serde_json::to_value(fixture("bad-image")).unwrap();
        v["status"]["containerStatuses"][0]["state"]["waiting"]["message"] =
            "x".repeat(5000).into();
        let f = findings(&serde_json::from_value(v).unwrap()).remove(0);
        assert!(f.why.chars().count() < 500, "{}", f.why.chars().count());
    }

    #[test]
    fn api_text_loses_its_control_characters() {
        let mut v = serde_json::to_value(fixture("crash")).unwrap();
        v["status"]["containerStatuses"][0]["state"]["terminated"]["reason"] =
            "Er\u{1b}[31mror".into();
        let f = findings(&serde_json::from_value(v).unwrap()).remove(0);
        assert_eq!(f.status, "Er[31mror");
    }

    fn at(ts: &str) -> Timestamp {
        ts.parse().unwrap()
    }

    #[test]
    fn unschedulable_pod_carries_the_schedulers_message() {
        let f = one("worker");
        assert_eq!(f.severity, Severity::Warn);
        assert_eq!(f.status, "Pending");
        assert!(f.why.starts_with("no node can accept it: "), "{}", f.why);
        assert!(f.why.contains("Insufficient cpu"), "{}", f.why);
        assert_eq!(f.commands, ["kubectl describe pod worker -n shop"]);
    }

    #[test]
    fn stuck_fires_only_after_its_deadline_and_names_the_finalizer() {
        let pod = fixture("stuck");
        let deadline = at("2026-12-14T19:27:25Z");
        assert!(pod_findings(&pod, at("2026-12-14T19:27:24Z")).is_empty());
        let f = pod_findings(&pod, deadline).remove(0);
        assert_eq!(
            (f.status.as_str(), f.severity),
            ("Terminating", Severity::Warn)
        );
        assert_eq!(
            f.why,
            "still shutting down after its grace period; finalizer k8rs.test/hold holds it"
        );
        assert_eq!(
            f.commands,
            ["kubectl get pod stuck -n lab -o jsonpath='{.metadata.finalizers}'"]
        );
    }

    #[test]
    fn stuck_without_finalizers_blames_the_kubelet() {
        let mut v = serde_json::to_value(fixture("stuck")).unwrap();
        v["metadata"]["finalizers"] = serde_json::json!([]);
        let pod: Pod = serde_json::from_value(v).unwrap();
        let f = pod_findings(&pod, at("2027-01-01T00:00:00Z")).remove(0);
        assert!(
            f.why
                .ends_with("the kubelet has not confirmed that it stopped")
        );
    }

    #[test]
    fn deadline_is_known_only_until_it_passes() {
        let pod = fixture("stuck");
        let deadline = at("2026-12-14T19:27:25Z");
        assert_eq!(
            pod_deadline(&pod, at("2026-12-14T19:27:24Z")),
            Some(deadline)
        );
        assert_eq!(pod_deadline(&pod, deadline), None);
        assert_eq!(pod_deadline(&fixture("web"), Timestamp::UNIX_EPOCH), None);
    }

    #[test]
    fn an_unready_pod_wakes_the_screen_when_it_is_no_longer_new() {
        let mut pod = fixture("web");
        let status = pod.status.as_mut().unwrap();
        status.start_time =
            serde_json::from_value(serde_json::json!("2026-12-31T11:59:00Z")).unwrap();
        let now = at("2026-12-31T12:00:00Z");
        assert_eq!(pod_deadline(&pod, now), None, "it is ready");
        let status = pod.status.as_mut().unwrap();
        for c in status.conditions.as_mut().unwrap() {
            c.status = "False".into();
        }
        let until = at("2026-12-31T12:04:00Z");
        assert_eq!(pod_deadline(&pod, now), Some(until));
        assert_eq!(pod_deadline(&pod, until), None);
        assert_eq!(pod_deadline(&crate::k8s::slim(&pod), now), Some(until));
    }

    #[test]
    fn problems_sort_errors_first_and_wake_at_the_earliest_deadline() {
        let names = ["worker", "stuck", "oom", "crash", "web"];
        let pods: Vec<Pod> = names.iter().map(|n| fixture(n)).collect();
        let before = at("2026-12-14T19:27:24Z");
        let p = problems(
            &Sources {
                pods: &pods,
                ..Default::default()
            },
            before,
        );
        let order: Vec<&str> = p.findings.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(order, ["crash", "oom", "worker"]);
        assert_eq!(p.next_wake, Some(at("2026-12-14T19:27:25Z")));
        let after = problems(
            &Sources {
                pods: &pods,
                ..Default::default()
            },
            at("2026-12-14T19:27:25Z"),
        );
        let order: Vec<&str> = after.findings.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(order, ["crash", "oom", "stuck", "worker"]);
        assert_eq!(after.next_wake, None);
        assert_eq!(problems(&Sources::default(), before), Problems::default());
    }

    fn node(name: &str) -> Node {
        let path = format!(
            "{}/tests/fixtures/nodes/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    // Hand-built from ready.json: one condition set to the given status.
    fn with_condition(kind: &str, status: &str) -> Node {
        let mut v = serde_json::to_value(node("ready")).unwrap();
        for c in v["status"]["conditions"].as_array_mut().unwrap() {
            if c["type"] == kind {
                c["status"] = status.into();
            }
        }
        serde_json::from_value(v).unwrap()
    }

    // Ready turned Unknown at this moment in not-ready.json.
    const WENT_UNKNOWN: &str = "2026-12-14T20:23:11Z";

    #[test]
    fn a_ready_node_has_no_finding_and_no_deadline() {
        let n = node("ready");
        assert!(node_findings(&n, at("2027-01-01T00:00:00Z")).is_empty());
        assert_eq!(node_deadline(&n, Timestamp::UNIX_EPOCH), None);
    }

    #[test]
    fn not_ready_is_an_error_only_after_five_minutes() {
        let n = node("not-ready");
        assert!(node_findings(&n, at("2026-12-14T20:27:11Z")).is_empty());
        let f = node_findings(&n, at("2026-12-14T20:29:11Z")).remove(0);
        assert_eq!(
            (f.severity, f.kind, f.status.as_str()),
            (Severity::Error, Kind::Node, "NotReady")
        );
        assert_eq!((f.namespace, f.name.as_str()), (None, "k8rs-control-plane"));
        assert_eq!(
            f.why,
            "the kubelet has not reported it ready for over 5 minutes; Kubelet stopped posting node status."
        );
        assert_eq!(f.commands, ["kubectl describe node k8rs-control-plane"]);
    }

    #[test]
    fn node_deadline_is_the_transition_plus_five_minutes_until_it_passes() {
        let n = node("not-ready");
        let due = at("2026-12-14T20:28:11Z");
        assert_eq!(node_deadline(&n, at(WENT_UNKNOWN)), Some(due));
        assert_eq!(node_deadline(&n, due), None);
        assert_eq!(node_findings(&n, due).len(), 1);
    }

    #[test]
    fn each_pressure_is_a_warning() {
        let cases = [
            ("MemoryPressure", "low on memory"),
            ("DiskPressure", "low on disk space"),
            ("PIDPressure", "low on process IDs"),
        ];
        for (kind, words) in cases {
            let f = node_findings(&with_condition(kind, "True"), Timestamp::UNIX_EPOCH).remove(0);
            assert_eq!((f.severity, f.status.as_str()), (Severity::Warn, kind));
            assert_eq!(f.why, format!("{words}; evictions are coming"));
        }
        let off = with_condition("DiskPressure", "False");
        assert!(node_findings(&off, Timestamp::UNIX_EPOCH).is_empty());
    }

    #[test]
    fn the_nearest_wake_can_come_from_a_node() {
        let pods = [fixture("stuck")];
        let nodes = [node("not-ready")];
        let early = at("2026-12-14T19:27:00Z");
        assert_eq!(
            problems(
                &Sources {
                    pods: &pods,
                    nodes: &nodes,
                    ..Default::default()
                },
                early
            )
            .next_wake,
            Some(at("2026-12-14T19:27:25Z"))
        );
        let p = problems(
            &Sources {
                pods: &pods,
                nodes: &nodes,
                ..Default::default()
            },
            at("2026-12-14T20:00:00Z"),
        );
        assert_eq!(p.next_wake, Some(at("2026-12-14T20:28:11Z")));
        let late = problems(
            &Sources {
                pods: &pods,
                nodes: &nodes,
                ..Default::default()
            },
            at("2026-12-14T20:30:00Z"),
        );
        let names: Vec<&str> = late.findings.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["k8rs-control-plane", "stuck"]);
        assert_eq!(late.next_wake, None);
    }

    #[test]
    fn node_text_from_the_api_is_stripped_and_cut() {
        let mut v = serde_json::to_value(node("not-ready")).unwrap();
        v["metadata"]["name"] = "n\u{1b}[2J\nx".into();
        let long = format!("a\u{1b}[2J\nb{}", "z".repeat(1000));
        for c in v["status"]["conditions"].as_array_mut().unwrap() {
            c["message"] = long.clone().into();
        }
        let n: Node = serde_json::from_value(v).unwrap();
        let f = node_findings(&n, at("2027-01-01T00:00:00Z")).remove(0);
        let text = format!("{} {} {:?}", f.name, f.why, f.commands);
        assert!(!text.contains(|c: char| c.is_control()), "{text:?}");
        assert!(f.why.chars().count() < 500);
    }

    fn events(name: &str) -> Vec<CoreEvent> {
        let path = format!(
            "{}/tests/fixtures/events/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let list: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        serde_json::from_value(list["items"].clone()).unwrap()
    }

    #[test]
    fn probe_events_of_one_pod_become_one_warning_with_the_summed_count() {
        let f = event_findings(&events("unhealthy"));
        assert_eq!(f.len(), 1, "{f:?}");
        let f = &f[0];
        assert_eq!(
            (f.severity, f.kind, f.status.as_str()),
            (Severity::Warn, Kind::Pod, "Unhealthy")
        );
        assert_eq!(
            (f.namespace.as_deref(), f.name.as_str()),
            (Some("lab"), "unhealthy")
        );
        assert_eq!(
            f.why,
            "liveness probe failing (13x); Liveness probe failed: dial tcp 10.244.0.121:9: connect: connection refused"
        );
        assert_eq!(
            f.commands,
            ["kubectl get events -n lab --field-selector type=Warning"]
        );
    }

    fn event_findings(events: &[CoreEvent]) -> Vec<Finding> {
        super::event_findings(events, |_| false)
    }

    fn probe_event(extra: serde_json::Value) -> CoreEvent {
        let mut v = serde_json::json!({
            "metadata": {"name": "e"}, "type": "Warning", "reason": "Unhealthy",
            "involvedObject": {"kind": "Pod", "name": "p", "namespace": "n"},
            "message": "first\nsecond",
        });
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn count_comes_from_the_series_then_the_count_then_one_and_only_the_first_line_shows() {
        let series = probe_event(serde_json::json!({"count": 2, "series": {"count": 7}}));
        let plain = probe_event(serde_json::json!({"count": 2}));
        let bare = probe_event(serde_json::json!({}));
        assert_eq!(event_count(&series), 7);
        assert_eq!(event_count(&plain), 2);
        assert_eq!(event_count(&bare), 1);
        let f = event_findings(&[bare]).remove(0);
        assert_eq!(f.why, "liveness/readiness probe failing (1x); first");
    }

    #[test]
    fn a_failing_probe_is_called_by_its_name() {
        let why = |messages: &[&str]| {
            let event = |m: &&str| probe_event(serde_json::json!({"message": m, "count": 2}));
            let all: Vec<CoreEvent> = messages.iter().map(event).collect();
            event_findings(&all).remove(0).why
        };
        let startup = "Startup probe failed: dial tcp 10.244.0.9:9: connect: connection refused";
        assert_eq!(
            why(&[startup]),
            format!("startup probe failing (2x); {startup}")
        );
        let unknown = "Readiness probe errored and resulted in unknown state: rpc error";
        assert_eq!(
            why(&[unknown]),
            format!("readiness probe failing (2x); {unknown}")
        );
        // The count is that of both.
        let both = why(&["Readiness probe failed: a", "Liveness probe failed: b"]);
        assert!(
            both.starts_with("liveness/readiness probe failing (4x); "),
            "{both}"
        );
        let both = why(&["Liveness probe failed: b", "Startup probe failed: a"]);
        assert!(
            both.starts_with("startup/liveness probe failing (4x); "),
            "{both}"
        );
        let many = why(&["(combined from similar events): Startup probe failed: a"]);
        assert_eq!(many, "startup probe failing (2x); Startup probe failed: a");
        // Not the kubelet's words.
        let other = why(&["Startupprobe"]);
        assert_eq!(other, "liveness/readiness probe failing (2x); Startupprobe");
    }

    #[test]
    fn a_probe_failure_hides_the_query_of_its_address() {
        let e = probe_event(serde_json::json!({
            "message": "Readiness probe failed: Get \"http://a/health?token=dummy\": eof"
        }));
        let f = event_findings(&[crate::k8s::slim_event(&e)]).remove(0);
        assert!(
            f.why.ends_with("Get \"http://a/health?…\": eof"),
            "{}",
            f.why
        );
    }

    #[test]
    fn huge_counts_add_up_without_overflow() {
        let big = probe_event(serde_json::json!({"count": i32::MAX}));
        let f = event_findings(&[big.clone(), big]).remove(0);
        assert!(f.why.contains(&format!("({}x)", i32::MAX)), "{}", f.why);
    }

    #[test]
    fn other_reasons_and_other_kinds_are_not_probe_failures() {
        let back_off = probe_event(serde_json::json!({"reason": "BackOff"}));
        let on_node = probe_event(serde_json::json!({
            "involvedObject": {"kind": "Node", "name": "n"}
        }));
        assert!(event_findings(&[back_off, on_node]).is_empty());
    }

    #[test]
    fn event_text_is_stripped_and_cut() {
        let e = probe_event(serde_json::json!({
            "message": format!("a\u{1b}[2Jb{}", "z".repeat(1000)),
            "involvedObject": {"kind": "Pod", "name": "p\u{1b}[2J", "namespace": "n"},
        }));
        let f = event_findings(&[e]).remove(0);
        let text = format!("{} {}", f.name, f.why);
        assert!(!text.contains(|c: char| c.is_control()), "{text:?}");
        assert!(f.why.chars().count() < 500);
    }

    #[test]
    fn names_from_the_api_are_clean_and_bounded_in_every_finding_field() {
        let long = format!("\x1b[2J{}", "X".repeat(5000));
        let max = bounded(&long).chars().count();
        let check = |f: &Finding| {
            let fields = [Some(&f.name), f.namespace.as_ref(), f.container.as_ref()];
            for s in fields.into_iter().flatten() {
                assert!(s.chars().count() <= max, "{s:.20}");
            }
            let commands = f.commands.iter().map(AsRef::<str>::as_ref);
            let names = [Some(&f.name), f.namespace.as_ref(), f.container.as_ref()];
            for s in commands.chain(names.into_iter().flatten().map(String::as_str)) {
                assert!(!s.chars().any(char::is_control), "{s:.20}");
            }
        };
        let pod = |fixture_name: &str, path: &[&str], now: &str| {
            let mut v = serde_json::to_value(fixture(fixture_name)).unwrap();
            let (last, init) = path.split_last().unwrap();
            let target = init.iter().fold(&mut v, |v, k| match k.parse::<usize>() {
                Ok(i) => &mut v[i],
                Err(_) => &mut v[*k],
            });
            target[*last] = serde_json::json!(long);
            pod_findings(&serde_json::from_value(v).unwrap(), at(now))
        };
        let now = "2027-01-01T00:00:00Z";
        let cases = [
            (
                "init-crash",
                vec!["status", "initContainerStatuses", "0", "name"],
            ),
            ("init-crash", vec!["metadata", "name"]),
            ("init-crash", vec!["metadata", "namespace"]),
            ("stuck", vec!["metadata", "name"]),
            ("stuck", vec!["metadata", "namespace"]),
        ];
        for (name, path) in cases {
            let found = pod(name, &path, now);
            assert!(!found.is_empty(), "{path:?}");
            found.iter().for_each(check);
        }
        let mut n = serde_json::to_value(node("not-ready")).unwrap();
        n["metadata"]["name"] = serde_json::json!(long);
        let n: Node = serde_json::from_value(n).unwrap();
        node_findings(&n, at(now)).iter().for_each(check);
        let e = probe_event(serde_json::json!({
            "involvedObject": {"kind": "Pod", "name": long, "namespace": long},
        }));
        event_findings(&[e]).iter().for_each(check);
    }

    #[test]
    fn a_probe_failure_ends_when_the_pod_is_ready_and_nothing_stopped_after_it() {
        let mut pod = fixture("web");
        let uid = pod.metadata.uid.clone().unwrap();
        let at = "2026-12-14T10:00:00Z";
        let event = probe_event(serde_json::json!({
            "lastTimestamp": at,
            "involvedObject": {"kind": "Pod", "name": "web", "namespace": "lab", "uid": uid}
        }));
        let shown = |pod: &Pod| {
            problems(
                &Sources {
                    pods: std::slice::from_ref(pod),
                    events: std::slice::from_ref(&event),
                    ..Default::default()
                },
                Timestamp::UNIX_EPOCH,
            )
            .findings
            .len()
        };
        assert_eq!(shown(&pod), 0, "ready, never stopped");
        let stopped = |finished: &str| {
            let mut v = serde_json::to_value(&pod).unwrap();
            v["status"]["containerStatuses"][0]["lastState"] =
                serde_json::json!({"terminated": {"exitCode": 137, "finishedAt": finished}});
            serde_json::from_value::<Pod>(v).unwrap()
        };
        assert_eq!(
            shown(&stopped("2026-12-14T10:00:30Z")),
            1,
            "stopped after it"
        );
        assert_eq!(
            shown(&stopped("2026-12-14T09:00:00Z")),
            0,
            "stopped before it"
        );
        pod.status.as_mut().unwrap().conditions = None;
        assert_eq!(shown(&pod), 1, "not ready");
    }

    #[test]
    fn problems_show_probe_failures_only_for_pods_that_still_exist() {
        let pod = fixture("web");
        let uid = pod.metadata.uid.clone().unwrap();
        let mine = probe_event(serde_json::json!({
            "involvedObject": {"kind": "Pod", "name": "web", "namespace": "lab", "uid": uid}
        }));
        let gone = probe_event(serde_json::json!({
            "involvedObject": {"kind": "Pod", "name": "old", "namespace": "lab", "uid": "dead"}
        }));
        let p = problems(
            &Sources {
                pods: &[pod],
                events: &[mine, gone],
                ..Default::default()
            },
            Timestamp::UNIX_EPOCH,
        );
        let names: Vec<&str> = p.findings.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["web"]);
    }
    #[test]
    fn a_ready_pod_whose_probe_failed_often_in_the_last_hour_is_shown_with_the_count() {
        let pod = fixture("web");
        let uid = pod.metadata.uid.clone().unwrap();
        let now: Timestamp = "2026-12-14T11:00:00Z".parse().unwrap();
        let event = |at: &str, count: i32| {
            probe_event(serde_json::json!({
                "lastTimestamp": at, "count": count,
                "involvedObject": {"kind": "Pod", "name": "web", "namespace": "lab", "uid": uid}
            }))
        };
        let why = |events: &[CoreEvent]| {
            let p = problems(
                &Sources {
                    pods: std::slice::from_ref(&pod),
                    events,
                    ..Default::default()
                },
                now,
            );
            p.findings.first().map(|f| f.why.clone())
        };
        let recent = event("2026-12-14T10:50:00Z", FLAP_MIN - 1);
        assert_eq!(why(std::slice::from_ref(&recent)), None, "below the limit");
        let two = [recent.clone(), event("2026-12-14T10:55:00Z", 1)];
        let why_text = why(&two).expect("flapping pod is shown");
        assert!(
            why_text.contains(&format!("probe failed {FLAP_MIN}x · ready now")),
            "{why_text}"
        );
        let old = event("2026-12-14T09:00:00Z", FLAP_MIN);
        assert_eq!(
            why(std::slice::from_ref(&old)),
            None,
            "older than an hour does not count"
        );
        let mixed = [old, event("2026-12-14T10:55:00Z", FLAP_MIN)];
        let why_text = why(&mixed).expect("flapping pod is shown");
        assert!(
            why_text.contains(&format!("probe failed {FLAP_MIN}x · ready now")),
            "old events are not added: {why_text}"
        );
    }

    #[test]
    fn a_ready_pod_that_only_started_slowly_is_no_problem() {
        use serde_json::json;
        let why = |started: &[(&str, &str)], ready: &str, event: (&str, &str, &str)| {
            let (at, kind, of) = event;
            let statuses: Vec<_> = started
                .iter()
                .map(|(name, at)| {
                    json!({"name": name, "image": "i", "imageID": "", "ready": true,
                        "restartCount": 0, "state": {"running": {"startedAt": at}}})
                })
                .collect();
            let pod: Pod = serde_json::from_value(json!({
                "metadata": {"name": "web", "namespace": "lab", "uid": "u"},
                "status": {"phase": "Running", "containerStatuses": statuses,
                    "conditions": [{"type": "Ready", "status": ready,
                        "lastTransitionTime": "2026-12-14T10:58:00Z"}]}}))
            .unwrap();
            let event = crate::k8s::slim_event(&probe_event(json!({
                "lastTimestamp": at, "count": 8, "message": format!("{kind} probe failed: x"),
                "involvedObject": {"kind": "Pod", "name": "web", "namespace": "lab", "uid": "u",
                    "fieldPath": format!("spec.containers{{{of}}}")}})));
            let src = Sources {
                pods: &[crate::k8s::slim(&pod)],
                events: &[event],
                ..Default::default()
            };
            let found = problems(&src, "2026-12-14T11:00:00Z".parse().unwrap()).findings;
            found.first().map(|f| f.why.clone())
        };
        let one = &[("web", "2026-12-14T10:30:00Z")][..];
        let (early, late) = ("2026-12-14T10:34:00Z", "2026-12-14T10:36:00Z");
        assert_eq!(why(one, "True", (early, "Readiness", "web")), None);
        let flaps = why(one, "True", (late, "Readiness", "web")).unwrap();
        assert_eq!(
            flaps,
            "readiness probe failed 8x · ready now; Readiness probe failed: x"
        );
        // It can fail before the first success only.
        assert_eq!(why(one, "True", (late, "Startup", "web")), None);
        // Each one stops the container, so it is no slow start.
        let killed = why(one, "True", (early, "Liveness", "web")).unwrap();
        assert!(killed.starts_with("liveness probe failed 8x"), "{killed}");
        let down = why(one, "False", (early, "Readiness", "web")).unwrap();
        assert!(down.starts_with("readiness probe failing (8x)"), "{down}");
        // The start of the other container says nothing about this one.
        let two = &[
            ("web", "2026-12-14T10:00:00Z"),
            ("log", "2026-12-14T10:32:00Z"),
        ][..];
        assert!(why(two, "True", (early, "Readiness", "web")).is_some());
        assert_eq!(why(two, "True", (early, "Readiness", "log")), None);
    }

    #[test]
    fn a_restart_neither_brings_a_slow_start_back_nor_hides_what_failed_before_it() {
        use serde_json::json;
        // A Ready pod: `web` started at 10:30, and `log` stopped at 10:50 and runs again.
        let pod: Pod = serde_json::from_value(json!({
            "metadata": {"name": "web", "namespace": "lab", "uid": "u"},
            "status": {"phase": "Running", "containerStatuses": [
                {"name": "web", "image": "i", "imageID": "", "ready": true, "restartCount": 0,
                    "state": {"running": {"startedAt": "2026-12-14T10:30:00Z"}}},
                {"name": "log", "image": "i", "imageID": "", "ready": true, "restartCount": 1,
                    "state": {"running": {"startedAt": "2026-12-14T10:50:01Z"}},
                    "lastState": {"terminated": {"exitCode": 0,
                        "finishedAt": "2026-12-14T10:50:00Z"}}}],
                "conditions": [{"type": "Ready", "status": "True"}]}}))
        .unwrap();
        let why = |kind: &str, of: &str, first: &str, last: &str| {
            let at = |minute: &str| format!("2026-12-14T10:{minute}:00Z");
            let event = crate::k8s::slim_event(&probe_event(json!({
                "firstTimestamp": at(first), "lastTimestamp": at(last), "count": 41,
                "message": format!("{kind} probe failed: x"),
                "involvedObject": {"kind": "Pod", "name": "web", "namespace": "lab", "uid": "u",
                    "fieldPath": format!("spec.containers{{{of}}}")}})));
            let src = Sources {
                pods: &[crate::k8s::slim(&pod)],
                events: &[event],
                ..Default::default()
            };
            let found = problems(&src, "2026-12-14T11:00:00Z".parse().unwrap()).findings;
            let told = found.iter().find(|f| f.status == PROBE_FAILED);
            told.map(|f| f.why.clone())
        };
        assert_eq!(why("Readiness", "web", "30", "31"), None);
        assert_eq!(why("Startup", "web", "30", "38"), None);
        let killed = why("Liveness", "log", "45", "49").unwrap();
        let says = "liveness probe failed 41x · ready now";
        assert!(killed.starts_with(says), "{killed}");
        // The kubelet counts on in the same event after the restart.
        let flaps = why("Readiness", "log", "05", "51").unwrap();
        let says = "readiness probe failed 41x · ready now";
        assert!(flaps.starts_with(says), "{flaps}");
    }

    fn hpa_fixture() -> HorizontalPodAutoscaler {
        let path = format!(
            "{}/tests/fixtures/hpas/web.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn hpa_with(reason: &str, status: &str) -> HorizontalPodAutoscaler {
        let mut h = hpa_fixture();
        let all = h.status.as_mut().unwrap().conditions.as_mut().unwrap();
        let c = all.iter_mut().find(|c| c.type_ == "ScalingActive").unwrap();
        c.reason = Some(reason.into());
        c.status = status.into();
        h
    }

    #[test]
    fn an_hpa_without_metrics_is_one_warning_with_the_conditions_own_reason() {
        let found = hpa_findings(&hpa_fixture());
        assert_eq!(found.len(), 1);
        let f = &found[0];
        assert_eq!((f.severity, f.kind), (Severity::Warn, Kind::Hpa));
        assert_eq!(f.status, "FailedGetResourceMetric");
        assert!(
            f.why
                .starts_with("metrics not available, the HPA does nothing: ")
        );
        assert!(
            f.why.contains("unable to compute the replica count"),
            "{}",
            f.why
        );
        assert_eq!(
            (
                f.namespace.as_deref(),
                f.name.as_str(),
                f.container.as_ref()
            ),
            (Some("lab"), "web", None)
        );
        assert_eq!(f.commands, ["kubectl describe hpa web -n lab"]);
    }

    #[test]
    fn any_other_reason_says_the_hpa_is_not_scaling_and_a_healthy_one_says_nothing() {
        let f = &hpa_findings(&hpa_with("InvalidSelector", "False"))[0];
        assert!(f.why.starts_with("the HPA is not scaling: "), "{}", f.why);
        assert_eq!(f.status, "InvalidSelector");
        let near = &hpa_findings(&hpa_with("FailedGetResource", "False"))[0];
        assert!(near.why.starts_with("the HPA is not scaling: "));
        assert!(hpa_findings(&hpa_with("ScalingDisabled", "False")).is_empty());
        assert!(hpa_findings(&hpa_with("ValidMetricFound", "True")).is_empty());
        assert!(hpa_findings(&HorizontalPodAutoscaler::default()).is_empty());
    }

    fn hpa_unable(reason: &str, active: Option<(&str, &str)>) -> HorizontalPodAutoscaler {
        let mut h = active.map_or_else(hpa_fixture, |(status, reason)| hpa_with(reason, status));
        let all = h.status.as_mut().unwrap().conditions.as_mut().unwrap();
        all.retain(|c| c.type_ != "ScalingActive" || active.is_some());
        let able = all.iter_mut().find(|c| c.type_ == "AbleToScale").unwrap();
        able.status = "False".into();
        able.reason = Some(reason.into());
        able.message = Some("target\x1b[31m gone".into());
        h
    }

    #[test]
    fn an_hpa_that_cannot_reach_its_target_is_one_row_whatever_scaling_active_still_says() {
        for active in [
            None,
            Some(("True", "ValidMetricFound")),
            Some(("Unknown", "")),
            Some(("False", "ScalingDisabled")),
            Some(("False", "FailedGetResourceMetric")),
        ] {
            let found = hpa_findings(&hpa_unable("FailedGetScale", active));
            assert_eq!(found.len(), 1, "{active:?}");
            assert_eq!(found[0].severity, Severity::Warn);
            assert_eq!(found[0].status, "FailedGetScale", "{active:?}");
            assert_eq!(
                found[0].why,
                "the HPA cannot read its target, so it does nothing: target[31m gone"
            );
        }
    }

    #[test]
    fn an_hpa_that_cannot_scale_its_target_says_so_and_an_unknown_reason_stays_general() {
        let active = Some(("True", "ValidMetricFound"));
        let f = &hpa_findings(&hpa_unable("FailedUpdateScale", active))[0];
        assert_eq!(f.status, "FailedUpdateScale");
        assert_eq!(
            f.why,
            "the HPA cannot change its target's pod count: target[31m gone"
        );
        let other = &hpa_findings(&hpa_unable("", active))[0];
        assert_eq!(other.status, "AbleToScale");
        assert!(other.why.starts_with("the HPA is not scaling: "));
    }

    #[test]
    fn an_hpa_reason_and_message_are_stripped_and_cut() {
        let mut h = hpa_with("Bad\x1b[31m", "False");
        h.status.as_mut().unwrap().conditions.as_mut().unwrap()[1].message =
            Some("m".repeat(100_000));
        let f = &hpa_findings(&h)[0];
        assert_eq!(f.status, "Bad[31m");
        assert!(f.why.len() < 1000);
    }

    #[test]
    fn an_hpa_row_sorts_after_errors_and_never_reaches_the_overview() {
        let hpas = [hpa_fixture()];
        let found = problems(
            &Sources {
                hpas: &hpas,
                ..Sources::default()
            },
            Timestamp::UNIX_EPOCH,
        );
        assert_eq!(found.findings.len(), 1);
        assert_eq!(overview_findings(&found).count(), 0);
    }

    fn job_fixture(name: &str) -> Job {
        let path = format!(
            "{}/tests/fixtures/jobs/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn a_failed_job_is_one_error_with_the_conditions_own_reason() {
        let found = job_findings(&job_fixture("broken-job"));
        assert_eq!(found.len(), 1);
        let f = &found[0];
        assert_eq!(f.severity, Severity::Error);
        assert_eq!(
            (f.kind, f.status.as_str()),
            (Kind::Job, "BackoffLimitExceeded")
        );
        assert_eq!(
            (f.namespace.as_deref(), f.name.as_str()),
            (Some("lab"), "broken-job")
        );
        assert_eq!(
            f.why,
            "the Job failed and will not run again; Job has reached the specified backoff limit"
        );
        assert_eq!(
            f.commands,
            [
                "kubectl describe job broken-job -n lab",
                "kubectl logs job/broken-job -n lab"
            ]
        );
        assert!(job_findings(&job_fixture("migrate")).is_empty());
    }

    fn failed(job: &mut Job) -> &mut JobCondition {
        &mut job.status.as_mut().unwrap().conditions.as_mut().unwrap()[1]
    }

    #[test]
    fn a_job_condition_that_is_not_true_or_has_no_text_still_reads_safely() {
        let mut job = job_fixture("broken-job");
        failed(&mut job).status = "False".into();
        assert!(
            job_findings(&job).is_empty(),
            "Failed=False is not a failure"
        );
        failed(&mut job).status = "True".into();
        failed(&mut job).reason = Some("Bad\x1b[31m".into());
        failed(&mut job).message = None;
        let f = &job_findings(&job)[0];
        assert_eq!(
            (f.status.as_str(), f.why.as_str()),
            ("Bad[31m", "the Job failed and will not run again")
        );
        failed(&mut job).reason = None;
        assert_eq!(job_findings(&job)[0].status, "Failed");
    }

    fn job_pod() -> Pod {
        let path = format!(
            "{}/tests/fixtures/jobs/broken-job-pod.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn the_pod_of_a_failed_job_gets_no_row_of_its_own_but_a_loose_pod_does() {
        let (pod, now) = (job_pod(), Timestamp::UNIX_EPOCH);
        assert_eq!(
            pod_findings(&pod, now).len(),
            1,
            "the pod rule is unchanged"
        );
        let (jobs, pods) = ([job_fixture("broken-job")], [pod.clone()]);
        let names = |jobs: &[Job], pods: &[Pod]| -> Vec<(Kind, String)> {
            let p = problems(
                &Sources {
                    pods,
                    jobs,
                    ..Default::default()
                },
                now,
            );
            p.findings.into_iter().map(|f| (f.kind, f.name)).collect()
        };
        assert_eq!(names(&jobs, &pods), [(Kind::Job, "broken-job".to_owned())]);
        let ok = [job_fixture("migrate")];
        assert_eq!(
            names(&ok, &pods).len(),
            1,
            "a healthy Job does not hide its pod"
        );
        let mut loose = pod;
        loose.metadata.owner_references = None;
        let both = names(&jobs, &[loose]);
        assert_eq!(both.len(), 2, "a pod without that owner keeps its row");
    }

    #[test]
    fn a_failed_pod_whose_replacement_runs_gets_no_row() {
        use k8s_openapi::api::core::v1::PodCondition;
        use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
        use serde_json::{Value, json};
        let pod = |name: &str, set: &str, second: u8, status: Value| -> Pod {
            let hash = set.rsplit('-').next();
            let pod = serde_json::from_value(json!({"metadata": {
                "name": name, "namespace": "lab", "labels": {"pod-template-hash": hash},
                "creationTimestamp": format!("2026-12-31T10:00:{second:02}Z"),
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet",
                    "name": set, "uid": set, "controller": true}]}, "status": status}));
            crate::k8s::slim(&pod.unwrap())
        };
        let failed = json!({"phase": "Failed", "reason": "OutOfcpu", "message": "m"});
        let is = |ready: &str| {
            json!({"phase": "Running",
            "conditions": [{"type": "Ready", "status": ready}]})
        };
        let rows = |old: &Pod, others: &[Pod]| {
            let pods: Vec<Pod> = [old].into_iter().chain(others).cloned().collect();
            let src = Sources {
                pods: &pods,
                ..Default::default()
            };
            problems(&src, at("2026-12-31T10:01:00Z")).findings.len()
        };
        let old = pod("old", "web-5f", 10, failed);
        assert_eq!(rows(&old, &[]), 1);
        assert_eq!(rows(&old, &[pod("new", "web-5f", 11, is("True"))]), 0);
        // Rejected and replaced within a second.
        assert_eq!(rows(&old, &[pod("new", "web-5f", 10, is("True"))]), 0);
        assert_eq!(
            rows(&old, &[pod("next", "web-6c", 11, is("True"))]),
            0,
            "a new version"
        );
        assert_eq!(rows(&old, &[pod("first", "web-5f", 9, is("True"))]), 1);
        assert_eq!(
            rows(&old, &[pod("new", "web-5f", 11, is("False"))]),
            0,
            "not ready for a moment"
        );
        let waiting = json!({"phase": "Pending"});
        assert_eq!(rows(&old, &[pod("new", "web-5f", 11, waiting)]), 1);
        assert_eq!(rows(&old, &[pod("new", "api-5f", 11, is("True"))]), 1);
        let new = || pod("new", "web-5f", 11, is("True"));
        let mut elsewhere = new();
        elsewhere.metadata.namespace = Some("prod".into());
        assert_eq!(rows(&old, &[elsewhere]), 1);
        let mut leaving = new();
        leaving.metadata.deletion_timestamp = Some(Time(at("2026-12-31T10:02:00Z")));
        assert_eq!(rows(&old, &[leaving]), 1);
        let mut loose = old.clone();
        loose.metadata.owner_references = None;
        assert_eq!(rows(&loose, &[new()]), 1);
        let mut set = old.clone();
        set.metadata.owner_references.as_mut().unwrap()[0].kind = "DaemonSet".into();
        assert_eq!(
            rows(&set, &[new()]),
            1,
            "its pod on another node is no replacement"
        );
        // The start is told by the clock of the node, which can be ahead.
        let mut ahead = old.clone();
        ahead.status.as_mut().unwrap().start_time = Some(Time(at("2026-12-31T10:00:14Z")));
        assert_eq!(rows(&ahead, &[new()]), 0);
        assert_eq!(
            rows(&ahead, &[pod("twin", "web-5f", 10, is("True"))]),
            1,
            "made together"
        );
        ahead.status.as_mut().unwrap().start_time = Some(Time(at("2026-12-31T10:00:40Z")));
        assert_eq!(rows(&ahead, &[new()]), 1, "it waited long for its node");
        // Made together, and this one failed much later: the other is no replacement.
        let mut late = old.clone();
        late.status.as_mut().unwrap().conditions = Some(vec![PodCondition {
            type_: "Ready".into(),
            status: "False".into(),
            last_transition_time: Some(Time(at("2026-12-31T10:00:30Z"))),
            ..Default::default()
        }]);
        assert_eq!(rows(&late, &[new()]), 1);
        assert_eq!(rows(&late, &[pod("new", "web-5f", 30, is("True"))]), 0);
        // A ReplicaSet of its own beside a Deployment of the same name.
        let mut alone = old.clone();
        alone.metadata.labels = None;
        alone.metadata.owner_references.as_mut().unwrap()[0].name = "web".into();
        assert_eq!(rows(&alone, &[new()]), 1);
        let mut its = alone.clone();
        its.status = new().status;
        assert_eq!(rows(&alone, &[its]), 0);
        let mut stuck = old;
        stuck.metadata.deletion_timestamp = Some(Time(at("2026-12-31T10:00:20Z")));
        assert_eq!(rows(&stuck, &[new()]), 1, "it does not go away");
    }

    #[test]
    fn a_job_that_succeeded_leaves_no_row_for_the_try_that_failed() {
        let job = job_fixture("migrate");
        let mut pod = job_pod();
        pod.metadata.owner_references.as_mut().unwrap()[0].uid = job.metadata.uid.clone().unwrap();
        let found = |job: &Job| {
            let (jobs, pods) = ([job.clone()], [pod.clone()]);
            let src = Sources {
                pods: &pods,
                jobs: &jobs,
                ..Default::default()
            };
            problems(&src, Timestamp::UNIX_EPOCH).findings.len()
        };
        assert_eq!(found(&job), 0);
        let mut running = job;
        running.status.as_mut().unwrap().conditions = None;
        assert_eq!(found(&running), 1, "it is not known yet how it ends");
    }

    #[test]
    fn a_container_that_is_done_after_a_retry_is_a_problem_only_when_it_is_started_again() {
        let found = |policy: Option<&str>, code: i32| {
            let mut v = serde_json::to_value(fixture("clean-exit")).unwrap();
            v["spec"]["restartPolicy"] = serde_json::json!(policy);
            v["status"]["containerStatuses"][0]["restartCount"] = 1.into();
            v["status"]["containerStatuses"][0]["state"] =
                serde_json::json!({"terminated": {"exitCode": code, "reason": "x"}});
            findings(&serde_json::from_value(v).unwrap()).len()
        };
        assert_eq!(found(Some("OnFailure"), 0), 0);
        assert_eq!(found(Some("OnFailure"), 1), 1);
        assert_eq!(found(Some("Always"), 0), 1);
        assert_eq!(found(None, 0), 1, "Always is the default");
    }

    #[test]
    fn the_restart_policy_of_a_container_goes_before_that_of_its_pod() {
        let found = |pod: &str, container: &str| {
            let mut v = serde_json::to_value(fixture("clean-exit")).unwrap();
            v["spec"]["restartPolicy"] = pod.into();
            v["spec"]["containers"][0]["restartPolicy"] = container.into();
            v["status"]["containerStatuses"][0]["restartCount"] = 3.into();
            v["status"]["containerStatuses"][0]["state"] =
                serde_json::json!({"terminated": {"exitCode": 0, "reason": "Completed"}});
            findings(&serde_json::from_value(v).unwrap()).len()
        };
        assert_eq!(found("Never", "Always"), 1);
        assert_eq!(found("Always", "OnFailure"), 0);
    }

    #[test]
    fn a_pod_that_does_not_go_away_is_told_although_its_job_ended() {
        for name in ["migrate", "broken-job"] {
            let job = job_fixture(name);
            let mut pod = job_pod();
            pod.metadata.owner_references.as_mut().unwrap()[0].uid =
                job.metadata.uid.clone().unwrap();
            let gone_by = at("2026-12-17T00:00:00Z");
            pod.metadata.deletion_timestamp = Some(
                k8s_openapi::apimachinery::pkg::apis::meta::v1::Time(gone_by),
            );
            let src = Sources {
                pods: &[pod],
                jobs: &[job],
                ..Default::default()
            };
            let found = problems(&src, at("2026-12-17T01:00:00Z")).findings;
            let stuck = |f: &Finding| f.kind == Kind::Pod && f.status == "Terminating";
            assert!(found.iter().any(stuck), "{name}: {found:?}");
        }
    }

    #[test]
    fn a_probe_event_of_a_failed_jobs_pod_adds_no_row_either() {
        let pod = job_pod();
        let uid = pod.metadata.uid.clone().unwrap();
        let (ns, name) = ("lab", pod.metadata.name.clone().unwrap());
        let event = probe_event(serde_json::json!({
            "involvedObject": {"kind": "Pod", "name": name, "namespace": ns, "uid": uid}
        }));
        let src = Sources {
            pods: &[pod],
            events: &[event],
            jobs: &[job_fixture("broken-job")],
            ..Default::default()
        };
        let kinds: Vec<Kind> = problems(&src, Timestamp::UNIX_EPOCH)
            .findings
            .iter()
            .map(|f| f.kind)
            .collect();
        assert_eq!(kinds, [Kind::Job]);
    }

    #[test]
    fn the_overview_keeps_pod_and_node_findings_and_never_jobs() {
        let jobs = [job_fixture("broken-job")];
        let pods = [fixture("crash")];
        let p = problems(
            &Sources {
                pods: &pods,
                jobs: &jobs,
                ..Default::default()
            },
            Timestamp::UNIX_EPOCH,
        );
        assert_eq!(p.findings.len(), 2);
        let kept: Vec<Kind> = overview_findings(&p).map(|f| f.kind).collect();
        assert_eq!(kept, [Kind::Pod]);
        let pods = [fixture("crash"), job_pod()];
        let counts = crate::k8s::summarise(&[], &pods, Timestamp::UNIX_EPOCH);
        assert_eq!(
            counts.pods.failing, 2,
            "a Job finding cannot reach the Failing count"
        );
    }

    // The address crosses the cut in the second one.
    fn messages_with_a_query() -> [String; 2] {
        let address = "Get \"http://a/h?token=dummy\": eof";
        [address.into(), format!("{}{address}", "x".repeat(370))]
    }

    fn hides_the_query(found: &[Finding]) {
        assert_eq!(found.len(), 1);
        let why = &found[0].why;
        assert!(why.contains("http://a/h?…"), "{why}");
        assert!(!why.contains("token"), "{why}");
    }

    #[test]
    fn a_job_and_an_hpa_hide_the_query_of_an_address_in_their_condition() {
        for message in messages_with_a_query() {
            let mut job = job_fixture("broken-job");
            failed(&mut job).message = Some(message.clone());
            hides_the_query(&job_findings(&job));
            hides_the_query(&job_findings(&crate::k8s::slim_job(&job)));
            let mut hpa = hpa_unable("FailedGetScale", None);
            let all = hpa.status.as_mut().unwrap().conditions.as_mut().unwrap();
            let able = all.iter_mut().find(|c| c.type_ == "AbleToScale").unwrap();
            able.message = Some(message);
            hides_the_query(&hpa_findings(&hpa));
            hides_the_query(&hpa_findings(&crate::k8s::slim_hpa(&hpa)));
        }
    }

    #[test]
    fn a_node_and_an_unschedulable_pod_hide_the_query_of_an_address_in_their_condition() {
        for message in messages_with_a_query() {
            let node: Node = serde_json::from_value(serde_json::json!({"status": {"conditions": [
                {"type": "Ready", "status": "False", "message": message,
                 "lastTransitionTime": "2026-12-14T10:00:00Z"}]}}))
            .unwrap();
            let now = "2026-12-14T12:00:00Z".parse().unwrap();
            hides_the_query(&node_findings(&node, now));
            let pod: Pod =
                serde_json::from_value(serde_json::json!({"status": {"phase": "Pending",
                "conditions": [{"type": "PodScheduled", "status": "False",
                    "reason": UNSCHEDULABLE, "message": message}]}}))
                .unwrap();
            hides_the_query(&pod_findings(&pod, now));
            hides_the_query(&findings(&ended("Failed", "OutOfcpu", &message)));
        }
    }

    // The popup of a finding has the text whole, so there a cut must be told.
    #[test]
    fn a_cut_status_and_a_cut_reason_why_end_in_a_mark() {
        let long = "a".repeat(450);
        let waiting = |reason: &str, message: &str| {
            let mut v = serde_json::to_value(fixture("web")).unwrap();
            v["status"]["containerStatuses"][0]["state"] =
                serde_json::json!({"waiting": {"reason": reason, "message": message}});
            findings(&serde_json::from_value(v).unwrap()).remove(0)
        };
        let failed = |kind: &str, status: &str| {
            serde_json::json!({"metadata": {"name": "x"}, "spec": {"maxReplicas": 2,
                "scaleTargetRef": {"kind": "Deployment", "name": "web"}, "template": {}},
                "status": {"conditions": [
                    {"type": kind, "status": status, "reason": long, "message": long}]}})
        };
        let job = serde_json::from_value(failed("Failed", "True")).unwrap();
        let job = job_findings(&crate::k8s::slim_job(&job)).remove(0);
        let hpa = serde_json::from_value(failed("ScalingActive", "False")).unwrap();
        let hpa = hpa_findings(&crate::k8s::slim_hpa(&hpa)).remove(0);
        let probe = probe_event(serde_json::json!({"message": long}));
        let probe = event_findings(&[crate::k8s::slim_event(&probe)]).remove(0);
        let rejected = findings(&ended("Failed", &long, &long)).remove(0);
        let unmarked: Vec<_> = [
            ("waiting status", waiting(&long, "m").status),
            ("waiting why", waiting("Odd", &long).why),
            ("rejected status", rejected.status),
            ("rejected why", rejected.why),
            ("job status", job.status),
            ("job why", job.why),
            ("hpa status", hpa.status),
            ("hpa why", hpa.why),
            ("probe why", probe.why),
        ]
        .into_iter()
        .filter(|(_, text)| !text.ends_with("a…"))
        .map(|(what, _)| what)
        .collect();
        assert!(unmarked.is_empty(), "cut without a mark: {unmarked:?}");
        assert!(waiting("Odd", &"a".repeat(400)).why.ends_with("aa"));
    }
}
