use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::k8s::{KindUpdate, NodeRow, Overview, PodRow, apply_update};
use crate::theme::Theme;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    Overview,
    Nodes,
    Pods,
}

pub const TABS: [Tab; 3] = [Tab::Overview, Tab::Nodes, Tab::Pods];
// The longest name Kubernetes allows; nothing longer can match.
const MAX_FILTER: usize = 253;

pub struct App {
    pub tab: Tab,
    pub help: bool,
    pub quit: bool,
    pub theme: Theme,
    pub overview: Option<Overview>,
    pub nodes: Vec<NodeRow>,
    pub pods: Vec<PodRow>,
    // TODO: Error states box: show these on screen.
    pub nodes_error: Option<String>,
    pub pods_error: Option<String>,
    pub scope: Option<String>,
    pub filter: String,
    pub typing: bool,
    pub picker: Option<usize>,
    pub selected: usize,
    pub detail: bool,
}

impl App {
    pub fn new(theme: Theme) -> Self {
        Self {
            tab: Tab::Overview,
            help: false,
            quit: false,
            theme,
            overview: None,
            nodes: Vec::new(),
            pods: Vec::new(),
            nodes_error: None,
            pods_error: None,
            scope: None,
            filter: String::new(),
            typing: false,
            picker: None,
            selected: 0,
            detail: false,
        }
    }
}

fn next(tab: Tab) -> Tab {
    let i = TABS.iter().position(|&t| t == tab).unwrap_or(0);
    TABS[(i + 1) % TABS.len()]
}

fn moved(selected: usize, len: usize, step: isize) -> usize {
    selected
        .saturating_add_signed(step)
        .min(len.saturating_sub(1))
}

fn numbered(c: char) -> Option<Tab> {
    let n = c.to_digit(10)?.checked_sub(1)?;
    TABS.get(usize::try_from(n).ok()?).copied()
}

pub fn name_matches(name: &str, query: &str) -> bool {
    name.to_lowercase().contains(&query.to_lowercase())
}

pub fn in_scope(app: &App) -> impl Iterator<Item = &PodRow> {
    let scope = app.scope.as_deref();
    app.pods
        .iter()
        .filter(move |p| scope.is_none_or(|ns| ns == p.namespace))
}

pub fn visible_pods(app: &App) -> Vec<&PodRow> {
    in_scope(app)
        .filter(|p| name_matches(&p.name, &app.filter))
        .collect()
}

// A denied namespace list falls back to the namespaces the pods are in.
pub fn namespaces(app: &App) -> Vec<String> {
    match app.overview.as_ref().map(|o| &o.namespaces) {
        Some(Ok(names)) => names.clone(),
        _ => {
            let mut names: Vec<String> = app.pods.iter().map(|p| p.namespace.clone()).collect();
            names.dedup();
            names
        }
    }
}

pub fn apply_nodes(app: &mut App, update: KindUpdate<NodeRow>) {
    let failed = apply_update(&mut app.nodes, update, |a, b| a.name.cmp(&b.name));
    app.nodes_error = failed.map(|text| format!("watch nodes: {text}"));
    clamp_selection(app);
}

pub fn apply_pods(app: &mut App, update: KindUpdate<PodRow>) {
    let by_name = |a: &PodRow, b: &PodRow| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name));
    let failed = apply_update(&mut app.pods, update, by_name);
    app.pods_error = failed.map(|text| format!("watch pods: {text}"));
    clamp_selection(app);
}

fn clamp_selection(app: &mut App) {
    let len = match app.tab {
        Tab::Nodes => app.nodes.len(),
        Tab::Pods => visible_pods(app).len(),
        Tab::Overview => return,
    };
    app.selected = app.selected.min(len.saturating_sub(1));
}

// --- START FEATURE: key-map ---
// The keys of docs/screens.md. Inside the filter prompt every key but Ctrl+C is the prompt's;
// while a popup is open only the popup's own keys, ? and q work.
pub fn handle_key(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    match key.code {
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => app.quit = true,
        code if app.typing => filter_key(app, code),
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = !app.help,
        KeyCode::Esc => close(app),
        _ if app.help || app.detail => {}
        code if app.picker.is_some() => picker_key(app, code),
        code => match app.tab {
            Tab::Nodes => table_key(app, code, app.nodes.len()),
            Tab::Pods => pod_key(app, code),
            Tab::Overview => tab_key(app, code),
        },
    }
}

fn close(app: &mut App) {
    if app.help || app.detail || app.picker.is_some() {
        (app.help, app.detail, app.picker) = (false, false, None);
    } else if app.tab == Tab::Pods {
        set_filter(app, |f| f.clear());
    }
}

fn set_filter(app: &mut App, change: impl FnOnce(&mut String)) {
    change(&mut app.filter);
    app.selected = 0;
}

