use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Debug;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::jiff::Timestamp;
use k8s_openapi::serde::de::DeserializeOwned;
use kube::Resource;
use kube::core::Selector;

use super::access::{
    ClusterRoleBindingRow, ClusterRoleRow, RoleBindingRow, RoleRow, ServiceAccountRow,
};
use super::config_maps::ConfigMapRow;
use super::events::EventListRow;
use super::gateway::GatewayKind;
use super::hpas::HpaRow;
use super::ingresses::{IngressClassRow, IngressRow};
use super::is_ambiguous;
use super::jobs::{CronJobRow, JobRow};
use super::label_filter::bounded_labels;
use super::network_policies::NetworkPolicyRow;
use super::services::{PodSelector, ServiceRow};
use super::storage::{PvRow, PvcRow, StorageClassRow};
use super::summary::{Summary, being_deleted};
use super::workloads::{DaemonSetRow, DeploymentRow, StatefulSetRow};
use crate::audit::told_name;

// How an object does, as docs/screens.md (Marks) words it; `None` is "nothing to judge".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    Ok,
    Warn,
    Error,
    #[default]
    None,
}

pub(super) fn ready_mark(ready: i32, desired: i32) -> Mark {
    match (ready, desired) {
        (_, ..=0) => Mark::None,
        (..=0, _) => Mark::Error,
        (r, d) if r < d => Mark::Warn,
        _ => Mark::Ok,
    }
}

