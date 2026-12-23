use std::cmp::Ordering;
use std::fmt::Debug;

use k8s_openapi::jiff::Timestamp;
use k8s_openapi::serde::de::DeserializeOwned;

use super::events::EventListRow;
use super::hpas::HpaRow;
use super::ingresses::{IngressClassRow, IngressRow};
use super::jobs::{CronJobRow, JobRow};
use super::network_policies::NetworkPolicyRow;
use super::services::ServiceRow;
use super::storage::{PvRow, PvcRow, StorageClassRow};
use super::workloads::{DaemonSetRow, DeploymentRow, StatefulSetRow};

// --- START FEATURE: kind-rows ---
// The one input of the Resources table: every kind becomes `TableRow`s through `KindRow`.
// When the last header is `AGE`, the cell is drawn from `created` at draw time, so it never goes stale.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableRow {
    pub namespace: Option<String>,
    pub name: String,
    // Drawn after the name and never part of it: commands and selectors are built from `name`.
    pub mark: &'static str,
    pub created: Option<Timestamp>,
    pub cells: Vec<String>,
    // Columns drawn as an age from a timestamp at draw time, over the placeholder in `cells`.
    pub ages: Vec<(&'static str, Timestamp)>,
    // Puts a row ahead of the name order: `None` first, then ascending.
    pub sort: Option<Timestamp>,
    // The whole text a row's popup shows, where the kind has one.
    pub detail: Option<String>,
}

// TODO: drop the allow when the kind boxes use Config and Access.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KindGroup {
    Workloads,
    Network,
    Storage,
    Config,
    Access,
    Events,
}

// Each kind box adds its variant here and its entry to `KINDS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KindId {
    Deployment,
    StatefulSet,
    DaemonSet,
    Job,
    CronJob,
    Hpa,
    Service,
    Ingress,
    IngressClass,
    NetworkPolicy,
    Pvc,
    Pv,
    StorageClass,
    Event,
}

#[derive(Clone, Copy, Debug)]
pub struct KindEntry {
    pub id: KindId,
    pub group: KindGroup,
    pub title: &'static str,
    pub short: Option<&'static str>,
    pub kubectl: &'static str,
    pub api_group: &'static str,
    pub namespaced: bool,
}

pub const KINDS: &[KindEntry] = &[
    KindEntry {
        id: KindId::Deployment,
        group: KindGroup::Workloads,
        title: "Deployments",
        short: Some("deploy"),
        kubectl: "deployments",
        api_group: "apps",
        namespaced: true,
    },
    KindEntry {
        id: KindId::StatefulSet,
        group: KindGroup::Workloads,
        title: "StatefulSets",
        short: Some("sts"),
        kubectl: "statefulsets",
        api_group: "apps",
        namespaced: true,
    },
    KindEntry {
        id: KindId::DaemonSet,
        group: KindGroup::Workloads,
        title: "DaemonSets",
        short: Some("ds"),
        kubectl: "daemonsets",
        api_group: "apps",
        namespaced: true,
    },
    KindEntry {
        id: KindId::Job,
        group: KindGroup::Workloads,
        title: "Jobs",
        short: None,
        kubectl: "jobs",
        api_group: "batch",
        namespaced: true,
    },
    KindEntry {
        id: KindId::CronJob,
        group: KindGroup::Workloads,
        title: "CronJobs",
        short: Some("cj"),
        kubectl: "cronjobs",
        api_group: "batch",
        namespaced: true,
    },
    KindEntry {
        id: KindId::Hpa,
        group: KindGroup::Workloads,
        title: "HorizontalPodAutoscalers",
        short: Some("hpa"),
        kubectl: "horizontalpodautoscalers",
        api_group: "autoscaling",
        namespaced: true,
    },
    KindEntry {
        id: KindId::Service,
        group: KindGroup::Network,
        title: "Services",
        short: Some("svc"),
        kubectl: "services",
        api_group: "",
        namespaced: true,
    },
    KindEntry {
        id: KindId::Ingress,
        group: KindGroup::Network,
        title: "Ingresses",
        short: Some("ing"),
        kubectl: "ingresses",
        api_group: "networking.k8s.io",
        namespaced: true,
    },
    KindEntry {
        id: KindId::IngressClass,
        group: KindGroup::Network,
        title: "IngressClasses",
        short: None,
        kubectl: "ingressclasses",
        api_group: "networking.k8s.io",
        namespaced: false,
    },
    KindEntry {
        id: KindId::NetworkPolicy,
        group: KindGroup::Network,
        title: "NetworkPolicies",
        short: Some("netpol"),
        kubectl: "networkpolicies",
        api_group: "networking.k8s.io",
        namespaced: true,
    },
    KindEntry {
        id: KindId::Pvc,
        group: KindGroup::Storage,
        title: "PersistentVolumeClaims",
        short: Some("pvc"),
        kubectl: "persistentvolumeclaims",
        api_group: "",
        namespaced: true,
    },
    KindEntry {
        id: KindId::Pv,
        group: KindGroup::Storage,
        title: "PersistentVolumes",
        short: Some("pv"),
        kubectl: "persistentvolumes",
        api_group: "",
        namespaced: false,
    },
    KindEntry {
        id: KindId::StorageClass,
        group: KindGroup::Storage,
        title: "StorageClasses",
        short: Some("sc"),
        kubectl: "storageclasses",
        api_group: "storage.k8s.io",
        namespaced: false,
    },
    KindEntry {
        id: KindId::Event,
        group: KindGroup::Events,
        title: "Events",
        short: Some("ev"),
        kubectl: "events",
        api_group: "",
        namespaced: true,
    },
];

