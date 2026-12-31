use k8s_openapi::ByteString;
use k8s_openapi::api::certificates::v1::{
    CertificateSigningRequest, CertificateSigningRequestCondition, CertificateSigningRequestSpec,
    CertificateSigningRequestStatus,
};
use k8s_openapi::api::core::v1::{
    PersistentVolumeClaim, PersistentVolumeClaimStatus, Service, ServiceSpec,
};
use k8s_openapi::api::networking::v1::{
    HTTPIngressPath, HTTPIngressRuleValue, Ingress, IngressBackend, IngressRule,
    IngressServiceBackend, IngressSpec, ServiceBackendPort,
};
use k8s_openapi::api::policy::v1::{
    PodDisruptionBudget, PodDisruptionBudgetSpec, PodDisruptionBudgetStatus,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::serde_json::json;
use kube::api::ApiResource;
use kube::core::DynamicObject;
use kube::{Api, Client, Resource};

use crate::audit::told_name;

use super::failure::Loaded;
use super::gateway::{items, text_at};
use super::watch::by_key;
use super::{Failure, KindUpdate, apply_watched, bounded, cut_text, loaded_failure};

pub const PDBS: &str = "poddisruptionbudgets";
pub const SERVICES: &str = "services";
pub const PVCS: &str = "persistentvolumeclaims";
pub const INGRESSES: &str = "ingresses";
pub const CSRS: &str = "certificatesigningrequests";
pub const CERTIFICATES: &str = "certificates";

// --- START FEATURE: report-data ---
// The lists only the Analysis reports read, watched while that tab is open.
// Each store keeps only the fields a report reads; a CSR's request never stays in memory.
pub struct ReportList<T> {
    rows: Vec<T>,
    listed: bool,
    error: Option<Failure>,
}

impl<T> Default for ReportList<T> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            listed: false,
            error: None,
        }
    }
}

impl<T: Resource> ReportList<T> {
    pub fn apply(&mut self, update: KindUpdate<T>) {
        self.listed |= matches!(update, KindUpdate::Listed(_));
        apply_watched(&mut self.rows, &mut self.error, update, by_key);
    }

    pub fn failure(&self) -> Option<&Failure> {
        self.error.as_ref()
    }

    // `None` while the first answer is awaited.
    pub fn state(&self, resource: &str) -> Option<Loaded<&[T]>> {
        match &self.error {
            Some(failure) => Some(loaded_failure(failure, "list", resource)),
            None => self.listed.then_some(Loaded::Ready(self.rows.as_slice())),
        }
    }
}

#[derive(Default)]
pub struct ReportData {
    // Grows with every start and stop of the watches, so a late answer is told from a current one.
    pub id: u64,
    pub pdbs: ReportList<PodDisruptionBudget>,
    pub services: ReportList<Service>,
    pub pvcs: ReportList<PersistentVolumeClaim>,
    pub ingresses: ReportList<Ingress>,
    pub csrs: ReportList<CertificateSigningRequest>,
    pub certificates: ReportList<DynamicObject>,
}

pub enum ReportUpdate {
    Pdbs(Box<KindUpdate<PodDisruptionBudget>>),
    Services(Box<KindUpdate<Service>>),
    Pvcs(Box<KindUpdate<PersistentVolumeClaim>>),
    Ingresses(Box<KindUpdate<Ingress>>),
    Csrs(Box<KindUpdate<CertificateSigningRequest>>),
    Certificates(Box<KindUpdate<DynamicObject>>),
}

impl ReportUpdate {
    pub fn failure(&self) -> Option<&Failure> {
        match self {
            Self::Pdbs(update) => update.failure(),
            Self::Services(update) => update.failure(),
            Self::Pvcs(update) => update.failure(),
            Self::Ingresses(update) => update.failure(),
            Self::Csrs(update) => update.failure(),
            Self::Certificates(update) => update.failure(),
        }
    }
}

impl ReportData {
    // Every list is loading again, under the next id.
    pub fn restarted(&self) -> Self {
        Self {
            id: self.id + 1,
            ..Self::default()
        }
    }

    pub fn apply(&mut self, update: ReportUpdate) {
        match update {
            ReportUpdate::Pdbs(u) => self.pdbs.apply(*u),
            ReportUpdate::Services(u) => self.services.apply(*u),
            ReportUpdate::Pvcs(u) => self.pvcs.apply(*u),
            ReportUpdate::Ingresses(u) => self.ingresses.apply(*u),
            ReportUpdate::Csrs(u) => self.csrs.apply(*u),
            ReportUpdate::Certificates(u) => self.certificates.apply(*u),
        }
    }