// --- START FEATURE: kind-rows ---
// The one input of the Resources table: every kind becomes `TableRow`s through `KindRow`.
// When the last header is `AGE`, the cell is drawn from `created` at draw time, so it never goes stale.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableRow {
    pub namespace: Option<String>,
    pub name: String,
    // It was cleaned or cut, or holds what is not seen, so it could be read as another one's.
    pub name_changed: bool,
    // For the title of the box, where the name written out differs from the cleaned one.
    pub told: Option<String>,
    // What tells it from one made anew under the same name; a write needs it.
    pub uid: Option<String>,
    // Drawn after the name and never part of it: commands and selectors are built from `name`.
    pub suffix: &'static str,
    pub mark: Mark,
    pub summary: Summary,
    // The pod labels a Service sends its traffic to; its mark and pod count come from the pod store.
    pub selector: Option<PodSelector>,
    // The pods `P` shows: those of a workload, or of a Service, finished ones too.
    pub pods: Option<Selector>,
    pub created: Option<Timestamp>,
    pub cells: Vec<String>,
    // Columns drawn as an age from a timestamp at draw time, over the placeholder in `cells`.
    pub ages: Vec<(&'static str, Timestamp)>,
    // Puts a row ahead of the name order: `None` first, then ascending.
    pub sort: Option<Timestamp>,
    // The whole text a row's popup shows, where the kind has one.
    pub detail: Option<String>,
    // Of a CronJob: whether it starts no Jobs now.
    pub suspended: Option<bool>,
    // For the label filter only, never drawn.
    pub labels: BTreeMap<String, String>,
}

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
    GatewayClass,
    Gateway,
    HttpRoute,
    Pvc,
    Pv,
    StorageClass,
    ConfigMap,
    ServiceAccount,
    Role,
    RoleBinding,
    ClusterRole,
    ClusterRoleBinding,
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
        id: KindId::GatewayClass,
        group: KindGroup::Network,
        title: "GatewayClasses",
        short: Some("gc"),
        kubectl: "gatewayclasses",
        api_group: "gateway.networking.k8s.io",
        namespaced: false,
    },
    KindEntry {
        id: KindId::Gateway,
        group: KindGroup::Network,
        title: "Gateways",
        short: Some("gtw"),
        kubectl: "gateways",
        api_group: "gateway.networking.k8s.io",
        namespaced: true,
    },
    KindEntry {
        id: KindId::HttpRoute,
        group: KindGroup::Network,
        title: "HTTPRoutes",
        short: None,
        kubectl: "httproutes",
        api_group: "gateway.networking.k8s.io",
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
        id: KindId::ConfigMap,
        group: KindGroup::Config,
        title: "ConfigMaps",
        short: Some("cm"),
        kubectl: "configmaps",
        api_group: "",
        namespaced: true,
    },
    KindEntry {
        id: KindId::ServiceAccount,
        group: KindGroup::Access,
        title: "ServiceAccounts",
        short: Some("sa"),
        kubectl: "serviceaccounts",
        api_group: "",
        namespaced: true,
    },
    KindEntry {
        id: KindId::Role,
        group: KindGroup::Access,
        title: "Roles",
        short: None,
        kubectl: "roles",
        api_group: "rbac.authorization.k8s.io",
        namespaced: true,
    },
    KindEntry {
        id: KindId::RoleBinding,
        group: KindGroup::Access,
        title: "RoleBindings",
        short: None,
        kubectl: "rolebindings",
        api_group: "rbac.authorization.k8s.io",
        namespaced: true,
    },
    KindEntry {
        id: KindId::ClusterRole,
        group: KindGroup::Access,
        title: "ClusterRoles",
        short: None,
        kubectl: "clusterroles",
        api_group: "rbac.authorization.k8s.io",
        namespaced: false,
    },
    KindEntry {
        id: KindId::ClusterRoleBinding,
        group: KindGroup::Access,
        title: "ClusterRoleBindings",
        short: None,
        kubectl: "clusterrolebindings",
        api_group: "rbac.authorization.k8s.io",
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
    fn suffix(&self) -> &'static str {
        ""
    }
    // `mark_deleted` turns it into `Warn` for an object that is being deleted, whatever its kind.
    fn mark(&self) -> Mark {
        Mark::None
    }
    fn summary(&self, _: &Self::Obj) -> Summary {
        Summary::default()
    }
    fn selector(&self) -> Option<PodSelector> {
        None
    }
    fn pods(&self, _: &Self::Obj) -> Option<Selector> {
        None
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
    fn suspended(&self) -> Option<bool> {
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
        KindId::GatewayClass => GatewayKind::Class.columns(),
        KindId::Gateway => GatewayKind::Gateway.columns(),
        KindId::HttpRoute => GatewayKind::Route.columns(),
        KindId::Pvc => PvcRow::COLUMNS,
        KindId::Pv => PvRow::COLUMNS,
        KindId::StorageClass => StorageClassRow::COLUMNS,
        KindId::ConfigMap => ConfigMapRow::COLUMNS,
        KindId::ServiceAccount => ServiceAccountRow::COLUMNS,
        KindId::Role => RoleRow::COLUMNS,
        KindId::RoleBinding => RoleBindingRow::COLUMNS,
        KindId::ClusterRole => ClusterRoleRow::COLUMNS,
        KindId::ClusterRoleBinding => ClusterRoleBindingRow::COLUMNS,
        KindId::Event => EventListRow::COLUMNS,
    }
}

// The kinds named here have a YAML view only; an event's popup is its describe.
pub fn has_describe(id: KindId) -> bool {
    has_yaml(id) && !matches!(id, KindId::IngressClass | KindId::Pv | KindId::StorageClass)
}

pub fn has_yaml(id: KindId) -> bool {
    !matches!(
        id,
        KindId::ServiceAccount
            | KindId::Role
            | KindId::RoleBinding
            | KindId::ClusterRole
            | KindId::ClusterRoleBinding
            | KindId::Event
    )
}

pub fn table_row<R: KindRow>(row: &R) -> TableRow {
    TableRow {
        namespace: row.namespace().map(str::to_owned),
        name: row.name().to_owned(),
        name_changed: false,
        told: None,
        uid: None,
        suffix: row.suffix(),
        mark: row.mark(),
        summary: Summary::default(),
        selector: row.selector(),
        pods: None,
        created: row.created(),
        cells: row.cells(),
        ages: row.ages(),
        sort: row.sort(),
        detail: row.detail(),
        suspended: row.suspended(),
        labels: BTreeMap::new(),
    }
}

