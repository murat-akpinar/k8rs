use k8s_openapi::jiff::Timestamp;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Clear, Padding, Paragraph, Row};

use super::{
    SEARCH_HINTS, draw_current, draw_message, draw_prompt, draw_scrollbar, esc_label, fit_text,
    marked_line, popup_block, search_note, selectable_table, titled_block,
};
use crate::app::{App, LogState, LogView, end_reason, log_rows, offers_window, pod_object};
use crate::k8s::{ApiFailure, LOG_TAIL, LogTarget, Origin, RunState, ShellCommand, named_command};
use crate::theme::Theme;

const PICKER_ROWS_PADDING: u16 = 2;
const PICKER_FRAME: u16 = 4;
const BORDERS: u16 = 2;
const STAMP_CELLS: usize = 20;
// `╭─ ` and the space after the title, ` ` and ` ─╮` around the state.
const TITLE_FRAME: usize = 8;
const PICKER_SPACING: usize = 3;
pub(super) const PICKER_HINTS: [&str; 5] = ["j/k move", "⏎ pick", "esc close", "? help", "q quit"];
const NOT_STARTING: [&str; 2] = ["ContainerCreating", "PodInitializing"];

// The time of a line in UTC, or blanks of the same width.
pub(super) fn stamp(at: Option<Timestamp>) -> String {
    let text = at.map(|at| format!("{at:.0}")).unwrap_or_default();
    format!("{text:<STAMP_CELLS$.STAMP_CELLS$}")
}

pub(super) fn command(view: &LogView) -> ShellCommand {
    let previous = if view.previous { " --previous" } else { "" };
    let follow = if view.live { " -f" } else { "" };
    let stamps = if view.stamps { " --timestamps" } else { "" };
    let flags = ShellCommand::default()
        .namespace(Some(&view.namespace))
        .then(" -c")
        .word(&view.target().name)
        .then(previous)
        .then(stamps);
    let flags = match view.window.label() {
        Some(label) => flags.word(&format!("--since={label}")),
        None => flags,
    };
    let flags = flags.word(&format!("--tail={LOG_TAIL}")).then(follow);
    named_command("kubectl logs", &[&view.pod], flags)
}

// The first to go where the line is too long.
fn last_hints(app: &App, view: &LogView) -> Vec<&'static str> {
    let esc = if !view.search.text.is_empty() {
        "esc clear search"
    } else {
        "esc close"
    };
    let mut hints = vec![esc];
    if view.has_lines() {
        hints.push(if view.stamps {
            "T hide time stamps"
        } else {
            "T time stamps"
        });
    }
    if offers_window(app, view) {
        hints.push("S time window");
    }
    hints
}

pub(super) fn hints(app: &App, view: &LogView) -> Vec<&'static str> {
    if view.picker.is_some() {
        return PICKER_HINTS.to_vec();
    }
    if app.typing {
        return SEARCH_HINTS.to_vec();
    }
    let searched = !view.search.text.is_empty();
    let mut hints = Vec::new();
    if searched && view.has_lines() {
        hints.push("n/N next / previous");
    }
    if view.can_retry() {
        hints.push("r try again");
    }
    if end_reason(app, view).is_some_and(|r| r.can_resume()) {
        hints.push("r resume");
    }
    if view.can_follow() {
        hints.push(if view.follow { "f pause" } else { "f follow" });
    }
    if view.can_previous() {
        hints.push(if view.previous {
            "p current run"
        } else {
            "p previous run"
        });
    }
    if view.can_pick() {
        hints.push("c container");
    }
    if view.has_lines() {
        hints.push("/ search");
    }
    if view.shown_len() > 0 {
        hints.extend(["j/k scroll", "g/G top / bottom"]);
    }
    hints.extend(last_hints(app, view));
    hints.extend(["? help", "q quit"]);
    hints
}

fn exit_code(target: &LogTarget) -> Option<i32> {
    match target.state {
        RunState::Ended(code) => Some(code),
        _ => target.last_exit,
    }
}

fn status(view: &LogView, t: &Theme) -> Option<(&'static str, Style)> {
    match &view.state {
        LogState::Reading => Some(("◌ reading", t.muted)),
        LogState::NotStarted => Some(("○ not started", t.muted)),
        LogState::Failed(f) if f.kind == ApiFailure::Denied => Some(("× denied", t.error)),
        LogState::Failed(_) => Some(("× failed", t.error)),
        LogState::Ready(_) if view.previous || !view.live || view.ended => {
            Some(("○ ended", t.muted))
        }
        LogState::Ready(_) if view.follow => Some(("● following", t.ok)),
        LogState::Ready(_) => Some(("○ paused", t.muted)),
    }
}

