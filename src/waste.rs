use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::{PersistentVolumeClaim, Pod, Service};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;

use crate::drain::{phase, rank};
use crate::k8s::{Mark, Summary, bounded, matches_no_pod, plain};

// From this many evicted pods on, a namespace gets a row.
const EVICTED_PILE: usize = 5;
const NO_NAME: &str = "–";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WasteKind {
    OrphanService,
    // No pod matched it, but the pod list is out of date.
    UncheckedService,
    UnboundPvc,
    // The claim's volume was deleted under it.
    LostPvc,
    EvictedPile,
}

// Every text is ready for the screen: stripped and cut.
#[derive(Clone, Debug, PartialEq)]
pub struct WasteRow {
    pub kind: WasteKind,
    pub namespace: String,
    // Empty for a pile of pods.
    pub name: String,
    pub why: String,
    pub command: String,
}

// --- START FEATURE: waste-report ---
// Objects that do nothing or wait for something. `pods` are sorted by namespace, as their store is.
pub fn waste_report(
    services: &[Service],
    pods: &[Pod],
    pvcs: &[PersistentVolumeClaim],
    pods_stale: bool,
) -> Vec<WasteRow> {
    let orphans = services.iter().filter(|s| matches_no_pod(s, pods));
    let mut rows: Vec<WasteRow> = orphans
        .map(|s| orphan(s, pods_stale))
        .chain(pvcs.iter().filter_map(unbound))
        .chain(evicted_piles(pods))
        .collect();
    rows.sort_by(|a, b| {
        let key = |r: &WasteRow| rank(r.kind.mark());
        let place = |r: &WasteRow| (r.namespace.clone(), r.name.clone(), r.kind);
        key(a).cmp(&key(b)).then_with(|| place(a).cmp(&place(b)))
    });
    rows
}

fn described(kind: WasteKind, resource: &str, meta: &ObjectMeta, why: String) -> WasteRow {
    let text = |s: &Option<String>| bounded(s.as_deref().unwrap_or_default());
    let (namespace, name) = (text(&meta.namespace), text(&meta.name));
    WasteRow {
        kind,
        why,
        command: format!("kubectl describe {resource} {name} -n {namespace}"),
        namespace,
        name,
    }
}

fn orphan(service: &Service, pods_stale: bool) -> WasteRow {
    let (kind, why) = if pods_stale {
        (
            WasteKind::UncheckedService,
            "no pod matched it when the pods were last read",
        )
    } else {
        (
            WasteKind::OrphanService,
            "no pod matches it, so traffic sent to it goes nowhere",
        )
    };
    described(kind, "service", &service.metadata, why.into())
}

fn unbound(pvc: &PersistentVolumeClaim) -> Option<WasteRow> {
    let phase = pvc.status.as_ref().and_then(|s| s.phase.as_deref());
    let (kind, why) = match phase.unwrap_or_default() {
        "Bound" => return None,
        "Lost" => (WasteKind::LostPvc, "its disk is gone (Lost)".into()),
        "" => (WasteKind::UnboundPvc, "no disk yet".into()),
        other => (
            WasteKind::UnboundPvc,
            format!("no disk yet ({})", bounded(other)),
        ),
    };
    Some(described(kind, "pvc", &pvc.metadata, why))
}

fn is_evicted(pod: &Pod) -> bool {
    let reason = pod.status.as_ref().and_then(|s| s.reason.as_deref());
    phase(pod) == "Failed" && reason == Some("Evicted")
}

fn evicted_piles(pods: &[Pod]) -> impl Iterator<Item = WasteRow> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for pod in pods.iter().filter(|p| is_evicted(p)) {
        let namespace = pod.metadata.namespace.as_deref().unwrap_or_default();
        *counts.entry(namespace).or_default() += 1;
    }
    let piles = counts.into_iter().filter(|(_, n)| *n >= EVICTED_PILE);
    piles.map(|(namespace, count)| {
        let namespace = bounded(namespace);
        WasteRow {
            kind: WasteKind::EvictedPile,
            why: format!("{count} evicted pods are still listed"),
            command: format!(
                "kubectl get pods -n {namespace} --field-selector=status.phase=Failed"
            ),
            namespace,
            name: String::new(),
        }
    })
}

impl WasteKind {
    pub fn mark(self) -> Mark {
        match self {
            Self::OrphanService | Self::LostPvc => Mark::Error,
            Self::UnboundPvc | Self::EvictedPile => Mark::Warn,
            Self::UncheckedService => Mark::None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::OrphanService | Self::UncheckedService => "Service",
            Self::UnboundPvc | Self::LostPvc => "PVC",
            Self::EvictedPile => "Pods",
        }
    }

