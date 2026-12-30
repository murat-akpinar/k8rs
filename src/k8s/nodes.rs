use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use k8s_openapi::api::core::v1::{Node, NodeAddress, NodeCondition, NodeSystemInfo};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::jiff::Timestamp;
use kube::{Api, Client};

use super::label_filter::bounded_labels;
use super::{Counts, bounded, cut_text, for_each_page, summarise};

const ROLE_PREFIX: &str = "node-role.kubernetes.io/";
const ROLE_LABEL: &str = "kubernetes.io/role";
const NONE: &str = "<none>";
const UNKNOWN: &str = "<unknown>";
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const BINARY_UNITS: [(&str, f64); 5] = [
    ("", 1.0),
    ("Ki", 1024.0),
    ("Mi", 1024.0 * 1024.0),
    ("Gi", GIB),
    ("Ti", GIB * 1024.0),
];
pub const PRESSURES: [(&str, &str); 4] = [
    ("MemoryPressure", "low on memory"),
    ("DiskPressure", "low on disk space"),
    ("PIDPressure", "low on process IDs"),
    ("NetworkUnavailable", "network not set up"),
];

#[derive(Debug, Default, PartialEq)]
pub struct Resources {
    pub cpu: String,
    pub memory: String,
    pub pods: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct NodeRow {
    pub name: String,
    pub ready: bool,
    pub status: String,
    pub roles: String,
    pub created: Option<Timestamp>,
    pub version: String,
    pub internal_ip: String,
    pub external_ip: String,
    pub os_image: String,
    pub kernel: String,
    pub runtime: String,
    pub problems: Vec<&'static str>,
    pub capacity: Resources,
    pub allocatable: Resources,
    pub addresses: Vec<String>,
    pub taints: Vec<String>,
    pub labels: Vec<String>,
    // For the `/` filter only; the popup draws `labels`.
    pub label_map: BTreeMap<String, String>,
}

fn or_unknown(s: &str) -> String {
    if s.is_empty() {
        UNKNOWN.into()
    } else {
        cut_text(s)
    }
}

fn roles(labels: &BTreeMap<String, String>) -> String {
    let roles: BTreeSet<&str> = labels
        .iter()
        .filter_map(|(k, v)| match k.strip_prefix(ROLE_PREFIX) {
            Some(role) => Some(role),
            None => (k == ROLE_LABEL).then_some(v.as_str()),
        })
        .filter(|role| !role.is_empty())
        .collect();
    if roles.is_empty() {
        return NONE.into();
    }
    cut_text(&roles.into_iter().collect::<Vec<_>>().join(","))
}

// Quantities in the binary suffixes kubelet reports become GiB; anything else is shown as sent.
fn gib(quantity: &str) -> String {
    let split = quantity
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(quantity.len());
    let (number, suffix) = quantity.split_at(split);
    let factor = BINARY_UNITS.iter().find(|(unit, _)| *unit == suffix);
    match (number.parse::<f64>(), factor) {
        (Ok(n), Some((_, f))) => format!("{:.1} GiB", n * f / GIB),
        _ => cut_text(quantity),
    }
}

fn resources(list: Option<&BTreeMap<String, Quantity>>) -> Resources {
    let get = |key: &str| {
        list.and_then(|l| l.get(key))
            .map_or_else(|| UNKNOWN.into(), |q| cut_text(&q.0))
    };
    Resources {
        cpu: get("cpu"),
        memory: gib(&get("memory")),
        pods: get("pods"),
    }
}

// --- START FEATURE: node-row ---
// Mirrors kubectl's printNode (pkg/printers/internalversion/printers.go) so rows match
// `kubectl get nodes -o wide`: a Ready condition other than True is NotReady, none is Unknown.
impl From<&Node> for NodeRow {
    fn from(node: &Node) -> Self {
        let status = node.status.clone().unwrap_or_default();
        let info = status.node_info.clone().unwrap_or_default();
        let conditions = status.conditions.unwrap_or_default();
        let words = status_words(node, &conditions);
        let addresses = status.addresses.unwrap_or_default();
        let labels = node.metadata.labels.clone().unwrap_or_default();
        Self {
            name: bounded(node.metadata.name.as_deref().unwrap_or_default()),
            ready: words[0] == "Ready",
            status: words.join(","),
            roles: roles(&labels),
            created: node.metadata.creation_timestamp.as_ref().map(|t| t.0),
            version: cut_text(&info.kubelet_version),
            internal_ip: first_ip(&addresses, "InternalIP"),
            external_ip: first_ip(&addresses, "ExternalIP"),
            os_image: or_unknown(&info.os_image),
            kernel: kernel(&info),
            runtime: or_unknown(&info.container_runtime_version),
            problems: problems(&conditions),
            capacity: resources(status.capacity.as_ref()),
            allocatable: resources(status.allocatable.as_ref()),
            addresses: shown_addresses(&addresses),
            taints: taints(node),
            labels: labels.iter().map(|(k, v)| cut_text(&label(k, v))).collect(),
            label_map: bounded_labels(Some(&labels)),
        }
    }
}

fn status_words(node: &Node, conditions: &[NodeCondition]) -> Vec<&'static str> {
    let ready = conditions.iter().find(|c| c.type_ == "Ready");
    let mut words = vec![match ready {
        Some(c) if c.status == "True" => "Ready",
        Some(_) => "NotReady",
        None => "Unknown",
    }];
    if cordoned(node) {
        words.push("SchedulingDisabled");
    }
    words
}
// --- END FEATURE: node-row ---

