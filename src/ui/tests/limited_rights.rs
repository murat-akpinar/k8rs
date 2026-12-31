use std::cell::RefCell;

use k8s_openapi::serde::de::DeserializeOwned;
use ratatui::crossterm::event::KeyCode::Enter;

use super::*;
use crate::app::{self, Report};
use crate::k8s::tests::try_load_from_stub;
use crate::k8s::{KINDS, TableRow, columns};

// The namespace of the context, as the stub API server has it.
const LAB: &str = "lab";
const ROW: &str = "the-row";
// Also what a user of one namespace may list there.
const VIEW: &[&str] = &[
    "pods",
    "events",
    "deployments",
    "statefulsets",
    "daemonsets",
    "jobs",
    "cronjobs",
    "horizontalpodautoscalers",
    "services",
    "ingresses",
    "networkpolicies",
    "persistentvolumeclaims",
    "configmaps",
    "serviceaccounts",
    "poddisruptionbudgets",
];
const REST: &[&str] = &[
    "nodes",
    "namespaces",
    "ingressclasses",
    "gatewayclasses",
    "gateways",
    "httproutes",
    "persistentvolumes",
    "storageclasses",
    "roles",
    "rolebindings",
    "clusterroles",
    "clusterrolebindings",
    "certificatesigningrequests",
    "certificates",
];

struct User {
    name: &'static str,
    everywhere: &'static [&'static [&'static str]],
    in_lab: &'static [&'static str],
}

const EVERYTHING: User = User {
    name: "may list everything",
    everywhere: &[VIEW, REST],
    in_lab: &[],
};
const VIEWER: User = User {
    name: "view everywhere",
    everywhere: &[VIEW, &["namespaces"]],
    in_lab: &[],
};
const OF_LAB: User = User {
    name: "view in one namespace",
    everywhere: &[],
    in_lab: VIEW,
};
const OF_LAB_AND_DEPLOYMENTS: User = User {
    name: "view in one namespace, Deployments everywhere",
    everywhere: &[&["deployments"]],
    in_lab: VIEW,
};
const PODS_AND_NODES: User = User {
    name: "only pods and nodes",
    everywhere: &[&["pods", "nodes"]],
    in_lab: &[],
};

impl User {
    fn may(&self, list: &str, namespace: Option<&str>) -> bool {
        self.everywhere.iter().any(|lists| lists.contains(&list))
            || (namespace == Some(LAB) && self.in_lab.contains(&list))
    }

    fn given<T>(&self, list: &str, namespace: Option<&str>, rows: Vec<T>) -> KindUpdate<T> {
        match self.may(list, namespace) {
            true => KindUpdate::Listed(rows),
            false => {
                KindUpdate::Failed(broken(ApiFailure::Denied, &format!("{list} is forbidden")))
            }
        }
    }

