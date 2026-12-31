use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::{ContainerPort, Pod, Service, ServicePort, ServiceSpec};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use k8s_openapi::jiff::Timestamp;
use kube::core::Selector;

use super::kinds::KindRow;
use super::label_filter::usable_selector;
use super::pods::{condition_true, is_sidecar};
use super::summary::{self, Summary};
use super::{bounded, cut_text};

pub(super) const NONE: &str = "<none>";
pub(super) const PENDING: &str = "<pending>";

// Every label is compared with every pod of the namespace on each draw; a real selector has a few.
pub(super) const MAX_SELECTOR_LABELS: usize = 64;

// Looked through on each draw too.
const MAX_POD_PORTS: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub struct PodSelector {
    labels: BTreeMap<String, String>,
    // `publishNotReadyAddresses`: pods that are not ready get traffic too.
    unready_too: bool,
    // Name and protocol of the target ports that have a name.
    named_ports: Vec<(String, String)>,
    // A port that is a number leads to every pod.
    has_number: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServicePods {
    pub matching: usize,
    pub ready: usize,
    pub unready_too: bool,
    // "TCP port named web": the target ports that none of the pods that get traffic has.
    pub lacking: Vec<String>,
    // At least one port leads to a pod.
    pub has_port: bool,
}

fn protocol(p: Option<&str>) -> &str {
    p.unwrap_or("TCP")
}

fn target_name(port: &ServicePort) -> Option<(String, String)> {
    match port.target_port.as_ref()? {
        IntOrString::String(name) => {
            Some((name.clone(), protocol(port.protocol.as_deref()).to_owned()))
        }
        IntOrString::Int(_) => None,
    }
}

// As the endpoints of the Service look for it: by name and protocol, also in a sidecar.
fn has_port(pod: &Pod, (name, of): &(String, String)) -> bool {
    let spec = pod.spec.as_ref();
    let init = spec.and_then(|s| s.init_containers.as_ref());
    let sidecars = init.into_iter().flatten().filter(|c| is_sidecar(c));
    let main = spec.into_iter().flat_map(|s| &s.containers);
    let ports = main.chain(sidecars).flat_map(|c| c.ports.iter().flatten());
    let is =
        |p: &ContainerPort| p.name.as_ref() == Some(name) && protocol(p.protocol.as_deref()) == of;
    // A pod with more than are looked at counts as one that has it.
    ports.enumerate().any(|(i, p)| i >= MAX_POD_PORTS || is(p))
}

fn pod_selector(spec: &ServiceSpec) -> Option<PodSelector> {
    let labels = spec.selector.clone()?;
    let usable = (1..=MAX_SELECTOR_LABELS).contains(&labels.len())
        && spec.type_.as_deref() != Some("ExternalName");
    let ports = spec.ports.as_deref().unwrap_or_default();
    // The name of a headless Service leads to the pods themselves, whatever the port.
    let headless = spec.cluster_ip.as_deref() == Some("None");
    let checked = ports.iter().filter(|_| !headless);
    let mut named_ports: Vec<_> = checked.filter_map(target_name).collect();
    let has_number = named_ports.len() < ports.len() || ports.is_empty();
    named_ports.sort();
    named_ports.dedup();
    // Looked for in every pod on each draw as well; so many are not checked.
    if named_ports.len() > MAX_SELECTOR_LABELS {
        named_ports.clear();
    }
    usable.then(|| PodSelector {
        labels,
        has_number: has_number || named_ports.is_empty(),
        named_ports,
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
    let mut lacking: Vec<_> = selector.named_ports.iter().collect();
    let (mut matching, mut ready, mut served) = (0, 0, false);
    for p in pods_of(selector, namespace, pods) {
        let conditions = p.status.as_ref().and_then(|s| s.conditions.as_deref());
        let up = p.metadata.deletion_timestamp.is_none()
            && condition_true(conditions.unwrap_or_default(), "Ready");
        matching += 1;
        ready += usize::from(up);
        if up || selector.unready_too {
            served = true;
            lacking.retain(|port| !has_port(p, port));
        }
    }
    // Without a pod that gets traffic, that is what is wrong and not the port.
    if !served {
        lacking.clear();
    }
    let named = |(name, of): &(String, String)| format!("{of} port named {name}");
    ServicePods {
        matching,
        ready,
        unready_too: selector.unready_too,
        has_port: selector.has_number || lacking.len() < selector.named_ports.len(),
        lacking: lacking.into_iter().map(named).collect(),
    }
}
// --- END FEATURE: service-pods ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::kinds::table_row;
    use k8s_openapi::api::core::v1::{LoadBalancerIngress, LoadBalancerStatus, ServiceStatus};
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;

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
    fn a_service_whose_named_port_no_pod_has_is_not_good() {
        use super::super::summary::{pods_mark, with_pods};
        use crate::k8s::{Mark, slim};
        use k8s_openapi::serde_json::{Value, from_value, json};
        let told = |targets: Value, pods: Vec<Value>| {
            let ports: Vec<Value> = targets.as_array().unwrap().clone();
            let service: Service = from_value(json!({"metadata": {"namespace": "n", "name": "s"},
                "spec": {"selector": {"app": "web"}, "ports": ports}}))
            .unwrap();
            let pods: Vec<Pod> = pods
                .into_iter()
                .map(|spec| {
                    slim(
                        &from_value(json!({
                        "metadata": {"namespace": "n", "labels": {"app": "web"}}, "spec": spec,
                        "status": {"phase": "Running",
                            "conditions": [{"type": "Ready", "status": "True"}]}}))
                        .unwrap(),
                    )
                })
                .collect();
            let row = ServiceRow::from_obj(&service);
            let behind = service_pods(&row.selector().unwrap(), "n", &pods);
            let all = with_pods(&row.summary(&service), &behind);
            (pods_mark(&behind), all.sentence.text(Timestamp::UNIX_EPOCH))
        };
        let to = |name: &str| json!({"port": 80, "targetPort": name});
        let with = |ports: Value| json!({"containers": [{"name": "c", "ports": ports}]});
        let http = || with(json!([{"containerPort": 80}, {"containerPort": 8080, "name": "http"}]));
        let says = |text: &str| text.to_owned();

        let one = "1 ready pod matches, but it has no TCP port named web.";
        assert_eq!(
            told(json!([to("web")]), vec![http()]),
            (Mark::Error, says(one))
        );
        let two = "2 ready pods match, but none has a TCP port named admin or TCP port named web.";
        let ports = json!([to("web"), to("admin"), to("web")]);
        assert_eq!(told(ports, vec![http(), http()]), (Mark::Error, says(two)));
        // The other port works.
        for other in [
            to("http"),
            json!({"port": 81}),
            json!({"port": 81, "targetPort": 9}),
        ] {
            let got = told(json!([other, to("web")]), vec![http()]);
            assert_eq!(got, (Mark::Warn, says(one)));
        }
        let good = (Mark::Ok, says("1 ready pod answers for it."));
        assert_eq!(told(json!([to("http")]), vec![http()]), good);
        let udp = with(json!([{"containerPort": 53, "name": "web", "protocol": "UDP"}]));
        assert_eq!(
            told(json!([to("web")]), vec![udp.clone()]),
            (Mark::Error, says(one))
        );
        let dns = json!([{"port": 53, "targetPort": "web", "protocol": "UDP"}]);
        assert_eq!(told(dns, vec![udp]), good);
        let sidecar = |policy: Value| {
            json!({"containers": [{"name": "c"}], "initContainers": [{"name": "s",
                "restartPolicy": policy, "ports": [{"containerPort": 1, "name": "web"}]}]})
        };
        assert_eq!(
            told(json!([to("web")]), vec![sidecar(json!("Always"))]),
            good
        );
        let init = told(json!([to("web")]), vec![sidecar(Value::Null)]);
        assert_eq!(init, (Mark::Error, says(one)));
        let tcp_and_udp = json!([to("web"), {"port": 80, "targetPort": "web", "protocol": "UDP"}]);
        let udp_only = with(json!([{"containerPort": 53, "name": "web", "protocol": "UDP"}]));
        assert_eq!(told(tcp_and_udp, vec![udp_only]), (Mark::Warn, says(one)));
        // Too many to look at on every draw, so nothing is said of them.
        let many = |n: i32| {
            let ports = (0..n).map(|i| json!({"containerPort": i, "name": format!("p{i}")}));
            with(ports.collect())
        };
        assert_eq!(told(json!([to("web")]), vec![many(5000)]), good);
        assert_eq!(told(json!([to("web")]), vec![many(100)]).0, Mark::Error);
        let none = told(json!([to("web")]), vec![]);
        assert_eq!(none.0, Mark::Error);
        assert!(none.1.starts_with("No pod matches"), "{}", none.1);
    }

    #[test]
    fn only_a_pod_that_gets_traffic_gives_a_service_its_named_port() {
        use super::super::summary::{pods_mark, with_pods};
        use crate::k8s::Mark;
        use k8s_openapi::serde_json::{Value, from_value, json};
        let told = |more: Value, pods: &[(&str, &str)]| {
            let mut spec = json!({"selector": {"app": "web"}, "ports": [
                {"port": 80, "targetPort": "http"}, {"port": 81, "targetPort": "web"}]});
            let more = more.as_object().unwrap().clone();
            spec.as_object_mut().unwrap().extend(more);
            let service: Service =
                from_value(json!({"metadata": {"namespace": "n", "name": "s"}, "spec": spec}))
                    .unwrap();
            let pod = |(port, ready): &(&str, &str)| {
                from_value(json!({
                    "metadata": {"namespace": "n", "labels": {"app": "web"}},
                    "spec": {"containers": [{"name": "c",
                        "ports": [{"containerPort": 80, "name": port}]}]},
                    "status": {"conditions": [{"type": "Ready", "status": ready}]}}))
                .unwrap()
            };
            let mut pods: Vec<Pod> = pods.iter().map(pod).collect();
            for p in pods.iter_mut().skip(2) {
                p.metadata.deletion_timestamp = Some(Time(Timestamp::UNIX_EPOCH));
            }
            let row = ServiceRow::from_obj(&service);
            let behind = service_pods(&row.selector().unwrap(), "n", &pods);
            let all = with_pods(&row.summary(&service), &behind);
            (
                pods_mark(&behind),
                all.sentence.text(Timestamp::UNIX_EPOCH).to_string(),
            )
        };
        let says = |mark, text: &str| (mark, text.to_owned());
        // Not being ready is what stops the port that it has.
        assert_eq!(
            told(json!({}), &[("http", "False")]),
            says(Mark::Error, "1 pod matches, but it is not ready.")
        );
        let lacks = "1 ready pod matches, but it has no TCP port named web.";
        assert_eq!(
            told(json!({}), &[("http", "True"), ("web", "False")]),
            says(Mark::Warn, lacks)
        );
        // The third one is being deleted.
        assert_eq!(
            told(
                json!({}),
                &[("http", "True"), ("http", "False"), ("web", "True")]
            ),
            says(Mark::Warn, lacks)
        );
        let any = json!({"publishNotReadyAddresses": true});
        assert_eq!(
            told(any.clone(), &[("http", "True"), ("web", "False")]),
            says(Mark::Ok, "2 pods answer for it, ready or not.")
        );
        assert_eq!(
            told(any, &[("other", "False")]),
            says(
                Mark::Error,
                "1 pod matches, but it has no TCP port named http or TCP port named web."
            )
        );
        // Its name leads to the pods themselves, whatever the port.
        assert_eq!(
            told(json!({"clusterIP": "None"}), &[("other", "True")]),
            says(Mark::Ok, "1 ready pod answers for it.")
        );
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
