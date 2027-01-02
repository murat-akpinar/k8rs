use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, HighlightSpacing, List, ListItem, ListState, Padding, Paragraph};

use super::problems::wrap;
use super::undo::cells;
use super::{draw_scrollbar, fit_start, fit_text, popup_block};
use crate::app::{App, ContextName, ContextPicker};
use crate::k8s::{ShellCommand, contexts_command};
use crate::kubeconfigs::{is_usable, shown_file};
use crate::theme::Theme;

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

const UNREAD: &str = "cannot be read";
// What a path keeps at its end in a row that is too long.
const PATH_MIN: usize = 16;

const NO_KEY: &str = "";

// What `p` does on the highlighted context; not offered while the marks cannot be read.
fn mark_hint(app: &App, p: &ContextPicker) -> &'static str {
    match p.names.get(p.at) {
        Some(_) if app.marks.unread.is_some() || p.has_problem() => NO_KEY,
        Some(name) if app.marks.covers(&name.id) => "p unprotect",
        Some(_) => "p protect",
        None => NO_KEY,
    }
}

fn pick_hint(p: &ContextPicker) -> &'static str {
    if p.has_problem() { NO_KEY } else { "⏎ pick" }
}

fn forget_hint(p: &ContextPicker) -> &'static str {
    match p.names.get(p.at) {
        Some(name) if name.is_of_dir() => "D remove dir",
        Some(name) if name.listed.is_some() => "D remove file",
        _ => NO_KEY,
    }
}

fn add_hint(p: &ContextPicker) -> &'static str {
    if p.can_add() { "A add file" } else { NO_KEY }
}

// The contexts of the highlighted row's file.
pub fn command(p: &ContextPicker) -> ShellCommand {
    let name = p.names.get(p.at);
    // kubectl reads no directory.
    let is_hidden = name.is_some_and(|n| n.is_hidden || n.is_dir);
    let file = name.and_then(|n| n.id.file.as_deref());
    contexts_command(file.filter(|file| is_usable(file) && !is_hidden))
}

fn own_hints(app: &App, p: &ContextPicker) -> [&'static str; 4] {
    [pick_hint(p), mark_hint(app, p), add_hint(p), forget_hint(p)]
}

pub fn hints(app: &App, p: &ContextPicker) -> Vec<&'static str> {
    let own = own_hints(app, p);
    let keys = ["j/k move"].into_iter().chain(own).chain(["esc close"]);
    let keys = keys.filter(|key| *key != NO_KEY);
    keys.chain(["? help", "q quit"]).collect()
}

fn path_of(name: &ContextName) -> Option<String> {
    let file = name.id.file.as_deref();
    file.filter(|_| name.problem.is_none()).map(shown_file)
}

// The words after a name and its path: `current · protected · ! name clash`.
fn marks(app: &App, name: &ContextName, current: bool) -> Vec<Span<'static>> {
    let t = &app.theme;
    let unread = name.problem.is_some();
    let words = [
        (unread, UNREAD, t.error),
        (current, CURRENT, t.muted),
        (!unread && app.marks.covers(&name.id), PROTECTED, t.error),
        (!name.warnings.is_empty(), CLASH, t.warn),
    ];
    let mut spans = Vec::new();
    for (_, word, style) in words.into_iter().filter(|(on, ..)| *on) {
        let join = if spans.is_empty() && path_of(name).is_none() {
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

// The words stay whole. The path loses its start first, then the name: the clusters of one account
// differ at the end. A file without contexts has only its path.
fn item(
    name: &ContextName,
    marks: Vec<Span<'static>>,
    room: usize,
    t: &Theme,
) -> ListItem<'static> {
    let room = room.saturating_sub(width_of(&marks));
    let (shown, path) = match path_of(name) {
        Some(path) => {
            let room = room.saturating_sub(MARK_GAP.len());
            let left = room.saturating_sub(cells(&name.shown));
            let path = fit_start(&path, left.max(PATH_MIN).min(room));
            let shown = fit_start(&name.shown, room.saturating_sub(cells(&path)));
            (shown, format!("{MARK_GAP}{path}"))
        }
        None if name.problem.is_some() => (fit_start(&name.shown, room), String::new()),
        None => (fit_text(&name.shown, room), String::new()),
    };
    let start = [Span::raw(shown), Span::styled(path, t.muted)];
    ListItem::new(Line::from_iter(start.into_iter().chain(marks)))
}

pub(super) fn noted(mark: &str, text: &str, style: Style, room: usize) -> Vec<Line<'static>> {
    let lines = wrap(text, room.saturating_sub(WARNING_COLUMNS));
    let row = |(i, line)| {
        let mark = if i == 0 { mark } else { " " };
        Line::styled(format!("  {mark} {line}"), style)
    };
    lines.into_iter().enumerate().map(row).collect()
}

