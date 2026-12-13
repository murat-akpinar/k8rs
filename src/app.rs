use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::k8s::{NodeRow, Overview};
use crate::theme::Theme;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    Overview,
    Nodes,
    Pods,
}

pub const TABS: [Tab; 3] = [Tab::Overview, Tab::Nodes, Tab::Pods];

pub struct App {
    pub tab: Tab,
    pub help: bool,
    pub quit: bool,
    pub theme: Theme,
    pub overview: Option<Overview>,
    pub nodes: Vec<NodeRow>,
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

// --- START FEATURE: key-map ---
// The keys of docs/screens.md; while a popup is open only the popup's own keys and q work.
pub fn handle_key(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => app.quit = true,
        KeyCode::Char('?') => app.help = !app.help,
        KeyCode::Esc => (app.help, app.detail) = (false, false),
        _ if app.help || app.detail => {}
        _ if app.tab == Tab::Nodes => node_key(app, key.code),
        code => tab_key(app, code),
    }
}

fn node_key(app: &mut App, code: KeyCode) {
    let len = app.nodes.len();
    match code {
        KeyCode::Char('j') | KeyCode::Down => app.selected = moved(app.selected, len, 1),
        KeyCode::Char('k') | KeyCode::Up => app.selected = moved(app.selected, len, -1),
        KeyCode::Char('g') => app.selected = 0,
        KeyCode::Char('G') => app.selected = len.saturating_sub(1),
        KeyCode::Enter => app.detail = len > 0,
        _ => tab_key(app, code),
    }
}

fn tab_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Char(c) => app.tab = numbered(c).unwrap_or(app.tab),
        KeyCode::Tab => app.tab = next(app.tab),
        _ => {}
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
}
