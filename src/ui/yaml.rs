use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::{draw_message, draw_scrollbar, titled_block};
use crate::app::{
    App, CONTINUED, YamlView, log_rows, row_count, yaml_indent, yaml_max_top, yaml_rows, yaml_top,
    yaml_width,
};
use crate::k8s::{LOG_LINE_MAX, ShellCommand};
use crate::theme::Theme;
use crate::yaml::YamlLine;

const INDENT: &str = " ";
const KIB: usize = 1024;

pub(super) fn command(view: &YamlView) -> ShellCommand {
    view.subject.yaml_command()
}

pub(super) fn hints(view: &YamlView) -> Vec<&'static str> {
    let reveal = match (view.doc.as_ref().is_some_and(|d| d.hidden), view.reveal) {
        (false, _) => None,
        (true, false) => Some("v reveal values"),
        (true, true) => Some("v hide values"),
    };
    let rest = [
        "j/k scroll",
        "g/G top / bottom",
        "esc close",
        "? help",
        "q quit",
    ];
    reveal.into_iter().chain(rest).collect()
}

fn title(view: &YamlView) -> String {
    let what = view.subject.title();
    let deleted = if view.deleted { " · deleted" } else { "" };
    format!("{what} · YAML{deleted}")
}

// A key is the text up to the first `: ` (or a trailing `:`); a list dash stays with it. It is
// looked for in the first row only: a `: ` further on belongs to the value.
fn first_row<'a>(text: &str, whole: bool, t: &Theme) -> Line<'a> {
    let at = text
        .find(": ")
        .or_else(|| (whole && text.ends_with(':')).then(|| text.len() - 1));
    let (key, value) = text.split_at(at.map_or(0, |i| i + 1));
    Line::from(vec![
        Span::styled(format!("{INDENT}{key}"), t.accent),
        Span::styled(value.to_owned(), t.text),
    ])
}

pub(super) fn cut_note(whole: usize) -> String {
    format!(
        "… cut here: {} KiB of {} KiB shown",
        LOG_LINE_MAX / KIB,
        whole.div_ceil(KIB)
    )
}

fn yaml_lines<'a>(line: &YamlLine, width: usize, t: &Theme) -> Vec<Line<'a>> {
    let rows = yaml_rows(&line.text, width);
    let mark = format!(
        "{INDENT}{:1$}{CONTINUED}",
        "",
        yaml_indent(&line.text, width)
    );
    let continued = |text: String, style| {
        Line::from(vec![
            Span::styled(mark.clone(), t.muted),
            Span::styled(text, style),
        ])
    };
    let mut lines = vec![first_row(rows[0], rows.len() == 1, t)];
    lines.extend(rows[1..].iter().map(|r| continued((*r).to_owned(), t.text)));
    lines.extend(line.cut_from.map(|n| continued(cut_note(n), t.muted)));
    lines
}

// The rows on screen; only the lines they come from are built.
fn window<'a>(
    lines: &[YamlLine],
    top: usize,
    rows: usize,
    width: usize,
    t: &Theme,
) -> Vec<Line<'a>> {
    let mut above = top;
    let mut shown = Vec::new();
    for line in lines {
        let count = row_count(line, width);
        if above >= count {
            above -= count;
            continue;
        }
        shown.extend(yaml_lines(line, width, t).into_iter().skip(above));
        above = 0;
        if shown.len() >= rows {
            break;
        }
    }
    shown.truncate(rows);
    shown
}

pub(super) fn draw_yaml(frame: &mut Frame, body: Rect, app: &App, view: &YamlView) {
    let t = &app.theme;
    let state = if view.reveal {
        "values shown"
    } else {
        "values hidden"
    };
    let mut block = titled_block(title(view), t).title_bottom(
        Line::from(vec![
            Span::styled(" esc close ", t.muted),
            Span::styled("─", t.border),
        ])
        .right_aligned(),
    );
    if view.doc.as_ref().is_some_and(|d| d.hidden) {
        block = block.title(Line::styled(format!(" {state} "), t.muted).right_aligned());
    }
    let inner = block.inner(body);
    frame.render_widget(block, body);
    let Some(doc) = &view.doc else {
        let name = view.subject.name();
        let text = match &view.error {
            Some(f) => vec![(format!("× Could not read {name}: {}", f.text), true)],
            None => vec![(format!("◌ reading {name}…"), false)],
        };
        return draw_message(frame, inner, &text, t);
    };
    let rows = log_rows(app).min(usize::from(inner.height));
    let room = yaml_max_top(app, view);
    let top = yaml_top(app, view);
    let shown = window(&doc.lines, top, rows, yaml_width(app), t);
    frame.render_widget(Paragraph::new(shown), inner);
    if room > 0 {
        draw_scrollbar(frame, body, top, room, t);
    }
}
