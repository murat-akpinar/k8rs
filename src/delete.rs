use std::collections::HashMap;

use k8s_openapi::api::core::v1::{ContainerStatus, Pod};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference;

use crate::follow::{HASH_LABEL, belongs_to, has_ended, is_leaving, is_ready};
use crate::k8s::bounded;
use crate::ops::object_label;
use crate::owner::{APPS, Owner, REPLICA_SET, controller};
use crate::rules::CRASH_LOOP;
use crate::ui::fit_text;

const KIND_MAX: usize = 30;
const NAME_MAX: usize = 60;
const CRASHES: &str = "It keeps crashing (CrashLoopBackOff). Deleting it will probably not fix that; \
                       read its logs first.";

// --- START FEATURE: delete-text ---
// What deleting a pod will do, in words. Only what surely starts a new one is said to do so.
enum After {
    Gone,
    Replaced {
        kind: String,
        label: String,
        // Which pods are its own can be told.
        counted: bool,
    },
    Unsure {
        kind: String,
        label: String,
    },
    // Run by the kubelet itself; the API holds a copy of it.
    FromFile {
        node: String,
    },
}

fn label_of(pod: &Pod, name: &str) -> String {
    object_label(pod.metadata.namespace.as_deref().unwrap_or_default(), name)
}

fn cut(text: &str, most: usize) -> String {
    fit_text(&bounded(text), most)
}

fn replaced_by(pod: &Pod, owner: &Owner, by: &OwnerReference) -> After {
    let (kind, label) = match owner {
        Owner::Workload(target) => (target.kind.kind(), target.label()),
        // What owns the ReplicaSet; whether that kind has a namespace is not known.
        Owner::Other { kind, name } if *kind != by.kind => {
            (cut(kind, KIND_MAX), cut(name, NAME_MAX))
        }
        _ => (by.kind.clone(), label_of(pod, &by.name)),
    };
    let counted = !matches!(owner, Owner::Other { kind, .. } if *kind != by.kind);
    After::Replaced {
        kind,
        label,
        counted,
    }
}

fn after(pod: &Pod, owner: &Owner) -> After {
    let Some(by) = controller(&pod.metadata).filter(|_| *owner != Owner::None) else {
        return After::Gone;
    };
    match (by.api_version.as_str(), by.kind.as_str()) {
        (APPS, REPLICA_SET | "StatefulSet" | "DaemonSet") | ("v1", "ReplicationController") => {
            replaced_by(pod, owner, by)
        }
        ("v1", "Node") => After::FromFile {
            node: cut(&by.name, NAME_MAX),
        },
        ("batch/v1", "Job") => After::Unsure {
            kind: by.kind.clone(),
            label: label_of(pod, &by.name),
        },
        _ => After::Unsure {
            kind: cut(&by.kind, KIND_MAX),
            label: cut(&by.name, NAME_MAX),
        },
    }
}

// `owner` is what stands behind the pod, `None` also when its ReplicaSet is gone. The error is why deleting it would be pointless.
pub fn consequence(pod: &Pod, owner: &Owner) -> Result<String, String> {
    let name = label_of(pod, pod.metadata.name.as_deref().unwrap_or_default());
    if is_leaving(pod) {
        return Err(format!("{name} is already being deleted."));
    }
    Ok(match after(pod, owner) {
        After::Gone => format!("{name} is gone for good: nothing starts it again."),
        After::FromFile { node } => format!(
            "The node {node} runs this pod from a file: only its entry goes, and it comes back. \
             Nothing restarts."
        ),
        _ if has_ended(pod) => {
            format!("{name} has already ended. Only its entry and its logs go.")
        }
        After::Replaced { kind, label, .. } => {
            format!("A new pod replaces it: the {kind} {label} starts one.")
        }
        After::Unsure { kind, label } => {
            format!("The {kind} {label} may start a new one, but that is not certain.")
        }
    })
}

fn is_looping(c: &ContainerStatus) -> bool {
    let waiting = c.state.as_ref().and_then(|s| s.waiting.as_ref());
    waiting.and_then(|w| w.reason.as_deref()) == Some(CRASH_LOOP)
}

// Between two waits of a crash loop. `clean_too` when it is started again after a clean exit as well.
fn has_crashed_again(c: &ContainerStatus, clean_too: bool) -> bool {
    let ended = c.state.as_ref().and_then(|s| s.terminated.as_ref());
    c.restart_count > 0 && ended.is_some_and(|t| t.exit_code != 0 || clean_too)
}

