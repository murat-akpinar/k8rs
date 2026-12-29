use super::*;
use crate::describe::LAST_APPLIED;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::serde_json::{self, from_value, json};

const LINE_CAP: usize = 4096;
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
    let lines: Vec<&str> = doc.lines.iter().map(|l| l.text.as_str()).collect();
    lines.join("\n")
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
            .all(|l| l.text.len() <= LINE_CAP && !l.text.contains('\u{1b}'))
    );
    let cut: Vec<usize> = doc.lines.iter().filter_map(|l| l.cut_from).collect();
    assert_eq!(cut, [r#"    k: "\e[31m""#.len() + 10_000]);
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

fn settings() -> ConfigMap {
    let path = format!(
        "{}/tests/fixtures/configmaps/app-settings.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn a_configmap_hides_its_values_and_the_annotation_that_repeats_them() {
    let doc = yaml_doc::<ConfigMap, false>(&settings());
    let all = text(&doc);
    for gone in [SECRET, LAST_APPLIED, "managedFields"] {
        assert!(!all.contains(gone), "{gone} in {all}");
    }
    assert!(all.contains("greeting:") && all.contains(HIDDEN) && doc.hidden);
    let shown = text(&yaml_doc::<ConfigMap, true>(&settings()));
    assert!(shown.contains(&format!("greeting: {SECRET}")), "{shown}");
}

#[test]
fn a_binary_value_is_hidden_and_an_empty_configmap_has_nothing_to_reveal() {
    let cm: ConfigMap = from_value(json!({"binaryData": {"logo": "AAECAwQF"}})).unwrap();
    let all = text(&yaml_doc::<ConfigMap, false>(&cm));
    assert!(
        !all.contains("AAECAwQF") && all.contains("logo: hidden+v+reveals"),
        "{all}"
    );
    assert!(text(&yaml_doc::<ConfigMap, true>(&cm)).contains("AAECAwQF"));
    assert!(!yaml_doc::<ConfigMap, false>(&ConfigMap::default()).hidden);
}

#[test]
fn volume_settings_are_hidden_until_revealed_and_their_keys_stay() {
    let class: StorageClass = from_value(
        json!({"provisioner": "p", "parameters": {"userKey": SECRET}, "mountOptions": [SECRET]}),
    )
    .unwrap();
    let volume: PersistentVolume = from_value(json!({"spec": {
        "mountOptions": [format!("password={SECRET}")],
        "csi": {"driver": "d", "volumeHandle": "h", "volumeAttributes": {"attrKey": SECRET}},
        "flexVolume": {"driver": "d", "options": {"flexKey": SECRET}}
    }}))
    .unwrap();
    let hidden = [
        text(&yaml_doc::<StorageClass, false>(&class)),
        text(&yaml_doc::<PersistentVolume, false>(&volume)),
    ]
    .join("\n");
    assert!(!hidden.contains(SECRET), "{hidden}");
    assert_eq!(hidden.matches(HIDDEN).count(), 5, "{hidden}");
    for key in ["userKey", "attrKey", "flexKey", "volumeHandle: h"] {
        assert!(hidden.contains(key), "{key} in {hidden}");
    }
    let shown = text(&yaml_doc::<StorageClass, true>(&class));
    assert_eq!(shown.matches(SECRET).count(), 2, "{shown}");
    let shown = text(&yaml_doc::<PersistentVolume, true>(&volume));
    assert_eq!(shown.matches(SECRET).count(), 3, "{shown}");
}

#[test]
fn a_pod_specs_volume_settings_are_hidden_until_revealed_and_their_keys_stay() {
    let spec = json!({
        "containers": [{"name": "c", "env": [{"name": "A", "value": SECRET}]}],
        "volumes": [
            {"name": "inline", "csi": {"driver": "d", "volumeAttributes": {"attrKey": SECRET}}},
            {"name": "flex", "flexVolume": {"driver": "d", "options": {"flexKey": SECRET}}},
            {"name": "bare", "csi": {"driver": "bare-driver"}}
        ]
    });
    let pod: Pod = from_value(json!({"spec": spec.clone()})).unwrap();
    let deployment: Deployment =
        from_value(json!({"spec": {"selector": {}, "template": {"spec": spec}}})).unwrap();
    for (hidden, shown) in [
        (yaml_doc::<_, false>(&pod), yaml_doc::<_, true>(&pod)),
        (
            yaml_doc::<_, false>(&deployment),
            yaml_doc::<_, true>(&deployment),
        ),
    ] {
        let all = text(&hidden);
        assert!(!all.contains(SECRET) && hidden.hidden, "{all}");
        assert_eq!(all.matches(HIDDEN).count(), 3, "{all}");
        for kept in ["attrKey", "flexKey", "driver: bare-driver"] {
            assert!(all.contains(kept), "{kept} in {all}");
        }
        assert_eq!(text(&shown).matches(SECRET).count(), 3, "{}", text(&shown));
    }
}

#[test]
fn http_header_values_and_the_git_address_are_hidden_until_revealed() {
    const HANDLERS: usize = 5;
    let get = |name: String| json!({"httpGet": {"port": 80, "httpHeaders": [{"name": name, "value": SECRET}]}});
    let container = |c: &str| {
        json!({
            "name": c,
            "livenessProbe": get(format!("{c}-live")),
            "readinessProbe": get(format!("{c}-ready")),
            "startupProbe": get(format!("{c}-startup")),
            "lifecycle": {"postStart": get(format!("{c}-post")), "preStop": get(format!("{c}-pre"))}
        })
    };
    let git = json!([{"name": "src", "gitRepo": {
        "repository": format!("https://user:{SECRET}@git.example/x"),
        "revision": "rev-1", "directory": "dir-1"
    }}]);
    let pod: Pod = from_value(json!({"spec": {
        "containers": [container("main")],
        "initContainers": [container("init")],
        "ephemeralContainers": [container("debug")],
        "volumes": git.clone()
    }}))
    .unwrap();
    let deployment: Deployment = from_value(json!({"spec": {"selector": {}, "template": {"spec": {
        "containers": [{"name": "c", "livenessProbe": get("main-live".into())}],
        "volumes": git
    }}}}))
    .unwrap();
    fn check<K: Shown>(obj: &K, values: usize, names: &[String]) {
        let hidden = yaml_doc::<K, false>(obj);
        let all = text(&hidden);
        assert!(!all.contains(SECRET) && hidden.hidden, "{all}");
        assert!(!all.contains("git.example"), "{all}");
        assert_eq!(all.matches(HIDDEN).count(), values, "{all}");
        for kept in names.iter().map(String::as_str).chain(["rev-1", "dir-1"]) {
            assert!(all.contains(kept), "{kept} in {all}");
        }
        let shown = text(&yaml_doc::<K, true>(obj));
        assert_eq!(shown.matches(SECRET).count(), values, "{shown}");
    }
    let names: Vec<String> = ["main", "init", "debug"]
        .iter()
        .flat_map(|c| ["live", "ready", "startup", "post", "pre"].map(|h| format!("{c}-{h}")))
        .collect();
    check(&pod, 3 * HANDLERS + 1, &names);
    check(&deployment, 2, &names[..1]);
}

#[test]
fn the_query_of_an_http_path_is_hidden_until_revealed_and_the_path_stays() {
    let query = format!("/health?a=1?token={SECRET}");
    let of = |field: &str, path: &str| -> Pod {
        let get = json!({"httpGet": {"port": 80, "path": path}});
        let container = match field {
            "preStop" => json!({"name": "c", "lifecycle": {field: get}}),
            _ => json!({"name": "c", field: get}),
        };
        from_value(json!({"spec": {"containers": [container]}})).unwrap()
    };
    for field in ["livenessProbe", "preStop"] {
        let hidden = yaml_doc::<Pod, false>(&of(field, &query));
        let all = text(&hidden);
        assert!(all.contains(&format!("/health?{HIDDEN}")), "{all}");
        assert!(!all.contains(SECRET) && !all.contains("a=1"), "{all}");
        assert!(hidden.hidden);
        let shown = text(&yaml_doc::<Pod, true>(&of(field, &query)));
        assert!(shown.contains(&query), "{shown}");

        let plain = yaml_doc::<Pod, false>(&of(field, "/healthz"));
        assert!(text(&plain).contains("path: /healthz") && !plain.hidden);
    }
}

#[test]
fn the_query_and_command_in_a_container_status_message_are_hidden_until_revealed() {
    let message = format!("Get \"http://a/x?t={SECRET}\": eof; exec: \"p {SECRET}\": not found");
    for list in [
        "initContainerStatuses",
        "containerStatuses",
        "ephemeralContainerStatuses",
    ] {
        for (field, state) in [
            ("state", json!({"waiting": {"message": message}})),
            (
                "lastState",
                json!({"terminated": {"exitCode": 1, "message": message}}),
            ),
        ] {
            let status = json!({"name": "c", "image": "i", "imageID": "", "ready": false,
                "restartCount": 0, field: state});
            let mut pod = pod();
            pod.spec = None;
            pod.metadata.annotations = None;
            pod.status = Some(from_value(json!({list: [status]})).unwrap());
            let doc = yaml_doc::<Pod, false>(&pod);
            let all = text(&doc);
            assert!(all.contains(&format!("http://a/x?{HIDDEN}")), "{all}");
            assert!(
                all.contains(&format!("exec: \\\"{HIDDEN}\\\": not found")),
                "{all}"
            );
            assert!(all.contains(": eof") && !all.contains(SECRET) && doc.hidden);
            let shown = text(&yaml_doc::<Pod, true>(&pod));
            assert!(shown.contains(SECRET), "{shown}");
        }
    }
}

#[test]
fn a_copy_of_the_object_in_another_tools_annotation_is_hidden_too() {
    let copy = format!("{{\"apiVersion\":\"v1\",\"data\":{{\"greeting\":\"{SECRET}\"}}}}");
    let mut cm = settings();
    cm.metadata.annotations = Some(
        [
            ("kapp.k14s.io/original".to_owned(), copy.clone()),
            ("kapp.k14s.io/original-diff".to_owned(), SECRET.to_owned()),
            (
                "kapp.k14s.io/original-diff-full".to_owned(),
                SECRET.to_owned(),
            ),
            (
                "objectset.rio.cattle.io/applied".to_owned(),
                SECRET.to_owned(),
            ),
            ("example.com/backup".to_owned(), format!(" {copy}")),
            ("team".to_owned(), "core".to_owned()),
        ]
        .into(),
    );
    let doc = yaml_doc::<ConfigMap, false>(&cm);
    assert!(!text(&doc).contains(SECRET), "{}", text(&doc));
    assert!(text(&doc).contains("team: core") && doc.hidden);
    let shown = text(&yaml_doc::<ConfigMap, true>(&cm));
    assert_eq!(shown.matches(SECRET).count(), 6, "{shown}");
    let kept = crate::k8s::ConfigMapKeys::of(&cm)
        .metadata
        .annotations
        .unwrap();
    assert_eq!(kept.keys().collect::<Vec<_>>(), ["team"]);
}

fn check_annotation_hidden_until_revealed(key: &str, value: &str) {
    let mut cm = settings();
    cm.data = None;
    cm.metadata.annotations = Some(
        [
            (key.to_owned(), value.to_owned()),
            ("team".to_owned(), "core".to_owned()),
        ]
        .into(),
    );
    let value = &value.replace('"', "\\\""); // as YAML writes it
    let hidden = yaml_doc::<ConfigMap, false>(&cm);
    let all = text(&hidden);
    assert!(!all.contains(key) && !all.contains(value), "{all}");
    assert!(all.contains("team: core") && hidden.hidden, "{all}");
    let shown = text(&yaml_doc::<ConfigMap, true>(&cm));
    assert!(shown.contains(key) && shown.contains(value), "{shown}");
}

#[test]
fn the_command_that_kubectl_record_writes_is_hidden_until_revealed() {
    let command = format!("kubectl set env deploy/web PASSWORD={SECRET} --record=true");
    check_annotation_hidden_until_revealed("kubernetes.io/change-cause", &command);
}

#[test]
fn the_zipped_copy_of_the_banzai_cloud_operators_is_hidden_until_revealed() {
    check_annotation_hidden_until_revealed("banzaicloud.com/last-applied", "UEsDBBQACAAIAAAA");
}

#[test]
fn a_compressed_copy_under_a_key_of_the_operators_own_is_hidden_until_revealed() {
    for copy in ["UEsDBBQACAAIAAAA", "H4sIAAAAAAAA/6tW"] {
        check_annotation_hidden_until_revealed("example.com/last-seen", copy);
    }
}

#[test]
fn the_copy_that_a_kopf_operator_keeps_is_hidden_until_revealed() {
    let data = format!("{{\"data\":{{\"greeting\":\"{SECRET}\"}}}}");
    for key in [
        "kopf.zalando.org/last-handled-configuration",
        "kopf.zalando.org/last-handled-configuration-ofDRS",
        "example.com/last-handled-configuration",
        "database-operator.platform.example.com/last-handled-conf-a.A3qw",
        "database-operator.platform.example.com/last-handled-confi-Fut6wg",
    ] {
        check_annotation_hidden_until_revealed(key, &data);
    }
    let spec = format!("{{\"spec\":{{\"password\":\"{SECRET}\"}}}}");
    check_annotation_hidden_until_revealed("example.com/state", &spec);
}

#[test]
fn the_containers_that_cloudnativepg_and_istio_repeat_are_hidden_until_revealed() {
    let list = format!("[{{\"name\":\"a\",\"env\":[{{\"name\":\"A\",\"value\":\"{SECRET}\"}}]}}]");
    let pod_spec = format!("{{\"volumes\":[],\"containers\":{list}}}");
    check_annotation_hidden_until_revealed("cnpg.io/podSpec", &pod_spec);
    let overrides = format!("{{\"initContainers\":{list}}}");
    check_annotation_hidden_until_revealed("proxy.istio.io/overrides", &overrides);
    let spaced = overrides.replace("\":[{", "\": [ {");
    check_annotation_hidden_until_revealed("proxy.istio.io/overrides", &spaced);
    for part in ["env\":[{\"value", "httpHeaders\":[{\"value"] {
        let one = format!("{{\"container\":{{\"{part}\":\"{SECRET}\"}}]}}}}");
        check_annotation_hidden_until_revealed("example.com/template", &one);
    }
    for part in ["command", "args"] {
        let bare = format!("[{{\"name\":\"a\",\"{part}\":[\"x --token={SECRET}\"]}}]");
        check_annotation_hidden_until_revealed("example.com/init", &bare);
    }
}

#[test]
fn an_annotation_that_only_resembles_a_copy_stays() {
    let notes = json!({
        "example.com/archive": "see UEsDB",
        "example.com/note": "the \"spec\" is in the wiki",
        "example.com/ports": "{\"http\":80}",
        "sidecar.istio.io/status": "{\"containers\":[\"istio-proxy\"]}",
        "example.com/status": "{\"containers\": [\"istio-proxy\"]}",
        "last-handled": "monday"
    });
    let cm: ConfigMap = from_value(json!({"metadata": {"annotations": notes}})).unwrap();
    let doc = yaml_doc::<ConfigMap, false>(&cm);
    assert!(!doc.hidden, "{}", text(&doc));
}

#[test]
fn a_copy_in_a_gateways_infrastructure_annotations_is_hidden_until_revealed() {
    let gateway = |notes| -> DynamicObject {
        let spec = json!({"infrastructure": {"annotations": notes, "labels": {"a": "b"}}});
        from_value(json!({"metadata": {}, "spec": spec})).unwrap()
    };
    let mixed = gateway(json!({LAST_APPLIED: SECRET, "team": "core"}));
    let doc = yaml_doc::<DynamicObject, false>(&mixed);
    let all = text(&doc);
    assert!(doc.hidden && !all.contains(SECRET), "{all}");
    assert!(all.contains("team: <hidden · v reveals>"), "{all}");
    assert!(all.contains("a: b"), "a label is no annotation: {all}");
    let open = text(&yaml_doc::<DynamicObject, true>(&mixed));
    assert!(
        open.contains(LAST_APPLIED) && open.contains(SECRET),
        "{open}"
    );
    assert!(open.contains("team: core"), "{open}");

    let only = text(&yaml_doc::<DynamicObject, false>(&gateway(
        json!({LAST_APPLIED: SECRET}),
    )));
    assert!(!only.contains("annotations"), "{only}");
    assert!(only.contains("a: b"), "{only}");

    for harmless in [json!({}), json!(["x"])] {
        assert!(!yaml_doc::<DynamicObject, false>(&gateway(harmless)).hidden);
    }
}

#[test]
fn a_copy_of_the_object_in_an_inner_annotation_is_hidden_until_revealed() {
    let notes = json!({"annotations": {
        LAST_APPLIED: SECRET, "example.com/backup": format!("{{\"apiVersion\":\"v1\",\"x\":\"{SECRET}\"}}")
    }});
    let claim = json!({"containers": [], "volumes": [
        {"name": "scratch", "ephemeral": {"volumeClaimTemplate": {"metadata": notes.clone(), "spec": {}}}}
    ]});
    let pod: Pod = from_value(json!({"spec": claim.clone()})).unwrap();
    let spec = json!({"selector": {}, "template": {"metadata": notes.clone(), "spec": claim}});
    let deployment: Deployment = from_value(json!({"spec": spec.clone()})).unwrap();
    let daemon: DaemonSet = from_value(json!({"spec": spec.clone()})).unwrap();
    let job: Job = from_value(json!({"spec": spec.clone()})).unwrap();
    let stateful: StatefulSet = from_value(json!({"spec": {
        "selector": {}, "serviceName": "db", "template": {"metadata": notes.clone()},
        "volumeClaimTemplates": [{"metadata": notes.clone()}]
    }}))
    .unwrap();
    let cron: CronJob = from_value(json!({"spec": {
        "schedule": "* * * * *", "jobTemplate": {"metadata": notes, "spec": spec}
    }}))
    .unwrap();
    fn check<K: Shown>(obj: &K, copies: usize) {
        let hidden = yaml_doc::<K, false>(obj);
        let all = text(&hidden);
        assert!(!all.contains(SECRET) && hidden.hidden, "{all}");
        assert!(!all.contains("annotations"), "{all}");
        let shown = text(&yaml_doc::<K, true>(obj));
        assert_eq!(shown.matches(SECRET).count(), copies, "{shown}");
    }
    check(&pod, 2);
    check(&deployment, 4);
    check(&daemon, 4);
    check(&job, 4);
    check(&stateful, 4);
    check(&cron, 6);
}

#[test]
fn a_tab_in_a_revealed_value_becomes_spaces_instead_of_vanishing() {
    let cm: ConfigMap =
        from_value(json!({"data": {"hosts": "127.0.0.1\tlocalhost\n10.0.0.5\tdb\n"}})).unwrap();
    let all = text(&yaml_doc::<ConfigMap, true>(&cm));
    assert!(all.contains("127.0.0.1    localhost"), "{all}");
}

#[test]
fn a_routes_header_and_query_values_are_hidden_until_revealed_in_every_place() {
    let pair = |name: &str| json!([{"name": name, "value": SECRET}]);
    let filters = json!([
        {"type": "RequestHeaderModifier", "requestHeaderModifier": {"set": pair("n1"), "add": pair("n2")}},
        {"type": "ResponseHeaderModifier", "responseHeaderModifier": {"set": pair("n3"), "add": pair("n4")}}]);
    // Without `apiVersion` and `kind`: the values are found by path.
    let route: DynamicObject = from_value(json!({
        "metadata": {"name": "web", "annotations": {LAST_APPLIED: SECRET}},
        "spec": {"rules": [{
            "matches": [{"path": {"value": "/api"}, "headers": pair("n5"), "queryParams": pair("n6")}],
            "filters": filters,
            "backendRefs": [{"name": "web", "filters": filters}]}]}}))
    .unwrap();
    let doc = yaml_doc::<DynamicObject, false>(&route);
    let all = text(&doc);
    assert!(doc.hidden && !all.contains(SECRET), "{all}");
    assert_eq!(all.matches(HIDDEN).count(), 10, "{all}");
    assert!(
        all.contains("name: n6") && all.contains("value: /api"),
        "{all}"
    );
    let open = text(&yaml_doc::<DynamicObject, true>(&route));
    assert_eq!(open.matches(SECRET).count(), 11, "{open}");
}

#[test]
fn a_gateway_keeps_its_kind_in_yaml_and_an_odd_spec_does_not_panic() {
    let gateway: DynamicObject = from_value(json!({
        "apiVersion": "gateway.networking.k8s.io/v1", "kind": "Gateway",
        "metadata": {"name": "front"}, "spec": {"gatewayClassName": "c"}}))
    .unwrap();
    let doc = yaml_doc::<DynamicObject, false>(&gateway);
    assert!(!doc.hidden);
    let all = text(&doc);
    assert!(
        all.contains("kind: Gateway") && all.contains("gatewayClassName: c"),
        "{all}"
    );
    for spec in [
        json!(null),
        json!([1]),
        json!({"rules": [1, {"matches": "x", "filters": {}}]}),
    ] {
        let odd: DynamicObject = from_value(json!({"metadata": {}, "spec": spec})).unwrap();
        assert!(!yaml_doc::<DynamicObject, false>(&odd).hidden);
    }
}

#[test]
fn a_listeners_tls_options_and_the_query_of_a_new_path_are_hidden_until_revealed() {
    let filters = json!([
        {"requestRedirect": {"path": {"replaceFullPath": format!("/cb?t={SECRET}")}}},
        {"urlRewrite": {"path": {"replacePrefixMatch": format!("/new?t={SECRET}")}}},
        {"urlRewrite": {"path": {"replacePrefixMatch": "/plain"}}}]);
    let object: DynamicObject = from_value(json!({"metadata": {}, "spec": {
        "listeners": [{"tls": {"options": {"example.com/key": SECRET}}}],
        "rules": [{"filters": filters, "backendRefs": [{"filters": filters}]}]}}))
    .unwrap();
    let doc = yaml_doc::<DynamicObject, false>(&object);
    let all = text(&doc);
    assert!(doc.hidden && !all.contains(SECRET), "{all}");
    assert_eq!(all.matches(HIDDEN).count(), 5, "{all}");
    for kept in ["example.com/key", "/cb?", "/new?", "/plain"] {
        assert!(all.contains(kept), "{kept}: {all}");
    }
    let open = text(&yaml_doc::<DynamicObject, true>(&object));
    assert_eq!(open.matches(SECRET).count(), 5);
}

const ADDRESS: &str = "http://a/h?token=dummy";

fn check_messages<K: Shown + k8s_openapi::serde::de::DeserializeOwned>(
    object: serde_json::Value,
    messages: usize,
) {
    let obj: K = from_value(object).unwrap();
    let doc = yaml_doc::<K, false>(&obj);
    let all = text(&doc);
    assert!(doc.hidden && !all.contains("token=dummy"), "{all}");
    let masked = format!("http://a/h?{HIDDEN}");
    assert_eq!(all.matches(&masked).count(), messages, "{all}");
    assert!(all.contains(" said no"), "{all}");
    let open = text(&yaml_doc::<K, true>(&obj));
    assert_eq!(open.matches(ADDRESS).count(), messages, "{open}");
}

#[test]
fn the_query_of_an_address_in_a_condition_is_hidden_until_revealed() {
    let message = format!("{ADDRESS} said no");
    let conditions = json!([{"type": "T", "status": "False", "reason": "R", "message": message,
        "lastTransitionTime": "2026-12-24T00:00:00Z"}]);
    let status = json!({"conditions": conditions});
    let object = json!({"metadata": {"name": "o"}, "status": status});
    check_messages::<Node>(object.clone(), 1);
    check_messages::<Service>(object.clone(), 1);
    check_messages::<Job>(object.clone(), 1);
    check_messages::<HorizontalPodAutoscaler>(object, 1);
    let workload = json!({"spec": {"selector": {}, "template": {}},
        "status": {"replicas": 1, "currentNumberScheduled": 1, "desiredNumberScheduled": 1,
            "numberMisscheduled": 0, "numberReady": 0, "conditions": conditions}});
    check_messages::<Deployment>(workload.clone(), 1);
    check_messages::<StatefulSet>(workload.clone(), 1);
    check_messages::<DaemonSet>(workload, 1);

    let health = json!({"healthConditions": [{"reason": "R", "status": "S", "message": message}]});
    let claim = json!({"status": {"conditions": conditions, "healthStatus": health}});
    check_messages::<PersistentVolumeClaim>(claim, 2);
    check_messages::<PersistentVolume>(json!({"status": {"message": message}}), 1);
    let mut volume = health;
    volume["name"] = "v".into();
    let device = json!({"name": "d", "resources": [{"resourceID": "r", "message": message}]});
    let container = json!({"name": "c", "image": "i", "imageID": "", "ready": false,
        "restartCount": 0, "allocatedResourcesStatus": [device]});
    let pod = json!({"status": {"message": message, "conditions": conditions,
        "volumeHealth": [volume], "containerStatuses": [container]}});
    check_messages::<Pod>(pod, 4);
}

#[test]
fn a_gateway_apis_condition_messages_are_hidden_without_a_spec_too() {
    let holder =
        json!({"conditions": [{"message": format!("{ADDRESS} said no")}, {"message": 1}, 2]});
    let mut status = holder.clone();
    (status["listeners"], status["parents"]) = (json!([holder]), json!([holder, "odd"]));
    check_messages::<DynamicObject>(json!({"metadata": {}, "status": status}), 3);
}

#[test]
fn a_workload_hides_its_env_and_its_condition_together() {
    let mut object = template_env("Deployment", json!({}));
    object["status"] = json!({"conditions": [
        {"type": "T", "status": "False", "message": ADDRESS}]});
    let all = text(&yaml_doc::<Deployment, false>(&from_value(object).unwrap()));
    assert!(!all.contains(SECRET) && !all.contains("dummy"), "{all}");
    assert_eq!(all.matches(HIDDEN).count(), 2, "{all}");
}

// The describe view keeps an object whose values are masked: its messages must not hold `HIDDEN`.
#[test]
fn masking_values_leaves_the_messages_to_the_describe_view() {
    let mut route: DynamicObject = from_value(json!({"metadata": {}, "spec": {},
        "status": {"conditions": [{"message": ADDRESS}]}}))
    .unwrap();
    route.mask_values();
    let kept = route.data.pointer("/status/conditions/0/message").unwrap();
    assert_eq!(kept, ADDRESS);
}

#[test]
fn commands_and_arguments_are_hidden_until_revealed() {
    let exec = || json!({"exec": {"command": ["check", format!("--token={SECRET}")]}});
    let container = |name: &str| {
        json!({
            "name": name, "image": "busybox:1",
            "command": [format!("run-{SECRET}")], "args": ["-p", SECRET],
            "livenessProbe": exec(), "readinessProbe": exec(), "startupProbe": exec(),
            "lifecycle": {"postStart": exec(), "preStop": exec()}
        })
    };
    let spec = json!({
        "containers": [container("main")],
        "initContainers": [container("init")],
        "ephemeralContainers": [container("debug")]
    });
    let template = json!({"selector": {}, "template": {"spec": spec}});
    let pod: Pod = from_value(json!({"spec": spec})).unwrap();
    let deployment: Deployment = from_value(json!({"spec": template})).unwrap();
    let cron: CronJob = from_value(json!({"spec": {
        "schedule": "* * * * *", "jobTemplate": {"spec": template}
    }}))
    .unwrap();
    fn check<K: Shown>(obj: &K) {
        const CONTAINERS: usize = 3;
        const ENTRIES: usize = 3 + 5 * 2;
        const SECRETS: usize = 2 + 5;
        let hidden = yaml_doc::<K, false>(obj);
        let all = text(&hidden);
        assert!(!all.contains(SECRET) && hidden.hidden, "{all}");
        assert_eq!(all.matches(HIDDEN).count(), CONTAINERS * ENTRIES, "{all}");
        for kept in ["command:", "args:", "image: busybox:1", "name: debug"] {
            assert!(all.contains(kept), "{kept} in {all}");
        }
        let shown = text(&yaml_doc::<K, true>(obj));
        assert_eq!(
            shown.matches(SECRET).count(),
            CONTAINERS * SECRETS,
            "{shown}"
        );
        assert!(!shown.contains(HIDDEN), "{shown}");
    }
    check(&pod);
    check(&deployment);
    check(&cron);
}

const SNIPPET_KEY: &str = "nginx.ingress.kubernetes.io/configuration-snippet";
const SNIPPET: &str = "proxy_set_header Authorization \"Basic made-up\";";

fn with_snippet() -> serde_json::Value {
    json!({"metadata": {"name": "web", "annotations": {
        SNIPPET_KEY: SNIPPET, "team": "made-up-team", LAST_APPLIED: "made-up-copy"
    }}})
}

#[test]
fn annotation_values_of_kinds_that_take_settings_there_are_hidden_until_revealed() {
    fn check<K: Shown + k8s_openapi::serde::de::DeserializeOwned>() {
        let obj: K = from_value(with_snippet()).unwrap();
        let hidden = yaml_doc::<K, false>(&obj);
        let all = text(&hidden);
        assert!(hidden.hidden && !all.contains("made-up"), "{all}");
        assert!(!all.contains(LAST_APPLIED), "{all}");
        for key in [SNIPPET_KEY, "team"] {
            assert!(all.contains(&format!("{key}: {HIDDEN}")), "{all}");
        }
        let shown = text(&yaml_doc::<K, true>(&obj));
        assert_eq!(shown.matches("made-up").count(), 3, "{shown}");
        assert!(!shown.contains(HIDDEN), "{shown}");
    }
    check::<Ingress>();
    check::<Service>();
    // A Gateway, a GatewayClass and an HTTPRoute.
    check::<DynamicObject>();
}

#[test]
fn an_ingress_without_annotations_has_nothing_to_reveal() {
    assert!(!yaml_doc::<Ingress, false>(&Ingress::default()).hidden);
}

// Istio puts a Gateway's own annotations on the objects it makes from it, and this label with them.
#[test]
fn annotation_values_of_what_a_gateway_made_are_hidden_until_revealed() {
    fn meta(label: &str) -> serde_json::Value {
        json!({"labels": {label: "front"}, "annotations": {"team": "made-up-team"}})
    }
    fn check<K: Shown + k8s_openapi::serde::de::DeserializeOwned>(
        object: fn(serde_json::Value) -> serde_json::Value,
        values: usize,
    ) {
        let made: K = from_value(object(meta("gateway.networking.k8s.io/gateway-name"))).unwrap();
        let hidden = yaml_doc::<K, false>(&made);
        let all = text(&hidden);
        assert!(hidden.hidden && !all.contains("made-up"), "{all}");
        assert_eq!(all.matches(&format!("team: {HIDDEN}")).count(), values);
        let open = text(&yaml_doc::<K, true>(&made));
        assert_eq!(open.matches("made-up-team").count(), values, "{open}");

        let other: K = from_value(object(meta("app"))).unwrap();
        let doc = yaml_doc::<K, false>(&other);
        let all = text(&doc);
        assert!(!doc.hidden, "{all}");
        assert_eq!(all.matches("team: made-up-team").count(), values, "{all}");
    }
    let workload = |m: serde_json::Value| {
        json!({"metadata": m, "spec": {
            "selector": {}, "serviceName": "web", "template": {"metadata": m}
        }})
    };
    check::<Deployment>(workload, 2);
    check::<StatefulSet>(workload, 2);
    check::<DaemonSet>(workload, 2);
    check::<Pod>(|m| json!({"metadata": m}), 1);
    check::<HorizontalPodAutoscaler>(|m| json!({"metadata": m}), 1);
}

#[test]
fn a_template_is_hidden_when_only_its_workload_says_a_gateway_made_it() {
    let notes = json!({"team": "made-up-team"});
    let labels = json!({"gateway.networking.k8s.io/gateway-name": "front"});
    let made: Deployment = from_value(json!({
        "metadata": {"labels": labels},
        "spec": {"selector": {}, "template": {"metadata": {"annotations": notes}}}
    }))
    .unwrap();
    let all = text(&yaml_doc::<Deployment, false>(&made));
    assert!(all.contains(&format!("team: {HIDDEN}")), "{all}");
}
