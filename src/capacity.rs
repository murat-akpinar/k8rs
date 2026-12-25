use std::collections::{BTreeMap, HashMap};

use k8s_openapi::api::core::v1::{Container, Node, Pod, PodSpec};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;

use crate::drain::{node_name, phase, rank};
use crate::k8s::{Fact, Mark, Summary, gauge_fact, plain};

// From this share of CPU, memory or pods on, a node is called almost full.
const CAPACITY_WARN: u64 = 90;
const MILLIS: u64 = 1000;
const FULL: u64 = 100;
const NOT_KNOWN: &str = "–";
const NO_SUM: &str = "n/a";

const MEMORY_UNITS: [(&str, u64); 3] = [("Gi", 1 << 30), ("Mi", 1 << 20), ("Ki", 1 << 10)];

type List = BTreeMap<String, Quantity>;

// The multiplier and the divisor of a suffix of the Kubernetes quantity format.
fn factor(suffix: &str) -> Option<(u128, u128)> {
    let binary = |power: u32| Some((1 << (10 * power), 1));
    let decimal = |power: u32| Some((10_u128.checked_pow(power)?, 1));
    match suffix {
        "n" => Some((1, 1_000_000_000)),
        "u" => Some((1, 1_000_000)),
        "m" => Some((1, 1000)),
        "" => Some((1, 1)),
        "k" => decimal(3),
        "M" => decimal(6),
        "G" => decimal(9),
        "T" => decimal(12),
        "P" => decimal(15),
        "E" => decimal(18),
        "Ki" => binary(1),
        "Mi" => binary(2),
        "Gi" => binary(3),
        "Ti" => binary(4),
        "Pi" => binary(5),
        "Ei" => binary(6),
        _ => {
            let power: i32 = suffix.strip_prefix(['e', 'E'])?.parse().ok()?;
            let size = 10_u128.checked_pow(power.unsigned_abs())?;
            Some(if power < 0 { (1, size) } else { (size, 1) })
        }
    }
}

// The quantity in units of 1/`scale`, rounded up as Kubernetes does; `None` when it is not one,
// is negative or does not fit.
fn scaled(q: &Quantity, scale: u64) -> Option<u64> {
    let text = q.0.strip_prefix('+').unwrap_or(&q.0);
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.');
    let (number, suffix) = text.split_at(end.unwrap_or(text.len()));
    let (whole, part) = number.split_once('.').unwrap_or((number, ""));
    let digits: u128 = format!("{whole}{part}").parse().ok()?;
    let (times, over) = factor(suffix)?;
    let decimals = 10_u128.checked_pow(u32::try_from(part.len()).ok()?)?;
    let value = digits.checked_mul(times)?.checked_mul(scale.into())?;
    u64::try_from(value.div_ceil(over.checked_mul(decimals)?)).ok()
}

pub fn cpu_millis(q: &Quantity) -> Option<u64> {
    scaled(q, MILLIS)
}

pub fn bytes(q: &Quantity) -> Option<u64> {
    scaled(q, 1)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Requests {
    pub cpu_millis: u64,
    pub memory_bytes: u64,
}

// `None` where the sum would leave something out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub cpu_millis: Option<u64>,
    pub memory_bytes: Option<u64>,
}

fn cpu_of(list: Option<&List>) -> Option<u64> {
    list?.get("cpu").and_then(cpu_millis)
}

fn memory_of(list: Option<&List>) -> Option<u64> {
    list?.get("memory").and_then(bytes)
}

// --- START FEATURE: pod-requests ---
// What the scheduler charges a pod for one resource, the KEP-753 formula of `PodRequests` in
// k8s.io/component-helpers: an init container runs beside the sidecars started before it, and the
// pod needs the larger of that peak and what runs afterwards.
fn charged(spec: &PodSpec, of: impl Fn(&Container) -> u64) -> u64 {
    let (mut sidecars, mut peak) = (0_u64, 0);
    for c in spec.init_containers.iter().flatten() {
        let running = sidecars.saturating_add(of(c));
        peak = running.max(peak);
        if c.restart_policy.as_deref() == Some("Always") {
            sidecars = running;
        }
    }
    let regular = spec.containers.iter().map(of);
    regular.fold(sidecars, u64::saturating_add).max(peak)
}