// A long name is cut, so that the run and the window after it stay on screen.
fn title(app: &App, view: &LogView, room: usize) -> String {
    let previous = if view.previous {
        " · previous run"
    } else {
        ""
    };
    let window = view.window.label().map(|label| format!(" · last {label}"));
    let window = window.unwrap_or_default();
    let gone = pod_object(app, &view.namespace, &view.pod).is_none();
    let deleted = if gone { " · deleted" } else { "" };
    let end = format!("{previous}{window}{deleted}");
    let name = format!(
        "Logs · {}/{} · container {}",
        view.namespace,
        view.pod,
        view.target().name
    );
    let room = room.saturating_sub(end.chars().count());
    format!("{}{end}", fit_text(&name, room))
}

fn frame_block<'a>(
    app: &App,
    view: &LogView,
    width: u16,
    t: &Theme,
) -> ratatui::widgets::Block<'a> {
    let status = status(view, t);
    let state = status.map_or(0, |(text, _)| text.chars().count());
    let room = usize::from(width).saturating_sub(TITLE_FRAME + state);
    let clears = !view.search.text.is_empty() && view.picker.is_none();
    let mut block = titled_block(title(app, view, room), t).title_bottom(
        Line::from(vec![
            Span::styled(esc_label(app.typing, clears), t.muted),
            Span::styled("─", t.border),
        ])
        .right_aligned(),
    );
    if let Some((text, style)) = status {
        let label = Line::from(vec![
            Span::styled(" ", t.border),
            Span::styled(text, style),
            Span::styled(" ─", t.border),
        ]);
        block = block.title_top(label.right_aligned());
    }
    match &view.state {
        LogState::Ready(b) if b.dropped() > 0 => {
            let note = format!("─ {} older lines dropped ", b.dropped());
            block.title_bottom(Line::styled(note, t.muted).left_aligned())
        }
        _ => block,
    }
}

fn empty_text(view: &LogView) -> Vec<(String, bool)> {
    let target = view.target();
    let name = &target.name;
    let line = |text: String, main| (text, main);
    let window = view.window.label();
    if view.previous {
        let window = window.map_or(String::new(), |label| format!(" in the last {label}"));
        let text = format!("{name} printed nothing in its previous run{window}.");
        return vec![line(text, true)];
    }
    if let Some(label) = window {
        let text = format!("{name} has printed nothing in the last {label}.");
        return vec![line(text, true)];
    }
    let Some(code) = exit_code(target) else {
        return vec![line(format!("{name} has not printed anything yet."), true)];
    };
    let mut lines = vec![line(
        format!("{name} has printed nothing in its last run (exit code {code})."),
        true,
    )];
    if view.can_previous() {
        lines.push(line("p shows the run before it.".into(), false));
    }
    lines
}

fn not_started_text(view: &LogView) -> Vec<(String, bool)> {
    let why = match &view.target().reason {
        Some(reason) => format!("{} has not started: {reason}.", view.pod),
        None => format!("{} has not started yet.", view.pod),
    };
    vec![
        (why, true),
        ("There is no log until a container runs.".into(), false),
        ("d describe shows why (events).".into(), false),
    ]
}

fn failure_text(view: &LogView, failure: &crate::k8s::Failure) -> Vec<(String, bool)> {
    let at = format!("{}/{}", view.namespace, view.pod);
    if failure.kind == ApiFailure::Denied {
        let check = ShellCommand::from("kubectl auth can-i get pods/log");
        let check = check.namespace(Some(&view.namespace));
        return vec![
            (format!("× You may not read the log of {at}"), true),
            ("Kubernetes answered 403 Forbidden.".into(), false),
            (
                format!(
                    "Missing permission: get on pods/log in namespace {}.",
                    view.namespace
                ),
                false,
            ),
            (format!("Check it yourself:  {check}"), false),
        ];
    }
    vec![
        (format!("× Could not read the log: {}", failure.text), true),
        ("r try again".into(), false),
    ]
}

fn end_note(app: &App, view: &LogView) -> Option<String> {
    if view.previous && !view.broke {
        let code = exit_code(view.target()).map_or(String::new(), |c| format!(" with code {c}"));
        return Some(format!(
            "── end of the previous run: the container exited{code} ──"
        ));
    }
    let reason = end_reason(app, view)?;
    let resume = if reason.can_resume() {
        " · r resume"
    } else {
        ""
    };
    Some(format!("── stream ended: {}{resume} ──", reason.text()))
}

fn window(app: &App, view: &LogView, rows: usize, width: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let LogState::Ready(buffer) = &view.state else {
        return Vec::new();
    };
    let note = end_note(app, view).map(|n| Line::styled(fit_text(&n, width), t.muted));
    let taken = if view.stamps { STAMP_CELLS + 1 } else { 0 };
    let row = |(text, origin): (&String, &Origin)| {
        let width = width.saturating_sub(taken);
        let mut line = marked_line(text, &view.search.text, width, t.text, t);
        if view.stamps {
            let time = format!("{} ", stamp(origin.at));
            line.spans.insert(0, Span::styled(time, t.muted));
        }
        line
    };
    let lines = buffer.lines().iter().zip(buffer.origins());
    lines
        .skip(view.top(rows))
        .map(row)
        .chain(note)
        .take(rows)
        .collect()
}

