use kube::core::{Selector, SelectorExt};

use super::describe::api_kind;
use super::resources::ask_for_kind;
use super::{App, Tab, go_to, kind_state, pods_known, row_keys, visible_rows};
use crate::k8s::{KindLoaded, PodRow, TableRow};
use crate::ops::object_label;

// --- START FEATURE: pods-of ---
// The Pods tab with the pods of one object. `visible_pods` stays the one list that `App.selected`
// counts, so a write acts on the highlighted pod here too.
#[derive(Debug, PartialEq)]
pub enum PodPick {
    Labels(Selector),
}

impl PodPick {
    pub fn takes(&self, pod: &PodRow) -> bool {
        match self {
            Self::Labels(selector) => selector.matches(&pod.labels),
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct PodsOf {
    // "Deployment lab/web"
    pub what: String,
    pub namespace: Option<String>,
    pub pick: PodPick,
    pub filter: String,
    // The tab and the row (as `row_keys` names it) that `Esc` goes back to.
    pub back: (Tab, String),
}

// The namespace whose pods the Pods tab shows; None is all.
pub fn pod_scope(app: &App) -> Option<&str> {
    match &app.pods_of {
        Some(of) => of.namespace.as_deref(),
        None => app.scope.as_deref(),
    }
}

// The `/` text of the Pods tab.
pub fn pod_filter(app: &App) -> &str {
    app.pods_of.as_ref().map_or(&app.filter, |of| &of.filter)
}

fn row_with_pods(app: &App) -> Option<(&TableRow, &Selector)> {
    // After a failure the rows are kept but not drawn.
    let Some(KindLoaded::Ready(_)) = kind_state(&app.resources) else {
        return None;
    };
    let row = *visible_rows(&app.resources).get(app.selected)?;
    let known = pods_known(app, row.namespace.as_deref()?);
    row.pods.as_ref().filter(|_| known).map(|pods| (row, pods))
}

pub fn offers_pods_of(app: &App) -> bool {
    app.tab == Tab::Resources && row_with_pods(app).is_some()
}

pub(super) fn open_pods_of(app: &mut App) {
    let Some((row, pods)) = row_with_pods(app) else {
        return;
    };
    let namespace = row.namespace.clone().unwrap_or_default();
    let kind = api_kind(app.resources.kind);
    let of = PodsOf {
        what: format!("{kind} {}", object_label(&namespace, &row.name)),
        back: (app.tab, format!("{namespace}/{}", row.name)),
        namespace: Some(namespace),
        pick: PodPick::Labels(pods.clone()),
        filter: String::new(),
    };
    go_to(app, Tab::Pods);
    app.pods_of = Some(of);
}

// `go_to` would empty the table: the rows stay until the new watch answers, so the row is found.
pub(super) fn leave_pods_of(app: &mut App) {
    let Some(PodsOf {
        back: (tab, row), ..
    }) = app.pods_of.take()
    else {
        return;
    };
    app.tab = tab;
    let keys = row_keys(app);
    // Namespace and name are compared apart: a `-` sorts before the `/`.
    let from = |key: &str| key.split_once('/') >= row.split_once('/');
    let at = keys.iter().position(|(key, _)| from(key));
    app.selected = at.unwrap_or(keys.len().saturating_sub(1));
    ask_for_kind(app);
}
// --- END FEATURE: pods-of ---

#[cfg(test)]
pub mod tests {
    use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
    use k8s_openapi::api::batch::v1::Job;
    use k8s_openapi::api::core::v1::{Pod, Service};
    use k8s_openapi::jiff::Timestamp;
    use k8s_openapi::serde::de::DeserializeOwned;
    use k8s_openapi::serde_json::{Value, from_value, json};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::app::{
        PodSort, apply_kind, apply_pods, give_ops, handle_key, handle_paste, reset_for_context,
        visible_pods, visible_rows,
    };
    use crate::k8s::{
        ApiFailure, DaemonSetRow, DeploymentRow, Failure, Fallback, JobRow, KindId, KindRow,
        KindUpdate, ServiceRow, StatefulSetRow, TableRow, row_of,
    };
    use crate::theme::{Flavour, theme};

    fn press(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn keys(a: &mut App, text: &str) {
        text.chars().for_each(|c| press(a, KeyCode::Char(c)));
    }

    fn typed(a: &mut App, text: &str) {
        press(a, KeyCode::Char('/'));
        keys(a, text);
        press(a, KeyCode::Enter);
    }

    // It runs, has a port, and is owned by a StatefulSet named after it.
    fn pod(ns: &str, name: &str, labels: Value) -> Pod {
        from_value(json!({
            "metadata": {"namespace": ns, "name": name, "uid": format!("p-{name}"),
                "labels": labels, "creationTimestamp": "2026-12-29T00:00:00Z",
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "StatefulSet",
                    "name": format!("of-{name}"), "uid": "u", "controller": true}]},
            "spec": {"containers": [{"name": "c", "ports": [{"containerPort": 80}]}]},
            "status": {"phase": "Running", "containerStatuses": [{"name": "c", "image": "i",
                "imageID": "i", "ready": true, "restartCount": 0, "state": {"running": {}}}]}
        }))
        .unwrap()
    }

    fn finished(ns: &str, name: &str, labels: Value) -> Pod {
        let mut pod = pod(ns, name, labels);
        pod.status.as_mut().unwrap().phase = Some("Succeeded".into());
        pod
    }

    fn object<R: KindRow>(name: &str, spec: Value) -> TableRow {
        let object = json!({"metadata": {"namespace": "lab", "name": name, "uid": "u"},
            "spec": spec, "status": {"currentNumberScheduled": 0, "desiredNumberScheduled": 0,
                "numberMisscheduled": 0, "numberReady": 0}});
        row_of::<R>(&from_value(object).unwrap())
    }

    fn deployment(name: &str, selector: Value) -> TableRow {
        object::<DeploymentRow>(name, json!({"selector": selector, "template": {}}))
    }

    fn web_labels() -> Value {
        json!({"matchLabels": {"app": "web"}})
    }

    // Resources, on the Deployment lab/web between two others; Pods has a filter and a namespace.
    pub fn on_web() -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        a.now = "2026-12-29T00:05:00Z".parse::<Timestamp>().unwrap();
        a.tab = Tab::Resources;
        give_ops(&mut a);
        a.overview.as_mut().unwrap().k8s_version = "v1.37.0".into();
        let web = || json!({"app": "web"});
        let pods = vec![
            pod("demo", "web-0", web()),
            pod("lab", "db-0", json!({"app": "db"})),
            finished("lab", "web-1", web()),
            pod("lab", "web-2", web()),
            pod("lab", "web-3", json!({"app": "web", "tier": "front"})),
        ];
        apply_pods(&mut a, KindUpdate::Listed(pods));
        let rows = [
            ("api", json!({"matchLabels": {"app": "api"}})),
            ("web", web_labels()),
            ("web-b", json!({"matchLabels": {"app": "web-b"}})),
        ];
        let rows = rows.map(|(name, selector)| deployment(name, selector));
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Listed(rows.into()));
        (a.filter, a.scope) = ("0".into(), Some("demo".into()));
        a.selected = 1;
        a
    }

