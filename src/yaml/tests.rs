use super::*;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::serde_json::{self, from_value, json};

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

fn template_env(kind: &str, spec_extra: serde_json::Value) -> serde_json::Value {
    let mut spec = json!({
        "selector": {"matchLabels": {"app": "web"}},
        "template": {"spec": {"containers": [{"name": "c", "image": "busybox", "env": [
            {"name": "A", "value": SECRET}
        ]}]}}
    });
    spec.as_object_mut()
        .unwrap()
        .extend(spec_extra.as_object().unwrap().clone());
    json!({"kind": kind, "metadata": {"name": "web", "namespace": "lab"}, "spec": spec})
}

#[test]
fn a_workloads_template_env_is_hidden_until_revealed() {
    let deployment: Deployment = from_value(template_env("Deployment", json!({}))).unwrap();
    let stateful: StatefulSet =
        from_value(template_env("StatefulSet", json!({"serviceName": "db"}))).unwrap();
    let daemon: DaemonSet = from_value(template_env("DaemonSet", json!({}))).unwrap();
    let hidden = [
        text(&yaml_doc::<Deployment, false>(&deployment)),
        text(&yaml_doc::<StatefulSet, false>(&stateful)),
        text(&yaml_doc::<DaemonSet, false>(&daemon)),
    ];
    for all in &hidden {
        assert!(!all.contains(SECRET) && all.contains(HIDDEN), "{all}");
    }
    assert!(yaml_doc::<Deployment, false>(&deployment).hidden);
    assert!(text(&yaml_doc::<Deployment, true>(&deployment)).contains(SECRET));
}

#[test]
fn a_service_has_nothing_to_reveal() {
    let service: Service = from_value(json!({"metadata": {"name": "web"}})).unwrap();
    assert!(!yaml_doc::<Service, false>(&service).hidden);
}

#[test]
fn a_job_and_a_cronjob_hide_the_env_of_their_template() {
    let job: Job = from_value(template_env("Job", json!({}))).unwrap();
    let cron: CronJob = from_value(json!({
        "metadata": {"name": "tick", "namespace": "lab"},
        "spec": {"schedule": "* * * * *", "jobTemplate": {"spec": template_env("Job", json!({}))["spec"].clone()}}
    }))
    .unwrap();
    for all in [
        text(&yaml_doc::<Job, false>(&job)),
        text(&yaml_doc::<CronJob, false>(&cron)),
    ] {
        assert!(!all.contains(SECRET) && all.contains(HIDDEN), "{all}");
    }
    assert!(yaml_doc::<CronJob, false>(&cron).hidden);
    assert!(text(&yaml_doc::<CronJob, true>(&cron)).contains(SECRET));
}
