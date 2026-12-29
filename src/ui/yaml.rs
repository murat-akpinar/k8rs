use std::ops::Range;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::{
    SEARCH_HINTS, draw_current, draw_message, draw_prompt, draw_scrollbar, esc_label, marked_spans,
    search_note, titled_block,
};
use crate::app::{
    App, CONTINUED, YamlView, log_rows, match_ranges, row_count, yaml_indent, yaml_match_row,
    yaml_max_top, yaml_rows, yaml_top, yaml_width,
};
use crate::k8s::{LOG_LINE_MAX, ShellCommand};
use crate::theme::Theme;
use crate::yaml::YamlLine;

const INDENT: &str = " ";
const KIB: usize = 1024;

pub(super) fn command(view: &YamlView) -> ShellCommand {
    view.subject.yaml_command()
}

pub(super) fn hints(app: &App, view: &YamlView) -> Vec<&'static str> {
    if app.typing {
        return SEARCH_HINTS.to_vec();
    }
    let searched = !view.search.text.is_empty();
    let reveal = match (view.doc.as_ref().is_some_and(|d| d.hidden), view.reveal) {
        (false, _) => None,
        (true, false) => Some("v reveal values"),
        (true, true) => Some("v hide values"),
    };
    let mut hints = Vec::new();
    hints.extend(searched.then_some("n/N next / previous"));
    hints.extend(reveal);
    hints.extend((!view.lines().is_empty()).then_some("/ search"));
    hints.extend(["j/k scroll", "g/G top / bottom"]);
    hints.push(if searched {
        "esc clear search"
    } else {
        "esc close"
    });
    hints.extend(["? help", "q quit"]);
    hints
}

fn title(view: &YamlView) -> String {
    let what = view.subject.title();
    let deleted = if view.deleted { " · deleted" } else { "" };
    format!("{what} · YAML{deleted}")
}

// A key is the text up to the first `: ` (or a trailing `:`); a list dash stays with it. It is
// looked for in the first row only: a `: ` further on belongs to the value.
fn first_row(text: &str, whole: bool, found: &[Range<usize>], t: &Theme) -> Line<'static> {
    let at = text
        .find(": ")
        .or_else(|| (whole && text.ends_with(':')).then(|| text.len() - 1));
    let (key, value) = text.split_at(at.map_or(0, |i| i + 1));
    let mut spans = vec![Span::styled(INDENT, t.accent)];
    spans.extend(marked_spans(key, 0, found, t.accent, t));
    spans.extend(marked_spans(value, key.len(), found, t.text, t));
    Line::from(spans)
}

pub(super) fn cut_note(whole: usize) -> String {
    format!(
        "… cut here: {} KiB of {} KiB shown",
        LOG_LINE_MAX / KIB,
        whole.div_ceil(KIB)
    )
}

fn yaml_lines(line: &YamlLine, query: &str, width: usize, t: &Theme) -> Vec<Line<'static>> {
    let rows = yaml_rows(&line.text, width);
    let found = match_ranges(&line.text, query);
    let mark = format!(
        "{INDENT}{:1$}{CONTINUED}",
        "",
        yaml_indent(&line.text, width)
    );
    let continued = |spans: Vec<Span<'static>>| {
        let mark = Span::styled(mark.clone(), t.muted);
        Line::from_iter(std::iter::once(mark).chain(spans))
    };
    let mut lines = vec![first_row(rows[0], rows.len() == 1, &found, t)];
    let mut at = rows[0].len();
    for row in &rows[1..] {
        lines.push(continued(marked_spans(row, at, &found, t.text, t)));
        at += row.len();
    }
    let note = |n| continued(vec![Span::styled(cut_note(n), t.muted)]);
    lines.extend(line.cut_from.map(note));
    lines
}

// The rows on screen; only the lines they come from are built.
fn window(app: &App, view: &YamlView, top: usize, rows: usize) -> Vec<Line<'static>> {
    let width = yaml_width(app);
    let mut above = top;
    let mut shown = Vec::new();
    for line in view.lines() {
        let count = row_count(line, width);
        if above >= count {
            above -= count;
            continue;
        }
        let lines = yaml_lines(line, &view.search.text, width, &app.theme);
        shown.extend(lines.into_iter().skip(above));
        above = 0;
        if shown.len() >= rows {
            break;
        }
    }
    shown.truncate(rows);
    shown
}

fn frame_block<'a>(app: &App, view: &YamlView) -> Block<'a> {
    let t = &app.theme;
    let state = if view.reveal {
        "values shown"
    } else {
        "values hidden"
    };
    let esc = esc_label(app.typing, !view.search.text.is_empty());
    let block = titled_block(title(view), t).title_bottom(
        Line::from(vec![
            Span::styled(esc, t.muted),
            Span::styled("─", t.border),
        ])
        .right_aligned(),
    );
    if view.doc.as_ref().is_some_and(|d| d.hidden) {
        block.title(Line::styled(format!(" {state} "), t.muted).right_aligned())
    } else {
        block
    }
}

// Says that hidden values are not searched whenever some are hidden, never whether one would
// match (security.md).
fn note(view: &YamlView, matches: &[u64]) -> String {
    let Some(doc) = &view.doc else {
        return String::new();
    };
    let note = search_note(&view.search.text, matches, view.search.line);
    if doc.hidden && !view.has_values && matches.is_empty() && !note.is_empty() {
        format!("{note} · hidden values are not searched")
    } else {
        note
    }
}

fn draw_lines(
    frame: &mut Frame,
    body: Rect,
    area: Rect,
    app: &App,
    (view, matches): (&YamlView, &[u64]),
) {
    let t = &app.theme;
    let (top, room) = (yaml_top(app, view), yaml_max_top(app, view));
    let shown = window(app, view, top, usize::from(area.height));
    frame.render_widget(Paragraph::new(shown), area);
    let current = view.search.line.filter(|line| matches.contains(line));
    let row = current.and_then(|line| yaml_match_row(app, view, line));
    draw_current(frame, area, row.map(|row| row as u64), top as u64, t);
    if room > 0 {
        draw_scrollbar(frame, body, top, room, t);
    }
}

pub(super) fn draw_yaml(frame: &mut Frame, body: Rect, app: &App, view: &YamlView) {
    let t = &app.theme;
    let block = frame_block(app, view);
    let inner = block.inner(body);
    frame.render_widget(block, body);
    let rows = u16::try_from(log_rows(app)).unwrap_or(u16::MAX);
    let area = Rect {
        height: rows.min(inner.height),
        ..inner
    };
    let matches = view.matches();
    if view.doc.is_some() {
        draw_lines(frame, body, area, app, (view, &matches));
    } else {
        let name = view.subject.name();
        let text = match &view.error {
            Some(f) => vec![(format!("× Could not read {name}: {}", f.text), true)],
            None => vec![(format!("◌ reading {name}…"), false)],
        };
        draw_message(frame, area, &text, t);
    }
    if app.typing || !view.search.text.is_empty() {
        let prompt = (view.search.text.as_str(), app.typing);
        draw_prompt(frame, inner, prompt, &note(view, &matches), t);
    }
}
