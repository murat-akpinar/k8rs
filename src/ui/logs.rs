use k8s_openapi::jiff::Timestamp;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Clear, Padding, Paragraph, Row};

use super::failure::check_rows;
use super::{
    SEARCH_HINTS, draw_current, draw_message, draw_prompt, draw_scrollbar, esc_label, fit_text,
    marked_line, popup_block, search_note, selectable_table, titled_block,
};
use crate::app::{
    App, EndReason, LogState, LogView, SourceState, can_reread, end_reason, has_run_by, log_rows,
    offers_previous, offers_window, pod_object, shown_run,
};
use crate::k8s::{
    ApiFailure, Failure, LOG_STREAMS_MAX, LogTarget, Origin, RunState, ShellCommand, log_targets,
    named_command,
};
use crate::theme::Theme;

const PICKER_ROWS_PADDING: u16 = 2;
const PICKER_FRAME: u16 = 4;
const BORDERS: u16 = 2;
const STAMP_CELLS: usize = 20;
// `╭─ ` and the space after the title, ` ` and ` ─╮` around the state.
const TITLE_FRAME: usize = 8;
const PICKER_SPACING: usize = 3;
pub(super) const PICKER_HINTS: [&str; 5] = ["j/k move", "⏎ pick", "esc close", "? help", "q quit"];
const LABEL_NAME_MAX: usize = 20;
const ALL_CONTAINERS: &str = "all containers";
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
    let flags = ShellCommand::default().namespace(Some(&view.namespace));
    let flags = if view.all {
        flags.then(" --all-containers --prefix")
    } else {
        flags.then(" -c").word(&view.target().name)
    };
    let flags = flags.then(previous).then(stamps);
    let flags = match view.window.label() {
        Some(label) => flags.word(&format!("--since={label}")),
        None => flags,
    };
    let mut flags = flags.word(&format!("--tail={}", view.tail())).then(follow);
    if view.all && view.live {
        flags = flags.word(&format!("--max-log-requests={LOG_STREAMS_MAX}"));
    }
    // Without it kubectl fails when one container has no log yet.
    if view.all && !view.targets.iter().all(LogTarget::has_run) {
        flags = flags.then(" --ignore-errors");
    }
    named_command("kubectl logs", &[&view.pod], flags)
}

fn have_run(view: &LogView) -> usize {
    view.targets.iter().filter(|t| t.has_run()).count()
}

