use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, HighlightSpacing, List, ListItem, ListState, Padding, Paragraph};

use super::problems::wrap;
use super::{fit_text, popup_block};
use crate::app::{App, ContextName, ContextPicker};

const WIDTH: u16 = 46;
const WIDE_WIDTH: u16 = 72;
// Border and the `▶ ` marker take columns; border and padding take rows.
const FRAME_COLUMNS: usize = 4;
const FRAME_ROWS: u16 = 4;
// The indent, `! ` or `× ` before a text and the margin after it.
const WARNING_COLUMNS: usize = 4;
// The list keeps at least these rows when a warning is long.
const LIST_MIN: u16 = 3;
const MARK_GAP: &str = "   ";
const CURRENT: &str = "current";
const MARK_JOIN: &str = " · ";
const PROTECTED: &str = "protected";
const CLASH: &str = "! name clash";

const NO_KEY: &str = "";

// What `p` does on the highlighted context; not offered while the marks cannot be read.
fn mark_hint(app: &App, p: &ContextPicker) -> &'static str {
    match p.names.get(p.at) {
        Some(_) if app.marks.unread.is_some() => NO_KEY,
        Some(name) if app.marks.covers(&name.id) => "p unprotect",
        Some(_) => "p protect",
        None => NO_KEY,
    }
}

pub fn hints(app: &App, p: &ContextPicker) -> Vec<&'static str> {
    let keys = ["j/k move", "⏎ pick", mark_hint(app, p), "esc close"];
    let keys = keys.into_iter().filter(|key| *key != NO_KEY);
    keys.chain(["? help", "q quit"]).collect()
}

// The words after a name: `current · protected · ! name clash`.
fn marks(app: &App, name: &ContextName, current: bool) -> Vec<Span<'static>> {
    let t = &app.theme;
    let words = [
        (current, CURRENT, t.muted),
        (app.marks.covers(&name.id), PROTECTED, t.error),
        (!name.warnings.is_empty(), CLASH, t.warn),
    ];
    let mut spans = Vec::new();
    for (_, word, style) in words.into_iter().filter(|(on, ..)| *on) {
        let join = if spans.is_empty() {
            MARK_GAP
        } else {
            MARK_JOIN
        };
        spans.push(Span::styled(join, t.muted));
        spans.push(Span::styled(word, style));
    }
    spans
}

fn width_of(spans: &[Span]) -> usize {
    spans.iter().map(Span::width).sum()
}

fn item(name: &ContextName, marks: Vec<Span<'static>>, room: usize) -> ListItem<'static> {
    let name = fit_text(&name.shown, room.saturating_sub(width_of(&marks)));
    ListItem::new(Line::from_iter([Span::raw(name)].into_iter().chain(marks)))
}

fn noted(mark: &str, text: &str, style: Style, room: usize) -> Vec<Line<'static>> {
    let lines = wrap(text, room.saturating_sub(WARNING_COLUMNS));
    let row = |(i, line)| {
        let mark = if i == 0 { mark } else { " " };
        Line::styled(format!("  {mark} {line}"), style)
    };
    lines.into_iter().enumerate().map(row).collect()
}

// Why the last key did nothing and what went wrong with the marks files first, then why the name is in doubt.
fn notes(app: &App, name: &ContextName, room: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let note = app.contexts.iter().filter_map(|p| p.note.as_ref());
    let failed = note.chain(&app.marks.unread).chain(&app.mark_error);
    let failed = failed.flat_map(|text| noted("×", text, t.error, room));
    let clash = name.warnings.iter();
    let clash = clash.flat_map(|text| noted("!", text, t.warn, room));
    failed.chain(clash).collect()
}

// The last line that fits says that more was cut.
fn cut_lines(mut lines: Vec<Line<'static>>, rows: usize) -> Vec<Line<'static>> {
    if lines.len() > rows {
        lines.truncate(rows);
        if let Some(last) = lines.last_mut() {
            last.push_span("…");
        }
    }
    lines
}

// Wider when a name with its marks or a text under the list needs it.
fn popup_width(app: &App, p: &ContextPicker) -> u16 {
    let room = usize::from(WIDTH) - FRAME_COLUMNS;
    let row = |(i, name): (usize, &ContextName)| {
        let marks = marks(app, name, p.current == Some(i));
        name.shown.chars().count() + width_of(&marks)
    };
    let texts = p.note.is_some()
        || app.marks.unread.is_some()
        || app.mark_error.is_some()
        || p.names.iter().any(|n| !n.warnings.is_empty());
    if texts || p.names.iter().enumerate().map(row).any(|w| w > room) {
        WIDE_WIDTH
    } else {
        WIDTH
    }
}

pub fn draw_contexts(frame: &mut Frame, body: Rect, app: &App, p: &ContextPicker) {
    let t = &app.theme;
    let width = popup_width(app, p).min(body.width);
    let room = usize::from(width).saturating_sub(FRAME_COLUMNS);
    // As high as the longest text, so the popup does not jump while moving.
    let heights = p.names.iter().map(|n| notes(app, n, room).len());
    let wanted = heights.max().filter(|&n| n > 0).map_or(0, |n| n + 1);
    let free = body.height.saturating_sub(FRAME_ROWS + LIST_MIN);
    let note_rows = u16::try_from(wanted).unwrap_or(u16::MAX).min(free);
    let rows = u16::try_from(p.names.len().max(1)).unwrap_or(u16::MAX);
    let height = rows
        .saturating_add(note_rows)
        .saturating_add(FRAME_ROWS)
        .min(body.height);
    let area = body.centered(Constraint::Length(width), Constraint::Length(height));
    frame.render_widget(Clear, area);
    let keys = ["⏎ pick", mark_hint(app, p), "esc"].into_iter();
    let keys: Vec<&str> = keys.filter(|key| *key != NO_KEY).collect();
    let keys = format!(" {} ", keys.join("  "));
    let block = popup_block("Context", &keys, t).padding(Padding::vertical(1));
    if let Some(text) = &p.error {
        let line = Line::styled(fit_text(text, room), t.error);
        return frame.render_widget(Paragraph::new(line).block(block).style(t.popup), area);
    }
    let [names, note] = Layout::vertical([Constraint::Fill(1), Constraint::Length(note_rows)])
        .areas(block.inner(area));
    frame.render_widget(block, area);
    draw_names(frame, names, app, p, room);
    let lines = p.names.get(p.at).map(|n| notes(app, n, room));
    let rows = usize::from(note_rows.saturating_sub(1));
    let lines = cut_lines(lines.unwrap_or_default(), rows);
    let text: Vec<Line> = [Line::default()].into_iter().chain(lines).collect();
    frame.render_widget(Paragraph::new(text).style(t.popup), note);
}

fn draw_names(frame: &mut Frame, area: Rect, app: &App, p: &ContextPicker, room: usize) {
    let t = &app.theme;
    let items = p.names.iter().enumerate();
    let items = items.map(|(i, n)| item(n, marks(app, n, p.current == Some(i)), room));
    let list = List::new(items)
        .style(t.popup)
        .highlight_symbol("▶ ")
        .highlight_spacing(HighlightSpacing::Always)
        .highlight_style(t.selected);
    let mut state = ListState::default().with_selected(Some(p.at));
    frame.render_stateful_widget(list, area, &mut state);
}
