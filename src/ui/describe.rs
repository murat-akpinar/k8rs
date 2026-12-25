use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::{draw_message, draw_scrollbar, fit_text, titled_block};
use crate::app::{App, DescribeView, EventsState, describe_of, line_count, log_rows};
use crate::describe::{Describe, EventRow, KEY_WIDTH};
use crate::k8s::{ApiFailure, ShellCommand, strip_control};
use crate::theme::Theme;

const INDENT: &str = "  ";
const TYPE_WIDTH: usize = 8;
const COLUMN_GAP: usize = 2;
// The longest name of Kubernetes' own controllers fits; a provisioner's can be 98 characters.
const FROM_MAX: usize = 28;

pub(super) fn command(view: &DescribeView) -> ShellCommand {
    view.subject.command()
}

pub(super) fn hints() -> Vec<&'static str> {
    vec![
        "j/k scroll",
        "g/G top / bottom",
        "esc close",
        "? help",
        "q quit",
    ]
}

fn title(view: &DescribeView, d: Option<&Describe>) -> String {
    let name = d.map_or_else(|| view.subject.title(), |d| d.title.clone());
    let deleted = if view.deleted { " · deleted" } else { "" };
    format!("{name} · describe{deleted}")
}

fn value_style(text: &str, t: &Theme) -> Style {
    match text.trim_start().chars().next() {
        Some('×') => t.error,
        Some('◷') => t.warn,
        _ => t.text,
    }
}

// The lines that go on keep the colour of the row's mark.
fn row_lines<'a>(key: &str, value: &str, width: usize, t: &Theme) -> Vec<Line<'a>> {
    let style = value_style(value, t);
    let pad = if key.is_empty() { 0 } else { KEY_WIDTH };
    let line = |(i, part): (usize, &str)| {
        let key = if i == 0 { key } else { "" };
        let text = format!("{INDENT}{key:<pad$}{part}");
        Line::styled(fit_text(&text, width), style)
    };
    value.split('\n').enumerate().map(line).collect()
}

fn section_lines<'a>(d: &Describe, width: usize, t: &Theme) -> Vec<Line<'a>> {
    let mut lines = Vec::new();
    for (i, (title, rows)) in d.sections.iter().enumerate() {
        if i > 0 {
            lines.push(Line::default());
        }
        if !title.is_empty() {
            lines.push(Line::styled(format!("{INDENT}{title}"), t.accent));
        }
        lines.extend(rows.iter().flat_map(|(k, v)| row_lines(k, v, width, t)));
    }
    lines
}

fn events_heading(d: &Describe, state: &EventsState, namespace: &str) -> String {
    match state {
        EventsState::Reading => "Events  ◌ reading…".into(),
        EventsState::Failed(f) if f.kind == ApiFailure::Denied => {
            let missing = format!("list + watch events in {}", strip_control(namespace));
            format!("Events  × cannot be read: 403 Forbidden ({missing})")
        }
        EventsState::Failed(f) => format!("Events  × cannot be read: {}", f.text),
        EventsState::Ready if d.events.is_empty() => "Events  none".into(),
        EventsState::Ready => format!("Events ({})", d.events.len()),
    }
}

fn column(rows: &[EventRow], f: fn(&EventRow) -> &str, head: &str) -> usize {
    rows.iter()
        .map(|r| f(r).chars().count())
        .chain([head.len()])
        .max()
        .unwrap_or(0)
}

fn event_lines<'a>(rows: &[EventRow], width: usize, t: &Theme) -> Vec<Line<'a>> {
    let reason = column(rows, |r| &r.reason, "REASON") + COLUMN_GAP;
    let age = column(rows, |r| &r.age, "AGE") + COLUMN_GAP;
    let from = column(rows, |r| &r.from, "FROM").min(FROM_MAX) + 1;
    let fixed = INDENT.len() + TYPE_WIDTH + reason + age + from;
    let room = width.saturating_sub(fixed);
    let head = format!(
        "{INDENT}{:<TYPE_WIDTH$}{:<reason$}{:<age$}{:<from$}MESSAGE",
        "TYPE", "REASON", "AGE", "FROM"
    );
    let mut lines = vec![Line::styled(fit_text(&head, width), t.muted)];
    for r in rows {
        let style = if r.kind == "Warning" { t.warn } else { t.text };
        let cells = format!(
            "{INDENT}{:<TYPE_WIDTH$}{:<reason$}{:<age$}{:<from$}{}",
            r.kind,
            r.reason,
            r.age,
            fit_text(&r.from, FROM_MAX),
            fit_text(&r.message, room)
        );
        lines.push(Line::from(Span::styled(fit_text(&cells, width), style)));
    }
    lines
}

pub(super) fn lines<'a>(
    d: &Describe,
    state: &EventsState,
    namespace: &str,
    width: usize,
    t: &Theme,
) -> Vec<Line<'a>> {
    let mut lines = section_lines(d, width, t);
    lines.push(Line::default());
    let heading = format!("{INDENT}{}", events_heading(d, state, namespace));
    lines.push(Line::styled(fit_text(&heading, width), t.accent));
    if matches!(state, EventsState::Ready) && !d.events.is_empty() {
        lines.extend(event_lines(&d.events, width, t));
    }
    lines
}

pub(super) fn draw_describe(frame: &mut Frame, body: Rect, app: &App, view: &DescribeView) {
    let t = &app.theme;
    let d = describe_of(app, view, app.now);
    let block = titled_block(title(view, d.as_ref()), t).title_bottom(
        Line::from(vec![
            Span::styled(" esc close ", t.muted),
            Span::styled("─", t.border),
        ])
        .right_aligned(),
    );
    let inner = block.inner(body);
    frame.render_widget(block, body);
    let Some(d) = d else {
        let name = view.subject.name();
        let text = match &view.object_error {
            Some(f) => vec![(format!("× Could not read {name}: {}", f.text), true)],
            None => vec![(format!("◌ reading {name}…"), false)],
        };
        return draw_message(frame, inner, &text, t);
    };
    let rows = log_rows(app).min(usize::from(inner.height));
    let width = usize::from(inner.width).saturating_sub(1);
    let namespace = view.subject.event_namespace();
    let all = lines(&d, &view.events_state, namespace, width, t);
    debug_assert_eq!(all.len(), line_count(&d, &view.events_state));
    let room = all.len().saturating_sub(rows);
    let top = view.top.min(room);
    let shown: Vec<Line> = all.into_iter().skip(top).take(rows).collect();
    frame.render_widget(Paragraph::new(shown), inner);
    if room > 0 {
        draw_scrollbar(frame, body, top, room, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Flavour, theme};

    #[test]
    fn a_long_event_source_is_cut_so_the_message_stays_on_screen() {
        let event = |from: &str| EventRow {
            kind: "Normal".into(),
            reason: "ProvisioningSucceeded".into(),
            age: "18s".into(),
            from: from.into(),
            message: "provisioned volume".into(),
        };
        let rows = [
            event("persistentvolume-controller"),
            event(&"rancher.io/local-path_".repeat(5)),
        ];
        let lines = event_lines(&rows, 118, &theme(Flavour::Mocha, true));
        let text: Vec<String> = lines.iter().map(ToString::to_string).collect();
        assert!(text[0].contains("MESSAGE"), "{text:?}");
        assert!(text[1].contains("persistentvolume-controller  provisioned volume"));
        assert!(text[2].contains("… provisioned volume"), "{text:?}");
    }
}
