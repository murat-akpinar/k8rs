use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

use k8s_openapi::api::core::v1::Pod;
use k8s_openapi::serde_json::Value;
use kube::core::DynamicObject;

use crate::k8s::condition_true;
use crate::ops::{Op, Target, Workload};
use crate::owner::{Owner, PodOwner, owner_of};
use crate::restart::{pods, replaced, surge};

const HASH_LABEL: &str = "pod-template-hash";
const REVISION_LABEL: &str = "controller-revision-hash";

// --- START FEATURE: rollout-progress ---
// How far a restart or a scale is, in words. The numbers that are set come from the workload, what
// runs comes from its pods: only they tell a new pod from an old one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Goal {
    Restart,
    Scale { from: i64 },
}

#[derive(Debug, Default, PartialEq)]
pub struct Rollout {
    pub uid: Option<String>,
    // The number that is set now: an HPA or somebody else may have changed it since.
    pub pods: i64,
    pub replaced: i64,
    pub surge: i64,
    // Tells one template from another; the template itself can hold passwords.
    pub template: u64,
}

// What tells the pods from before the write, see `mark`.
pub type Before = HashSet<String>;

// The pods that have not ended.
#[derive(Debug, Default, PartialEq)]
pub struct Counts {
    pub leaving: i64,
    // All others.
    pub stay: i64,
    pub ready: i64,
    pub new: i64,
    pub new_ready: i64,
    // Of more than one template: a rollout is going on.
    pub mixed: bool,
}

#[derive(Debug, PartialEq)]
pub enum Progress {
    // Kubernetes does nothing by itself.
    Nothing,
    Going(String),
    Done(String),
}

pub fn goal_of(op: &Op) -> Goal {
    match op {
        Op::RolloutRestart { .. } => Goal::Restart,
        Op::Scale { from, .. } => Goal::Scale {
            from: i64::from(*from),
        },
    }
}

pub fn rollout(kind: Workload, object: &DynamicObject) -> Rollout {
    let mut hasher = DefaultHasher::new();
    let template = object.data.pointer("/spec/template");
    template.map(Value::to_string).hash(&mut hasher);
    Rollout {
        uid: object.metadata.uid.clone(),
        pods: pods(&object.data),
        replaced: replaced(kind, &object.data),
        surge: surge(kind, &object.data),
        template: hasher.finish(),
    }
}

pub fn progress(goal: Goal, now: &Rollout, seen: &Counts) -> Progress {
    // The new pods that are here, and the ones that are still missing.
    let expected = seen.new + (now.pods - seen.stay).max(0);
    match goal {
        Goal::Restart if now.replaced <= 0 => Progress::Nothing,
        Goal::Restart => coming(now.replaced, seen),
        Goal::Scale { from } if now.pods > from => match seen.ready >= now.pods {
            true => Progress::Done(running(now.pods)),
            false => coming(expected.max(now.pods - from), seen),
        },
        Goal::Scale { from } => match still_to_stop(now, seen) {
            0 if seen.stay < now.pods => coming(expected, seen),
            0 => stopped(from, now.pods, seen),
            1 => Progress::Going("1 pod still has to stop".into()),
            left => Progress::Going(format!("{left} pods still have to stop")),
        },
    }
}

fn coming(new: i64, seen: &Counts) -> Progress {
    match seen.new_ready {
        ready if ready < new => Progress::Going(format!("{ready} of {new} new pods ready")),
        _ if new == 1 => Progress::Done("the new pod is ready".into()),
        _ => Progress::Done(format!("all {new} new pods are ready")),
    }
}

// A rollout that is stuck keeps pods above the number for good; they are not ready.
fn still_to_stop(now: &Rollout, seen: &Counts) -> i64 {
    let spare = match seen.mixed && now.pods > 0 {
        true => now.surge.min(seen.stay - seen.ready),
        false => 0,
    };
    seen.leaving + (seen.stay - now.pods - spare).max(0)
}

fn stopped(from: i64, to: i64, seen: &Counts) -> Progress {
    match from - to {
        _ if to == 0 => Progress::Done("every pod has stopped".into()),
        _ if seen.ready >= to => Progress::Done(running(to)),
        0 => Progress::Nothing,
        1 => Progress::Done("1 pod has stopped".into()),
        stopped => Progress::Done(format!("{stopped} pods have stopped")),
    }
}

fn running(pods: i64) -> String {
    match pods {
        1 => "1 pod is running".into(),
        _ => format!("{pods} pods are running"),
    }
}