    // What the load asks for and the server refuses.
    fn refused_paths(&self) -> &'static [&'static str] {
        let mut paths = Vec::new();
        for (path, list, namespace) in [
            ("/api/v1/nodes", "nodes", None),
            ("/api/v1/pods", "pods", None),
            ("/api/v1/namespaces/lab/pods", "pods", Some(LAB)),
            ("/api/v1/namespaces", "namespaces", None),
            ("/api/v1/namespaces/kube-system", "namespaces", None),
        ] {
            if !self.may(list, namespace) {
                paths.push(path);
            }
        }
        paths.leak()
    }

    fn start(&self) -> App {
        let mut app = blank();
        (app.raw_context, app.off_current) = ("dev".into(), true);
        match try_load_from_stub(self.refused_paths()).0 {
            Ok(loaded) => app::apply_loaded(&mut app, loaded),
            Err(err) => {
                app::apply_load_failure(&mut app, Failure::from_error(&err));
                return app;
            }
        }
        self.watch(&mut app);
        app
    }

    // What `start_watchers` reads: no request is made for these lists.
    fn watch(&self, app: &mut App) {
        let own = app.fallback.as_ref().map(|f| f.namespace.clone());
        let own = own.as_deref();
        app::apply_nodes(app, self.given("nodes", None, one("n")));
        app::apply_pods(app, self.given("pods", own, one("web")));
        app::apply_events(app, self.given("events", own, vec![]));
        app::apply_creates(app, self.given("events", own, vec![]));
        app::apply_jobs(app, self.given("jobs", own, vec![]));
        let hpas = self.given("horizontalpodautoscalers", own, vec![]);
        app::apply_hpas(app, hpas);
        app::refresh_problems(app, app.now);
    }

    // The namespace of the kind that was asked for goes to `asked`.
    fn answer(&self, app: &mut App, asked: &RefCell<Option<String>>) {
        if let Some(request) = app.kind_request.take() {
            let kind = app::entry(request.kind);
            let row = TableRow {
                namespace: kind.namespaced.then(|| LAB.into()),
                name: ROW.into(),
                cells: vec![ROW.into(); columns(kind.id).len()],
                ..TableRow::default()
            };
            let update = self.given(kind.kubectl, request.namespace.as_deref(), vec![row]);
            app::apply_kind(app, request.id, update);
            asked.replace(request.namespace);
        }
        if let Some(request) = app.report_request.take() {
            use ReportUpdate::*;
            let ns = request.namespace.as_deref();
            for update in [
                Pdbs(Box::new(self.given("poddisruptionbudgets", ns, one("p")))),
                Services(Box::new(self.given("services", ns, one("s")))),
                Pvcs(Box::new(self.given("persistentvolumeclaims", ns, one("c")))),
                Ingresses(Box::new(self.given("ingresses", ns, one("i")))),
                // The app asks for them without a namespace.
                Csrs(Box::new(self.given(
                    "certificatesigningrequests",
                    None,
                    one("r"),
                ))),
                Certificates(Box::new(self.given("certificates", ns, one("t")))),
            ] {
                app::apply_reports(app, request.id, update);
            }
        }
        refresh_reports(app);
    }
}

fn one<T: DeserializeOwned>(name: &str) -> Vec<T> {
    let object = json!({
        "metadata": {"name": name, "namespace": LAB},
        "spec": {},
        "status": {"phase": "Running", "conditions": [{"type": "Ready",
            "status": "True", "lastTransitionTime": "2026-12-31T00:00:00Z"}]},
    });
    vec![from_value(object).unwrap()]
}

type Need<'a> = (&'a str, Option<&'a str>, &'a str);

// What a view says about each list it reads: `true` when it must stand there, `false` when it must
// not. The words are those of docs/screens.md. A new tab, report or list gets its row here.
fn refusals(user: &User, app: &App, wide: bool) -> Vec<(bool, String)> {
    let own = app.fallback.as_ref().map(|_| LAB);
    // Of the lists a block needs it names only the first that is missing.
    let first = |needs: &[Need]| {
        let missing = needs.iter().position(|(list, ns, _)| !user.may(list, *ns));
        let shown = |(i, need): (usize, &Need)| (missing == Some(i), need.2.to_owned());
        needs.iter().enumerate().map(shown).collect::<Vec<_>>()
    };
    let each = |needs: &[Need]| {
        let shown = |(list, ns, words): &Need| (!user.may(list, *ns), (*words).to_owned());
        needs.iter().map(shown).collect::<Vec<_>>()
    };
    // A block stands in the place of the view and of its notes.
    let or_notes = |block: Vec<(bool, String)>, notes: Vec<(bool, String)>| {
        let blocked = block.iter().any(|(shown, _)| *shown);
        let notes = notes.into_iter().map(|(shown, w)| (shown && !blocked, w));
        block.into_iter().chain(notes).collect()
    };
    let nodes = ("nodes", None, "You may not list nodes in the whole cluster");
    let pods = ("pods", None, "You may not list pods in all namespaces");
    match app.tab {
        Tab::Overview => {
            let names = match wide {
                true => "you may not list namespaces",
                false => "you may not list them",
            };
            let mut all = first(&[
                ("nodes", None, "list + watch nodes"),
                ("pods", None, "list + watch pods in all namespaces"),
            ]);
            all.extend(each(&[
                ("nodes", None, "you may not list nodes"),
                ("namespaces", None, names),
            ]));
            all
        }
        Tab::Nodes => first(&[nodes]),
        Tab::Pods => first(&[pods]),
        Tab::Problems => each(&[
            ("nodes", None, "Nodes are denied (403: list + watch)"),
            ("events", own, "Events are denied (403: list + watch)"),
            ("jobs", own, "Jobs are denied (403: list + watch)"),
            (
                "horizontalpodautoscalers",
                own,
                "HPAs are denied (403: list + watch)",
            ),
        ]),
        Tab::Analysis => match app.report {
            Report::Drain => or_notes(
                first(&[nodes, pods]),
                each(&[(
                    "poddisruptionbudgets",
                    own,
                    "PDBs are denied (403: list + watch)",
                )]),
            ),
            Report::Capacity => first(&[nodes, pods]),
            Report::Waste => each(&[
                ("services", own, "Services are denied (403: list + watch)"),
                (
                    "persistentvolumeclaims",
                    own,
                    "Claims are denied (403: list + watch)",
                ),
                ("ingresses", own, "Ingresses are denied (403: list + watch)"),
            ]),
            Report::Versions => first(&[nodes]),
            Report::Certificates => each(&[
                (
                    "certificates",
                    own,
                    "cert-manager Certificates are denied (403: list + watch)",
                ),
                (
                    "certificatesigningrequests",
                    None,
                    "CSRs are denied (403: list + watch)",
                ),
            ]),
        },
        Tab::Resources => {
            let kind = app::entry(app.resources.kind);
            let ns = app.scope.as_deref().filter(|_| kind.namespaced);
            let words = format!("You may not list {} in ", kind.kubectl);
            vec![(!user.may(kind.kubectl, ns), words)]
        }
    }
}