pub trait KindRow: Sized {
    type Obj: kube::Resource + Clone + DeserializeOwned + Debug + Send + Sync + 'static;
    // Every header, `AGE` last where the kind has one.
    const COLUMNS: &'static [&'static str];
    fn from_obj(obj: &Self::Obj) -> Self;
    fn name(&self) -> &str;
    fn namespace(&self) -> Option<&str>;
    fn created(&self) -> Option<Timestamp>;
    // Every column except a final `AGE`.
    fn cells(&self) -> Vec<String>;
    fn mark(&self) -> &'static str {
        ""
    }
    fn ages(&self) -> Vec<(&'static str, Timestamp)> {
        Vec::new()
    }
    fn sort(&self) -> Option<Timestamp> {
        None
    }
    fn detail(&self) -> Option<String> {
        None
    }
}

pub fn columns(id: KindId) -> &'static [&'static str] {
    match id {
        KindId::Deployment => DeploymentRow::COLUMNS,
        KindId::StatefulSet => StatefulSetRow::COLUMNS,
        KindId::DaemonSet => DaemonSetRow::COLUMNS,
        KindId::Job => JobRow::COLUMNS,
        KindId::CronJob => CronJobRow::COLUMNS,
        KindId::Hpa => HpaRow::COLUMNS,
        KindId::Service => ServiceRow::COLUMNS,
        KindId::Ingress => IngressRow::COLUMNS,
        KindId::IngressClass => IngressClassRow::COLUMNS,
        KindId::NetworkPolicy => NetworkPolicyRow::COLUMNS,
        KindId::Pvc => PvcRow::COLUMNS,
        KindId::Pv => PvRow::COLUMNS,
        KindId::StorageClass => StorageClassRow::COLUMNS,
        KindId::Event => EventListRow::COLUMNS,
    }
}

// The cluster-wide kinds here have a YAML view only; an event's popup is its describe.
pub fn has_describe(id: KindId) -> bool {
    !matches!(
        id,
        KindId::IngressClass | KindId::Pv | KindId::StorageClass | KindId::Event
    )
}

pub fn table_row<R: KindRow>(row: &R) -> TableRow {
    TableRow {
        namespace: row.namespace().map(str::to_owned),
        name: row.name().to_owned(),
        mark: row.mark(),
        created: row.created(),
        cells: row.cells(),
        ages: row.ages(),
        sort: row.sort(),
        detail: row.detail(),
    }
}

pub fn row_of<R: KindRow>(obj: &R::Obj) -> TableRow {
    table_row(&R::from_obj(obj))
}

pub fn row_order(a: &TableRow, b: &TableRow) -> Ordering {
    (a.sort, &a.namespace, &a.name).cmp(&(b.sort, &b.namespace, &b.name))
}
// --- END FEATURE: kind-rows ---

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::api::core::v1::ConfigMap;
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, Time};

    struct ConfigMapRow {
        namespace: String,
        name: String,
        data: usize,
        created: Option<Timestamp>,
    }

    impl KindRow for ConfigMapRow {
        type Obj = ConfigMap;
        const COLUMNS: &'static [&'static str] = &["NAMESPACE", "NAME", "DATA", "AGE"];
        fn from_obj(obj: &ConfigMap) -> Self {
            Self {
                namespace: obj.metadata.namespace.clone().unwrap_or_default(),
                name: obj.metadata.name.clone().unwrap_or_default(),
                data: obj.data.as_ref().map_or(0, |d| d.len()),
                created: obj.metadata.creation_timestamp.as_ref().map(|t| t.0),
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
            vec![self.data.to_string()]
        }
    }

    fn config_map(ns: &str, name: &str, keys: &[&str]) -> ConfigMap {
        ConfigMap {
            metadata: ObjectMeta {
                namespace: Some(ns.into()),
                name: Some(name.into()),
                creation_timestamp: Some(Time(Timestamp::from_second(60).unwrap())),
                ..ObjectMeta::default()
            },
            data: Some(keys.iter().map(|k| ((*k).into(), String::new())).collect()),
            ..ConfigMap::default()
        }
    }

    #[test]
    fn table_row_carries_identity_age_source_and_every_cell_but_age() {
        let row = table_row(&ConfigMapRow::from_obj(&config_map(
            "lab",
            "app",
            &["a", "b"],
        )));
        assert_eq!(row.namespace.as_deref(), Some("lab"));
        assert_eq!(row.name, "app");
        assert_eq!(row.created, Timestamp::from_second(60).ok());
        assert_eq!(row.cells, ["2"]);
        // NAMESPACE and NAME come from the row, AGE from `created`.
        assert_eq!(ConfigMapRow::COLUMNS.len(), row.cells.len() + 3);
    }

    #[test]
    fn rows_order_by_namespace_then_name() {
        let row = |ns: &str, name: &str| row_of::<ConfigMapRow>(&config_map(ns, name, &[]));
        let mut sorted = [row("lab", "b"), row("default", "z"), row("lab", "a")];
        sorted.sort_by(row_order);
        let order: Vec<_> = sorted
            .iter()
            .map(|r| (r.namespace.as_deref(), r.name.as_str()))
            .collect();
        assert_eq!(
            order,
            [
                (Some("default"), "z"),
                (Some("lab"), "a"),
                (Some("lab"), "b")
            ]
        );
    }
}
