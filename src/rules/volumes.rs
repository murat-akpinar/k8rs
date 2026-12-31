use k8s_openapi::api::core::v1::{ContainerStatus, Event as CoreEvent, Pod, PodStatus};
use k8s_openapi::jiff::{SignedDuration, Timestamp};

use super::{
    Diagnosis, Finding, STARTING_REASONS, Severity, event_message, missing_object, pod_finding,
};
use crate::k8s::{bounded, bounded_message, event_time};

const ATTACH_FAILED: &str = "FailedAttachVolume";
const VOLUME_REASONS: [&str; 3] = [ATTACH_FAILED, "FailedMount", "FailedMapVolume"];
// As long as a Deployment waits by default before it says that its rollout does not progress.
const SLOW_START_AFTER: SignedDuration = SignedDuration::from_mins(10);
// The kubelet tries again after 2 minutes at most, but may report only every fifth minute.
const MOUNT_QUIET_AFTER: SignedDuration = SignedDuration::from_mins(10);
const MULTI_ATTACH: &str = "Multi-Attach";
const ONE_VOLUME: &str = "for volume \"";
const ALL_VOLUMES: &str = "unmounted volumes=[";
const TIMED_OUT: &str = "timed out waiting for the condition";

pub fn is_volume_event(e: &CoreEvent) -> bool {
    let reason = e.reason.as_deref();
    e.involved_object.kind.as_deref() == Some("Pod")
        && reason.is_some_and(|r| VOLUME_REASONS.contains(&r))
}

// --- START FEATURE: volume-rules ---
// The kubelet reports a deleted Secret of a running pod too, so an event counts only while the pod
// has no sandbox (it is made after the volumes) and nothing of the pod stopped after the event.
pub(super) fn volume_finding(pod: &Pod, events: &[&CoreEvent], now: Timestamp) -> Option<Finding> {
    let status = pod.status.as_ref()?;
    let runs = |cs: &ContainerStatus| cs.state.as_ref().is_some_and(|s| s.running.is_some());
    if !is_starting(pod, status)
        || statuses(status).any(runs)
        || sandbox_ready(status) == Some(true)
    {
        return None;
    }
    let stopped = last_stop(status);
    let current = events
        .iter()
        .filter(|e| is_volume_event(e) && event_time(e) >= stopped)
        .filter(|e| quiet_at(e).is_none_or(|t| t > now));
    let newest = current.max_by_key(|e| (detail(e), event_time(e)))?;
    let node = pod.spec.as_ref().and_then(|s| s.node_name.as_deref());
    let d = Diagnosis {
        severity: Severity::Error,
        status: newest.reason.clone().unwrap_or_default(),
        why: volume_sentence(newest, node.map(bounded).as_deref()),
        describe: true,
    };
    Some(pod_finding(pod, d, None))
}

// Kubernetes does not repeat it, so its age says nothing.
pub fn is_reported_once(e: &CoreEvent) -> bool {
    let message = e.message.as_deref();
    is_volume_event(e) && message.is_some_and(|m| m.starts_with(MULTI_ATTACH))
}

// When a failure that was not reported again counts as solved.
pub(super) fn quiet_at(e: &CoreEvent) -> Option<Timestamp> {
    let last = event_time(e).filter(|_| !is_reported_once(e))?;
    last.checked_add(MOUNT_QUIET_AFTER).ok()
}

// An old kubelet sums up every two minutes which volumes it waits for; that must not hide the cause.
fn detail(e: &CoreEvent) -> u8 {
    match e.message.as_deref() {
        Some(m) if m.contains(ONE_VOLUME) => 2,
        Some(m) if m.contains(ALL_VOLUMES) => 1 + u8::from(!m.contains(TIMED_OUT)),
        _ => 0,
    }
}