fn view_name(app: &App) -> String {
    match app.tab {
        Tab::Analysis => format!(
            "Analysis, report {:?}",
            app::REPORTS.iter().position(|r| *r == app.report)
        ),
        Tab::Resources => format!("Resources, {}", app::entry(app.resources.kind).title),
        tab => title(tab).to_owned(),
    }
}

// `picked` is the namespace picked last, `asked` the one of the last request for a kind.
fn check(user: &User, app: &mut App, picked: Option<&str>, asked: Option<&str>) {
    let own = app.fallback.as_ref().map(|_| LAB);
    let kind = app::entry(app.resources.kind);
    let scope = match app.tab {
        Tab::Resources => picked.filter(|_| kind.namespaced),
        Tab::Analysis => own,
        _ => picked.or(own),
    };
    let command = dollar(app);
    let words: Vec<&str> = command.split([' ', ',']).collect();
    let asks_right = command.contains(" auth can-i ");
    for (width, height) in [(80, 24), (120, 36)] {
        (app.width, app.height) = (width, height);
        let rows = screen(width, height, app);
        let text = said_in(&rows);
        let must = |holds: bool, rule: &str| {
            assert!(
                holds,
                "user: {}\nview: {}, {width}×{height}, picked {picked:?}\nrule: {rule}\n$ {command}\n{}",
                user.name,
                view_name(app),
                rows.join("\n")
            );
        };
        must(rows[0].contains("● connected"), "the header is connected");
        must(
            rows[0].contains("ns lab") == scope.is_some(),
            "the header names the namespace only when the view is limited to it",
        );

        let refusals = refusals(user, app, width >= WIDE);
        for (shown, words) in &refusals {
            let rule = match shown {
                true => "a refused list is named",
                false => "only what is refused, and first, is named",
            };
            must(text.contains(words) == *shown, &format!("{rule}: {words}"));
        }
        if refusals.iter().any(|(shown, _)| *shown) {
            for empty in [
                "has no nodes",
                "No pods in",
                "Nothing looks wasted",
                &format!("No {} in", kind.kubectl),
            ] {
                must(
                    !text.contains(empty),
                    &format!("a refused list is not empty: {empty}"),
                );
            }
        } else {
            for word in ["403", "may not list", "denied"] {
                must(
                    !text.contains(word),
                    &format!("nothing is refused here: {word}"),
                );
            }
        }

        must(
            user.may("nodes", None) || !text.contains("Pods and nodes were checked"),
            "nodes that were not read are not called checked",
        );

        match app.tab {
            Tab::Resources => {
                must(asked == scope, &format!("the request is for {asked:?}"));
                let place = match (kind.namespaced, scope) {
                    (false, _) => None,
                    (true, None) => Some("all namespaces"),
                    (true, Some(_)) => Some("namespace lab"),
                };
                if let Some(place) = place {
                    must(text.contains(place), &format!("the title says {place}"));
                }
                must(
                    words.contains(&"-A") == (kind.namespaced && scope.is_none())
                        && command.contains(" -n lab") == scope.is_some(),
                    "the $ line has the scope of the title",
                );
                must(
                    user.may(kind.kubectl, scope) == text.contains(ROW),
                    "the rows are there when the list is allowed",
                );
            }
            Tab::Pods => {
                let place = scope.map_or("Pods · all namespaces", |_| "Pods · namespace lab");
                must(text.contains(place), &format!("the title says {place}"));
                must(
                    words.contains(&"-A") == scope.is_none()
                        && command.contains(" -n lab") == scope.is_some(),
                    "the $ line has the scope of the title",
                );
            }
            _ => {}
        }
        if app.tab != Tab::Resources && !asks_right {
            must(
                !words.contains(&"-A") || user.may("pods", None),
                "-A in the $ line only for all pods",
            );
            must(
                !words.contains(&"nodes") || user.may("nodes", None),
                "nodes in the $ line only for one who may list them",
            );
        }

        let aimed = "kubectl --context dev ";
        must(
            command.matches("kubectl").count() == command.matches(aimed).count(),
            "every kubectl of the $ line asks this cluster",
        );
        for line in text.split("Check it yourself: ").skip(1) {
            must(line.starts_with(aimed), "each check asks this cluster");
        }
    }
}