// A pod names only its ReplicaSet, which a Deployment names after itself and the hash in the pod's
// label. A selector would not do: two Deployments may share one by mistake.
pub fn belongs_to(pod: &Pod, target: &Target) -> bool {
    if pod.metadata.namespace.as_ref() != Some(&target.namespace) {
        return false;
    }
    match owner_of(pod) {
        PodOwner::Known(Owner::Workload(owner)) => owner == *target,
        PodOwner::Known(_) => false,
        PodOwner::Behind(rs) => {
            let hash = pod.metadata.labels.iter().find_map(|l| l.get(HASH_LABEL));
            target.kind == Workload::Deployment
                && hash.is_some_and(|hash| rs.name == format!("{}-{hash}", target.name))
        }
    }
}

// A restart changes the template, and an old pod may be made again from the old one meanwhile; a
// scale starts pods of the same template.
fn mark(goal: Goal, pod: &Pod) -> Option<&String> {
    match goal {
        Goal::Restart => template(pod),
        Goal::Scale { .. } => pod.metadata.uid.as_ref(),
    }
}

fn template(pod: &Pod) -> Option<&String> {
    let labels = pod.metadata.labels.as_ref()?;
    // By the owner: a manifest may carry the other label, copied from a pod.
    labels.get(match owner_of(pod) {
        PodOwner::Behind(_) => HASH_LABEL,
        PodOwner::Known(_) => REVISION_LABEL,
    })
}

pub fn before(goal: Goal, pods: &[&Pod]) -> Before {
    pods.iter().filter_map(|p| mark(goal, p)).cloned().collect()
}

pub fn is_new(goal: Goal, pod: &Pod, before: &Before) -> bool {
    mark(goal, pod).is_some_and(|mark| !before.contains(mark))
}

pub fn is_leaving(pod: &Pod) -> bool {
    pod.metadata.deletion_timestamp.is_some()
}

pub fn is_ready(pod: &Pod) -> bool {
    let conditions = pod.status.as_ref().and_then(|s| s.conditions.as_deref());
    !is_leaving(pod) && condition_true(conditions.unwrap_or_default(), "Ready")
}

// A pod that ended does not run any more, although an evicted one stays in the list.
pub fn has_ended(pod: &Pod) -> bool {
    let phase = pod.status.as_ref().and_then(|s| s.phase.as_deref());
    matches!(phase, Some("Succeeded" | "Failed"))
}

