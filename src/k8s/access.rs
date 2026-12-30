use k8s_openapi::api::core::v1::ServiceAccount;
use k8s_openapi::api::rbac::v1::{ClusterRole, ClusterRoleBinding, Role, RoleBinding, RoleRef};
use k8s_openapi::jiff::Timestamp;

use super::cut_text;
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

fn made(id: &Identity) -> String {
    id.created.map_or_else(String::new, |t| t.to_string())
}

fn role_text(role: &RoleRef) -> String {
    cut_text(&format!("{}/{}", role.kind, role.name))
}

// --- START FEATURE: role-row ---
#[derive(Debug, PartialEq)]
pub struct RoleRow {
    id: Identity,
}

impl KindRow for RoleRow {
    type Obj = Role;
    // kubectl prints no `AGE` for a Role, but when it was made.
    const COLUMNS: &'static [&'static str] = &["NAMESPACE", "NAME", "CREATED AT"];

    fn from_obj(obj: &Role) -> Self {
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
        vec![made(&self.id)]
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::role(obj.rules.as_deref().unwrap_or_default())
    }
}
// --- END FEATURE: role-row ---

// --- START FEATURE: role-binding-row ---
#[derive(Debug, PartialEq)]
pub struct RoleBindingRow {
    id: Identity,
    pub role: String,
}

impl KindRow for RoleBindingRow {
    type Obj = RoleBinding;
    const COLUMNS: &'static [&'static str] = &["NAMESPACE", "NAME", "ROLE", "AGE"];

    fn from_obj(obj: &RoleBinding) -> Self {
        Self {
            id: identity(&obj.metadata),
            role: role_text(&obj.role_ref),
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
        vec![self.role.clone()]
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        let subjects = obj.subjects.as_deref().unwrap_or_default();
        summary::role_binding(subjects, &obj.role_ref, "in this namespace only")
    }
}
// --- END FEATURE: role-binding-row ---

// --- START FEATURE: cluster-role-row ---
#[derive(Debug, PartialEq)]
pub struct ClusterRoleRow {
    id: Identity,
}

impl KindRow for ClusterRoleRow {
    type Obj = ClusterRole;
    const COLUMNS: &'static [&'static str] = &["NAME", "CREATED AT"];

    fn from_obj(obj: &ClusterRole) -> Self {
        Self {
            id: identity(&obj.metadata),
        }
    }
    fn name(&self) -> &str {
        &self.id.name
    }
    fn namespace(&self) -> Option<&str> {
        None
    }
    fn created(&self) -> Option<Timestamp> {
        self.id.created
    }
    fn cells(&self) -> Vec<String> {
        vec![made(&self.id)]
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::role(obj.rules.as_deref().unwrap_or_default())
    }
}
// --- END FEATURE: cluster-role-row ---

// --- START FEATURE: cluster-role-binding-row ---
#[derive(Debug, PartialEq)]
pub struct ClusterRoleBindingRow {
    id: Identity,
    pub role: String,
}

