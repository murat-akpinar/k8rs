use std::collections::{BTreeMap, HashMap};

use k8s_openapi::api::core::v1::{
    Container, ContainerStateTerminated, ContainerStatus, Event as CoreEvent, Node, NodeCondition,
    Pod, PodSpec, PodStatus,
};
use k8s_openapi::jiff::{SignedDuration, Timestamp};

use crate::k8s::{PRESSURES, bounded, strip_control};

const UNSCHEDULABLE: &str = "Unschedulable";
const OOM_KILLED: &str = "OOMKilled";
const STATUS_UNKNOWN: &str = "ContainerStatusUnknown";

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
    pub commands: Vec<String>,
}

const CRASH_LOOP: &str = "CrashLoopBackOff";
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

// --- START FEATURE: pod-rules ---
// Every string from the API goes through bounded before it reaches a Finding.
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
    init.filter(|cs| !exited_cleanly(cs))
        .chain(main)
        .filter_map(|cs| container_finding(pod, cs, named))
        .collect()
}

pub fn pod_deadline(pod: &Pod, now: Timestamp) -> Option<Timestamp> {
    deletion_deadline(pod).filter(|d| *d > now)
}

#[derive(Debug, Default, PartialEq)]
pub struct Problems {
    pub findings: Vec<Finding>,
    pub next_wake: Option<Timestamp>,
}

// Errors first, then warnings, then namespace and name. `next_wake` is the soonest moment a
// finding appears without any cluster event: the caller sleeps until then.
pub fn problems(pods: &[Pod], nodes: &[Node], events: &[CoreEvent], now: Timestamp) -> Problems {
    let mut findings: Vec<Finding> = pods.iter().flat_map(|p| pod_findings(p, now)).collect();
    findings.extend(nodes.iter().flat_map(|n| node_findings(n, now)));
    findings.extend(event_findings(&events_of_listed_pods(events, pods, now)));
    let key = |f: &Finding| (f.severity, f.namespace.clone(), f.name.clone());
    findings.sort_by_cached_key(key);
    Problems {
        findings,
        next_wake: pods
            .iter()
            .filter_map(|p| pod_deadline(p, now))
            .chain(nodes.iter().filter_map(|n| node_deadline(n, now)))
            .min(),
    }
}

// --- START FEATURE: node-rules ---
// Every string from the API goes through bounded before it reaches a Finding.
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
        commands: vec![format!("kubectl describe node {name}")],
        name,
        container: None,
        status: status.to_owned(),
        why: strip_control(&why),
    }
}

fn not_ready_finding(node: &Node, conditions: &[NodeCondition]) -> Finding {
    let message = conditions
        .iter()
        .find(|c| c.type_ == "Ready")
        .and_then(|c| c.message.as_deref())
        .map(bounded)
        .filter(|m| !m.is_empty());
    let mut why = format!(
        "the kubelet has not reported it ready for over {} minutes",
        NOT_READY_AFTER.as_mins()
    );
    if let Some(m) = message {
        why += &format!("; {m}");
    }
    node_finding(node, Severity::Error, "NotReady", why)
}

fn pressure_finding(node: &Node, kind: &str, words: &str) -> Finding {
    let why = format!("{words}; evictions are coming");
    node_finding(node, Severity::Warn, kind, why)
}

// --- END FEATURE: node-rules ---

// --- START FEATURE: event-rules ---
// Every string from the API goes through bounded before it reaches a Finding.
const PROBE_FAILED: &str = "Unhealthy";
const FLAP_MIN: i32 = 3;
const FLAP_WINDOW: SignedDuration = SignedDuration::from_hours(1);
// The server-side twin of `is_probe_event`: the watch asks for these events only.
pub const PROBE_EVENTS: &str = "type=Warning,reason=Unhealthy,involvedObject.kind=Pod";
const ALL_WARNINGS: &str = "kubectl get events -A --field-selector type=Warning";

pub fn is_probe_event(e: &CoreEvent) -> bool {
    e.reason.as_deref() == Some(PROBE_FAILED) && e.involved_object.kind.as_deref() == Some("Pod")
}

