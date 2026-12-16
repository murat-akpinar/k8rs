use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::{draw_message, draw_scrollbar, fit_text, titled_block};
use crate::app::{App, Subject, YamlView, log_rows};
use crate::theme::Theme;

const INDENT: &str = " ";

pub(super) fn command(view: &YamlView) -> String {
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
    let what = match &view.subject {
        Subject::Pod { namespace, name } => format!("Pod · {namespace}/{name}"),
        Subject::Node { name } => format!("Node · {name}"),
    };
    let deleted = if view.deleted { " · deleted" } else { "" };
    format!("{what} · YAML{deleted}")
}

// A key is the text up to the first `: ` (or a trailing `:`); a list dash stays with it.
fn yaml_line<'a>(text: &str, width: usize, t: &Theme) -> Line<'a> {
    let text = fit_text(&format!("{INDENT}{text}"), width);
    let at = text
        .find(": ")
        .or_else(|| text.ends_with(':').then(|| text.len() - 1));
    match at {
        Some(i) => Line::from(vec![
            Span::styled(text[..=i].to_owned(), t.accent),
            Span::styled(text[i + 1..].to_owned(), t.text),
        ]),
        None => Line::styled(text, t.text),
    }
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
    let width = usize::from(inner.width).saturating_sub(1);
    let room = doc.lines.len().saturating_sub(rows);
    let top = view.top.min(room);
    let shown: Vec<Line> = doc
        .lines
        .iter()
        .skip(top)
        .take(rows)
        .map(|l| yaml_line(l, width, t))
        .collect();
    frame.render_widget(Paragraph::new(shown), inner);
    if room > 0 {
        draw_scrollbar(frame, body, top, room, t);
    }
}
