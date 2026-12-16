use super::*;
use k8s_openapi::serde_json::{from_value, json};

// The line cap of `cut_line` (4096 bytes) plus its one-char `…` marker.
const LINE_CAP: usize = 4096 + '…'.len_utf8();
const SECRET: &str = "dummy-value-k8rs";

fn pod() -> Pod {
    from_value(json!({
        "metadata": {
            "name": "web", "namespace": "lab",
            "annotations": {LAST_APPLIED: format!("{{\"env\":\"{SECRET}\"}}"), "team": "core"},
            "managedFields": [{"manager": "kubectl", "operation": "Apply"}]
        },
        "spec": {"containers": [{"name": "c", "image": "busybox", "env": [
            {"name": "A", "value": SECRET},
            {"name": "B", "valueFrom": {"fieldRef": {"fieldPath": "status.podIP"}}}
        ]}]}
    }))
    .unwrap()
}

fn text(doc: &YamlDoc) -> String {
    doc.lines.join("\n")
}

#[test]
fn hidden_yaml_has_no_value_no_annotation_and_no_managed_fields() {
    let doc = yaml_doc::<Pod, false>(&pod());
    let all = text(&doc);
    assert!(!all.contains(SECRET), "{all}");
    assert!(
        !all.contains(LAST_APPLIED) && !all.contains("managedFields"),
        "{all}"
    );
    assert!(
        all.contains(HIDDEN) && all.contains("fieldPath: status.podIP"),
        "{all}"
    );
    assert!(all.contains("team: core") && doc.hidden);
}

#[test]
fn revealed_yaml_has_the_value_but_still_no_managed_fields() {
    let all = text(&yaml_doc::<Pod, true>(&pod()));
    assert!(all.contains(SECRET) && all.contains(LAST_APPLIED), "{all}");
    assert!(!all.contains("managedFields"), "{all}");
}

#[test]
fn a_node_has_nothing_to_reveal() {
    let node: Node = from_value(json!({"metadata": {"name": "worker-1"}})).unwrap();
    let doc = yaml_doc::<Node, false>(&node);
    assert!(!doc.hidden);
    assert!(text(&doc).contains("name: worker-1"), "{}", text(&doc));
}

#[test]
fn an_object_with_only_the_last_applied_annotation_gets_no_empty_annotations() {
    let mut p = pod();
    p.metadata.annotations = Some([(LAST_APPLIED.to_owned(), "x".to_owned())].into());
    assert!(!text(&yaml_doc::<Pod, false>(&p)).contains("annotations"));
}

#[test]
fn a_long_line_is_cut_and_control_characters_are_gone() {
    let mut p = pod();
    p.metadata.labels =
        Some([("k".to_owned(), format!("{}\u{1b}[31m", "x".repeat(10_000)))].into());
    let doc = yaml_doc::<Pod, false>(&p);
    assert!(
        doc.lines
            .iter()
            .all(|l| l.len() <= LINE_CAP && !l.contains('\u{1b}'))
    );
}
