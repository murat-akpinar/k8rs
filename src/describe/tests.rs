use super::*;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use k8s_openapi::serde_json::{self, from_value, json};

fn fixture(name: &str) -> Pod {
    let path = format!(
        "{}/tests/fixtures/pods/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn now() -> Timestamp {
    "2026-12-14T20:00:00Z".parse().unwrap()
}

fn event(reason: &str, last: &str, count: i32) -> Event {
    from_value(json!({
        "metadata": {"name": reason}, "type": "Warning", "reason": reason, "count": count,
        "lastTimestamp": last, "source": {"component": "kubelet"},
        "message": "first\nsecond"
    }))
    .unwrap()
}

fn rows<'a>(d: &'a Describe, title: &str) -> &'a [Row] {
    &d.sections.iter().find(|(t, _)| t == title).unwrap().1
}

fn value<'a>(rows: &'a [Row], key: &str) -> &'a str {
    &rows.iter().find(|(k, _)| k == key).unwrap().1
}

#[test]
fn a_crash_looping_pod_says_what_happened_and_why() {
    let d = describe_pod(&fixture("crash"), &[], now());
    assert_eq!(d.title, "Pod · lab/crash");
    let top = rows(&d, "");
    assert_eq!(value(top, "Name"), "crash");
    assert_eq!(value(top, "Namespace"), "lab");
    assert!(value(top, "Node").starts_with("k8rs-control-plane   pod IP "));
    assert!(value(top, "Created").ends_with("(33m ago)"), "{top:?}");
    assert!(value(top, "Status").ends_with("QoS BestEffort"));
    assert!(top.iter().all(|(k, _)| k != "Annotation"));
    assert!(rows(&d, "What it means")[0].1.contains("exit code 1"));
    let containers = rows(&d, "Containers");
    assert!(
        containers[0]
            .1
            .starts_with("  c   busybox:1.36.1   requests none   limits none")
    );
    assert!(value(containers, "    state").starts_with("× "));
    assert!(value(containers, "    last run").contains("exit code 1"));
    assert!(value(containers, "    restarts").contains("ready no"));
    let conditions = rows(&d, "Conditions");
    assert!(conditions.iter().any(|(_, v)| v.contains("× Ready")));
}

#[test]
fn a_healthy_pod_has_no_what_it_means_section() {
    let d = describe_pod(&fixture("web"), &[], now());
    assert!(d.sections.iter().all(|(t, _)| t != "What it means"));
    let containers = rows(&d, "Containers");
    assert_eq!(value(containers, "    state"), "● running");
    assert!(value(containers, "    restarts").ends_with("ready yes"));
    let conditions = rows(&d, "Conditions");
    assert_eq!(conditions.len(), 1);
    assert!(conditions[0].1.contains("✓ Ready"));
}

#[test]
fn events_are_oldest_first_with_their_count_and_first_line_only() {
    let events = [
        event("BackOff", "2026-12-14T19:59:00Z", 19),
        event("Pulled", "2026-12-14T19:30:00Z", 1),
    ];
    let rows = event_rows(&events, now());
    assert_eq!(rows[0].reason, "Pulled");
    assert_eq!(rows[0].age, "30m");
    assert_eq!(rows[1].age, "60s (x19)");
    assert_eq!(rows[1].from, "kubelet");
    assert_eq!(rows[1].message, "first");
    assert_eq!(rows[1].kind, "Warning");
}

#[test]
fn control_characters_never_reach_a_row() {
    let mut pod = fixture("web");
    pod.metadata.name = Some("we\u{1b}[2Jb".into());
    pod.metadata.labels = Some([("a\u{7}".to_owned(), "b".to_owned())].into());
    let d = describe_pod(&pod, &[], now());
    let all = format!("{d:?}");
    assert!(!all.contains('\u{1b}') && !all.contains('\u{7}'));
}

#[test]
fn mask_env_blanks_values_and_keeps_names_and_references() {
    let mut spec: PodSpec = from_value(json!({
        "containers": [{"name": "c", "env": [
            {"name": "A", "value": "secret-a"},
            {"name": "B", "valueFrom": {"secretKeyRef": {"name": "s", "key": "k"}}}
        ]}],
        "initContainers": [{"name": "i", "env": [{"name": "C", "value": "secret-c"}]}]
    }))
    .unwrap();
    mask_env(&mut spec);
    let text = serde_json::to_string(&spec).unwrap();
    assert!(!text.contains("secret-a") && !text.contains("secret-c"));
    let env = spec.containers[0].env.as_ref().unwrap();
    assert_eq!(env[0].name, "A");
    assert_eq!(env[0].value.as_deref(), Some(""));
    assert!(env[1].value.is_none() && env[1].value_from.is_some());
}

#[test]
fn trim_meta_drops_last_applied_and_cuts_a_huge_annotation() {
    let mut meta: ObjectMeta = from_value(json!({
        "name": "x",
        "annotations": {LAST_APPLIED: "{\"env\":\"secret\"}", "big": "y".repeat(100_000), "small": "ok"}
    }))
    .unwrap();
    trim_meta(&mut meta);
    let notes = meta.annotations.unwrap();
    assert!(!notes.contains_key(LAST_APPLIED));
    assert!(notes["big"].chars().count() < 500);
    assert_eq!(notes["small"], "ok");
}

#[test]
fn mask_env_also_blanks_ephemeral_containers() {
    let mut spec: PodSpec = from_value(json!({
        "containers": [{"name": "c"}],
        "ephemeralContainers": [{"name": "dbg", "env": [{"name": "A", "value": "secret-e"}]}]
    }))
    .unwrap();
    mask_env(&mut spec);
    assert!(!serde_json::to_string(&spec).unwrap().contains("secret-e"));
}

