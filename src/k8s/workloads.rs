use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::jiff::Timestamp;
use kube::core::Selector;

use super::kinds::{KindRow, Mark, ready_mark};
use super::label_filter::usable_selector;
use super::summary::{self, Summary};
use super::{bounded, cut_text};

#[derive(Debug, PartialEq)]
pub(super) struct Identity {
    pub namespace: String,
    pub name: String,
    pub created: Option<Timestamp>,
}

pub(super) fn identity(meta: &ObjectMeta) -> Identity {
    let text = |s: &Option<String>| bounded(s.as_deref().unwrap_or_default());
    Identity {
        namespace: text(&meta.namespace),
        name: text(&meta.name),
        created: meta.creation_timestamp.as_ref().map(|t| t.0),
    }
}

// kubectl prints `readyReplicas/spec.replicas`; an unset spec means one replica.
fn ready_of_desired(ready: Option<i32>, desired: Option<i32>) -> (i32, i32) {
    (ready.unwrap_or(0), desired.unwrap_or(1))
}

fn ready_text((ready, desired): (i32, i32)) -> String {
    format!("{ready}/{desired}")
}

// --- START FEATURE: deployment-row ---
#[derive(Debug, PartialEq)]
pub struct DeploymentRow {
    id: Identity,
    pub ready: (i32, i32),
    pub up_to_date: i32,
    pub available: i32,
}

impl KindRow for DeploymentRow {
    type Obj = Deployment;
    const COLUMNS: &'static [&'static str] = &[
        "NAMESPACE",
        "NAME",
        "READY",
        "UP-TO-DATE",
        "AVAILABLE",
        "AGE",
    ];

    fn from_obj(obj: &Deployment) -> Self {
        let status = obj.status.as_ref();
        let replicas = obj.spec.replicas;
        Self {
            id: identity(&obj.metadata),
            ready: ready_of_desired(status.and_then(|s| s.ready_replicas), replicas),
            up_to_date: status.and_then(|s| s.updated_replicas).unwrap_or(0),
            available: status.and_then(|s| s.available_replicas).unwrap_or(0),
        }
    }
    fn name(&self) -> &str {
        &self.id.name
    }
    fn namespace(&self) -> Option<&str> {
        Some(&self.id.namespace)
    }
    fn created(&self) -> Option<Timestamp> {
        self.id.created
    }
    fn cells(&self) -> Vec<String> {
        vec![
            ready_text(self.ready),
            self.up_to_date.to_string(),
            self.available.to_string(),
        ]
    }
    fn mark(&self) -> Mark {
        ready_mark(self.ready.0, self.ready.1)
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::deployment(obj, self.mark(), self.ready)
    }
    fn pods(&self, obj: &Self::Obj) -> Option<Selector> {
        usable_selector(&obj.spec.selector)
    }
}
// --- END FEATURE: deployment-row ---

// --- START FEATURE: statefulset-row ---
#[derive(Debug, PartialEq)]
pub struct StatefulSetRow {
    id: Identity,
    pub ready: (i32, i32),
}

impl KindRow for StatefulSetRow {
    type Obj = StatefulSet;
    const COLUMNS: &'static [&'static str] = &["NAMESPACE", "NAME", "READY", "AGE"];

    fn from_obj(obj: &StatefulSet) -> Self {
        let ready = obj.status.as_ref().and_then(|s| s.ready_replicas);
        let replicas = obj.spec.replicas;
        Self {
            id: identity(&obj.metadata),
            ready: ready_of_desired(ready, replicas),
        }
    }
    fn name(&self) -> &str {
        &self.id.name
    }
    fn namespace(&self) -> Option<&str> {
        Some(&self.id.namespace)
    }
    fn created(&self) -> Option<Timestamp> {
        self.id.created
    }
    fn cells(&self) -> Vec<String> {
        vec![ready_text(self.ready)]
    }
    fn mark(&self) -> Mark {
        ready_mark(self.ready.0, self.ready.1)
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::statefulset(obj, self.mark(), self.ready)
    }
    fn pods(&self, obj: &Self::Obj) -> Option<Selector> {
        usable_selector(&obj.spec.selector)
    }
}
// --- END FEATURE: statefulset-row ---