    pub fn any_failed(&self) -> bool {
        let failed = |s: &Option<Loaded<usize>>| !matches!(s, None | Some(Loaded::Ready(_)));
        self.counts().iter().any(|(_, state)| failed(state))
    }

    pub fn failures(&self) -> impl Iterator<Item = &Failure> {
        let lists = [
            self.pdbs.failure(),
            self.services.failure(),
            self.pvcs.failure(),
            self.ingresses.failure(),
            self.csrs.failure(),
            self.certificates.failure(),
        ];
        lists.into_iter().flatten()
    }

    // The watch goes on, but one object is missing or out of date until the next LIST.
    pub fn any_unreadable(&self) -> bool {
        self.failures().any(Failure::is_unreadable)
    }

    // Each list's name on screen and how many objects it holds.
    pub fn counts(&self) -> [(&'static str, Option<Loaded<usize>>); 6] {
        [
            ("PodDisruptionBudgets", count(&self.pdbs, PDBS)),
            ("Services", count(&self.services, SERVICES)),
            ("PersistentVolumeClaims", count(&self.pvcs, PVCS)),
            ("Ingresses", count(&self.ingresses, INGRESSES)),
            ("CertificateSigningRequests", count(&self.csrs, CSRS)),
            (
                "cert-manager Certificates",
                count(&self.certificates, CERTIFICATES),
            ),
        ]
    }
}

fn count<T: Resource>(list: &ReportList<T>, resource: &str) -> Option<Loaded<usize>> {
    list.state(resource).map(|state| state.map(<[T]>::len))
}

pub(super) fn name_only(meta: &ObjectMeta) -> ObjectMeta {
    ObjectMeta {
        name: meta.name.clone(),
        namespace: meta.namespace.clone(),
        ..ObjectMeta::default()
    }
}

pub fn slim_pdb(pdb: &PodDisruptionBudget) -> PodDisruptionBudget {
    let (spec, status) = (pdb.spec.as_ref(), pdb.status.as_ref());
    PodDisruptionBudget {
        metadata: ObjectMeta {
            generation: pdb.metadata.generation,
            ..name_only(&pdb.metadata)
        },
        spec: Some(PodDisruptionBudgetSpec {
            selector: spec.and_then(|s| s.selector.clone()),
            unhealthy_pod_eviction_policy: spec
                .and_then(|s| s.unhealthy_pod_eviction_policy.clone()),
            ..PodDisruptionBudgetSpec::default()
        }),
        status: Some(PodDisruptionBudgetStatus {
            disruptions_allowed: status.and_then(|s| s.disruptions_allowed),
            current_healthy: status.and_then(|s| s.current_healthy),
            desired_healthy: status.and_then(|s| s.desired_healthy),
            expected_pods: status.and_then(|s| s.expected_pods),
            observed_generation: status.and_then(|s| s.observed_generation),
            ..PodDisruptionBudgetStatus::default()
        }),
    }
}

pub fn slim_service(service: &Service) -> Service {
    let spec = service.spec.as_ref();
    Service {
        metadata: name_only(&service.metadata),
        spec: Some(ServiceSpec {
            selector: spec.and_then(|s| s.selector.clone()),
            type_: spec.and_then(|s| s.type_.clone()),
            ..ServiceSpec::default()
        }),
        status: None,
    }
}

pub fn slim_pvc(pvc: &PersistentVolumeClaim) -> PersistentVolumeClaim {
    let phase = pvc.status.as_ref().and_then(|s| s.phase.as_deref());
    PersistentVolumeClaim {
        metadata: name_only(&pvc.metadata),
        spec: None,
        status: Some(PersistentVolumeClaimStatus {
            phase: phase.map(cut_text),
            ..PersistentVolumeClaimStatus::default()
        }),
    }
}

// Only where each path leads: no port number, TLS or class.
pub fn slim_ingress(ingress: &Ingress) -> Ingress {
    let spec = ingress.spec.as_ref();
    let rules = spec.and_then(|s| s.rules.as_ref());
    Ingress {
        metadata: name_only(&ingress.metadata),
        spec: Some(IngressSpec {
            default_backend: spec
                .and_then(|s| s.default_backend.as_ref())
                .map(slim_backend),
            rules: rules.map(|r| r.iter().map(slim_rule).collect()),
            ..IngressSpec::default()
        }),
        status: None,
    }
}

fn slim_rule(rule: &IngressRule) -> IngressRule {
    let path = |p: &HTTPIngressPath| HTTPIngressPath {
        backend: slim_backend(&p.backend),
        path: p.path.as_deref().map(cut_text),
        path_type: String::new(),
    };
    IngressRule {
        host: rule.host.as_deref().map(cut_text),
        http: rule.http.as_ref().map(|http| HTTPIngressRuleValue {
            paths: http.paths.iter().map(path).collect(),
        }),
    }
}

fn slim_backend(backend: &IngressBackend) -> IngressBackend {
    let service = backend.service.as_ref();
    IngressBackend {
        resource: None,
        service: service.map(|s| IngressServiceBackend {
            name: s.name.clone(),
            port: s.port.as_ref().map(|p| ServiceBackendPort {
                name: p.name.as_deref().map(bounded),
                number: None,
            }),
        }),
    }
}

// Of the issued certificate only its presence is kept, as empty bytes. The sender is kept as the
// screen tells it: later nobody could say that something was hidden in it.
pub fn slim_csr(csr: &CertificateSigningRequest) -> CertificateSigningRequest {
    let status = csr.status.as_ref();
    let issued = status
        .and_then(|s| s.certificate.as_ref())
        .filter(|c| !c.0.is_empty());
    let conditions = status.and_then(|s| s.conditions.as_ref());
    let username = csr.spec.username.as_deref();
    CertificateSigningRequest {
        metadata: ObjectMeta {
            uid: csr.metadata.uid.clone(),
            creation_timestamp: csr.metadata.creation_timestamp.clone(),
            ..name_only(&csr.metadata)
        },
        spec: CertificateSigningRequestSpec {
            username: username.map(told_name),
            signer_name: cut_text(&csr.spec.signer_name),
            ..CertificateSigningRequestSpec::default()
        },
        status: Some(CertificateSigningRequestStatus {
            certificate: issued.map(|_| ByteString::default()),
            conditions: conditions.map(|c| c.iter().map(slim_condition).collect()),
        }),
    }
}

fn slim_condition(c: &CertificateSigningRequestCondition) -> CertificateSigningRequestCondition {
    CertificateSigningRequestCondition {
        type_: bounded(&c.type_),
        status: bounded(&c.status),
        ..CertificateSigningRequestCondition::default()
    }
}

pub fn slim_certificate(cert: &DynamicObject) -> DynamicObject {
    let ready = items(&cert.data, "/status/conditions")
        .iter()
        .find(|c| text_at(c, "/type") == Some("Ready"))
        .map(|c| json!({"type": "Ready", "status": text_at(c, "/status").map(bounded)}));
    let not_after = text_at(&cert.data, "/status/notAfter").map(bounded);
    DynamicObject {
        types: None,
        metadata: ObjectMeta {
            creation_timestamp: cert.metadata.creation_timestamp.clone(),
            ..name_only(&cert.metadata)
        },
        data: json!({"status": {
            "notAfter": not_after,
            "conditions": ready.into_iter().collect::<Vec<_>>(),
        }}),
    }
}

// Built by hand: a discovery call would only say what the 404 of the LIST says.
pub fn certificate_api(client: &Client, namespace: Option<&str>) -> Api<DynamicObject> {
    let resource = ApiResource {
        group: "cert-manager.io".into(),
        version: "v1".into(),
        api_version: "cert-manager.io/v1".into(),
        kind: "Certificate".into(),
        plural: CERTIFICATES.into(),
    };
    match namespace {
        Some(ns) => Api::namespaced_with(client.clone(), ns, &resource),
        None => Api::all_with(client.clone(), &resource),
    }
}
// --- END FEATURE: report-data ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::ApiFailure;
    use k8s_openapi::serde::de::DeserializeOwned;
    use k8s_openapi::serde_json::{self, Value};

