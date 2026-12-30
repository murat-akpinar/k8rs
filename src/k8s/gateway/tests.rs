use super::*;
use k8s_openapi::jiff::Timestamp;
use k8s_openapi::serde_json::{from_value, json};
use kube::Resource;

fn fixture(name: &str) -> DynamicObject {
    let root = env!("CARGO_MANIFEST_DIR");
    let path = format!("{root}/tests/fixtures/gateway-api/{name}.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn object(spec: Value, status: Value) -> DynamicObject {
    from_value(json!({"metadata": {"name": "front", "namespace": "lab"},
        "spec": spec, "status": status}))
    .unwrap()
}

fn condition(kind: &str, status: &str, reason: &str, message: &str) -> Value {
    json!({"type": kind, "status": status, "reason": reason, "message": message})
}

fn says(kind: GatewayKind, obj: &DynamicObject) -> (Mark, String) {
    let row = gateway_row(kind, obj);
    (row.mark, row.summary.sentence.text(Timestamp::UNIX_EPOCH))
}

fn facts(kind: GatewayKind, obj: &DynamicObject) -> Vec<String> {
    let facts = gateway_row(kind, obj).summary.facts;
    let text =
        |f: &crate::k8s::Fact| format!("{}: {}", f.label, f.value.text(Timestamp::UNIX_EPOCH));
    facts.iter().map(text).collect()
}

#[test]
fn each_kind_is_read_from_its_own_v1_address() {
    let url = |kind, ns| DynamicObject::url_path(&api_resource(kind), ns);
    let base = "/apis/gateway.networking.k8s.io/v1";
    assert_eq!(
        url(GatewayKind::Class, None),
        format!("{base}/gatewayclasses")
    );
    assert_eq!(
        url(GatewayKind::Gateway, Some("lab")),
        format!("{base}/namespaces/lab/gateways")
    );
    assert_eq!(url(GatewayKind::Route, None), format!("{base}/httproutes"));
}

#[test]
fn the_captured_objects_have_the_cells_kubectl_prints_and_wait_for_a_controller() {
    let class = gateway_row(GatewayKind::Class, &fixture("gatewayclass-k8rs-none"));
    assert_eq!((class.namespace, class.name.as_str()), (None, "k8rs-none"));
    assert_eq!(class.cells, ["k8rs.test/no-controller", "Unknown"]);
    let gateway = gateway_row(GatewayKind::Gateway, &fixture("gateway-front"));
    assert_eq!(gateway.namespace.as_deref(), Some("lab"));
    assert!(gateway.created.is_some());
    assert_eq!(gateway.cells, ["k8rs-none", "", "Unknown"]);
    let route = gateway_row(GatewayKind::Route, &fixture("httproute-front"));
    assert_eq!(route.cells, [""]);
    for (kind, name, want) in [
        (
            GatewayKind::Class,
            "gatewayclass-k8rs-none",
            "No controller has taken it yet, so its Gateways do nothing.",
        ),
        (
            GatewayKind::Gateway,
            "gateway-front",
            "No controller has taken it yet.",
        ),
        (
            GatewayKind::Route,
            "httproute-front",
            "Gateway lab/front has not taken it yet.",
        ),
    ] {
        assert_eq!(says(kind, &fixture(name)), (Mark::Warn, want.into()));
        let columns = kind.columns().len();
        let fixed = if kind == GatewayKind::Class { 2 } else { 3 };
        assert_eq!(
            gateway_row(kind, &fixture(name)).cells.len() + fixed,
            columns
        );
    }
    assert_eq!(
        facts(GatewayKind::Route, &fixture("httproute-front")),
        [
            "Hostnames: any",
            "Attached to: Gateway lab/front",
            "Sends to: orphan:80"
        ]
    );
    assert_eq!(
        facts(GatewayKind::Gateway, &fixture("gateway-front")),
        [
            "Class: k8rs-none",
            "Address: none",
            "Listeners: http · HTTP on port 80"
        ]
    );
}

#[test]
fn the_parameters_of_a_class_cannot_imitate_a_second_object() {
    let told = |name: &str| {
        let parameters = json!({"group": "a.io", "kind": "Bucket", "name": name});
        let spec = json!({"controllerName": "a.io/x", "parametersRef": parameters});
        facts(GatewayKind::Class, &object(spec, json!({}))).remove(1)
    };
    assert_eq!(told("x"), "Parameters: Bucket.a.io/x");
    assert_eq!(
        told("x, Bucket.a.io/y"),
        r#"Parameters: Bucket.a.io/"x, Bucket.a.io/y""#
    );
}

#[test]
fn a_class_says_who_handles_it_or_why_not() {
    let class = |conditions: Value| {
        let spec = json!({"controllerName": "example.com/gw", "parametersRef":
            {"group": "example.com", "kind": "Config", "name": "c"}});
        object(spec, json!({"conditions": conditions}))
    };
    for (status, message, want) in [
        (
            "True",
            "ok",
            (
                Mark::Ok,
                "Gateways of this class are handled by example.com/gw.",
            ),
        ),
        (
            "False",
            "bad parameters.",
            (Mark::Error, "Its controller refused it: bad parameters."),
        ),
        (
            "False",
            "",
            (Mark::Error, "Its controller refused it: Because."),
        ),
    ] {
        let obj = class(json!([condition("Accepted", status, "Because", message)]));
        assert_eq!(says(GatewayKind::Class, &obj), (want.0, want.1.into()));
        assert_eq!(gateway_row(GatewayKind::Class, &obj).cells[1], status);
    }
    let silent = class(json!([condition("Accepted", "False", "", "")]));
    assert_eq!(
        says(GatewayKind::Class, &silent).1,
        "Its controller refused it."
    );
    assert_eq!(
        gateway_row(GatewayKind::Class, &class(json!([]))).cells[1],
        ""
    );
    assert_eq!(
        facts(GatewayKind::Class, &silent)[1],
        "Parameters: Config.example.com/c"
    );
}

#[test]
fn a_gateway_says_whether_traffic_reaches_it() {
    let yes = |kind| condition(kind, "True", kind, "");
    let no = |kind, reason| condition(kind, "False", reason, "why");
    let two = json!([{"value": "10.0.0.5"}, {"value": "gw.example.com"}]);
    for (conditions, addresses, mark, want) in [
        (
            json!([yes("Accepted"), yes("Programmed")]),
            two.clone(),
            Mark::Ok,
            "Takes traffic at 10.0.0.5, gw.example.com.",
        ),
        (
            json!([yes("Accepted"), yes("Programmed")]),
            json!([]),
            Mark::Ok,
            "Ready for traffic.",
        ),
        (
            json!([yes("Accepted")]),
            json!([]),
            Mark::Warn,
            "Accepted, but not set up yet.",
        ),
        (
            json!([yes("Accepted"), no("Programmed", "AddressNotAssigned")]),
            json!([]),
            Mark::Warn,
            "Waiting for an address: why.",
        ),
        (
            json!([yes("Accepted"), no("Programmed", "Invalid")]),
            json!([]),
            Mark::Error,
            "Not ready for traffic: why.",
        ),
        (
            json!([no("Accepted", "Invalid"), no("Programmed", "Invalid")]),
            json!([]),
            Mark::Error,
            "Its controller refused it: why.",
        ),
        (
            json!([]),
            json!([]),
            Mark::Warn,
            "No controller has taken it yet.",
        ),
    ] {
        let obj = object(
            json!({}),
            json!({"conditions": conditions, "addresses": addresses}),
        );
        assert_eq!(says(GatewayKind::Gateway, &obj), (mark, want.into()));
    }
    let obj = object(json!({}), json!({"addresses": two}));
    assert_eq!(
        gateway_row(GatewayKind::Gateway, &obj).cells[1],
        "10.0.0.5,gw.example.com"
    );
}

fn route(refs: Value, answers: &[(Value, Value)]) -> DynamicObject {
    let answers = answers.iter();
    let answers: Vec<Value> = answers
        .map(|(r, c)| json!({"parentRef": r, "controllerName": "x", "conditions": c}))
        .collect();
    object(json!({"parentRefs": refs}), json!({"parents": answers}))
}

#[test]
fn a_route_takes_the_worst_answer_and_names_who_gave_it() {
    let yes = || json!([condition("Accepted", "True", "Accepted", "")]);
    let no = || {
        json!([condition(
            "Accepted",
            "False",
            "NotAllowed",
            "not from here"
        )])
    };
    let broken = |kind: &str, status: &str| {
        json!([
            condition("Accepted", "True", "Accepted", ""),
            condition(kind, status, "R", "Dropped Rule 1")
        ])
    };
    let (a, b) = (
        json!({"name": "a"}),
        json!({"name": "b", "namespace": "infra"}),
    );
    let both = json!([a, b]);
    // The controller may write out what the route left to its default.
    let full = json!({"group": GROUP, "kind": "Gateway", "namespace": "lab", "name": "a"});
    for (refs, answers, mark, want) in [
        (
            json!([a]),
            vec![(full, yes())],
            Mark::Ok,
            "Accepted by Gateway lab/a.",
        ),
        (
            both.clone(),
            vec![(a.clone(), yes()), (b.clone(), yes())],
            Mark::Ok,
            "Accepted by Gateway lab/a and 1 more.",
        ),
        (
            both.clone(),
            vec![(a.clone(), yes())],
            Mark::Warn,
            "Gateway infra/b has not taken it yet.",
        ),
        (
            both.clone(),
            vec![],
            Mark::Warn,
            "Gateway lab/a and 1 more have not taken it yet.",
        ),
        (
            both.clone(),
            vec![(a.clone(), yes()), (b.clone(), no())],
            Mark::Error,
            "Gateway infra/b refused it: not from here.",
        ),
        (
            json!([a]),
            vec![(a.clone(), yes()), (a.clone(), no())],
            Mark::Error,
            "Gateway lab/a refused it: not from here.",
        ),
        (
            json!([a]),
            vec![(a.clone(), broken("ResolvedRefs", "False"))],
            Mark::Error,
            "Something it points to does not work: Dropped Rule 1.",
        ),
        (
            json!([a]),
            vec![(a.clone(), broken("PartiallyInvalid", "True"))],
            Mark::Warn,
            "Part of it is not valid: Dropped Rule 1.",
        ),
        (
            json!([a]),
            vec![(b.clone(), no())],
            Mark::Warn,
            "Gateway lab/a has not taken it yet.",
        ),
        (
            json!([]),
            vec![],
            Mark::None,
            "It names no Gateway, so it gets no traffic.",
        ),
    ] {
        let obj = route(refs, &answers);
        assert_eq!(says(GatewayKind::Route, &obj), (mark, want.into()));
    }
}

#[test]
fn two_listeners_of_one_gateway_are_one_name_but_two_answers() {
    let (http, https) = (
        json!({"name": "a", "sectionName": "http"}),
        json!({"name": "a", "sectionName": "https"}),
    );
    let yes = json!([condition("Accepted", "True", "Accepted", "")]);
    let refs = json!([http, https]);
    let half = route(refs.clone(), &[(http.clone(), yes.clone())]);
    assert_eq!(says(GatewayKind::Route, &half).0, Mark::Warn);
    let whole = route(refs, &[(http, yes.clone()), (https, yes)]);
    let want = (Mark::Ok, "Accepted by Gateway lab/a.".into());
    assert_eq!(says(GatewayKind::Route, &whole), want);
}

#[test]
fn a_parent_of_another_group_is_not_told_as_the_gateway() {
    let of = |group: &str, kind: &str| json!({"group": group, "kind": kind, "name": "front"});
    let istio = of("networking.istio.io", "Gateway");
    let refs = json!([{"name": "front"}, of(GROUP, "Gateway"), istio, of("", "Service"),
        {"group": "example.io", "name": "bare", "namespace": "infra"}]);
    assert_eq!(
        facts(GatewayKind::Route, &route(refs, &[]))[1],
        "Attached to: Gateway lab/front, Gateway.networking.istio.io lab/front, \
         Service lab/front, Gateway.example.io infra/bare"
    );
    let no = json!([condition("Accepted", "False", "R", "not from here")]);
    let refused = route(json!([{"name": "front"}, istio]), &[(istio.clone(), no)]);
    let want = "Gateway.networking.istio.io lab/front refused it: not from here.";
    assert_eq!(
        says(GatewayKind::Route, &refused),
        (Mark::Error, want.into())
    );
}

#[test]
fn a_route_lists_its_hosts_as_kubectl_and_each_target_once() {
    let target = |name: &str, ns: &str| json!({"name": name, "namespace": ns, "port": 80});
    let spec = json!({"hostnames": ["a.example", "b.example"], "rules": [
        {"backendRefs": [target("web", "lab"), target("web", "shop")]},
        {"backendRefs": [target("web", "lab"), {"kind": "Bucket", "name": "b"}]}]});
    let obj = object(spec, json!({}));
    let row = gateway_row(GatewayKind::Route, &obj);
    assert_eq!(row.cells, [r#"["a.example","b.example"]"#]);
    let facts = facts(GatewayKind::Route, &obj);
    assert_eq!(facts[0], "Hostnames: a.example, b.example");
    assert_eq!(facts[2], "Sends to: web:80, shop/web:80, Bucket b");
}

#[test]
fn a_target_of_another_group_is_not_told_as_the_service() {
    let target =
        |group: &str| json!({"group": group, "kind": "Service", "name": "web", "port": 80});
    let targets = json!([target("example.io"), target(""), {"name": "web", "port": 80},
        {"group": "example.io", "name": "bare"},
        {"group": "example.io", "kind": "Bucket", "name": "b"}]);
    let obj = object(json!({"rules": [{"backendRefs": targets}]}), json!({}));
    assert_eq!(
        facts(GatewayKind::Route, &obj)[2],
        "Sends to: Service.example.io web:80, web:80, Service.example.io bare, Bucket.example.io b"
    );
}

#[test]
fn a_name_in_a_route_cannot_imitate_a_list_a_namespace_a_port_or_a_group() {
    let targets = json!([{"name": "a, web:80"}, {"name": "shop/web"}, {"name": "web:80"},
        {"name": "Service.example.io web"}, {"name": " web", "namespace": "shop"},
        {"group": "example.io", "kind": "Service", "name": "web"}]);
    let refs = json!([{"name": "front, Gateway lab/b"}, {"name": " front"}]);
    let spec = json!({"parentRefs": refs, "rules": [{"backendRefs": targets}]});
    let all = facts(GatewayKind::Route, &object(spec, json!({})));
    assert_eq!(
        all[1],
        r#"Attached to: Gateway lab/"front, Gateway lab/b", Gateway lab/\u{20}front"#
    );
    assert_eq!(
        all[2],
        r#"Sends to: "a, web:80", "shop/web", "web:80", "Service.example.io web", shop/\u{20}web, Service.example.io web"#
    );
}

#[test]
fn an_object_being_deleted_and_one_of_the_wrong_shape_are_still_rows() {
    for kind in [GatewayKind::Class, GatewayKind::Gateway, GatewayKind::Route] {
        let mut obj = fixture("gateway-front");
        obj.metadata.deletion_timestamp = obj.metadata.creation_timestamp.clone();
        assert_eq!(says(kind, &obj), (Mark::Warn, "Being deleted.".into()));
        for odd in [
            json!(null),
            json!("x"),
            json!([1]),
            json!({"parentRefs": 3, "rules": [null]}),
        ] {
            let odd = object(odd.clone(), odd);
            assert_eq!(gateway_row(kind, &odd).name, "front");
        }
    }
}

#[test]
fn api_text_is_stripped_cut_and_loses_the_query_of_an_address() {
    let message = format!("\u{1b}[2J http://a/h?token=S {}", "x".repeat(5000));
    let spec = json!({"controllerName": format!("c\u{7}{}", "y".repeat(5000)),
        "gatewayClassName": "z\u{1b}".repeat(3000), "hostnames": ["h\u{1b}".repeat(3000)]});
    let conditions = json!([condition("Accepted", "False", "R", &message)]);
    let obj = object(spec, json!({"conditions": conditions}));
    for kind in [GatewayKind::Class, GatewayKind::Gateway, GatewayKind::Route] {
        let row = gateway_row(kind, &obj);
        let all = [
            row.cells.clone(),
            facts(kind, &obj),
            vec![says(kind, &obj).1],
        ]
        .concat();
        assert!(all.iter().all(|s| s.chars().count() < 450), "{all:?}");
        assert!(!all.iter().any(|s| s.contains(['\u{1b}', '\u{7}'])));
        assert!(!all.iter().any(|s| s.contains("token=S")));
    }
}

#[test]
fn a_target_with_weight_zero_is_not_one_the_route_sends_to() {
    let target = |name: &str, weight: i64| json!({"name": name, "port": 80, "weight": weight});
    let spec = json!({"rules": [{"backendRefs": [target("old", 0), target("new", 1)]}]});
    let facts = facts(GatewayKind::Route, &object(spec, json!({})));
    assert_eq!(facts[2], "Sends to: new:80");
}

#[test]
fn a_route_with_very_many_parents_does_not_multiply_its_answers() {
    let refs = vec![json!({"name": "a"}); 3000];
    let yes = json!([condition("Accepted", "True", "Accepted", "")]);
    let answers = vec![(json!({"name": "a"}), yes); 3000];
    let read = parents(&route(json!(refs), &answers));
    assert_eq!(read.len(), MAX_PARENTS);
    assert!(read.iter().all(|p| p.conditions.len() == MAX_PARENTS));
}

#[test]
fn a_gateway_that_works_only_in_part_is_not_marked_ok() {
    let yes = |kind| condition(kind, "True", kind, "");
    let gateway = |names: &[&str], broken: &[&str], refs: &str| {
        let listeners: Vec<Value> = names.iter().map(|n| json!({"name": n})).collect();
        let no = json!([condition(
            "ResolvedRefs",
            "False",
            "InvalidCertificateRef",
            ""
        )]);
        let statuses = broken.iter().map(|n| json!({"name": n, "conditions": no}));
        let refs = condition("ResolvedRefs", refs, "R", "no client certificate");
        object(
            json!({"listeners": listeners}),
            json!({"addresses": [{"value": "10.0.0.5"}], "listeners": statuses.collect::<Vec<_>>(),
                "conditions": [yes("Accepted"), yes("Programmed"), refs]}),
        )
    };
    let two = ["http", "https"];
    for (names, broken, refs, mark, want) in [
        (
            &two[..],
            &[][..],
            "True",
            Mark::Ok,
            "Takes traffic at 10.0.0.5.",
        ),
        (
            &two[..],
            &["https"][..],
            "True",
            Mark::Warn,
            "Takes traffic at 10.0.0.5, but 1 of its 2 listeners has a problem.",
        ),
        (
            &two[..],
            &two[..],
            "True",
            Mark::Warn,
            "Takes traffic at 10.0.0.5, but 2 of its 2 listeners have a problem.",
        ),
        (
            &two[..1],
            &two[..1],
            "True",
            Mark::Warn,
            "Takes traffic at 10.0.0.5, but its only listener has a problem.",
        ),
        // The status still names a listener that is gone.
        (
            &two[..1],
            &two[1..],
            "True",
            Mark::Ok,
            "Takes traffic at 10.0.0.5.",
        ),
        (
            &two[..],
            &[][..],
            "False",
            Mark::Warn,
            "Something it points to does not work: no client certificate.",
        ),
    ] {
        let obj = gateway(names, broken, refs);
        assert_eq!(says(GatewayKind::Gateway, &obj), (mark, want.into()));
    }
}

#[test]
fn an_answer_to_an_earlier_version_is_not_taken_for_the_present_one() {
    let at = |kind: &str, status: &str, seen: Value| json!({"type": kind, "status": status, "message": "m", "observedGeneration": seen});
    let says_at = |kind, conditions: Value| {
        let parents = json!([{"parentRef": {"name": "a"}, "conditions": conditions}]);
        let mut obj = object(
            json!({"parentRefs": [{"name": "a"}]}),
            json!({"conditions": conditions, "parents": parents}),
        );
        obj.metadata.generation = Some(5);
        says(kind, &obj)
    };
    for kind in [GatewayKind::Class, GatewayKind::Gateway, GatewayKind::Route] {
        for status in ["True", "False"] {
            let old = says_at(kind, json!([at("Accepted", status, json!(4))]));
            assert_eq!(old, (Mark::Warn, STALE.into()));
            for seen in [json!(5), json!(null)] {
                let now = says_at(kind, json!([at("Accepted", status, seen)]));
                assert_ne!(now.1, STALE);
            }
        }
    }
    // Falling back keeps `Accepted` at the last good version.
    let fallen = json!([
        at("Accepted", "True", json!(4)),
        at("PartiallyInvalid", "True", json!(5))
    ]);
    let want = (Mark::Warn, "Part of it is not valid: m.".into());
    assert_eq!(says_at(GatewayKind::Route, fallen), want);
}

#[test]
fn a_name_that_was_changed_for_the_screen_is_marked() {
    for kind in [GatewayKind::Class, GatewayKind::Gateway, GatewayKind::Route] {
        for (name, shown, changed) in [
            ("front", "front", false),
            ("front\u{200b}", "front", true),
            ("front\u{3164}", "front\u{3164}", true),
        ] {
            let mut obj = fixture("gateway-front");
            obj.metadata.name = Some(name.into());
            let row = gateway_row(kind, &obj);
            assert_eq!((row.name.as_str(), row.name_changed), (shown, changed));
        }
    }
}

#[test]
fn a_cut_fact_of_a_gateway_or_its_class_ends_in_a_mark() {
    let (long, want) = ("x".repeat(401), format!("{}…", "x".repeat(399)));
    let gateway = json!({"metadata": {}, "spec": {"gatewayClassName": long},
        "status": {"addresses": [{"value": long}]}});
    let class = json!({"metadata": {}, "spec": {"controllerName": long}});
    let facts = |kind, object: Value| {
        let facts = gateway_row(kind, &from_value(object).unwrap())
            .summary
            .facts;
        let texts = facts.iter().map(|f| f.value.text(Timestamp::UNIX_EPOCH));
        texts.collect::<Vec<_>>()
    };
    let gateway = facts(GatewayKind::Gateway, gateway);
    assert_eq!(gateway[..2], [want.clone(), want.clone()]);
    assert_eq!(facts(GatewayKind::Class, class)[0], want);
}
