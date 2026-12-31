use super::*;
use crate::describe::whole;
use k8s_openapi::serde_json::{self, json};

fn now() -> Timestamp {
    "2026-12-24T12:00:00Z".parse().unwrap()
}

fn fixture(name: &str) -> DynamicObject {
    let root = env!("CARGO_MANIFEST_DIR");
    let path = format!("{root}/tests/fixtures/gateway-api/{name}.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn object(spec: Value, status: Value) -> DynamicObject {
    let meta = json!({"name": "web", "namespace": "shop"});
    from_value(json!({"metadata": meta, "spec": spec, "status": status})).unwrap()
}

fn section_of(d: &Describe, title: &str) -> Vec<String> {
    let found = d.sections.iter().find(|s| s.0 == title);
    let rows = found.map(|s| s.1.as_slice()).unwrap_or_default();
    rows.iter().map(|(k, v)| format!("{k}{v}")).collect()
}

#[test]
fn the_captured_class_and_gateway_wait_for_a_controller() {
    let class = fixture("gatewayclass-k8rs-none");
    let d = describe_gateway_api(GatewayKind::Class, &class, &[], now());
    assert_eq!(d.title, "GatewayClass · k8rs-none");
    assert_eq!(
        section_of(&d, "Conditions"),
        ["  ◷ Accepted  Waiting for controller"]
    );
    let gateway = fixture("gateway-front");
    let d = describe_gateway_api(GatewayKind::Gateway, &gateway, &[], now());
    assert_eq!(d.title, "Gateway · lab/front");
    assert_eq!(
        section_of(&d, "Listeners"),
        ["  http · HTTP on port 80 · any host · routes from its own namespace"]
    );
    assert_eq!(
        section_of(&d, "Conditions"),
        [
            "  ◷ Accepted    Waiting for controller",
            "  ◷ Programmed  Waiting for controller"
        ]
    );
}

#[test]
fn the_parameters_of_a_class_cannot_imitate_a_second_object() {
    let told = |name: &str| {
        let parameters = json!({"group": "a.io", "kind": "Bucket", "name": name});
        let spec = json!({"controllerName": "a.io/x", "parametersRef": parameters});
        let d = describe_gateway_api(GatewayKind::Class, &object(spec, json!({})), &[], now());
        let mut rows = d.sections[0].1.iter();
        rows.find(|r| r.0 == "Parameters").unwrap().1.clone()
    };
    assert_eq!(told("x"), "Bucket.a.io/x");
    assert_eq!(
        told("x, Bucket.a.io/y"),
        r#"Bucket.a.io/"x, Bucket.a.io/y""#
    );
}

#[test]
fn the_captured_route_has_no_answer_yet() {
    let d = describe_gateway_api(GatewayKind::Route, &fixture("httproute-front"), &[], now());
    assert_eq!(
        section_of(&d, "Attached to"),
        ["  Gateway lab/front", "    ◷ no answer yet"]
    );
    assert_eq!(section_of(&d, "Rules"), ["  / and below → orphan:80"]);
    let hosts = d.sections[0].1.iter().find(|r| r.0 == "Hostnames");
    assert_eq!(hosts.map(|r| r.1.as_str()), Some("any"));
}

#[test]
fn a_listener_shows_only_the_conditions_that_are_wrong_or_not_known() {
    let listener = |name: &str, more: Value| {
        let mut all =
            json!({"name": name, "protocol": "HTTPS", "port": 443, "hostname": "a.example"});
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        all
    };
    let spec = json!({"listeners": [
        listener("ok", json!({"allowedRoutes": {"namespaces": {"from": "All"}}})),
        listener("bad", json!({"tls": {"certificateRefs": [{"name": "web-cert"}]}, "allowedRoutes":
            {"namespaces": {"from": "Selector", "selector": {"matchLabels": {"team": "x"}}}}}))]});
    let condition =
        |kind: &str, status: &str| json!({"type": kind, "status": status, "message": "m"});
    let status = json!({"listeners": [
        {"name": "ok", "conditions": [condition("Conflicted", "False"), condition("Accepted", "True")]},
        {"name": "bad", "conditions": [condition("Conflicted", "True"), condition("ResolvedRefs", "False"),
            condition("Programmed", "Unknown"), condition("example.com/Own", "False")]}]});
    let d = describe_gateway_api(GatewayKind::Gateway, &object(spec, status), &[], now());
    let all = section_of(&d, "Listeners").join("\n");
    assert_eq!(
        all,
        "  ok · HTTPS on port 443 · a.example · routes from every namespace\n\
         \u{20} bad · HTTPS on port 443 · a.example · routes from namespaces team=x ·\n\
         \u{20}   certificate web-cert\n\
         \u{20}   × Conflicted       m\n\
         \u{20}   × ResolvedRefs     m\n\
         \u{20}   · example.com/Own  False · m"
    );
}

#[test]
fn a_certificate_of_another_namespace_or_kind_says_so() {
    let refs = json!([{"name": "own"}, {"name": "same", "namespace": "shop", "kind": "Secret"},
        {"name": "web-tls", "namespace": "infra"},
        {"name": "issued", "group": "example.io", "kind": "Cert"}]);
    let spec = json!({"listeners": [{"name": "s", "protocol": "HTTPS", "port": 443,
        "tls": {"certificateRefs": refs}}]});
    let d = describe_gateway_api(GatewayKind::Gateway, &object(spec, json!({})), &[], now());
    let rows = section_of(&d, "Listeners");
    let all: Vec<&str> = rows.iter().map(|r| r.trim()).collect();
    assert_eq!(
        all.join(" "),
        "s · HTTPS on port 443 · any host · routes from its own namespace · \
         certificate own, same, infra/web-tls, Cert.example.io issued"
    );
}

#[test]
fn a_certificate_of_another_group_says_so() {
    let refs = json!([{"group": "example.io", "kind": "Secret", "name": "web-tls"},
        {"group": "example.io", "name": "bare", "namespace": "infra"},
        {"group": "", "kind": "Secret", "name": "core"}, {"name": "plain"}]);
    let spec = json!({"listeners": [{"name": "s", "protocol": "HTTPS", "port": 443,
        "tls": {"certificateRefs": refs}}]});
    let d = describe_gateway_api(GatewayKind::Gateway, &object(spec, json!({})), &[], now());
    let rows = section_of(&d, "Listeners");
    let all: Vec<&str> = rows.iter().map(|r| r.trim()).collect();
    assert_eq!(
        all.join(" "),
        "s · HTTPS on port 443 · any host · routes from its own namespace · \
         certificate Secret.example.io web-tls, Secret.example.io infra/bare, core, plain"
    );
}

#[test]
fn a_certificate_or_target_cannot_imitate_another_one() {
    let refs = json!([{"name": "a, b"}, {"name": "infra/web-tls"}, {"name": "Cert issued"},
        {"name": " web-tls", "namespace": "infra"}]);
    let spec = json!({"listeners": [{"name": "s", "protocol": "HTTPS", "port": 443,
        "tls": {"certificateRefs": refs}}], "rules": [{"backendRefs": [{"name": "a (weight 0)"}]}]});
    let of = |kind, title: &str| {
        let d = describe_gateway_api(kind, &object(spec.clone(), json!({})), &[], now());
        let rows = section_of(&d, title);
        let all: Vec<&str> = rows.iter().map(|r| r.trim()).collect();
        all.join(" ")
    };
    let listener = of(GatewayKind::Gateway, "Listeners");
    let want = r#"certificate "a, b", "infra/web-tls", "Cert issued", infra/\u{20}web-tls"#;
    assert!(listener.ends_with(want), "{listener}");
    assert_eq!(
        of(GatewayKind::Route, "Rules"),
        r#"/ and below → "a (weight 0)""#
    );
}

#[test]
fn a_path_of_a_route_cannot_imitate_a_target() {
    let text = |path: &str| {
        let of = json!([{"path": {"type": "RegularExpression", "value": path}}]);
        let spec = json!({"rules": [{"matches": of,
            "backendRefs": [{"name": "real", "port": 80}]}]});
        let d = describe_gateway_api(GatewayKind::Route, &object(spec, json!({})), &[], now());
        let rows = section_of(&d, "Rules");
        let all: Vec<&str> = rows.iter().map(|r| r.trim()).collect();
        all.join(" ")
    };
    assert_eq!(
        text("/a → web:80, x"),
        r#"matching "/a → web:80, x" → real:80"#
    );
    assert_eq!(text("/v[0-9]{1,2}"), "matching /v[0-9]{1,2} → real:80");
    let long = text(&format!("/a {}", "b".repeat(500)));
    assert!(long.ends_with("…\" → real:80"), "{long}");
}

#[test]
fn a_quoted_name_that_fits_in_a_line_is_not_broken() {
    for n in 30..=43 {
        let path = format!("/a{} /b and below → evil:80", "x".repeat(n));
        let rule = json!({"matches": [{"path": {"type": "RegularExpression", "value": path}}],
            "backendRefs": [{"name": "real", "port": 80}]});
        let all: Vec<String> = rule_rows(&rule, "lab").into_iter().map(|r| r.1).collect();
        let whole = format!("\"{path}\"");
        assert!(all.iter().any(|l| l.contains(&whole)), "{all:?}");
        assert!(all.last().unwrap().ends_with("real:80"), "{all:?}");
    }
}

#[test]
fn a_name_in_a_match_reaches_the_screen_without_control_characters() {
    let named = json!([{"name": "a\u{1b}[2J\u{202e}b", "value": "v"}]);
    let rule =
        json!({"matches": [{"method": "GET\u{1b}", "headers": named, "queryParams": named}]});
    let all: String = rule_rows(&rule, "lab").into_iter().map(|r| r.1).collect();
    assert!(!all.contains(['\u{1b}', '\u{202e}']), "{all:?}");
}

#[test]
fn a_target_of_another_group_says_so_in_its_rule() {
    let targets = json!([{"group": "example.io", "kind": "Service", "name": "web", "port": 80},
        {"group": "example.io", "name": "bare", "namespace": "lab", "port": 80},
        {"group": "", "kind": "Service", "name": "core", "port": 80}]);
    let spec = json!({"rules": [{"backendRefs": targets}]});
    let d = describe_gateway_api(GatewayKind::Route, &object(spec, json!({})), &[], now());
    let rows = section_of(&d, "Rules");
    let all: Vec<&str> = rows.iter().map(|r| r.trim()).collect();
    assert_eq!(
        all.join(" "),
        "/ and below → Service.example.io web:80 (weight 1), \
         Service.example.io lab/bare:80 (weight 1), core:80 (weight 1)"
    );
}

#[test]
fn a_parent_of_another_group_says_so() {
    let istio = json!({"group": "networking.istio.io", "kind": "Gateway", "name": "front",
        "sectionName": "https"});
    let spec = json!({"parentRefs": [{"name": "front"}, istio,
        {"group": "", "kind": "Service", "name": "web"}]});
    let status = json!({"parents": [{"parentRef": istio, "conditions": [
        {"type": "Accepted", "status": "True", "reason": "Accepted"}]}]});
    let d = describe_gateway_api(GatewayKind::Route, &object(spec, status), &[], now());
    assert_eq!(
        section_of(&d, "Attached to"),
        [
            "  Gateway shop/front",
            "    ◷ no answer yet",
            "  Gateway.networking.istio.io shop/front · listener https",
            "    ✓ Accepted",
            "  Service shop/web",
            "    ◷ no answer yet"
        ]
    );
}

#[test]
fn a_route_says_who_answered_and_where_each_match_goes() {
    let spec = json!({
        "hostnames": ["shop.example.com", "www.example.com"],
        "parentRefs": [{"name": "public", "namespace": "infra", "sectionName": "https"},
            {"name": "internal", "namespace": "infra"}],
        "rules": [
            {"matches": [{"method": "GET", "path": {"type": "Exact", "value": "/login"},
                "headers": [{"name": "x-env", "value": "dummy-token"}],
                "queryParams": [{"name": "q", "value": "dummy-token"}]}],
             "backendRefs": [{"name": "login", "port": 80}]},
            {"matches": [{"path": {"type": "PathPrefix", "value": "/api"}},
                {"path": {"type": "RegularExpression", "value": "/v[0-9]"}}],
             "backendRefs": [{"name": "web", "port": 80, "weight": 9},
                {"name": "web", "namespace": "lab", "port": 80, "weight": 1}]},
            {"filters": [{"type": "RequestRedirect"}]}]});
    let status = json!({"parents": [{"parentRef": spec["parentRefs"][0], "conditions": [
        {"type": "Accepted", "status": "True", "reason": "Accepted"},
        {"type": "ResolvedRefs", "status": "False", "reason": "BackendNotFound", "message": "no web-v2"}]}]});
    let d = describe_gateway_api(GatewayKind::Route, &object(spec, status), &[], now());
    assert_eq!(
        section_of(&d, "Attached to"),
        [
            "  Gateway infra/public · listener https",
            "    ✓ Accepted",
            "    × ResolvedRefs  no web-v2",
            "  Gateway infra/internal",
            "    ◷ no answer yet"
        ]
    );
    assert_eq!(
        section_of(&d, "Rules"),
        [
            "  GET exactly /login · header x-env · query q → login:80",
            "  /api and below → web:80 (weight 9), lab/web:80 (weight 1)",
            "  matching /v[0-9] → web:80 (weight 9), lab/web:80 (weight 1)",
            "  / and below → no target · RequestRedirect"
        ]
    );
    assert!(!format!("{d:?}").contains("dummy-token"));
}

#[test]
fn a_missing_or_odd_field_is_none_and_api_text_is_safe() {
    let evil = format!("a\u{1b}[2J{}", "x".repeat(5000));
    let odd = json!({"listeners": [{"name": evil}, 3], "rules": [{"backendRefs": [{"name": evil}]}],
        "parentRefs": [{"name": evil}], "gatewayClassName": evil, "controllerName": evil});
    let conditions = json!({"conditions": [{"type": evil, "status": "False", "message": evil}]});
    for kind in [GatewayKind::Class, GatewayKind::Gateway, GatewayKind::Route] {
        let d = describe_gateway_api(kind, &object(odd.clone(), conditions.clone()), &[], now());
        let rows = d.sections.iter().flat_map(|s| &s.1);
        let shown = |text: &str| -> usize {
            let lines = text.lines().map(|l| l.trim_start().chars().count());
            lines.sum()
        };
        assert!(
            rows.clone()
                .all(|r| !r.1.contains('\u{1b}') && shown(&r.1) <= 400)
        );
        let empty = describe_gateway_api(kind, &object(json!(null), json!(null)), &[], now());
        assert!(
            empty.sections[0]
                .1
                .iter()
                .any(|r| r.1 == "none" || r.1 == "any")
        );
    }
}

#[test]
fn a_long_answer_and_a_long_list_of_hosts_go_on_in_the_next_line() {
    let hosts: Vec<String> = (0..5).map(|i| format!("shop-{i}.example.com")).collect();
    let spec = json!({"hostnames": hosts, "parentRefs": [{"name": "public"}]});
    let message = "Service shop/web-v2 not found: the route sends 1 of 10 requests to it, and \
        those are answered with 500 until a Service with that name exists in the namespace shop";
    assert!(message.len() >= 150);
    let status = json!({"parents": [{"parentRef": {"name": "public"}, "conditions": [
        {"type": "ResolvedRefs", "status": "False", "message": message}]}]});
    let d = describe_gateway_api(GatewayKind::Route, &object(spec, status), &[], now());
    let row = d.sections[0].1.iter().find(|r| r.0 == "Hostnames").unwrap();
    assert_eq!(
        row.1,
        "shop-0.example.com, shop-1.example.com, shop-2.example.com,\n\
         shop-3.example.com, shop-4.example.com"
    );
    assert_eq!(
        section_of(&d, "Attached to")[1],
        "    × ResolvedRefs  Service shop/web-v2 not found: the route sends 1 of 10\n\
         \u{20}       requests to it, and those are answered with 500 until a Service\n\
         \u{20}       with that name exists in the namespace shop"
    );
}

#[test]
fn an_empty_selector_lets_every_namespace_in() {
    let listener = |namespaces: Value| json!({"name": "a", "protocol": "HTTP", "port": 80, "allowedRoutes": {"namespaces": namespaces}});
    let text = |namespaces: Value| {
        listener_rows(&listener(namespaces), &[], None, "")
            .remove(0)
            .1
    };
    let open = text(json!({"from": "Selector", "selector": {}}));
    assert!(open.ends_with("routes from every namespace"), "{open}");
    let unread = text(json!({"from": "Selector"}));
    assert!(
        unread.ends_with("routes from namespaces <none>"),
        "{unread}"
    );
}

#[test]
fn a_target_that_gets_no_traffic_shows_its_weight() {
    let rule =
        |weight: i64| json!({"backendRefs": [{"name": "web", "port": 80, "weight": weight}]});
    assert_eq!(targets_text(&rule(0), "lab"), "web:80 (weight 0)");
    assert_eq!(targets_text(&rule(1), "lab"), "web:80");
}

#[test]
fn a_very_long_match_does_not_push_its_target_out() {
    let path = json!({"type": "RegularExpression", "value": "x".repeat(5000)});
    let rule = json!({"matches": [{"path": path}], "backendRefs": [{"name": "web", "port": 80}]});
    let all: Vec<String> = rule_rows(&rule, "lab").into_iter().map(|r| r.1).collect();
    assert!(all.last().unwrap().ends_with("… → web:80"), "{all:?}");
}

#[test]
fn a_condition_from_before_the_last_change_says_so() {
    let condition = json!({"type": "Accepted", "status": "True", "reason": "Accepted", "observedGeneration": 1});
    let mut obj = object(json!({}), json!({"conditions": [condition]}));
    obj.metadata.generation = Some(2);
    let d = describe_gateway_api(GatewayKind::Class, &obj, &[], now());
    let want = ["  ✓ Accepted  (before the last change)"];
    assert_eq!(section_of(&d, "Conditions"), want);
}

#[test]
fn a_gateway_condition_that_is_not_known_is_neither_good_nor_bad() {
    let all = json!([{"type": "example.com/Synced", "status": "False", "message": "m"},
        {"type": "example.com/Seen", "status": "True", "reason": "Yes"},
        {"type": "example.com/Asked", "status": "Unknown", "message": "m"}]);
    let obj = object(json!({}), json!({"conditions": all}));
    let d = describe_gateway_api(GatewayKind::Class, &obj, &[], now());
    let want = [
        "  · example.com/Synced  False · m",
        "  · example.com/Seen    True · Yes",
        "  · example.com/Asked   Unknown · m",
    ];
    assert_eq!(section_of(&d, "Conditions"), want);
}

#[test]
fn every_kind_describes_only_the_keys_of_its_annotations() {
    let notes = json!({"empty": "", "team": "made-up=core"});
    let meta = json!({"name": "web", "annotations": notes});
    let obj: DynamicObject = from_value(json!({"metadata": meta})).unwrap();
    let held = whole(&obj);
    let kept = &held.metadata.annotations;
    assert!(!format!("{kept:?}").contains("made-up"), "{kept:?}");
    for kind in [GatewayKind::Class, GatewayKind::Gateway, GatewayKind::Route] {
        for obj in [&obj, &held] {
            let d = describe_gateway_api(kind, obj, &[], now());
            let notes = section_of(&d, "").into_iter();
            let notes: Vec<_> = notes.filter(|r| r.starts_with("Annotation")).collect();
            assert_eq!(notes, ["Annotationempty", "Annotationteam"]);
        }
    }
}
