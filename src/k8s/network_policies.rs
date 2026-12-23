use k8s_openapi::api::networking::v1::NetworkPolicy;
use k8s_openapi::jiff::Timestamp;

use super::kinds::KindRow;
use super::summary::{self, Summary};
use super::workloads::{Identity, identity};
use crate::describe::selector_text;

// --- START FEATURE: network-policy-row ---
#[derive(Debug, PartialEq)]
pub struct NetworkPolicyRow {
    id: Identity,
    pub pod_selector: String,
}

impl KindRow for NetworkPolicyRow {
    type Obj = NetworkPolicy;
    const COLUMNS: &'static [&'static str] = &["NAMESPACE", "NAME", "POD-SELECTOR", "AGE"];

    fn from_obj(obj: &NetworkPolicy) -> Self {
        let selector = obj.spec.as_ref().and_then(|s| s.pod_selector.clone());
        Self {
            id: identity(&obj.metadata),
            pod_selector: selector_text(&selector.unwrap_or_default()),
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
        vec![self.pod_selector.clone()]
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::network_policy(obj)
    }
}
// --- END FEATURE: network-policy-row ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::kinds::row_of;
    use k8s_openapi::serde_json::{self, from_value, json};

    #[test]
    fn the_captured_policy_equals_the_kubectl_line() {
        let base = format!(
            "{}/tests/fixtures/networkpolicies/web-allow-all",
            env!("CARGO_MANIFEST_DIR")
        );
        let read = |ext: &str| std::fs::read_to_string(format!("{base}.{ext}")).unwrap();
        let row = row_of::<NetworkPolicyRow>(&serde_json::from_str(&read("json")).unwrap());
        let line = read("txt");
        let words: Vec<_> = line.split_whitespace().collect();
        assert_eq!([&row.name, &row.cells[0]], words[..words.len() - 1]);
        assert_eq!(row.namespace.as_deref(), Some("lab"));
    }

    #[test]
    fn an_empty_or_missing_selector_reads_none_as_kubectl_prints_it() {
        let empty: NetworkPolicy = from_value(json!({"spec": {"podSelector": {}}})).unwrap();
        for policy in [empty, NetworkPolicy::default()] {
            assert_eq!(row_of::<NetworkPolicyRow>(&policy).cells, ["<none>"]);
        }
    }

    #[test]
    fn hostile_policy_text_reaches_the_row_stripped_and_cut() {
        let bad = format!("x\x1b[2J{}", "n".repeat(10_000));
        let policy: NetworkPolicy = from_value(json!({
            "metadata": {"name": bad, "namespace": bad},
            "spec": {"podSelector": {"matchLabels": {"app": bad}}}
        }))
        .unwrap();
        let row = row_of::<NetworkPolicyRow>(&policy);
        for text in [&row.name, row.namespace.as_ref().unwrap(), &row.cells[0]] {
            assert!(!text.contains('\x1b') && text.chars().count() < 1000);
        }
    }
}