// (volumes, cause). A message names one as `for volume "x"`, or all that are missing as
// `unmounted volumes=[x y], …: cause`.
fn split_message(message: &str) -> Option<(String, &str)> {
    if let Some((_, rest)) = message.split_once(ONE_VOLUME) {
        let (name, cause) = rest.split_once('"')?;
        return Some((
            format!("volume {name}"),
            cause.trim_start_matches([' ', ':']),
        ));
    }
    let (names, rest) = message.split_once(ALL_VOLUMES)?.1.split_once(']')?;
    let cause = rest.rsplit_once("]: ").map_or("", |(_, cause)| cause);
    let names: Vec<&str> = names.split_whitespace().collect();
    let noun = if names.len() == 1 {
        "volume"
    } else {
        "volumes"
    };
    Some((format!("{noun} {}", names.join(", ")), cause))
}

fn volume_sentence(e: &CoreEvent, node: Option<&str>) -> String {
    let first_line = event_message(e).and_then(|m| m.lines().next());
    let line = bounded_message(first_line);
    let (volume, cause) = split_message(&line).map_or_else(
        || ("a volume".to_owned(), line.as_str()),
        |(v, cause)| (format!("the {v}"), cause),
    );
    let cause = missing_object(cause).unwrap_or_else(|| cause.to_owned());
    let cause = if cause.is_empty() {
        cause
    } else {
        format!(": {cause}")
    };
    if line.starts_with(MULTI_ATTACH) {
        let waits = node.map_or_else(String::new, |n| format!("; node {n} waits for it"));
        return format!("{volume} is still attached to another node{waits}{cause}");
    }
    let verb = if e.reason.as_deref() == Some(ATTACH_FAILED) {
        "attached"
    } else {
        "mounted"
    };
    let node = node.map_or_else(String::new, |n| format!(" (node {n})"));
    format!("{volume} cannot be {verb}{cause}{node}")
}
// --- END FEATURE: volume-rules ---

// None on a cluster older than the condition.
fn sandbox_ready(status: &PodStatus) -> Option<bool> {
    let mut all = status.conditions.iter().flatten();
    let ready = all.find(|c| c.type_ == "PodReadyToStartContainers")?;
    Some(ready.status == "True")
}

fn statuses(status: &PodStatus) -> impl Iterator<Item = &ContainerStatus> {
    let init = status.init_container_statuses.iter().flatten();
    init.chain(status.container_statuses.iter().flatten())
}

// No init container is at work, and no container waits for anything but its start. A sidecar is an
// init container that never ends.
fn is_starting(pod: &Pod, status: &PodStatus) -> bool {
    let spec = pod.spec.as_ref();
    let inits = || {
        spec.and_then(|s| s.init_containers.as_ref())
            .into_iter()
            .flatten()
    };
    let sidecar = |name: &str| {
        inits().any(|c| c.name == name && c.restart_policy.as_deref() == Some("Always"))
    };
    let mut init = status.init_container_statuses.iter().flatten();
    let at_work =
        init.any(|cs| cs.state.as_ref().is_some_and(|s| s.running.is_some()) && !sidecar(&cs.name));
    let ended = matches!(status.phase.as_deref(), Some("Succeeded" | "Failed"));
    pod.metadata.deletion_timestamp.is_none()
        && !ended
        && !at_work
        && statuses(status)
            .filter_map(waiting_reason)
            .all(|r| STARTING_REASONS.contains(&r))
}

fn waiting_reason(cs: &ContainerStatus) -> Option<&str> {
    cs.state.as_ref()?.waiting.as_ref()?.reason.as_deref()
}

fn last_stop(status: &PodStatus) -> Option<Timestamp> {
    statuses(status)
        .flat_map(|cs| [&cs.state, &cs.last_state])
        .filter_map(|s| s.as_ref()?.terminated.as_ref()?.finished_at.as_ref())
        .map(|t| t.0)
        .max()
}

