use k8s_openapi::api::apps::v1::{Deployment, StatefulSet};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::jiff::Timestamp;

use super::kinds::KindRow;
use super::strip_control;

#[derive(Debug, PartialEq)]
struct Identity {
    namespace: String,
    name: String,
    created: Option<Timestamp>,
}

fn identity(meta: &ObjectMeta) -> Identity {
    let text = |s: &Option<String>| strip_control(s.as_deref().unwrap_or_default());
    Identity {
        namespace: text(&meta.namespace),
        name: text(&meta.name),
        created: meta.creation_timestamp.as_ref().map(|t| t.0),
    }
}

// kubectl prints `readyReplicas/spec.replicas`; an unset spec means one replica.
fn ready_of_desired(ready: Option<i32>, desired: Option<i32>) -> String {
    format!("{}/{}", ready.unwrap_or(0), desired.unwrap_or(1))
}

// --- START FEATURE: deployment-row ---
#[derive(Debug, PartialEq)]
pub struct DeploymentRow {
    id: Identity,
    pub ready: String,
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
            self.ready.clone(),
            self.up_to_date.to_string(),
            self.available.to_string(),
        ]
    }
}
// --- END FEATURE: deployment-row ---

// --- START FEATURE: statefulset-row ---
#[derive(Debug, PartialEq)]
pub struct StatefulSetRow {
    id: Identity,
    pub ready: String,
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
        vec![self.ready.clone()]
    }
}
// --- END FEATURE: statefulset-row ---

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