// --- START FEATURE: daemonset-row ---
#[derive(Debug, PartialEq)]
pub struct DaemonSetRow {
    id: Identity,
    pub counts: [i32; 5],
    pub node_selector: String,
}

// kubectl prints `key=value` pairs sorted by key, or `<none>`.
fn node_selector_text(selector: Option<&std::collections::BTreeMap<String, String>>) -> String {
    let pairs: Vec<String> = selector
        .into_iter()
        .flatten()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    match pairs.join(",") {
        text if text.is_empty() => "<none>".into(),
        text => cut_text(&text),
    }
}

impl KindRow for DaemonSetRow {
    type Obj = DaemonSet;
    const COLUMNS: &'static [&'static str] = &[
        "NAMESPACE",
        "NAME",
        "DESIRED",
        "CURRENT",
        "READY",
        "UP-TO-DATE",
        "AVAILABLE",
        "NODE SELECTOR",
        "AGE",
    ];

    fn from_obj(obj: &DaemonSet) -> Self {
        let status = obj.status.as_ref();
        let count = |f: fn(&k8s_openapi::api::apps::v1::DaemonSetStatus) -> Option<i32>| {
            status.and_then(f).unwrap_or(0)
        };
        let selector = obj
            .spec
            .template
            .spec
            .as_ref()
            .and_then(|p| p.node_selector.as_ref());
        Self {
            id: identity(&obj.metadata),
            counts: [
                status.map_or(0, |s| s.desired_number_scheduled),
                status.map_or(0, |s| s.current_number_scheduled),
                status.map_or(0, |s| s.number_ready),
                count(|s| s.updated_number_scheduled),
                count(|s| s.number_available),
            ],
            node_selector: node_selector_text(selector),
        }
    }
    fn name(&self) -> &str {
        &self.id.name
    }
    fn namespace(&self) -> Option<&str> {
        Some(&self.id.namespace)
    }
    fn created(&self) -> Option<Timestamp> {
        self.id.created
    }
    fn cells(&self) -> Vec<String> {
        let counts = self.counts.iter().map(i32::to_string);
        counts.chain([self.node_selector.clone()]).collect()
    }
    fn mark(&self) -> Mark {
        let [desired, _, ready, ..] = self.counts;
        ready_mark(ready, desired)
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        let [desired, _, ready, ..] = self.counts;
        summary::daemonset(obj, self.mark(), (ready, desired), &self.node_selector)
    }
    fn pods(&self, obj: &Self::Obj) -> Option<Selector> {
        usable_selector(&obj.spec.selector)
    }
}
// --- END FEATURE: daemonset-row ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::kinds::table_row;
    use k8s_openapi::api::apps::v1::{DeploymentSpec, DeploymentStatus};

    fn fixture(dir: &str, name: &str) -> (String, String) {
        let base = format!("{}/tests/fixtures/{dir}/{name}", env!("CARGO_MANIFEST_DIR"));
        let read = |ext| std::fs::read_to_string(format!("{base}.{ext}")).unwrap();
        (read("json"), read("txt"))
    }

    // `kubectl get <kind> -n <ns> --no-headers` without the NAME and AGE columns.
    fn kubectl_cells(line: &str) -> Vec<String> {
        let words: Vec<_> = line.split_whitespace().collect();
        words[1..words.len() - 1]
            .iter()
            .map(|w| (*w).to_owned())
            .collect()
    }

    #[test]
    fn deployment_cells_equal_the_captured_kubectl_line() {
        let (json, line) = fixture("deployments", "web");
        let row = table_row(&DeploymentRow::from_obj(
            &k8s_openapi::serde_json::from_str(&json).unwrap(),
        ));
        assert_eq!(
            (row.namespace.as_deref(), row.name.as_str()),
            (Some("lab"), "web")
        );
        assert_eq!(row.cells, kubectl_cells(&line));
        assert!(row.created.is_some());
    }

    #[test]
    fn statefulset_cells_equal_the_captured_kubectl_line() {
        let (json, line) = fixture("statefulsets", "db");
        let row = table_row(&StatefulSetRow::from_obj(
            &k8s_openapi::serde_json::from_str(&json).unwrap(),
        ));
        assert_eq!(
            (row.namespace.as_deref(), row.name.as_str()),
            (Some("lab"), "db")
        );
        assert_eq!(row.cells, kubectl_cells(&line));
    }

    #[test]
    fn daemonset_cells_equal_the_captured_kubectl_line() {
        let (json, line) = fixture("daemonsets", "kindnet");
        let row = table_row(&DaemonSetRow::from_obj(
            &k8s_openapi::serde_json::from_str(&json).unwrap(),
        ));
        assert_eq!(
            (row.namespace.as_deref(), row.name.as_str()),
            (Some("kube-system"), "kindnet")
        );
        assert_eq!(row.cells, kubectl_cells(&line));
    }

    #[test]
    fn a_daemonset_without_status_or_selector_reads_zeros_and_none() {
        let obj = DaemonSet::default();
        assert_eq!(
            DaemonSetRow::from_obj(&obj).cells(),
            ["0", "0", "0", "0", "0", "<none>"]
        );
    }

    #[test]
    fn a_node_selector_is_sorted_pairs_and_stripped() {
        let mut obj = DaemonSet::default();
        let pod = obj.spec.template.spec.get_or_insert_with(Default::default);
        let pairs = [("zone", "a\x1b[2J"), ("disk", "ssd")];
        pod.node_selector = Some(pairs.map(|(k, v)| (k.into(), v.into())).into());
        assert_eq!(
            DaemonSetRow::from_obj(&obj).node_selector,
            "disk=ssd,zone=a[2J"
        );
    }

    #[test]
    fn a_deployment_with_none_available_reads_zero_of_two() {
        let obj = Deployment {
            spec: DeploymentSpec {
                replicas: Some(2),
                ..DeploymentSpec::default()
            },
            status: Some(DeploymentStatus::default()),
            ..Deployment::default()
        };
        assert_eq!(DeploymentRow::from_obj(&obj).cells(), ["0/2", "0", "0"]);
    }

    #[test]
    fn ids_are_stripped_of_control_characters() {
        let mut obj = Deployment::default();
        obj.metadata.name = Some("we\x1b[2Jb".into());
        assert_eq!(DeploymentRow::from_obj(&obj).name(), "we[2Jb");
    }

    #[test]
    fn a_huge_node_selector_is_cut() {
        let mut obj = DaemonSet::default();
        let pod = obj.spec.template.spec.get_or_insert_with(Default::default);
        pod.node_selector = Some([("k".into(), "v".repeat(10_000))].into());
        assert!(DaemonSetRow::from_obj(&obj).node_selector.chars().count() <= 400);
    }

    #[test]
    fn a_huge_name_is_cut() {
        let mut obj = Deployment::default();
        obj.metadata.name = Some("n".repeat(10_000));
        assert!(DeploymentRow::from_obj(&obj).name().chars().count() <= 400);
    }

    #[test]
    fn a_hostile_deployment_name_reaches_the_table_row_stripped() {
        let mut obj = Deployment::default();
        obj.metadata.name = Some("\x1b[31mweb".into());
        obj.metadata.namespace = Some("la\x07b".into());
        let row = crate::k8s::row_of::<DeploymentRow>(&obj);
        assert_eq!(
            (row.name.as_str(), row.namespace.as_deref()),
            ("[31mweb", Some("lab"))
        );
    }
}