fn filter_key(app: &mut App, code: KeyCode) {
    let len = visible_pods(app).len();
    match code {
        KeyCode::Esc => {
            app.typing = false;
            set_filter(app, |f| f.clear());
        }
        KeyCode::Enter => app.typing = false,
        KeyCode::Backspace => set_filter(app, |f| {
            f.pop();
        }),
        KeyCode::Up => app.selected = moved(app.selected, len, -1),
        KeyCode::Down => app.selected = moved(app.selected, len, 1),
        KeyCode::Char(c) if !c.is_control() && app.filter.chars().count() < MAX_FILTER => {
            set_filter(app, |f| f.push(c));
        }
        _ => {}
    }
}

fn picker_key(app: &mut App, code: KeyCode) {
    let names = namespaces(app);
    let at = app.picker.unwrap_or(0);
    let len = names.len() + 1;
    app.picker = Some(match code {
        KeyCode::Char('j') | KeyCode::Down => moved(at, len, 1),
        KeyCode::Char('k') | KeyCode::Up => moved(at, len, -1),
        KeyCode::Char('g') => 0,
        KeyCode::Char('G') => len - 1,
        KeyCode::Enter => {
            app.scope = at.checked_sub(1).and_then(|i| names.get(i).cloned());
            app.selected = 0;
            app.picker = None;
            return;
        }
        _ => at,
    });
}

fn pod_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Char('/') => app.typing = true,
        KeyCode::Char('n') => {
            let names = namespaces(app);
            let current = app
                .scope
                .as_ref()
                .and_then(|s| names.iter().position(|n| n == s));
            app.picker = Some(current.map_or(0, |i| i + 1));
        }
        code => table_key(app, code, visible_pods(app).len()),
    }
}

fn table_key(app: &mut App, code: KeyCode, len: usize) {
    match code {
        KeyCode::Char('j') | KeyCode::Down => app.selected = moved(app.selected, len, 1),
        KeyCode::Char('k') | KeyCode::Up => app.selected = moved(app.selected, len, -1),
        KeyCode::Char('g') => app.selected = 0,
        KeyCode::Char('G') => app.selected = len.saturating_sub(1),
        KeyCode::Enter => app.detail = len > 0,
        _ => tab_key(app, code),
    }
}