// Resources set on the pod itself win over the sum, and the runtime's overhead comes on top.
// Only the spec is read, as for kubectl's totals: during a resize the scheduler may hold more.
pub fn pod_requests(spec: &PodSpec) -> Requests {
    let total = |read: fn(Option<&List>) -> Option<u64>| {
        let of = |c: &Container| read(c.resources.as_ref().and_then(|r| r.requests.as_ref()));
        let own = read(spec.resources.as_ref().and_then(|r| r.requests.as_ref()));
        let sum = own.unwrap_or_else(|| charged(spec, |c| of(c).unwrap_or(0)));
        sum.saturating_add(read(spec.overhead.as_ref()).unwrap_or(0))
    };
    Requests {
        cpu_millis: total(cpu_of),
        memory_bytes: total(memory_of),
    }
}

// A limit of 0 is no limit to the kubelet.
pub fn pod_limits(spec: &PodSpec) -> Limits {
    let total = |read: fn(Option<&List>) -> Option<u64>| {
        let set = |list: Option<&List>| read(list).filter(|n| *n > 0);
        let of = |c: &Container| set(c.resources.as_ref().and_then(|r| r.limits.as_ref()));
        let own = set(spec.resources.as_ref().and_then(|r| r.limits.as_ref()));
        let init = spec.init_containers.iter().flatten();
        let all = init.chain(&spec.containers).all(|c| of(c).is_some());
        let sum = own.or_else(|| all.then(|| charged(spec, |c| of(c).unwrap_or(0))))?;
        Some(sum.saturating_add(read(spec.overhead.as_ref()).unwrap_or(0)))
    };
    Limits {
        cpu_millis: total(cpu_of),
        memory_bytes: total(memory_of),
    }
}
// --- END FEATURE: pod-requests ---

// --- START FEATURE: capacity-report ---
// What `kubectl describe node` prints under "Allocated resources", for every node.
#[derive(Clone, Debug, PartialEq)]
pub struct CapacityRow {
    // As the API sent it.
    pub node: String,
    pub cpu_requested: u64,
    pub cpu_allocatable: Option<u64>,
    pub memory_requested: u64,
    pub memory_allocatable: Option<u64>,
    pub pods_used: u64,
    pub pods_allocatable: Option<u64>,
    pub cpu_limits: Option<u64>,
    pub memory_limits: Option<u64>,
}

fn row(node: &Node, pods: &[&PodSpec]) -> CapacityRow {
    let status = node.status.as_ref();
    let allocatable = status.and_then(|s| s.allocatable.as_ref());
    let sizes = allocatable
        .filter(|a| !a.is_empty())
        .or_else(|| status.and_then(|s| s.capacity.as_ref()));
    let some = |n: Option<u64>| n.filter(|n| *n > 0);
    let sum = |a: Option<u64>, b: Option<u64>| Some(a?.saturating_add(b?));
    let mut row = CapacityRow {
        node: node.metadata.name.clone().unwrap_or_default(),
        cpu_requested: 0,
        cpu_allocatable: some(cpu_of(sizes)),
        memory_requested: 0,
        memory_allocatable: some(memory_of(sizes)),
        pods_used: pods.len() as u64,
        pods_allocatable: some(sizes.and_then(|s| s.get("pods")).and_then(bytes)),
        cpu_limits: Some(0),
        memory_limits: Some(0),
    };
    for spec in pods {
        let (requests, limits) = (pod_requests(spec), pod_limits(spec));
        row.cpu_requested = row.cpu_requested.saturating_add(requests.cpu_millis);
        row.memory_requested = row.memory_requested.saturating_add(requests.memory_bytes);
        row.cpu_limits = sum(row.cpu_limits, limits.cpu_millis);
        row.memory_limits = sum(row.memory_limits, limits.memory_bytes);
    }
    row
}

// Finished pods hold nothing and are left out, as kubectl does.
pub fn capacity_report(nodes: &[Node], pods: &[Pod]) -> Vec<CapacityRow> {
    let mut on: HashMap<&str, Vec<&PodSpec>> = HashMap::new();
    let running = |p: &&Pod| !matches!(phase(p), "Succeeded" | "Failed");
    for pod in pods.iter().filter(running) {
        if let (Some(node), Some(spec)) = (node_name(pod), &pod.spec) {
            on.entry(node).or_default().push(spec);
        }
    }
    let here = |n: &Node| on.get(n.metadata.name.as_deref()?).map(Vec::as_slice);
    let rows = nodes.iter().map(|n| row(n, here(n).unwrap_or_default()));
    let mut rows: Vec<CapacityRow> = rows.collect();
    rows.sort_by_key(|r| rank(r.mark(false)));
    rows
}

