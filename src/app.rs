use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::k8s::Overview;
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
}

impl App {
    pub fn new(theme: Theme) -> Self {
        Self {
            tab: Tab::Overview,
            help: false,
            quit: false,
            theme,
            overview: None,
        }
    }
}

fn next(tab: Tab) -> Tab {
    let i = TABS.iter().position(|&t| t == tab).unwrap_or(0);
    TABS[(i + 1) % TABS.len()]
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
        KeyCode::Esc => app.help = false,
        _ if app.help => {}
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
