use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, HighlightSpacing, List, ListItem, ListState, Padding, Paragraph};

use super::problems::wrap;
use super::{fit_text, popup_block};
use crate::app::{App, ContextName, ContextPicker};
use crate::theme::Theme;

const WIDTH: u16 = 40;
const CLASH_WIDTH: u16 = 72;
// Border and the `▶ ` marker take columns; border and padding take rows.
const FRAME_COLUMNS: usize = 4;
const FRAME_ROWS: u16 = 4;
// `! ` before a warning and the margin after it.
const WARNING_COLUMNS: usize = 4;
// The list keeps at least these rows when a warning is long.
const LIST_MIN: u16 = 3;
const MARK_GAP: &str = "   ";
const CURRENT: &str = "current";
const MARK_JOIN: &str = " · ";
const CLASH: &str = "! name clash";

pub const COMMAND: &str = "kubectl config get-contexts";
pub const HINTS: [&str; 5] = ["j/k move", "⏎ pick", "esc close", "? help", "q quit"];

fn item(name: &ContextName, current: bool, room: usize, t: &Theme) -> ListItem<'static> {
    let clash = !name.warnings.is_empty();
    let marks: Vec<Span> = match (current, clash) {
        (false, false) => vec![],
        (true, false) => vec![Span::styled(CURRENT, t.muted)],
        (false, true) => vec![Span::styled(CLASH, t.warn)],
        (true, true) => vec![
            Span::styled(CURRENT, t.muted),
            Span::styled(MARK_JOIN, t.muted),
            Span::styled(CLASH, t.warn),
        ],
    };
    if marks.is_empty() {
        return ListItem::new(fit_text(&name.shown, room));
    }
    let taken = MARK_GAP.len() + marks.iter().map(Span::width).sum::<usize>();
    let name = fit_text(&name.shown, room.saturating_sub(taken));
    let head = [Span::raw(name), Span::raw(MARK_GAP)];
    ListItem::new(Line::from_iter(head.into_iter().chain(marks)))
}

fn warning_lines(name: &ContextName, room: usize) -> Vec<String> {
    let lines = |warning: &String| {
        let lines = wrap(warning, room.saturating_sub(WARNING_COLUMNS));
        let mark = |(i, line)| format!("{}{line}", if i == 0 { "  ! " } else { "    " });
        lines.into_iter().enumerate().map(mark).collect::<Vec<_>>()
    };
    name.warnings.iter().flat_map(lines).collect()
}

// The last line that fits says that more was cut.
fn cut_lines(mut lines: Vec<String>, rows: usize) -> Vec<String> {
    if lines.len() > rows {
        lines.truncate(rows);
        if let Some(last) = lines.last_mut() {
            *last = format!("{}…", last.trim_end());
        }
    }
    lines
}

pub fn draw_contexts(frame: &mut Frame, body: Rect, app: &App, p: &ContextPicker) {
    let t = &app.theme;
    let clash = p.names.iter().any(|n| !n.warnings.is_empty());
    let width = if clash { CLASH_WIDTH } else { WIDTH }.min(body.width);
    let room = usize::from(width).saturating_sub(FRAME_COLUMNS);
    // As high as the longest warning, so the popup does not jump while moving.
    let heights = p.names.iter().map(|n| warning_lines(n, room).len());
    let wanted = heights.max().filter(|&n| n > 0).map_or(0, |n| n + 1);
    let free = body.height.saturating_sub(FRAME_ROWS + LIST_MIN);
    let notes = u16::try_from(wanted).unwrap_or(u16::MAX).min(free);
    let rows = u16::try_from(p.names.len().max(1)).unwrap_or(u16::MAX);
    let height = rows
        .saturating_add(notes)
        .saturating_add(FRAME_ROWS)
        .min(body.height);
    let area = body.centered(Constraint::Length(width), Constraint::Length(height));
    frame.render_widget(Clear, area);
    let block = popup_block("Context", " ⏎ pick  esc ", t).padding(Padding::vertical(1));
    if let Some(text) = &p.error {
        let line = Line::styled(fit_text(text, room), t.error);
        return frame.render_widget(Paragraph::new(line).block(block).style(t.popup), area);
    }
    let [names, note] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(notes)]).areas(block.inner(area));
    frame.render_widget(block, area);
    draw_names(frame, names, p, room, t);
    let lines = p.names.get(p.at).map(|n| warning_lines(n, room));
    let lines = cut_lines(
        lines.unwrap_or_default(),
        usize::from(notes.saturating_sub(1)),
    );
    let text: Vec<Line> = std::iter::once(Line::default())
        .chain(lines.into_iter().map(|line| Line::styled(line, t.warn)))
        .collect();
    frame.render_widget(Paragraph::new(text).style(t.popup), note);
}

fn draw_names(frame: &mut Frame, area: Rect, p: &ContextPicker, room: usize, t: &Theme) {
    let items = p.names.iter().enumerate();
    let items = items.map(|(i, n)| item(n, p.current == Some(i), room, t));
    let list = List::new(items)
        .style(t.popup)
        .highlight_symbol("▶ ")
        .highlight_spacing(HighlightSpacing::Always)
        .highlight_style(t.selected);
    let mut state = ListState::default().with_selected(Some(p.at));
    frame.render_stateful_widget(list, area, &mut state);
}