    pub fn over_web() -> App {
        let mut a = on_web();
        press(&mut a, KeyCode::Char('P'));
        a
    }

    fn names(a: &App) -> Vec<&str> {
        visible_pods(a).iter().map(|p| p.name.as_str()).collect()
    }

    fn row_name(a: &App) -> &str {
        &visible_rows(&a.resources)[a.selected].name
    }

    #[test]
    fn capital_p_lists_the_pods_of_the_object_in_its_own_namespace_finished_ones_too() {
        let mut a = over_web();
        assert_eq!(a.tab, Tab::Pods);
        assert_eq!(names(&a), ["web-1", "web-2", "web-3"], "none of demo");
        let of = a.pods_of.as_ref().expect("the pods of an object");
        assert_eq!(of.what, "Deployment lab/web");
        assert_eq!((a.selected, pod_scope(&a)), (0, Some("lab")));
        a.pod_sort = PodSort::Age;
        apply_pods(
            &mut a,
            KindUpdate::Applied(pod("lab", "web-4", json!({"app": "web"}))),
        );
        assert_eq!(names(&a).len(), 4, "a new pod joins");
    }

    #[test]
    fn it_keeps_the_picked_namespace_and_the_filter_of_pods_apart() {
        let mut a = over_web();
        assert_eq!(pod_filter(&a), "");
        typed(&mut a, "app=web,tier=front");
        assert_eq!(
            (pod_filter(&a), names(&a)),
            ("app=web,tier=front", vec!["web-3"])
        );
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.tab, names(&a).len()), (Tab::Pods, 3), "the filter first");
        press(&mut a, KeyCode::Char('/'));
        handle_paste(&mut a, "web-2");
        assert_eq!(names(&a), ["web-2"]);
        press(&mut a, KeyCode::Esc);
        assert!(!a.typing && a.pods_of.is_some());
        press(&mut a, KeyCode::Char('n'));
        assert!(a.picker.is_none(), "n does nothing here");
        press(&mut a, KeyCode::Esc);
        assert!(a.pods_of.is_none());
        assert_eq!((a.filter.as_str(), a.scope.as_deref()), ("0", Some("demo")));
        press(&mut a, KeyCode::Char('3'));
        assert_eq!(names(&a), ["web-0"], "the filter and namespace of Pods");
        press(&mut a, KeyCode::Char('n'));
        assert!(a.picker.is_some());
    }

    #[test]
    fn esc_goes_back_to_the_same_kind_filter_and_row_and_keeps_the_rows() {
        let mut a = on_web();
        typed(&mut a, "web");
        press(&mut a, KeyCode::Char('j'));
        assert_eq!(row_name(&a), "web-b");
        press(&mut a, KeyCode::Char('P'));
        assert_eq!(names(&a), [""; 0]);
        let id = a.resources.id;
        a.kind_request = None;
        press(&mut a, KeyCode::Esc);
        assert_eq!(
            (a.tab, a.resources.kind),
            (Tab::Resources, KindId::Deployment)
        );
        assert_eq!(
            (a.resources.row_filter.as_str(), row_name(&a)),
            ("web", "web-b")
        );
        assert_eq!(visible_rows(&a.resources).len(), 2, "no empty table");
        let asked = a.kind_request.as_ref().expect("the watch starts again");
        assert!(asked.id > id && a.resources.id == asked.id);
        assert_eq!(asked.namespace.as_deref(), Some("demo"));
        press(&mut a, KeyCode::Esc);
        assert!(a.resources.row_filter.is_empty() && a.tab == Tab::Resources);
    }

    #[test]
    fn if_the_object_is_gone_the_nearest_row_is_selected() {
        let mut a = over_web();
        press(&mut a, KeyCode::Esc);
        assert_eq!(row_name(&a), "web");
        let rest = ["api", "web-b"].map(|n| deployment(n, web_labels()));
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Listed(rest.into()));
        assert_eq!(row_name(&a), "web-b", "gone with the new list");

        // The last update of the old watch can come while the pods are open.
        let mut a = over_web();
        a.resources.rows.retain(|r| r.name != "web");
        press(&mut a, KeyCode::Esc);
        assert_eq!(row_name(&a), "web-b", "gone before");
        let mut a = over_web();
        a.resources.rows.truncate(1);
        press(&mut a, KeyCode::Esc);
        assert_eq!(row_name(&a), "api", "it was the last one");
    }

    #[test]
    fn a_tab_key_and_a_context_switch_end_it() {
        let ends = [
            (KeyCode::Char('1'), Tab::Overview),
            (KeyCode::Char('2'), Tab::Nodes),
            (KeyCode::Char('3'), Tab::Pods),
            (KeyCode::Char('4'), Tab::Problems),
            (KeyCode::Char('5'), Tab::Analysis),
            (KeyCode::Char('6'), Tab::Resources),
            (KeyCode::Tab, Tab::Problems),
            (KeyCode::BackTab, Tab::Nodes),
        ];
        for (key, tab) in ends {
            let mut a = over_web();
            typed(&mut a, "web-3");
            press(&mut a, key);
            assert!(a.pods_of.is_none(), "{key:?}");
            assert_eq!((a.tab, a.selected), (tab, 0), "{key:?}");
            assert_eq!((a.filter.as_str(), a.scope.as_deref()), ("0", Some("demo")));
        }
        let mut a = over_web();
        for key in ['7', '0', 'z', 'P'] {
            press(&mut a, KeyCode::Char(key));
            assert!(a.pods_of.is_some(), "{key} is no way out");
        }
        reset_for_context(&mut a, "other".into());
        assert!(a.pods_of.is_none());
    }

    #[test]
    fn a_popup_and_a_view_close_before_it() {
        let mut a = over_web();
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('d'));
        assert!(a.detail && a.describe.is_some());
        press(&mut a, KeyCode::Esc);
        assert!(a.describe.is_none() && a.detail && a.pods_of.is_some());
        press(&mut a, KeyCode::Esc);
        assert!(!a.detail && a.pods_of.is_some());
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.tab, row_name(&a)), (Tab::Resources, "web"));
    }

    #[test]
    fn a_write_key_acts_on_the_highlighted_pod() {
        for (key, want) in [
            (KeyCode::Delete, "web-3"),
            (KeyCode::Char('e'), "web-3"),
            (KeyCode::Char('w'), "web-3"),
            (KeyCode::Char('t'), "of-web-3"),
        ] {
            for popup in [false, true] {
                let mut a = over_web();
                typed(&mut a, "web");
                press(&mut a, KeyCode::Char('G'));
                if popup {
                    press(&mut a, KeyCode::Enter);
                }
                press(&mut a, key);
                let asked = a.confirm.map(|c| c.op.object().name.to_owned());
                assert_eq!(asked.as_deref(), Some(want), "{key:?} popup {popup}");
            }
        }
    }

    // The Resources tab on one row of `kind`.
    fn on(kind: KindId, row: TableRow) -> App {
        let mut a = on_web();
        a.resources.kind = kind;
        a.resources.rows = vec![row];
        a.selected = 0;
        a
    }

    #[test]
    fn every_kind_with_pods_offers_it() {
        let web = |more: Value| {
            let mut spec = json!({"selector": web_labels(), "template": {}});
            spec.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            spec
        };
        let service = json!({"selector": {"app": "web"}});
        let rows = [
            (
                KindId::Deployment,
                "Deployment",
                object::<DeploymentRow>("web", web(json!({}))),
            ),
            (
                KindId::StatefulSet,
                "StatefulSet",
                object::<StatefulSetRow>("web", web(json!({"serviceName": "x"}))),
            ),
            (
                KindId::DaemonSet,
                "DaemonSet",
                object::<DaemonSetRow>("web", web(json!({}))),
            ),
            (KindId::Job, "Job", object::<JobRow>("web", web(json!({})))),
            (
                KindId::Service,
                "Service",
                object::<ServiceRow>("web", service),
            ),
        ];
        for (kind, word, row) in rows {
            let mut a = on(kind, row);
            assert!(offers_pods_of(&a), "{word}");
            press(&mut a, KeyCode::Char('P'));
            assert_eq!(names(&a), ["web-1", "web-2", "web-3"], "{word}");
            assert_eq!(a.pods_of.unwrap().what, format!("{word} lab/web"));
        }
    }

    fn refuses(a: &mut App, why: &str) {
        assert!(!offers_pods_of(a), "{why}");
        press(a, KeyCode::Char('P'));
        assert!(a.pods_of.is_none() && a.tab == Tab::Resources, "{why}");
    }

    #[test]
    fn it_is_not_offered_where_it_cannot_work() {
        let many = |n: usize| {
            let labels: std::collections::BTreeMap<_, _> =
                (0..n).map(|i| (format!("k{i}"), "v")).collect();
            json!({ "matchLabels": labels })
        };
        let rule = |op: &str, values: Vec<String>| json!({"matchExpressions": [{"key": "app", "operator": op, "values": values}]});
        let values = |n: usize| (0..n).map(|i| format!("v{i}")).collect::<Vec<_>>();
        for (selector, offered) in [
            (json!({}), false),
            (many(64), true),
            (many(65), false),
            (rule("In", values(64)), true),
            (rule("In", values(65)), false),
            (rule("Near", values(1)), false),
            (rule("Exists", vec![]), true),
        ] {
            let mut a = on(KindId::Deployment, deployment("web", selector.clone()));
            assert_eq!(offers_pods_of(&a), offered, "{selector}");
            if !offered {
                refuses(&mut a, &selector.to_string());
            }
        }
        for spec in [
            json!({}),
            json!({"selector": {}}),
            json!({"type": "ExternalName", "selector": {"app": "web"}}),
        ] {
            let mut a = on(KindId::Service, object::<ServiceRow>("web", spec.clone()));
            refuses(&mut a, &spec.to_string());
        }
        let mut a = on(
            KindId::Job,
            object::<JobRow>("web", json!({"template": {}})),
        );
        refuses(&mut a, "a Job without a selector");
        a.resources.rows.clear();
        refuses(&mut a, "no row");
    }

    #[test]
    fn it_is_not_offered_while_the_pod_list_cannot_speak_for_the_namespace() {
        let failure = |kind| {
            Some(Failure {
                kind,
                text: "x".into(),
            })
        };
        let mut a = on_web();
        a.pods_listed = false;
        refuses(&mut a, "not read yet");
        let mut a = on_web();
        a.pods_error = failure(ApiFailure::Denied);
        refuses(&mut a, "refused");
        let mut a = on_web();
        a.fallback = Some(Fallback {
            namespace: "demo".into(),
            reason: String::new(),
        });
        refuses(&mut a, "another namespace");
        let mut a = on_web();
        a.resources.error = failure(ApiFailure::Unreachable);
        refuses(&mut a, "the rows are not drawn");
    }

    fn fixture<T: DeserializeOwned>(path: &str) -> T {
        let path = format!("{}/tests/fixtures/{path}.json", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(path).unwrap();
        k8s_openapi::serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn a_captured_object_gives_the_selector_in_its_file() {
        let text = |row: TableRow| row.pods.map(|s| s.to_string());
        for (got, want) in [
            (
                row_of::<DeploymentRow>(&fixture::<Deployment>("deployments/web")),
                "app=web",
            ),
            (
                row_of::<StatefulSetRow>(&fixture::<StatefulSet>("statefulsets/db")),
                "app=db",
            ),
            (
                row_of::<DaemonSetRow>(&fixture::<DaemonSet>("daemonsets/kindnet")),
                "app=kindnet",
            ),
            (
                row_of::<JobRow>(&fixture::<Job>("jobs/broken-job")),
                "batch.kubernetes.io/controller-uid=94cf0fe9-ace5-4848-8765-721d6cff5070",
            ),
            (
                row_of::<ServiceRow>(&fixture::<Service>("services/kube-dns")),
                "k8s-app=kube-dns",
            ),
        ] {
            assert_eq!(text(got).as_deref(), Some(want));
        }
    }

    // A pod's labels are cut before they are kept, so those of the selector are cut the same way.
    #[test]
    fn a_selector_is_cleaned_like_the_labels_it_is_compared_with() {
        let long = "v".repeat(10_000);
        let selector = json!({"matchLabels": {"a\u{1b}pp": "we\u{7}b"},
            "matchExpressions": [{"key": "t", "operator": "In", "values": [long]}]});
        let mut a = on(KindId::Deployment, deployment("web", selector));
        let own = json!({"a\u{1b}pp": "we\u{7}b", "t": long});
        apply_pods(&mut a, KindUpdate::Applied(pod("lab", "odd", own)));
        press(&mut a, KeyCode::Char('P'));
        assert_eq!(names(&a), ["odd"]);
        let PodPick::Labels(selector) = &a.pods_of.as_ref().unwrap().pick;
        let text = selector.to_string();
        assert!(
            text.len() < 1000 && !text.contains(char::is_control),
            "{text}"
        );
    }
}
