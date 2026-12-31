use std::collections::{BTreeMap, HashMap, HashSet};

use k8s_openapi::api::core::v1::{PersistentVolumeClaim, Pod, Service};
use k8s_openapi::api::networking::v1::{Ingress, IngressBackend};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;

use crate::drain::{phase, rank};
use crate::k8s::{
    Mark, ShellCommand, Summary, bounded, cut_text, matches_no_pod, named_command, plain,
};
use crate::rules::EVICTED;

// From this many evicted pods on, a namespace gets a row.
const EVICTED_PILE: usize = 5;
const DEFAULT_BACKEND: &str = "the default backend";
const ANNOTATION_PORT: &str = "use-annotation";
const NO_NAME: &str = "–";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WasteKind {
    OrphanService,
    // No pod matched it, but the pod list is out of date.
    UncheckedService,
    // The Service it names does not exist.
    DeadIngressBackend,
    // No pod matches the Service it names.
    PodlessIngressBackend,
    UncheckedIngressBackend,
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
    // What tells the rows of one Ingress apart: path and Service. Empty for every other object.
    pub backend: String,
    pub why: String,
    pub command: ShellCommand,
}

// --- START FEATURE: waste-report ---
// Objects that do nothing or wait for something. `pods` are sorted by namespace, as their store is.
pub fn waste_report(
    services: &[Service],
    pods: &[Pod],
    pvcs: &[PersistentVolumeClaim],
    ingresses: &[Ingress],
    pods_stale: bool,
) -> Vec<WasteRow> {
    let judged = services.iter();
    let podless: Podless = judged
        .map(|s| (place(&s.metadata), matches_no_pod(s, pods)))
        .collect();
    let orphans = services.iter().filter(|s| podless[&place(&s.metadata)]);
    let dead = |i| dead_backends(i, &podless, pods_stale);
    let mut rows: Vec<WasteRow> = orphans
        .map(|s| orphan(s, pods_stale))
        .chain(ingresses.iter().flat_map(dead))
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

// Every Service by namespace and name, and whether it matches no pod.
type Podless<'a> = HashMap<(&'a str, &'a str), bool>;

fn place(meta: &ObjectMeta) -> (&str, &str) {
    let namespace = meta.namespace.as_deref().unwrap_or_default();
    (namespace, meta.name.as_deref().unwrap_or_default())
}

fn described(kind: WasteKind, resource: &'static str, meta: &ObjectMeta, why: String) -> WasteRow {
    let text = |s: &Option<String>| bounded(s.as_deref().unwrap_or_default());
    let (namespace, name) = (text(&meta.namespace), text(&meta.name));
    WasteRow {
        kind,
        why,
        command: named_command(
            ShellCommand::from("kubectl describe").word(resource),
            &[&name],
            ShellCommand::default().namespace(Some(&namespace)),
        ),
        namespace,
        name,
        backend: String::new(),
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

// Each backend after the host and path that lead to it.
fn backends(ingress: &Ingress) -> impl Iterator<Item = (String, &IngressBackend)> {
    let spec = ingress.spec.as_ref();
    let default = spec.and_then(|s| s.default_backend.as_ref());
    let rules = spec.and_then(|s| s.rules.as_deref()).unwrap_or_default();
    let paths = rules.iter().flat_map(|rule| {
        let host = rule.host.as_deref().unwrap_or_default();
        let paths = rule.http.iter().flat_map(|http| &http.paths);
        paths.map(move |p| {
            let route = format!("{host}{}", p.path.as_deref().unwrap_or_default());
            let route = if route.is_empty() { "/".into() } else { route };
            (cut_text(&route), &p.backend)
        })
    });
    default
        .map(|b| (DEFAULT_BACKEND.into(), b))
        .into_iter()
        .chain(paths)
}

fn dead_backends(ingress: &Ingress, podless: &Podless, pods_stale: bool) -> Vec<WasteRow> {
    let (namespace, _) = place(&ingress.metadata);
    let dead = |(route, backend): (String, &IngressBackend)| {
        let service = service_name(backend)?;
        let (kind, fault) = match podless.get(&(namespace, service)) {
            Some(false) => return None,
            None => (WasteKind::DeadIngressBackend, "does not exist"),
            Some(true) if pods_stale => (
                WasteKind::UncheckedIngressBackend,
                "matched no pod when the pods were last read",
            ),
            Some(true) => (WasteKind::PodlessIngressBackend, "matches no pod"),
        };
        let service = cut_text(service);
        // The route can be long, so what is wrong comes before it.
        let why = format!("Service {service} {fault}; {route} sends traffic to it");
        let row = described(kind, "ingress", &ingress.metadata, why);
        let backend = format!("{route} {service}");
        Some(WasteRow { backend, ..row })
    };
    // One path can be listed once per path type; those rows would read the same.
    let mut seen = HashSet::new();
    let rows = backends(ingress).filter_map(dead);
    rows.filter(|r| seen.insert(r.backend.clone())).collect()
}

// The AWS load balancer controller names an action of an annotation in place of a Service.
fn service_name(backend: &IngressBackend) -> Option<&str> {
    let service = backend.service.as_ref()?;
    let port = service.port.as_ref().and_then(|p| p.name.as_deref());
    (port != Some(ANNOTATION_PORT)).then_some(service.name.as_str())
}

fn unbound(pvc: &PersistentVolumeClaim) -> Option<WasteRow> {
    let phase = pvc.status.as_ref().and_then(|s| s.phase.as_deref());
    let (kind, why) = match phase.unwrap_or_default() {
        "Bound" => return None,
        "Lost" => (WasteKind::LostPvc, "its disk is gone (Lost)".into()),
        "" => (WasteKind::UnboundPvc, "no disk yet".into()),
        other => (
            WasteKind::UnboundPvc,
            format!("no disk yet ({})", cut_text(other)),
        ),
    };
    Some(described(kind, "pvc", &pvc.metadata, why))
}

fn is_evicted(pod: &Pod) -> bool {
    let reason = pod.status.as_ref().and_then(|s| s.reason.as_deref());
    phase(pod) == "Failed" && reason == Some(EVICTED)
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
            command: ShellCommand::from("kubectl get pods")
                .namespace(Some(&namespace))
                .then(" --field-selector=status.phase=Failed"),
            namespace,
            name: String::new(),
            backend: String::new(),
        }
    })
}