    fn object<T: DeserializeOwned>(value: Value) -> T {
        serde_json::from_value(value).unwrap()
    }

    fn service(name: &str) -> Service {
        object(json!({"metadata": {"name": name, "namespace": "lab"}}))
    }

    fn failed(kind: ApiFailure) -> ReportUpdate {
        let text = "boom".into();
        ReportUpdate::Services(Box::new(KindUpdate::Failed(Failure { kind, text })))
    }

    #[test]
    fn each_update_reaches_its_own_list() {
        let updates = [
            ReportUpdate::Pdbs(Box::new(KindUpdate::Listed(vec![]))),
            ReportUpdate::Services(Box::new(KindUpdate::Listed(vec![]))),
            ReportUpdate::Pvcs(Box::new(KindUpdate::Listed(vec![]))),
            ReportUpdate::Ingresses(Box::new(KindUpdate::Listed(vec![]))),
            ReportUpdate::Csrs(Box::new(KindUpdate::Listed(vec![]))),
            ReportUpdate::Certificates(Box::new(KindUpdate::Listed(vec![]))),
        ];
        for (at, update) in updates.into_iter().enumerate() {
            let mut data = ReportData::default();
            data.apply(update);
            for (i, (name, state)) in data.counts().into_iter().enumerate() {
                assert_eq!(state, (i == at).then_some(Loaded::Ready(0)), "{name}");
            }
        }
    }