// The whole cluster as one row; a size one node does not report is not known for the sum either.
pub fn total(rows: &[CapacityRow]) -> CapacityRow {
    let sum = |of: fn(&CapacityRow) -> u64| rows.iter().map(of).fold(0, u64::saturating_add);
    let known = |of: fn(&CapacityRow) -> Option<u64>| {
        let sizes = rows.iter().map(of);
        sizes.reduce(|a, b| Some(a?.saturating_add(b?))).flatten()
    };
    CapacityRow {
        node: String::new(),
        cpu_requested: sum(|r| r.cpu_requested),
        cpu_allocatable: known(|r| r.cpu_allocatable),
        memory_requested: sum(|r| r.memory_requested),
        memory_allocatable: known(|r| r.memory_allocatable),
        pods_used: sum(|r| r.pods_used),
        pods_allocatable: known(|r| r.pods_allocatable),
        cpu_limits: known(|r| r.cpu_limits),
        memory_limits: known(|r| r.memory_limits),
    }
}

// The node with the highest share of anything, that share and what it is of. The first wins a tie.
pub fn fullest_node(rows: &[CapacityRow]) -> Option<(&CapacityRow, u64, &'static str)> {
    let full = rows.iter().rev().filter_map(|r| {
        let (percent, name, _) = r.fullest()?;
        Some((r, percent, name))
    });
    full.max_by_key(|(_, percent, _)| *percent)
}

pub fn nearly_full(percent: u64) -> bool {
    percent >= CAPACITY_WARN
}

pub struct Share {
    pub label: &'static str,
    pub used: String,
    pub whole: Option<String>,
    pub percent: Option<u64>,
}

// Cut like kubectl's percentages, from the same floating-point division.
fn percent(part: u64, whole: Option<u64>) -> Option<u64> {
    whole.map(|whole| (part as f64 / whole as f64 * 100.0) as u64)
}

fn cpu_text(millis: u64) -> String {
    if millis.is_multiple_of(MILLIS) {
        (millis / MILLIS).to_string()
    } else {
        format!("{millis}m")
    }
}

fn memory_text(bytes: u64) -> String {
    let unit = MEMORY_UNITS.iter().find(|(_, size)| bytes >= *size);
    let Some((name, size)) = unit else {
        return bytes.to_string();
    };
    let tenths = (u128::from(bytes) * 10 + u128::from(size / 2)) / u128::from(*size);
    match tenths % 10 {
        0 => format!("{}{name}", tenths / 10),
        part => format!("{}.{part}{name}", tenths / 10),
    }
}

fn or_unknown(text: Option<String>) -> String {
    text.unwrap_or_else(|| NOT_KNOWN.into())
}

fn pods_text(pods: u64) -> String {
    pods.to_string()
}

impl CapacityRow {
    fn cpu_percent(&self) -> Option<u64> {
        percent(self.cpu_requested, self.cpu_allocatable)
    }

    fn memory_percent(&self) -> Option<u64> {
        percent(self.memory_requested, self.memory_allocatable)
    }

    fn pods_percent(&self) -> Option<u64> {
        percent(self.pods_used, self.pods_allocatable)
    }

    pub fn shares(&self) -> [Share; 3] {
        let share = |label, used, whole: Option<u64>, text: fn(u64) -> String| Share {
            label,
            used: text(used),
            whole: whole.map(text),
            percent: percent(used, whole),
        };
        [
            share("CPU", self.cpu_requested, self.cpu_allocatable, cpu_text),
            share(
                "Memory",
                self.memory_requested,
                self.memory_allocatable,
                memory_text,
            ),
            share("Pods", self.pods_used, self.pods_allocatable, pods_text),
        ]
    }

    // The highest share, its name and what it is a share of.
    fn fullest(&self) -> Option<(u64, &'static str, &'static str)> {
        let shares = [
            (self.pods_percent(), "pods", "pod slots are taken"),
            (self.memory_percent(), "memory", "memory is requested"),
            (self.cpu_percent(), "CPU", "CPU is requested"),
        ];
        let known = shares
            .into_iter()
            .filter_map(|(n, name, what)| Some((n?, name, what)));
        known.max_by_key(|(n, ..)| *n)
    }

