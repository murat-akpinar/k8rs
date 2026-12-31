use std::collections::BTreeMap;

use anyhow::{Context, Result};
use k8s_openapi::api::core::v1::{
    Container, ContainerPort, ContainerState, ContainerStateTerminated, ContainerStatus,
    EmptyDirVolumeSource, Pod, PodCondition, PodSpec, PodStatus, Volume,
};
use k8s_openapi::jiff::Timestamp;
use kube::Client;

use super::label_filter::bounded_labels;
use super::used_by::used_volumes;
use super::{PodGroups, bounded, cut_text, for_each_page, pod_scope, scoped_api};
use crate::audit::told_name;
use crate::rules::never_started;

pub const NONE: &str = "<none>";
// The kubelet sets it on the API copy of a static pod.
pub const MIRROR_ANNOTATION: &str = "kubernetes.io/config.mirror";
const TCP: &str = "TCP";
const NODE_LOST: &str = "NodeLost";
const SCHEDULING_GATED: &str = "SchedulingGated";
const SIDECAR_POLICY: &str = "Always";
const WAITING_STATUSES: [&str; 6] = [
    "Pending",
    "ContainerCreating",
    "PodInitializing",
    "Terminating",
    SCHEDULING_GATED,
    "NotReady",
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Health {
    #[default]
    Fine,
    Waiting,
    Failing,
    Done,
}

#[derive(Debug, Default, PartialEq)]
pub struct ContainerRow {
    pub name: String,
    pub image: String,
    pub restarts: i32,
    pub ready: bool,
    pub last_run: Option<String>,
    pub cannot_start: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct PodRow {
    pub namespace: String,
    pub name: String,
    pub ready: String,
    pub status: String,
    pub health: Health,
    pub restarts: i32,
    pub last_restart: Option<Timestamp>,
    pub created: Option<Timestamp>,
    pub node: String,
    // The ServiceAccount it runs as. The API server fills in `default`, but none for a static pod.
    pub account: String,
    pub ip: String,
    pub containers: Vec<ContainerRow>,
    // For the `/` filter only; not drawn.
    pub labels: BTreeMap<String, String>,
}

#[derive(Default)]
struct Init {
    restarts: i32,
    last: Option<Timestamp>,
    sidecar_restarts: i32,
    sidecar_last: Option<Timestamp>,
    ready: usize,
    reason: Option<String>,
}

#[derive(Default)]
struct Main {
    restarts: i32,
    last: Option<Timestamp>,
    ready: usize,
    reason: Option<String>,
    has_running: bool,
    error_reason: Option<String>,
}

struct Tally {
    reason: String,
    restarts: i32,
    last: Option<Timestamp>,
    ready: usize,
    total: usize,
}

fn last_finished(c: &ContainerStatus) -> Option<Timestamp> {
    let terminated = c.last_state.as_ref()?.terminated.as_ref()?;
    terminated.finished_at.as_ref().map(|t| t.0)
}

pub(super) fn is_sidecar(c: &Container) -> bool {
    c.restart_policy.as_deref() == Some(SIDECAR_POLICY)
}

fn non_empty(s: Option<&str>) -> Option<&str> {
    s.filter(|s| !s.is_empty())
}

fn terminated_reason(t: &ContainerStateTerminated) -> String {
    match (non_empty(t.reason.as_deref()), t.signal.filter(|&s| s != 0)) {
        (Some(reason), _) => reason.to_owned(),
        (None, Some(signal)) => format!("Signal:{signal}"),
        (None, None) => format!("ExitCode:{}", t.exit_code),
    }
}

fn waiting_reason(state: &ContainerState) -> Option<&str> {
    non_empty(state.waiting.as_ref()?.reason.as_deref())
}

pub fn condition_true(conditions: &[PodCondition], kind: &str) -> bool {
    conditions
        .iter()
        .any(|c| c.type_ == kind && c.status == "True")
}

// --- START FEATURE: pod-row ---
// Mirrors kubectl's printPod (pkg/printers/internalversion/printers.go) so READY, STATUS and
// RESTARTS match `kubectl get pods`; loop order and which reason wins are kubectl's own.
pub fn init_reason(state: &ContainerState, index: usize, total: usize) -> String {
    let waiting = waiting_reason(state).filter(|r| *r != "PodInitializing");
    match (&state.terminated, waiting) {
        (Some(t), _) => format!("Init:{}", terminated_reason(t)),
        (None, Some(reason)) => format!("Init:{reason}"),
        (None, None) => format!("Init:{index}/{total}"),
    }
}

fn init_pass(spec: &[Container], statuses: &[ContainerStatus]) -> Init {
    let mut init = Init::default();
    for (index, c) in statuses.iter().enumerate() {
        init.restarts = init.restarts.saturating_add(c.restart_count);
        init.last = init.last.max(last_finished(c));
        let sidecar = spec.iter().any(|s| s.name == c.name && is_sidecar(s));
        if sidecar {
            init.sidecar_restarts = init.sidecar_restarts.saturating_add(c.restart_count);
            init.sidecar_last = init.sidecar_last.max(last_finished(c));
        }
        let state = c.state.clone().unwrap_or_default();
        if state.terminated.as_ref().is_some_and(|t| t.exit_code == 0) {
            continue;
        }
        if sidecar && c.started == Some(true) {
            init.ready += usize::from(c.ready);
            continue;
        }
        init.reason = Some(init_reason(&state, index, spec.len()));
        break;
    }
    init
}

fn main_pass(statuses: &[ContainerStatus]) -> Main {
    let mut main = Main::default();
    for c in statuses.iter().rev() {
        main.restarts = main.restarts.saturating_add(c.restart_count);
        main.last = main.last.max(last_finished(c));
        let state = c.state.clone().unwrap_or_default();
        if let Some(reason) = waiting_reason(&state) {
            main.reason = Some(reason.to_owned());
        } else if let Some(t) = &state.terminated {
            let reason = terminated_reason(t);
            if t.exit_code != 0 {
                main.error_reason = Some(reason.clone());
            }
            main.reason = Some(reason);
        } else if c.ready && state.running.is_some() {
            main.has_running = true;
            main.ready += 1;
        }
    }
    main
}

fn after_completed(main: Main, conditions: &[PodCondition]) -> Option<String> {
    if main.has_running && condition_true(conditions, "Ready") {
        Some("Running".into())
    } else if main.error_reason.is_some() {
        main.error_reason
    } else {
        main.has_running.then(|| "NotReady".into())
    }
}

fn tally(pod: &Pod, spec: &PodSpec, status: &PodStatus) -> Tally {
    let conditions = status.conditions.as_deref().unwrap_or_default();
    let phase = status.phase.clone().unwrap_or_default();
    let mut reason = non_empty(status.reason.as_deref()).map_or(phase.clone(), str::to_owned);
    let gated = conditions
        .iter()
        .any(|c| c.type_ == "PodScheduled" && c.reason.as_deref() == Some(SCHEDULING_GATED));
    if gated {
        reason = SCHEDULING_GATED.into();
    }
    let init_spec = spec.init_containers.as_deref().unwrap_or_default();
    let total = spec.containers.len() + init_spec.iter().filter(|c| is_sidecar(c)).count();
    let init = init_pass(
        init_spec,
        status
            .init_container_statuses
            .as_deref()
            .unwrap_or_default(),
    );
    let mut tally = Tally {
        reason: init.reason.clone().unwrap_or(reason),
        restarts: init.restarts,
        last: init.last,
        ready: init.ready,
        total,
    };
    if init.reason.is_none() || condition_true(conditions, "Initialized") {
        let main = main_pass(status.container_statuses.as_deref().unwrap_or_default());
        tally.restarts = init.sidecar_restarts.saturating_add(main.restarts);
        tally.last = init.sidecar_last.max(main.last);
        tally.ready += main.ready;
        if let Some(r) = main.reason.clone() {
            tally.reason = r;
        }
        if tally.reason == "Completed" {
            tally.reason = after_completed(main, conditions).unwrap_or(tally.reason);
        }
    }
    if pod.metadata.deletion_timestamp.is_some() {
        if status.reason.as_deref() == Some(NODE_LOST) {
            tally.reason = "Unknown".into();
        } else if !matches!(phase.as_str(), "Succeeded" | "Failed") {
            tally.reason = "Terminating".into();
        }
    }
    tally
}
// --- END FEATURE: pod-row ---

fn is_init_progress(status: &str) -> bool {
    status
        .strip_prefix("Init:")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(done, all)| [done, all].iter().all(|n| n.parse::<u32>().is_ok()))
}

fn health(status: &str) -> Health {
    match status {
        "Running" => Health::Fine,
        "Completed" | "Succeeded" => Health::Done,
        s if WAITING_STATUSES.contains(&s) || is_init_progress(s) => Health::Waiting,
        _ => Health::Failing,
    }
}

// Its newest run never began, and it does not run now.
fn cannot_start(s: &ContainerStatus) -> bool {
    let ended = |s: &Option<ContainerState>| s.as_ref().and_then(|s| s.terminated.clone());
    let is_running = s.state.as_ref().is_some_and(|s| s.running.is_some());
    let newest = ended(&s.state).or_else(|| ended(&s.last_state));
    !is_running && newest.is_some_and(|t| never_started(&t))
}

fn last_run(s: &ContainerStatus) -> Option<String> {
    let t = s.last_state.as_ref()?.terminated.as_ref()?;
    let text = match non_empty(t.reason.as_deref()) {
        Some(reason) => format!("Terminated · {reason} · exit code {}", t.exit_code),
        None => format!("Terminated · exit code {}", t.exit_code),
    };
    Some(cut_text(&text))
}

fn containers(spec: &[Container], statuses: &[ContainerStatus]) -> Vec<ContainerRow> {
    spec.iter()
        .map(|c| {
            let status = statuses.iter().find(|s| s.name == c.name);
            ContainerRow {
                name: bounded(&c.name),
                image: told_name(c.image.as_deref().unwrap_or(NONE)),
                restarts: status.map_or(0, |s| s.restart_count),
                ready: status.is_some_and(|s| s.ready),
                last_run: status.and_then(last_run),
                cannot_start: status.is_some_and(cannot_start),
            }
        })
        .collect()
}

// Not marked: the pods of a node or of an account are found by it.
fn or_none(s: Option<&str>) -> String {
    bounded(non_empty(s).unwrap_or(NONE))
}

impl From<&Pod> for PodRow {
    fn from(pod: &Pod) -> Self {
        let (spec, status) = (pod.spec.clone().unwrap_or_default(), pod.status.clone());
        let status = status.unwrap_or_default();
        let tally = tally(pod, &spec, &status);
        let status_text = cut_text(&tally.reason);
        Self {
            namespace: bounded(pod.metadata.namespace.as_deref().unwrap_or_default()),
            name: bounded(pod.metadata.name.as_deref().unwrap_or_default()),
            ready: format!("{}/{}", tally.ready, tally.total),
            health: health(&status_text),
            status: status_text,
            restarts: tally.restarts,
            last_restart: tally.last,
            created: pod.metadata.creation_timestamp.as_ref().map(|t| t.0),
            node: or_none(spec.node_name.as_deref()),
            account: or_none(spec.service_account_name.as_deref()),
            ip: cut_text(non_empty(status.pod_ip.as_deref()).unwrap_or(NONE)),
            containers: containers(
                &spec.containers,
                status.container_statuses.as_deref().unwrap_or_default(),
            ),
            labels: bounded_labels(pod.metadata.labels.as_ref()),
        }
    }
}

// What the store keeps of a watched pod: everything the rules, the Analysis reports and
// `PodRow::from` read, and none of the fields that can be huge or secret-bearing (annotations,
// env values, command, probes, hooks, volumes). Of these only three facts stay, all without a
// value: that the pod is a static one, that it has an emptyDir, and the names of the ConfigMaps
// and claims it uses.
// Owner references stay: a Job's describe finds its pods by them, and they are small.
pub fn slim(pod: &Pod) -> Pod {
    let used = used_volumes(pod);
    let mut pod = pod.clone();
    let meta = &mut pod.metadata;
    // The labels stay: a Service finds its pods by them.
    let mirror = |a: &BTreeMap<String, String>| a.contains_key(MIRROR_ANNOTATION);
    let mirrored = meta.annotations.as_ref().is_some_and(mirror);
    meta.annotations = mirrored.then(|| [(MIRROR_ANNOTATION.to_owned(), String::new())].into());
    if let Some(spec) = pod.spec.as_mut() {
        let mut volumes = spec.volumes.iter().flatten();
        let local = volumes.any(|v| v.empty_dir.is_some()).then(|| Volume {
            empty_dir: Some(EmptyDirVolumeSource::default()),
            ..Volume::default()
        });
        let kept: Vec<Volume> = local.into_iter().chain(used).collect();
        spec.volumes = (!kept.is_empty()).then_some(kept);
        spec.ephemeral_containers = None;
        let all = spec.containers.iter_mut();
        for c in all.chain(spec.init_containers.iter_mut().flatten()) {
            (c.env, c.env_from, c.command, c.args) = (None, None, None, None);
            (c.volume_mounts, c.lifecycle) = (None, None);
            c.ports = slim_ports(c);
            (c.liveness_probe, c.readiness_probe, c.startup_probe) = (None, None, None);
        }
    }
    pod
}

// The one that a forward leads to, and those that a Service can find by name.
fn slim_ports(c: &Container) -> Option<Vec<ContainerPort>> {
    let mut first = first_port(c);
    let ports = c.ports.iter().flatten().filter(|p| {
        let is_first = is_tcp(p) && first.take_if(|n| *n == p.container_port).is_some();
        is_first || p.name.is_some()
    });
    let slim = |p: &ContainerPort| ContainerPort {
        container_port: p.container_port,
        name: p.name.clone(),
        protocol: p.protocol.clone(),
        ..ContainerPort::default()
    };
    let kept: Vec<_> = ports.map(slim).collect();
    (!kept.is_empty()).then_some(kept)
}

fn is_tcp(p: &ContainerPort) -> bool {
    p.protocol.as_deref().is_none_or(|p| p == TCP)
}

// The first one that a forward can lead to: it carries TCP only.
pub fn first_port(c: &Container) -> Option<i32> {
    let mut ports = c.ports.iter().flatten();
    ports.find(|p| is_tcp(p)).map(|p| p.container_port)
}

pub async fn list_pods(
    client: &Client,
    ns: Option<&str>,
    now: Timestamp,
) -> Result<(Vec<PodRow>, PodGroups)> {
    let (mut rows, mut groups) = (Vec::new(), PodGroups::default());
    for_each_page(&scoped_api::<Pod>(client, ns), |page| {
        rows.extend(page.iter().map(PodRow::from));
        groups.add(page, now);
    })
    .await
    .with_context(|| format!("list pods in {}", pod_scope(ns)))?;
    rows.sort_by(|a, b| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name)));
    Ok((rows, groups))
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::api::core::v1::{ContainerStateRunning, ContainerStateWaiting};
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;

    fn at(secs: i64) -> Timestamp {
        Timestamp::from_second(secs).unwrap()
    }

    fn running() -> ContainerState {
        ContainerState {
            running: Some(ContainerStateRunning::default()),
            ..ContainerState::default()
        }
    }

    fn waiting(reason: &str) -> ContainerState {
        ContainerState {
            waiting: Some(ContainerStateWaiting {
                reason: Some(reason.into()),
                ..ContainerStateWaiting::default()
            }),
            ..ContainerState::default()
        }
    }

    fn terminated(reason: &str, exit_code: i32, finished: i64) -> ContainerState {
        ContainerState {
            terminated: Some(ContainerStateTerminated {
                reason: Some(reason.into()),
                exit_code,
                finished_at: Some(Time(at(finished))),
                ..ContainerStateTerminated::default()
            }),
            ..ContainerState::default()
        }
    }

    fn container(name: &str, state: ContainerState, ready: bool) -> ContainerStatus {
        ContainerStatus {
            name: name.into(),
            state: Some(state),
            ready,
            ..ContainerStatus::default()
        }
    }

    // One busybox container, phase as given, statuses as given.
    fn pod(phase: &str, statuses: Vec<ContainerStatus>) -> Pod {
        let mut pod = Pod::default();
        pod.metadata.namespace = Some("demo".into());
        pod.metadata.name = Some("api".into());
        pod.spec = Some(PodSpec {
            containers: vec![Container {
                name: "api".into(),
                image: Some("busybox:1.36.1".into()),
                ..Container::default()
            }],
            node_name: Some("k8rs-control-plane".into()),
            ..PodSpec::default()
        });
        pod.status = Some(PodStatus {
            phase: Some(phase.into()),
            container_statuses: Some(statuses),
            ..PodStatus::default()
        });
        pod
    }

    fn row(pod: &Pod) -> (String, String, Health) {
        let row = PodRow::from(pod);
        (row.ready, row.status, row.health)
    }

    #[test]
    fn running_pod_is_ready_and_fine() {
        let pod = pod("Running", vec![container("api", running(), true)]);
        assert_eq!(row(&pod), ("1/1".into(), "Running".into(), Health::Fine));
        let r = PodRow::from(&pod);
        assert_eq!(
            (r.namespace.as_str(), r.node.as_str(), r.ip.as_str()),
            ("demo", "k8rs-control-plane", "<none>")
        );
        assert_eq!(r.containers[0].image, "busybox:1.36.1");
    }

    #[test]
    fn crash_loop_shows_the_waiting_reason_and_the_last_restart() {
        let mut c = container("api", waiting("CrashLoopBackOff"), false);
        c.restart_count = 5;
        c.last_state = Some(terminated("Error", 1, 100));
        let r = PodRow::from(&pod("Running", vec![c]));
        assert_eq!(
            (r.ready.as_str(), r.status.as_str()),
            ("0/1", "CrashLoopBackOff")
        );
        assert_eq!(r.health, Health::Failing);
        assert_eq!((r.restarts, r.last_restart), (5, Some(at(100))));
        let last = r.containers[0].last_run.as_deref();
        assert_eq!(last, Some("Terminated · Error · exit code 1"));
    }

    #[test]
    fn a_container_between_restarts_shows_its_terminated_reason() {
        let c = container("api", terminated("Error", 1, 100), false);
        assert_eq!(
            row(&pod("Running", vec![c])),
            ("0/1".into(), "Error".into(), Health::Failing)
        );
        let mut no_reason = container("api", terminated("", 137, 100), false);
        no_reason
            .state
            .as_mut()
            .unwrap()
            .terminated
            .as_mut()
            .unwrap()
            .signal = Some(9);
        assert_eq!(row(&pod("Running", vec![no_reason])).1, "Signal:9");
    }

    #[test]
    fn unscheduled_pod_is_pending_and_waiting() {
        let mut p = pod("Pending", vec![]);
        p.spec.as_mut().unwrap().node_name = None;
        assert_eq!(row(&p), ("0/1".into(), "Pending".into(), Health::Waiting));
        let r = PodRow::from(&p);
        assert_eq!((r.node.as_str(), r.containers[0].restarts), ("<none>", 0));
        assert_eq!(r.containers[0].last_run, None);
    }

    #[test]
    fn finished_job_pod_is_completed_and_done() {
        let c = container("api", terminated("Completed", 0, 100), false);
        let p = pod("Succeeded", vec![c]);
        assert_eq!(row(&p), ("0/1".into(), "Completed".into(), Health::Done));
        assert_eq!(PodRow::from(&p).last_restart, None);
    }

    #[test]
    fn completed_with_a_running_container_is_not_ready_without_the_ready_condition() {
        let mut p = pod(
            "Running",
            vec![
                container("api", terminated("Completed", 0, 100), false),
                container("side", running(), true),
            ],
        );
        assert_eq!(row(&p).1, "NotReady");
        p.status.as_mut().unwrap().conditions = Some(vec![PodCondition {
            type_: "Ready".into(),
            status: "True".into(),
            ..PodCondition::default()
        }]);
        assert_eq!(row(&p).1, "Running");
    }

    #[test]
    fn deleted_pod_is_terminating_or_unknown_when_its_node_is_lost() {
        let mut p = pod("Running", vec![container("api", running(), true)]);
        p.metadata.deletion_timestamp = Some(Time(at(0)));
        assert_eq!(row(&p).1, "Terminating");
        assert_eq!(row(&p).2, Health::Waiting);
        p.status.as_mut().unwrap().reason = Some(NODE_LOST.into());
        assert_eq!(row(&p).1, "Unknown");
        let mut done = pod(
            "Succeeded",
            vec![container("api", terminated("Completed", 0, 1), false)],
        );
        done.metadata.deletion_timestamp = Some(Time(at(0)));
        assert_eq!(row(&done).1, "Completed");
    }

    fn with_init(mut p: Pod, init: Vec<ContainerStatus>, sidecar: bool) -> Pod {
        let spec = p.spec.as_mut().unwrap();
        spec.init_containers = Some(
            init.iter()
                .map(|c| Container {
                    name: c.name.clone(),
                    restart_policy: sidecar.then(|| SIDECAR_POLICY.into()),
                    ..Container::default()
                })
                .collect(),
        );
        p.status.as_mut().unwrap().init_container_statuses = Some(init);
        p
    }

    #[test]
    fn init_containers_report_progress_or_their_failure() {
        let starting = ContainerState::default();
        let p = with_init(
            pod("Pending", vec![]),
            vec![container("setup", starting, false)],
            false,
        );
        assert_eq!(row(&p), ("0/1".into(), "Init:0/1".into(), Health::Waiting));
        let failed = container("setup", terminated("Error", 1, 5), false);
        let p = with_init(pod("Pending", vec![]), vec![failed], false);
        assert_eq!(
            row(&p),
            ("0/1".into(), "Init:Error".into(), Health::Failing)
        );
        let backoff = container("setup", waiting("CrashLoopBackOff"), false);
        let p = with_init(pod("Pending", vec![]), vec![backoff], false);
        assert_eq!(row(&p).1, "Init:CrashLoopBackOff");
    }

    #[test]
    fn a_started_sidecar_counts_as_a_container() {
        let mut side = container("proxy", running(), true);
        side.started = Some(true);
        side.restart_count = 2;
        let p = with_init(
            pod("Running", vec![container("api", running(), true)]),
            vec![side],
            true,
        );
        let r = PodRow::from(&p);
        assert_eq!(
            (r.ready.as_str(), r.status.as_str(), r.restarts),
            ("2/2", "Running", 2)
        );
    }

    #[test]
    fn api_text_loses_control_characters() {
        let mut p = pod(
            "Running",
            vec![container("api", waiting("Crash\x1b[2JLoop"), false)],
        );
        p.metadata.name = Some("evil\x1b]0;x\x07pod".into());
        p.metadata.namespace = Some("ns\nx".into());
        let r = PodRow::from(&p);
        assert_eq!(
            (r.name.as_str(), r.namespace.as_str()),
            ("evil]0;xpod", "nsx")
        );
        assert_eq!(r.status, "Crash[2JLoop");
    }

    #[test]
    fn slim_keeps_no_probe_hook_or_ephemeral_container_value() {
        use k8s_openapi::serde_json;
        const SECRET: &str = "dummy-value-k8rs";
        let get = serde_json::json!({"httpGet": {"port": 80, "httpHeaders": [{"name": "A", "value": SECRET}]}});
        let container = serde_json::json!({
            "name": "c", "env": [{"name": "A", "value": SECRET}],
            "livenessProbe": get.clone(), "readinessProbe": get.clone(), "startupProbe": get.clone(),
            "lifecycle": {"postStart": get.clone(), "preStop": get}
        });
        let p: Pod = serde_json::from_value(serde_json::json!({"spec": {
            "containers": [container.clone()], "initContainers": [container.clone()],
            "ephemeralContainers": [container]
        }}))
        .unwrap();
        let kept = serde_json::to_string(&slim(&p)).unwrap();
        assert!(!kept.contains(SECRET), "{kept}");
    }

    #[test]
    fn slim_keeps_the_first_tcp_port_and_those_with_a_name() {
        use k8s_openapi::serde_json;
        let p: Pod = serde_json::from_value(serde_json::json!({"spec": {"containers": [
            {"name": "a", "ports": [
                {"containerPort": 53, "protocol": "UDP", "name": "dns"},
                {"containerPort": 80, "protocol": "TCP", "name": "http", "hostPort": 8080},
                {"containerPort": 443}]},
            {"name": "b", "ports": [{"containerPort": 9, "protocol": "SCTP"}]}]}}))
        .unwrap();
        let kept = slim(&p).spec.unwrap().containers;
        let first = kept[0]
            .ports
            .as_ref()
            .map(|p| serde_json::to_value(p).unwrap());
        let named = serde_json::json!([
            {"containerPort": 53, "protocol": "UDP", "name": "dns"},
            {"containerPort": 80, "protocol": "TCP", "name": "http"}]);
        assert_eq!(first, Some(named));
        assert_eq!(first_port(&kept[0]), Some(80));
        assert!(kept[1].ports.is_none());
    }

    #[test]
    fn slim_drops_the_bulk_and_keeps_what_the_row_and_rules_read() {
        let mut p = pod("Running", vec![container("api", running(), true)]);
        p.metadata
            .annotations
            .get_or_insert_default()
            .insert("big".into(), "x".repeat(100_000));
        let c = &mut p.spec.as_mut().unwrap().containers[0];
        c.command = Some(vec!["sh".into(); 100]);
        c.env = Some(vec![Default::default()]);
        let slim = slim(&p);
        assert!(slim.metadata.annotations.is_none());
        let c = &slim.spec.as_ref().unwrap().containers[0];
        assert!(c.command.is_none() && c.env.is_none());
        assert_eq!(PodRow::from(&slim), PodRow::from(&p));
    }

    #[test]
    fn slim_keeps_that_a_pod_is_static_and_has_an_empty_dir_but_no_value() {
        use k8s_openapi::serde_json;
        let mut p = pod("Running", vec![container("api", running(), true)]);
        p.metadata.annotations = Some(
            [(MIRROR_ANNOTATION, "hash"), ("other", "x")]
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .into(),
        );
        p.spec.as_mut().unwrap().volumes = serde_json::from_value(serde_json::json!([
            {"name": "s", "secret": {"secretName": "token"}},
            {"name": "tmp", "emptyDir": {"medium": "Memory"}}]))
        .unwrap();
        let kept = slim(&p);
        let annotations = [(MIRROR_ANNOTATION.to_owned(), String::new())].into();
        assert_eq!(kept.metadata.annotations, Some(annotations));
        let volumes = serde_json::to_value(kept.spec.unwrap().volumes).unwrap();
        assert_eq!(volumes, serde_json::json!([{"name": "", "emptyDir": {}}]));
    }

    #[test]
    fn slim_keeps_the_labels_a_service_finds_its_pods_by() {
        let mut p = pod("Running", vec![container("api", running(), true)]);
        p.metadata.labels = Some([("app".to_owned(), "web".to_owned())].into());
        assert_eq!(slim(&p).metadata.labels, p.metadata.labels);
    }

    #[test]
    fn a_row_keeps_the_longest_label_whole_and_drops_control_characters() {
        let key = format!("{}/{}", "d".repeat(253), "k".repeat(63));
        let value = "v".repeat(63);
        let mut p = pod("Running", vec![container("api", running(), true)]);
        p.metadata.labels = Some(
            [
                (key.clone(), value.clone()),
                ("a\u{1b}[2J".into(), "b\u{7}".into()),
                ("big".into(), "x".repeat(1000)),
            ]
            .into(),
        );
        let row = PodRow::from(&slim(&p));
        assert_eq!(row.labels.get(&key), Some(&value));
        assert_eq!(row.labels.get("a[2J").map(String::as_str), Some("b"));
        assert_eq!(row.labels.get("big").map(String::len), Some(400));
    }

    #[test]
    fn a_row_names_the_account_the_pod_runs_as_cleaned_and_cut() {
        let long = "x".repeat(1000);
        for (given, want) in [
            // A static pod, for which the API server fills none in.
            (None, "<none>"),
            (Some(""), "<none>"),
            (Some("limited"), "limited"),
            (Some("a\u{1b}[2Jb\u{7}"), "a[2Jb"),
            (Some(long.as_str()), &long[..400]),
        ] {
            let mut p = pod("Running", vec![container("api", running(), true)]);
            p.spec.as_mut().unwrap().service_account_name = given.map(Into::into);
            assert_eq!(PodRow::from(&slim(&p)).account, want);
        }
    }

    #[test]
    fn slim_keeps_the_owner_references_a_job_finds_its_pods_by() {
        let mut p = pod("Running", vec![container("api", running(), true)]);
        let owner = k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference {
            uid: "u1".into(),
            controller: Some(true),
            ..Default::default()
        };
        p.metadata.owner_references = Some(vec![owner.clone()]);
        assert_eq!(slim(&p).metadata.owner_references, Some(vec![owner]));
    }

    #[test]
    fn restart_counts_saturate_instead_of_overflowing() {
        let mut a = container("a", running(), true);
        let mut b = container("b", running(), true);
        (a.restart_count, b.restart_count) = (i32::MAX, i32::MAX);
        let mut side = container("proxy", running(), true);
        side.started = Some(true);
        side.restart_count = i32::MAX;
        let p = with_init(pod("Running", vec![a, b]), vec![side], true);
        assert_eq!(PodRow::from(&p).restarts, i32::MAX);
    }

    #[test]
    fn long_image_and_status_text_is_cut() {
        let huge = format!("\x1b[2J{}", "X".repeat(5000));
        let mut c = container("api", waiting(&huge), false);
        c.image = huge.clone();
        let mut p = pod("Running", vec![c]);
        p.spec.as_mut().unwrap().containers[0].image = Some(huge);
        let r = PodRow::from(&p);
        assert!(r.status.chars().count() <= 400, "{}", r.status.len());
        assert!(r.containers[0].image.chars().count() <= 400);
    }
}
