use std::collections::{BTreeMap, HashMap};

use k8s_openapi::api::batch::v1::Job;
use k8s_openapi::api::core::v1::{Event as CoreEvent, Pod};
use k8s_openapi::jiff::{SignedDuration, Timestamp};

use super::{
    Finding, Kind, Replicas, Severity, ended_job_uids, event_message, namespace_flag, replicas_of,
};
use crate::k8s::{bounded, bounded_message, event_time, named_command};
use crate::owner::controller;

const FAILED_CREATE: &str = "FailedCreate";
// What the second watch of events asks for: see decision 030.
pub const CREATE_EVENTS: &str = "type=Warning,reason=FailedCreate";
// What makes pods. A CronJob gives the same reason, for a Job.
const MAKERS: [(&str, &str, &str); 5] = [
    ("apps/v1", "ReplicaSet", "kubectl describe replicaset"),
    ("apps/v1", "StatefulSet", "kubectl describe statefulset"),
    ("apps/v1", "DaemonSet", "kubectl describe daemonset"),
    ("batch/v1", "Job", "kubectl describe job"),
    (
        "v1",
        "ReplicationController",
        "kubectl describe replicationcontroller",
    ),
];
// They wait 1000 s at most between two tries, so one that still fails has said so again by then.
const QUIET_AFTER: SignedDuration = SignedDuration::from_mins(20);

pub fn is_create_event(e: &CoreEvent) -> bool {
    e.reason.as_deref() == Some(FAILED_CREATE) && maker(e).is_some()
}

fn maker(e: &CoreEvent) -> Option<(&'static str, &'static str)> {
    let object = &e.involved_object;
    let of = (object.api_version.as_deref()?, object.kind.as_deref()?);
    let found = MAKERS.iter().find(|m| (m.0, m.1) == of);
    found.map(|m| (m.1, m.2))
}

// --- START FEATURE: create-rules ---
// A workload whose pods are refused has no pod that tells it, only this event of its controller.
// The event stays for an hour, so a pod that was made since, or a pause, says that it is over.
// Dropped for good: the pod that answered it may be deleted before the event is.
pub fn drop_answered(events: &mut Vec<CoreEvent>, pods: &[Pod], jobs: &[Job], now: Timestamp) {
    if events.is_empty() {
        return;
    }
    let made = Made::of(pods);
    let ended = ended_job_uids(jobs);
    events.retain(|e| {
        let uid = e.involved_object.uid.as_deref();
        quiet_at(e).is_some_and(|quiet| quiet > now)
            && !uid.is_some_and(|u| ended.contains(u))
            && !made.since(e)
    });
}

fn quiet_at(e: &CoreEvent) -> Option<Timestamp> {
    event_time(e)?.checked_add(QUIET_AFTER).ok()
}

// By name, not by uid: one that was deleted and made again is the same row.
type Workload<'a> = [&'a str; 4];

fn workload(e: &CoreEvent) -> Option<Workload<'_>> {
    let o = &e.involved_object;
    Some([
        o.namespace.as_deref()?,
        o.api_version.as_deref()?,
        o.kind.as_deref()?,
        o.name.as_deref()?,
    ])
}

// Of events that are still open; with the moment the first of them counts as over.
pub(super) fn create_findings(events: &[CoreEvent]) -> (Vec<Finding>, Option<Timestamp>) {
    let mut newest: BTreeMap<Workload, &CoreEvent> = BTreeMap::new();
    for e in events.iter().filter(|e| is_create_event(e)) {
        if let Some(of) = workload(e) {
            let kept = newest.entry(of).or_insert(e);
            if event_time(e) > event_time(kept) {
                *kept = e;
            }
        }
    }
    let quiet = newest.values().filter_map(|e| quiet_at(e)).min();
    (newest.into_values().filter_map(finding).collect(), quiet)
}

// When the first and the last pod of each workload was made, and of each version of a Deployment.
#[derive(Default)]
struct Made<'a> {
    by_owner: HashMap<Workload<'a>, Span>,
    versions: HashMap<Replicas<'a>, HashMap<&'a str, Span>>,
}

type Span = (Timestamp, Timestamp);