    // `stale`: the pods or nodes stopped updating, so nothing is called fine or full.
    pub fn mark(&self, stale: bool) -> Mark {
        let sizes = [
            self.cpu_allocatable,
            self.memory_allocatable,
            self.pods_allocatable,
        ];
        match self.fullest() {
            _ if stale => Mark::None,
            Some((n, ..)) if nearly_full(n) => Mark::Warn,
            _ if sizes.contains(&None) => Mark::None,
            _ => Mark::Ok,
        }
    }

    fn sentence(&self, stale: bool) -> String {
        match (self.mark(stale), self.fullest()) {
            (Mark::Warn, Some((n, _, what))) => {
                let how = if n < FULL { "Almost full" } else { "Full" };
                format!("{how}: {n}% of its {what}.")
            }
            (Mark::Ok, _) => {
                let left = |whole: Option<u64>, part| whole.unwrap_or(0).saturating_sub(part);
                let pods = left(self.pods_allocatable, self.pods_used);
                format!(
                    "Room left: {} CPU, {} of memory and {pods} {}.",
                    cpu_text(left(self.cpu_allocatable, self.cpu_requested)),
                    memory_text(left(self.memory_allocatable, self.memory_requested)),
                    if pods == 1 { "pod" } else { "pods" },
                )
            }
            _ if stale => "Cannot tell: the pods or nodes are out of date.".into(),
            _ => "Cannot tell: the node reports no capacity.".into(),
        }
    }

    fn limits_text(&self) -> String {
        let shown = |limits: Option<u64>, whole, text: fn(u64) -> String, what: &str| {
            let limits = limits?;
            let share = percent(limits, whole).map(|n| format!(" ({n}%)"));
            Some(format!(
                "{}{what}{}",
                text(limits),
                share.unwrap_or_default()
            ))
        };
        let cpu = shown(self.cpu_limits, self.cpu_allocatable, cpu_text, " CPU");
        let memory = shown(
            self.memory_limits,
            self.memory_allocatable,
            memory_text,
            " of memory",
        );
        match (cpu, memory) {
            (Some(cpu), Some(memory)) => format!("{cpu} · {memory}"),
            (Some(cpu), None) => format!("{cpu} · memory {NO_SUM}: some containers have no limit"),
            (None, Some(memory)) => {
                format!("{memory} · CPU {NO_SUM}: some containers have no limit")
            }
            (None, None) => {
                format!("{NO_SUM}: some containers have no limit, so a sum would say too little")
            }
        }
    }

    // The cells of the table after the node's name.
    pub fn cells(&self) -> Vec<String> {
        let of = |part, whole: Option<u64>, text: fn(u64) -> String| {
            format!("{}/{}", text(part), or_unknown(whole.map(text)))
        };
        let share = |n: Option<u64>| or_unknown(n.map(|n| format!("{n}%")));
        let limit = |n: Option<u64>, text| n.map_or_else(|| NO_SUM.into(), text);
        vec![
            of(self.cpu_requested, self.cpu_allocatable, cpu_text),
            share(self.cpu_percent()),
            of(self.memory_requested, self.memory_allocatable, memory_text),
            share(self.memory_percent()),
            of(self.pods_used, self.pods_allocatable, pods_text),
            limit(self.cpu_limits, cpu_text as fn(u64) -> String),
            limit(self.memory_limits, memory_text),
        ]
    }