    #[test]
    fn a_failure_of_one_list_leaves_the_others_and_names_the_resource() {
        let mut data = ReportData::default();
        data.apply(ReportUpdate::Pvcs(Box::new(KindUpdate::Listed(vec![]))));
        data.apply(failed(ApiFailure::Denied));
        let denied = Loaded::Denied {
            verb: "list".into(),
            resource: "services".into(),
        };
        assert_eq!(data.counts()[1].1, Some(denied));
        assert_eq!(data.counts()[2].1, Some(Loaded::Ready(0)));
        data.apply(failed(ApiFailure::NotFound));
        assert_eq!(data.counts()[1].1, Some(Loaded::NotInstalled));
    }

    #[test]
    fn only_a_new_list_ends_a_failure_and_changes_after_it_are_kept() {
        let change = |name| ReportUpdate::Services(Box::new(KindUpdate::Applied(service(name))));
        let mut data = ReportData::default();
        data.apply(change("b"));
        data.apply(failed(ApiFailure::Unreachable));
        data.apply(change("a"));
        assert_eq!(data.counts()[1].1, Some(Loaded::Failed("boom".into())));
        let listed = vec![service("b"), service("a")];
        data.apply(ReportUpdate::Services(Box::new(KindUpdate::Listed(listed))));
        let Some(Loaded::Ready(rows)) = data.services.state("services") else {
            panic!("the failure is over");
        };
        let names: Vec<_> = rows.iter().map(|s| s.metadata.name.as_deref()).collect();
        assert_eq!(names, [Some("a"), Some("b")]);
    }

    #[test]
    fn a_restart_is_loading_again_under_a_new_id() {
        let mut data = ReportData::default();
        data.apply(ReportUpdate::Pvcs(Box::new(KindUpdate::Listed(vec![]))));
        data.apply(failed(ApiFailure::Denied));
        let new = data.restarted();
        assert_eq!(new.id, data.id + 1);
        assert!(new.counts().iter().all(|(_, state)| state.is_none()));
    }

    #[test]
    fn a_pdb_keeps_what_decides_whether_it_allows_an_eviction() {
        let full = json!({
            "metadata": {"name": "web", "namespace": "lab", "annotations": {"a": "b"},
                "generation": 3},
            "spec": {"minAvailable": 2, "selector": {"matchLabels": {"app": "web"}},
                "unhealthyPodEvictionPolicy": "AlwaysAllow"},
            "status": {"disruptionsAllowed": 0, "currentHealthy": 2, "desiredHealthy": 2,
                "expectedPods": 2, "observedGeneration": 3}});
        let kept: PodDisruptionBudget = object(json!({
            "metadata": {"name": "web", "namespace": "lab", "generation": 3},
            "spec": {"selector": {"matchLabels": {"app": "web"}},
                "unhealthyPodEvictionPolicy": "AlwaysAllow"},
            "status": {"disruptionsAllowed": 0, "currentHealthy": 2, "desiredHealthy": 2,
                "expectedPods": 2, "observedGeneration": 3}}));
        assert_eq!(slim_pdb(&object(full)), kept);
    }

    #[test]
    fn a_service_keeps_its_selector_and_type() {
        let full = json!({
            "metadata": {"name": "web", "namespace": "lab", "labels": {"a": "b"}},
            "spec": {"type": "ClusterIP", "clusterIP": "10.0.0.1", "selector": {"app": "web"}},
            "status": {"loadBalancer": {}}});
        let kept: Service = object(json!({
            "metadata": {"name": "web", "namespace": "lab"},
            "spec": {"type": "ClusterIP", "selector": {"app": "web"}}}));
        assert_eq!(slim_service(&object(full)), kept);
    }