impl WasteKind {
    // A Service without pods may belong to a workload that is scaled to 0 on purpose.
    pub fn mark(self) -> Mark {
        match self {
            Self::DeadIngressBackend | Self::LostPvc => Mark::Error,
            Self::OrphanService
            | Self::PodlessIngressBackend
            | Self::UnboundPvc
            | Self::EvictedPile => Mark::Warn,
            Self::UncheckedService | Self::UncheckedIngressBackend => Mark::None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::OrphanService | Self::UncheckedService => "Service",
            Self::DeadIngressBackend
            | Self::PodlessIngressBackend
            | Self::UncheckedIngressBackend => "Ingress",
            Self::UnboundPvc | Self::LostPvc => "PVC",
            Self::EvictedPile => "Pods",
        }
    }

    fn advice(self) -> &'static str {
        match self {
            Self::OrphanService => "Nothing if scaled to 0. Else fix its selector, or remove it.",
            Self::PodlessIngressBackend => {
                "Nothing if scaled to 0. Else point it at a Service that has pods."
            }
            Self::DeadIngressBackend => {
                "Point it at a Service that has pods, or remove it if nothing uses it."
            }
            Self::UncheckedService | Self::UncheckedIngressBackend => {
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

    // Tells the rows apart: an Ingress has one for each of its dead backends.
    pub fn key(&self) -> String {
        format!("{} {}", self.title(), self.backend)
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
    use crate::k8s::{slim, slim_ingress, slim_pvc, slim_service};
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

    fn ingress(namespace: &str, name: &str, spec: Value) -> Ingress {
        slim_ingress(&object(
            json!({"metadata": {"name": name, "namespace": namespace}, "spec": spec}),
        ))
    }

    fn to(service: &str) -> Value {
        json!({"service": {"name": service, "port": {"number": 80}}})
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
        assert!(waste_report(&services, &pods, &claims, &[], false).is_empty());
        assert!(waste_report(&[], &[], &[], &[], false).is_empty());
    }

    #[test]
    fn a_service_is_orphaned_when_no_live_pod_of_its_namespace_matches_every_label() {
        let selector = json!({"selector": {"app": "web"}});
        let services = [service("lab", "web", selector)];
        let running = json!({"phase": "Running"});
        let orphaned = |pods: &[Pod]| !waste_report(&services, pods, &[], &[], false).is_empty();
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
            waste_report(&two, &[pod("lab", "web", running)], &[], &[], false).len(),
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
            assert!(waste_report(&[service("lab", "s", spec)], &[], &[], &[], false).is_empty());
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
        let rows = waste_report(&[], &[], &claims, &[], false);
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

    // `web` and `by-hand` are fine, `orphan` has no pod, and `far` is in another namespace.
    fn backend_whys(spec: Value, stale: bool) -> Vec<(Mark, String)> {
        let services = [
            service("lab", "web", json!({"selector": {"app": "web"}})),
            service("lab", "orphan", json!({"selector": {"app": "none"}})),
            service("lab", "by-hand", json!({})),
            service("shop", "far", json!({"selector": {"app": "web"}})),
        ];
        let pods = ["lab", "shop"].map(|ns| pod(ns, "web", json!({"phase": "Running"})));
        let ingresses = [ingress("lab", "i", spec)];
        let rows = waste_report(&services, &pods, &[], &ingresses, stale);
        let rows = rows.into_iter().filter(|r| r.kind.label() == "Ingress");
        rows.map(|r| (r.kind.mark(), r.why)).collect()
    }

    #[test]
    fn an_ingress_whose_backends_have_pods_or_no_selector_is_no_waste() {
        let bucket = json!({"resource": {"kind": "Bucket", "name": "b"}});
        let healthy = json!({"defaultBackend": to("web"), "rules": [{"http": {"paths": [
            {"path": "/", "backend": to("web"), "pathType": "Exact"},
            {"path": "/hand", "backend": to("by-hand"), "pathType": "Exact"},
            {"path": "/b", "backend": bucket, "pathType": "Exact"}]}}]});
        assert!(backend_whys(healthy, false).is_empty());
        assert!(backend_whys(json!({}), false).is_empty());
    }

    #[test]
    fn an_ingress_has_a_row_per_backend_that_leads_nowhere() {
        let spec = json!({"defaultBackend": to("gone"), "rules": [
            {"host": "a.example", "http": {"paths": [
                {"path": "/o", "backend": to("orphan"), "pathType": "Exact"}]}},
            {"http": {"paths": [{"backend": to("far"), "pathType": "Exact"}]}}]});
        let missing = [
            "Service gone does not exist; the default backend sends traffic to it",
            "Service far does not exist; / sends traffic to it",
        ]
        .map(|why| (Mark::Error, why.to_owned()));
        let orphan = |mark, fault| {
            let why = format!("Service orphan {fault}; a.example/o sends traffic to it");
            (mark, why)
        };
        let [first, last] = missing.clone();
        let no_pod = orphan(Mark::Warn, "matches no pod");
        assert_eq!(backend_whys(spec.clone(), false), [first, last, no_pod]);
        let [first, second] = missing;
        let unchecked = orphan(Mark::None, "matched no pod when the pods were last read");
        assert_eq!(backend_whys(spec, true), [first, second, unchecked]);
    }

    #[test]
    fn the_rows_of_one_ingress_have_keys_of_their_own() {
        let path =
            |kind: &str, name: &str| json!({"path": "/api", "pathType": kind, "backend": to(name)});
        let paths = [path("Exact", "x"), path("Prefix", "x"), path("Prefix", "y")];
        let spec = json!({"defaultBackend": to("x"), "rules": [{"http": {"paths": paths}}]});
        let rows = waste_report(&[], &[], &[], &[ingress("lab", "i", spec)], false);
        let keys: std::collections::HashSet<_> = rows.iter().map(WasteRow::key).collect();
        assert_eq!((rows.len(), keys.len()), (3, 3));
        assert_eq!(rows[0].command, "kubectl describe ingress i -n lab");
    }

    #[test]
    fn a_backend_that_names_an_annotation_is_no_service() {
        let action =
            json!({"service": {"name": "ssl-redirect", "port": {"name": "use-annotation"}}});
        assert!(backend_whys(json!({"defaultBackend": action}), false).is_empty());
        let named = json!({"service": {"name": "gone", "port": {"name": "http"}}});
        assert_eq!(
            backend_whys(json!({"defaultBackend": named}), false).len(),
            1
        );
    }

    #[test]
    fn evicted_pods_get_one_row_per_namespace_from_five_on() {
        assert!(waste_report(&[], &evicted("lab", EVICTED_PILE - 1), &[], &[], false).is_empty());
        let mut pods = evicted("lab", EVICTED_PILE);
        pods.extend(evicted("shop", 7));
        let rows = waste_report(&[], &pods, &[], &[], false);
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
        assert!(waste_report(&[], &vec![slim(&broken); 10], &[], &[], false).is_empty());
        let running = pod(
            "lab",
            "web",
            json!({"phase": "Running", "reason": "Evicted"}),
        );
        assert!(waste_report(&[], &vec![running; 10], &[], &[], false).is_empty());
    }

    #[test]
    fn the_captured_objects_of_the_test_cluster_give_their_rows_errors_first() {
        let claims = ["unbound", "data"].map(|n| slim_pvc(&fixture(&format!("pvcs/{n}"))));
        let services = [slim_service(&fixture("services/orphan"))];
        let ingresses = [slim_ingress(&fixture("ingresses/dead-end"))];
        let mut rows = waste_report(&services, &[], &claims, &ingresses, false);
        assert_eq!(
            found(&rows),
            [
                (WasteKind::DeadIngressBackend, "lab", "dead-end"),
                (WasteKind::PodlessIngressBackend, "lab", "dead-end"),
                (WasteKind::OrphanService, "lab", "orphan"),
                (WasteKind::UnboundPvc, "lab", "unbound")
            ]
        );
        let dead: Vec<_> = rows.drain(..2).map(|r| r.why).collect();
        assert_eq!(
            dead,
            [
                "Service nothing-here does not exist; /missing sends traffic to it",
                "Service orphan matches no pod; /orphan sends traffic to it"
            ]
        );
        assert_eq!(rows[0].title(), "Service · lab/orphan");
        assert_eq!(
            rows[0].summary(),
            plain(
                "No pod matches it, so traffic sent to it goes nowhere.",
                &[(
                    "What to do",
                    "Nothing if scaled to 0. Else fix its selector, or remove it.".into()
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
        let paths = json!([{"path": format!("/\u{1b}{long}"), "pathType": "Prefix",
            "backend": to(&format!("\u{7}{long}"))}]);
        let rules = json!([{"host": format!("\u{1b}{long}"), "http": {"paths": paths}}]);
        let spec = json!({"defaultBackend": to("\u{1b}x"), "rules": rules});
        let ingresses = [ingress(&long, "i\u{1b}", spec)];
        let rows = waste_report(&services, &pods, &claims, &ingresses, false);
        assert_eq!(rows.len(), 5);
        for row in rows {
            for text in row
                .cells()
                .into_iter()
                .chain([row.key(), row.command.to_string(), row.why])
            {
                assert!(!text.chars().any(char::is_control), "{text}");
                assert!(text.chars().count() < 2000);
            }
        }
    }

    #[test]
    fn a_cut_route_and_a_cut_phase_have_a_mark() {
        let long = "a".repeat(450);
        let path = format!("/{long}");
        let spec = json!({"rules": [{"http": {"paths": [
            {"path": path, "pathType": "Prefix", "backend": to("gone")}]}}]});
        let dead = dead_backends(&ingress("lab", "i", spec), &Podless::new(), false);
        let claim = unbound(&claim("c", json!({"phase": long}))).unwrap();
        let cut = format!("/{}… sends traffic to it", "a".repeat(398));
        assert!(dead[0].why.ends_with(&cut), "{}", dead[0].why);
        assert!(claim.why.ends_with("a…)"), "{}", claim.why);
    }
}
