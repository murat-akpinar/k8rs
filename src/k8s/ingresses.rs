use std::collections::BTreeSet;

use k8s_openapi::api::networking::v1::{
    Ingress, IngressClass, IngressClassParametersReference, IngressRule,
};
use k8s_openapi::jiff::Timestamp;

use super::cut_text;
use super::kinds::{KindRow, Mark};
use super::services::NONE;
use super::storage::{DEFAULT_MARK, annotation, text, text_or};
use super::summary::{self, Summary};
use super::workloads::{Identity, identity};

const DEFAULT_CLASS: &str = "ingressclass.kubernetes.io/is-default-class";
const HOSTS_SHOWN: usize = 3;

// kubectl's count: the rules past the third, whether or not they name a host.
fn hosts(rules: &[IngressRule]) -> String {
    let named: Vec<(usize, &str)> = rules
        .iter()
        .enumerate()
        .filter_map(|(i, r)| Some((i, r.host.as_deref()?)))
        .filter(|(_, host)| !host.is_empty())
        .take(HOSTS_SHOWN)
        .collect();
    let Some(&(last, _)) = named.last() else {
        return "*".into();
    };
    let list: Vec<&str> = named.iter().map(|(_, host)| *host).collect();
    let list = list.join(",");
    if named.len() == HOSTS_SHOWN && last + 1 < rules.len() {
        format!("{list} + {} more...", rules.len() - HOSTS_SHOWN)
    } else {
        list
    }
}

fn address(obj: &Ingress) -> String {
    let balancer = obj.status.as_ref().and_then(|s| s.load_balancer.as_ref());
    let points = balancer.and_then(|lb| lb.ingress.as_ref());
    let filled = |s: &Option<String>| s.clone().filter(|s| !s.is_empty());
    let all: BTreeSet<String> = points
        .into_iter()
        .flatten()
        .filter_map(|p| filled(&p.ip).or_else(|| filled(&p.hostname)))
        .collect();
    let all: Vec<String> = all.into_iter().collect();
    all.join(",")
}

// --- START FEATURE: ingress-row ---
#[derive(Debug, PartialEq)]
pub struct IngressRow {
    id: Identity,
    pub class: String,
    pub hosts: String,
    pub address: String,
    pub ports: &'static str,
}

impl KindRow for IngressRow {
    type Obj = Ingress;
    const COLUMNS: &'static [&'static str] = &[
        "NAMESPACE",
        "NAME",
        "CLASS",
        "HOSTS",
        "ADDRESS",
        "PORTS",
        "AGE",
    ];

    fn from_obj(obj: &Ingress) -> Self {
        let spec = obj.spec.as_ref();
        let rules = spec.and_then(|s| s.rules.as_deref()).unwrap_or_default();
        let tls = spec.and_then(|s| s.tls.as_deref()).unwrap_or_default();
        Self {
            id: identity(&obj.metadata),
            class: text_or(spec.and_then(|s| s.ingress_class_name.as_ref()), NONE),
            hosts: cut_text(&hosts(rules)),
            address: cut_text(&address(obj)),
            ports: if tls.is_empty() { "80" } else { "80, 443" },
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
            self.class.clone(),
            self.hosts.clone(),
            self.address.clone(),
            self.ports.to_owned(),
        ]
    }
    fn mark(&self) -> Mark {
        if self.address.is_empty() {
            Mark::Warn
        } else {
            Mark::Ok
        }
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::ingress(obj, self)
    }
}
// --- END FEATURE: ingress-row ---

fn parameters(p: &IngressClassParametersReference) -> String {
    let group = p.api_group.as_ref().map(|g| format!(".{g}"));
    cut_text(&format!(
        "{}{}/{}",
        p.kind,
        group.unwrap_or_default(),
        p.name
    ))
}

// --- START FEATURE: ingress-class-row ---
#[derive(Debug, PartialEq)]
pub struct IngressClassRow {
    id: Identity,
    pub default: bool,
    pub controller: String,
    pub parameters: String,
}

