use ratatui::Frame;
use ratatui::layout::{Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::{
    SEARCH_HINTS, draw_current, draw_message, draw_prompt, draw_scrollbar, esc_label, marked_line,
    search_note, titled_block,
};
use crate::app::{
    App, DescribeView, Tone, describe_lines, describe_of, line_count, log_rows, matching_lines,
};
use crate::describe::Describe;
use crate::k8s::ShellCommand;
use crate::theme::Theme;

pub(super) fn command(view: &DescribeView) -> ShellCommand {
    view.subject.command()
}

pub(super) fn hints(app: &App, view: &DescribeView) -> Vec<&'static str> {
    if app.typing {
        return SEARCH_HINTS.to_vec();
    }
    let searched = !view.search.text.is_empty();
    let mut hints = Vec::new();
    hints.extend(searched.then_some("n/N next / previous"));
    hints.extend(["j/k scroll", "g/G top / bottom"]);
    hints.push(if searched {
        "esc clear search"
    } else {
        "esc close"
    });
    hints.extend(view.object.is_some().then_some("/ search"));
    hints.extend(["? help", "q quit"]);
    hints
}

fn title(view: &DescribeView, d: Option<&Describe>) -> String {
    let name = d.map_or_else(|| view.subject.title(), |d| d.title.clone());
    let deleted = if view.deleted { " · deleted" } else { "" };
    format!("{name} · describe{deleted}")
}

fn tone_style(tone: Tone, t: &Theme) -> Style {
    match tone {
        Tone::Text => t.text,
        Tone::Title => t.accent,
        Tone::Header => t.muted,
        Tone::Warn => t.warn,
        Tone::Error => t.error,
    }
}

pub(super) fn draw_describe(frame: &mut Frame, body: Rect, app: &App, view: &DescribeView) {
    let t = &app.theme;
    let d = describe_of(app, view, app.now);
    let searched = !view.search.text.is_empty();
    let block = titled_block(title(view, d.as_ref()), t).title_bottom(
        Line::from(vec![
            Span::styled(esc_label(app.typing, searched), t.muted),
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
    let rows = u16::try_from(log_rows(app)).unwrap_or(u16::MAX);
    let lines = Rect {
        height: rows.min(inner.height),
        ..inner
    };
    let matches = draw_lines(frame, body, lines, app, (view, &d));
    if app.typing || searched {
        let text = &view.search.text;
        let note = search_note(text, &matches, view.search.line);
        draw_prompt(frame, inner, (text, app.typing), &note, t);
    }
}

// Gives the numbers of the lines the search finds.
fn draw_lines(
    frame: &mut Frame,
    body: Rect,
    area: Rect,
    app: &App,
    (view, d): (&DescribeView, &Describe),
) -> Vec<u64> {
    let t = &app.theme;
    let namespace = view.subject.event_namespace();
    let (tones, texts): (Vec<Tone>, Vec<String>) = describe_lines(d, &view.events_state, namespace)
        .into_iter()
        .unzip();
    debug_assert_eq!(texts.len(), line_count(d, &view.events_state));
    let rows = usize::from(area.height);
    let width = usize::from(area.width).saturating_sub(2);
    let room = texts.len().saturating_sub(rows);
    let top = view.top.min(room);
    let query = &view.search.text;
    let shown = tones.iter().zip(&texts).skip(top).take(rows);
    let shown: Vec<Line> = shown
        .map(|(&tone, text)| marked_line(text, query, width, tone_style(tone, t), t))
        .collect();
    frame.render_widget(Paragraph::new(shown), area.inner(Margin::new(1, 0)));
    let matches = matching_lines(&texts, query);
    let current = view.search.line.filter(|line| matches.contains(line));
    draw_current(frame, area, current, top as u64, t);
    if room > 0 {
        draw_scrollbar(frame, body, top, room, t);
    }
    matches
}