pub fn cordoned(node: &Node) -> bool {
    node.spec.as_ref().and_then(|s| s.unschedulable) == Some(true)
}

fn first_ip(addresses: &[NodeAddress], kind: &str) -> String {
    addresses
        .iter()
        .find(|a| a.type_ == kind)
        .map_or_else(|| NONE.into(), |a| cut_text(&a.address))
}

// Hostname repeats the node name.
fn shown_addresses(addresses: &[NodeAddress]) -> Vec<String> {
    addresses
        .iter()
        .filter(|a| a.type_ != "Hostname")
        .map(|a| cut_text(&format!("{} {}", a.type_, a.address)))
        .collect()
}

fn problems(conditions: &[NodeCondition]) -> Vec<&'static str> {
    let is_true = |kind: &str| {
        conditions
            .iter()
            .any(|c| c.type_ == kind && c.status == "True")
    };
    PRESSURES
        .iter()
        .filter(|(kind, _)| is_true(kind))
        .map(|(_, words)| *words)
        .collect()
}

fn kernel(info: &NodeSystemInfo) -> String {
    let kernel = or_unknown(&info.kernel_version);
    if info.architecture.is_empty() {
        kernel
    } else {
        format!("{kernel} ({})", cut_text(&info.architecture))
    }
}

fn label(key: &str, value: &str) -> String {
    if value.is_empty() {
        key.into()
    } else {
        format!("{key}={value}")
    }
}

fn taints(node: &Node) -> Vec<String> {
    let taints = node.spec.as_ref().and_then(|s| s.taints.as_deref());
    taints
        .unwrap_or_default()
        .iter()
        .map(|t| {
            let key = label(&t.key, t.value.as_deref().unwrap_or_default());
            cut_text(&format!("{key}:{}", t.effect))
        })
        .collect()
}

// What the store keeps of a watched node: everything the rules, the Analysis reports and
// `NodeRow::from` read, and none of the fields that can be huge (annotations, the image list,
// volume lists).
pub fn slim_node(node: &Node) -> Node {
    let mut node = node.clone();
    node.metadata.annotations = None;
    if let Some(status) = node.status.as_mut() {
        status.images = None;
        (status.volumes_attached, status.volumes_in_use) = (None, None);
        status.config = None;
    }
    node
}