    fn advice(self) -> &'static str {
        match self {
            Self::OrphanService => {
                "Correct its selector, or remove the Service if nothing uses it."
            }
            Self::UncheckedService => {
                "Nothing yet: k8rs judges it once the pods can be read again."
            }
            Self::UnboundPvc => {
                "The command below shows the events that say why. Remove the claim if nothing uses it."
            }
            Self::LostPvc => {
                "The volume it was bound to was deleted. Remove the claim if nothing uses it."
            }
            Self::EvictedPile => {
                "kubectl describe pod says why each one was evicted. After that they can be deleted."
            }
        }
    }
}

impl WasteRow {
    // The cells of the table: KIND, NAMESPACE, NAME and WHY.
    pub fn cells(&self) -> Vec<String> {
        let name = if self.name.is_empty() {
            NO_NAME
        } else {
            &self.name
        };
        vec![
            self.kind.label().into(),
            self.namespace.clone(),
            name.into(),
            self.why.clone(),
        ]
    }

    pub fn title(&self) -> String {
        let (kind, namespace) = (self.kind.label(), &self.namespace);
        if self.name.is_empty() {
            format!("{kind} · {namespace}")
        } else {
            format!("{kind} · {namespace}/{}", self.name)
        }
    }

    pub fn summary(&self) -> Summary {
        let mut letters = self.why.chars();
        let first = letters.next().map(|c| c.to_ascii_uppercase());
        let sentence: String = first.into_iter().chain(letters).chain(['.']).collect();
        plain(&sentence, &[("What to do", self.kind.advice().into())])
    }
}
// --- END FEATURE: waste-report ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::{slim, slim_pvc, slim_service};
    use k8s_openapi::serde::de::DeserializeOwned;
    use k8s_openapi::serde_json::{Value, from_str, from_value, json};

    fn object<T: DeserializeOwned>(value: Value) -> T {
        from_value(value).unwrap()
    }

    fn fixture<T: DeserializeOwned>(path: &str) -> T {
        let path = format!("{}/tests/fixtures/{path}.json", env!("CARGO_MANIFEST_DIR"));
        from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn service(namespace: &str, name: &str, spec: Value) -> Service {
        slim_service(&object(
            json!({"metadata": {"name": name, "namespace": namespace}, "spec": spec}),
        ))
    }

    fn pod(namespace: &str, app: &str, status: Value) -> Pod {
        slim(&object(
            json!({"metadata": {"name": "p", "namespace": namespace,
            "labels": {"app": app}}, "spec": {"containers": []}, "status": status}),
        ))
    }

    fn claim(name: &str, status: Value) -> PersistentVolumeClaim {
        slim_pvc(&object(
            json!({"metadata": {"name": name, "namespace": "lab"}, "status": status}),
        ))
    }

    fn evicted(namespace: &str, count: usize) -> Vec<Pod> {
        vec![
            pod(
                namespace,
                "web",
                json!({"phase": "Failed", "reason": "Evicted"})
            );
            count
        ]
    }

    fn found(rows: &[WasteRow]) -> Vec<(WasteKind, &str, &str)> {
        rows.iter()
            .map(|r| (r.kind, r.namespace.as_str(), r.name.as_str()))
            .collect()
    }

    #[test]
    fn a_healthy_cluster_has_no_waste() {
        let services = [service("lab", "web", json!({"selector": {"app": "web"}}))];
        let pods = [pod("lab", "web", json!({"phase": "Running"}))];
        let claims = [claim("data", json!({"phase": "Bound"}))];
        assert!(waste_report(&services, &pods, &claims, false).is_empty());
        assert!(waste_report(&[], &[], &[], false).is_empty());
    }

    #[test]
    fn a_service_is_orphaned_when_no_live_pod_of_its_namespace_matches_every_label() {
        let selector = json!({"selector": {"app": "web"}});
        let services = [service("lab", "web", selector)];
        let running = json!({"phase": "Running"});
        let orphaned = |pods: &[Pod]| !waste_report(&services, pods, &[], false).is_empty();
        assert!(orphaned(&[]));
        assert!(orphaned(&[pod("lab", "db", running.clone())]));
        assert!(orphaned(&[pod("shop", "web", running.clone())]));
        assert!(orphaned(&[pod(
            "lab",
            "web",
            json!({"phase": "Succeeded"})
        )]));
        assert!(!orphaned(&[pod("lab", "web", json!({"phase": "Pending"}))]));
        let two = json!({"selector": {"app": "web", "tier": "front"}});
        let two = [service("lab", "web", two)];
        assert_eq!(
            waste_report(&two, &[pod("lab", "web", running)], &[], false).len(),
            1
        );
    }

    #[test]
    fn a_service_without_a_selector_or_with_an_external_name_is_skipped() {
        for spec in [
            json!({}),
            json!({"selector": {}}),
            json!({"type": "ExternalName", "externalName": "a.b", "selector": {"app": "x"}}),
        ] {
            assert!(waste_report(&[service("lab", "s", spec)], &[], &[], false).is_empty());
        }
    }

    #[test]
    fn a_claim_that_is_not_bound_is_listed_and_a_lost_one_is_an_error() {
        let claims = [
            claim("a", json!({"phase": "Pending"})),
            claim("b", json!({"phase": "Lost"})),
            claim("c", json!({})),
            claim("d", json!({"phase": "Bound"})),
        ];
        let rows = waste_report(&[], &[], &claims, false);
        let shown: Vec<_> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.kind.mark(), r.why.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("b", Mark::Error, "its disk is gone (Lost)"),
                ("a", Mark::Warn, "no disk yet (Pending)"),
                ("c", Mark::Warn, "no disk yet"),
            ]
        );
        assert_eq!(rows[1].command, "kubectl describe pvc a -n lab");
    }

    #[test]
    fn evicted_pods_get_one_row_per_namespace_from_five_on() {
        assert!(waste_report(&[], &evicted("lab", EVICTED_PILE - 1), &[], false).is_empty());
        let mut pods = evicted("lab", EVICTED_PILE);
        pods.extend(evicted("shop", 7));
        let rows = waste_report(&[], &pods, &[], false);
        assert_eq!(
            found(&rows),
            [
                (WasteKind::EvictedPile, "lab", ""),
                (WasteKind::EvictedPile, "shop", "")
            ]
        );
        assert_eq!(rows[1].title(), "Pods · shop");
        assert_eq!(
            rows[1].cells(),
            ["Pods", "shop", "–", "7 evicted pods are still listed"]
        );
        assert_eq!(
            rows[1].command,
            "kubectl get pods -n shop --field-selector=status.phase=Failed"
        );
    }

    #[test]
    fn failed_pods_that_were_not_evicted_are_no_waste() {
        let broken: Pod = fixture("jobs/broken-job-pod");
        assert_eq!(phase(&broken), "Failed");
        assert!(waste_report(&[], &vec![slim(&broken); 10], &[], false).is_empty());
        let running = pod(
            "lab",
            "web",
            json!({"phase": "Running", "reason": "Evicted"}),
        );
        assert!(waste_report(&[], &vec![running; 10], &[], false).is_empty());
    }

    #[test]
    fn the_captured_objects_of_the_test_cluster_give_their_rows_errors_first() {
        let claims = ["unbound", "data"].map(|n| slim_pvc(&fixture(&format!("pvcs/{n}"))));
        let services = [slim_service(&fixture("services/orphan"))];
        let rows = waste_report(&services, &[], &claims, false);
        assert_eq!(
            found(&rows),
            [
                (WasteKind::OrphanService, "lab", "orphan"),
                (WasteKind::UnboundPvc, "lab", "unbound")
            ]
        );
        assert_eq!(rows[0].title(), "Service · lab/orphan");
        assert_eq!(
            rows[0].summary(),
            plain(
                "No pod matches it, so traffic sent to it goes nowhere.",
                &[(
                    "What to do",
                    "Correct its selector, or remove the Service if nothing uses it.".into()
                )]
            )
        );
    }

    #[test]
    fn hostile_text_is_stripped_and_bounded() {
        let long = "n".repeat(10_000);
        let services = [service(
            &long,
            "a\u{1b}[2Jb",
            json!({"selector": {"app": "x"}}),
        )];
        let claims = [claim("c", json!({"phase": format!("\u{7}{long}")}))];
        let pods = evicted(&format!("\u{1b}{long}"), EVICTED_PILE);
        let rows = waste_report(&services, &pods, &claims, false);
        assert_eq!(rows.len(), 3);
        for row in rows {
            for text in row.cells().into_iter().chain([row.command, row.why]) {
                assert!(!text.chars().any(char::is_control), "{text}");
                assert!(text.chars().count() < 1000);
            }
        }
    }
}
