use std::collections::{BTreeMap, HashSet};

use k8s_openapi::api::core::v1::{Node, Pod};
use k8s_openapi::api::policy::v1::PodDisruptionBudget;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference;

use crate::k8s::{MIRROR_ANNOTATION, condition_true, labels_match};

// The texts are as the API sent them, because a later call needs the exact name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PodRef {
    pub namespace: String,
    pub name: String,
    pub uid: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SkipReason {
    DaemonSet,
    Static,
    Finished,
}

#[derive(Debug, PartialEq)]
pub enum Blocker {
    Pdb {
        namespace: String,
        name: String,
        pods: Vec<PodRef>,
    },
    NoController(PodRef),
    EmptyDir(PodRef),
}

impl Blocker {
    pub fn pods(&self) -> &[PodRef] {
        match self {
            Self::Pdb { pods, .. } => pods,
            Self::NoController(pod) | Self::EmptyDir(pod) => std::slice::from_ref(pod),
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct DrainReport {
    pub evicted: Vec<PodRef>,
    pub skipped: Vec<(PodRef, SkipReason)>,
    pub blockers: Vec<Blocker>,
}

fn pod_ref(pod: &Pod) -> PodRef {
    let meta = &pod.metadata;
    PodRef {
        namespace: meta.namespace.clone().unwrap_or_default(),
        name: meta.name.clone().unwrap_or_default(),
        uid: meta.uid.clone().unwrap_or_default(),
    }
}

pub fn node_name(pod: &Pod) -> Option<&str> {
    pod.spec.as_ref().and_then(|s| s.node_name.as_deref())
}

fn phase(pod: &Pod) -> &str {
    let status = pod.status.as_ref();
    status.and_then(|s| s.phase.as_deref()).unwrap_or_default()
}

fn controller(pod: &Pod) -> Option<&OwnerReference> {
    let mut owners = pod.metadata.owner_references.iter().flatten();
    owners.find(|o| o.controller == Some(true))
}

fn skip_reason(pod: &Pod) -> Option<SkipReason> {
    let annotations = pod.metadata.annotations.as_ref();
    // OpenKruise has a DaemonSet of its own, which kubectl does not leave alone.
    let of_daemonset = |o: &OwnerReference| o.kind == "DaemonSet" && o.api_version == "apps/v1";
    if controller(pod).is_some_and(of_daemonset) {
        Some(SkipReason::DaemonSet)
    } else if annotations.is_some_and(|a| a.contains_key(MIRROR_ANNOTATION)) {
        Some(SkipReason::Static)
    } else if matches!(phase(pod), "Succeeded" | "Failed") {
        Some(SkipReason::Finished)
    } else {
        None
    }
}

fn has_empty_dir(pod: &Pod) -> bool {
    let spec = pod.spec.as_ref();
    let mut volumes = spec.and_then(|s| s.volumes.as_ref()).into_iter().flatten();
    volumes.any(|v| v.empty_dir.is_some())
}

// The API server evicts a pending or terminating pod without asking its budget.
fn asks_budget(pod: &Pod) -> bool {
    phase(pod) != "Pending" && pod.metadata.deletion_timestamp.is_none()
}

fn budget_covers(pdb: &PodDisruptionBudget, pod: &Pod) -> bool {
    let selector = pdb.spec.as_ref().and_then(|s| s.selector.as_ref());
    let labels = pod.metadata.labels.as_ref();
    pdb.metadata.namespace == pod.metadata.namespace
        && selector.is_some_and(|s| labels_match(s, labels.unwrap_or(&Default::default())))
}

// The rules of the API server's eviction call: a pod that is not ready may leave when the policy
// says so or the healthy ones are enough, and a budget its controller has not caught up with
// allows nothing.
fn refuses(pdb: &PodDisruptionBudget, pod: &Pod) -> bool {
    let status = pdb.status.clone().unwrap_or_default();
    let policy = pdb.spec.as_ref();
    let policy = policy.and_then(|s| s.unhealthy_pod_eviction_policy.as_deref());
    let (healthy, wanted) = (
        status.current_healthy.unwrap_or(0),
        status.desired_healthy.unwrap_or(0),
    );
    let conditions = pod.status.as_ref().and_then(|s| s.conditions.as_deref());
    let ready = condition_true(conditions.unwrap_or_default(), "Ready");
    if !ready && (policy == Some("AlwaysAllow") || (healthy >= wanted && wanted > 0)) {
        return false;
    }
    status.disruptions_allowed.unwrap_or(0) <= 0
        || status.observed_generation.unwrap_or(0) < pdb.metadata.generation.unwrap_or(0)
}

// --- START FEATURE: drain-report ---
// What `kubectl drain --ignore-daemonsets` would evict, leave or refuse, plus the budgets, which
// its client dry run does not check. `disruptionsAllowed` is read, never recomputed. `evicted` is every pod that has to go, the blocked ones too.
pub fn drain_report<'a>(
    node: &Node,
    pods: impl IntoIterator<Item = &'a Pod>,
    pdbs: &[PodDisruptionBudget],
) -> DrainReport {
    let name = node.metadata.name.as_deref();
    let here = |p: &&Pod| name.is_some() && node_name(p) == name;
    let mut skipped = Vec::new();
    let mut leaving = Vec::new();
    for pod in pods.into_iter().filter(here) {
        match skip_reason(pod) {
            Some(reason) => skipped.push((pod_ref(pod), reason)),
            None => leaving.push(pod),
        }
    }

    let mut held: BTreeMap<usize, Vec<PodRef>> = BTreeMap::new();
    for pod in leaving.iter().filter(|p| asks_budget(p)) {
        let all = pdbs.iter().enumerate();
        let over: Vec<_> = all.filter(|(_, b)| budget_covers(b, pod)).collect();
        // The API server cannot evict a pod of two budgets, whatever they allow.
        for (i, _) in over
            .iter()
            .filter(|(_, b)| over.len() > 1 || refuses(b, pod))
        {
            held.entry(*i).or_default().push(pod_ref(pod));
        }
    }
    let budgets = held.into_iter().map(|(i, pods)| Blocker::Pdb {
        namespace: pdbs[i].metadata.namespace.clone().unwrap_or_default(),
        name: pdbs[i].metadata.name.clone().unwrap_or_default(),
        pods,
    });
    let alone = leaving.iter().filter(|p| controller(p).is_none());
    let local = leaving.iter().filter(|p| has_empty_dir(p));
    let blockers = budgets
        .chain(alone.map(|p| Blocker::NoController(pod_ref(p))))
        .chain(local.map(|p| Blocker::EmptyDir(pod_ref(p))))
        .collect();

    DrainReport {
        evicted: leaving.iter().map(|p| pod_ref(p)).collect(),
        skipped,
        blockers,
    }
}

impl DrainReport {
    // How many pods block; one with two reasons counts once.
    pub fn blocked(&self) -> usize {
        let pods = self.blockers.iter().flat_map(Blocker::pods);
        pods.collect::<HashSet<_>>().len()
    }
}
// --- END FEATURE: drain-report ---

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::serde::de::DeserializeOwned;
    use k8s_openapi::serde_json::{Value, from_value, json};

    fn object<T: DeserializeOwned>(value: Value) -> T {
        from_value(value).unwrap()
    }

    // A running pod of a ReplicaSet on node `n1`, labelled `app=web`.
    fn pod(name: &str) -> Pod {
        object(json!({
            "metadata": {"name": name, "namespace": "lab", "uid": name, "labels": {"app": "web"},
                "ownerReferences": [owner("apps/v1", "ReplicaSet")]},
            "spec": {"nodeName": "n1", "containers": []},
            "status": {"phase": "Running"}}))
    }

    fn owner(api: &str, kind: &str) -> Value {
        json!({"apiVersion": api, "kind": kind, "name": "o", "uid": "o", "controller": true})
    }

    fn owned_by(name: &str, api: &str, kind: &str) -> Pod {
        let mut p = pod(name);
        p.metadata.owner_references = Some(vec![object(owner(api, kind))]);
        p
    }

    fn in_phase(name: &str, phase: &str) -> Pod {
        let mut p = pod(name);
        p.status.as_mut().unwrap().phase = Some(phase.into());
        p
    }

    fn alone(name: &str) -> Pod {
        let mut p = pod(name);
        p.metadata.owner_references = None;
        p
    }

    fn with_empty_dir(name: &str) -> Pod {
        let mut p = pod(name);
        let volumes = json!([{"name": "config", "configMap": {}}, {"name": "tmp", "emptyDir": {}}]);
        p.spec.as_mut().unwrap().volumes = object(volumes);
        p
    }

    fn budget(selector: Value, status: Value) -> PodDisruptionBudget {
        object(json!({"metadata": {"name": "web", "namespace": "lab"},
            "spec": {"selector": selector}, "status": status}))
    }

    fn full_budget() -> PodDisruptionBudget {
        budget(
            json!({"matchLabels": {"app": "web"}}),
            json!({"disruptionsAllowed": 0}),
        )
    }

    fn report(pods: &[Pod], pdbs: &[PodDisruptionBudget]) -> DrainReport {
        drain_report(
            &object(json!({"metadata": {"name": "n1"}})),
            &pods.iter().map(crate::k8s::slim).collect::<Vec<_>>(),
            &pdbs.iter().map(crate::k8s::slim_pdb).collect::<Vec<_>>(),
        )
    }

    fn refs(names: &[&str]) -> Vec<PodRef> {
        let pod = |n: &&str| PodRef {
            namespace: "lab".into(),
            name: (*n).into(),
            uid: (*n).into(),
        };
        names.iter().map(pod).collect()
    }

    fn held(names: &[&str]) -> Vec<Blocker> {
        vec![Blocker::Pdb {
            namespace: "lab".into(),
            name: "web".into(),
            pods: refs(names),
        }]
    }

    #[test]
    fn a_pod_of_a_replicaset_can_move_and_other_nodes_do_not_count() {
        let mut elsewhere = pod("b");
        elsewhere.spec.as_mut().unwrap().node_name = Some("n2".into());
        let mut unscheduled = pod("c");
        unscheduled.spec.as_mut().unwrap().node_name = None;
        let r = report(&[pod("a"), elsewhere, unscheduled], &[]);
        assert_eq!(r.evicted, refs(&["a"]));
        assert!(r.skipped.is_empty() && r.blockers.is_empty());
    }

    #[test]
    fn daemonset_static_and_finished_pods_stay_and_never_block() {
        let mut mirror = owned_by("static", "v1", "Node");
        mirror.metadata.annotations = Some([(MIRROR_ANNOTATION.into(), "hash".into())].into());
        let mut done = in_phase("done", "Succeeded");
        done.metadata.owner_references = None;
        let pods = [
            owned_by("ds", "apps/v1", "DaemonSet"),
            mirror,
            done,
            in_phase("failed", "Failed"),
        ];
        let r = report(&pods, &[full_budget()]);
        let reasons = [
            SkipReason::DaemonSet,
            SkipReason::Static,
            SkipReason::Finished,
            SkipReason::Finished,
        ];
        let names = refs(&["ds", "static", "done", "failed"]);
        assert_eq!(
            r.skipped,
            names.into_iter().zip(reasons).collect::<Vec<_>>()
        );
        assert!(r.evicted.is_empty() && r.blockers.is_empty());
    }

    #[test]
    fn a_daemonset_of_another_api_group_is_evicted_as_kubectl_does() {
        let r = report(
            &[owned_by("a", "apps.kruise.io/v1alpha1", "DaemonSet")],
            &[],
        );
        assert_eq!(r.evicted, refs(&["a"]));
    }

    #[test]
    fn a_pod_without_a_controller_blocks() {
        let mut only_owned = pod("b");
        only_owned.metadata.owner_references.as_mut().unwrap()[0].controller = None;
        let r = report(&[alone("a"), only_owned], &[]);
        let blockers = refs(&["a", "b"]).into_iter().map(Blocker::NoController);
        assert_eq!(r.blockers, blockers.collect::<Vec<_>>());
    }

    #[test]
    fn a_pod_with_an_empty_dir_blocks() {
        let r = report(&[with_empty_dir("a")], &[]);
        let want = refs(&["a"]).into_iter().map(Blocker::EmptyDir);
        assert_eq!(r.blockers, want.collect::<Vec<_>>());
    }

    #[test]
    fn a_budget_that_allows_nothing_blocks_its_pods_which_still_have_to_go() {
        let mut other = pod("c");
        other.metadata.labels = None;
        let r = report(&[pod("a"), pod("b"), other], &[full_budget()]);
        assert_eq!(r.blockers, held(&["a", "b"]));
        assert_eq!(r.evicted, refs(&["a", "b", "c"]));
        assert_eq!(r.blocked(), 2);
    }

    #[test]
    fn a_budget_blocks_only_while_it_allows_no_eviction() {
        let selector = || json!({"matchLabels": {"app": "web"}});
        let one = budget(selector(), json!({"disruptionsAllowed": 1}));
        assert!(report(&[pod("a")], &[one]).blockers.is_empty());
        let unset = budget(selector(), Value::Null);
        assert_eq!(report(&[pod("a")], &[unset]).blockers, held(&["a"]));
    }

    #[test]
    fn an_empty_budget_selector_covers_its_namespace_and_a_missing_one_nothing() {
        let zero = || json!({"disruptionsAllowed": 0});
        let mut elsewhere = pod("b");
        elsewhere.metadata.namespace = Some("shop".into());
        let pods = [pod("a"), elsewhere];
        let everything = budget(json!({}), zero());
        assert_eq!(report(&pods, &[everything]).blockers, held(&["a"]));
        let nothing = budget(Value::Null, zero());
        assert!(report(&pods, &[nothing]).blockers.is_empty());
    }

    #[test]
    fn a_pending_or_terminating_pod_is_evicted_without_its_budget() {
        let mut going = pod("b");
        going.metadata.deletion_timestamp = object(json!("2026-12-25T00:00:00Z"));
        let r = report(&[in_phase("a", "Pending"), going], &[full_budget()]);
        assert_eq!(r.evicted, refs(&["a", "b"]));
        assert!(r.blockers.is_empty());
    }

    #[test]
    fn a_pod_with_three_reasons_is_counted_once() {
        let mut p = with_empty_dir("a");
        p.metadata.owner_references = None;
        let r = report(&[p], &[full_budget()]);
        assert_eq!((r.blockers.len(), r.blocked()), (3, 1));
    }

    #[test]
    fn a_pod_of_two_budgets_is_blocked_whatever_they_allow() {
        let spare = || {
            budget(
                json!({"matchLabels": {"app": "web"}}),
                json!({"disruptionsAllowed": 1}),
            )
        };
        let mut other = pod("b");
        other.metadata.labels = None;
        let mut all = budget(json!({}), json!({"disruptionsAllowed": 1}));
        all.metadata.name = Some("all".into());
        let r = report(&[pod("a"), other], &[spare(), all]);
        assert_eq!((r.blockers.len(), r.blocked()), (2, 1));
        assert!(r.blockers.iter().all(|b| b.pods() == refs(&["a"])));
    }

    #[test]
    fn a_budget_the_controller_has_not_caught_up_with_blocks() {
        let mut stale = budget(
            json!({}),
            json!({"disruptionsAllowed": 1, "observedGeneration": 1}),
        );
        stale.metadata.generation = Some(2);
        assert_eq!(report(&[pod("a")], &[stale]).blockers, held(&["a"]));
    }

    #[test]
    fn a_pod_that_is_not_ready_may_leave_when_the_healthy_ones_are_enough() {
        let mut ready = pod("ready");
        ready.status.as_mut().unwrap().conditions =
            object(json!([{"type": "Ready", "status": "True"}]));
        let pods = [pod("a"), ready];
        let with = |healthy: i32, wanted: i32, policy: Value| {
            let status = json!({"disruptionsAllowed": 0, "currentHealthy": healthy,
                "desiredHealthy": wanted});
            let mut b = budget(json!({}), status);
            b.spec.as_mut().unwrap().unhealthy_pod_eviction_policy = object(policy);
            report(&pods, &[b]).blockers
        };
        assert_eq!(with(2, 2, Value::Null), held(&["ready"]));
        assert_eq!(with(1, 2, Value::Null), held(&["a", "ready"]));
        assert_eq!(with(0, 0, Value::Null), held(&["a", "ready"]));
        assert_eq!(with(1, 2, json!("AlwaysAllow")), held(&["ready"]));
    }
}
