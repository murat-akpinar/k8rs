use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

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
}

impl App {
    pub fn new(theme: Theme) -> Self {
        Self {
            tab: Tab::Overview,
            help: false,
            quit: false,
            theme,
        }
    }
}

fn next(tab: Tab) -> Tab {
    match tab {
        Tab::Overview => Tab::Nodes,
        Tab::Nodes => Tab::Pods,
        Tab::Pods => Tab::Overview,
    }
}

// --- START FEATURE: key-map ---
// The keys of docs/screens.md; while a popup is open only the popup's own keys and q work.
pub fn handle_key(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = !app.help,
        KeyCode::Esc => app.help = false,
        _ if app.help => {}
        KeyCode::Char('1') => app.tab = Tab::Overview,
        KeyCode::Char('2') => app.tab = Tab::Nodes,
        KeyCode::Char('3') => app.tab = Tab::Pods,
        KeyCode::Tab => app.tab = next(app.tab),
        _ => {}
    }
}
// --- END FEATURE: key-map ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Flavour, theme};
    use ratatui::crossterm::event::{KeyEventState, KeyModifiers};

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