// Events of a pod that is gone (or was replaced under the same name) are dropped. So are
// those of a pod that has recovered, unless its probe failed FLAP_MIN times in the last hour:
// that pod is flapping, and a readiness probe stops nothing, so `recovered` cannot tell.
fn events_of_listed_pods(events: &[CoreEvent], pods: &[Pod], now: Timestamp) -> Vec<CoreEvent> {
    let by_uid: HashMap<&str, &Pod> = pods
        .iter()
        .filter_map(|p| Some((p.metadata.uid.as_deref()?, p)))
        .collect();
    let recent_since = now.checked_sub(FLAP_WINDOW).ok();
    let in_window =
        |e: &CoreEvent| crate::k8s::event_time(e).is_some_and(|t| Some(t) >= recent_since);
    let mut recent: HashMap<&str, i32> = HashMap::new();
    for e in events.iter().filter(|e| is_probe_event(e) && in_window(e)) {
        if let Some(uid) = e.involved_object.uid.as_deref() {
            let sum = recent.entry(uid).or_insert(0);
            *sum = sum.saturating_add(event_count(e));
        }
    }
    let flapping = |uid: &str| recent.get(uid).is_some_and(|n| *n >= FLAP_MIN);
    let current = |e: &&CoreEvent| match e.involved_object.uid.as_deref() {
        None => true,
        Some(uid) => by_uid.get(uid).is_some_and(|p| {
            !recovered(p, crate::k8s::event_time(e)) || (flapping(uid) && in_window(e))
        }),
    };
    events.iter().filter(current).cloned().collect()
}

// Ready now and no container stopped since the event: a liveness failure that kills the
// container leaves a stop after it, so a pod that keeps failing never counts as recovered.
fn recovered(pod: &Pod, since: Option<Timestamp>) -> bool {
    let Some(since) = since else {
        return false;
    };
    let Some(status) = pod.status.as_ref() else {
        return false;
    };
    let ready = status
        .conditions
        .iter()
        .flatten()
        .any(|c| c.type_ == "Ready" && c.status == "True");
    let stopped_since = status.container_statuses.iter().flatten().any(|cs| {
        let stopped = cs.last_state.as_ref().and_then(|s| s.terminated.as_ref());
        stopped
            .and_then(|t| t.finished_at.as_ref())
            .is_some_and(|f| f.0 >= since)
    });
    ready && !stopped_since
}

fn event_count(e: &CoreEvent) -> i32 {
    let series = e.series.as_ref().and_then(|s| s.count);
    i32::max(series.or(e.count).unwrap_or(1), 1)
}

// One finding per pod, however many probe events it has: the counts add up and the message
// is the newest event's first line.
pub fn event_findings(events: &[CoreEvent]) -> Vec<Finding> {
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
            let message = group.last().and_then(|e| e.message.as_deref());
            probe_finding(namespace, name, times, message.unwrap_or_default())
        })
        .collect()
}