// The counts' pods stay 0: they come from `list_pods`.
pub async fn list_nodes(client: &Client, now: Timestamp) -> Result<(Vec<NodeRow>, Counts)> {
    let (mut rows, mut counts) = (Vec::new(), Counts::default());
    for_each_page(&Api::<Node>::all(client.clone()), |page| {
        rows.extend(page.iter().map(NodeRow::from));
        let c = summarise(page, &[], now);
        counts.nodes_ready += c.nodes_ready;
        counts.nodes_total += c.nodes_total;
    })
    .await
    .context("list nodes")?;
    Ok((rows, counts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::api::core::v1::{NodeSpec, NodeStatus, Taint};

    fn condition(type_: &str, status: &str) -> NodeCondition {
        NodeCondition {
            type_: type_.into(),
            status: status.into(),
            ..NodeCondition::default()
        }
    }

    fn address(type_: &str, address: &str) -> NodeAddress {
        NodeAddress {
            type_: type_.into(),
            address: address.into(),
        }
    }

    fn quantities(memory: &str) -> Option<BTreeMap<String, Quantity>> {
        let pairs = [("cpu", "12"), ("memory", memory), ("pods", "110")];
        Some(
            pairs
                .map(|(k, v)| (k.to_owned(), Quantity(v.to_owned())))
                .into(),
        )
    }

    // The kind control-plane node, as `kubectl get node -o json` returned it.
    fn kind_node() -> Node {
        let mut node = Node::default();
        node.metadata.name = Some("k8rs-control-plane".into());
        node.metadata.labels = Some(
            [
                ("kubernetes.io/os", "linux"),
                ("node-role.kubernetes.io/control-plane", ""),
            ]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into(),
        );
        node.status = Some(NodeStatus {
            conditions: Some(vec![
                condition("MemoryPressure", "False"),
                condition("Ready", "True"),
            ]),
            addresses: Some(vec![
                address("InternalIP", "172.18.0.2"),
                address("Hostname", "k8rs-control-plane"),
            ]),
            capacity: quantities("24275472Ki"),
            allocatable: quantities("24275472Ki"),
            node_info: Some(NodeSystemInfo {
                architecture: "amd64".into(),
                kernel_version: "7.3.8-1-cachyos".into(),
                kubelet_version: "v1.37.0".into(),
                os_image: "Debian GNU/Linux 13 (trixie)".into(),
                container_runtime_version: "containerd://2.3.4".into(),
                ..NodeSystemInfo::default()
            }),
            ..NodeStatus::default()
        });
        node
    }

    #[test]
    fn ready_node_matches_kubectl_get_nodes_wide() {
        let row = NodeRow::from(&kind_node());
        let cells = [
            &row.name,
            &row.status,
            &row.roles,
            &row.version,
            &row.internal_ip,
            &row.external_ip,
            &row.os_image,
            &row.kernel,
            &row.runtime,
        ];
        assert_eq!(
            cells.map(String::as_str),
            [
                "k8rs-control-plane",
                "Ready",
                "control-plane",
                "v1.37.0",
                "172.18.0.2",
                "<none>",
                "Debian GNU/Linux 13 (trixie)",
                "7.3.8-1-cachyos (amd64)",
                "containerd://2.3.4",
            ]
        );
        assert!(row.ready);
        assert!(row.problems.is_empty());
        assert_eq!(row.capacity.memory, "23.2 GiB");
        assert_eq!(row.allocatable.cpu, "12");
        assert_eq!(row.addresses, ["InternalIP 172.18.0.2"]);
        assert_eq!(
            row.labels,
            [
                "kubernetes.io/os=linux",
                "node-role.kubernetes.io/control-plane"
            ]
        );
        let by_key = |k: &str| row.label_map.get(k).map(String::as_str);
        assert_eq!(by_key("kubernetes.io/os"), Some("linux"));
        assert_eq!(by_key("node-role.kubernetes.io/control-plane"), Some(""));
        assert!(row.taints.is_empty());
    }

    #[test]
    fn not_ready_node_names_its_pressure_and_cordon() {
        let mut node = kind_node();
        let status = node.status.as_mut().unwrap();
        status.conditions = Some(vec![
            condition("Ready", "Unknown"),
            condition("DiskPressure", "True"),
            condition("PIDPressure", "True"),
        ]);
        node.spec = Some(NodeSpec {
            unschedulable: Some(true),
            taints: Some(vec![Taint {
                key: "node.kubernetes.io/unreachable".into(),
                effect: "NoSchedule".into(),
                ..Taint::default()
            }]),
            ..NodeSpec::default()
        });
        let row = NodeRow::from(&node);
        assert_eq!(row.status, "NotReady,SchedulingDisabled");
        assert!(!row.ready);
        assert_eq!(row.problems, ["low on disk space", "low on process IDs"]);
        assert_eq!(row.taints, ["node.kubernetes.io/unreachable:NoSchedule"]);
    }

    #[test]
    fn node_without_status_is_unknown_with_placeholders() {
        let row = NodeRow::from(&Node::default());
        assert_eq!(row.status, "Unknown");
        assert_eq!(row.roles, "<none>");
        assert_eq!(row.internal_ip, "<none>");
        assert_eq!(row.os_image, "<unknown>");
        assert_eq!(row.kernel, "<unknown>");
        assert_eq!(row.capacity.memory, "<unknown>");
        assert_eq!(row.created, None);
    }

    #[test]
    fn slim_node_drops_the_bulky_fields_and_keeps_what_the_row_reads() {
        let mut node = kind_node();
        node.metadata.annotations = Some([("a".to_owned(), "x".repeat(1000))].into());
        node.status.as_mut().unwrap().images = Some(vec![Default::default()]);
        let slim = slim_node(&node);
        assert_eq!(slim.metadata.annotations, None);
        assert_eq!(slim.status.as_ref().unwrap().images, None);
        assert_eq!(NodeRow::from(&slim), NodeRow::from(&kind_node()));
    }

    #[test]
    fn roles_merge_both_labels_sorted_and_skip_empty() {
        let labels: BTreeMap<String, String> = [
            ("node-role.kubernetes.io/worker", ""),
            ("node-role.kubernetes.io/", ""),
            ("kubernetes.io/role", "edge"),
            ("node-role.kubernetes.io/edge", ""),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .into();
        assert_eq!(roles(&labels), "edge,worker");
    }

    #[test]
    fn gib_converts_binary_quantities_and_keeps_the_rest() {
        assert_eq!(gib("24275472Ki"), "23.2 GiB");
        assert_eq!(gib("2Gi"), "2.0 GiB");
        assert_eq!(gib("1073741824"), "1.0 GiB");
        assert_eq!(gib("8G"), "8G");
        assert_eq!(gib("1.5Gi"), "1.5Gi");
    }

    #[test]
    fn api_text_loses_control_characters() {
        let mut node = kind_node();
        node.metadata.name = Some("evil\x1b[2Jnode".into());
        let row = NodeRow::from(&node);
        assert_eq!(row.name, "evil[2Jnode");
    }

    #[test]
    fn long_node_info_text_is_cut() {
        let huge = "X".repeat(5000);
        let mut n = Node::default();
        n.status.get_or_insert_default().node_info = Some(NodeSystemInfo {
            kubelet_version: huge.clone(),
            os_image: huge.clone(),
            architecture: huge,
            ..NodeSystemInfo::default()
        });
        assert!(format!("{:?}", NodeRow::from(&n)).len() < 3000);
    }
}
