use ratatui::crossterm::event::KeyCode;

use super::describe::api_kind;
use super::resources::change_kind;
use super::{App, Tab, entry, go_to, moved};
use crate::k8s::{KINDS, KindId};

// The longest name of a kind Kubernetes allows.
const MAX_TEXT: usize = 63;

// --- START FEATURE: go-to-kind ---
#[derive(Default)]
pub struct Jump {
    pub text: String,
    // The highlighted row of `places(text)`.
    pub at: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Pods,
    Nodes,
    Kind(KindId),
}

impl Place {
    // The kubectl short name and the plural, as the box draws them.
    pub fn label(self) -> (Option<&'static str>, &'static str) {
        match self {
            Self::Pods => (Some("po"), "Pods"),
            Self::Nodes => (Some("no"), "Nodes"),
            Self::Kind(id) => (entry(id).short, entry(id).title),
        }
    }

    fn singular(self) -> &'static str {
        match self {
            Self::Pods => "Pod",
            Self::Nodes => "Node",
            Self::Kind(id) => api_kind(id),
        }
    }
}

// 0 for a whole name, 1 for the start of one, 2 for a part.
fn rank(place: Place, text: &str) -> Option<u8> {
    let (short, plural) = place.label();
    let rank_of = |name: String| match name.find(text)? {
        0 if name.len() == text.len() => Some(0),
        0 => Some(1),
        _ => Some(2),
    };
    let names = short.into_iter().chain([place.singular(), plural]);
    names.filter_map(|n| rank_of(n.to_lowercase())).min()
}

// The best match first; in one rank the order of the sub-tabs.
pub fn places(text: &str) -> Vec<Place> {
    let text = text.to_lowercase();
    let kinds = KINDS.iter().map(|e| Place::Kind(e.id));
    let all = [Place::Pods, Place::Nodes].into_iter().chain(kinds);
    let mut found: Vec<(u8, Place)> = all
        .filter_map(|place| Some((rank(place, &text)?, place)))
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, place)| place).collect()
}

// What is open already stays as it is. The pods of an object end, as with a tab key.
fn go_to_place(app: &mut App, place: Place) {
    let tab = match place {
        Place::Pods => Tab::Pods,
        Place::Nodes => Tab::Nodes,
        Place::Kind(_) => Tab::Resources,
    };
    if app.tab != tab || app.pods_of.is_some() {
        go_to(app, tab);
    }
    // Its request replaces the one of `go_to`, so one goes out.
    if let Place::Kind(id) = place {
        change_kind(app, id);
    }
}