fn walk(user: &User, app: &mut App, picked: Option<&str>) {
    let asked = RefCell::new(None);
    every_view(app, &mut |app| user.answer(app, &asked), &mut |app| {
        check(user, app, picked, asked.borrow().as_deref())
    });
}

// By the keys, on the tab that is open.
fn pick(app: &mut App, namespace: Option<&str>) {
    press(app, 'n');
    press(app, 'g');
    if let Some(name) = namespace {
        let names = app::namespaces(app);
        let at = names.iter().position(|n| n == name).unwrap();
        (0..=at).for_each(|_| press(app, 'j'));
    }
    press_key(app, Enter);
    assert!(app.picker.is_none());
}

fn every_tab_is_right_for(user: &User) {
    let mut app = user.start();
    assert!(app.overview.is_some(), "{}: the load ended", user.name);
    let own = app.fallback.as_ref().map(|_| LAB);
    assert_eq!(own.is_none(), user.may("pods", None), "{}", user.name);
    walk(user, &mut app, own);
    press(&mut app, '3');
    pick(&mut app, None);
    walk(user, &mut app, own);
    press(&mut app, '6');
    pick(&mut app, None);
    walk(user, &mut app, None);
    press(&mut app, '6');
    pick(&mut app, Some(LAB));
    walk(user, &mut app, Some(LAB));
}

// One test for each user, so that they run side by side.
#[test]
fn every_tab_is_right_for_a_user_who_may_list_everything() {
    // A kind without rights in the lists above would only ever be tried as refused.
    for kind in KINDS {
        assert!(EVERYTHING.may(kind.kubectl, None), "{}", kind.kubectl);
    }
    every_tab_is_right_for(&EVERYTHING);
}

#[test]
fn every_tab_is_right_for_a_user_with_view_everywhere() {
    every_tab_is_right_for(&VIEWER);
}

#[test]
fn every_tab_is_right_for_a_user_of_one_namespace() {
    every_tab_is_right_for(&OF_LAB);
}

#[test]
fn every_tab_is_right_for_a_user_of_one_namespace_with_deployments_everywhere() {
    every_tab_is_right_for(&OF_LAB_AND_DEPLOYMENTS);
}

#[test]
fn every_tab_is_right_for_a_user_with_only_pods_and_nodes() {
    every_tab_is_right_for(&PODS_AND_NODES);
}

#[test]
fn a_user_without_pods_is_told_which_namespace_was_tried_and_what_helps() {
    let user = User {
        name: "no pods anywhere",
        everywhere: &[],
        in_lab: &[],
    };
    let mut app = user.start();
    assert!(app.overview.is_none());
    for (width, height) in [(80, 24), (120, 36)] {
        (app.width, app.height) = (width, height);
        let text = said(width, height, &app);
        for words in [
            "You may not list pods here (403 Forbidden)",
            "k8rs tried all namespaces, then namespace lab.",
            "kubectl --context dev config set-context dev --namespace=<namespace>",
        ] {
            assert!(text.contains(words), "{width}×{height}, {words}: {text}");
        }
    }
}