fn draw_lines(frame: &mut Frame, body: Rect, inner: Rect, app: &App, view: &LogView) {
    let t = &app.theme;
    let rows = usize::from(inner.height);
    let width = usize::from(inner.width).saturating_sub(2);
    let at = inner.inner(ratatui::layout::Margin::new(1, 0));
    frame.render_widget(Paragraph::new(window(app, view, rows, width)), at);
    let top = view.top(rows);
    let first = view.dropped() + top as u64;
    draw_current(frame, inner, view.search.line, first, t);
    if view.shown_len() > rows {
        draw_scrollbar(frame, body, top, view.shown_len().saturating_sub(rows), t);
    }
}

pub(super) fn draw_logs(frame: &mut Frame, body: Rect, app: &App, view: &LogView) {
    let t = &app.theme;
    let block = frame_block(app, view, body.width, t);
    let inner = block.inner(body);
    frame.render_widget(block, body);
    let rows = u16::try_from(log_rows(app)).unwrap_or(u16::MAX);
    let lines = Rect {
        height: rows.min(inner.height),
        ..inner
    };
    let message = match &view.state {
        LogState::Reading => Some(vec![(
            format!("◌ reading the log of {}…", view.target().name),
            false,
        )]),
        LogState::NotStarted => Some(not_started_text(view)),
        LogState::Failed(failure) => Some(failure_text(view, failure)),
        LogState::Ready(b) if b.lines().is_empty() && !view.stream_over() => Some(empty_text(view)),
        LogState::Ready(_) => None,
    };
    match message {
        Some(text) => draw_message(frame, lines, &text, t),
        None => draw_lines(frame, body, lines, app, view),
    }
    if app.typing || !view.search.text.is_empty() {
        let note = match view.has_lines() {
            true => search_note(&view.search.text, &view.matches, view.search.line),
            false => String::new(),
        };
        draw_prompt(frame, inner, (&view.search.text, app.typing), &note, t);
    }
    if let Some(at) = view.picker {
        draw_containers(frame, inner, (&view.targets, Some(view.current)), at, t);
    }
}

fn state_text(target: &LogTarget) -> (String, bool) {
    let reason = target.reason.as_deref();
    match target.state {
        RunState::Running => ("● running".into(), false),
        RunState::Ended(0) => ("✓ completed".into(), false),
        RunState::Ended(code) => (format!("× exit code {code}"), true),
        RunState::Waiting => match reason {
            Some(r) if !NOT_STARTING.contains(&r) => (format!("× {r}"), true),
            _ => ("◷ waiting".into(), false),
        },
    }
}

fn picker_row<'a>(target: &LogTarget, current: bool, t: &Theme) -> Row<'a> {
    let (state, failing) = state_text(target);
    let style = if failing { t.error } else { t.text };
    let kind = if target.init { "init container" } else { "" };
    let current = if current { "current" } else { "" };
    Row::new([
        Cell::from(target.name.clone()),
        Cell::from(Span::styled(kind, t.muted)),
        Cell::from(Span::styled(state, style)),
        Cell::from(Span::styled(current, t.muted)),
    ])
}

pub(super) fn draw_containers(
    frame: &mut Frame,
    inner: Rect,
    (targets, current): (&[LogTarget], Option<usize>),
    at: usize,
    t: &Theme,
) {
    let rows: Vec<Row> = targets
        .iter()
        .enumerate()
        .map(|(i, x)| picker_row(x, current == Some(i), t))
        .collect();
    let col = |f: fn(&LogTarget) -> usize| targets.iter().map(f).max().unwrap_or(0);
    let widths = [
        col(|x| x.name.chars().count()),
        "init container".len(),
        col(|x| state_text(x).0.chars().count()),
        "current".len(),
    ];
    let content = widths.iter().sum::<usize>() + PICKER_SPACING * (widths.len() - 1) + 2;
    let width = u16::try_from(content)
        .unwrap_or(u16::MAX)
        .saturating_add(PICKER_FRAME);
    let height = u16::try_from(rows.len())
        .unwrap_or(u16::MAX)
        .saturating_add(PICKER_ROWS_PADDING + BORDERS);
    let [area] = Layout::vertical([Constraint::Length(height.min(inner.height))])
        .flex(ratatui::layout::Flex::Center)
        .areas(inner);
    let [area] = Layout::horizontal([Constraint::Length(width.min(inner.width))])
        .flex(ratatui::layout::Flex::Center)
        .areas(area);
    frame.render_widget(Clear, area);
    let block = popup_block("Container", " ⏎ pick  esc ", t).padding(Padding::vertical(1));
    let table = selectable_table(rows, None, &widths, PICKER_SPACING, t).block(block);
    let mut state = ratatui::widgets::TableState::default().with_selected(Some(at));
    frame.render_stateful_widget(table.style(t.popup), area, &mut state);
}