pub(super) fn jump_key(app: &mut App, code: KeyCode) {
    let Some(jump) = app.jump.as_mut() else {
        return;
    };
    let places = places(&jump.text);
    match code {
        KeyCode::Esc => app.jump = None,
        KeyCode::Up => jump.at = moved(jump.at, places.len(), -1),
        KeyCode::Down => jump.at = moved(jump.at, places.len(), 1),
        KeyCode::Backspace => {
            jump.text.pop();
            jump.at = 0;
        }
        KeyCode::Char(c) if !c.is_control() && jump.text.chars().count() < MAX_TEXT => {
            jump.text.push(c);
            jump.at = 0;
        }
        KeyCode::Enter => {
            if let Some(&place) = places.get(jump.at) {
                app.jump = None;
                go_to_place(app, place);
            }
        }
        _ => {}
    }
}
// --- END FEATURE: go-to-kind ---

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers};

    use super::*;
    use crate::app::pods_of_tests::{on_node, on_web, over_web};
    use crate::app::{
        Ask, NamePrompt, Picker, ShellPick, TABS, Tab, handle_key, handle_paste, number,
        open_contexts, reset_for_context,
    };
    use crate::k8s::{Clashes, KINDS};
    use crate::theme::{Flavour, theme};

    fn press(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn keys(a: &mut App, text: &str) {
        text.chars().for_each(|c| press(a, KeyCode::Char(c)));
    }

    fn jump(a: &mut App, text: &str) {
        keys(a, &format!(":{text}"));
        press(a, KeyCode::Enter);
    }

    fn typed(a: &App) -> Option<(&str, usize)> {
        a.jump.as_ref().map(|j| (j.text.as_str(), j.at))
    }

    // On `tab`, with Deployments the last kind, its filter "web", and no request waiting.
    fn on_tab(tab: Tab) -> App {
        let mut a = on_web();
        press(&mut a, KeyCode::Char('1'));
        a.resources.row_filter = "web".into();
        if tab != Tab::Overview {
            keys(&mut a, &number(tab).to_string());
        }
        assert_eq!(a.tab, tab);
        a.kind_request = None;
        a
    }

    fn asked(a: &mut App) -> Option<KindId> {
        a.kind_request.take().map(|r| r.kind)
    }

    #[test]
    fn every_kind_is_opened_by_its_short_name_singular_and_plural() {
        // As `kubectl api-resources` of kind-k8rs prints NAME, SHORTNAMES and KIND.
        let names = "deployments deploy deployment|statefulsets sts statefulset|\
            daemonsets ds daemonset|jobs job|cronjobs cj cronjob|\
            horizontalpodautoscalers hpa horizontalpodautoscaler|services svc service|\
            ingresses ing ingress|ingressclasses ingressclass|networkpolicies netpol networkpolicy|\
            gatewayclasses gc gatewayclass|gateways gtw gateway|httproutes httproute|\
            persistentvolumeclaims pvc persistentvolumeclaim|persistentvolumes pv persistentvolume|\
            storageclasses sc storageclass|configmaps cm configmap|\
            serviceaccounts sa serviceaccount|roles role|rolebindings rolebinding|\
            clusterroles clusterrole|clusterrolebindings clusterrolebinding|events ev event";
        let names: Vec<&str> = names.split('|').collect();
        assert_eq!(names.len(), KINDS.len(), "a new kind needs its names here");
        for (names, kind) in names.into_iter().zip(KINDS) {
            for name in names.split_whitespace() {
                for name in [name.to_owned(), name.to_uppercase()] {
                    let mut a = on_tab(Tab::Problems);
                    jump(&mut a, &name);
                    assert_eq!(
                        (a.tab, a.resources.kind),
                        (Tab::Resources, kind.id),
                        "{name}"
                    );
                    assert_eq!(asked(&mut a), Some(kind.id), "{name}");
                    assert!(a.jump.is_none(), "{name}");
                }
            }
        }
    }

    #[test]
    fn pods_and_nodes_have_names_too() {
        for (names, tab) in [("po pod pods PO", Tab::Pods), ("no node nodes", Tab::Nodes)] {
            for name in names.split_whitespace() {
                let mut a = on_tab(Tab::Overview);
                jump(&mut a, name);
                assert_eq!((a.tab, asked(&mut a)), (tab, None), "{name}");
                assert!(a.jump.is_none());
            }
        }
    }

    #[test]
    fn an_exact_name_comes_first_then_a_start_then_a_part() {
        let kind = Place::Kind;
        assert_eq!(places("pv"), [kind(KindId::Pv), kind(KindId::Pvc)]);
        assert_eq!(
            places("gateway"),
            [KindId::Gateway, KindId::GatewayClass].map(kind)
        );
        assert_eq!(
            places("job"),
            [KindId::Job, KindId::CronJob].map(kind),
            "a name that only holds it is last"
        );
        assert_eq!(
            places("rolebinding"),
            [KindId::RoleBinding, KindId::ClusterRoleBinding].map(kind)
        );
        assert_eq!(
            places("po"),
            [Place::Pods, kind(KindId::Hpa), kind(KindId::NetworkPolicy)],
        );
        assert_eq!(places("xyz"), []);
        let all = places("");
        assert_eq!(all[..2], [Place::Pods, Place::Nodes]);
        let kinds: Vec<Place> = KINDS.iter().map(|e| kind(e.id)).collect();
        assert_eq!(all[2..], kinds, "the order of the sub-tabs");
    }

    #[test]
    fn the_box_takes_text_and_moves_with_the_arrows_only() {
        let mut a = on_tab(Tab::Pods);
        keys(&mut a, ":");
        assert_eq!(typed(&a), Some(("", 0)));
        keys(&mut a, "q?rx16jkgG/:");
        assert_eq!(typed(&a), Some(("q?rx16jkgG/:", 0)));
        assert!(!a.quit && !a.help && !a.typing && !a.contexts_loading && a.tab == Tab::Pods);
        for _ in 0..13 {
            press(&mut a, KeyCode::Backspace);
        }
        assert_eq!(typed(&a), Some(("", 0)), "one more than there is");
        press(&mut a, KeyCode::Up);
        assert_eq!(typed(&a), Some(("", 0)));
        keys(&mut a, "pv");
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Down);
        assert_eq!(typed(&a), Some(("pv", 1)), "the last row");
        for key in [
            KeyCode::Tab,
            KeyCode::BackTab,
            KeyCode::Left,
            KeyCode::Delete,
        ] {
            press(&mut a, key);
            assert_eq!((typed(&a), a.tab), (Some(("pv", 1)), Tab::Pods), "{key:?}");
        }
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.resources.kind, KindId::Pvc, "the highlighted one");

        for change in [KeyCode::Char('c'), KeyCode::Backspace] {
            let mut a = on_tab(Tab::Pods);
            keys(&mut a, ":pv");
            press(&mut a, KeyCode::Down);
            press(&mut a, change);
            assert_eq!(typed(&a).map(|t| t.1), Some(0), "new text, first row");
        }
        let mut a = on_tab(Tab::Pods);
        keys(&mut a, ":p");
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        handle_key(&mut a, ctrl_c);
        assert!(a.quit);
    }

    #[test]
    fn the_text_ends_at_63_characters_and_takes_no_paste_and_no_control_character() {
        let mut a = on_tab(Tab::Pods);
        keys(&mut a, ":");
        handle_paste(&mut a, "pvc");
        press(&mut a, KeyCode::Char('\u{1b}'));
        assert_eq!(typed(&a), Some(("", 0)));
        keys(&mut a, &"é".repeat(70));
        assert_eq!(typed(&a).map(|t| t.0.chars().count()), Some(63));
        press(&mut a, KeyCode::Enter);
        assert!(a.jump.is_some() && a.tab == Tab::Pods, "nothing to open");
        assert_eq!(asked(&mut a), None);
    }

    #[test]
    fn esc_enter_and_a_context_switch_close_the_box() {
        for tab in TABS {
            let mut a = on_tab(tab);
            a.filter = "kept".into();
            asked(&mut a);
            let id = a.resources.id;
            keys(&mut a, ":pvc");
            assert!(a.jump.is_some(), "{tab:?}");
            press(&mut a, KeyCode::Esc);
            assert!(a.jump.is_none(), "{tab:?}");
            assert_eq!((a.tab, a.resources.id), (tab, id));
            assert_eq!(
                (a.filter.as_str(), a.resources.row_filter.as_str()),
                ("kept", "web")
            );
            keys(&mut a, ":");
            assert_eq!(typed(&a), Some(("", 0)), "it starts empty");
            reset_for_context(&mut a, "other".into());
            assert!(a.jump.is_none());
        }
        let mut a = over_web();
        keys(&mut a, ":pvc");
        press(&mut a, KeyCode::Esc);
        assert!(a.pods_of.is_some(), "only the box");
    }

    #[test]
    fn the_same_kind_asks_once_from_another_tab_and_keeps_its_filter() {
        for tab in TABS.into_iter().filter(|&t| t != Tab::Resources) {
            let mut a = on_tab(tab);
            jump(&mut a, "deploy");
            assert_eq!((a.tab, a.selected), (Tab::Resources, 0), "{tab:?}");
            assert_eq!(asked(&mut a), Some(KindId::Deployment), "{tab:?}");
            assert_eq!(a.resources.row_filter, "web", "{tab:?}");
        }
        let mut a = over_web();
        a.resources.row_filter = "web".into();
        a.kind_request = None;
        jump(&mut a, "deploy");
        assert!(a.pods_of.is_none() && a.tab == Tab::Resources);
        assert_eq!(asked(&mut a), Some(KindId::Deployment));
        assert_eq!(a.resources.row_filter, "web");

        let mut a = on_web();
        a.resources.row_filter = "web".into();
        (a.kind_request, a.selected) = (None, 1);
        let id = a.resources.id;
        jump(&mut a, "deploy");
        assert!(a.jump.is_none() && a.kind_request.is_none(), "only closes");
        assert_eq!((a.selected, a.resources.id), (1, id));
        assert_eq!(a.resources.rows.len(), 3);
        assert_eq!(a.resources.row_filter, "web");
    }

    #[test]
    fn another_kind_asks_once_from_every_tab_drops_the_filter_and_keeps_the_namespace() {
        let from = TABS.map(on_tab).into_iter().chain([over_web(), on_node()]);
        for mut a in from {
            let tab = a.tab;
            a.kind_request = None;
            jump(&mut a, "svc");
            assert_eq!((a.tab, a.resources.kind), (Tab::Resources, KindId::Service));
            assert!(
                a.resources.row_filter.is_empty() && a.pods_of.is_none(),
                "{tab:?}"
            );
            let request = a.kind_request.take().expect("a request");
            assert_eq!(request.kind, KindId::Service);
            assert_eq!(request.id, a.resources.id, "the answer is current");
            assert_eq!(request.namespace.as_deref(), Some("demo"));
            assert_eq!(a.scope.as_deref(), Some("demo"));
        }
    }

    #[test]
    fn leaving_analysis_by_the_box_stops_its_lists() {
        let mut a = on_tab(Tab::Analysis);
        assert!(a.report_request.is_some());
        jump(&mut a, "svc");
        assert!(a.report_request.is_none());
    }

    #[test]
    fn the_tab_that_is_open_only_closes_the_box() {
        for (tab, name) in [(Tab::Pods, "po"), (Tab::Nodes, "no")] {
            let mut a = on_tab(tab);
            (a.selected, a.filter) = (1, "kept".into());
            jump(&mut a, name);
            assert!(a.jump.is_none());
            assert_eq!((a.tab, a.selected, asked(&mut a)), (tab, 1, None));
            assert_eq!(a.filter, "kept");
        }
        let mut a = over_web();
        a.kind_request = None;
        jump(&mut a, "po");
        assert!(a.pods_of.is_none(), "all pods, as 3 does");
        assert_eq!((a.tab, a.selected, asked(&mut a)), (Tab::Pods, 0, None));
        assert_eq!((a.filter.as_str(), a.scope.as_deref()), ("0", Some("demo")));
    }

    #[test]
    fn a_colon_is_text_in_a_filter_and_a_search() {
        for tab in [Tab::Nodes, Tab::Pods, Tab::Resources] {
            let mut a = on_tab(tab);
            a.resources.row_filter.clear();
            keys(&mut a, "/:");
            assert!(a.jump.is_none() && a.typing);
            let text = [&a.node_filter, &a.filter, &a.resources.row_filter];
            assert!(text.iter().any(|t| t.ends_with(':')), "{tab:?}");
        }
        let mut a = over_web();
        keys(&mut a, "y");
        a.typing = true;
        keys(&mut a, ":");
        assert!(a.jump.is_none());
        assert_eq!(a.yaml.as_ref().map(|v| v.search.text.as_str()), Some(":"));
    }

    // Opens something over the tab, or changes what the key needs.
    type Opened = (&'static str, fn(&mut App));

    const OVER_PODS: [Opened; 15] = [
        ("popup", |a| press(a, KeyCode::Enter)),
        ("help", |a| keys(a, "?")),
        ("log", |a| keys(a, "l")),
        ("describe", |a| keys(a, "d")),
        ("yaml", |a| keys(a, "y")),
        ("context names", |a| keys(a, "x")),
        ("contexts", |a| {
            open_contexts(
                a,
                Ok((vec!["dev".into()], Clashes::new())),
                Default::default(),
                "dev",
            );
        }),
        ("namespaces", |a| {
            a.picker = Some(Picker { at: 0, name: None })
        }),
        ("shell containers", |a| {
            a.shell_pick = Some(ShellPick {
                namespace: "lab".into(),
                pod: "web-1".into(),
                uid: "u".into(),
                targets: vec![],
                at: 0,
            });
        }),
        ("delete", |a| press(a, KeyCode::Delete)),
        ("forward", |a| {
            press(a, KeyCode::Down);
            keys(a, "w");
        }),
        ("help over a dialog", |a| {
            press(a, KeyCode::Delete);
            a.help = true;
        }),
        ("name prompt", |a| {
            a.name_prompt = Some(NamePrompt {
                ask: Ask::RemoveMark,
                id: "dev".into(),
                shown: "dev".into(),
                name_clash: false,
                typed: String::new(),
            });
        }),
        ("drain of a node", |a| a.drain.open = Some("n1".into())),
        ("before the first load", |a| a.overview = None),
    ];

    #[test]
    fn a_colon_opens_nothing_while_something_else_is_open() {
        for (what, open) in OVER_PODS {
            let mut a = over_web();
            keys(&mut a, ":");
            assert!(a.jump.is_some(), "it opens without {what}");
            press(&mut a, KeyCode::Esc);
            open(&mut a);
            keys(&mut a, ":");
            assert!(a.jump.is_none(), "{what}");
        }
        let mut a = on_web();
        a.kind_request = None;
        keys(&mut a, "s:");
        assert!(a.scale.is_some() && a.jump.is_none());
        let mut a = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        for key in ['1', '2', '3', '4', '5', '6'] {
            keys(&mut a, &format!("{key}:"));
            assert!(a.jump.is_none(), "nothing is loaded, tab {key}");
        }
    }
}