fn keeps_crashing(pod: &Pod) -> bool {
    let Some(status) = pod.status.as_ref().filter(|_| !is_over(pod)) else {
        return false;
    };
    let policy = pod.spec.as_ref().and_then(|s| s.restart_policy.as_deref());
    let always = policy.is_none_or(|p| p == "Always");
    let crashes = |c: &ContainerStatus, clean_too| is_looping(c) || has_crashed_again(c, clean_too);
    let mut main = status.container_statuses.iter().flatten();
    let mut init = status.init_container_statuses.iter().flatten();
    main.any(|c| crashes(c, always)) || init.any(|c| crashes(c, false))
}

fn is_over(pod: &Pod) -> bool {
    is_leaving(pod) || has_ended(pod)
}

fn has_running(pod: &Pod) -> bool {
    let status = pod.status.as_ref();
    let mut containers = status
        .and_then(|s| s.container_statuses.as_ref())
        .into_iter()
        .flatten();
    containers.any(|c| c.state.as_ref().is_some_and(|s| s.running.is_some()))
}

#[derive(PartialEq, PartialOrd)]
enum Runs {
    No,
    // Something in it runs, but it is not ready.
    Partly,
    Ready,
}

fn runs(pod: &Pod) -> Runs {
    match () {
        () if is_over(pod) => Runs::No,
        () if is_ready(pod) => Runs::Ready,
        () if has_running(pod) => Runs::Partly,
        () => Runs::No,
    }
}

// The namespace and name of the Deployment, as its ReplicaSet and the hash in the label tell it.
fn deployment_name(pod: &Pod) -> Option<(&str, &str)> {
    let by = controller(&pod.metadata).filter(|o| o.kind == REPLICA_SET)?;
    let hash = pod.metadata.labels.as_ref()?.get(HASH_LABEL)?;
    let name = by.name.strip_suffix(hash.as_str())?.strip_suffix('-')?;
    Some((pod.metadata.namespace.as_deref()?, name))
}

// Of the same controller, or of another ReplicaSet of the same Deployment.
fn same_owner(pod: &Pod, owner: &Owner, other: &Pod, replica_sets: &HashMap<String, bool>) -> bool {
    let by = |p: &Pod| controller(&p.metadata).map(|o| o.uid.clone());
    let of = |target| belongs_to(other, target, replica_sets);
    by(pod) == by(other)
        || match owner {
            Owner::Workload(target) => of(target),
            // The ReplicaSet could not be read, or has no owner.
            _ => deployment_name(pod).is_some_and(|name| deployment_name(other) == Some(name)),
        }
}

