use super::*;
use crate::k8s::{ConfigMapKeys, slim_event_saying_cut};
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{PersistentVolumeClaim, Service};
use k8s_openapi::api::networking::v1::Ingress;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use k8s_openapi::serde_json::{self, Value, from_value, json};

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

// A row that goes on in deeper lines, read as one line; the wrapping has tests of its own.
fn flat(value: &str) -> String {
    let lines: Vec<&str> = value.split('\n').map(str::trim_start).collect();
    lines.join(" ")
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
fn a_container_that_could_not_be_started_ran_for_no_time_at_all() {
    let mut v = serde_json::to_value(fixture("crash")).unwrap();
    let cs = &mut v["status"]["containerStatuses"][0];
    cs["state"] = json!({"waiting": {"reason": "CrashLoopBackOff"}});
    cs["lastState"] = json!({"terminated": {"exitCode": 128, "reason": "StartError",
        "startedAt": "1970-01-01T00:00:00Z", "finishedAt": "2026-12-31T12:02:03Z"}});
    let d = describe_pod(&from_value(v).unwrap(), &[], now());
    assert_eq!(
        value(rows(&d, "Containers"), "    last run"),
        "Terminated · StartError · exit code 128"
    );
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

fn event_saying(message: &str) -> Event {
    let mut e = event("Unhealthy", "2026-12-14T19:59:00Z", 1);
    e.message = Some(message.into());
    e
}

#[test]
fn a_cut_event_message_ends_in_an_ellipsis() {
    let a = |n: usize| "a".repeat(n);
    let bell = format!("{}\u{7}", a(400));
    let hidden = "Get \"http://a/x?token=made-up";
    let long_address = format!("Get \"http://a/{}?token=made-up\": eof", a(500));
    for (message, shown) in [
        (a(400), a(400)),
        (a(401), format!("{}…", a(399))),
        ("first\nsecond".into(), "first…".into()),
        ("first\r\n\nthird".into(), "first…".into()),
        ("first\n \n".into(), "first".into()),
        (bell, a(400)),
        (format!("{hidden}\nmore"), "Get \"http://a/x?…".into()),
        (
            "exec: \"/bin/x dummy\ntoken\": failed\nmore".into(),
            "exec: \"…\": failed…".into(),
        ),
        (long_address, format!("Get \"http://a/{}…", a(399 - 14))),
        (String::new(), String::new()),
    ] {
        let kept = slim_event_saying_cut(&event_saying(&message));
        assert_eq!(event_rows(&[kept], now())[0].message, shown, "{message:?}");
    }
    let mut none = event_saying("");
    none.message = None;
    assert_eq!(slim_event_saying_cut(&none).message, None);
}

#[test]
fn the_rules_read_a_cut_event_message_as_before() {
    let pod = fixture("bad-volume");
    let start = "for volume \"v\" : ";
    let kept = "a".repeat(399 - start.len());
    let cut = format!("{kept}…");
    for (message, cause) in [
        (format!("{start}gone\nsecond"), "gone"),
        (format!("{start}{kept}aa"), cut.as_str()),
    ] {
        let mut e = event_saying(&message);
        e.reason = Some("FailedMount".into());
        e.last_timestamp = None;
        e.involved_object.kind = Some("Pod".into());
        let found = explain_pod(&pod, &[&slim_event_saying_cut(&e)], now());
        let node = "(node k8rs-control-plane)";
        let why = format!("the volume v cannot be mounted: {cause} {node}");
        assert_eq!(found[0].why, why);
    }
}

#[test]
fn an_event_and_what_it_means_hide_the_query_of_an_address() {
    let mut e = event("Unhealthy", "2026-12-14T19:59:00Z", 1);
    e.message = Some("Get \"http://a/x?token=dummy\": eof".into());
    let mut pod = serde_json::to_value(fixture("bad-image")).unwrap();
    pod["status"]["containerStatuses"][0]["state"] = json!({"waiting": {
        "reason": "PostStartHookError",
        "message": "HTTP lifecycle hook (/x?token=dummy) for Container \"c\" failed - error: Get \"http://a/x?token=dummy\": eof"
    }});
    let d = describe_pod(&from_value(pod).unwrap(), &[e], now());
    assert_eq!(d.events[0].message, "Get \"http://a/x?…\": eof");
    let why = flat(&rows(&d, "What it means")[0].1);
    assert!(
        why.contains("hook (/x?…) for") && why.ends_with("Get \"http://a/x?…\": eof"),
        "{why}"
    );
    assert!(!format!("{d:?}").contains("token"));
}

#[test]
fn what_it_means_names_the_missing_volume_like_the_problems_row() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/events/rebooted.json"
    );
    let list: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let events: Vec<Event> = from_value(list["items"].clone()).unwrap();
    let now = "2026-12-26T08:00:00Z".parse().unwrap();
    let d = describe_pod(&fixture("rebooted"), &events, now);
    let why = rows(&d, "What it means");
    let text: Vec<String> = why.iter().map(|r| flat(&r.1)).collect();
    assert_eq!(
        text.join(" "),
        "The volume settings cannot be mounted: the Secret k8rs-tmp does not exist (node k8rs-control-plane)"
    );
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
fn mask_env_drops_the_volumes_whose_settings_can_hold_a_password() {
    let mut spec: PodSpec = from_value(json!({"containers": [], "volumes": [
        {"name": "v", "csi": {"driver": "d", "volumeAttributes": {"k": "dummy-value-k8rs"}}}
    ]}))
    .unwrap();
    mask_env(&mut spec);
    assert_eq!(spec.volumes, None);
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
fn mask_env_also_blanks_http_header_values() {
    let mut spec: PodSpec = from_value(json!({"containers": [{"name": "c", "livenessProbe": {
        "httpGet": {"port": 80, "httpHeaders": [{"name": "Authorization", "value": "dummy-value-k8rs"}]}
    }}]}))
    .unwrap();
    mask_env(&mut spec);
    let text = serde_json::to_string(&spec).unwrap();
    assert!(!text.contains("dummy-value-k8rs") && text.contains("Authorization"));
}

#[test]
fn mask_env_also_blanks_the_query_of_an_http_path() {
    let mut spec: PodSpec = from_value(json!({"containers": [{"name": "c", "livenessProbe": {
        "httpGet": {"port": 80, "path": "/health?token=dummy-value-k8rs"}
    }}]}))
    .unwrap();
    mask_env(&mut spec);
    let text = serde_json::to_string(&spec).unwrap();
    assert!(!text.contains("dummy-value-k8rs") && text.contains("/health?"));
}

#[test]
fn mask_env_also_blanks_commands_and_arguments() {
    let mut spec: PodSpec = from_value(json!({"containers": [{
        "name": "c", "command": ["run", "secret-c"], "args": ["secret-a"],
        "livenessProbe": {"exec": {"command": ["secret-p"]}}
    }]}))
    .unwrap();
    mask_env(&mut spec);
    let text = serde_json::to_string(&spec).unwrap();
    assert!(!text.contains("secret-") && !text.contains("run"), "{text}");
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

#[test]
fn describe_never_shows_a_recorded_command_or_a_zipped_copy() {
    let mut meta: ObjectMeta = from_value(json!({"name": "x", "annotations": {
        "kubernetes.io/change-cause": "kubectl set env deploy/x A=dummy-value-k8rs --record=true",
        "banzaicloud.com/last-applied": "dummy-value-k8rs",
        "team": "core"
    }}))
    .unwrap();
    let (_, rows) = meta_section(&meta, now());
    let notes: Vec<_> = rows.iter().filter(|(k, _)| k == "Annotation").collect();
    assert_eq!(notes, [&("Annotation".to_owned(), "team=core".to_owned())]);
    trim_meta(&mut meta);
    let kept = meta.annotations.unwrap();
    assert_eq!(kept.keys().collect::<Vec<_>>(), ["team"]);
}

#[test]
fn describe_shows_only_the_annotation_keys_of_what_a_gateway_made() {
    let mut meta: ObjectMeta = from_value(json!({
        "name": "front-istio",
        "labels": {"gateway.networking.k8s.io/gateway-name": "front"},
        "annotations": {"team": "made-up=core"}
    }))
    .unwrap();
    let notes = |meta: &ObjectMeta| {
        let rows = meta_section(meta, now()).1.into_iter();
        let notes = rows.filter(|(k, _)| k == "Annotation").map(|(_, v)| v);
        notes.collect::<Vec<_>>()
    };
    assert_eq!(notes(&meta), ["team"]);
    trim_meta(&mut meta);
    let held = meta.annotations.clone().unwrap();
    assert_eq!(held, [("team".to_owned(), String::new())].into());
    assert_eq!(notes(&meta), ["team"]);
}

#[test]
fn a_claim_a_gateway_made_keeps_the_class_its_annotation_names() {
    let claim: PersistentVolumeClaim = from_value(json!({"metadata": {
        "name": "data",
        "labels": {"gateway.networking.k8s.io/gateway-name": "front"},
        "annotations": {"volume.beta.kubernetes.io/storage-class": "fast"}
    }}))
    .unwrap();
    let view = describe_pvc(&whole(&claim), &[], now());
    assert_eq!(value(rows(&view, ""), "StorageClass"), "fast");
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
            let shown: usize = text.lines().map(|l| l.trim_start().chars().count()).sum();
            assert!(shown <= MAX_ERROR_CHARS, "{shown}");
        }
    }
}

fn workload(kind: &str, spec: serde_json::Value, status: serde_json::Value) -> serde_json::Value {
    let mut spec = spec;
    let base = json!({
        "selector": {"matchLabels": {"app": "web"}},
        "template": {"spec": {
            "nodeSelector": {"disk": "ssd"},
            "containers": [{"name": "web", "image": "busybox:1.36.1", "env": [
                {"name": "TOKEN", "value": "dummy-value-k8rs"}
            ]}]
        }}
    });
    spec.as_object_mut()
        .unwrap()
        .extend(base.as_object().unwrap().clone());
    json!({
        "kind": kind,
        "metadata": {"name": "web", "namespace": "lab", "creationTimestamp": "2026-12-14T19:00:00Z",
            "labels": {"app": "web"},
            "annotations": {LAST_APPLIED: "dummy-value-k8rs"}},
        "spec": spec, "status": status
    })
}

fn text_of(d: &Describe) -> String {
    let rows: Vec<String> = d
        .sections
        .iter()
        .flat_map(|(t, r)| {
            std::iter::once(t.clone()).chain(r.iter().map(|(k, v)| format!("{k} {v}")))
        })
        .collect();
    rows.join("\n")
}

#[test]
fn a_deployment_says_replicas_strategy_template_and_conditions() {
    let obj: Deployment = from_value(workload(
        "Deployment",
        json!({"replicas": 3, "strategy": {"type": "RollingUpdate",
            "rollingUpdate": {"maxUnavailable": "25%", "maxSurge": 1}}}),
        json!({"updatedReplicas": 3, "readyReplicas": 2, "availableReplicas": 2,
            "conditions": [
                {"type": "Available", "status": "True", "reason": "MinimumReplicasAvailable"},
                {"type": "Progressing", "status": "False", "reason": "ProgressDeadlineExceeded",
                 "message": "ReplicaSet has timed out progressing."}]}),
    ))
    .unwrap();
    let d = describe_deployment(&obj, &[], now());
    assert_eq!(d.title, "Deployment · lab/web");
    let top = rows(&d, "");
    assert_eq!(value(top, "Selector"), "app=web");
    assert_eq!(
        value(top, "Replicas"),
        "3 wanted · 3 updated · 2 ready · 2 available"
    );
    assert_eq!(
        value(top, "Strategy"),
        "RollingUpdate · at most 25% unavailable, 1 extra"
    );
    let template = rows(&d, "Pod template");
    assert_eq!(template[0].1, "  Container   web   busybox:1.36.1");
    assert_eq!(template[1].1, "    requests none   limits none");
    let conditions = rows(&d, "Conditions");
    assert_eq!(conditions[0].1, "  ✓ Available    MinimumReplicasAvailable");
    assert_eq!(
        conditions[1].1,
        "  × Progressing  ReplicaSet has timed out progressing."
    );
}

#[test]
fn a_deployment_that_cannot_create_its_pods_says_why() {
    let shown = |status: &str| {
        let obj: Deployment = from_value(workload(
            "Deployment",
            json!({"replicas": 1}),
            json!({"conditions": [
                {"type": "ReplicaFailure", "status": status, "reason": "FailedCreate",
                 "message": "serviceaccount \"nobody\" not found"}]}),
        ))
        .unwrap();
        let d = describe_deployment(&obj, &[], now());
        flat(&rows(&d, "Conditions")[0].1)
    };
    assert_eq!(
        shown("True"),
        "× ReplicaFailure  serviceaccount \"nobody\" not found"
    );
    assert_eq!(shown("False"), "✓ ReplicaFailure  FailedCreate");
    assert!(shown("Unknown").starts_with("× ReplicaFailure"));
}

#[test]
fn a_rejected_pod_says_why_and_has_no_empty_conditions_section() {
    let pod = from_value(json!({"metadata": {"name": "greedy", "namespace": "lab"},
        "status": {"phase": "Failed", "reason": "OutOfcpu",
            "message": "Pod was rejected: Node didn't have enough resource: cpu"}}))
    .unwrap();
    let d = describe_pod(&pod, &[], now());
    let why = &rows(&d, "What it means")[0].1;
    assert_eq!(
        flat(why).trim(),
        "Pod was rejected: Node didn't have enough resource: cpu"
    );
    let titles: Vec<&str> = d.sections.iter().map(|(t, _)| t.as_str()).collect();
    assert!(!titles.contains(&"Conditions"), "{titles:?}");
}

#[test]
fn a_pod_condition_that_is_bad_when_true_is_marked_bad() {
    let shown = |status: &str| {
        let mut pod = fixture("web");
        pod.status.as_mut().unwrap().conditions = from_value(json!([
            {"type": "Ready", "status": "True"},
            {"type": "DisruptionTarget", "status": status, "reason": "EvictionByEvictionAPI",
             "message": "Eviction API: evicting"},
            {"type": "PodResizePending", "status": status, "reason": "Infeasible",
             "message": "Node didn't have enough capacity"}]))
        .unwrap();
        let d = describe_pod(&pod, &[], now());
        let all = rows(&d, "Conditions").iter();
        all.map(|(_, v)| flat(v).trim().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        shown("True"),
        [
            "✓ Ready",
            "× DisruptionTarget  Eviction API: evicting",
            "× PodResizePending  Node didn't have enough capacity",
        ]
    );
    assert_eq!(
        shown("False"),
        ["✓ Ready   ✓ DisruptionTarget   ✓ PodResizePending"]
    );
}

#[test]
fn a_statefulset_names_its_service_and_current_replicas() {
    let obj: StatefulSet = from_value(workload(
        "StatefulSet",
        json!({"replicas": 1, "serviceName": "db", "updateStrategy": {"type": "OnDelete"}}),
        json!({"replicas": 1, "readyReplicas": 1, "currentReplicas": 1, "updatedReplicas": 1}),
    ))
    .unwrap();
    let d = describe_statefulset(&obj, &[], now());
    let top = rows(&d, "");
    assert_eq!(
        value(top, "Replicas"),
        "1 wanted · 1 current · 1 updated · 1 ready"
    );
    assert_eq!(
        (value(top, "Strategy"), value(top, "Service")),
        ("OnDelete", "db")
    );
    assert!(d.sections.iter().all(|(t, _)| t != "Conditions"));
}

#[test]
fn a_daemonset_says_nodes_selector_and_misscheduled_only_when_any() {
    let status = |mis: i32| {
        json!({"desiredNumberScheduled": 2, "currentNumberScheduled": 2,
        "numberReady": 1, "updatedNumberScheduled": 2, "numberAvailable": 1,
        "numberMisscheduled": mis})
    };
    let make =
        |mis| -> DaemonSet { from_value(workload("DaemonSet", json!({}), status(mis))).unwrap() };
    let d = describe_daemonset(&make(0), &[], now());
    let top = rows(&d, "");
    assert_eq!(
        value(top, "Nodes"),
        "2 wanted · 2 running · 1 ready · 2 updated · 1 available"
    );
    assert_eq!(value(top, "Node selector"), "disk=ssd");
    assert!(top.iter().all(|(k, _)| k != "Misscheduled"));
    let d = describe_daemonset(&make(1), &[], now());
    assert!(value(rows(&d, ""), "Misscheduled").starts_with("1 on nodes"));
}

#[test]
fn a_service_lists_type_addresses_and_ports() {
    let obj: Service = from_value(json!({
        "metadata": {"name": "web", "namespace": "lab"},
        "spec": {"type": "NodePort", "clusterIP": "10.0.0.7", "selector": {"app": "web"},
            "externalIPs": ["7.7.7.7"],
            "ports": [{"name": "http", "port": 80, "targetPort": "web", "nodePort": 30080, "protocol": "TCP"},
                      {"port": 53, "protocol": "UDP"}]}
    }))
    .unwrap();
    let d = describe_service(&obj, &[], now());
    assert_eq!(d.title, "Service · lab/web");
    let top = rows(&d, "");
    assert_eq!(value(top, "Type"), "NodePort");
    assert_eq!(value(top, "Selector"), "app=web");
    assert_eq!(value(top, "Cluster IP"), "10.0.0.7");
    assert_eq!(value(top, "External IP"), "7.7.7.7");
    let ports = rows(&d, "Ports");
    assert_eq!(ports[0].1, "  http   80/TCP → web   node port 30080");
    assert_eq!(ports[1].1, "  -   53/UDP → 53");
}

#[test]
fn a_held_workload_has_no_env_value_and_describe_never_prints_one() {
    let obj: Deployment = from_value(workload("Deployment", json!({}), json!({}))).unwrap();
    let held = whole(&obj);
    let env = &held.spec.template.spec.as_ref().unwrap().containers[0].env;
    assert_eq!(env.as_ref().unwrap()[0].value.as_deref(), Some(""));
    assert!(
        !held
            .metadata
            .annotations
            .iter()
            .flatten()
            .any(|(k, _)| k == LAST_APPLIED)
    );
    let all = text_of(&describe_deployment(&obj, &[], now()));
    assert!(
        !all.contains("dummy-value-k8rs") && !all.contains("TOKEN"),
        "{all}"
    );
}

#[test]
fn hostile_text_in_a_service_never_reaches_a_row() {
    let obj: Service = from_value(json!({
        "metadata": {"name": "we\u{1b}[2Jb", "namespace": "lab"},
        "spec": {"type": "ExternalName", "externalName": "evil\u{1b}[2J.example"}
    }))
    .unwrap();
    let all = text_of(&describe_service(&obj, &[], now()));
    assert!(!all.contains('\u{1b}'), "{all:?}");
}

#[test]
fn a_held_workloads_template_annotations_are_bounded() {
    let mut obj: Deployment = from_value(workload("Deployment", json!({}), json!({}))).unwrap();
    let meta = obj
        .spec
        .template
        .metadata
        .get_or_insert_with(Default::default);
    meta.annotations = Some([("big".to_owned(), "x".repeat(10_000))].into());
    let held = whole(&obj);
    let notes = held.spec.template.metadata.unwrap().annotations.unwrap();
    assert!(notes["big"].chars().count() <= 400);
}

fn read<T: k8s_openapi::serde::de::DeserializeOwned>(path: &str) -> T {
    let path = format!("{}/tests/fixtures/{path}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn a_job_names_its_own_pods_by_controller_uid_and_its_failed_conditions() {
    let job: Job = read("jobs/broken-job");
    let pod: Pod = read("jobs/broken-job-pod");
    let mut stranger = pod.clone();
    stranger.metadata.name = Some("older-job-pod".into());
    stranger.metadata.owner_references.as_mut().unwrap()[0].uid = "someone-else".into();
    let mut loose = pod.clone();
    loose.metadata.name = Some("not-controlled".into());
    loose.metadata.owner_references.as_mut().unwrap()[0].controller = Some(false);
    let d = describe_job(
        &job,
        Some(pods_of_job(&job, &[stranger, loose, pod.clone()])),
        &[],
        now(),
    );
    let all = text_of(&d);
    assert!(all.contains(pod.metadata.name.as_deref().unwrap()), "{all}");
    assert!(
        !all.contains("older-job-pod") && !all.contains("not-controlled"),
        "{all}"
    );
    assert!(
        all.contains("Backoff limit 0") && all.contains("0 active · 0 succeeded · 1 failed"),
        "{all}"
    );
    assert!(
        all.contains("× Failed") && all.contains("× FailureTarget"),
        "{all}"
    );
    assert!(rows(&d, "Pods").len() == 1);
}

#[test]
fn a_job_without_pods_says_none_and_never_matches_an_empty_uid() {
    let mut job: Job = read("jobs/broken-job");
    let pod: Pod = read("jobs/broken-job-pod");
    job.metadata.uid = Some(String::new());
    let mut orphan = pod.clone();
    orphan.metadata.owner_references.as_mut().unwrap()[0].uid = String::new();
    let d = describe_job(&job, Some(pods_of_job(&job, &[orphan])), &[], now());
    assert_eq!(rows(&d, "Pods"), [row("", "none")]);
}

#[test]
fn a_cronjob_says_schedule_suspension_and_history() {
    let cj: CronJob = read("cronjobs/tick");
    let all = text_of(&describe_cronjob(&cj, &[], now()));
    for want in [
        "Schedule * * * * *",
        "Suspended yes",
        "Concurrency Allow",
        "Active jobs none",
        "Last schedule none",
        "History kept 3 successful · 1 failed",
        "Pod template",
    ] {
        assert!(all.contains(want), "{want} missing in {all}");
    }
    assert!(!all.contains("Time zone"));
    assert!(!all.contains("dummy-value-k8rs"));
}

#[test]
fn a_job_condition_with_an_unknown_status_is_not_drawn_as_fine() {
    let mut job: Job = read("jobs/broken-job");
    let conds = job.status.as_mut().unwrap().conditions.as_mut().unwrap();
    conds.iter_mut().for_each(|c| c.status = "Unknown".into());
    let all = text_of(&describe_job(&job, None, &[], now()));
    assert!(!all.contains("✓ Failed"), "{all}");
}

#[test]
fn an_hpa_describe_lists_metrics_replicas_and_marks_a_false_condition() {
    let hpa: HorizontalPodAutoscaler = from_value(json!({
        "metadata": {"name": "web", "namespace": "lab"},
        "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "web"}, "maxReplicas": 10,
            "metrics": [{"type": "Resource", "resource": {"name": "cpu", "target": {"type": "Utilization", "averageUtilization": 50}}}]},
        "status": {"currentReplicas": 2, "desiredReplicas": 4, "conditions": [
            {"type": "AbleToScale", "status": "True", "reason": "SucceededGetScale"},
            {"type": "ScalingActive", "status": "False", "reason": "FailedGetResourceMetric", "message": "no metrics\\u001b[2J"}]}
    }))
    .unwrap();
    let view = describe_hpa(&hpa, &[], now());
    assert_eq!(view.title, "HorizontalPodAutoscaler · lab/web");
    let all = text_of(&view);
    for want in [
        "Deployment/web",
        "cpu: <unknown>/50%",
        "<unset>",
        "2 current · 4 desired",
        "✓ AbleToScale",
        "× ScalingActive  no metrics",
    ] {
        assert!(all.contains(want), "missing {want:?} in {all}");
    }
    assert!(!all.contains('\u{1b}'));
}

#[test]
fn an_hpa_describe_lists_every_metric_and_marks_scaling_limited_as_a_problem() {
    let metric = |name: &str| json!({"type": "Resource", "resource": {"name": name, "target": {"type": "Utilization", "averageUtilization": 50}}});
    let hpa: HorizontalPodAutoscaler = from_value(json!({
        "metadata": {"name": "web", "namespace": "lab"},
        "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "web"}, "maxReplicas": 2,
            "metrics": [metric("cpu"), metric("memory"), metric("ephemeral-storage")]},
        "status": {"desiredReplicas": 2, "conditions": [
            {"type": "ScalingLimited", "status": "True", "reason": "TooManyReplicas"}]}
    }))
    .unwrap();
    let all = text_of(&describe_hpa(&hpa, &[], now()));
    assert!(all.contains("ephemeral-storage: <unknown>/50%"), "{all}");
    assert!(all.contains("× ScalingLimited"), "{all}");
}

fn claim(file: &str) -> PersistentVolumeClaim {
    let path = format!(
        "{}/tests/fixtures/pvcs/{file}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    k8s_openapi::serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn a_claim_describe_lists_its_volume_and_marks_a_used_claim_as_fine() {
    let view = describe_pvc(&claim("data"), &[], now());
    assert_eq!(view.title, "PersistentVolumeClaim · lab/data");
    let rows = &view.sections[0].1;
    let value = |key: &str| rows.iter().find(|r| r.0 == key).map(|r| r.1.as_str());
    for (key, want) in [
        ("StorageClass", "standard"),
        ("Status", "Bound"),
        ("Volume", "pvc-0a3d2d09-a232-4f67-bd62-1fa83fe5b114"),
        ("Capacity", "100Mi"),
        ("Access modes", "RWO"),
        ("Volume mode", "Filesystem"),
    ] {
        assert_eq!(value(key), Some(want), "{key}");
    }
    assert!(text_of(&view).contains("✓ Unused  PodUsingPVC"));
}

#[test]
fn a_pending_claim_has_no_volume_and_a_failed_resize_is_a_problem() {
    let mut pvc = claim("unbound");
    pvc.status = from_value(json!({"phase": "Pending", "conditions": [
        {"type": "ControllerResizeError", "status": "True", "message": "quota\u{1b}[2J"},
        {"type": "Unused", "status": "True", "reason": "NoPodsUsingPVC"}]}))
    .unwrap();
    let view = describe_pvc(&pvc, &[], now());
    let volume = view.sections[0].1.iter().find(|r| r.0 == "Volume");
    assert_eq!(volume.map(|r| r.1.as_str()), Some("none"));
    let all = text_of(&view);
    assert!(all.contains("× ControllerResizeError  quota[2J"), "{all}");
    assert!(
        all.contains("· Unused                 True · NoPodsUsingPVC"),
        "{all}"
    );
}

#[test]
fn a_resize_waiting_for_a_pod_restart_shows_what_to_do() {
    let mut pvc = claim("data");
    let message = "Waiting for user to (re-)start a pod to finish file system resize";
    pvc.status = from_value(json!({"phase": "Bound", "conditions": [
        {"type": "FileSystemResizePending", "status": "True", "message": message}]}))
    .unwrap();
    let all = flat(&text_of(&describe_pvc(&pvc, &[], now())));
    assert!(
        all.contains(&format!("× FileSystemResizePending  {message}")),
        "{all}"
    );
}

#[test]
fn an_ingress_describe_lists_every_backend_and_no_missing_section() {
    let path = format!(
        "{}/tests/fixtures/ingresses/dead-end.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let ing = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let view = describe_ingress(&ing, &[], now());
    assert_eq!(view.title, "Ingress · lab/dead-end");
    let titles: Vec<_> = view.sections.iter().map(|s| s.0.as_str()).collect();
    assert_eq!(titles, ["", "Rules"]);
    let lines: Vec<_> = view.sections[1].1.iter().map(|r| r.1.as_str()).collect();
    assert_eq!(
        lines,
        ["  */missing → nothing-here:80", "  */orphan → orphan:80"]
    );
    for key in ["Class", "Address", "Backend"] {
        let value = view.sections[0].1.iter().find(|r| r.0 == key);
        assert_eq!(value.map(|r| r.1.as_str()), Some("none"), "{key}");
    }
}

#[test]
fn an_ingress_describe_names_hosts_tls_and_each_backend_form() {
    let ing = from_value(json!({
        "metadata": {"name": "i", "namespace": "lab"},
        "spec": {
            "ingressClassName": "nginx",
            "defaultBackend": {"service": {"name": "fallback", "port": {"name": "http"}}},
            "tls": [{"secretName": "cert", "hosts": ["a.example", "b.example"]}, {}],
            "rules": [
                {"host": "a.example", "http": {"paths": [
                    {"pathType": "Prefix", "backend": {"resource": {"kind": "Bucket", "name": "b\u{1b}[2J"}}}]}},
                {"host": "b.example"}]},
        "status": {"loadBalancer": {"ingress": [{"ip": "10.0.0.1"}]}}
    }))
    .unwrap();
    let all = text_of(&describe_ingress(&ing, &[], now()));
    for want in [
        "nginx",
        "10.0.0.1",
        "fallback:http",
        r"  a.example → Bucket/b\u{1b}[2J",
        "  cert → a.example, b.example",
        "  none → *",
    ] {
        assert!(all.contains(want), "{want}: {all}");
    }
}

#[test]
fn a_path_of_an_ingress_cannot_imitate_a_target() {
    let line = |path: &str| {
        let backend = json!({"service": {"name": "real", "port": {"number": 80}}});
        let paths = json!([{"path": path, "backend": backend}]);
        let ing = from_value(json!({"metadata": {"name": "i"},
            "spec": {"rules": [{"host": "a.example", "http": {"paths": paths}}]}}));
        describe_ingress(&ing.unwrap(), &[], now()).sections[1].1[0]
            .1
            .clone()
    };
    assert_eq!(
        line("/a → web:80, x"),
        r#"  a.example"/a → web:80, x" → real:80"#
    );
    assert_eq!(line("/a→web:80"), r#"  a.example"/a→web:80" → real:80"#);
    assert_eq!(line("/v[0-9]{1,2}"), "  a.example/v[0-9]{1,2} → real:80");
    let long = line(&format!("/a → web:80, {}", "x".repeat(500)));
    assert!(long.ends_with("…\" → real:80"), "{long}");
    assert!(long.chars().count() <= 400, "{long}");
}

fn policy_sections(spec: Value) -> Vec<(String, Vec<String>)> {
    let np = from_value(json!({"metadata": {"name": "p", "namespace": "lab"}, "spec": spec}));
    let view = describe_network_policy(&np.unwrap(), &[], now());
    let text = |(k, v): &Row| format!("{k}{v}").trim().to_owned();
    let sections = view.sections.iter();
    sections
        .map(|(title, rows)| (title.clone(), rows.iter().map(text).collect()))
        .collect()
}

#[test]
fn the_captured_policy_allows_every_source_in_and_leaves_egress_alone() {
    let path = format!(
        "{}/tests/fixtures/networkpolicies/web-allow-all.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let np = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let view = describe_network_policy(&np, &[], now());
    assert_eq!(view.title, "NetworkPolicy · lab/web-allow-all");
    let facts = &view.sections[0].1;
    for (key, want) in [("Applies to", "pods app=web"), ("Policy types", "Ingress")] {
        let value = facts.iter().find(|r| r.0 == key);
        assert_eq!(value.map(|r| r.1.as_str()), Some(want), "{key}");
    }
    let section = |title: &str, line: &str| (title.to_owned(), vec![row("", line)]);
    assert_eq!(
        view.sections[1..],
        [
            section("Ingress (incoming)", "  from anywhere · all ports"),
            section("Egress (outgoing)", "  not affected by this policy"),
        ]
    );
}

#[test]
fn every_peer_and_port_form_of_a_policy_reads_in_words() {
    let team = json!({"matchLabels": {"team": "data"}});
    let db = json!({"matchLabels": {"app": "db"}});
    let peers = json!([
        {"podSelector": db}, {"podSelector": {}},
        {"namespaceSelector": team}, {"namespaceSelector": {}},
        {"podSelector": db, "namespaceSelector": team},
        {"podSelector": db, "namespaceSelector": {}},
        {"podSelector": {"matchExpressions": [{"key": "tier", "operator": "Exists"}]}},
        {"ipBlock": {"cidr": "10.0.0.0/8", "except": ["10.1.0.0/16", "10.2.0.0/16"]}},
        {"ipBlock": {"cidr": "::/0"}}, {}
    ]);
    let all = policy_sections(json!({
        "policyTypes": ["Egress"],
        "egress": [
            {"to": peers},
            {"to": [], "ports": [
                {"port": 5432}, {"port": 53, "protocol": "UDP"}, {"port": "http"},
                {"port": 8000, "endPort": 8100}, {"protocol": "SCTP"}, {}]}]
    }));
    assert_eq!(all[1].1, ["not affected by this policy"]);
    assert_eq!(
        all[2].1,
        [
            "to pods app=db in the namespace · all ports",
            "to all pods in the namespace · all ports",
            "to all pods in namespaces team=data · all ports",
            "to all pods in all namespaces · all ports",
            "to pods app=db in namespaces team=data · all ports",
            "to pods app=db in all namespaces · all ports",
            "to pods tier in the namespace · all ports",
            "to 10.0.0.0/8 except 10.1.0.0/16, 10.2.0.0/16 · all ports",
            "to ::/0 · all ports",
            "to none · all ports",
            "to anywhere · 5432/TCP, 53/UDP, http/TCP, 8000-8100/TCP, all SCTP ports,",
            "all TCP ports",
        ]
    );
}

#[test]
fn a_policy_without_types_gets_the_api_default_and_no_rule_allows_nothing() {
    let nothing = "this policy allows nothing";
    let apart = "not affected by this policy";
    let open = "to anywhere · all ports";
    for (spec, types, ingress, egress) in [
        (json!({}), "Ingress", nothing, apart),
        (
            json!({"policyTypes": [], "egress": []}),
            "Ingress",
            nothing,
            apart,
        ),
        (json!({"egress": [{}]}), "Ingress, Egress", nothing, open),
        (
            json!({"policyTypes": ["Ingress", "Egress"], "ingress": []}),
            "Ingress, Egress",
            nothing,
            nothing,
        ),
        (
            json!({"policyTypes": ["Egress"], "ingress": [{}], "egress": [{}]}),
            "Egress",
            apart,
            open,
        ),
    ] {
        let all = policy_sections(spec);
        assert!(
            all[0]
                .1
                .contains(&"Applies toall pods in the namespace".to_owned())
        );
        assert!(all[0].1.contains(&format!("Policy types{types}")));
        assert_eq!(
            (&all[1].1[..], &all[2].1[..]),
            (&[ingress.to_owned()][..], &[egress.to_owned()][..])
        );
    }
}

#[test]
fn a_policy_line_that_is_cut_says_so_and_drops_control_characters() {
    let bad = format!("x\x1b[2J{}", "n".repeat(10_000));
    let selector = json!({"matchLabels": {"app": bad}});
    let all = policy_sections(json!({
        "podSelector": selector,
        "policyTypes": ["Ingress", bad],
        "ingress": [
            {"from": [{"podSelector": selector, "namespaceSelector": selector},
                {"ipBlock": {"cidr": bad, "except": [bad]}}]},
            {"ports": [{"port": bad, "protocol": bad}]}]
    }));
    let lines: Vec<&String> = all.iter().flat_map(|s| &s.1).collect();
    assert!(
        lines
            .iter()
            .all(|l| !l.contains('\x1b') && l.chars().count() < 1000)
    );
    let applies = lines.iter().find(|l| l.starts_with("Applies to")).unwrap();
    assert!(applies.ends_with('…'));
    let cut = all[1].1.iter().filter(|l| l.ends_with('…'));
    assert_eq!(cut.count(), 3, "{:?}", all[1]);
}

#[test]
fn a_rule_with_many_ports_is_cut_before_it_is_repeated_for_each_peer() {
    let port = from_value(json!({"port": 65_535})).unwrap();
    let text = workloads::ports_text(&vec![port; 5_000]);
    assert_eq!(text.chars().count(), crate::k8s::MAX_ERROR_CHARS);
    assert!(text.ends_with('…'));
}

#[test]
fn a_selector_that_is_cut_says_so() {
    let labels = json!({"matchLabels": {"app": "n".repeat(10_000)}});
    assert!(selector_text(&from_value(labels).unwrap()).ends_with('…'));
}

#[test]
fn a_rule_wider_than_80_columns_goes_on_in_a_deeper_line_and_loses_nothing() {
    let rule = "to pods k8s-app=kube-dns in namespaces \
        kubernetes.io/metadata.name=kube-system · 53/UDP, 53/TCP";
    assert_eq!(
        workloads::wrap_rule(rule),
        [
            "  to pods k8s-app=kube-dns in namespaces",
            "    kubernetes.io/metadata.name=kube-system · 53/UDP, 53/TCP",
        ]
    );
    let fits = "n".repeat(73);
    assert_eq!(workloads::wrap_rule(&fits), [format!("  {fits}")]);
    let long = format!("to {} · all ports", "n".repeat(300));
    let lines = workloads::wrap_rule(&long);
    assert!(lines.iter().all(|l| l.chars().count() <= 75), "{lines:?}");
    let bare = |s: &str| s.replace(' ', "");
    assert_eq!(bare(&lines.concat()), bare(&long));
}

const LONG_MESSAGE: &str = "admission webhook quota.example.com denied the request: the pods of \
    this object need more memory than is left for the namespace; ask the owner of quota team-memory-limit";

// Every line fits 80 columns, those that go on are deeper than the name, and no word is lost.
fn assert_goes_on(value: &str, start: &str) {
    let lines: Vec<&str> = value.split('\n').collect();
    assert!(lines.len() > 1 && lines[0].starts_with(start), "{value}");
    assert!(lines.iter().all(|l| l.chars().count() <= 75), "{value}");
    assert!(
        lines[1..].iter().all(|l| l.starts_with("      ")),
        "{value}"
    );
    assert!(flat(value).contains(LONG_MESSAGE), "{value}");
}

#[test]
fn a_long_condition_message_goes_on_in_every_describe() {
    assert!(LONG_MESSAGE.len() >= 150);
    let bad = |kind: &str| json!([{"type": kind, "status": "False", "message": LONG_MESSAGE}]);
    let status = json!({"conditions": bad("Available")});
    let deployment = from_value(workload("Deployment", json!({}), status)).unwrap();
    let d = describe_deployment(&deployment, &[], now());
    assert_goes_on(&rows(&d, "Conditions")[0].1, "  × Available  admission");
    let mut pod = fixture("web");
    pod.status.as_mut().unwrap().conditions = from_value(bad("PodScheduled")).unwrap();
    let d = describe_pod(&pod, &[], now());
    assert_goes_on(&rows(&d, "Conditions")[0].1, "  × PodScheduled  admission");
    let mut node = node();
    node.status.as_mut().unwrap().conditions = from_value(bad("Ready")).unwrap();
    let d = describe_node(&node, None, &[], now());
    assert_goes_on(&rows(&d, "Conditions")[0].1, "  × Ready   · admission");
}

#[test]
fn a_condition_hides_the_query_of_an_address_and_forges_no_line() {
    let message = "Get \"http://a/x?token=dummy\": eof\n  ✓ Fine  really";
    let bad = |kind: &str| json!([{"type": kind, "status": "False", "message": message}]);
    let status = json!({"conditions": bad("Available")});
    let deployment = from_value(workload("Deployment", json!({}), status)).unwrap();
    let mut pod = fixture("web");
    pod.status.as_mut().unwrap().conditions = from_value(bad("PodScheduled")).unwrap();
    let mut node = node();
    node.status.as_mut().unwrap().conditions = from_value(bad("Ready")).unwrap();
    for d in [
        describe_deployment(&deployment, &[], now()),
        describe_pod(&pod, &[], now()),
        describe_node(&node, None, &[], now()),
    ] {
        let text = &rows(&d, "Conditions")[0].1;
        assert!(text.contains("http://a/x?…\": eof"), "{text}");
        assert!(!text.contains("token") && !text.contains('\n'), "{text}");
    }
}

#[test]
fn a_huge_condition_name_does_not_push_the_other_messages_out() {
    let status = json!({"conditions": [
        {"type": "T".repeat(300), "status": "False", "message": "one"},
        {"type": "Available", "status": "False", "message": "two"}]});
    let deployment = from_value(workload("Deployment", json!({}), status)).unwrap();
    let d = describe_deployment(&deployment, &[], now());
    let all = rows(&d, "Conditions");
    assert!(
        all[0].1.ends_with("one") && all[1].1.ends_with("two"),
        "{all:?}"
    );
}

#[test]
fn a_long_what_it_means_goes_on_in_a_deeper_line() {
    let mut pod = serde_json::to_value(fixture("bad-image")).unwrap();
    pod["status"]["containerStatuses"][0]["state"] =
        json!({"waiting": {"reason": "PostStartHookError", "message": LONG_MESSAGE}});
    let d = describe_pod(&from_value(pod).unwrap(), &[], now());
    assert_goes_on(&rows(&d, "What it means")[0].1, "  It cannot start");
}

#[test]
fn the_good_conditions_of_a_pod_go_on_without_parting_a_mark_from_its_name() {
    let names = [
        "PodReadyToStartContainers",
        "Initialized",
        "Ready",
        "ContainersReady",
        "PodScheduled",
    ];
    let all: Vec<_> = names
        .iter()
        .map(|n| json!({"type": n, "status": "True"}))
        .collect();
    let mut pod = fixture("web");
    pod.status.as_mut().unwrap().conditions = from_value(json!(all)).unwrap();
    let d = describe_pod(&pod, &[], now());
    let lines: Vec<&str> = rows(&d, "Conditions")[0].1.lines().map(str::trim).collect();
    assert_eq!(
        lines,
        [
            "✓ PodReadyToStartContainers   ✓ Initialized   ✓ Ready   ✓ ContainersReady",
            "✓ PodScheduled",
        ]
    );
}

#[test]
fn a_message_past_the_limit_says_it_was_cut() {
    let (_, text) = workloads::long_row("  ", &"word ".repeat(200));
    assert!(text.ends_with('…'), "{text}");
}

#[test]
fn a_wide_character_counts_as_the_two_cells_it_takes() {
    let (_, text) = workloads::long_row("  ", &"日".repeat(100));
    let wide = |l: &str| l.chars().filter(|c| *c == '日').count();
    assert_eq!(text.lines().map(wide).collect::<Vec<_>>(), [36, 34, 30]);
}

#[test]
fn a_long_ingress_address_breaks_after_a_comma_and_keeps_its_text() {
    let hosts: Vec<String> = (0..4)
        .map(|i| format!("lb-{i}.eu-west-1.elb.example.com"))
        .collect();
    let ingress: Vec<_> = hosts.iter().map(|h| json!({"hostname": h})).collect();
    let ing = json!({"metadata": {"name": "a"}, "status": {"loadBalancer": {"ingress": ingress}}});
    let d = describe_ingress(&from_value(ing).unwrap(), &[], now());
    let address = value(rows(&d, ""), "Address");
    let lines: Vec<&str> = address.split('\n').collect();
    assert!(lines.len() > 1 && lines.iter().all(|l| l.len() <= 61 && !l.contains(' ')));
    assert_eq!(lines.concat(), hosts.join(","));
}

#[test]
fn a_configmap_describe_lists_keys_with_their_sizes_and_never_a_value() {
    let path = format!(
        "{}/tests/fixtures/configmaps/app-settings.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let cm = k8s_openapi::serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let view = describe_configmap(&ConfigMapKeys::of(&cm), &[], now());
    assert_eq!(view.title, "ConfigMap · lab/app-settings");
    let size = "dummy-value-k8rs".len();
    let data = &view.sections[1];
    assert_eq!(data.0, "Data");
    assert_eq!(data.1[0].1, format!("  greeting  {size} bytes"));
    let all = text_of(&view);
    assert!(
        !all.contains("dummy-value-k8rs") && !all.contains(LAST_APPLIED),
        "{all}"
    );
}

#[test]
fn a_configmap_describe_aligns_sizes_marks_binary_and_says_when_it_is_empty() {
    let cm = from_value(
        json!({"immutable": true, "data": {"a": "x", "\u{1b}[2Jlong": "xy"},
        "binaryData": {"logo.png": "AAEC"}}),
    )
    .unwrap();
    let view = describe_configmap(&ConfigMapKeys::of(&cm), &[], now());
    let lines: Vec<&str> = view.sections[1].1.iter().map(|r| r.1.as_str()).collect();
    assert_eq!(
        lines,
        [
            "  [2Jlong   2 bytes",
            "  a         1 byte",
            "  logo.png  3 bytes · binary"
        ]
    );
    let can_change = ("Can change".to_owned(), "no".to_owned());
    assert!(view.sections[0].1.contains(&can_change));
    let empty = ConfigMapKeys::of(&Default::default());
    let view = describe_configmap(&empty, &[], now());
    assert_eq!(view.sections[1].1[0].1, "  no keys");
}

#[test]
fn a_long_configmap_key_is_cut_so_its_size_stays_on_an_80_column_screen() {
    let cm = from_value(json!({"binaryData": {"k".repeat(253): "AAEC"}})).unwrap();
    let view = describe_configmap(&ConfigMapKeys::of(&cm), &[], now());
    let line = &view.sections[1].1[0].1;
    assert!(line.ends_with("…  3 bytes · binary"), "{line}");
    assert!(line.chars().count() < 76, "{line}");
}

#[test]
fn an_ingress_and_a_service_describe_only_the_keys_of_their_annotations() {
    let object = json!({"metadata": {"name": "web", "annotations": {
        "nginx.ingress.kubernetes.io/configuration-snippet": "x \"made-up\"",
        "empty": "", "team": "made-up=core", LAST_APPLIED: "made-up"
    }}});
    let ingress: Ingress = from_value(object.clone()).unwrap();
    let service: Service = from_value(object).unwrap();
    for held in [
        whole(&ingress).metadata.annotations,
        whole(&service).metadata.annotations,
    ] {
        assert!(!format!("{held:?}").contains("made-up"), "{held:?}");
    }
    for view in [
        describe_ingress(&ingress, &[], now()),
        describe_ingress(&whole(&ingress), &[], now()),
        describe_service(&service, &[], now()),
        describe_service(&whole(&service), &[], now()),
    ] {
        let notes = rows(&view, "").iter().filter(|(k, _)| k == "Annotation");
        let notes: Vec<_> = notes.map(|(_, v)| v.as_str()).collect();
        assert_eq!(
            notes,
            [
                "empty",
                "nginx.ingress.kubernetes.io/configuration-snippet",
                "team"
            ]
        );
    }
}

#[test]
fn used_by_names_the_pods_in_order_and_counts_those_after_twenty() {
    let pod = |i: usize| Pod {
        metadata: ObjectMeta {
            name: Some(format!("web-{i:02}\u{1b}[2J")),
            ..Default::default()
        },
        ..Default::default()
    };
    let shown = |count: usize| {
        let pods: Vec<Pod> = (0..count).rev().map(pod).collect();
        let (title, rows) = used_by_section(&pods.iter().collect::<Vec<_>>());
        assert_eq!(title, "Used by");
        rows
    };
    assert_eq!(shown(0), [row("", "  no pod right now")]);
    assert_eq!(shown(2), [row("", "  web-00[2J"), row("", "  web-01[2J")]);
    let twenty = shown(20);
    assert_eq!((twenty.len(), &twenty[19]), (20, &row("", "  web-19[2J")));
    let more = shown(32);
    assert_eq!((more.len(), &more[19]), (21, &row("", "  web-19[2J")));
    assert_eq!(more[20], row("", "  +12 more"));
}

#[test]
fn a_huge_old_class_is_held_cut_keeps_what_it_hides_and_its_row_says_it_was_cut() {
    let class = format!("fast\u{200b}{}", "x".repeat(5000));
    let claim: PersistentVolumeClaim = from_value(json!({"metadata": {
        "name": "data", "annotations": {crate::k8s::BETA_CLASS: class}
    }}))
    .unwrap();
    let held = whole(&claim);
    let kept = &held.metadata.annotations.as_ref().unwrap()[crate::k8s::BETA_CLASS];
    assert_eq!(kept.chars().count(), 401);
    let view = describe_pvc(&held, &[], now());
    let told = value(rows(&view, ""), "StorageClass");
    assert!(told.starts_with(r"fast\u{200b}x"), "{told}");
    assert!(told.ends_with('…'), "{told}");
    assert_eq!(told.chars().count(), 400);
}

#[test]
fn the_reference_of_an_hpa_cannot_imitate_another_group() {
    let told = |kind: &str| {
        let hpa: HorizontalPodAutoscaler = from_value(json!({"metadata": {"name": "h"}, "spec": {
            "maxReplicas": 2,
            "scaleTargetRef": {"apiVersion": "apps/v1", "kind": kind, "name": "web"}}}))
        .unwrap();
        value(rows(&describe_hpa(&hpa, &[], now()), ""), "Reference").to_owned()
    };
    assert_eq!(told("Deployment"), "Deployment/web");
    assert_eq!(told("Deployment.apps"), r#""Deployment.apps"/web"#);
}

#[test]
fn the_metrics_of_an_hpa_are_not_cut_before_a_hidden_character() {
    let metric = |name: &str| {
        json!({"type": "Resource", "resource": {"name": name,
        "target": {"type": "Utilization", "averageUtilization": 50}}})
    };
    let hpa: HorizontalPodAutoscaler = from_value(json!({"metadata": {"name": "h"}, "spec": {
        "maxReplicas": 2, "scaleTargetRef": {"kind": "Deployment", "name": "web"},
        "metrics": [metric(&"a".repeat(377)), metric("memory\u{200b}")]}}))
    .unwrap();
    let view = describe_hpa(&hpa, &[], now());
    let told = value(rows(&view, ""), "Metrics");
    assert!(told.ends_with("\nmemory\\u{200b}: <unknown>/50%"), "{told}");
    assert!(!told.contains('…'), "{told}");
}

#[test]
fn a_long_name_in_a_metric_of_an_hpa_keeps_its_value_and_the_other_metrics() {
    let told_of = |first: &str| metrics_told(&[first.to_owned(), "memory".to_owned()]);
    let unwrapped = |told: &str| -> Vec<String> {
        let metrics = told.split("\nmemory").map(|m| m.replace("\n  ", ""));
        metrics.collect()
    };
    let hidden = unwrapped(&told_of(&"\u{200b}".repeat(50)));
    let written = r"\u{200b}".repeat(50);
    assert_eq!(
        hidden,
        [
            format!("{written}: <unknown>/50%"),
            ": <unknown>/50%".into()
        ]
    );
    // A name that is cut says so, and its value still follows.
    let cut = unwrapped(&told_of(&"\u{200b}".repeat(51)));
    let kept = &written[..399];
    assert_eq!(
        cut,
        [format!("{kept}…: <unknown>/50%"), ": <unknown>/50%".into()]
    );
    assert_eq!(told_of("cpu"), "cpu: <unknown>/50%\nmemory: <unknown>/50%");
}

fn metrics_told(names: &[String]) -> String {
    let metric = |name: &String| {
        json!({"type": "Resource", "resource": {"name": name,
        "target": {"type": "Utilization", "averageUtilization": 50}}})
    };
    let metrics: Vec<_> = names.iter().map(metric).collect();
    let hpa: HorizontalPodAutoscaler = from_value(json!({"metadata": {"name": "h"}, "spec": {
        "maxReplicas": 2, "scaleTargetRef": {"kind": "Deployment", "name": "web"},
        "metrics": metrics}}))
    .unwrap();
    let view = describe_hpa(&hpa, &[], now());
    value(rows(&view, ""), "Metrics").to_owned()
}

// The API server takes a space in the name of a resource (server dry-run on kind-k8rs).
#[test]
fn a_metric_that_goes_on_never_reads_as_the_next_metric() {
    let told = metrics_told(&[format!("cpu: 5%/50%{}memory", " ".repeat(51))]);
    let lines: Vec<&str> = told.split('\n').collect();
    assert_eq!(lines.len(), 2, "{told}");
    assert!(lines[1].starts_with("  "), "{told:?}");
}

// The row is not cleaned as a whole, so a new line or an escape of a name must not reach it.
#[test]
fn a_metric_name_cannot_start_a_line_or_send_an_escape() {
    let told = metrics_told(&["cpu\nmemory\x1b[2J".to_owned()]);
    assert_eq!(told, r"cpu\u{a}memory\u{1b}[2J: <unknown>/50%");
}

#[test]
fn two_metrics_that_differ_in_spaces_where_the_line_ends_are_told_apart() {
    let name = |gap: usize| format!("{}{}{}", "x".repeat(30), " ".repeat(gap), "y".repeat(40));
    // A space at the end of a line is not seen.
    let seen = |gap| -> Vec<String> {
        let told = metrics_told(&[name(gap)]);
        told.split('\n').map(|l| l.trim_end().to_owned()).collect()
    };
    assert_ne!(seen(1), seen(2));
}

#[test]
fn the_metrics_of_an_hpa_end_after_twenty_and_count_the_rest() {
    let names: Vec<String> = (0..25).map(|i| format!("m{i}")).collect();
    let told = metrics_told(&names);
    let lines: Vec<&str> = told.split('\n').collect();
    assert_eq!(lines.len(), 21, "{told}");
    assert_eq!(lines[19], "m19: <unknown>/50%");
    assert_eq!(lines[20], "+5 more");
    assert_eq!(metrics_told(&names[..20]).split('\n').count(), 20);
}

#[test]
fn a_row_cut_after_other_text_says_that_it_was_cut() {
    let pod_of = |image: String| {
        let mut pod = fixture("web");
        pod.spec.as_mut().unwrap().containers[0].image = Some(image);
        describe_pod(&pod, &[], now())
    };
    let template_of = |image: String| {
        let mut obj = workload("Deployment", json!({}), json!({}));
        obj["spec"]["template"]["spec"]["containers"][0]["image"] = json!(image);
        describe_deployment(&from_value(obj).unwrap(), &[], now())
    };
    let ingress: Ingress = from_value(json!({"metadata": {"name": "i"}, "spec": {"rules": [
        {"host": "h", "http": {"paths": [{"path": "/", "pathType": "Prefix", "backend":
            {"resource": {"kind": "Bucket", "name": "a".repeat(450)}}}]}}]}}))
    .unwrap();
    let cut = [
        ("pod, cut image", pod_of("a".repeat(450)), "Containers"),
        ("pod, whole image", pod_of("a".repeat(395)), "Containers"),
        ("template", template_of("a".repeat(450)), "Pod template"),
        (
            "ingress rule",
            describe_ingress(&ingress, &[], now()),
            "Rules",
        ),
    ];
    let unmarked: Vec<&str> = cut
        .iter()
        .filter(|(_, view, section)| {
            let told = &rows(view, section)[0].1;
            !(told.ends_with('…') && told.chars().count() == 400)
        })
        .map(|(what, ..)| *what)
        .collect();
    assert!(unmarked.is_empty(), "cut without a mark: {unmarked:?}");
    let whole = template_of("a".repeat(380));
    let whole = &rows(&whole, "Pod template")[0].1;
    assert_eq!(whole, &format!("  Container   web   {}", "a".repeat(380)));
}

// Every value here is cut before `row` sees it, or is drawn without `row`.
fn values_of(n: usize) -> Vec<(&'static str, String)> {
    let long = "a".repeat(n);
    let mut deployment = workload("Deployment", json!({}), json!({}));
    deployment["metadata"]["labels"] = json!({"k": long});
    let deployment = describe_deployment(&from_value(deployment).unwrap(), &[], now());
    let service: Service = from_value(json!({"metadata": {"name": long}, "spec": {
        "type": "ExternalName", "selector": {"k": long}, "externalName": long}}))
    .unwrap();
    let event: Event = from_value(json!({"metadata": {"name": "e"}, "type": long,
        "reason": long, "source": {"component": long}, "message": long}))
    .unwrap();
    let service = describe_service(&service, &[event], now());
    let mut daemonset = workload("DaemonSet", json!({}), json!({}));
    daemonset["spec"]["template"]["spec"]["nodeSelector"] = json!({"k": long});
    let daemonset = describe_daemonset(&from_value(daemonset).unwrap(), &[], now());
    let mut pod = fixture("web");
    pod.metadata.name = Some(long.clone());
    let node: Node = from_value(json!({
        "metadata": {"name": long, "labels": {format!("node-role.kubernetes.io/{long}"): ""}},
        "spec": {"taints": [{"key": "k", "value": long, "effect": "NoSchedule"}]},
        "status": {"addresses": [{"type": "InternalIP", "address": long}]}}))
    .unwrap();
    let node = describe_node(&node, None, &[], now());
    let told = |view: &Describe, key: &str| value(rows(view, ""), key).to_owned();
    let e = &service.events[0];
    vec![
        ("labels", told(&deployment, "Labels")),
        ("selector of a Service", told(&service, "Selector")),
        ("external IP", told(&service, "External IP")),
        ("node selector", told(&daemonset, "Node selector")),
        ("roles", told(&node, "Roles")),
        ("taints", told(&node, "Taints")),
        ("addresses", told(&node, "Addresses")),
        ("title of a Service", service.title.clone()),
        ("title of a pod", describe_pod(&pod, &[], now()).title),
        ("title of a node", node.title.clone()),
        ("type of an event", e.kind.clone()),
        ("reason of an event", e.reason.clone()),
        ("source of an event", e.from.clone()),
        ("message of an event", e.message.clone()),
    ]
}

#[test]
fn a_cut_value_of_a_describe_view_ends_in_a_mark() {
    let is_marked = |text: &str| text.ends_with('…') && text.chars().count() == 400;
    let unmarked: Vec<_> = values_of(450)
        .into_iter()
        .filter(|(_, text)| !is_marked(text))
        .map(|(what, _)| what)
        .collect();
    assert!(unmarked.is_empty(), "cut without a mark: {unmarked:?}");
    for (what, text) in values_of(370) {
        assert!(text.contains(&"a".repeat(370)), "{what}: {text}");
        assert!(!text.contains('…'), "{what}: {text}");
    }
    let whole = values_of(398).remove(0).1;
    assert_eq!(whole, format!("k={}", "a".repeat(398)));
}

// `is_cut` cannot tell our own mark from one the message had, and digits before it can be a
// password: so an address cut inside its port is hidden too.
#[test]
fn digits_before_a_mark_are_hidden_as_a_password_that_was_cut() {
    let start = "a".repeat(400 - 1 - " http://10.0.0.1:80".len());
    let port = format!("{start} http://10.0.0.1:8080/x");
    for (message, end) in [
        ("dial http://user:1234…", "dial http://…"),
        ("dial http://user:dummy…", "dial http://…"),
        (
            "at http://a:12… 34@nas.example/x no",
            "at http://…@nas.example/x no",
        ),
        (&port, "a http://…"),
    ] {
        let kept = slim_event_saying_cut(&event_saying(message));
        let shown = &event_rows(&[kept], now())[0].message;
        assert!(shown.ends_with(end), "{shown}");
    }
}

// Cleaning after a cut can make a text shorter, so the row alone would not see that it was cut.
#[test]
fn a_value_that_gets_shorter_when_it_is_cleaned_is_still_marked() {
    let family = format!("{}👨\u{200d}👩\u{200d}👧tail", "a".repeat(396));
    let hidden = format!("{}{}", "\u{200b}".repeat(300), "a".repeat(200));
    let mut pod = fixture("web");
    pod.metadata.annotations = Some(
        [
            ("k".to_owned(), family.clone()),
            (BETA_CLASS.to_owned(), hidden),
        ]
        .into(),
    );
    trim_meta(&mut pod.metadata);
    let view = describe_pod(&pod, &[], now());
    let notes = rows(&view, "").iter().filter(|(k, _)| k == "Annotation");
    let mut told: Vec<(&str, String)> = notes.map(|(_, v)| ("annotation", v.clone())).collect();
    assert_eq!(told.len(), 2);
    let status = json!({"conditions": [{"type": family, "status": "True"}]});
    let obj = workload("Deployment", json!({}), status);
    let view = describe_deployment(&from_value(obj).unwrap(), &[], now());
    told.push(("condition", rows(&view, "Conditions")[0].1.clone()));
    let unmarked: Vec<_> = told.iter().filter(|(_, v)| !v.ends_with('…')).collect();
    assert!(unmarked.is_empty(), "cut without a mark: {unmarked:?}");
}

#[test]
fn a_condition_that_is_not_known_is_neither_good_nor_bad() {
    let own = |status: &str| json!([{"type": "example.com/gate", "status": status, "reason": "Set", "message": "as it is"}]);
    let first = |d: &Describe| flat(&rows(d, "Conditions")[0].1);
    for status in ["True", "False", "Unknown"] {
        let want = format!("· example.com/gate  {status} · as it is");
        let with = json!({"conditions": own(status)});
        let deployment = from_value(workload("Deployment", json!({}), with.clone())).unwrap();
        assert_eq!(first(&describe_deployment(&deployment, &[], now())), want);
        let mut job: Job = read("jobs/broken-job");
        job.status.as_mut().unwrap().conditions = from_value(own(status)).unwrap();
        assert_eq!(first(&describe_job(&job, None, &[], now())), want);
        let mut pvc = claim("data");
        pvc.status.as_mut().unwrap().conditions = from_value(own(status)).unwrap();
        assert_eq!(first(&describe_pvc(&pvc, &[], now())), want);
        let mut pod = fixture("web");
        pod.status.as_mut().unwrap().conditions = from_value(own(status)).unwrap();
        assert_eq!(first(&describe_pod(&pod, &[], now())), want);
        // A gate of the pod itself keeps it from being ready until it is True.
        pod.spec.as_mut().unwrap().readiness_gates =
            from_value(json!([{"conditionType": "example.com/gate"}])).unwrap();
        let gate = first(&describe_pod(&pod, &[], now()));
        if status == "True" {
            assert_eq!(gate, want);
        } else {
            assert_eq!(gate, "× example.com/gate  as it is");
        }
    }
    let mut pod = fixture("web");
    pod.status.as_mut().unwrap().conditions =
        from_value(json!([{"type": "Own", "status": "True"}])).unwrap();
    assert_eq!(first(&describe_pod(&pod, &[], now())), "· Own  True");
}

#[test]
fn a_paused_deployment_has_no_bad_mark() {
    let shown = |status: &str, reason: &str| {
        let conditions = json!({"conditions": [{"type": "Progressing", "status": status,
            "reason": reason, "message": "Deployment is paused"}]});
        let obj = from_value(workload("Deployment", json!({"paused": true}), conditions)).unwrap();
        flat(&rows(&describe_deployment(&obj, &[], now()), "Conditions")[0].1)
    };
    let paused = shown("Unknown", "DeploymentPaused");
    assert_eq!(paused, "· Progressing  Unknown · Deployment is paused");
    assert!(shown("Unknown", "DeploymentResumed").starts_with('·'));
    assert!(shown("Unknown", "Other").starts_with('×'));
    assert!(shown("False", "ProgressDeadlineExceeded").starts_with('×'));
}

#[test]
fn an_hpa_at_rest_has_no_bad_mark() {
    let shown = |kind: &str, status: &str, reason: &str| {
        let hpa = from_value(json!({
            "metadata": {"name": "web", "namespace": "lab"},
            "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "web"}, "maxReplicas": 2},
            "status": {"desiredReplicas": 1, "conditions": [
                {"type": kind, "status": status, "reason": reason, "message": "as it is"}]}
        }))
        .unwrap();
        flat(&rows(&describe_hpa(&hpa, &[], now()), "Conditions")[0].1)
    };
    let least = shown("ScalingLimited", "True", "TooFewReplicas");
    assert_eq!(least, "· ScalingLimited  True · as it is");
    for step in ["ScaleUpLimit", "ScaleDownLimit"] {
        assert!(shown("ScalingLimited", "True", step).starts_with('·'));
    }
    let off = shown("ScalingActive", "False", "ScalingDisabled");
    assert_eq!(off, "· ScalingActive  False · as it is");
    assert!(shown("ScalingLimited", "True", "TooManyReplicas").starts_with('×'));
    assert!(shown("ScalingActive", "False", "FailedGetResourceMetric").starts_with('×'));
}

#[test]
fn a_pod_that_completed_has_no_bad_mark() {
    let shown = |phase: &str, reason: &str| {
        let mut pod = fixture("web");
        let status = pod.status.as_mut().unwrap();
        status.phase = Some(phase.into());
        status.conditions = from_value(json!([
            {"type": "PodReadyToStartContainers", "status": "False",
             "reason": "PodSandboxNotReady", "message": "pod sandbox is not ready"},
            {"type": "Initialized", "status": "True", "reason": reason},
            {"type": "Ready", "status": "False", "reason": reason},
            {"type": "DisruptionTarget", "status": "True", "message": "evicting"}]))
        .unwrap();
        let d = describe_pod(&pod, &[], now());
        let all = rows(&d, "Conditions").iter();
        all.map(|(_, v)| flat(v).trim().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        shown("Succeeded", "PodCompleted"),
        [
            "✓ Initialized",
            "· PodReadyToStartContainers  False · pod sandbox is not ready",
            "· Ready  False · PodCompleted",
            "× DisruptionTarget  evicting",
        ]
    );
    assert_eq!(shown("Failed", "PodFailed")[2], "× Ready  PodFailed");
}

// The marks of a pod that started one minute ago, with `changes` by JSON pointer.
fn unready_marks(changes: Value) -> Vec<char> {
    unready_marks_with(changes, &[])
}

fn unready_marks_with(changes: Value, events: &[Event]) -> Vec<char> {
    let now: Timestamp = "2026-12-31T12:00:00Z".parse().unwrap();
    let mut pod = serde_json::to_value(fixture("web")).unwrap();
    pod["metadata"]["creationTimestamp"] = json!("2026-12-31T11:59:00Z");
    let gone =
        |kind: &str| json!({"type": kind, "status": "False", "reason": "ContainersNotReady"});
    pod["status"]["startTime"] = json!("2026-12-31T11:59:00Z");
    pod["status"]["conditions"] = json!([gone("PodScheduled"), gone("Ready"),
        {"type": "DisruptionTarget", "status": "True"}]);
    for (path, value) in changes.as_object().unwrap() {
        *pod.pointer_mut(path).unwrap() = value.clone();
    }
    let d = describe_pod(&from_value(pod).unwrap(), events, now);
    let marks = rows(&d, "Conditions").iter();
    marks
        .map(|(_, v)| v.trim().chars().next().unwrap())
        .collect()
}

#[test]
fn only_a_pod_that_starts_without_a_problem_is_allowed_to_be_unready() {
    assert_eq!(unready_marks(json!({})), ['×', '·', '×']);
    let five_minutes = |at: &str| unready_marks(json!({"/status/startTime": at}))[1];
    assert_eq!(five_minutes("2026-12-31T11:55:01Z"), '·');
    assert_eq!(five_minutes("2026-12-31T11:55:00Z"), '×');
    let unknown = json!({"/status/conditions/1/status": "Unknown"});
    assert_eq!(unready_marks(unknown)[1], '×');
    let restarted = json!({"/status/containerStatuses/0/restartCount": 1});
    assert_eq!(unready_marks(restarted)[1], '×');
    for phase in ["Failed", "Unknown", "Odd"] {
        assert_eq!(
            unready_marks(json!({"/status/phase": phase}))[1],
            '×',
            "{phase}"
        );
    }
    let broken = json!({"/status/containerStatuses/0/state":
        {"waiting": {"reason": "CreateContainerConfigError", "message": "no such ConfigMap"}}});
    assert_eq!(unready_marks(broken)[1], '×');
    // Problems has a row for it.
    let uid = fixture("web").metadata.uid;
    let probe: Event = from_value(
        json!({"metadata": {}, "reason": "Unhealthy", "type": "Warning",
        "message": "Readiness probe failed: refused", "lastTimestamp": "2026-12-31T11:59:30Z",
        "involvedObject": {"kind": "Pod", "name": "web", "namespace": "lab", "uid": uid}}),
    )
    .unwrap();
    assert_eq!(unready_marks_with(json!({}), &[probe])[1], '×');
}
