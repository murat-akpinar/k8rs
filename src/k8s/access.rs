use k8s_openapi::api::core::v1::ServiceAccount;
use k8s_openapi::jiff::Timestamp;

use super::kinds::KindRow;
use super::summary::{self, Summary};
use super::workloads::{Identity, identity};

// --- START FEATURE: service-account-row ---
#[derive(Debug, PartialEq)]
pub struct ServiceAccountRow {
    id: Identity,
}

impl KindRow for ServiceAccountRow {
    type Obj = ServiceAccount;
    const COLUMNS: &'static [&'static str] = &["NAMESPACE", "NAME", "AGE"];

    fn from_obj(obj: &ServiceAccount) -> Self {
        Self {
            id: identity(&obj.metadata),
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
        Vec::new()
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::service_account(obj)
    }
}
// --- END FEATURE: service-account-row ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::kinds::{Mark, row_of};
    use k8s_openapi::serde_json::{from_value, json};

    #[test]
    fn a_service_account_is_its_namespace_name_and_age_with_nothing_to_judge() {
        let account: ServiceAccount = from_value(json!({
            "metadata": {"name": "limited", "namespace": "lab",
                "creationTimestamp": "2026-12-20T09:37:49Z"},
            "secrets": [{"name": "limited-token"}]
        }))
        .unwrap();
        let row = row_of::<ServiceAccountRow>(&account);
        assert_eq!(
            (row.namespace.as_deref(), row.name.as_str()),
            (Some("lab"), "limited")
        );
        assert_eq!(row.created, "2026-12-20T09:37:49Z".parse().ok());
        assert!(row.cells.is_empty());
        assert_eq!(row.mark, Mark::None);
        assert_eq!(ServiceAccountRow::COLUMNS, ["NAMESPACE", "NAME", "AGE"]);
    }

    #[test]
    fn hostile_service_account_text_reaches_the_row_stripped_and_cut() {
        let bad = format!("x\x1b[2J{}", "n".repeat(10_000));
        let account: ServiceAccount = from_value(json!({
            "metadata": {"name": bad, "namespace": bad},
            "imagePullSecrets": [{"name": bad}, {"name": bad}]
        }))
        .unwrap();
        let row = row_of::<ServiceAccountRow>(&account);
        for text in [&row.name, row.namespace.as_ref().unwrap()] {
            assert!(!text.contains('\x1b') && text.chars().count() < 1000);
        }
        let summary = format!("{:?}", row.summary);
        assert!(!summary.contains("\\u{1b}") && summary.len() < 3000);
    }
}