pub fn count(goal: Goal, pods: &[&Pod], before: &Before) -> Counts {
    let mut seen = Counts::default();
    let mut templates = HashSet::new();
    for pod in pods.iter().filter(|p| !has_ended(p)) {
        if is_leaving(pod) {
            seen.leaving += 1;
            continue;
        }
        let (new, ready) = (is_new(goal, pod, before), is_ready(pod));
        templates.extend(template(pod));
        seen.stay += 1;
        seen.ready += i64::from(ready);
        seen.new += i64::from(new);
        seen.new_ready += i64::from(new && ready);
    }
    seen.mixed = templates.len() > 1;
    seen
}
// --- END FEATURE: rollout-progress ---

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::serde_json::{from_value, json};

    fn target(kind: Workload) -> Target {
        Target {
            kind,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u-web".into(),
        }
    }

    fn says(goal: Goal, set: (i64, i64), here: i64, ready: i64, new_ready: i64) -> Progress {
        let (pods, replaced) = set;
        let uid = None;
        let now = Rollout {
            uid,
            pods,
            replaced,
            ..Rollout::default()
        };
        // Every new pod that is here is one more than there were.
        let new = match goal {
            Goal::Restart => new_ready,
            Goal::Scale { from } => (here - from).max(0),
        };
        let seen = Counts {
            stay: here,
            ready,
            new,
            new_ready,
            ..Counts::default()
        };
        progress(goal, &now, &seen)
    }

    fn going(text: &str) -> Progress {
        Progress::Going(text.into())
    }

    fn done(text: &str) -> Progress {
        Progress::Done(text.into())
    }

    #[test]
    fn a_restart_counts_the_new_pods_only() {
        let of = |replaced, new_ready| says(Goal::Restart, (2, replaced), 3, 2, new_ready);
        assert_eq!(of(2, 0), going("0 of 2 new pods ready"));
        assert_eq!(of(2, 1), going("1 of 2 new pods ready"));
        assert_eq!(of(2, 2), done("all 2 new pods are ready"));
        assert_eq!(of(2, 3), done("all 2 new pods are ready"), "one died since");
        assert_eq!(of(1, 0), going("0 of 1 new pods ready"));
        assert_eq!(of(1, 1), done("the new pod is ready"));
        assert_eq!(of(0, 0), Progress::Nothing, "OnDelete, or no pods");
    }

    #[test]
    fn a_scale_up_counts_what_was_added() {
        let from = Goal::Scale { from: 1 };
        let of = |here, ready, new| says(from, (3, 3), here, ready, new);
        assert_eq!(of(1, 1, 0), going("0 of 2 new pods ready"));
        assert_eq!(of(3, 2, 1), going("1 of 2 new pods ready"));
        assert_eq!(of(3, 3, 2), done("3 pods are running"));
        assert_eq!(
            of(3, 2, 2),
            done("all 2 new pods are ready"),
            "an old one is not"
        );
        let up_to_one = says(Goal::Scale { from: 0 }, (1, 1), 1, 1, 1);
        assert_eq!(up_to_one, done("1 pod is running"));
    }

    #[test]
    fn a_scale_down_counts_what_still_has_to_stop() {
        let from = Goal::Scale { from: 3 };
        let of = |to, here, ready| says(from, (to, to), here, ready, 0);
        assert_eq!(of(1, 3, 3), going("2 pods still have to stop"));
        assert_eq!(of(1, 2, 2), going("1 pod still has to stop"));
        assert_eq!(of(1, 1, 1), done("1 pod is running"));
        assert_eq!(
            of(1, 1, 0),
            done("2 pods have stopped"),
            "the last one is not ready"
        );
        assert_eq!(of(2, 2, 1), done("1 pod has stopped"));
        assert_eq!(of(0, 1, 1), going("1 pod still has to stop"));
        assert_eq!(of(0, 0, 0), done("every pod has stopped"));
    }

    #[test]
    fn a_scale_follows_the_number_that_is_set_now() {
        let of = |from, set, here, ready| says(Goal::Scale { from }, (set, set), here, ready, 0);
        assert_eq!(
            of(2, 2, 5, 5),
            going("3 pods still have to stop"),
            "set back"
        );
        assert_eq!(of(2, 2, 2, 2), done("2 pods are running"));
        assert_eq!(of(2, 2, 2, 1), Progress::Nothing, "the same number");
        assert_eq!(of(0, 0, 0, 0), done("every pod has stopped"));
    }

    fn pod(uid: &str, api: &str, kind: &str, owner: (&str, &str), phase: &str) -> Pod {
        from_value(json!({
            "metadata": {"name": uid, "namespace": "lab", "uid": uid,
                "labels": {"pod-template-hash": "5f"},
                "ownerReferences": [{"apiVersion": api, "kind": kind, "name": owner.0,
                    "uid": owner.1, "controller": true}]},
            "status": {"phase": phase, "conditions": [{"type": "Ready", "status": "True"}]},
        }))
        .unwrap()
    }

    #[test]
    fn a_pod_belongs_to_its_controller_and_not_to_a_namesake() {
        let of = |kind, owner, workload| {
            belongs_to(
                &pod("p", "apps/v1", kind, owner, "Running"),
                &target(workload),
            )
        };
        assert!(of("StatefulSet", ("web", "u-web"), Workload::StatefulSet));
        assert!(of("DaemonSet", ("web", "u-web"), Workload::DaemonSet));
        assert!(!of("StatefulSet", ("web", "u-old"), Workload::StatefulSet));
        assert!(!of("StatefulSet", ("web", "u-web"), Workload::DaemonSet));
        assert!(of("ReplicaSet", ("web-5f", "u-rs"), Workload::Deployment));
        assert!(!of(
            "ReplicaSet",
            ("web-api-5f", "u-rs"),
            Workload::Deployment
        ));
        assert!(!of("ReplicaSet", ("web-5f", "u-rs"), Workload::StatefulSet));
        let mut other = pod("p", "apps/v1", "ReplicaSet", ("web-5f", "u-rs"), "Running");
        other.metadata.namespace = Some("demo".into());
        assert!(!belongs_to(&other, &target(Workload::Deployment)));
        let job = pod("p", "batch/v1", "Job", ("web", "u-web"), "Running");
        assert!(!belongs_to(&job, &target(Workload::Deployment)));
    }

    #[test]
    fn a_pod_on_its_way_out_is_counted_apart_and_a_finished_one_not_at_all() {
        let new = |uid, phase| pod(uid, "apps/v1", "ReplicaSet", ("web-5f", "u-rs"), phase);
        let mut leaving = new("old-2", "Running");
        leaving.metadata = from_value(json!({"uid": "old-2",
            "deletionTimestamp": "2026-12-26T10:00:00Z"}))
        .unwrap();
        let mut starting = new("new-2", "Pending");
        starting.status.as_mut().unwrap().conditions = None;
        let pods = [
            new("old-1", "Running"),
            leaving,
            new("new-1", "Running"),
            starting,
            new("evicted", "Failed"),
            new("finished", "Succeeded"),
        ];
        let goal = Goal::Scale { from: 2 };
        let before = before(goal, &[&pods[0], &pods[1]]);
        let seen = Counts {
            leaving: 1,
            stay: 3,
            ready: 2,
            new: 2,
            new_ready: 1,
            mixed: false,
        };
        assert_eq!(count(goal, &pods.iter().collect::<Vec<_>>(), &before), seen);
    }

    #[test]
    fn a_label_copied_from_a_deployment_does_not_hide_the_new_pods_of_a_statefulset() {
        let of = |uid, revision: &str| {
            let mut pod = pod(uid, "apps/v1", "StatefulSet", ("web", "u-web"), "Running");
            let labels = pod.metadata.labels.as_mut().unwrap();
            labels.insert("controller-revision-hash".into(), revision.into());
            pod
        };
        let old = before(Goal::Restart, &[&of("a", "r1")]);
        assert!(is_new(Goal::Restart, &of("b", "r2"), &old));
        assert!(!is_new(Goal::Restart, &of("c", "r1"), &old));
    }

    #[test]
    fn a_paused_deployment_replaces_nothing() {
        let object = json!({"apiVersion": "apps/v1", "kind": "X", "metadata": {},
            "spec": {"replicas": 2, "paused": true}});
        let now = rollout(Workload::Deployment, &from_value(object).unwrap());
        assert_eq!((now.pods, now.replaced), (2, 0));
    }

    #[test]
    fn pods_of_two_templates_are_a_rollout_that_goes_on() {
        let of = |uid, hash: &str| {
            let mut pod = pod(uid, "apps/v1", "ReplicaSet", ("web-5f", "u-rs"), "Running");
            let label = (HASH_LABEL.to_owned(), hash.to_owned());
            pod.metadata.labels = Some([label].into());
            pod
        };
        let (a, b, c) = (of("a", "5f"), of("b", "5f"), of("c", "7c"));
        let mixed = |pods: &[&Pod]| count(Goal::Restart, pods, &Before::new()).mixed;
        assert!(!mixed(&[&a, &b]) && mixed(&[&a, &c]) && !mixed(&[]));
    }

    #[test]
    fn a_workload_says_how_many_pods_are_set_and_replaced() {
        let of = |kind, data: Value| {
            let object = json!({"apiVersion": "apps/v1", "kind": "X", "metadata": {"uid": "u"}});
            let mut object: DynamicObject = from_value(object).unwrap();
            object.data = data;
            let now = rollout(kind, &object);
            assert_eq!(now.uid.as_deref(), Some("u"));
            (now.pods, now.replaced)
        };
        let set = |spec| json!({ "spec": spec });
        assert_eq!(
            of(Workload::Deployment, set(json!({"replicas": 3}))),
            (3, 3)
        );
        assert_eq!(
            of(Workload::Deployment, set(json!({}))),
            (1, 1),
            "unset is one"
        );
        let partition =
            |n| set(json!({"replicas": 3, "updateStrategy": {"rollingUpdate": {"partition": n}}}));
        assert_eq!(of(Workload::StatefulSet, partition(1)), (3, 2));
        assert_eq!(of(Workload::StatefulSet, partition(9)), (3, 0));
        let on_delete = json!({"replicas": 3, "updateStrategy": {"type": "OnDelete"}});
        assert_eq!(of(Workload::StatefulSet, set(on_delete)), (3, 0));
        let nodes = json!({"status": {"desiredNumberScheduled": 4}});
        assert_eq!(of(Workload::DaemonSet, nodes).1, 4);
    }

    #[test]
    fn a_workload_says_which_template_it_has_and_how_many_pods_it_may_add() {
        let of = |kind, spec: Value| {
            let object =
                json!({"apiVersion": "apps/v1", "kind": "X", "metadata": {}, "spec": spec});
            let now = rollout(kind, &from_value(object).unwrap());
            (now.surge, now.template)
        };
        let deployment = |spec| of(Workload::Deployment, spec);
        let template = |pods, image| {
            deployment(json!({"replicas": pods, "template": {"spec": {"image": image}}}))
        };
        assert_eq!(template(5, "a").0, 2, "25% of 5, rounded up");
        assert_eq!(template(5, "a").1, template(3, "a").1);
        assert_ne!(template(5, "a").1, template(5, "b").1);
        let surge =
            |n: Value| json!({"replicas": 5, "strategy": {"rollingUpdate": {"maxSurge": n}}});
        assert_eq!(deployment(surge(json!(0))).0, 0);
        assert_eq!(deployment(surge(json!(3))).0, 3);
        assert_eq!(deployment(json!({"strategy": {"type": "Recreate"}})).0, 0);
        assert_eq!(of(Workload::StatefulSet, json!({"replicas": 5})).0, 0);
    }
}