pub fn row_of<R: KindRow>(obj: &R::Obj) -> TableRow {
    let typed = R::from_obj(obj);
    let mut row = table_row(&typed);
    row.summary = typed.summary(obj);
    row.pods = typed.pods(obj);
    let own_name = obj.meta().name.as_deref().unwrap_or_default();
    row.name_changed = is_ambiguous(own_name);
    row.told = Some(told_name(own_name)).filter(|told| *told != row.name);
    row.uid.clone_from(&obj.meta().uid);
    row.labels = bounded_labels(obj.meta().labels.as_ref());
    mark_deleted(&mut row, obj.meta());
    row
}

pub(super) fn mark_deleted(row: &mut TableRow, meta: &ObjectMeta) {
    if meta.deletion_timestamp.is_some() {
        row.mark = Mark::Warn;
        row.summary.sentence = being_deleted();
        row.selector = None;
    }
}

// What tells an object from the others on screen: its name, and the uid too when the name
// could be read as another one's. Not always the uid: one made anew keeps the selection.
pub fn row_key(shown: String, name_changed: bool, uid: Option<&str>) -> String {
    match uid.filter(|_| name_changed) {
        Some(uid) => format!("{shown}\0{uid}"),
        None => shown,
    }
}

impl TableRow {
    // Of the box under the table.
    pub fn title(&self) -> String {
        let name = self.told.as_ref().unwrap_or(&self.name);
        match &self.namespace {
            Some(namespace) => format!("{namespace}/{name}"),
            None => name.clone(),
        }
    }

    pub fn key(&self) -> String {
        let namespace = self.namespace.as_deref().unwrap_or_default();
        let shown = format!("{namespace}/{}", self.name);
        row_key(shown, self.name_changed, self.uid.as_deref())
    }

    // The same as `key`, without a copy: it is compared with every row on every update.
    pub fn is_same(&self, other: &TableRow) -> bool {
        self.identity() == other.identity()
    }

    fn identity(&self) -> (Option<&str>, &str, Option<&str>) {
        let uid = self.uid.as_deref().filter(|_| self.name_changed);
        (self.namespace.as_deref(), &self.name, uid)
    }
}