fn widen(span: &mut Span, at: Timestamp) {
    *span = (at.min(span.0), at.max(span.1));
}

impl<'a> Made<'a> {
    fn of(pods: &'a [Pod]) -> Self {
        let mut made = Self::default();
        for p in pods {
            let at = p.metadata.creation_timestamp.as_ref().map(|t| t.0);
            let namespace = p.metadata.namespace.as_deref();
            let (Some(at), Some(namespace), Some(owner)) = (at, namespace, controller(&p.metadata))
            else {
                continue;
            };
            let of = [namespace, &owner.api_version, &owner.kind, &owner.name];
            widen(made.by_owner.entry(of).or_insert((at, at)), at);
            if let Some(of) = replicas_of(p).filter(|(_, _, deployment)| *deployment) {
                let versions = made.versions.entry(of).or_default();
                widen(versions.entry(&owner.name).or_insert((at, at)), at);
            }
        }
        made
    }

    // The same second counts: a workload that has just begun to fail tells it again within seconds.
    fn since(&self, e: &CoreEvent) -> bool {
        let (Some(of), Some(at)) = (workload(e), event_time(e)) else {
            return false;
        };
        let first = e.first_timestamp.as_ref().map_or(at, |t| t.0);
        // A Deployment that was corrected has a new ReplicaSet, and the event of the old one stays.
        // The version before the refused one makes pods too: it had some before the first failure.
        let corrected = || {
            let versions = self.versions.get(&deployment(of)?)?;
            Some(
                versions
                    .values()
                    .any(|(oldest, last)| *oldest >= first && *last >= at),
            )
        };
        self.by_owner.get(&of).is_some_and(|(_, last)| *last >= at) || corrected() == Some(true)
    }
}