    #[test]
    fn a_claim_keeps_its_phase() {
        let full = json!({
            "metadata": {"name": "data", "namespace": "lab", "uid": "u"},
            "spec": {"storageClassName": "standard"},
            "status": {"phase": "Bound", "accessModes": ["ReadWriteOnce"]}});
        let kept: PersistentVolumeClaim = object(json!({
            "metadata": {"name": "data", "namespace": "lab"}, "status": {"phase": "Bound"}}));
        assert_eq!(slim_pvc(&object(full)), kept);
    }

    #[test]
    fn an_ingress_keeps_its_hosts_paths_and_service_names() {
        let service =
            |name| json!({"service": {"name": name, "port": {"name": "http", "number": 80}}});
        let full = json!({
            "metadata": {"name": "web", "namespace": "lab", "annotations": {"a": "b"}},
            "spec": {"ingressClassName": "nginx", "tls": [{"secretName": "s"}],
                "defaultBackend": service("web"),
                "rules": [{"host": "a.b", "http": {"paths": [
                    {"path": "/x\u{1b}", "pathType": "Prefix", "backend": service("api")},
                    {"path": "/y", "pathType": "Exact",
                        "backend": {"resource": {"kind": "Bucket", "name": "b"}}}]}}]},
            "status": {"loadBalancer": {"ingress": [{"ip": "10.0.0.1"}]}}});
        let kept: Ingress = object(json!({
            "metadata": {"name": "web", "namespace": "lab"},
            "spec": {"defaultBackend": {"service": {"name": "web", "port": {"name": "http"}}},
                "rules": [{"host": "a.b", "http": {"paths": [
                    {"path": "/x", "pathType": "", "backend": {"service": {"name": "api", "port": {"name": "http"}}}},
                    {"path": "/y", "pathType": "", "backend": {}}]}}]}}));
        assert_eq!(slim_ingress(&object(full)), kept);
    }

    #[test]
    fn a_csr_drops_its_request_and_keeps_that_a_certificate_was_issued() {
        let csr = |status: Value| -> CertificateSigningRequest {
            object(json!({
                "metadata": {"name": "c", "creationTimestamp": "2026-12-25T00:00:00Z"},
                "spec": {"request": "cmVxdWVzdA==", "signerName": "example.com/s\u{1b}",
                    "username": "u".repeat(100_000), "groups": ["g"], "usages": ["client auth"]},
                "status": status}))
        };
        let slim = slim_csr(&csr(json!({"certificate": "Y2VydA==", "conditions": [
            {"type": "Approved", "status": "True", "message": "m", "reason": "r"}]})));
        assert!(slim.spec.request.0.is_empty() && slim.spec.groups.is_none());
        assert_eq!(slim.spec.signer_name, "example.com/s");
        assert!(slim.spec.username.unwrap().len() < 1000);
        assert!(slim.metadata.creation_timestamp.is_some());
        let status = slim.status.unwrap();
        assert_eq!(status.certificate, Some(ByteString::default()));
        let conditions = status.conditions.unwrap();
        assert_eq!(
            (conditions[0].type_.as_str(), conditions[0].status.as_str()),
            ("Approved", "True")
        );
        assert!(conditions[0].message.is_none() && conditions[0].reason.is_none());
        for waiting in [json!({}), json!({"certificate": ""})] {
            assert!(
                slim_csr(&csr(waiting))
                    .status
                    .unwrap()
                    .certificate
                    .is_none()
            );
        }
    }

    #[test]
    fn a_certificate_keeps_its_expiry_and_the_ready_condition() {
        let cert = |status: Value| -> DynamicObject {
            slim_certificate(&object(json!({
                "apiVersion": "cert-manager.io/v1", "kind": "Certificate",
                "metadata": {"name": "tls", "namespace": "lab", "labels": {"a": "b"}},
                "spec": {"secretName": "tls"}, "status": status})))
        };
        let slim = cert(
            json!({"notAfter": "2027-01-01T00:00:00Z", "revision": 1, "conditions": [
            {"type": "Issuing", "status": "False"},
            {"type": "Ready", "status": "True", "message": "m"}]}),
        );
        assert_eq!(slim.metadata.name.as_deref(), Some("tls"));
        assert!(slim.metadata.labels.is_none());
        assert_eq!(
            slim.data,
            json!({"status": {"notAfter": "2027-01-01T00:00:00Z",
                "conditions": [{"type": "Ready", "status": "True"}]}})
        );
        assert_eq!(
            cert(json!({})).data,
            json!({"status": {"notAfter": null, "conditions": []}})
        );
    }
}