impl KindRow for IngressClassRow {
    type Obj = IngressClass;
    const COLUMNS: &'static [&'static str] = &["NAME", "CONTROLLER", "PARAMETERS", "AGE"];

    fn from_obj(obj: &IngressClass) -> Self {
        let spec = obj.spec.as_ref();
        let reference = spec.and_then(|s| s.parameters.as_ref());
        Self {
            id: identity(&obj.metadata),
            default: annotation(&obj.metadata, DEFAULT_CLASS).is_some_and(|v| v == "true"),
            controller: text(spec.and_then(|s| s.controller.as_ref())),
            parameters: reference.map_or_else(|| NONE.into(), parameters),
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
        vec![self.controller.clone(), self.parameters.clone()]
    }
    fn suffix(&self) -> &'static str {
        if self.default { DEFAULT_MARK } else { "" }
    }
    fn summary(&self, _: &Self::Obj) -> Summary {
        summary::ingress_class(self)
    }
}
// --- END FEATURE: ingress-class-row ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::kinds::row_of;
    use k8s_openapi::serde_json::{self, Value, from_value, json};

    fn cells(spec: Value, status: Value) -> Vec<String> {
        let obj: Ingress =
            from_value(json!({"metadata": {"name": "i"}, "spec": spec, "status": status})).unwrap();
        row_of::<IngressRow>(&obj).cells
    }

    fn hosts_of(names: &[&str]) -> String {
        let rules: Vec<Value> = names.iter().map(|h| json!({"host": h})).collect();
        cells(json!({"rules": rules}), json!({})).remove(1)
    }

    #[test]
    fn the_captured_ingress_equals_the_kubectl_line() {
        let base = format!(
            "{}/tests/fixtures/ingresses/dead-end",
            env!("CARGO_MANIFEST_DIR")
        );
        let read = |ext: &str| std::fs::read_to_string(format!("{base}.{ext}")).unwrap();
        let row = row_of::<IngressRow>(&serde_json::from_str(&read("json")).unwrap());
        let line = read("txt");
        let words: Vec<_> = line.split_whitespace().collect();
        assert_eq!(row.cells, [NONE, "*", "", "80"]);
        let drawn = format!("{} {}", row.name, row.cells.join(" "));
        let drawn: Vec<_> = drawn.split_whitespace().collect();
        assert_eq!(drawn, words[..words.len() - 1]);
        assert_eq!(row.namespace.as_deref(), Some("lab"));
    }

    #[test]
    fn hosts_are_cut_after_three_and_counted_by_rule_as_kubectl_does() {
        assert_eq!(hosts_of(&[]), "*");
        assert_eq!(hosts_of(&["", "a"]), "a");
        assert_eq!(hosts_of(&["a", "b", "c"]), "a,b,c");
        assert_eq!(hosts_of(&["a", "b", "c", "d", "e"]), "a,b,c + 2 more...");
        assert_eq!(hosts_of(&["a", "", "b", "c"]), "a,b,c");
        assert_eq!(hosts_of(&["a", "", "b", "c", ""]), "a,b,c + 2 more...");
    }

    #[test]
    fn a_tls_ingress_opens_443_and_its_addresses_come_sorted_once_and_whole() {
        let long = "a-very-long-name.elb.eu-west-1.amazonaws.example";
        let row = cells(
            json!({"ingressClassName": "nginx", "tls": [{"secretName": "s"}]}),
            json!({"loadBalancer": {"ingress": [
                {"hostname": long}, {"ip": "10.0.0.2"}, {"ip": "", "hostname": "z"},
                {"ip": "10.0.0.2", "hostname": "ignored"}, {}]}}),
        );
        let address = format!("10.0.0.2,{long},z");
        assert_eq!(row, ["nginx", "*", address.as_str(), "80, 443"]);
    }

    #[test]
    fn a_class_names_its_parameters_and_only_true_marks_the_default() {
        let class = |default: &str, spec: Value| {
            let obj: IngressClass = from_value(json!({
                "metadata": {"name": "c", "annotations": {DEFAULT_CLASS: default}}, "spec": spec
            }))
            .unwrap();
            row_of::<IngressClassRow>(&obj)
        };
        let full = class(
            "true",
            json!({"controller": "example.com/c",
                "parameters": {"apiGroup": "k8s.example.com", "kind": "Params", "name": "p"}}),
        );
        assert_eq!(full.cells, ["example.com/c", "Params.k8s.example.com/p"]);
        assert_eq!((full.suffix, full.namespace), (DEFAULT_MARK, None));
        let core = class(
            "false",
            json!({"parameters": {"kind": "ConfigMap", "name": "p"}}),
        );
        assert_eq!((core.cells[1].as_str(), core.suffix), ("ConfigMap/p", ""));
        assert_eq!(
            row_of::<IngressClassRow>(&IngressClass::default()).cells,
            ["", NONE]
        );
    }

    #[test]
    fn hostile_ingress_text_reaches_the_rows_stripped_and_cut() {
        let bad = format!("x\x1b[2J{}", "n".repeat(10_000));
        let ingress: Ingress = from_value(json!({
            "metadata": {"name": bad, "namespace": bad},
            "spec": {"ingressClassName": bad, "rules": [{"host": bad}]},
            "status": {"loadBalancer": {"ingress": [{"hostname": bad}]}}
        }))
        .unwrap();
        let class: IngressClass = from_value(json!({
            "metadata": {"name": bad},
            "spec": {"controller": bad, "parameters": {"apiGroup": bad, "kind": bad, "name": bad}}
        }))
        .unwrap();
        let rows = [
            row_of::<IngressRow>(&ingress),
            row_of::<IngressClassRow>(&class),
        ];
        for text in rows.iter().flat_map(|r| r.cells.iter().chain([&r.name])) {
            assert!(!text.contains('\x1b') && text.chars().count() < 1000);
        }
    }
}