// By the name, because nothing else in the event tells it. A ReplicaSet of its own has another end,
// as `canary`, unless it only uses the letters of a hash.
fn deployment([namespace, _, kind, name]: Workload<'_>) -> Option<Replicas<'_>> {
    const HASH: &str = "bcdfghjklmnpqrstvwxz2456789";
    let (deployment, hash) = name.rsplit_once('-')?;
    (kind == "ReplicaSet" && hash.chars().all(|c| HASH.contains(c)))
        .then_some((namespace, deployment, true))
}

// The name of the pod that was refused stands before the cause, and no such pod exists.
fn without_pod(detail: &str) -> Option<&str> {
    let (name, cause) = detail
        .strip_prefix("pods \"")?
        .split_once("\" is forbidden: ")?;
    (!name.contains('"') && !cause.trim().is_empty()).then_some(cause)
}

fn finding(e: &CoreEvent) -> Option<Finding> {
    let (kind, describe) = maker(e)?;
    let name = bounded(e.involved_object.name.as_deref().unwrap_or_default());
    let namespace = e.involved_object.namespace.as_deref().map(bounded);
    let message = bounded_message(event_message(e));
    let detail = message.strip_prefix("Error creating: ").unwrap_or(&message);
    let detail = without_pod(detail).unwrap_or(detail);
    let mut why = format!("the {kind} cannot create its pods");
    if !detail.is_empty() {
        why += &format!(": {detail}");
    }
    let flags = namespace_flag(namespace.as_deref());
    Some(Finding {
        severity: Severity::Error,
        kind: Kind::Workload(kind),
        namespace,
        status: FAILED_CREATE.to_owned(),
        why,
        commands: vec![named_command(describe, &[&name], flags)],
        name,
        container: None,
    })
}
// --- END FEATURE: create-rules ---

#[cfg(test)]
mod tests {
    use k8s_openapi::serde_json::{Value, from_str, from_value, json};

    use super::super::{Problems, Sources, problems};
    use super::*;

    // Read from `kind-k8rs` (v1.37.0): four workloads whose service account does not exist.
    fn events() -> Vec<CoreEvent> {
        let text = include_str!("../../tests/fixtures/events/failed-create.json");
        let list: Value = from_str(text).unwrap();
        from_value(list["items"].clone()).unwrap()
    }

    fn event_of(kind: &str) -> CoreEvent {
        let of = |e: &CoreEvent| e.involved_object.kind.as_deref() == Some(kind);
        events().into_iter().find(of).unwrap()
    }

    fn after(e: &CoreEvent, seconds: i64) -> Timestamp {
        event_time(e).unwrap() + SignedDuration::from_secs(seconds)
    }

    fn found(events: &[CoreEvent], pods: &[Pod], jobs: &[Job], now: Timestamp) -> Problems {
        let mut open = events.to_vec();
        drop_answered(&mut open, pods, jobs, now);
        let sources = Sources {
            creates: &open,
            pods,
            jobs,
            ..Default::default()
        };
        problems(&sources, now)
    }

    fn pod_of(uid: &str, set: &str, hash: Option<&str>, made: Timestamp) -> Pod {
        from_value(
            json!({"metadata": {"name": "p", "namespace": "k8rs-nocreate",
            "creationTimestamp": made.to_string(), "labels": hash.map(|h| json!({"pod-template-hash": h})),
            "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet", "name": set,
                "uid": uid, "controller": true}]}}),
        )
        .unwrap()
    }

    #[test]
    fn a_workload_whose_pods_are_refused_has_a_row() {
        let all = events();
        let p = found(&all, &[], &[], after(&all[0], 30));
        let told: Vec<(&str, String)> = p
            .findings
            .iter()
            .map(|f| (f.name.as_str(), f.commands[0].to_string()))
            .collect();
        let set = "web-85c8d9dcb6";
        let want = [
            ("agent", "daemonset"),
            ("db", "statefulset"),
            ("task", "job"),
            (set, "replicaset"),
        ];
        let command = |(n, kind)| (n, format!("kubectl describe {kind} {n} -n k8rs-nocreate"));
        assert_eq!(told, want.map(command));
        let web = &p.findings[3];
        assert_eq!(
            (web.severity, web.kind),
            (Severity::Error, Kind::Workload("ReplicaSet"))
        );
        assert_eq!(web.status, "FailedCreate");
        let why = "the ReplicaSet cannot create its pods: \
                   error looking up service account k8rs-nocreate/nobody: serviceaccount \"nobody\" not found";
        assert_eq!(web.why, why);
    }

    #[test]
    fn the_row_goes_once_a_pod_was_made_or_the_controller_is_quiet() {
        let e = event_of("ReplicaSet");
        let uid = e.involved_object.uid.clone().unwrap();
        let now = after(&e, 30);
        let rows = |pods: &[Pod], now| found(std::slice::from_ref(&e), pods, &[], now);
        let set = "web-85c8d9dcb6";
        let count = |uid: &str, set: &str, hash, seconds| {
            let pod = pod_of(uid, set, hash, after(&e, seconds));
            rows(&[pod], now).findings.len()
        };
        assert_eq!(count(&uid, set, None, -1), 1, "it was there before");
        assert_eq!(count(&uid, set, None, 0), 0, "in the same second");
        assert_eq!(count(&uid, set, None, 9), 0);
        assert_eq!(count("next", "web-7b", Some("7b"), 9), 0, "a new version");
        assert_eq!(count("next", "web-7b", Some("7b"), -9), 1);
        assert_eq!(count("made again", set, None, 9), 0, "the same name");
        assert_eq!(count("other", "api-7b", Some("7b"), 9), 1);
        let quiet = after(&e, 20 * 60);
        assert_eq!(rows(&[], now).next_wake, Some(quiet));
        assert_eq!(
            rows(&[], quiet - SignedDuration::from_secs(1))
                .findings
                .len(),
            1
        );
        assert_eq!(rows(&[], quiet), Problems::default());
    }

    #[test]
    fn one_workload_has_one_row_with_its_newest_event() {
        let old = event_of("StatefulSet");
        let mut new = old.clone();
        new.last_timestamp.as_mut().unwrap().0 = after(&old, 60);
        new.message = Some("exceeded quota\n\u{1b}[31m".into());
        for events in [[old.clone(), new.clone()], [new.clone(), old.clone()]] {
            let p = found(&events, &[], &[], after(&old, 70));
            let why: Vec<&str> = p.findings.iter().map(|f| f.why.as_str()).collect();
            assert_eq!(why.len(), 1);
            assert!(why[0].starts_with("the StatefulSet cannot create its pods: exceeded quota"));
            assert!(!why[0].contains(['\n', '\u{1b}']), "{why:?}");
        }
    }

    #[test]
    fn a_combined_event_says_the_cause() {
        let mut e = event_of("ReplicaSet");
        e.message = Some(
            "(combined from similar events): Error creating: pods \"web-7b-x2k4f\" is forbidden: \
             exceeded quota: one-pod, requested: pods=1, used: pods=1, limited: pods=1"
                .into(),
        );
        let p = found(std::slice::from_ref(&e), &[], &[], after(&e, 5));
        assert_eq!(
            p.findings[0].why,
            "the ReplicaSet cannot create its pods: \
             exceeded quota: one-pod, requested: pods=1, used: pods=1, limited: pods=1"
        );
    }

    #[test]
    fn a_job_that_ended_and_what_makes_no_pods_have_no_row() {
        let e = event_of("Job");
        let now = after(&e, 5);
        let uid = e.involved_object.uid.clone();
        let job = |kind: &str| -> Job {
            from_value(json!({"metadata": {"name": "task", "uid": uid},
                "status": {"conditions": [{"type": kind, "status": "True"}]}}))
            .unwrap()
        };
        let kinds = |job: Job| {
            let p = found(std::slice::from_ref(&e), &[], &[job], now);
            p.findings.iter().map(|f| f.kind).collect::<Vec<_>>()
        };
        assert_eq!(kinds(job("Complete")), []);
        assert_eq!(kinds(job("Failed")), [Kind::Job], "its own row tells it");
        assert_eq!(kinds(job("Suspended")), [Kind::Workload("Job")]);
        for (group, kind) in [
            ("batch/v1", "CronJob"),
            ("apps.kruise.io/v1", "StatefulSet"),
        ] {
            let mut other = e.clone();
            other.involved_object.api_version = Some(group.into());
            other.involved_object.kind = Some(kind.into());
            assert!(!is_create_event(&other), "{group} {kind}");
        }
    }

    #[test]
    fn a_pod_of_the_version_before_or_of_a_namesake_does_not_answer_it() {
        let e = event_of("ReplicaSet");
        let now = after(&e, 30);
        let old = |seconds| pod_of("old", "web-7b", Some("7b"), after(&e, seconds));
        let rows = |e: &CoreEvent, pods: &[Pod]| {
            found(std::slice::from_ref(e), pods, &[], now)
                .findings
                .len()
        };
        assert_eq!(rows(&e, &[old(-900), old(9)]), 1, "it was scaled up");
        let mut alone = e.clone();
        alone.involved_object.name = Some("web-canary".into());
        assert_eq!(
            rows(&alone, &[old(9)]),
            1,
            "no version of the Deployment web"
        );
    }

    #[test]
    fn namesakes_of_two_kinds_have_a_row_each_and_one_made_again_has_one() {
        let (set, mut daemon) = (event_of("StatefulSet"), event_of("DaemonSet"));
        daemon.involved_object.name = Some("db".into());
        let mut again = set.clone();
        again.involved_object.uid = Some("made again".into());
        let mut events = vec![set.clone(), daemon, again];
        for _ in 0..2 {
            let p = found(&events, &[], &[], after(&set, 5));
            let kinds: Vec<Kind> = p.findings.iter().map(|f| f.kind).collect();
            let want = ["DaemonSet", "StatefulSet"].map(Kind::Workload);
            assert_eq!(kinds, want);
            events.reverse();
        }
    }

    #[test]
    fn an_answered_event_does_not_come_back_when_the_pod_goes() {
        let e = event_of("ReplicaSet");
        let uid = e.involved_object.uid.clone().unwrap();
        let pod = pod_of(&uid, "web-85c8d9dcb6", None, after(&e, 9));
        let mut events = vec![e.clone(), event_of("StatefulSet")];
        drop_answered(&mut events, &[pod], &[], after(&e, 10));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].involved_object.name.as_deref(), Some("db"));
    }
}