// Why the last key did nothing, what is wrong with the row's file, the marks files, the own
// kubeconfig and the list of added files first, then why the name is in doubt and
// who can read its file.
fn notes(app: &App, p: &ContextPicker, at: usize, room: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let name = p.names.get(at);
    // Without any row it stands in the place of the list.
    let own_error = p.error.as_ref().filter(|_| name.is_some());
    let failed = p.note.iter().chain(name.and_then(|n| n.problem.as_ref()));
    let failed = failed.chain(&app.marks.unread).chain(&app.mark_error);
    let failed = failed.chain(&app.file_error);
    let failed = failed.chain(own_error).chain(&p.list_error);
    let failed = failed.flat_map(|text| noted("×", text, t.error, room));
    let doubts = name
        .into_iter()
        .flat_map(|n| n.warnings.iter().chain(&n.exposed));
    let doubts = doubts.chain(&p.list_warning);
    let doubts = doubts.flat_map(|text| noted("!", text, t.warn, room));
    failed.chain(doubts).collect()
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
        || app.file_error.is_some()
        || p.list_error.is_some()
        || (p.error.is_some() && !p.names.is_empty())
        || p.names
            .iter()
            .any(|n| !n.warnings.is_empty() || n.id.file.is_some());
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
    let heights = (0..p.names.len().max(1)).map(|at| notes(app, p, at, room).len());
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
    let keys = own_hints(app, p).into_iter().chain(["esc"]);
    let keys: Vec<&str> = keys.filter(|key| *key != NO_KEY).collect();
    let keys = format!(" {} ", keys.join("  "));
    let block = popup_block("Context", &keys, t).padding(Padding::vertical(1));
    let [names, note] = Layout::vertical([Constraint::Fill(1), Constraint::Length(note_rows)])
        .areas(block.inner(area));
    frame.render_widget(block, area);
    match &p.error {
        Some(text) if p.names.is_empty() => {
            let line = Line::styled(fit_text(text, room), t.error);
            frame.render_widget(Paragraph::new(line).style(t.popup), names);
        }
        _ => {
            draw_names(frame, names, app, p, room);
            if p.names.len() > usize::from(names.height) {
                // On the border: a blank row stands above and below the names.
                let border = Rect::new(area.x, names.y - 1, area.width, names.height + 2);
                draw_scrollbar(frame, border, p.at, p.names.len(), t);
            }
        }
    }
    let lines = notes(app, p, p.at, room);
    let rows = usize::from(note_rows.saturating_sub(1));
    let lines = cut_lines(lines, rows);
    let text: Vec<Line> = [Line::default()].into_iter().chain(lines).collect();
    frame.render_widget(Paragraph::new(text).style(t.popup), note);
}

fn draw_names(frame: &mut Frame, area: Rect, app: &App, p: &ContextPicker, room: usize) {
    let t = &app.theme;
    let items = p.names.iter().enumerate();
    let items = items.map(|(i, n)| item(n, marks(app, n, p.current == Some(i)), room, t));
    let list = List::new(items)
        .style(t.popup)
        .highlight_symbol("▶ ")
        .highlight_spacing(HighlightSpacing::Always)
        .highlight_style(t.selected);
    let mut state = ListState::default().with_selected(Some(p.at));
    frame.render_stateful_widget(list, area, &mut state);
}