fn probe_finding(namespace: Option<&str>, name: &str, times: i32, message: &str) -> Finding {
    let first_line = message.lines().next().unwrap_or_default().trim();
    let mut why = format!("liveness/readiness probe failing ({times}x)");
    let line = bounded(first_line);
    if !line.is_empty() {
        why += &format!("; {line}");
    }
    Finding {
        severity: Severity::Warn,
        kind: Kind::Pod,
        namespace: namespace.map(bounded),
        name: bounded(name),
        container: None,
        status: PROBE_FAILED.to_owned(),
        why,
        commands: vec![ALL_WARNINGS.to_owned()],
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
    let d = exit_diagnosis(pod, cs)
        .or_else(|| waiting_diagnosis(pod, cs))
        .or_else(|| restart_diagnosis(cs))?;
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

fn pod_finding(pod: &Pod, d: Diagnosis, command: Option<String>) -> Finding {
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
        status: bounded(&d.status),
        why: strip_control(&d.why),
    }
}

fn unschedulable_diagnosis(status: &PodStatus) -> Option<Diagnosis> {
    let c = status.conditions.iter().flatten().find(|c| {
        c.type_ == "PodScheduled"
            && c.status == "False"
            && c.reason.as_deref() == Some(UNSCHEDULABLE)
    })?;
    let message = bounded(c.message.as_deref().unwrap_or_default());
    Some(Diagnosis {
        severity: Severity::Warn,
        status: "Pending".to_owned(),
        why: format!("no node can accept it: {message}"),
        describe: true,
    })
}

fn stuck_finding(pod: &Pod) -> Finding {
    let finalizers = pod.metadata.finalizers.iter().flatten().collect::<Vec<_>>();
    let holder = match finalizers.as_slice() {
        [] => "the kubelet has not confirmed that it stopped".to_owned(),
        [one] => format!("finalizer {} holds it", bounded(one)),
        many => format!(
            "finalizers {} hold it",
            bounded(
                &many
                    .iter()
                    .map(|f| f.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        ),
    };
    let name = bounded(pod.metadata.name.as_deref().unwrap_or_default());
    let mut command = format!("kubectl get pod {name}");
    if let Some(ns) = pod.metadata.namespace.as_deref() {
        command += &format!(" -n {}", bounded(ns));
    }
    command += " -o jsonpath='{.metadata.finalizers}'";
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

fn exit_diagnosis(pod: &Pod, cs: &ContainerStatus) -> Option<Diagnosis> {
    let waiting = cs.state.as_ref().and_then(|s| s.waiting.as_ref());
    let looping = waiting.and_then(|w| w.reason.as_deref()) == Some(CRASH_LOOP);
    let run = if looping {
        cs.last_state.as_ref().and_then(|s| s.terminated.as_ref())
    } else {
        let t = cs.state.as_ref()?.terminated.as_ref()?;
        Some(Some(t).filter(|t| t.exit_code != 0 || cs.restart_count > 0)?)
    };
    let status = if looping {
        CRASH_LOOP.to_owned()
    } else {
        run.and_then(|t| t.reason.as_deref())
            .map_or_else(|| "Terminated".to_owned(), bounded)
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
    }
    Some(Diagnosis {
        severity: Severity::Error,
        status,
        why,
        describe: false,
    })
}

fn waiting_diagnosis(pod: &Pod, cs: &ContainerStatus) -> Option<Diagnosis> {
    let waiting = cs.state.as_ref()?.waiting.as_ref()?;
    let reason = bounded(waiting.reason.as_deref()?);
    let reason = reason.as_str();
    let message = bounded(waiting.message.as_deref().unwrap_or_default());
    let why = if IMAGE_REASONS.contains(&reason) {
        let image = bounded(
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

fn run_sentence(t: &ContainerStateTerminated, limit: Option<String>) -> String {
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
    limits.get("memory").map(|q| bounded(&q.0))
}

fn describe_command(pod: &str, namespace: Option<&str>) -> String {
    let ns = namespace.map_or_else(String::new, |ns| format!(" -n {ns}"));
    format!("kubectl describe pod {pod}{ns}")
}

fn logs_command(
    pod: &str,
    namespace: Option<&str>,
    container: Option<&str>,
    previous: bool,
) -> String {
    let mut cmd = format!("kubectl logs {pod}");
    if let Some(ns) = namespace {
        cmd += &format!(" -n {ns}");
    }
    if let Some(c) = container {
        cmd += &format!(" -c {c}");
    }
    if previous {
        cmd += " --previous";
    }
    cmd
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
        assert_eq!(f.why, "it crashed (exit code 1)");
        assert_eq!(
            f.commands,
            ["kubectl logs init-crash -n lab -c init --previous"]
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
    fn problems_sort_errors_first_and_wake_at_the_earliest_deadline() {
        let names = ["worker", "stuck", "oom", "crash", "web"];
        let pods: Vec<Pod> = names.iter().map(|n| fixture(n)).collect();
        let before = at("2026-12-14T19:27:24Z");
        let p = problems(&pods, &[], &[], before);
        let order: Vec<&str> = p.findings.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(order, ["crash", "oom", "worker"]);
        assert_eq!(p.next_wake, Some(at("2026-12-14T19:27:25Z")));
        let after = problems(&pods, &[], &[], at("2026-12-14T19:27:25Z"));
        let order: Vec<&str> = after.findings.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(order, ["crash", "oom", "stuck", "worker"]);
        assert_eq!(after.next_wake, None);
        assert_eq!(problems(&[], &[], &[], before), Problems::default());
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
            problems(&pods, &nodes, &[], early).next_wake,
            Some(at("2026-12-14T19:27:25Z"))
        );
        let p = problems(&pods, &nodes, &[], at("2026-12-14T20:00:00Z"));
        assert_eq!(p.next_wake, Some(at("2026-12-14T20:28:11Z")));
        let late = problems(&pods, &nodes, &[], at("2026-12-14T20:30:00Z"));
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
            "liveness/readiness probe failing (13x); Liveness probe failed: dial tcp 10.244.0.121:9: connect: connection refused"
        );
        assert_eq!(f.commands, [ALL_WARNINGS]);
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
            let all = f.commands.iter().chain([&f.name]).chain(f.namespace.iter());
            for s in all.chain(f.container.iter()) {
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
                std::slice::from_ref(pod),
                &[],
                std::slice::from_ref(&event),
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
        let p = problems(&[pod], &[], &[mine, gone], Timestamp::UNIX_EPOCH);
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
            let p = problems(std::slice::from_ref(&pod), &[], events, now);
            p.findings.first().map(|f| f.why.clone())
        };
        let recent = event("2026-12-14T10:50:00Z", FLAP_MIN - 1);
        assert_eq!(why(std::slice::from_ref(&recent)), None, "below the limit");
        let two = [recent.clone(), event("2026-12-14T10:55:00Z", 1)];
        let why_text = why(&two).expect("flapping pod is shown");
        assert!(why_text.contains(&format!("({FLAP_MIN}x)")), "{why_text}");
        let old = event("2026-12-14T09:00:00Z", FLAP_MIN);
        assert_eq!(
            why(std::slice::from_ref(&old)),
            None,
            "older than an hour does not count"
        );
        let mixed = [old, event("2026-12-14T10:55:00Z", FLAP_MIN)];
        let why_text = why(&mixed).expect("flapping pod is shown");
        assert!(
            why_text.contains(&format!("({FLAP_MIN}x)")),
            "old events are not added: {why_text}"
        );
    }
}