// The container a line comes from, as wide as the longest of them.
fn label(targets: &[LogTarget], source: usize) -> String {
    let name = |t: &LogTarget| format!("[{}]", fit_text(&t.name, LABEL_NAME_MAX));
    let width = targets.iter().map(|t| name(t).chars().count()).max();
    let shown = targets.get(source).map(name).unwrap_or_default();
    format!("{shown:<0$}", width.unwrap_or(0))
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
    } else if can_reread(app, view) {
        hints.push("r resume");
    }
    if view.can_follow() {
        hints.push(if view.follow { "f pause" } else { "f follow" });
    }
    if offers_previous(app, view) {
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
    let (total, read) = (view.targets.len(), have_run(view));
    let of = match view.all {
        false => format!("container {}", view.target().name),
        true if read == total => format!("all {total} containers"),
        true => format!("{read} of {total} containers"),
    };
    let name = format!("Logs · {}/{} · {of}", view.namespace, view.pod);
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

fn empty_text(app: &App, view: &LogView) -> Vec<(String, bool)> {
    let name = &view.target().name;
    let line = |text: String, main| (text, main);
    let window = view.window.label();
    if view.all {
        let when = match window {
            Some(label) => format!(" in the last {label}"),
            None if view.live => " yet".into(),
            None => String::new(),
        };
        let total = view.targets.len();
        let text = format!("None of the {total} containers has printed anything{when}.");
        return vec![line(text, true)];
    }
    if view.previous {
        let window = window.map_or(String::new(), |label| format!(" in the last {label}"));
        let text = format!("{name} printed nothing in its previous run{window}.");
        return vec![line(text, true)];
    }
    if let Some(label) = window {
        let text = format!("{name} has printed nothing in the last {label}.");
        return vec![line(text, true)];
    }
    let Some(code) = shown_run(app, view).exit else {
        return vec![line(format!("{name} has not printed anything yet."), true)];
    };
    let mut lines = vec![line(
        format!("{name} has printed nothing in its last run (exit code {code})."),
        true,
    )];
    if offers_previous(app, view) {
        lines.push(line("p shows the run before it.".into(), false));
    }
    lines
}

fn not_started_text(app: &App, view: &LogView) -> Vec<(String, bool)> {
    if can_reread(app, view) {
        let started = match view.all {
            true => format!("A container of {} has started.", view.pod),
            false => format!("{} has started.", view.target().name),
        };
        return vec![(started, true), ("r reads the log.".into(), false)];
    }
    let why = match &view.target().reason {
        _ if view.all => format!(
            "None of the {} containers of {} has started yet.",
            view.targets.len(),
            view.pod
        ),
        Some(reason) => format!("{} has not started: {reason}.", view.pod),
        None => format!("{} has not started yet.", view.pod),
    };
    vec![
        (why, true),
        ("There is no log until a container runs.".into(), false),
        ("d describe shows why (events).".into(), false),
    ]
}

fn failure_text(app: &App, view: &LogView, failure: &Failure, room: usize) -> Vec<(String, bool)> {
    let at = format!("{}/{}", view.namespace, view.pod);
    if failure.kind == ApiFailure::Denied {
        let check = ShellCommand::from("kubectl auth can-i get pods/log");
        let check = check.namespace(Some(&view.namespace));
        let mut lines = vec![
            (format!("× You may not read the log of {at}"), true),
            ("Kubernetes answered 403 Forbidden.".into(), false),
            (
                format!(
                    "Missing permission: get on pods/log in namespace {}.",
                    view.namespace
                ),
                false,
            ),
        ];
        let check = check_rows(app, check, room);
        lines.extend(check.into_iter().map(|row| (row, false)));
        return lines;
    }
    vec![
        (format!("× Could not read the log: {}", failure.text), true),
        ("r try again".into(), false),
    ]
}

// A node that cannot be reached is named after the long address the API server asked for.
fn without_address(reason: &str) -> &str {
    let address = reason.strip_prefix("Get \"");
    address
        .and_then(|rest| rest.split_once("\": "))
        .map_or(reason, |(_, cause)| cause)
}

fn resume(app: &App, view: &LogView) -> &'static str {
    if can_reread(app, view) {
        " · r resume"
    } else {
        ""
    }
}

// While some containers of a read of all go on: what became of the first of the others.
fn source_note(app: &App, view: &LogView) -> Option<String> {
    let notable = view.notable();
    let &first = notable.first()?;
    let Some(pod) = pod_object(app, &view.namespace, &view.pod) else {
        return Some(format!(
            "── stream ended: {} ──",
            EndReason::PodDeleted.text()
        ));
    };
    if view.is_made_again(pod) {
        let why = EndReason::PodMadeAgain.text();
        return Some(format!("── stream ended: {why}{} ──", resume(app, view)));
    }
    let (now, old) = (log_targets(pod), &view.targets[first]);
    let name = &old.name;
    let what = match &view.sources[first] {
        SourceState::Reading => return None,
        SourceState::NotStarted if has_run_by(&now, name) => format!("{name} has started"),
        SourceState::NotStarted => format!("{name} has not started yet"),
        SourceState::Failed(f) if f.kind == ApiFailure::Denied => {
            format!("you may not read the log of {name} (get pods/log) · the others go on")
        }
        SourceState::Failed(failure) => {
            let why = without_address(&failure.text);
            format!("the log of {name} failed: {why} · the others go on")
        }
        SourceState::Over => {
            let now = now.iter().find(|t| &t.name == name);
            let code = now.and_then(LogTarget::stopped_with);
            let why = match code {
                _ if now.is_some_and(|t| t.restarts > old.restarts) => "it restarted".into(),
                Some(code) => format!("it exited with code {code}"),
                None => "its connection dropped".into(),
            };
            format!("{name} ended: {why} · the others go on")
        }
    };
    let more = match notable.len() - 1 {
        0 => String::new(),
        n => format!(" · {n} more"),
    };
    Some(format!("── {what}{more}{} ──", resume(app, view)))
}

