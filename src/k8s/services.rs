use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::{Pod, Service, ServicePort, ServiceSpec};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;
use k8s_openapi::jiff::Timestamp;
use kube::core::Selector;

use super::kinds::KindRow;
use super::label_filter::usable_selector;
use super::pods::condition_true;
use super::summary::{self, Summary};
use super::{bounded, cut_text};

pub(super) const NONE: &str = "<none>";
pub(super) const PENDING: &str = "<pending>";

// Every label is compared with every pod of the namespace on each draw; a real selector has a few.
pub(super) const MAX_SELECTOR_LABELS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct PodSelector {
    labels: BTreeMap<String, String>,
    // `publishNotReadyAddresses`: pods that are not ready get traffic too.
    unready_too: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ServicePods {
    pub matching: usize,
    pub ready: usize,
    pub unready_too: bool,
}

fn pod_selector(spec: &ServiceSpec) -> Option<PodSelector> {
    let labels = spec.selector.clone()?;
    let usable = (1..=MAX_SELECTOR_LABELS).contains(&labels.len())
        && spec.type_.as_deref() != Some("ExternalName");
    usable.then(|| PodSelector {
        labels,
        unready_too: spec.publish_not_ready_addresses == Some(true),
    })
}

// --- START FEATURE: service-row ---
// The cells are what `kubectl get svc` prints; what is only read passes `cut_text`.
#[derive(Debug, PartialEq)]
pub struct ServiceRow {
    namespace: String,
    name: String,
    created: Option<Timestamp>,
    pub kind: String,
    pub cluster_ip: String,
    pub external_ip: String,
    pub ports: String,
    selector: Option<PodSelector>,
}

fn or_none(text: String) -> String {
    if text.is_empty() { NONE.into() } else { text }
}

fn ingress_addresses(obj: &Service) -> Vec<String> {
    let ingress = obj
        .status
        .as_ref()
        .and_then(|s| s.load_balancer.as_ref())
        .and_then(|lb| lb.ingress.as_ref());
    ingress
        .into_iter()
        .flatten()
        .filter_map(|i| i.ip.clone().or_else(|| i.hostname.clone()))
        .collect()
}

fn external_ip(spec: &ServiceSpec, load_balancer: Vec<String>) -> String {
    let own = spec.external_ips.clone().unwrap_or_default();
    match spec.type_.as_deref().unwrap_or("ClusterIP") {
        "ExternalName" => or_none(spec.external_name.clone().unwrap_or_default()),
        "LoadBalancer" => match [load_balancer, own].concat() {
            all if all.is_empty() => PENDING.into(),
            all => all.join(","),
        },
        _ => or_none(own.join(",")),
    }
}

// The EXTERNAL-IP cell of a Service, as the table shows it.
pub fn external_ip_text(obj: &Service) -> String {
    let default = ServiceSpec::default();
    let spec = obj.spec.as_ref().unwrap_or(&default);
    cut_text(&external_ip(spec, ingress_addresses(obj)))
}

fn port_text(port: &ServicePort) -> String {
    let protocol = port.protocol.as_deref().unwrap_or("TCP");
    match port.node_port.filter(|&n| n > 0) {
        Some(node) => format!("{}:{node}/{protocol}", port.port),
        None => format!("{}/{protocol}", port.port),
    }
}

impl KindRow for ServiceRow {
    type Obj = Service;
    const COLUMNS: &'static [&'static str] = &[
        "NAMESPACE",
        "NAME",
        "TYPE",
        "CLUSTER-IP",
        "EXTERNAL-IP",
        "PORT(S)",
        "AGE",
    ];

    fn from_obj(obj: &Service) -> Self {
        let default = ServiceSpec::default();
        let spec = obj.spec.as_ref().unwrap_or(&default);
        let text = |s: &Option<String>| bounded(s.as_deref().unwrap_or_default());
        let ports: Vec<String> = spec.ports.iter().flatten().map(port_text).collect();
        Self {
            namespace: text(&obj.metadata.namespace),
            name: text(&obj.metadata.name),
            created: obj.metadata.creation_timestamp.as_ref().map(|t| t.0),
            kind: cut_text(spec.type_.as_deref().unwrap_or("ClusterIP")),
            cluster_ip: or_none(cut_text(spec.cluster_ip.as_deref().unwrap_or_default())),
            external_ip: external_ip_text(obj),
            ports: or_none(cut_text(&ports.join(","))),
            selector: pod_selector(spec),
        }
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn namespace(&self) -> Option<&str> {
        Some(&self.namespace)
    }
    fn created(&self) -> Option<Timestamp> {
        self.created
    }
    fn cells(&self) -> Vec<String> {
        vec![
            self.kind.clone(),
            self.cluster_ip.clone(),
            self.external_ip.clone(),
            self.ports.clone(),
        ]
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::service(obj, self)
    }
    fn selector(&self) -> Option<PodSelector> {
        self.selector.clone()
    }
    fn pods(&self, _: &Self::Obj) -> Option<Selector> {
        usable_selector(&LabelSelector {
            match_labels: Some(self.selector.as_ref()?.labels.clone()),
            match_expressions: None,
        })
    }
}
// --- END FEATURE: service-row ---

// --- START FEATURE: service-pods ---
// How many pods a Service's selector matches and how many of them are ready, as its endpoints
// count them: a finished pod is not one, and a pod being deleted is not ready.
// `pods` is the pod store, sorted by namespace.
fn pods_of<'a>(
    selector: &'a PodSelector,
    namespace: &str,
    pods: &'a [Pod],
) -> impl Iterator<Item = &'a Pod> {
    let of = |p: &Pod| {
        let own = p.metadata.namespace.as_deref();
        own.unwrap_or_default().cmp(namespace)
    };
    let from = pods.partition_point(|p| of(p).is_lt());
    let to = pods.partition_point(|p| of(p).is_le());
    pods[from..to].iter().filter(|p| {
        let labels = p.metadata.labels.as_ref();
        let phase = p.status.as_ref().and_then(|s| s.phase.as_deref());
        let mut wanted = selector.labels.iter();
        !matches!(phase, Some("Succeeded" | "Failed"))
            && wanted.all(|(k, v)| labels.and_then(|l| l.get(k)) == Some(v))
    })
}