    pub fn summary(&self, stale: bool) -> Summary {
        let share = |label, part, whole: Option<u64>, text: fn(u64) -> String| {
            let (part_text, whole_text) = (text(part), or_unknown(whole.map(text)));
            match percent(part, whole) {
                Some(n) => gauge_fact(label, n, &format!("{part_text} / {whole_text} · {n}%")),
                None => gauge_fact(label, 0, &format!("{part_text} / {whole_text}")),
            }
        };
        let mut summary = plain(&self.sentence(stale), &[("Limits", self.limits_text())]);
        let shares: [Fact; 3] = [
            share("CPU", self.cpu_requested, self.cpu_allocatable, cpu_text),
            share(
                "Memory",
                self.memory_requested,
                self.memory_allocatable,
                memory_text,
            ),
            share("Pods", self.pods_used, self.pods_allocatable, pods_text),
        ];
        summary.facts.splice(0..0, shares);
        summary
    }
}
// --- END FEATURE: capacity-report ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::{slim, slim_node};
    use k8s_openapi::jiff::Timestamp;
    use k8s_openapi::serde_json::{Value, from_value, json};

    const KI: u64 = 1024;

    fn spec(value: Value) -> PodSpec {
        from_value(value).unwrap()
    }

    fn asks(cpu: &str, memory: &str) -> Value {
        json!({"name": "c", "resources": {"requests": {"cpu": cpu, "memory": memory}}})
    }

    fn limited(cpu: Option<&str>, memory: Option<&str>) -> Value {
        let set = [("cpu", cpu), ("memory", memory)];
        let set = set.into_iter().filter_map(|(k, v)| Some((k, v?)));
        json!({"name": "c", "resources": {"limits": set.collect::<BTreeMap<_, _>>()}})
    }

    fn sidecar(mut container: Value) -> Value {
        container["restartPolicy"] = "Always".into();
        container
    }

    fn pod(node: &str, phase: &str, containers: Value) -> Pod {
        from_value(json!({"metadata": {"name": "p", "namespace": "lab"},
            "spec": {"nodeName": node, "containers": containers}, "status": {"phase": phase}}))
        .unwrap()
    }

    fn node(name: &str, sizes: Value) -> Node {
        from_value(json!({"metadata": {"name": name}, "status": {"allocatable": sizes}})).unwrap()
    }

    fn sized() -> Value {
        json!({"cpu": "10", "memory": "10Gi", "pods": "10"})
    }

    fn sentence(row: &CapacityRow, stale: bool) -> String {
        row.summary(stale).sentence.text(Timestamp::UNIX_EPOCH)
    }

    fn fact(row: &CapacityRow, at: usize) -> String {
        row.summary(false).facts[at]
            .value
            .text(Timestamp::UNIX_EPOCH)
    }

    fn requested(cpu: &str, memory: &str) -> CapacityRow {
        let pods = [pod("n1", "Running", json!([asks(cpu, memory)]))];
        capacity_report(&[node("n1", sized())], &pods).remove(0)
    }

    #[test]
    fn the_total_adds_the_nodes_and_leaves_out_finished_and_unscheduled_pods() {
        let ask = || json!([asks("1500m", "1Gi")]);
        let mut unscheduled = pod("n1", "Pending", ask());
        unscheduled.spec.as_mut().unwrap().node_name = None;
        let pods = [
            pod("n1", "Running", ask()),
            pod("n2", "Running", ask()),
            pod("n2", "Succeeded", ask()),
            unscheduled,
        ];
        let rows = capacity_report(&[node("n1", sized()), node("n2", sized())], &pods);
        let shares = total(&rows).shares().map(|s| (s.used, s.whole, s.percent));
        let known = |used: &str, whole: &str, n| (used.into(), Some(whole.into()), Some(n));
        assert_eq!(
            shares,
            [
                known("3", "20", 15),
                known("2Gi", "20Gi", 10),
                known("2", "20", 10)
            ]
        );
    }

    #[test]
    fn a_size_one_node_does_not_report_is_unknown_for_the_total() {
        let half = node("n2", json!({"memory": "10Gi", "pods": "10"}));
        let rows = capacity_report(&[node("n1", sized()), half], &[]);
        let [cpu, memory, _] = total(&rows).shares();
        assert_eq!((cpu.whole, cpu.percent), (None, None));
        assert_eq!(memory.percent, Some(0));
        assert!(total(&[]).shares().iter().all(|s| s.percent.is_none()));
    }

    #[test]
    fn the_fullest_node_is_the_first_with_the_highest_share() {
        let nodes = ["n1", "n2", "n3"].map(|n| node(n, sized()));
        let full = |n| pod(n, "Running", json!([asks("1", "9Gi")]));
        let rows = capacity_report(&nodes, &[full("n2"), full("n3")]);
        let (row, percent, what) = fullest_node(&rows).unwrap();
        assert_eq!((row.node.as_str(), percent, what), ("n2", 90, "memory"));
        assert!(nearly_full(90) && !nearly_full(89));
        assert!(fullest_node(&[]).is_none());
    }

    #[test]
    fn quantities_become_whole_units_rounded_up_and_the_rest_is_none() {
        for (text, cpu, memory) in [
            ("0", Some(0), Some(0)),
            ("12", Some(12_000), Some(12)),
            ("+2", Some(2000), Some(2)),
            ("250m", Some(250), Some(1)),
            ("0.1", Some(100), Some(1)),
            (".5", Some(500), Some(1)),
            ("1.", Some(1000), Some(1)),
            ("1.1", Some(1100), Some(2)),
            ("100u", Some(1), Some(1)),
            ("1n", Some(1), Some(1)),
            ("24275464Ki", Some(24_858_075_136_000), Some(24_858_075_136)),
            ("1.5Gi", Some(1_610_612_736_000), Some(1_610_612_736)),
            ("1k", Some(1_000_000), Some(1000)),
            ("1e3", Some(1_000_000), Some(1000)),
            ("1E3", Some(1_000_000), Some(1000)),
            ("5e-1", Some(500), Some(1)),
            ("8E", None, Some(8_000_000_000_000_000_000)),
        ] {
            let q = Quantity(text.into());
            assert_eq!((cpu_millis(&q), bytes(&q)), (cpu, memory), "{text}");
        }
        for text in [
            "",
            ".",
            "-1",
            "+-1",
            "m",
            "abc",
            "1.2.3",
            "1 Gi",
            "1gi",
            "1K",
            "1e",
            "1e99",
            "16Ei",
            "99999999999999999999",
            "1e3Ki",
            "é",
        ] {
            assert_eq!(bytes(&Quantity(text.into())), None, "{text}");
        }
    }

    #[test]
    fn a_pod_is_charged_the_larger_of_its_start_and_its_run() {
        for (init, regular, want) in [
            (
                json!([]),
                json!([asks("1", "1Ki"), asks("500m", "2Ki")]),
                (1500, 3),
            ),
            (
                json!([asks("4", "1Ki")]),
                json!([asks("1", "2Ki")]),
                (4000, 2),
            ),
            (
                json!([sidecar(asks("1", "1Ki"))]),
                json!([asks("1", "2Ki")]),
                (2000, 3),
            ),
            (
                json!([sidecar(asks("1", "1Ki")), asks("4", "4Ki")]),
                json!([asks("1", "1Ki")]),
                (5000, 5),
            ),
            (
                json!([asks("4", "4Ki"), sidecar(asks("1", "1Ki"))]),
                json!([asks("1", "1Ki")]),
                (4000, 4),
            ),
            (json!([]), json!([{"name": "c"}]), (0, 0)),
        ] {
            let spec = spec(json!({"initContainers": init, "containers": regular}));
            let got = pod_requests(&spec);
            assert_eq!((got.cpu_millis, got.memory_bytes / KI), want, "{spec:?}");
        }
    }

    #[test]
    fn resources_of_the_pod_itself_win_and_overhead_comes_on_top() {
        let spec = spec(
            json!({"containers": [asks("1", "1Ki"), limited(None, None)],
            "resources": {"requests": {"cpu": "3"}, "limits": {"cpu": "4"}},
            "overhead": {"cpu": "250m", "memory": "1Ki"}}),
        );
        let got = pod_requests(&spec);
        assert_eq!((got.cpu_millis, got.memory_bytes), (3250, 2 * KI));
        let limits = pod_limits(&spec);
        assert_eq!((limits.cpu_millis, limits.memory_bytes), (Some(4250), None));
    }

    #[test]
    fn a_container_without_a_limit_makes_only_that_sum_unknown() {
        for (init, regular, want) in [
            (
                json!([]),
                json!([limited(Some("1"), Some("1Ki"))]),
                (Some(1000), Some(1)),
            ),
            (
                json!([]),
                json!([limited(Some("1"), Some("1Ki")), limited(None, Some("1Ki"))]),
                (None, Some(2)),
            ),
            (
                json!([limited(Some("2"), None)]),
                json!([limited(Some("1"), Some("1Ki"))]),
                (Some(2000), None),
            ),
            (
                json!([]),
                json!([limited(Some("0"), Some("0"))]),
                (None, None),
            ),
        ] {
            let got = pod_limits(&spec(
                json!({"initContainers": init, "containers": regular}),
            ));
            assert_eq!((got.cpu_millis, got.memory_bytes.map(|b| b / KI)), want);
        }
    }

    #[test]
    fn a_node_is_charged_for_its_unfinished_pods_and_the_full_one_comes_first() {
        let pods = [
            pod("n2", "Running", json!([asks("9", "1Gi")])),
            pod("n1", "Pending", json!([asks("950m", "322Mi")])),
            pod("n1", "Succeeded", json!([asks("5", "5Gi")])),
            pod("n1", "Failed", json!([asks("5", "5Gi")])),
            pod("", "Pending", json!([asks("5", "5Gi")])),
        ];
        let slimmed: Vec<Pod> = pods.iter().map(slim).collect();
        let nodes = [node("n1", sized()), node("n2", sized())];
        let rows = capacity_report(&nodes, &pods);
        assert_eq!(
            rows,
            capacity_report(&nodes.map(|n| slim_node(&n)), &slimmed)
        );
        assert_eq!((rows[0].node.as_str(), rows[1].node.as_str()), ("n2", "n1"));
        let want = ["950m/10", "9%", "322Mi/10Gi", "3%", "1/10", "n/a", "n/a"];
        assert_eq!(rows[1].cells(), want);
    }

    #[test]
    fn the_mark_turns_at_ninety_percent_and_names_the_fullest() {
        for (cpu, memory, mark, text) in [
            (
                "8999m",
                "1Gi",
                Mark::Ok,
                "Room left: 1001m CPU, 9Gi of memory and 9 pods.",
            ),
            (
                "9",
                "1Gi",
                Mark::Warn,
                "Almost full: 90% of its CPU is requested.",
            ),
            (
                "9",
                "9728Mi",
                Mark::Warn,
                "Almost full: 95% of its memory is requested.",
            ),
            (
                "12",
                "1Gi",
                Mark::Warn,
                "Full: 120% of its CPU is requested.",
            ),
        ] {
            let row = requested(cpu, memory);
            assert_eq!(
                (row.mark(false), sentence(&row, false).as_str()),
                (mark, text)
            );
            assert_eq!(row.mark(true), Mark::None);
            let stale = "Cannot tell: the pods or nodes are out of date.";
            assert_eq!(sentence(&row, true), stale);
        }
        let pods: Vec<Pod> = (0..9).map(|_| pod("n1", "Running", json!([]))).collect();
        let row = capacity_report(&[node("n1", sized())], &pods).remove(0);
        let text = "Almost full: 90% of its pod slots are taken.";
        assert_eq!(sentence(&row, false), text);
        assert_eq!(fact(&row, 2), "9 / 10 · 90%");
    }

    #[test]
    fn a_node_without_sizes_is_not_judged_and_capacity_stands_in_for_allocatable() {
        let bare = node("n1", json!({}));
        let row = capacity_report(std::slice::from_ref(&bare), &[]).remove(0);
        assert_eq!(row.mark(false), Mark::None);
        let text = "Cannot tell: the node reports no capacity.";
        assert_eq!(sentence(&row, false), text);
        assert_eq!(row.cells()[..2], ["0/–", "–"]);
        assert_eq!(fact(&row, 0), "0 / –");
        let mut old = bare;
        old.status.as_mut().unwrap().capacity = from_value(sized()).unwrap();
        assert_eq!(capacity_report(&[old], &[])[0].mark(false), Mark::Ok);
    }

    #[test]
    fn the_limits_line_never_gives_a_sum_that_leaves_a_container_out() {
        for (cpu, memory, text) in [
            (
                Some("12"),
                Some("5Gi"),
                "12 CPU (120%) · 5Gi of memory (50%)",
            ),
            (
                Some("4"),
                None,
                "4 CPU (40%) · memory n/a: some containers have no limit",
            ),
            (
                None,
                Some("5Gi"),
                "5Gi of memory (50%) · CPU n/a: some containers have no limit",
            ),
            (
                None,
                None,
                "n/a: some containers have no limit, so a sum would say too little",
            ),
        ] {
            let pods = [pod("n1", "Running", json!([limited(cpu, memory)]))];
            let row = capacity_report(&[node("n1", sized())], &pods).remove(0);
            assert_eq!(fact(&row, 3), text);
        }
    }

    #[test]
    fn memory_is_shown_in_the_largest_binary_unit_with_one_decimal() {
        for (bytes, text) in [
            (0, "0"),
            (1023, "1023"),
            (KI, "1Ki"),
            (322 * KI * KI, "322Mi"),
            (24_275_464 * KI, "23.2Gi"),
            (u64::MAX, "17179869184Gi"),
        ] {
            assert_eq!(memory_text(bytes), text);
        }
    }
}