fn end_note(app: &App, view: &LogView, width: usize) -> Option<String> {
    if view.previous && !view.broke {
        let code = shown_run(app, view).exit;
        let code = code.map_or(String::new(), |c| format!(" with code {c}"));
        return Some(format!(
            "── end of the previous run: the container exited{code} ──"
        ));
    }
    let Some(reason) = end_reason(app, view) else {
        return source_note(app, view);
    };
    let resume = resume(app, view);
    let note = |why: &str| format!("── stream ended: {why}{resume} ──");
    let room = width.saturating_sub(note("").chars().count());
    Some(note(&fit_text(without_address(&reason.text()), room)))
}

fn reading_text(view: &LogView) -> String {
    if !view.all {
        return format!("◌ reading the log of {}…", view.target().name);
    }
    let read = have_run(view);
    let s = if read == 1 { "" } else { "s" };
    format!("◌ reading the logs of {read} container{s}…")
}

fn window(app: &App, view: &LogView, rows: usize, width: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let LogState::Ready(buffer) = &view.state else {
        return Vec::new();
    };
    let note = end_note(app, view, width).map(|n| Line::styled(fit_text(&n, width), t.muted));
    let row = |(text, origin): (&String, &Origin)| {
        let mut before = String::new();
        if view.stamps {
            before = format!("{} ", stamp(origin.at));
        }
        if view.all {
            before += &format!("{} ", label(&view.targets, origin.source));
        }
        let width = width.saturating_sub(before.chars().count());
        let mut line = marked_line(text, &view.search.text, width, t.text, t);
        if !before.is_empty() {
            line.spans.insert(0, Span::styled(before, t.muted));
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
        LogState::Reading => Some(vec![(reading_text(view), false)]),
        LogState::NotStarted => Some(not_started_text(app, view)),
        LogState::Failed(failure) => Some(failure_text(
            app,
            view,
            failure,
            usize::from(lines.width.saturating_sub(2)),
        )),
        LogState::Ready(b)
            if b.lines().is_empty() && (view.previous && !view.broke || !view.has_note()) =>
        {
            Some(empty_text(app, view))
        }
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
        let list = (&view.targets[..], Some(view.picked_row()), true);
        draw_containers(frame, inner, list, at, t);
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

fn all_row<'a>(too_many: &str, current: bool, t: &Theme) -> Row<'a> {
    let current = if current { "current" } else { "" };
    let style = if too_many.is_empty() { t.text } else { t.muted };
    Row::new([
        Cell::from(Span::styled(ALL_CONTAINERS, style)),
        Cell::from(""),
        Cell::from(Span::styled(too_many.to_owned(), t.muted)),
        Cell::from(Span::styled(current, t.muted)),
    ])
}

// `current` is a row of the list. With `all` the first row is that of all containers.
pub(super) fn draw_containers(
    frame: &mut Frame,
    inner: Rect,
    (targets, current, all): (&[LogTarget], Option<usize>, bool),
    at: usize,
    t: &Theme,
) {
    let too_many = match all && targets.len() > LOG_STREAMS_MAX {
        true => format!("more than {LOG_STREAMS_MAX} containers"),
        false => String::new(),
    };
    let first = all.then(|| all_row(&too_many, current == Some(0), t));
    let one = |(i, x)| picker_row(x, current == Some(i + usize::from(all)), t);
    let rows: Vec<Row> = first
        .into_iter()
        .chain(targets.iter().enumerate().map(one))
        .collect();
    let all_name = if all { ALL_CONTAINERS.len() } else { 0 };
    let col = |f: fn(&LogTarget) -> usize| targets.iter().map(f).max().unwrap_or(0);
    let widths = [
        col(|x| x.name.chars().count()).max(all_name),
        "init container".len(),
        col(|x| state_text(x).0.chars().count()).max(too_many.len()),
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