pub fn row_order(a: &TableRow, b: &TableRow) -> Ordering {
    (a.sort, a.identity()).cmp(&(b.sort, b.identity()))
}
// --- END FEATURE: kind-rows ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::{
        CronJobRow, EventListRow, GatewayKind, HpaRow, NodeRow, PodRow, ServiceRow, gateway_row,
    };
    use k8s_openapi::api::core::v1::{ConfigMap, Node, Pod};
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
    use k8s_openapi::serde_json::{Value, from_value, json};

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
    fn a_row_is_marked_when_its_name_could_be_read_as_another_one() {
        for (name, changed) in [
            ("good", false),
            ("a b", false),
            ("grün", false),
            ("good\u{200b}", true),
            ("good\u{3164}", true),
            ("good\u{a0}", true),
            ("good ", true),
            (" good", true),
            ("grü\u{200d}", true),
        ] {
            let row = row_of::<ConfigMapRow>(&config_map("lab", name, &[]));
            assert_eq!(row.name_changed, changed, "{name:?}");
        }
    }

    #[test]
    fn a_cut_title_never_ends_as_if_nothing_were_hidden() {
        let title = |name: &str| row_of::<ConfigMapRow>(&config_map("lab", name, &[])).title();
        let x = |count: usize| "x".repeat(count);
        assert_eq!(
            title(&(x(392) + "\u{200b}")),
            format!(r"lab/{}\u{{200b}}", x(392))
        );
        assert_eq!(
            title(&(x(393) + "\u{200b}")),
            format!(r"lab/{}\u{{200…", x(393))
        );
        assert_eq!(title(&(x(400) + "\u{200b}")), format!("lab/{}…", x(399)));
        assert_eq!(title(&x(400)), format!("lab/{}", x(400)));
        assert_eq!(title("app"), "lab/app");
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

    fn mark<R: KindRow>(object: Value) -> Mark {
        row_of::<R>(&from_value(object).unwrap()).mark
    }

    fn replicas(ready: i32, desired: i32) -> Value {
        json!({"spec": {"replicas": desired, "selector": {}, "template": {}, "serviceName": "x"},
            "status": {"replicas": desired, "readyReplicas": ready}})
    }

    #[test]
    fn a_workload_is_marked_by_how_many_of_its_pods_are_ready() {
        let nodes = |ready: i32, desired: i32| {
            json!({"spec": {"selector": {}, "template": {}},
                "status": {"desiredNumberScheduled": desired, "currentNumberScheduled": desired,
                    "numberMisscheduled": 0, "numberReady": ready}})
        };
        for (ready, desired, want) in [
            (2, 2, Mark::Ok),
            (3, 2, Mark::Ok),
            (1, 2, Mark::Warn),
            (0, 2, Mark::Error),
            (0, 0, Mark::None),
        ] {
            assert_eq!(mark::<DeploymentRow>(replicas(ready, desired)), want);
            assert_eq!(mark::<StatefulSetRow>(replicas(ready, desired)), want);
            assert_eq!(mark::<DaemonSetRow>(nodes(ready, desired)), want);
        }
    }

    #[test]
    fn a_job_and_a_cronjob_are_marked_by_their_state() {
        let job =
            |kind: &str| json!({"status": {"conditions": [{"type": kind, "status": "True"}]}});
        for (kind, want) in [
            ("Complete", Mark::Ok),
            ("Failed", Mark::Error),
            ("Suspended", Mark::Warn),
            ("FailureTarget", Mark::Warn),
        ] {
            assert_eq!(mark::<JobRow>(job(kind)), want, "{kind}");
            let problems = crate::rules::job_findings(&from_value(job(kind)).unwrap());
            assert_eq!(want == Mark::Error, !problems.is_empty(), "{kind}");
        }
        assert_eq!(mark::<JobRow>(json!({})), Mark::Warn, "running");
        let cron = |suspend: bool, status: Value| {
            json!({"spec": {"schedule": "* * * * *", "suspend": suspend, "jobTemplate": {}},
                "status": status})
        };
        let ran = json!({"lastScheduleTime": "2026-12-23T00:00:00Z"});
        assert_eq!(mark::<CronJobRow>(cron(false, ran.clone())), Mark::Ok);
        assert_eq!(mark::<CronJobRow>(cron(false, json!({}))), Mark::None);
        assert_eq!(mark::<CronJobRow>(cron(true, ran)), Mark::Warn);
    }

    #[test]
    fn an_hpa_is_a_warning_exactly_when_problems_lists_it() {
        let hpa = |status: &str, reason: &str| {
            json!({"spec": {"maxReplicas": 3, "scaleTargetRef": {"kind": "Deployment", "name": "web"}},
                "status": {"desiredReplicas": 1, "conditions":
                    [{"type": "ScalingActive", "status": status, "reason": reason}]}})
        };
        for (status, reason, want) in [
            ("True", "ValidMetricFound", Mark::Ok),
            ("False", "FailedGetResourceMetric", Mark::Warn),
            ("False", "ScalingDisabled", Mark::None),
            ("Unknown", "", Mark::None),
        ] {
            assert_eq!(
                mark::<HpaRow>(hpa(status, reason)),
                want,
                "{status} {reason}"
            );
            let problems = crate::rules::hpa_findings(&from_value(hpa(status, reason)).unwrap());
            assert_eq!(
                want == Mark::Warn,
                !problems.is_empty(),
                "{status} {reason}"
            );
        }
    }

    #[test]
    fn an_hpa_that_cannot_reach_its_target_is_a_warning_whatever_scaling_active_says() {
        let hpa = |able: &str, active: &str| {
            json!({"spec": {"maxReplicas": 3, "scaleTargetRef": {"kind": "Deployment", "name": "web"}},
                "status": {"desiredReplicas": 1, "conditions": [
                    {"type": "AbleToScale", "status": able, "reason": "FailedGetScale"},
                    {"type": "ScalingActive", "status": active, "reason": "ScalingDisabled"}]}})
        };
        assert_eq!(mark::<HpaRow>(hpa("True", "True")), Mark::Ok);
        for active in ["True", "False", "Unknown"] {
            let stuck = hpa("False", active);
            assert_eq!(mark::<HpaRow>(stuck.clone()), Mark::Warn, "{active}");
            let problems = crate::rules::hpa_findings(&from_value(stuck).unwrap());
            assert_eq!(problems.len(), 1, "{active}");
        }
    }

    #[test]
    fn a_claim_and_a_volume_are_marked_by_their_phase() {
        let phase = |phase: &str| json!({"status": {"phase": phase}});
        for (name, want) in [
            ("Bound", Mark::Ok),
            ("Pending", Mark::Warn),
            ("Lost", Mark::Error),
            ("", Mark::None),
        ] {
            assert_eq!(mark::<PvcRow>(phase(name)), want, "{name}");
        }
        for (name, want) in [
            ("Bound", Mark::Ok),
            ("Available", Mark::None),
            ("Released", Mark::Warn),
            ("Failed", Mark::Error),
        ] {
            assert_eq!(mark::<PvRow>(phase(name)), want, "{name}");
        }
    }

    #[test]
    fn the_network_kinds_and_events_have_their_marks() {
        let address = json!({"status": {"loadBalancer": {"ingress": [{"ip": "10.0.0.5"}]}}});
        assert_eq!(mark::<IngressRow>(address), Mark::Ok);
        assert_eq!(mark::<IngressRow>(json!({})), Mark::Warn);
        assert_eq!(mark::<ServiceRow>(json!({})), Mark::None);
        assert_eq!(mark::<IngressClassRow>(json!({})), Mark::None);
        assert_eq!(mark::<NetworkPolicyRow>(json!({})), Mark::None);
        let class = json!({"provisioner": "x"});
        assert_eq!(mark::<StorageClassRow>(class), Mark::None);
        let event = |kind: &str| json!({"metadata": {}, "involvedObject": {}, "type": kind});
        assert_eq!(mark::<EventListRow>(event("Warning")), Mark::Warn);
        assert_eq!(mark::<EventListRow>(event("Normal")), Mark::None);
    }

    #[test]
    fn an_object_being_deleted_is_a_warning_whatever_its_state() {
        let deleted = |mut object: Value| {
            object["metadata"] = json!({"deletionTimestamp": "2026-12-23T00:00:00Z"});
            object
        };
        assert_eq!(mark::<DeploymentRow>(deleted(replicas(2, 2))), Mark::Warn);
        assert_eq!(mark::<DeploymentRow>(deleted(replicas(0, 2))), Mark::Warn);
        assert_eq!(mark::<ServiceRow>(deleted(json!({}))), Mark::Warn);
        let bound = json!({"status": {"phase": "Bound"}});
        assert_eq!(mark::<PvRow>(deleted(bound)), Mark::Warn);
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

    // The cells that hold free text; a name, a namespace and what `P` compares stay without a mark.
    fn cells_of(n: usize) -> Vec<(&'static str, String)> {
        let long = "a".repeat(n);
        let service = row_of::<ServiceRow>(
            &from_value(
                json!({"metadata": {"name": "s"}, "spec": {"clusterIP": long,
                "externalIPs": [long],
                "ports": vec![json!({"port": 80, "protocol": "a".repeat(n / 10)}); 10]}}),
            )
            .unwrap(),
        );
        let cron = row_of::<CronJobRow>(
            &from_value(
                json!({"metadata": {"name": "c"}, "spec": {"schedule": "@daily",
                "timeZone": long, "jobTemplate": {}}}),
            )
            .unwrap(),
        );
        let hpa = row_of::<HpaRow>(
            &from_value(json!({"metadata": {"name": "h"}, "spec": {"maxReplicas": 2,
                "scaleTargetRef": {"kind": "Deployment", "name": long}}}))
            .unwrap(),
        );
        let event = row_of::<EventListRow>(
            &from_value(json!({"metadata": {"name": "e"}, "type": long,
                "involvedObject": {"kind": "Pod", "name": long}}))
            .unwrap(),
        );
        let class = gateway_row(
            GatewayKind::Class,
            &from_value(json!({"metadata": {"name": "g"}, "status": {"conditions": [
                {"type": "Accepted", "status": long}]}}))
            .unwrap(),
        );
        let node = NodeRow::from(
            &from_value::<Node>(json!({"metadata": {"name": "n"}, "status": {
                "addresses": [{"type": "InternalIP", "address": long},
                    {"type": "ExternalIP", "address": long}],
                "nodeInfo": {"kubeletVersion": long, "osImage": long, "kernelVersion": long,
                    "containerRuntimeVersion": long, "architecture": "", "bootID": "",
                    "kubeProxyVersion": "", "machineID": "", "operatingSystem": "",
                    "systemUUID": ""}}}))
            .unwrap(),
        );
        let pod = PodRow::from(
            &from_value::<Pod>(json!({"metadata": {"name": "p"},
                "spec": {"containers": [{"name": "c"}]},
                "status": {"reason": long, "podIP": long, "containerStatuses": [{"name": "c",
                    "image": "", "imageID": "", "ready": false, "restartCount": 1,
                    "lastState": {"terminated": {"exitCode": 1, "reason": long}}}]}}))
            .unwrap(),
        );
        vec![
            ("CLUSTER-IP", service.cells[1].clone()),
            ("EXTERNAL-IP", service.cells[2].clone()),
            ("PORT(S)", service.cells[3].clone()),
            ("TIMEZONE", cron.cells[1].clone()),
            ("REFERENCE", hpa.cells[0].clone()),
            ("TYPE", event.cells[1].clone()),
            ("OBJECT", event.cells[3].clone()),
            ("ACCEPTED", class.cells[1].clone()),
            ("INTERNAL-IP", node.internal_ip),
            ("node EXTERNAL-IP", node.external_ip),
            ("VERSION", node.version),
            ("OS-IMAGE", node.os_image),
            ("KERNEL-VERSION", node.kernel),
            ("CONTAINER-RUNTIME", node.runtime),
            ("STATUS", pod.status),
            ("IP", pod.ip),
            ("last run", pod.containers[0].last_run.clone().unwrap()),
        ]
    }

    #[test]
    fn a_cut_cell_ends_in_a_mark() {
        let is_marked = |text: &str| text.ends_with('…') && text.chars().count() == 400;
        let unmarked: Vec<_> = cells_of(450)
            .into_iter()
            .filter(|(_, text)| !is_marked(text))
            .map(|(what, text)| (what, text.chars().count()))
            .collect();
        assert!(unmarked.is_empty(), "cut without a mark: {unmarked:?}");
        for (what, text) in cells_of(300) {
            assert!(!text.contains('…'), "{what}: {text}");
        }
        assert_eq!(cells_of(400)[3].1, "a".repeat(400));
    }

    // Each metric is cut on its own, so a long name does not take the next one away.
    #[test]
    fn a_cut_metric_name_in_the_targets_has_a_mark() {
        let metric = |name: &str| {
            json!({"type": "Resource", "resource": {"name": name,
                "target": {"type": "Utilization", "averageUtilization": 50}}})
        };
        let hpa = from_value(json!({"metadata": {"name": "h"}, "spec": {"maxReplicas": 2,
            "scaleTargetRef": {"kind": "Deployment", "name": "web"},
            "metrics": [metric(&"a".repeat(450)), metric("cpu")]}}))
        .unwrap();
        let want = format!("{}…: <unknown>/50%, cpu: <unknown>/50%", "a".repeat(399));
        assert_eq!(row_of::<HpaRow>(&hpa).cells[1], want);
    }
}