// The reason a container of a starting pod waits with, and when that has lasted SLOW_START_AFTER.
// A container has no start of its waiting, so the last thing that changed in the pod stands for it.
fn slow_start(pod: &Pod) -> Option<(&str, Timestamp)> {
    let status = pod.status.as_ref().filter(|s| is_starting(pod, s))?;
    let reason = statuses(status).find_map(waiting_reason)?;
    let changes = status.conditions.iter().flatten();
    let changed = changes.filter_map(|c| Some(c.last_transition_time.as_ref()?.0));
    let since = changed.chain(last_stop(status)).max()?;
    Some((reason, since.checked_add(SLOW_START_AFTER).ok()?))
}

pub(super) fn slow_start_deadline(pod: &Pod) -> Option<Timestamp> {
    slow_start(pod).map(|(_, due)| due)
}

fn sidecar_not_started(status: &PodStatus) -> bool {
    let mut init = status.init_container_statuses.iter().flatten();
    init.any(|cs| {
        cs.state.as_ref().is_some_and(|s| s.running.is_some()) && cs.started != Some(true)
    })
}

pub(super) fn slow_start_diagnosis(pod: &Pod, now: Timestamp) -> Option<Diagnosis> {
    let (reason, _) = slow_start(pod).filter(|(_, due)| *due <= now)?;
    let status = pod.status.as_ref()?;
    let tail = match sandbox_ready(status) {
        Some(false) => "; its volumes or its network are not ready yet",
        // The other containers wait for a sidecar's startup probe, not for an image.
        Some(true) if sidecar_not_started(status) => "",
        Some(true) => "; its image may still be downloading",
        None => "",
    };
    let minutes = SLOW_START_AFTER.as_mins();
    Some(Diagnosis {
        severity: Severity::Warn,
        status: reason.to_owned(),
        why: format!("it has been starting for over {minutes} minutes{tail}"),
        describe: true,
    })
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use k8s_openapi::serde_json::{Value, from_str, from_value, json};

    fn read(path: &str) -> Value {
        let path = format!("{}/tests/fixtures/{path}.json", env!("CARGO_MANIFEST_DIR"));
        from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn pod(name: &str, change: impl FnOnce(&mut Value)) -> Pod {
        let mut v = read(&format!("pods/{name}"));
        change(&mut v);
        from_value(v).unwrap()
    }

    fn events(name: &str) -> Vec<CoreEvent> {
        from_value(read(&format!("events/{name}"))["items"].clone()).unwrap()
    }

    fn at(ts: &str) -> Timestamp {
        ts.parse().unwrap()
    }

    fn event_of(pod: &Pod, reason: &str, message: &str, last: &str) -> CoreEvent {
        from_value(json!({
            "metadata": {"name": "e"}, "type": "Warning", "reason": reason, "message": message,
            "lastTimestamp": last,
            "involvedObject": {"kind": "Pod", "name": pod.metadata.name,
                "namespace": "lab", "uid": pod.metadata.uid}
        }))
        .unwrap()
    }

    fn found(pod: &Pod, events: &[CoreEvent], now: &str) -> Vec<Finding> {
        let sources = Sources {
            pods: std::slice::from_ref(pod),
            events,
            ..Default::default()
        };
        problems(&sources, at(now)).findings
    }

    fn whys(f: &[Finding]) -> Vec<(&str, &str)> {
        f.iter()
            .map(|f| (f.status.as_str(), f.why.as_str()))
            .collect()
    }

    // bad-volume.json was made at 07:56:20 and its last FailedMount is of 07:56:52.
    const SOON: &str = "2026-12-26T07:57:00Z";
    const SOON_AFTER_REBOOT: &str = "2026-12-26T08:00:00Z";
    const LATE: &str = "2026-12-26T08:30:00Z";
    const MISSING_SECRET: &str = "the volume settings cannot be mounted: the Secret no-such-secret does not exist (node k8rs-control-plane)";
    const SECRET_LEFT: &str = "the volume settings cannot be mounted: the Secret k8rs-tmp does not exist (node k8rs-control-plane)";

    #[test]
    fn a_volume_that_cannot_be_mounted_is_one_error_with_volume_cause_and_node() {
        let bad = pod("bad-volume", |_| {});
        for now in [SOON, "2026-12-26T08:06:51Z"] {
            let f = found(&bad, &events("bad-volume"), now);
            assert_eq!(whys(&f), [("FailedMount", MISSING_SECRET)], "{now}");
            assert_eq!(
                (f[0].severity, f[0].kind, f[0].name.as_str()),
                (Severity::Error, Kind::Pod, "bad-volume")
            );
            assert_eq!(f[0].commands, ["kubectl describe pod bad-volume -n lab"]);
        }
    }

    #[test]
    fn after_a_node_restart_the_missing_volume_replaces_the_old_exit() {
        let rebooted = pod("rebooted", |_| {});
        let f = found(&rebooted, &events("rebooted"), SOON_AFTER_REBOOT);
        assert_eq!(whys(&f), [("FailedMount", SECRET_LEFT)]);
        let mut old = events("rebooted");
        old.truncate(1);
        let f = found(&rebooted, &old, SOON_AFTER_REBOOT);
        assert_eq!(f[0].status, "Error", "the event is older than the stop");
    }

    #[test]
    fn each_message_of_kubernetes_names_its_volume() {
        let moved = pod("bad-volume", |v| v["spec"]["nodeName"] = "worker-2".into());
        let cases = [
            (
                "FailedAttachVolume",
                "Multi-Attach error for volume \"pvc-1a2b\" Volume is already used by pod(s) db-1",
                "the volume pvc-1a2b is still attached to another node; node worker-2 waits for it: Volume is already used by pod(s) db-1",
            ),
            (
                "FailedAttachVolume",
                "AttachVolume.Attach failed for volume \"pvc-1a2b\" : rpc error: disk not found",
                "the volume pvc-1a2b cannot be attached: rpc error: disk not found (node worker-2)",
            ),
            (
                "FailedMapVolume",
                "MapVolume.SetUpDevice failed for volume \"raw\" : no such device",
                "the volume raw cannot be mounted: no such device (node worker-2)",
            ),
            (
                "FailedMount",
                "(combined from similar events): the kubelet names no volume here",
                "a volume cannot be mounted: the kubelet names no volume here (node worker-2)",
            ),
            (
                "FailedMount",
                "MountVolume.SetUp failed for volume \"cfg\" : configmap \"app\" not found",
                "the volume cfg cannot be mounted: the ConfigMap app does not exist (node worker-2)",
            ),
            (
                "FailedMount",
                "Unable to attach or mount volumes: unmounted volumes=[data logs], unattached volumes=[], failed to process volumes=[]: error processing PVC lab/data: not bound",
                "the volumes data, logs cannot be mounted: error processing PVC lab/data: not bound (node worker-2)",
            ),
            (
                "FailedMount",
                "something new\nMounting arguments: -o password=dummy",
                "a volume cannot be mounted: something new (node worker-2)",
            ),
            (
                "FailedMount",
                "MountVolume.MountDevice failed for volume \"v\" : rpc error: an error (exit status 1) occurred while running ceph-fuse args: [/m -o secret=dummy] stderr: timed out",
                "the volume v cannot be mounted: rpc error: an error (exit status 1) occurred while running ceph-fuse args: […] stderr: timed out (node worker-2)",
            ),
            (
                "FailedMount",
                "",
                "a volume cannot be mounted (node worker-2)",
            ),
        ];
        for (reason, message, want) in cases {
            let e = event_of(&moved, reason, message, "2026-12-26T07:56:30Z");
            assert_eq!(whys(&found(&moved, &[e], SOON)), [(reason, want)]);
        }
        let nowhere = pod("bad-volume", |v| v["spec"]["nodeName"] = Value::Null);
        let e = event_of(&nowhere, "FailedMount", "", "2026-12-26T07:56:30Z");
        assert_eq!(
            found(&nowhere, &[e], SOON)[0].why,
            "a volume cannot be mounted"
        );
    }

    #[test]
    fn the_newest_event_that_names_a_volume_wins() {
        let bad = pod("bad-volume", |_| {});
        let named = |v: &str| format!("MountVolume.SetUp failed for volume \"{v}\" : boom");
        let all = [
            event_of(&bad, "FailedMount", &named("new"), "2026-12-26T07:56:40Z"),
            event_of(&bad, "FailedMount", &named("old"), "2026-12-26T07:56:30Z"),
            event_of(&bad, "FailedMount", "no name", "2026-12-26T07:56:50Z"),
        ];
        let f = found(&bad, &all, SOON);
        assert_eq!(f.len(), 1);
        assert!(f[0].why.starts_with("the volume new "), "{}", f[0].why);
    }

    const HELD: &str =
        "Multi-Attach error for volume \"pvc-1\" Volume is already used by pod(s) db-1";

    #[test]
    fn the_cause_outlives_the_time_out_an_old_kubelet_reports_after_it() {
        let bad = pod("bad-volume", |_| {});
        let summary = "Unable to attach or mount volumes: unmounted volumes=[data], unattached volumes=[data]: timed out waiting for the condition";
        let all = [
            event_of(&bad, "FailedAttachVolume", HELD, "2026-12-26T07:56:30Z"),
            event_of(&bad, "FailedMount", summary, "2026-12-26T07:56:50Z"),
        ];
        assert_eq!(found(&bad, &all, SOON)[0].status, "FailedAttachVolume");
    }

    #[test]
    fn a_newer_failure_with_its_own_cause_beats_a_multi_attach() {
        let bad = pod("bad-volume", |_| {});
        let summary = "Unable to attach or mount volumes: unmounted volumes=[logs], unattached volumes=[data logs]: error processing PVC lab/logs: PVC is being deleted";
        let all = [
            event_of(&bad, "FailedAttachVolume", HELD, "2026-12-26T07:56:30Z"),
            event_of(&bad, "FailedMount", summary, "2026-12-26T07:56:50Z"),
        ];
        assert_eq!(
            whys(&found(&bad, &all, SOON)),
            [(
                "FailedMount",
                "the volume logs cannot be mounted: error processing PVC lab/logs: PVC is being deleted (node k8rs-control-plane)"
            )]
        );
    }

    #[test]
    fn a_sidecar_that_has_not_started_is_not_called_a_download() {
        let why = |started: bool| {
            let held = pod("bad-volume", |v| {
                v["status"]["conditions"][0]["status"] = "True".into();
                v["spec"]["initContainers"] =
                    json!([{"name": "proxy", "image": "x", "restartPolicy": "Always"}]);
                let mut proxy = v["status"]["containerStatuses"][0].clone();
                proxy["name"] = "proxy".into();
                proxy["started"] = started.into();
                proxy["state"] = json!({"running": {"startedAt": "2026-12-26T07:56:30Z"}});
                v["status"]["initContainerStatuses"] = json!([proxy]);
            });
            found(&held, &[], LATE)[0].why.clone()
        };
        let slow = "it has been starting for over 10 minutes";
        assert_eq!(why(false), slow);
        assert_eq!(
            why(true),
            format!("{slow}; its image may still be downloading")
        );
    }

    // The kubelet tries again every two minutes or so; Multi-Attach is reported once.
    #[test]
    fn a_mount_failure_that_is_not_repeated_ends_after_ten_minutes_but_multi_attach_stays() {
        let bad = pod("bad-volume", |_| {});
        let all = events("bad-volume");
        let ends = "2026-12-26T08:06:52Z";
        assert_eq!(found(&bad, &all, ends)[0].status, "ContainerCreating");
        let sources = Sources {
            pods: std::slice::from_ref(&bad),
            events: &all,
            ..Default::default()
        };
        let wake = |now| problems(&sources, at(now)).next_wake;
        assert_eq!(wake("2026-12-26T08:06:30Z"), Some(at(ends)));
        assert_eq!(wake(ends), None);
        let held = event_of(&bad, "FailedAttachVolume", HELD, "2026-12-26T07:56:30Z");
        assert_eq!(found(&bad, &[held], LATE)[0].status, "FailedAttachVolume");
    }

    #[test]
    fn a_running_sidecar_or_neighbour_does_not_hide_a_slow_start() {
        let up = json!({"running": {"startedAt": "2026-12-26T07:56:30Z"}});
        let add = |v: &mut Value, statuses: &str| {
            let mut other = v["status"]["containerStatuses"][0].clone();
            other["name"] = "other".into();
            other["state"] = up.clone();
            let mut all = v["status"][statuses]
                .as_array()
                .cloned()
                .unwrap_or_default();
            all.push(other);
            v["status"][statuses] = all.into();
        };
        let sidecar = pod("bad-volume", |v| {
            add(v, "initContainerStatuses");
            v["spec"]["initContainers"] =
                json!([{"name": "other", "image": "x", "restartPolicy": "Always"}]);
        });
        let neighbour = pod("bad-volume", |v| add(v, "containerStatuses"));
        for pod in [sidecar, neighbour] {
            assert_eq!(whys(&found(&pod, &[], LATE)).len(), 1);
            assert!(found(&pod, &events("bad-volume"), SOON).is_empty());
        }
    }

    #[test]
    fn the_finding_goes_away_when_the_pod_starts() {
        let all = events("bad-volume");
        let running = pod("bad-volume", |v| {
            v["status"]["containerStatuses"][0]["state"] =
                json!({"running": {"startedAt": "2026-12-26T07:56:55Z"}});
        });
        let pulling = pod("bad-volume", |v| {
            v["status"]["conditions"][0]["status"] = "True".into();
        });
        // No condition on an old cluster: the reason tells that the volumes are there.
        let no_image = pod("bad-volume", |v| {
            v["status"]["conditions"].as_array_mut().unwrap().remove(0);
            v["status"]["containerStatuses"][0]["state"] =
                json!({"waiting": {"reason": "ErrImagePull"}});
        });
        assert!(found(&running, &all, SOON).is_empty());
        assert!(found(&pulling, &all, SOON).is_empty());
        assert_eq!(found(&no_image, &all, SOON)[0].status, "ErrImagePull");
        for phase in ["Succeeded", "Failed"] {
            let ended = pod("bad-volume", |v| v["status"]["phase"] = phase.into());
            assert!(found(&ended, &all, SOON).is_empty(), "{phase}");
            assert!(found(&ended, &[], LATE).is_empty(), "{phase}");
        }
        let leaving = pod("bad-volume", |v| {
            v["metadata"]["deletionTimestamp"] = "2026-12-26T09:00:00Z".into();
        });
        assert!(found(&leaving, &all, SOON).is_empty());
    }

    #[test]
    fn a_pod_that_is_gone_or_was_replaced_has_no_volume_finding() {
        let all = events("bad-volume");
        let sources = Sources {
            events: &all,
            ..Default::default()
        };
        assert!(problems(&sources, at(SOON)).findings.is_empty());
        let replaced = pod("bad-volume", |v| v["metadata"]["uid"] = "other".into());
        assert!(found(&replaced, &all, SOON).is_empty());
    }

    #[test]
    fn volume_text_from_the_api_is_stripped_and_cut() {
        let long = format!("x\u{1b}[2J{}", "z".repeat(5000));
        let bad = pod("bad-volume", |v| {
            v["spec"]["nodeName"] = long.clone().into()
        });
        let messages = [
            format!("MountVolume.SetUp failed for volume \"{long}\" : {long}"),
            format!("MountVolume.SetUp failed for volume \"v\" : {long}"),
        ];
        for message in messages {
            let e = event_of(&bad, "FailedMount", &message, "2026-12-26T07:56:30Z");
            let why = &found(&bad, &[e], SOON)[0].why;
            assert!(!why.contains(|c: char| c.is_control()), "{why:?}");
            assert!(why.chars().count() < 1000, "{}", why.len());
        }
        let secret =
            "MountVolume.SetUp failed for volume \"v\" : Get \"http://a/b?token=dummy\": eof";
        let e = event_of(&bad, "FailedMount", secret, "2026-12-26T07:56:30Z");
        let why = &found(&bad, &[e], SOON)[0].why;
        assert!(
            why.contains("http://a/b?…") && !why.contains("dummy"),
            "{why}"
        );
    }

    #[test]
    fn a_pod_still_starting_after_ten_minutes_is_a_warning() {
        let due = "2026-12-26T08:06:20Z";
        let bad = pod("bad-volume", |_| {});
        assert!(found(&bad, &[], "2026-12-26T08:06:19Z").is_empty());
        let f = found(&bad, &[], due);
        let volumes = "it has been starting for over 10 minutes; its volumes or its network are not ready yet";
        assert_eq!(whys(&f), [("ContainerCreating", volumes)]);
        assert_eq!(f[0].severity, Severity::Warn);
        assert_eq!(f[0].commands, ["kubectl describe pod bad-volume -n lab"]);
        let image = pod("bad-volume", |v| {
            v["status"]["conditions"][0]["status"] = "True".into();
        });
        assert_eq!(
            found(&image, &[], due)[0].why,
            "it has been starting for over 10 minutes; its image may still be downloading"
        );
        let old = pod("bad-volume", |v| {
            v["status"]["conditions"].as_array_mut().unwrap().remove(0);
        });
        assert_eq!(
            found(&old, &[], due)[0].why,
            "it has been starting for over 10 minutes"
        );
    }

    #[test]
    fn the_ten_minutes_wake_the_screen_and_start_again_after_a_stop() {
        let wake = |pod: &Pod, now: &str| {
            let sources = Sources {
                pods: std::slice::from_ref(pod),
                ..Default::default()
            };
            problems(&sources, at(now)).next_wake
        };
        let bad = pod("bad-volume", |_| {});
        // Five minutes after the start describe marks it differently.
        let settled = "2026-12-26T08:01:20Z";
        assert_eq!(wake(&bad, SOON), Some(at(settled)));
        assert_eq!(wake(&bad, settled), Some(at("2026-12-26T08:06:20Z")));
        assert_eq!(wake(&bad, "2026-12-26T08:06:20Z"), None);
        let stopped = pod("bad-volume", |v| {
            v["status"]["containerStatuses"][0]["lastState"] =
                json!({"terminated": {"exitCode": 255, "finishedAt": "2026-12-26T08:00:00Z"}});
        });
        assert_eq!(wake(&stopped, settled), Some(at("2026-12-26T08:10:00Z")));
        assert_eq!(wake(&pod("web", |_| {}), "2026-12-14T00:00:00Z"), None);
    }

    #[test]
    fn a_running_or_failed_init_container_is_not_slow_starting() {
        let with_init = |state: Value| {
            pod("bad-volume", |v| {
                let mut init = v["status"]["containerStatuses"][0].clone();
                init["name"] = "init".into();
                init["state"] = state;
                v["status"]["initContainerStatuses"] = json!([init]);
                v["status"]["containerStatuses"][0]["state"] =
                    json!({"waiting": {"reason": "PodInitializing"}});
            })
        };
        let running = with_init(json!({"running": {"startedAt": "2026-12-26T07:56:30Z"}}));
        assert!(found(&running, &[], LATE).is_empty());
        let failed = with_init(json!({"terminated": {"exitCode": 1, "reason": "Error"}}));
        assert_eq!(whys(&found(&failed, &[], LATE)).len(), 1);
        assert_eq!(found(&failed, &[], LATE)[0].status, "Error");
        let done = with_init(json!({"terminated": {"exitCode": 0,
            "finishedAt": "2026-12-26T08:00:00Z"}}));
        assert!(found(&done, &[], "2026-12-26T08:09:59Z").is_empty());
        assert_eq!(
            found(&done, &[], "2026-12-26T08:10:00Z")[0].status,
            "PodInitializing"
        );
    }
}