#[test]
fn meta_skips_the_last_applied_annotation_and_lists_the_others() {
    let meta: ObjectMeta = from_value(json!({
        "name": "x", "namespace": "n", "creationTimestamp": "2026-12-14T19:00:00Z",
        "labels": {"app": "x"},
        "annotations": {LAST_APPLIED: "{\"secret\":1}", "team": "core"}
    }))
    .unwrap();
    let (_, rows) = meta_section(&meta, now());
    let text = format!("{rows:?}");
    assert!(!text.contains("secret") && !text.contains(LAST_APPLIED));
    assert_eq!(value(&rows, "Labels"), "app=x");
    assert_eq!(value(&rows, "Annotation"), "team=core");
    assert_eq!(value(&rows, "Created"), "2026-12-14 19:00 UTC (60m ago)");
}

fn requirement(key: &str, op: &str, values: &[&str]) -> LabelSelectorRequirement {
    LabelSelectorRequirement {
        key: key.into(),
        operator: op.into(),
        values: (!values.is_empty()).then(|| values.iter().map(|v| (*v).to_owned()).collect()),
    }
}

#[test]
fn selectors_read_like_kubectl() {
    assert_eq!(selector_text(&LabelSelector::default()), "<none>");
    let selector = LabelSelector {
        match_labels: Some(
            [
                ("b".to_owned(), "2".to_owned()),
                ("a".to_owned(), "1".to_owned()),
            ]
            .into(),
        ),
        match_expressions: None,
    };
    assert_eq!(selector_text(&selector), "a=1,b=2");
    let selector = LabelSelector {
        match_labels: None,
        match_expressions: Some(vec![
            requirement("tier", "In", &["web", "api"]),
            requirement("env", "NotIn", &["dev"]),
            requirement("canary", "DoesNotExist", &[]),
            requirement("app", "Exists", &[]),
        ]),
    };
    assert_eq!(
        selector_text(&selector),
        "app,!canary,env notin (dev),tier in (api,web)"
    );
}

fn node() -> Node {
    from_value(json!({
        "metadata": {"name": "n1", "creationTimestamp": "2026-12-14T19:00:00Z",
            "labels": {"node-role.kubernetes.io/control-plane": ""}},
        "status": {
            "capacity": {"cpu": "12", "memory": "24313852Ki", "pods": "110"},
            "allocatable": {"cpu": "12", "memory": "24313852Ki", "pods": "110"},
            "addresses": [{"type": "InternalIP", "address": "10.0.0.3"}, {"type": "Hostname", "address": "n1"}],
            "nodeInfo": {"kubeletVersion": "v1.37.0", "osImage": "Debian", "kernelVersion": "7.3", "architecture": "amd64", "containerRuntimeVersion": "containerd://2"},
            "conditions": [
                {"type": "Ready", "status": "True", "reason": "KubeletReady", "message": "ok"},
                {"type": "MemoryPressure", "status": "False", "reason": "Fine"},
                {"type": "DiskPressure", "status": "True", "reason": "Full", "message": "no space"}
            ]
        }
    }))
    .unwrap()
}

#[test]
fn a_node_describe_has_the_facts_and_marks_a_bad_condition() {
    let d = describe_node(&node(), Some(29), &[], now());
    assert_eq!(d.title, "Node · n1");
    let top = rows(&d, "");
    assert_eq!(value(top, "Roles"), "control-plane");
    assert_eq!(value(top, "Status"), "Ready   kubelet v1.37.0");
    assert_eq!(value(top, "Addresses"), "InternalIP 10.0.0.3");
    assert_eq!(value(top, "Taints"), "none");
    let sizes = &d.sections[1].1;
    assert!(value(sizes, "Capacity").ends_with("(allocatable is the same)"));
    assert_eq!(value(sizes, "Pods"), "29 on this node");
    let conditions: Vec<&str> = rows(&d, "Conditions")
        .iter()
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(conditions[0], "  ✓ Ready           KubeletReady");
    assert_eq!(conditions[1], "  ✓ MemoryPressure  no · Fine");
    assert_eq!(conditions[2], "  × DiskPressure    yes · Full · no space");
}

#[test]
fn a_node_without_a_full_pod_list_shows_no_pod_count() {
    let d = describe_node(&node(), None, &[], now());
    assert!(d.sections[1].1.iter().all(|(k, _)| k != "Pods"));
}

#[test]
fn free_text_from_the_api_is_cut_to_a_bounded_length() {
    use crate::k8s::MAX_ERROR_CHARS;
    let huge = format!("\u{1b}[2J{}", "X".repeat(5000));
    let mut pod = fixture("web");
    pod.metadata.labels = Some([("l".to_owned(), huge.clone())].into());
    let mut node = node();
    let conditions = node.status.as_mut().unwrap().conditions.as_mut().unwrap();
    conditions[2].message = Some(huge.clone());
    conditions[2].reason = Some(huge.clone());
    let mut ev = event("Unhealthy", "2026-12-14T19:00:00Z", 1);
    ev.type_ = Some(huge.clone());
    ev.reason = Some(huge.clone());
    ev.source.as_mut().unwrap().component = Some(huge.clone());
    ev.message = Some(huge.clone());
    let docs = [
        describe_pod(&pod, &[ev.clone()], now()),
        describe_node(&node, None, &[ev], now()),
    ];
    for d in docs {
        let sections = d
            .sections
            .iter()
            .flat_map(|(_, rows)| rows.iter().map(|(_, v)| v));
        let events = d
            .events
            .iter()
            .flat_map(|e| [&e.kind, &e.reason, &e.from, &e.message]);
        let titles = [&d.title];
        for text in sections.chain(events).chain(titles) {
            assert!(text.chars().count() <= MAX_ERROR_CHARS, "{}", text.len());
        }
    }
}