// `all` are the pods that are known now, `None` when the list is out of date. `replica_sets` are those
// of the Deployment, as in `belongs_to`.
pub fn warnings(
    pod: &Pod,
    owner: &Owner,
    all: Option<&[Pod]>,
    replica_sets: &HashMap<String, bool>,
) -> Vec<String> {
    let this = runs(pod);
    let as_good = |p: &&Pod| {
        p.metadata.uid != pod.metadata.uid
            && runs(p) >= this
            && same_owner(pod, owner, p, replica_sets)
    };
    let last = match (after(pod, owner), all) {
        _ if this == Runs::No => None,
        (
            After::Replaced {
                label,
                counted: true,
                ..
            },
            None,
        ) => Some(format!(
            "k8rs cannot read the pods now. If this is the last running pod of {label}, the \
             service stops until the new one is ready."
        )),
        (
            After::Replaced {
                label,
                counted: true,
                ..
            },
            Some(all),
        ) => {
            let last = !all.iter().any(|p| as_good(&p));
            last.then(|| format!(
                "It is the last running pod of {label}. The service stops until the new one is ready."
            ))
        }
        _ => None,
    };
    let crashes = keeps_crashing(pod).then(|| CRASHES.to_owned());
    last.into_iter().chain(crashes).collect()
}
// --- END FEATURE: delete-text ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{Target, Workload};
    use k8s_openapi::serde_json::{Value, from_value, json};

    fn pod(name: &str, api: &str, kind: &str, owner: &str, status: Value) -> Pod {
        from_value(json!({
            "metadata": {"name": name, "namespace": "lab", "uid": format!("u-{name}"),
                "labels": {"pod-template-hash": owner.rsplit('-').next()},
                "ownerReferences": [{"apiVersion": api, "kind": kind, "name": owner,
                    "uid": format!("u-{owner}"), "controller": true}]},
            "status": status,
        }))
        .unwrap()
    }

    fn bare(status: Value) -> Pod {
        let mut pod = pod("crash", "v1", "X", "x", status);
        pod.metadata.owner_references = None;
        pod
    }

    fn of_web(name: &str, status: Value) -> Pod {
        pod(name, "apps/v1", "ReplicaSet", "web-1", status)
    }

    fn container(state: Value) -> Value {
        json!({"name": "c", "image": "i", "imageID": "", "ready": false, "restartCount": 3,
            "state": state})
    }

    fn ready() -> Value {
        json!({"phase": "Running", "conditions": [{"type": "Ready", "status": "True"}],
            "containerStatuses": [container(json!({"running": {}}))]})
    }

    fn starting() -> Value {
        json!({"phase": "Running", "containerStatuses": [container(json!({"running": {}}))]})
    }

    fn looping() -> Value {
        let state = json!({"waiting": {"reason": "CrashLoopBackOff"}});
        json!({"phase": "Running", "containerStatuses": [container(state)]})
    }

    // One container runs, the other keeps crashing.
    fn half() -> Value {
        let mut status = looping();
        let all = status["containerStatuses"].as_array_mut().unwrap();
        all.push(container(json!({"running": {}})));
        status
    }

    fn workload(kind: Workload, name: &str) -> Owner {
        Owner::Workload(Target {
            kind,
            namespace: "lab".into(),
            name: name.into(),
            uid: format!("u-{name}"),
        })
    }

    fn web() -> Owner {
        workload(Workload::Deployment, "web")
    }

    fn other(kind: &str, name: &str) -> Owner {
        Owner::Other {
            kind: kind.into(),
            name: name.into(),
        }
    }

    const LAST: &str =
        "It is the last running pod of lab/web. The service stops until the new one is ready.";
    const CRASHES: &str = "It keeps crashing (CrashLoopBackOff). Deleting it will probably not \
                           fix that; read its logs first.";

    #[test]
    fn what_starts_the_pod_again_decides_the_sentence() {
        for (api, kind, name, owner, says) in [
            (
                "apps/v1",
                "ReplicaSet",
                "web-1",
                web(),
                "A new pod replaces it: the Deployment lab/web starts one.",
            ),
            (
                "apps/v1",
                "ReplicaSet",
                "web-1",
                other("ReplicaSet", "web-1"),
                "A new pod replaces it: the ReplicaSet lab/web-1 starts one.",
            ),
            (
                "apps/v1",
                "ReplicaSet",
                "web-1",
                other("Rollout", "web"),
                "A new pod replaces it: the Rollout web starts one.",
            ),
            (
                "apps/v1",
                "StatefulSet",
                "db",
                workload(Workload::StatefulSet, "db"),
                "A new pod replaces it: the StatefulSet lab/db starts one.",
            ),
            (
                "apps/v1",
                "DaemonSet",
                "agent",
                workload(Workload::DaemonSet, "agent"),
                "A new pod replaces it: the DaemonSet lab/agent starts one.",
            ),
            (
                "v1",
                "ReplicationController",
                "old",
                other("ReplicationController", "old"),
                "A new pod replaces it: the ReplicationController lab/old starts one.",
            ),
            (
                "batch/v1",
                "Job",
                "migrate",
                other("Job", "migrate"),
                "The Job lab/migrate may start a new one, but that is not certain.",
            ),
            (
                "argoproj.io/v1alpha1",
                "Workflow",
                "build",
                other("Workflow", "build"),
                "The Workflow build may start a new one, but that is not certain.",
            ),
            (
                "v1",
                "Node",
                "node-1",
                other("Node", "node-1"),
                "The node node-1 runs this pod from a file: only its entry goes, and it comes \
                 back. Nothing restarts.",
            ),
        ] {
            let pod = pod("p", api, kind, name, ready());
            assert_eq!(consequence(&pod, &owner), Ok(says.into()));
        }
        let says = "lab/crash is gone for good: nothing starts it again.";
        assert_eq!(consequence(&bare(ready()), &Owner::None), Ok(says.into()));
    }

    #[test]
    fn a_pod_that_has_ended_is_not_said_to_be_replaced() {
        for phase in ["Failed", "Succeeded"] {
            let status = json!({"phase": phase});
            let says = "lab/web-1-x has already ended. Only its entry and its logs go.";
            let ended = of_web("web-1-x", status.clone());
            assert_eq!(consequence(&ended, &web()), Ok(says.into()));
            assert!(warned(&ended, &web(), std::slice::from_ref(&ended)).is_empty());
            let says = "lab/crash is gone for good: nothing starts it again.";
            assert_eq!(consequence(&bare(status), &Owner::None), Ok(says.into()));
        }
    }

    #[test]
    fn a_pod_that_is_already_being_deleted_is_refused() {
        let mut pod = of_web("web-1-x", ready());
        pod.metadata.deletion_timestamp = Some(from_value(json!("2026-12-26T10:00:00Z")).unwrap());
        let says = "lab/web-1-x is already being deleted.";
        assert_eq!(consequence(&pod, &web()), Err(says.into()));
        assert!(warned(&pod, &web(), std::slice::from_ref(&pod)).is_empty());
    }

    #[test]
    fn names_and_kinds_from_the_api_are_cleaned_and_cut() {
        let kind = format!("W\x1b[2J{}", "k".repeat(300));
        let pod = pod("p", "x/v1", &kind, &"n".repeat(300), ready());
        let owner = other(&kind, &"n".repeat(300));
        let text = consequence(&pod, &owner).unwrap();
        assert!(
            !text.contains('\x1b') && text.chars().count() < 160,
            "{text}"
        );
    }

    #[test]
    fn the_last_running_pod_of_its_owner_is_named() {
        let this = || of_web("a", ready());
        for (others, last) in [
            (vec![], true),
            (vec![of_web("b", ready())], false),
            (vec![of_web("b", starting())], true),
            (vec![of_web("b", looping())], true),
            // An older ReplicaSet of the same Deployment, during a rollout.
            (
                vec![pod("b", "apps/v1", "ReplicaSet", "web-2", ready())],
                false,
            ),
            (
                vec![pod("b", "apps/v1", "ReplicaSet", "api-1", ready())],
                true,
            ),
            (vec![bare(ready())], true),
        ] {
            let all: Vec<Pod> = std::iter::once(this()).chain(others).collect();
            let expected: &[&str] = if last { &[LAST] } else { &[] };
            assert_eq!(warned(&this(), &web(), &all), expected, "{all:?}");
        }
        let mut elsewhere = of_web("b", ready());
        elsewhere.metadata.namespace = Some("prod".into());
        let ref_uid = &mut elsewhere.metadata.owner_references.as_mut().unwrap()[0].uid;
        *ref_uid = "u-other".into();
        assert_eq!(warned(&this(), &web(), &[this(), elsewhere]), [LAST]);
        let mut leaving = of_web("b", ready());
        leaving.metadata.deletion_timestamp =
            Some(from_value(json!("2026-12-26T10:00:00Z")).unwrap());
        assert_eq!(warned(&this(), &web(), &[this(), leaving]), [LAST]);
    }

    #[test]
    fn nothing_stops_when_the_pod_does_not_run_or_nothing_surely_replaces_it() {
        let waiting = json!({"phase": "Pending", "containerStatuses":
            [container(json!({"waiting": {"reason": "ContainerCreating"}}))]});
        for (pod, owner) in [
            (of_web("a", waiting), web()),
            (bare(ready()), Owner::None),
            (pod("a", "batch/v1", "Job", "j", ready()), other("Job", "j")),
            (pod("a", "v1", "Node", "n", ready()), other("Node", "n")),
        ] {
            let all = std::slice::from_ref(&pod);
            assert_eq!(warned(&pod, &owner, all), Vec::<String>::new());
        }
    }

    #[test]
    fn a_crash_loop_is_warned_about_also_in_an_init_container() {
        assert_eq!(
            warned(&bare(looping()), &Owner::None, &[bare(looping())]),
            [CRASHES]
        );
        let mut status = looping();
        status["initContainerStatuses"] = status["containerStatuses"].take();
        let init = bare(status);
        assert_eq!(warned(&init, &Owner::None, &[]), [CRASHES]);
    }

    #[test]
    fn a_pod_can_get_two_warnings() {
        let this = of_web("a", half());
        let all = [this.clone(), of_web("b", looping())];
        assert_eq!(warned(&this, &web(), &all), [LAST, CRASHES]);
        let all = [this.clone(), of_web("b", ready())];
        assert_eq!(warned(&this, &web(), &all), [CRASHES]);
        let all = [this.clone(), of_web("b", half())];
        assert_eq!(
            warned(&this, &web(), &all),
            [CRASHES],
            "the other runs as much"
        );
        let job = pod("a", "batch/v1", "Job", "migrate", looping());
        assert_eq!(warned(&job, &other("Job", "migrate"), &[]), [CRASHES]);
    }

    // Seen on kind: after a crash `kubectl get` says `Error` for a minute before it says
    // `CrashLoopBackOff` again.
    #[test]
    fn a_pod_that_has_just_crashed_again_keeps_crashing_too() {
        let ended = |code: i32, restarts: i32| {
            let mut c = container(json!({"terminated": {"exitCode": code}}));
            c["restartCount"] = restarts.into();
            c
        };
        let of = |field: &str, policy: &str, c: Value| {
            let mut pod = bare(json!({"phase": "Running", field: [c]}));
            pod.spec = from_value(json!({"containers": [], "restartPolicy": policy})).unwrap();
            warned(&pod, &Owner::None, &[])
        };
        const MAIN: &str = "containerStatuses";
        const INIT: &str = "initContainerStatuses";
        for (field, policy, c, warns) in [
            (MAIN, "Always", ended(1, 588), true),
            (MAIN, "Always", ended(0, 588), true),
            (MAIN, "OnFailure", ended(1, 2), true),
            (INIT, "Always", ended(1, 2), true),
            (MAIN, "Always", ended(1, 0), false),
            (MAIN, "Never", ended(1, 0), false),
            (MAIN, "OnFailure", ended(0, 2), false),
            (INIT, "Always", ended(0, 2), false),
        ] {
            let expected: &[&str] = if warns { &[CRASHES] } else { &[] };
            assert_eq!(
                of(field, policy, c.clone()),
                expected,
                "{field} {policy} {c}"
            );
        }
    }

    fn warned(pod: &Pod, owner: &Owner, all: &[Pod]) -> Vec<String> {
        warnings(pod, owner, Some(all), &HashMap::new())
    }

    #[test]
    fn a_pod_whose_replicaset_is_gone_is_gone_for_good() {
        let pod = of_web("web-1-x", ready());
        let says = "lab/web-1-x is gone for good: nothing starts it again.";
        assert_eq!(consequence(&pod, &Owner::None), Ok(says.into()));
        assert!(warned(&pod, &Owner::None, std::slice::from_ref(&pod)).is_empty());
    }

    #[test]
    fn a_pod_of_an_adopted_replicaset_runs_for_the_deployment_too() {
        let this = of_web("a", ready());
        let adopted = pod("b", "apps/v1", "ReplicaSet", "legacy", ready());
        let all = [this.clone(), adopted];
        let sets = HashMap::from([("u-web-1".to_owned(), true), ("u-legacy".to_owned(), true)]);
        let says = warnings(&this, &web(), Some(&all), &sets);
        assert_eq!(says, Vec::<String>::new());
    }

    // An Argo Rollout keeps pods in more than one ReplicaSet, and k8rs does not know which.
    #[test]
    fn the_last_pod_of_an_unknown_kind_behind_a_replicaset_is_not_claimed() {
        let this = of_web("a", ready());
        let all = std::slice::from_ref(&this);
        assert_eq!(
            warned(&this, &other("Rollout", "web"), all),
            Vec::<String>::new()
        );
        let last = "It is the last running pod of lab/web-1. The service stops until the new one is ready.";
        assert_eq!(warned(&this, &other("ReplicaSet", "web-1"), all), [last]);
    }

    #[test]
    fn a_pod_list_that_is_out_of_date_is_not_trusted() {
        let none = HashMap::new();
        let says = "k8rs cannot read the pods now. If this is the last running pod of lab/web, the \
                    service stops until the new one is ready.";
        assert_eq!(warnings(&of_web("a", ready()), &web(), None, &none), [says]);
        assert!(warnings(&bare(ready()), &Owner::None, None, &none).is_empty());
        let crash = of_web("a", looping());
        assert_eq!(warnings(&crash, &web(), None, &none), [CRASHES]);
    }

    // Without the right to read the ReplicaSet the Deployment is not known, only its name can be told.
    #[test]
    fn the_other_replicaset_of_a_deployment_counts_when_none_can_be_read() {
        let this = of_web("a", ready());
        let unread = other("ReplicaSet", "web-1");
        let beside = |owner: &str| {
            [
                this.clone(),
                pod("b", "apps/v1", "ReplicaSet", owner, ready()),
            ]
        };
        assert_eq!(
            warned(&this, &unread, &beside("web-2")),
            Vec::<String>::new()
        );
        assert_eq!(warned(&this, &unread, &beside("api-2")).len(), 1);
        let mut elsewhere = beside("web-2");
        elsewhere[1].metadata.namespace = Some("prod".into());
        assert_eq!(warned(&this, &unread, &elsewhere).len(), 1);
    }
}