impl KindRow for ClusterRoleBindingRow {
    type Obj = ClusterRoleBinding;
    const COLUMNS: &'static [&'static str] = &["NAME", "ROLE", "AGE"];

    fn from_obj(obj: &ClusterRoleBinding) -> Self {
        Self {
            id: identity(&obj.metadata),
            role: role_text(&obj.role_ref),
        }
    }
    fn name(&self) -> &str {
        &self.id.name
    }
    fn namespace(&self) -> Option<&str> {
        None
    }
    fn created(&self) -> Option<Timestamp> {
        self.id.created
    }
    fn cells(&self) -> Vec<String> {
        vec![self.role.clone()]
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        let subjects = obj.subjects.as_deref().unwrap_or_default();
        summary::role_binding(subjects, &obj.role_ref, "in the whole cluster")
    }
}
// --- END FEATURE: cluster-role-binding-row ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::kinds::{Mark, row_of};
    use k8s_openapi::serde_json::{from_str, from_value, json};

    #[test]
    fn a_role_shows_when_it_was_made_as_kubectl_prints_it() {
        let role: Role = from_str(include_str!(
            "../../tests/fixtures/rbac/role-pod-reader.json"
        ))
        .unwrap();
        let row = row_of::<RoleRow>(&role);
        assert_eq!(
            (row.namespace.as_deref(), row.name.as_str()),
            (Some("lab"), "pod-reader")
        );
        assert_eq!(row.cells, ["2026-12-20T09:37:49Z"]);
        assert_eq!(row.mark, Mark::None);
        assert_eq!(RoleRow::COLUMNS, ["NAMESPACE", "NAME", "CREATED AT"]);
        assert_eq!(row_of::<RoleRow>(&Role::default()).cells, [""]);
    }

    #[test]
    fn a_role_binding_shows_the_role_it_gives() {
        let text = include_str!("../../tests/fixtures/rbac/rolebinding-pod-reader.json");
        let mut binding: RoleBinding = from_str(text).unwrap();
        let row = row_of::<RoleBindingRow>(&binding);
        assert_eq!(
            (row.namespace.as_deref(), row.name.as_str()),
            (Some("lab"), "pod-reader")
        );
        assert_eq!(row.cells, ["Role/pod-reader"]);
        assert_eq!(row.created, "2026-12-20T09:37:49Z".parse().ok());
        assert_eq!(row.mark, Mark::None);
        assert_eq!(
            RoleBindingRow::COLUMNS,
            ["NAMESPACE", "NAME", "ROLE", "AGE"]
        );
        binding.role_ref.kind = "ClusterRole".into();
        assert_eq!(
            RoleBindingRow::from_obj(&binding).role,
            "ClusterRole/pod-reader"
        );
    }

    #[test]
    fn a_cut_role_in_the_table_ends_in_a_mark() {
        let role = |name: String| {
            let of = json!({"roleRef": {"kind": "Role", "name": name}});
            row_of::<RoleBindingRow>(&from_value(of).unwrap()).cells[0].clone()
        };
        assert_eq!(role("r".repeat(395)), format!("Role/{}", "r".repeat(395)));
        assert_eq!(role("r".repeat(396)), format!("Role/{}…", "r".repeat(394)));
    }

    #[test]
    fn a_cluster_role_and_its_binding_have_no_namespace() {
        let meta = json!({"name": "limited", "creationTimestamp": "2026-12-20T09:37:49Z"});
        let role: ClusterRole = from_value(json!({"metadata": meta})).unwrap();
        let row = row_of::<ClusterRoleRow>(&role);
        assert_eq!((row.namespace.as_deref(), &*row.name), (None, "limited"));
        assert_eq!(row.cells, ["2026-12-20T09:37:49Z"]);
        assert_eq!(row.mark, Mark::None);
        assert_eq!(ClusterRoleRow::COLUMNS, ["NAME", "CREATED AT"]);

        let binding: ClusterRoleBinding = from_value(json!({"metadata": meta,
            "roleRef": {"kind": "ClusterRole", "name": "limited"}}))
        .unwrap();
        let row = row_of::<ClusterRoleBindingRow>(&binding);
        assert_eq!((row.namespace.as_deref(), &*row.name), (None, "limited"));
        assert_eq!(row.cells, ["ClusterRole/limited"]);
        assert_eq!(row.created, "2026-12-20T09:37:49Z".parse().ok());
        assert_eq!(row.mark, Mark::None);
        assert_eq!(ClusterRoleBindingRow::COLUMNS, ["NAME", "ROLE", "AGE"]);
    }

    #[test]
    fn hostile_role_and_binding_text_reaches_the_row_stripped_and_cut() {
        let bad = format!("x\x1b[2J{}", "n".repeat(10_000));
        let meta = json!({"name": bad, "namespace": bad});
        let role = json!({"metadata": meta, "rules": [{"apiGroups": [bad], "resources": [bad],
            "resourceNames": [bad], "verbs": [bad]}]});
        let subject = |kind: &str| json!({"kind": kind, "name": bad, "namespace": bad});
        let binding = json!({"metadata": meta, "roleRef": {"kind": bad, "name": bad},
            "subjects": [subject(&bad), subject("User"), subject("Group"),
                subject("ServiceAccount")]});
        let urls = json!({"metadata": meta, "rules": [
            {"nonResourceURLs": [bad, "/x"], "verbs": [bad]}]});
        for row in [
            row_of::<ClusterRoleRow>(&from_value(urls).unwrap()),
            row_of::<ClusterRoleBindingRow>(&from_value(binding.clone()).unwrap()),
            row_of::<RoleRow>(&from_value(role).unwrap()),
            row_of::<RoleBindingRow>(&from_value(binding).unwrap()),
        ] {
            // `{:?}` doubles the backslash of a name that is written out; a raw escape has one.
            let all = format!("{row:?}").replace(r"\\u{1b}", "");
            assert!(
                !all.contains("\\u{1b}") && all.len() < 5000,
                "{}",
                all.len()
            );
        }
    }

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
        // The name says `\u{1b}` in letters, which `Debug` prints with two backslashes; a real escape
        // has one.
        let raw = summary.replace(r"\\u{1b}", "");
        assert!(!raw.contains(r"\u{1b}") && summary.len() < 3000);
    }
}