// Each tab's rows differ, so a new tab starts at its first row.
fn tab_key(app: &mut App, code: KeyCode) {
    let tab = match code {
        KeyCode::Char(c) => numbered(c).unwrap_or(app.tab),
        KeyCode::Tab => next(app.tab),
        _ => app.tab,
    };
    if tab != app.tab {
        (app.tab, app.selected) = (tab, 0);
    }
}
// --- END FEATURE: key-map ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Flavour, theme};
    use ratatui::crossterm::event::KeyEventState;

    fn app() -> App {
        App::new(theme(Flavour::Mocha, true))
    }

    fn press(app: &mut App, code: KeyCode) {
        handle_key(app, KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn number_keys_and_tab_switch_tabs() {
        let mut a = app();
        press(&mut a, KeyCode::Char('3'));
        assert_eq!(a.tab, Tab::Pods);
        press(&mut a, KeyCode::Tab);
        assert_eq!(a.tab, Tab::Overview);
        press(&mut a, KeyCode::Tab);
        assert_eq!(a.tab, Tab::Nodes);
        press(&mut a, KeyCode::Char('1'));
        assert_eq!(a.tab, Tab::Overview);
        press(&mut a, KeyCode::Char('0'));
        press(&mut a, KeyCode::Char('4'));
        assert_eq!(a.tab, Tab::Overview);
    }

    #[test]
    fn question_mark_toggles_help_and_blocks_tab_keys() {
        let mut a = app();
        press(&mut a, KeyCode::Char('?'));
        assert!(a.help);
        press(&mut a, KeyCode::Char('2'));
        assert_eq!(a.tab, Tab::Overview);
        press(&mut a, KeyCode::Char('?'));
        assert!(!a.help);
        press(&mut a, KeyCode::Char('?'));
        press(&mut a, KeyCode::Esc);
        assert!(!a.help);
    }

    fn nodes(n: usize) -> App {
        let mut a = app();
        a.tab = Tab::Nodes;
        a.nodes = (0..n).map(|_| NodeRow::default()).collect();
        a
    }

    #[test]
    fn selection_moves_and_clamps_to_the_rows() {
        let mut a = nodes(3);
        press(&mut a, KeyCode::Char('k'));
        assert_eq!(a.selected, 0);
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Down);
        assert_eq!(a.selected, 2);
        press(&mut a, KeyCode::Up);
        assert_eq!(a.selected, 1);
        press(&mut a, KeyCode::Char('g'));
        assert_eq!(a.selected, 0);
        press(&mut a, KeyCode::Char('G'));
        assert_eq!(a.selected, 2);
        let mut empty = nodes(0);
        press(&mut empty, KeyCode::Char('G'));
        press(&mut empty, KeyCode::Char('j'));
        assert_eq!(empty.selected, 0);
    }

    #[test]
    fn enter_opens_detail_which_blocks_tabs_until_esc() {
        let mut empty = nodes(0);
        press(&mut empty, KeyCode::Enter);
        assert!(!empty.detail);
        let mut a = nodes(2);
        press(&mut a, KeyCode::Enter);
        assert!(a.detail);
        press(&mut a, KeyCode::Char('1'));
        press(&mut a, KeyCode::Char('j'));
        assert_eq!((a.tab, a.selected), (Tab::Nodes, 0));
        press(&mut a, KeyCode::Esc);
        assert!(!a.detail);
        press(&mut a, KeyCode::Char('1'));
        assert_eq!(a.tab, Tab::Overview);
        press(&mut a, KeyCode::Enter);
        assert!(!a.detail);
    }

    #[test]
    fn q_quits_even_with_help_open() {
        let mut a = app();
        press(&mut a, KeyCode::Char('?'));
        press(&mut a, KeyCode::Char('q'));
        assert!(a.quit);
    }

    #[test]
    fn ctrl_c_quits_but_plain_c_does_not() {
        let mut a = app();
        press(&mut a, KeyCode::Char('c'));
        assert!(!a.quit);
        handle_key(
            &mut a,
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        );
        assert!(a.quit);
    }

    #[test]
    fn key_release_is_ignored() {
        let mut a = app();
        let release = KeyEvent::new_with_kind_and_state(
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
            KeyEventState::NONE,
        );
        handle_key(&mut a, release);
        assert!(!a.quit);
    }
    #[test]
    fn name_matches_the_name_only_ignoring_case() {
        assert!(name_matches("web-7d4", "Web"));
        assert!(!name_matches("web-7d4", "lab"));
        assert!(name_matches("web-7d4", ""));
    }

    fn pod(ns: &str, name: &str) -> PodRow {
        PodRow {
            namespace: ns.into(),
            name: name.into(),
            ..PodRow::default()
        }
    }

    fn pods() -> App {
        let mut a = app();
        a.tab = Tab::Pods;
        a.pods = vec![
            pod("demo", "api"),
            pod("demo", "web-1"),
            pod("lab", "web-7d4"),
        ];
        a
    }

    fn names(a: &App) -> Vec<&str> {
        visible_pods(a).iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn the_filter_prompt_takes_every_key_as_text_until_enter_or_esc() {
        let mut a = pods();
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Char('/'));
        assert!(a.typing);
        assert_eq!(a.selected, 1);
        for c in "Wq?3n".chars() {
            press(&mut a, KeyCode::Char(c));
        }
        assert_eq!(
            (a.filter.as_str(), a.quit, a.help, a.tab),
            ("Wq?3n", false, false, Tab::Pods)
        );
        assert_eq!(a.selected, 0);
        for _ in 0..4 {
            press(&mut a, KeyCode::Backspace);
        }
        assert_eq!(names(&a), ["web-1", "web-7d4"]);
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Enter);
        assert!(!a.typing);
        assert_eq!((a.filter.as_str(), a.selected), ("W", 1));
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.filter.as_str(), a.selected), ("", 0));
    }

    #[test]
    fn esc_in_the_prompt_clears_and_ctrl_c_still_quits() {
        let mut a = pods();
        press(&mut a, KeyCode::Char('/'));
        press(&mut a, KeyCode::Char('x'));
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.typing, a.filter.as_str()), (false, ""));
        press(&mut a, KeyCode::Char('/'));
        handle_key(
            &mut a,
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        );
        assert!(a.quit);
    }

    #[test]
    fn the_namespace_picker_scopes_the_pods() {
        let mut a = pods();
        a.overview = None;
        press(&mut a, KeyCode::Char('n'));
        assert_eq!(a.picker, Some(0));
        assert_eq!(namespaces(&a), ["demo", "lab"]);
        press(&mut a, KeyCode::Char('1'));
        assert_eq!(a.tab, Tab::Pods);
        press(&mut a, KeyCode::Char('G'));
        press(&mut a, KeyCode::Char('j'));
        assert_eq!(a.picker, Some(2));
        press(&mut a, KeyCode::Enter);
        assert_eq!((a.picker, a.scope.as_deref()), (None, Some("lab")));
        assert_eq!(names(&a), ["web-7d4"]);
        press(&mut a, KeyCode::Char('n'));
        assert_eq!(a.picker, Some(2));
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.picker, a.scope.as_deref()), (None, Some("lab")));
        press(&mut a, KeyCode::Char('n'));
        press(&mut a, KeyCode::Char('g'));
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.scope, None);
        assert_eq!(in_scope(&a).count(), 3);
    }

    #[test]
    fn enter_opens_the_selected_visible_pod_and_tabs_reset_the_selection() {
        let mut a = pods();
        a.filter = "web".into();
        press(&mut a, KeyCode::Char('G'));
        assert_eq!(a.selected, 1);
        press(&mut a, KeyCode::Enter);
        assert!(a.detail);
        press(&mut a, KeyCode::Esc);
        assert_eq!(a.filter, "web");
        press(&mut a, KeyCode::Char('2'));
        assert_eq!((a.tab, a.selected), (Tab::Nodes, 0));
        a.filter = "nothing".into();
        a.tab = Tab::Pods;
        press(&mut a, KeyCode::Enter);
        assert!(!a.detail);
    }
}