// A Service that no selector gives pods to (none, too big, an ExternalName) is not one of these.
pub fn matches_no_pod(service: &Service, pods: &[Pod]) -> bool {
    let namespace = service.metadata.namespace.as_deref().unwrap_or_default();
    let selector = service.spec.as_ref().and_then(pod_selector);
    selector.is_some_and(|s| pods_of(&s, namespace, pods).next().is_none())
}

pub fn service_pods(selector: &PodSelector, namespace: &str, pods: &[Pod]) -> ServicePods {
    let none = ServicePods {
        matching: 0,
        ready: 0,
        unready_too: selector.unready_too,
    };
    pods_of(selector, namespace, pods).fold(none, |sum, p| {
        let conditions = p.status.as_ref().and_then(|s| s.conditions.as_deref());
        let up = p.metadata.deletion_timestamp.is_none()
            && condition_true(conditions.unwrap_or_default(), "Ready");
        ServicePods {
            matching: sum.matching + 1,
            ready: sum.ready + usize::from(up),
            ..sum
        }
    })
}
// --- END FEATURE: service-pods ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::kinds::table_row;
    use k8s_openapi::api::core::v1::{LoadBalancerIngress, LoadBalancerStatus, ServiceStatus};

    fn fixture(name: &str) -> (Service, String) {
        let base = format!(
            "{}/tests/fixtures/services/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        let read = |ext| std::fs::read_to_string(format!("{base}.{ext}")).unwrap();
        let obj = k8s_openapi::serde_json::from_str(&read("json")).unwrap();
        (obj, read("txt"))
    }

    // `kubectl get svc --no-headers` without the NAME and AGE columns.
    fn kubectl_cells(line: &str) -> Vec<String> {
        let words: Vec<_> = line.split_whitespace().collect();
        words[1..words.len() - 1]
            .iter()
            .map(|w| (*w).to_owned())
            .collect()
    }

    fn service(kind: &str, f: impl FnOnce(&mut ServiceSpec)) -> Service {
        let mut spec = ServiceSpec {
            type_: Some(kind.into()),
            cluster_ip: Some("10.0.0.1".into()),
            ..ServiceSpec::default()
        };
        f(&mut spec);
        Service {
            spec: Some(spec),
            ..Service::default()
        }
    }

    fn port(port: i32, node: Option<i32>, protocol: Option<&str>) -> ServicePort {
        ServicePort {
            port,
            node_port: node,
            protocol: protocol.map(Into::into),
            ..ServicePort::default()
        }
    }

    #[test]
    fn captured_services_equal_the_kubectl_line() {
        for name in ["kube-dns", "orphan"] {
            let (obj, line) = fixture(name);
            assert_eq!(
                table_row(&ServiceRow::from_obj(&obj)).cells,
                kubectl_cells(&line)
            );
        }
    }

    #[test]
    fn a_node_port_shows_both_ports_and_a_missing_protocol_reads_tcp() {
        let obj = service("NodePort", |s| {
            s.ports = Some(vec![
                port(80, Some(30080), Some("TCP")),
                port(53, None, None),
            ]);
        });
        assert_eq!(ServiceRow::from_obj(&obj).ports, "80:30080/TCP,53/TCP");
    }

    #[test]
    fn external_ip_by_type() {
        let lb = |ingress: Vec<LoadBalancerIngress>, own: Vec<&str>| {
            let mut obj = service("LoadBalancer", |s| {
                s.external_ips = Some(own.into_iter().map(Into::into).collect());
            });
            obj.status = Some(ServiceStatus {
                load_balancer: Some(LoadBalancerStatus {
                    ingress: Some(ingress),
                }),
                ..ServiceStatus::default()
            });
            ServiceRow::from_obj(&obj).external_ip
        };
        let ip = |ip: &str| LoadBalancerIngress {
            ip: Some(ip.into()),
            ..LoadBalancerIngress::default()
        };
        let host = LoadBalancerIngress {
            hostname: Some("lb.example".into()),
            ..LoadBalancerIngress::default()
        };
        assert_eq!(lb(vec![], vec![]), "<pending>");
        assert_eq!(
            lb(vec![ip("1.2.3.4"), host], vec!["9.9.9.9"]),
            "1.2.3.4,lb.example,9.9.9.9"
        );
        let cluster = service("ClusterIP", |s| {
            s.external_ips = Some(vec!["7.7.7.7".into()])
        });
        assert_eq!(ServiceRow::from_obj(&cluster).external_ip, "7.7.7.7");
        let name = service("ExternalName", |s| {
            s.external_name = Some("db.example".into())
        });
        assert_eq!(ServiceRow::from_obj(&name).external_ip, "db.example");
        assert_eq!(
            ServiceRow::from_obj(&service("ClusterIP", |_| {})).external_ip,
            NONE
        );
    }

    #[test]
    fn a_headless_service_keeps_none_and_an_empty_spec_has_no_ports() {
        let headless = service("ClusterIP", |s| s.cluster_ip = Some("None".into()));
        assert_eq!(
            ServiceRow::from_obj(&headless).cells(),
            ["ClusterIP", "None", NONE, NONE]
        );
        assert_eq!(ServiceRow::from_obj(&Service::default()).cells()[3], NONE);
        let unnamed = service("ExternalName", |_| {});
        assert_eq!(ServiceRow::from_obj(&unnamed).external_ip, NONE);
    }

    #[test]
    fn hostile_text_reaches_the_row_stripped_and_bounded() {
        let mut obj = service("ExternalName", |s| {
            s.external_name = Some(format!("evil\x1b[2J{}", "x".repeat(10_000)));
        });
        obj.metadata.name = Some("a\x07b".into());
        obj.metadata.namespace = Some("n".repeat(10_000));
        let row = table_row(&ServiceRow::from_obj(&obj));
        assert_eq!(row.name, "ab");
        assert!(row.namespace.is_some_and(|n| n.chars().count() <= 400));
        assert!(!row.cells[2].contains('\x1b') && row.cells[2].chars().count() <= 4096);
    }
}
