use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, HighlightSpacing, List, ListItem, ListState, Padding, Paragraph};

use super::{fit_text, popup_block};
use crate::app::{App, ContextPicker};

const WIDTH: u16 = 40;
// Border and the `▶ ` marker take columns; border and padding take rows.
const FRAME_COLUMNS: usize = 4;
const FRAME_ROWS: u16 = 4;
const CURRENT: &str = "   current";

pub const COMMAND: &str = "kubectl config get-contexts";
pub const HINTS: [&str; 5] = ["j/k move", "⏎ pick", "esc close", "? help", "q quit"];

fn item<'a>(name: &str, current: bool, room: usize, app: &App) -> ListItem<'a> {
    let t = &app.theme;
    if !current {
        return ListItem::new(fit_text(name, room));
    }
    let name = fit_text(name, room.saturating_sub(CURRENT.chars().count()));
    ListItem::new(Line::from(vec![
        Span::raw(name),
        Span::styled(CURRENT, t.muted),
    ]))
}

pub fn draw_contexts(frame: &mut Frame, body: Rect, app: &App, p: &ContextPicker) {
    let t = &app.theme;
    let width = WIDTH.min(body.width);
    let room = usize::from(width).saturating_sub(FRAME_COLUMNS);
    let items: Vec<ListItem> = p
        .names
        .iter()
        .enumerate()
        .map(|(i, n)| item(&n.shown, p.current == Some(i), room, app))
        .collect();
    let rows = u16::try_from(items.len().max(1)).unwrap_or(u16::MAX);
    let height = rows.saturating_add(FRAME_ROWS).min(body.height);
    let area = body.centered(Constraint::Length(width), Constraint::Length(height));
    frame.render_widget(Clear, area);
    let block = popup_block("Context", " ⏎ pick  esc ", t).padding(Padding::vertical(1));
    if let Some(text) = &p.error {
        let line = Line::styled(fit_text(text, room), t.error);
        return frame.render_widget(Paragraph::new(line).block(block).style(t.popup), area);
    }
    let list = List::new(items)
        .block(block)
        .style(t.popup)
        .highlight_symbol("▶ ")
        .highlight_spacing(HighlightSpacing::Always)
        .highlight_style(t.selected);
    let mut state = ListState::default().with_selected(Some(p.at));
    frame.render_stateful_widget(list, area, &mut state);
}
