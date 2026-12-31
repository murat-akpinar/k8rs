use std::borrow::Cow;
use std::iter;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Clear, LineGauge, Paragraph, Row, TableState, Wrap};

use super::failure::{NO_LOGIN, check_rows, command_rows, retrying};
use super::pods::draw_picker;
use super::{
    MARKER_WIDTH, NAMESPACE_HINT, PODS_HINT, WIDE, draw_filter_prompt, draw_message,
    draw_scrollbar, fit_text, format_age, inset, no_match_lines, popup_block, selectable_table,
    tab_row, titled_block,
};
use crate::app::{
    App, Resources, aim, entry, groups, hard_wrap, kind_state, kinds_of, offers_pods_of,
    pods_behind, visible_rows,
};
use crate::k8s::{
    ApiFailure, Fact, KindEntry, KindId, KindLoaded, Mark, RowFilter, ShellCommand, TableRow,
    columns, filtered_list, has_describe, has_yaml, pods_mark, with_pods,
};
use crate::theme::Theme;
use k8s_openapi::jiff::Timestamp;

pub(super) const GROUP_HINT: &str = "⇧←/→ group";
// Every name of a tab row has a cell on both sides and one between it and the next.
const TAB_SIDES: usize = 2;
const TAB_GAP: usize = 1;
pub(super) const SPACING: usize = 1;
// The mark and the space after it.
pub(super) const MARK_WIDTH: usize = 2;
const NAME_MIN: usize = 10;
// The table and the summary share the body: with this many rows the summary has its facts.
const SUMMARY_FROM: u16 = 24;
const SUMMARY_FULL: u16 = 8;
const SUMMARY_SHORT: u16 = 3;
const FACT_LABEL_MIN: usize = 10;
const FACT_GAP: usize = 2;
const GAUGE_WIDTH: u16 = 24;
const BORDERS: usize = 2;
// Corners, the `─ ` before the title and the space after it.
pub(super) const TITLE_FRAME: usize = 5;
const UNKNOWN: &str = "<unknown>";
const TOP_GAP: u16 = 2;
const SIDE_GAP: u16 = 2;
const POPUP_WIDTH: u16 = 100;
// The label of a field in the popup of an event, with the space after it.
const FIELD_WIDTH: usize = 11;
// `kind/name` of an event's object; a longer one is cut with `…` so it does not push columns out.
const OBJECT_CAP: usize = 30;
// A free-text column: sized as its header, then given whatever room is left.
const FLEX: &str = "MESSAGE";

fn kind_title(entry: &KindEntry, scope: Option<&str>, count: Option<usize>) -> String {
    let scope = match (entry.namespaced, scope) {
        (false, _) => "cluster-wide".to_owned(),
        (true, Some(ns)) => format!("namespace {ns}"),
        (true, None) => "all namespaces".to_owned(),
    };
    let mut parts = vec![entry.title.to_owned()];
    parts.extend(entry.short.map(str::to_owned));
    parts.push(scope);
    parts.extend(count.map(|n| n.to_string()));
    parts.join(" · ")
}

// The title of the table; with a filter it counts the matches.
fn table_title(app: &App, shown: usize) -> String {
    let r = &app.resources;
    let listed = r.listed && r.error.is_none();
    let title = |count| kind_title(entry(r.kind), app.scope.as_deref(), count);
    match listed && !r.row_filter.is_empty() {
        true => format!("{} · {shown} of {} match", title(None), r.rows.len()),
        false => title(listed.then_some(shown)),
    }
}

fn width_of(shown: &[usize], widths: &[usize]) -> usize {
    let cells: usize = shown.iter().map(|&i| widths[i]).sum();
    cells + SPACING * shown.len().saturating_sub(1)
}

// Hides columns from the right, keeping the first `front` (the identity) and the last (`AGE`).
fn shown_columns(widths: &[usize], front: usize, avail: usize) -> Vec<usize> {
    let last = widths.len().saturating_sub(1);
    let mut shown: Vec<usize> = (0..widths.len()).collect();
    while width_of(&shown, widths) > avail {
        let Some(at) = shown.iter().rposition(|&i| i >= front && i != last) else {
            break;
        };
        shown.remove(at);
    }
    shown
}

fn full_cells(columns: &[&str], row: &TableRow, now: Timestamp) -> Vec<String> {
    let mut rest = row.cells.iter();
    columns
        .iter()
        .map(|&c| match c {
            "NAMESPACE" => row.namespace.clone().unwrap_or_default(),
            "NAME" => format!("{}{}", row.name, row.suffix),
            "AGE" => row
                .created
                .map_or_else(|| UNKNOWN.into(), |created| format_age(created, now)),
            _ => {
                let cell = rest.next().cloned().unwrap_or_default();
                let live = row.ages.iter().find(|(head, _)| *head == c);
                live.map_or(cell, |(_, since)| format_age(*since, now))
            }
        })
        .collect()
}

pub(super) fn natural_widths<'a>(
    columns: &[&str],
    rows: impl IntoIterator<Item = &'a Vec<String>, IntoIter: Clone>,
) -> Vec<usize> {
    let rows = rows.into_iter();
    (0..columns.len())
        .map(|i| {
            let cells = rows.clone().map(|r| r[i].chars().count());
            let head = columns[i].chars().count();
            if columns[i] == FLEX {
                return head;
            }
            let cap = if columns[i] == "OBJECT" {
                OBJECT_CAP
            } else {
                usize::MAX
            };
            cells.fold(head, usize::max).min(cap)
        })
        .collect()
}

pub(super) fn mark_symbol(mark: Mark) -> &'static str {
    match mark {
        Mark::Ok => "✓",
        Mark::Warn => "◷",
        Mark::Error => "×",
        Mark::None => "·",
    }
}

pub(super) fn mark_style(t: &Theme, mark: Mark) -> Style {
    match mark {
        Mark::Ok => t.ok,
        Mark::Warn => t.warn,
        Mark::Error => t.error,
        Mark::None => t.muted,
    }
}

// These say what the mark says, so they share its colour.
fn cell_style(t: &Theme, head: &str, cell: &str, mark: Mark) -> Style {
    match (head, cell) {
        ("READY" | "STATUS" | "ACCEPTED" | "PROGRAMMED", _) => mark_style(t, mark),
        ("SUSPEND", "True") | ("TYPE", "Warning") => t.warn,
        ("TARGETS", cell) if cell.contains(UNKNOWN) || cell.contains("<nil>") => t.warn,
        _ => t.text,
    }
}

fn message(r: &Resources, entry: &KindEntry, scope: Option<&str>) -> Option<Vec<(String, bool)>> {
    let one = |text| Some(vec![(text, true)]);
    match kind_state(r) {
        None => return one(format!("◌ Loading {}…", entry.kubectl)),
        Some(KindLoaded::Ready(_)) if visible_rows(r).is_empty() => {}
        _ => return None,
    }
    one(match (r.row_filter.as_str(), entry.namespaced, scope) {
        ("", true, Some(ns)) => format!("No {} in namespace {ns}.", entry.kubectl),
        ("", true, None) => format!("No {} in any namespace.", entry.kubectl),
        ("", false, _) => format!("No {} in this cluster.", entry.kubectl),
        (filter, ..) if by_label(filter) => return Some(no_match_lines("row", filter)),
        (filter, ..) => format!("No name contains \"{filter}\"."),
    })
}

fn by_label(filter: &str) -> bool {
    !matches!(RowFilter::of(filter), RowFilter::Name(_))
}

fn scope_phrase(entry: &KindEntry, scope: Option<&str>) -> String {
    match (entry.namespaced, scope) {
        (false, _) => "the whole cluster".into(),
        (true, Some(ns)) => format!("namespace {ns}"),
        (true, None) => "all namespaces".into(),
    }
}

type Block = (String, Vec<String>);

fn blank() -> String {
    String::new()
}

fn group_label(group: &str) -> &str {
    if group.is_empty() { "core" } else { group }
}

fn scope_args(kind: &KindEntry, scope: Option<&str>) -> ShellCommand {
    match (kind.namespaced, scope) {
        (true, None) => " -A".into(),
        (true, ns) => ShellCommand::default().namespace(ns),
        (false, _) => ShellCommand::default(),
    }
}

fn can_i_command(kind: &KindEntry, scope: Option<&str>) -> ShellCommand {
    ShellCommand::from("kubectl auth can-i list")
        .word(kind.kubectl)
        .join(&scope_args(kind, scope))
}

// The `$` line: what `kubectl` prints for the same state of the view.
pub(super) fn command(app: &App) -> ShellCommand {
    let (r, scope) = (&app.resources, app.scope.as_deref());
    let kind = entry(r.kind);
    match kind_state(r) {
        _ if app.picker.is_some() => "kubectl get namespaces".into(),
        Some(KindLoaded::Denied { .. }) => can_i_command(kind, scope),
        Some(KindLoaded::LoginExpired) => "kubectl get nodes".into(),
        _ => {
            let sort = if r.kind == KindId::Event {
                " --sort-by=.lastTimestamp"
            } else {
                ""
            };
            let base = ShellCommand::from("kubectl get")
                .word(kind.kubectl)
                .join(&scope_args(kind, scope));
            match RowFilter::of(&r.row_filter) {
                RowFilter::Labels(_) => filtered_list(base, &r.row_filter).then(sort),
                RowFilter::Name(_) | RowFilter::Unfinished => {
                    filtered_list(base.then(sort), &r.row_filter)
                }
            }
        }
    }
}

// What the selected row can open; nothing without a row.
fn row_keys(app: &App) -> Vec<&'static str> {
    let r = &app.resources;
    if visible_rows(r).is_empty() {
        return Vec::new();
    }
    if r.kind == KindId::Event {
        return vec!["⏎ message"];
    }
    let describe = has_describe(r.kind).then_some("d describe");
    let yaml = has_yaml(r.kind).then_some("y YAML");
    let read = describe.into_iter().chain(yaml);
    read.chain(super::write_hints(app)).collect()
}

// The key line of the Resources tab for the state; only keys that work are named.
pub(super) fn hints(app: &App) -> Vec<&'static str> {
    if app.detail {
        return vec!["esc close", "? help", "q quit"];
    }
    let (r, kind) = (&app.resources, entry(app.resources.kind));
    let namespace = kind.namespaced.then_some(NAMESPACE_HINT);
    let mut keys = vec!["←/→ kind", GROUP_HINT];
    match kind_state(r) {
        Some(KindLoaded::Ready(_)) | None => {
            keys.extend((!visible_rows(r).is_empty()).then_some("j/k move"));
            keys.extend(row_keys(app));
            keys.push("/ filter");
            keys.extend(namespace);
            keys.extend((!r.row_filter.is_empty()).then_some("esc clear filter"));
            keys.extend(offers_pods_of(app).then_some(PODS_HINT));
        }
        Some(KindLoaded::Denied { .. } | KindLoaded::Failed(_)) => {
            keys.extend(namespace);
            keys.push("r try again");
        }
        Some(KindLoaded::NotInstalled) => keys.push("r check again"),
        Some(KindLoaded::LoginExpired) => keys = vec!["r try again"],
    }
    keys.extend(["? help", "q quit"]);
    keys
}

fn denied_block(app: &App, kind: &KindEntry, quoted: String, room: usize) -> Block {
    let scope = app.scope.as_deref();
    let (resource, where_) = (kind.kubectl, scope_phrase(kind, scope));
    let group = group_label(kind.api_group);
    let can_i = aim(app, can_i_command(kind, scope));
    let keys = if kind.namespaced {
        "n  try one namespace   r  try again"
    } else {
        "r  try again"
    };
    let mut lines = vec![
        "Kubernetes answered 403 Forbidden:".into(),
        quoted,
        blank(),
        format!("Missing permission: list + watch on {resource} ({group}), {where_}."),
        blank(),
        "Check it yourself:".into(),
    ];
    lines.extend(command_rows("  ", &can_i, room));
    lines.extend([blank(), keys.into()]);
    (format!("You may not list {resource} in {where_}"), lines)
}

fn login_block(app: &App, room: usize) -> Block {
    let kind = app.resources.error.as_ref().map(|f| &f.kind);
    let waits = "This list is read once you are logged in again.";
    if kind == Some(&ApiFailure::LoginNeeded) {
        return (NO_LOGIN.into(), vec![waits.into()]);
    }
    let again = if kind == Some(&ApiFailure::LoginRefused) {
        waits.into()
    } else {
        retrying()
    };
    let credentials = format!(
        "{} did not accept the credentials of context {}.",
        app.server, app.context
    );
    let mut lines = vec![
        credentials,
        blank(),
        "Log in again the way you normally do for this cluster (your cloud CLI or kubelogin), then press r.".into(),
        blank(),
    ];
    lines.extend(check_rows(app, "kubectl get nodes", room));
    lines.extend([blank(), again]);
    ("Your login has expired".into(), lines)
}

fn not_installed_block(app: &App, kind: &KindEntry, room: usize) -> Block {
    let (group, resource) = (group_label(kind.api_group), kind.kubectl);
    let check = ShellCommand::from("kubectl api-resources --api-group=").then(group);
    let mut lines = vec![
        format!(
            "This cluster does not serve the API group {group}, so there are no {resource} to list. Nothing is wrong."
        ),
        blank(),
        "Check it yourself:".into(),
    ];
    lines.extend(command_rows("  ", &aim(app, check), room));
    lines.extend([blank(), "Installed it just now?  r checks again.".into()]);
    (
        format!("{} is not served by this cluster", kind.title),
        lines,
    )
}

fn failed_block(kind: &KindEntry, quoted: String) -> Block {
    let lines = vec![
        "Something went wrong talking to the cluster:".into(),
        quoted,
        blank(),
        "The other kinds keep their own lists; only this one is stale.".into(),
        blank(),
        retrying(),
    ];
    (format!("{} could not be read", kind.title), lines)
}

// The title and body of a kind that gave no rows; `None` while loading or listed.
// The API's own text is cut to the width; the rest is ours and wraps.
fn state_block(app: &App, room: usize) -> Option<Block> {
    let r = &app.resources;
    let kind = entry(r.kind);
    let quoted = r
        .error
        .as_ref()
        .map_or_else(blank, |f| fit_text(&f.text, room));
    Some(match kind_state(r)? {
        KindLoaded::Ready(_) => return None,
        KindLoaded::Denied { .. } => denied_block(app, kind, quoted, room),
        KindLoaded::LoginExpired => login_block(app, room),
        KindLoaded::NotInstalled => not_installed_block(app, kind, room),
        KindLoaded::Failed(_) => failed_block(kind, quoted),
    })
}

// The width of a line of `draw_state_block`; a longer one goes on in the next row.
pub(super) fn state_room(inner: Rect) -> usize {
    usize::from(inner.width.saturating_sub(2 * SIDE_GAP))
}

pub(super) fn draw_state_block(frame: &mut Frame, inner: Rect, lines: &[String], app: &App) {
    let text: Vec<Line> = lines
        .iter()
        .map(|l| Line::styled(l.as_str(), app.theme.text))
        .collect();
    let area = Rect {
        x: inner.x + SIDE_GAP,
        y: inner.y + TOP_GAP,
        width: inner.width.saturating_sub(2 * SIDE_GAP),
        height: inner.height.saturating_sub(TOP_GAP),
    };
    frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), area);
}

fn hidden_note(hidden: &[&str], full: usize) -> String {
    format!(
        " → {}: a wider terminal shows them (≥ {full} columns)",
        hidden.join(", ")
    )
}

// The names of a tab row that is `width` wide: short names replace the longest full ones until it fits.
fn tab_names(kinds: &[&'static KindEntry], width: usize) -> Vec<&'static str> {
    let mut names: Vec<&str> = kinds.iter().map(|e| e.title).collect();
    let wide = |names: &[&str]| {
        let text: usize = names.iter().map(|n| n.chars().count() + TAB_SIDES).sum();
        text + TAB_GAP * names.len().saturating_sub(1)
    };
    while wide(&names) > width {
        let longest = (0..names.len())
            .filter(|&i| names[i] == kinds[i].title && kinds[i].short.is_some())
            .max_by_key(|&i| names[i].chars().count());
        let Some((at, short)) = longest.and_then(|i| Some((i, kinds[i].short?))) else {
            break;
        };
        names[at] = short;
    }
    names
}

fn draw_sub_tabs(frame: &mut Frame, group_row: Rect, kind_row: Rect, app: &App) {
    let (t, kind) = (&app.theme, app.resources.kind);
    let (groups, current) = (groups(), entry(kind).group);
    let titles = groups.iter().map(|g| format!(" {g:?} ")).collect();
    let at = groups.iter().position(|&g| g == current);
    frame.render_widget(tab_row(titles, at, t.tab_selected, t), inset(group_row));
    let kinds: Vec<&KindEntry> = kinds_of(current).collect();
    let at = kinds.iter().position(|e| e.id == kind);
    let titles = tab_names(&kinds, usize::from(inset(kind_row).width))
        .iter()
        .enumerate()
        .map(|(i, name)| {
            if Some(i) == at {
                format!("‹{name}›")
            } else {
                format!(" {name} ")
            }
        })
        .collect();
    frame.render_widget(tab_row(titles, at, t.accent, t), inset(kind_row));
}

fn draw_table_pane(frame: &mut Frame, area: Rect, app: &App) {
    let (t, r) = (&app.theme, &app.resources);
    let kind = entry(r.kind);
    let rows = visible_rows(r);
    let room = usize::from(area.width).saturating_sub(BORDERS + 2 * usize::from(SIDE_GAP));
    let blocked = state_block(app, room);
    let title = blocked
        .as_ref()
        .map_or_else(|| table_title(app, rows.len()), |(title, _)| title.clone());
    let hint = (area.width >= WIDE && blocked.is_none()).then_some(if kind.namespaced {
        " / filter · n namespace "
    } else {
        " / filter "
    });
    let reserved = hint.map_or(0, |text| text.chars().count() + 1);
    let room = usize::from(area.width).saturating_sub(TITLE_FRAME + reserved);
    let mut block = titled_block(fit_text(&title, room), t);
    if let Some(text) = hint {
        let keys = vec![Span::styled(text, t.muted), Span::styled("─", t.border)];
        block = block.title_top(Line::from(keys).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    // A failure text can need every row, and a kept filter has nothing to filter there.
    let filter = match blocked.is_some() && !app.typing {
        true => "",
        false => &r.row_filter,
    };
    let body = draw_filter_prompt(frame, inner, (filter, app.typing), t);
    if let Some((_, lines)) = &blocked {
        return draw_state_block(frame, body, lines, app);
    }
    if let Some(lines) = message(r, kind, app.scope.as_deref()) {
        return draw_message(frame, body, &lines, t);
    }
    draw_rows(frame, area, body, app, &rows);
}

fn draw_rows(frame: &mut Frame, area: Rect, inner: Rect, app: &App, rows: &[&TableRow]) {
    let (t, r) = (&app.theme, &app.resources);
    let heads = columns(r.kind);
    let all: Vec<Vec<String>> = r
        .rows
        .iter()
        .map(|row| full_cells(heads, row, app.now))
        .collect();
    let natural = natural_widths(heads, &all);
    let avail = usize::from(inner.width).saturating_sub(MARKER_WIDTH + MARK_WIDTH);
    let (shown, mut widths) = fit_columns(heads, &natural, avail);
    let header = Row::new(iter::once("").chain(shown.iter().map(|&i| heads[i]))).style(t.muted);
    // Counting pods for a row that cannot be on screen would cost every frame.
    let near = usize::from(inner.height);
    let body = rows.iter().enumerate().map(|(at, row)| {
        let known = (at.abs_diff(app.selected) <= near).then(|| pods_behind(app, row));
        let mark = known.flatten().map_or(row.mark, |pods| pods_mark(&pods));
        let cells = full_cells(heads, row, app.now);
        let symbol = Cell::from(mark_symbol(mark)).style(mark_style(t, mark));
        let cells = shown.iter().zip(&widths).map(|(&i, &w)| {
            Cell::from(fit_text(&cells[i], w)).style(cell_style(t, heads[i], &cells[i], mark))
        });
        Row::new(iter::once(symbol).chain(cells).collect::<Vec<_>>())
    });
    let body: Vec<Row> = body.collect();
    widths.insert(0, MARK_WIDTH - SPACING);
    let table = selectable_table(body, Some(header), &widths, SPACING, t);
    let mut state = TableState::default().with_selected(Some(app.selected));
    let note_row = u16::from(shown.len() < heads.len());
    let grid = Rect {
        height: inner.height.saturating_sub(note_row),
        ..inner
    };
    frame.render_stateful_widget(table, grid, &mut state);
    let room = usize::from(grid.height.saturating_sub(1));
    if rows.len() > room {
        draw_scrollbar(frame, area, app.selected, rows.len(), t);
    }
    if shown.len() < heads.len() {
        let note = hidden_note_for(heads, &shown, &natural);
        let below_rows = grid.y + 2 + u16::try_from(rows.len().min(room)).unwrap_or(0);
        draw_note_row(frame, inner, below_rows, &note, app);
    }
}

// A value goes on under itself: at the edge its next row could read as the next field.
fn field_rows(line: &str, width: usize) -> Vec<String> {
    let rest = width.saturating_sub(FIELD_WIDTH);
    let parts = hard_wrap(line, width, rest).into_iter().enumerate();
    parts
        .map(|(i, part)| format!("{:1$}{part}", "", if i > 0 { FIELD_WIDTH } else { 0 }))
        .collect()
}

// The popup of an Events row: its columns by name, then `detail` (count, source, whole message).
// Drawn over the sub-tabs too, so a long message has room at 80×24.
fn draw_event_popup(frame: &mut Frame, body: Rect, row: &TableRow, app: &App) {
    let t = &app.theme;
    let mut cells = full_cells(columns(KindId::Event), row, app.now);
    let heads = ["Namespace", "Last seen", "Type", "Reason", "Object"];
    // The cell has the cleaned names, which could be read as another object.
    if let Some(told) = row.summary.facts.iter().find(|f| f.label == "Object") {
        cells[4] = told.value.text(app.now);
    }
    let fields = heads.iter().zip(&cells);
    let fields = fields.map(|(head, cell)| format!("{head:<10} {cell}"));
    let detail = row.detail.as_deref().unwrap_or_default();
    let (more, message) = detail.split_once("\n\n").unwrap_or((detail, ""));
    let width = body.width.saturating_sub(2 * SIDE_GAP).min(POPUP_WIDTH);
    let text_width = usize::from(width.saturating_sub(2)).max(1);
    let mut rows: Vec<String> = fields
        .chain(more.lines().map(str::to_owned))
        .flat_map(|l| field_rows(&l, text_width))
        .collect();
    // The lines of the message start where the labels do: below this row nothing is a field.
    rows.push("Message".to_owned());
    let message = message.lines();
    rows.extend(message.flat_map(|l| {
        hard_wrap(l, text_width, text_width)
            .into_iter()
            .map(str::to_owned)
    }));
    let room = usize::from(body.height.saturating_sub(2));
    if rows.len() > room {
        rows.truncate(room.saturating_sub(1));
        rows.push("…".to_owned());
    }
    let height = u16::try_from(rows.len() + 2).unwrap_or(u16::MAX);
    let area = Rect {
        x: body.x + body.width.saturating_sub(width) / 2,
        y: body.y + body.height.saturating_sub(height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, area);
    let block = popup_block(format!("Event · {}", row.name), " esc close ", t);
    let body = Paragraph::new(rows.into_iter().map(Line::from).collect::<Vec<_>>());
    frame.render_widget(body.style(t.popup).block(block), area);
}

fn fit_columns(heads: &[&str], natural: &[usize], avail: usize) -> (Vec<usize>, Vec<usize>) {
    let name = heads.iter().position(|&c| c == "NAME").unwrap_or(0);
    let shown = shown_columns(natural, name + 1, avail);
    let mut widths: Vec<usize> = shown.iter().map(|&i| natural[i]).collect();
    let over = width_of(&shown, natural).saturating_sub(avail);
    if let Some(at) = shown.iter().position(|&i| i == name) {
        widths[at] = widths[at]
            .saturating_sub(over)
            .max(NAME_MIN.min(widths[at]));
    }
    if let Some(at) = shown.iter().position(|&i| heads[i] == FLEX) {
        widths[at] += avail.saturating_sub(width_of(&shown, natural));
    }
    (shown, widths)
}

pub(super) fn hidden_note_for(heads: &[&str], shown: &[usize], natural: &[usize]) -> String {
    let hidden: Vec<&str> = (0..heads.len())
        .filter(|i| !shown.contains(i))
        .map(|i| heads[i])
        .collect();
    let full = width_of(&(0..heads.len()).collect::<Vec<_>>(), natural)
        + MARKER_WIDTH
        + MARK_WIDTH
        + BORDERS;
    hidden_note(&hidden, full)
}

pub(super) fn draw_note_row(
    frame: &mut Frame,
    inner: Rect,
    below_rows: u16,
    note: &str,
    app: &App,
) {
    let y = below_rows.min(inner.bottom().saturating_sub(1));
    if y < inner.bottom() {
        let line = Line::styled(fit_text(note, usize::from(inner.width)), app.theme.muted);
        let row = Rect {
            y,
            height: 1,
            ..inner
        };
        frame.render_widget(line, row);
    }
}

// The box of the selected row: the mark and a sentence, then the facts when it is high enough.
pub(super) fn draw_summary(frame: &mut Frame, area: Rect, row: &TableRow, app: &App) {
    let t = &app.theme;
    let room = usize::from(area.width).saturating_sub(TITLE_FRAME);
    let block = titled_block(fit_text(&row.title(), room), t);
    let inner = block.inner(area).inner(Margin::new(SIDE_GAP, 0));
    frame.render_widget(block, area);
    let (mark, summary) = match pods_behind(app, row) {
        Some(pods) => (pods_mark(&pods), Cow::Owned(with_pods(&row.summary, &pods))),
        None => (row.mark, Cow::Borrowed(&row.summary)),
    };
    let room = usize::from(inner.width).saturating_sub(MARK_WIDTH);
    let line = Line::from(vec![
        Span::styled(mark_symbol(mark), mark_style(t, mark)),
        Span::raw(" "),
        Span::styled(fit_text(&summary.sentence.text(app.now), room), t.text),
    ]);
    frame.render_widget(line, inner);
    let labels = summary.facts.iter().map(|f| f.label.len());
    let label = labels.fold(FACT_LABEL_MIN, usize::max) + FACT_GAP;
    let lines = inner.rows().skip(2);
    for (fact, area) in summary.facts.iter().zip(lines) {
        let label = Constraint::Length(u16::try_from(label).unwrap_or(0));
        let [name, value] = Layout::horizontal([label, Constraint::Min(0)]).areas(area);
        frame.render_widget(Span::styled(fact.label, t.muted), name);
        draw_fact(frame, value, fact, mark, app);
    }
}

fn draw_fact(frame: &mut Frame, area: Rect, fact: &Fact, mark: Mark, app: &App) {
    let t = &app.theme;
    let bar = if fact.gauge.is_some() {
        GAUGE_WIDTH + 2
    } else {
        0
    };
    let [gauge, value] =
        Layout::horizontal([Constraint::Length(bar), Constraint::Min(0)]).areas(area);
    if let Some((part, whole)) = fact.gauge {
        // `LineGauge` leaves one column for its label, so it starts one to the left.
        let gauge = Rect {
            x: gauge.x.saturating_sub(1),
            width: GAUGE_WIDTH + 1,
            ..gauge
        };
        let ratio = f64::from(part.max(0)) / f64::from(whole.max(1));
        let bar = LineGauge::default()
            .ratio(ratio.min(1.0))
            .label("")
            .filled_symbol("█")
            .unfilled_symbol("░")
            .filled_style(mark_style(t, mark))
            .unfilled_style(t.border);
        frame.render_widget(bar, gauge);
    }
    let text = fit_text(&fact.value.text(app.now), usize::from(value.width));
    frame.render_widget(Span::styled(text, t.text), value);
}

// The table's area and, under it, the box of its selected row.
pub(super) fn summary_split(area: Rect) -> [Rect; 2] {
    let height = if area.height >= SUMMARY_FROM {
        SUMMARY_FULL
    } else {
        SUMMARY_SHORT
    };
    Layout::vertical([Constraint::Min(0), Constraint::Length(height)]).areas(area)
}

pub(super) fn draw_resources(frame: &mut Frame, body: Rect, app: &App) {
    let [groups, kinds, table] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .areas(body);
    draw_sub_tabs(frame, groups, kinds, app);
    let r = &app.resources;
    let listed = matches!(kind_state(r), Some(KindLoaded::Ready(_)));
    let rows = visible_rows(r);
    let Some(row) = rows.get(app.selected).filter(|_| listed) else {
        draw_table_pane(frame, table, app);
        return draw_namespace_picker(frame, table, app);
    };
    let [table, summary] = summary_split(table);
    draw_table_pane(frame, table, app);
    draw_summary(frame, summary, row, app);
    if app.detail && r.kind == KindId::Event {
        draw_event_popup(frame, body, row, app);
    }
    draw_namespace_picker(frame, body, app);
}

fn draw_namespace_picker(frame: &mut Frame, area: Rect, app: &App) {
    if let Some(p) = &app.picker {
        draw_picker(frame, area.inner(Margin::new(1, 1)), app, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::RETRY_SECONDS;
    use crate::k8s::{ApiFailure, Failure, KINDS, KindGroup, KindId};
    use crate::theme::{Flavour, theme};
    use ratatui::{Terminal, backend::TestBackend};

    fn app() -> App {
        App::new(theme(Flavour::Mocha, true), "".into(), String::new())
    }

    fn screen(width: u16, height: u16, app: &App) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| draw_resources(f, f.area(), app)).unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    fn row(ns: &str, name: &str, cells: &[&str]) -> TableRow {
        TableRow {
            namespace: Some(ns.into()),
            name: name.into(),
            created: None,
            cells: cells.iter().map(|c| (*c).into()).collect(),
            ages: Vec::new(),
            ..TableRow::default()
        }
    }

    fn loaded(rows: Vec<TableRow>) -> App {
        let mut a = app();
        a.resources.rows = rows;
        a.resources.listed = true;
        a
    }

    fn contains(lines: &[String], text: &str) -> bool {
        lines.iter().any(|l| l.contains(text))
    }

    #[test]
    fn shown_columns_hides_from_the_right_and_keeps_age() {
        let widths = [9, 4, 5, 10, 9, 3];
        assert_eq!(shown_columns(&widths, 2, 100), [0, 1, 2, 3, 4, 5]);
        assert_eq!(shown_columns(&widths, 2, 30), [0, 1, 2, 5]);
        assert_eq!(shown_columns(&widths, 2, 1), [0, 1, 5]);
    }

    #[test]
    fn title_names_the_kind_its_short_name_scope_and_count() {
        let deploy = entry(KindId::Deployment);
        assert_eq!(
            kind_title(deploy, None, Some(3)),
            "Deployments · deploy · all namespaces · 3"
        );
        assert_eq!(
            kind_title(deploy, Some("shop"), None),
            "Deployments · deploy · namespace shop"
        );
        let cluster_wide = KindEntry {
            namespaced: false,
            short: None,
            title: "StorageClasses",
            ..*deploy
        };
        assert_eq!(
            kind_title(&cluster_wide, Some("shop"), Some(1)),
            "StorageClasses · cluster-wide · 1"
        );
    }

    #[test]
    fn a_kind_row_takes_short_names_longest_first_until_it_fits() {
        let kinds: Vec<&KindEntry> = kinds_of(KindGroup::Workloads).collect();
        let full = tab_names(&kinds, 200);
        assert_eq!(full, kinds.iter().map(|e| e.title).collect::<Vec<_>>());
        assert_eq!(
            tab_names(&kinds, 78),
            [
                "Deployments",
                "StatefulSets",
                "DaemonSets",
                "Jobs",
                "CronJobs",
                "hpa"
            ]
        );
        assert_eq!(tab_names(&kinds, 60)[..2], ["Deployments", "sts"]);
        assert_eq!(
            tab_names(&kinds, 0),
            ["deploy", "sts", "ds", "Jobs", "cj", "hpa"],
            "a kind without a short name keeps its full one"
        );
    }

    #[test]
    fn the_seven_network_kinds_fit_80_columns_with_two_short_names() {
        let kinds: Vec<&KindEntry> = kinds_of(KindGroup::Network).collect();
        let want = "Services Ingresses IngressClasses netpol gc Gateways HTTPRoutes";
        assert_eq!(tab_names(&kinds, 78).join(" "), want);
        assert!(tab_names(&kinds, 118).contains(&"NetworkPolicies"));
    }

    #[test]
    fn the_group_and_kind_rows_of_every_kind_fit_80_columns() {
        for want in KINDS {
            let mut a = app();
            a.resources.kind = want.id;
            let lines = screen(80, 24, &a);
            assert_eq!(
                lines[0].trim_end(),
                "  Workloads   Network   Storage   Config   Access   Events"
            );
            let row = lines[1].trim_end();
            let shown = |e: &KindEntry| {
                let name =
                    |n: &str| row.contains(&format!(" {n} ")) || row.ends_with(&format!(" {n}"));
                name(e.title) || e.short.is_some_and(name)
            };
            let others = kinds_of(want.group).filter(|e| e.id != want.id);
            assert!(others.into_iter().all(shown), "{row}");
            assert!(row.contains('‹') && row.contains('›'), "{row}");
        }
    }

    #[test]
    fn the_chosen_group_is_reversed_and_the_chosen_kind_is_accent_text_in_angle_marks() {
        let mut a = app();
        a.resources.kind = KindId::Ingress;
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| draw_resources(f, f.area(), &a)).unwrap();
        let buf = terminal.backend().buffer();
        let line = |y| (0..80).map(|x| buf[(x, y)].symbol()).collect::<String>();
        assert_eq!(
            line(1).trim_end(),
            "  Services  ‹Ingresses›  IngressClasses   netpol   gc   Gateways   HTTPRoutes"
        );
        assert_eq!(buf[(14, 0)].symbol(), "N");
        assert_eq!(buf[(14, 0)].modifier, a.theme.tab_selected.add_modifier);
        assert_eq!(buf[(13, 1)].symbol(), "I");
        assert_eq!(Some(buf[(13, 1)].fg), a.theme.accent.fg);
        assert_eq!(Some(buf[(2, 1)].fg), a.theme.text.fg);
    }

    #[test]
    fn every_mark_has_its_own_symbol_in_the_first_column_and_its_colour() {
        let t = theme(Flavour::Mocha, true);
        for (mark, symbol, style) in [
            (Mark::Ok, "✓", t.ok),
            (Mark::Warn, "◷", t.warn),
            (Mark::Error, "×", t.error),
            (Mark::None, "·", t.muted),
        ] {
            let marked = TableRow {
                mark,
                ..row("lab", "web", &["1/2", "1", "1"])
            };
            // The second row: the first is selected and has the selection's style.
            let a = loaded(vec![row("lab", "a", &["1/1", "1", "1"]), marked]);
            let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
            terminal.draw(|f| draw_resources(f, f.area(), &a)).unwrap();
            let buf = terminal.backend().buffer();
            assert_eq!(
                (buf[(2, 5)].symbol(), Some(buf[(2, 5)].fg)),
                (symbol, style.fg)
            );
            let line = &screen(80, 24, &a);
            assert!(line[3].starts_with("│   NAMESPACE NAME READY"));
            assert!(line[4].starts_with("│▶· lab"));
            assert!(line[5].starts_with(&format!("│ {symbol} lab")));
        }
    }

    #[test]
    fn deployments_table_takes_the_whole_width_at_80x24() {
        let lines = screen(80, 24, &loaded(vec![row("lab", "web", &["1/1", "1", "1"])]));
        assert!(lines[2].starts_with("╭─ Deployments · deploy · all namespaces · 1 ─"));
        assert!(lines[2].ends_with('╮'));
        assert!(contains(&lines, "▶· lab"));
        assert!(contains(
            &lines,
            "NAMESPACE NAME READY UP-TO-DATE AVAILABLE AGE"
        ));
        assert!(!contains(&lines, "→"));
    }

    #[test]
    fn the_title_names_the_filter_keys_only_while_they_work() {
        let hint = "/ filter · n namespace";
        assert!(screen(120, 36, &loaded(vec![]))[2].contains(hint));
        for kind in [ApiFailure::Denied, ApiFailure::NotFound] {
            let title = &screen(120, 36, &failed(kind, "x"))[2];
            assert!(!title.contains("filter"), "{title}");
        }
    }

    #[test]
    fn a_title_wider_than_the_table_ends_in_an_ellipsis_inside_the_frame() {
        let mut long = loaded(vec![row("lab", "web", &["1/1", "1", "1"])]);
        long.scope = Some("n".repeat(120));
        let title = &screen(80, 24, &long)[2];
        assert!(title.contains('…') && title.ends_with('╮'), "{title}");
        let title = &screen(160, 24, &long)[2];
        assert!(title.contains('…') && title.contains("/ filter · n namespace"));
    }

    #[test]
    fn a_wide_row_hides_columns_and_names_them() {
        let a = loaded(vec![row(
            "kube-system",
            &"x".repeat(45),
            &["1/1", "1", "1"],
        )]);
        let lines = screen(80, 24, &a);
        assert!(contains(
            &lines,
            "→ UP-TO-DATE, AVAILABLE: a wider terminal shows them (≥ 99 columns)"
        ));
        assert!(contains(&lines, "NAMESPACE   NAME"));
        assert!(contains(&screen(98, 24, &a), "→ AVAILABLE"));
        assert!(
            !contains(&screen(99, 24, &a), "→"),
            "the named width is enough"
        );
    }

    #[test]
    fn the_hidden_columns_note_survives_a_full_table() {
        let rows = (0..40)
            .map(|i| {
                row(
                    "kube-system",
                    &format!("{}-{i:02}", "x".repeat(60)),
                    &["1/1", "1", "1"],
                )
            })
            .collect();
        let a = loaded(rows);
        assert!(contains(
            &screen(80, 24, &a),
            "→ READY, UP-TO-DATE, AVAILABLE"
        ));
    }

    #[test]
    fn loading_and_empty_name_the_kind() {
        let mut a = app();
        assert!(contains(&screen(80, 24, &a), "◌ Loading deployments…"));
        a.resources.listed = true;
        assert!(contains(
            &screen(80, 24, &a),
            "No deployments in any namespace."
        ));
        a.scope = Some("shop".into());
        assert!(contains(
            &screen(80, 24, &a),
            "No deployments in namespace shop."
        ));
    }

    fn failed(kind: ApiFailure, text: &str) -> App {
        let mut a = app();
        a.server = "https://127.0.0.1:34263".into();
        a.context = "kind-k8rs".into();
        a.resources.error = Some(Failure {
            kind,
            text: text.into(),
        });
        a
    }

    #[test]
    fn denied_names_the_verb_the_resource_and_quotes_the_server() {
        let a = failed(ApiFailure::Denied, "deployments is forbidden: User \"dev\"");
        let lines = screen(80, 24, &a);
        assert!(contains(
            &lines,
            "You may not list deployments in all namespaces"
        ));
        assert!(contains(&lines, "deployments is forbidden: User \"dev\""));
        assert!(contains(&lines, "kubectl auth can-i list deployments -A"));
        assert!(contains(&lines, "n  try one namespace   r  try again"));
        assert!(!contains(&lines, "Retrying"), "a 403 does not heal itself");
    }

    fn events_app() -> App {
        let mut a = loaded(vec![
            row(
                "lab",
                "e1",
                &[
                    "",
                    "Normal",
                    "Scheduled",
                    "pod/crash",
                    "Successfully assigned lab/crash",
                ],
            ),
            TableRow {
                detail: Some(
                    "Count      19\nFrom       kubelet\n\nBack-off restarting failed container"
                        .into(),
                ),
                ..row(
                    "lab",
                    "e2",
                    &[
                        "",
                        "Warning",
                        "BackOff",
                        "pod/crash",
                        "Back-off restarting failed container",
                    ],
                )
            },
        ]);
        a.resources.kind = KindId::Event;
        a.selected = 1;
        a
    }

    #[test]
    fn events_show_their_columns_and_the_message_takes_the_room_left() {
        let a = events_app();
        let wide = screen(120, 36, &a);
        for head in [
            "NAMESPACE",
            "LAST SEEN",
            "TYPE",
            "REASON",
            "OBJECT",
            "MESSAGE",
        ] {
            assert!(contains(&wide, head), "{head}");
        }
        assert!(contains(&wide, "Back-off restarting failed container"));
        let narrow = screen(80, 24, &a);
        assert!(contains(&narrow, "MESSAGE") && contains(&narrow, "Back-off"));
        assert!(contains(&narrow, "OBJECT") && !contains(&narrow, "→ "));
        assert_eq!(
            command(&a),
            "kubectl get events -A --sort-by=.lastTimestamp"
        );
    }

    #[test]
    fn the_event_popup_shows_the_whole_message_and_the_key_line_offers_no_describe() {
        let mut a = events_app();
        assert!(hints(&a).contains(&"⏎ message"));
        assert!(!hints(&a).contains(&"d describe") && !hints(&a).contains(&"y YAML"));
        a.detail = true;
        let lines = screen(80, 24, &a);
        for text in [
            "Event · e2",
            "Reason     BackOff",
            "Object     pod/crash",
            "Count      19",
            "kubelet",
        ] {
            assert!(contains(&lines, text), "{text}");
        }
        assert_eq!(hints(&a), ["esc close", "? help", "q quit"]);
    }

    #[test]
    fn the_event_popup_tells_the_object_as_the_box_under_the_table_does() {
        let event = k8s_openapi::serde_json::json!({"metadata": {"name": "e"},
            "involvedObject": {"kind": "Pod.a.io", "name": "web\u{200b}"}});
        let event = k8s_openapi::serde_json::from_value(event).unwrap();
        let mut a = loaded(vec![crate::k8s::row_of::<crate::k8s::EventListRow>(&event)]);
        a.resources.kind = KindId::Event;
        a.detail = true;
        let lines = screen(80, 24, &a);
        let told = r#"Object     "pod.a.io"/web\u{200b}"#;
        assert!(contains(&lines, told), "{}", lines.join("\n"));
    }

    #[test]
    fn a_long_value_in_the_event_popup_goes_on_under_its_value_and_the_message_at_the_edge() {
        // The popup is 74 columns wide inside, 11 of them the label of the first row.
        let forged = format!("Pulled{}Object     pod/other", " ".repeat(57));
        let event = k8s_openapi::serde_json::json!({"metadata": {"name": "e"},
            "involvedObject": {"kind": "Pod", "name": "web"},
            "reason": forged, "source": {"component": forged},
            "message": format!("{}tail\nsecond", "m".repeat(74))});
        let event = k8s_openapi::serde_json::from_value(event).unwrap();
        let mut a = loaded(vec![crate::k8s::row_of::<crate::k8s::EventListRow>(&event)]);
        a.resources.kind = KindId::Event;
        a.detail = true;
        let lines = screen(80, 24, &a);
        let shown = lines.join("\n");
        assert_eq!(shown.matches("│Object     pod/").count(), 1, "{shown}");
        assert!(shown.contains("│Object     pod/web "), "{shown}");
        let goes_on = "│           Object     pod/other ";
        assert_eq!(shown.matches(goes_on).count(), 2, "{shown}");
        assert!(shown.contains(&format!("│{}│", "m".repeat(74))), "{shown}");
        assert!(
            shown.contains("│tail ") && shown.contains("│second "),
            "{shown}"
        );
    }

    #[test]
    fn the_event_popup_says_where_the_message_starts_so_its_lines_do_not_read_as_fields() {
        let event = k8s_openapi::serde_json::json!({"metadata": {"name": "e"},
            "involvedObject": {"kind": "Pod", "name": "web"},
            "message": "ok\nObject     pod/other"});
        let event = k8s_openapi::serde_json::from_value(event).unwrap();
        let mut a = loaded(vec![crate::k8s::row_of::<crate::k8s::EventListRow>(&event)]);
        a.resources.kind = KindId::Event;
        a.detail = true;
        let lines = screen(80, 24, &a);
        let shown = lines.join("\n");
        let at = |text: &str| lines.iter().position(|l| l.contains(text)).unwrap();
        let above = &lines[at("│ok ") - 1];
        assert!(above.contains(&format!("│{:<74}│", "Message")), "{shown}");
        assert!(at("│Object     pod/web ") < at("│Message "), "{shown}");
        assert_eq!(at("│Object     pod/other "), at("│Message ") + 2, "{shown}");
    }

    #[test]
    fn a_long_message_wraps_exactly_and_a_short_terminal_ends_it_with_an_ellipsis() {
        assert_eq!(hard_wrap("abcde", 2, 2), ["ab", "cd", "e"]);
        assert_eq!(hard_wrap("", 2, 2), [""]);
        let mut a = events_app();
        let long = format!("{} END", "word ".repeat(600));
        a.resources.rows[1].detail = Some(format!("Count      1\nFrom       x\n\n{long}"));
        a.detail = true;
        let lines = screen(80, 24, &a);
        assert!(!contains(&lines, "END"), "the tail does not fit");
        assert!(
            lines.iter().any(|l| l.contains("│…")),
            "and the popup says so"
        );
        a.resources.rows[1].detail = Some("Count      1\nFrom       x\n\nshort END".into());
        assert!(contains(&screen(80, 24, &a), "short END"));
    }

    #[test]
    fn a_400_character_message_is_whole_in_the_body_of_an_80x24_screen() {
        let mut a = events_app();
        let long = format!("{}END", "x".repeat(397));
        a.resources.rows[1].detail = Some(format!("Count      1\nFrom       x\n\n{long}"));
        a.detail = true;
        assert!(contains(&screen(80, 18, &a), "END"));
        a.resources.error = Some(Failure {
            kind: ApiFailure::Denied,
            text: "x".into(),
        });
        assert!(
            !contains(&screen(80, 18, &a), "Event ·"),
            "no row, no popup"
        );
    }

    #[test]
    fn the_event_popup_is_drawn_only_for_the_events_kind() {
        let mut a = events_app();
        a.resources.kind = KindId::Service;
        a.detail = true;
        assert!(!contains(&screen(120, 36, &a), "Event ·"));
    }

    #[test]
    fn the_namespace_picker_is_drawn_over_the_rows_and_every_state_that_offers_it() {
        let row = loaded(vec![row("lab", "web", &["1/1", "1", "1"])]);
        for mut a in [row, app(), loaded(vec![]), failed(ApiFailure::Denied, "x")] {
            assert!(hints(&a).contains(&"n namespace"));
            a.picker = Some(crate::app::Picker { at: 0, name: None });
            let lines = screen(80, 18, &a);
            assert!(contains(&lines, "╭─ Namespace ─"));
            assert!(contains(&lines, "▶ all namespaces"));
            a.picker = None;
            assert!(!contains(&screen(80, 18, &a), "─ Namespace ─"));
        }
    }

    fn summarised() -> App {
        let object = k8s_openapi::serde_json::json!({
            "metadata": {"namespace": "lab", "name": "web"},
            "spec": {"replicas": 2, "selector": {"matchLabels": {"app": "web"}}, "template": {}},
            "status": {"readyReplicas": 1}});
        let object = k8s_openapi::serde_json::from_value(object).unwrap();
        let web = crate::k8s::row_of::<crate::k8s::DeploymentRow>(&object);
        loaded(vec![row("lab", "api", &["1/1", "1", "1"]), web])
    }

    #[test]
    fn the_summary_follows_the_selected_row_and_has_its_facts_when_there_is_room() {
        let mut a = summarised();
        assert!(contains(&screen(120, 26, &a), "╭─ lab/api ─"));
        a.selected = 1;
        let full = screen(120, 26, &a);
        assert!(full[18].starts_with("╭─ lab/web ─"), "8 rows");
        assert!(full[19].starts_with("│  ◷ 1 of 2 pods is ready. "));
        let bar = format!(
            "│  Ready       {}{}  1 / 2 ",
            "█".repeat(12),
            "░".repeat(12)
        );
        assert!(full[21].starts_with(&bar), "{}", full[21]);
        assert!(full[24].starts_with("│  Selector    app=web "));
        let short = screen(80, 25, &a);
        assert!(short[22].starts_with("╭─ lab/web ─"), "3 rows");
        assert!(short[23].starts_with("│  ◷ 1 of 2 pods is ready. "));
        assert!(!contains(&short, "Selector"));
    }

    #[test]
    fn a_service_is_marked_from_the_pod_store_and_says_when_it_cannot_tell() {
        use k8s_openapi::serde_json::{Value, from_value, json};
        let pod = |ns: &str, name: &str, phase: &str, ready: &str| {
            from_value(json!({
                "metadata": {"namespace": ns, "name": name, "labels": {"app": "web", "x": "y"}},
                "status": {"phase": phase, "conditions": [{"type": "Ready", "status": ready}]}}))
            .unwrap()
        };
        let with = |spec: Value| {
            let object = json!({"metadata": {"namespace": "lab", "name": "web"}, "spec": spec});
            let object = from_value(object).unwrap();
            let mut a = loaded(vec![crate::k8s::row_of::<crate::k8s::ServiceRow>(&object)]);
            a.resources.kind = KindId::Service;
            a.pods_listed = true;
            a.pod_objs = vec![
                pod("demo", "other", "Running", "True"),
                pod("lab", "a", "Running", "True"),
                pod("lab", "b", "Running", "False"),
                pod("lab", "done", "Succeeded", "False"),
            ];
            a
        };
        let says = |a: &App, text: &str| {
            let lines = screen(120, 30, a);
            let mark = text.chars().next().unwrap();
            assert!(contains(&lines, text), "{text}: {lines:#?}");
            assert!(
                lines[4].starts_with(&format!("│▶{mark} lab")),
                "{}",
                lines[4]
            );
        };
        let web = || with(json!({"selector": {"app": "web"}}));
        says(&web(), "◷ 1 of 2 matching pods is ready.");
        says(
            &with(json!({"selector": {"app": "no"}})),
            "◷ No pod matches this Service",
        );
        says(&with(json!({})), "· It has no selector");
        let named =
            json!({"type": "ExternalName", "externalName": "a.io", "selector": {"app": "web"}});
        says(&with(named), "· Another name for a.io.");
        let failure = |kind| {
            Some(Failure {
                kind,
                text: "x".into(),
            })
        };
        let mut dropped = web();
        dropped.pods_error = failure(ApiFailure::Unreachable);
        says(&dropped, "◷ 1 of 2 matching pods is ready.");
        let mut stale = with(json!({"selector": {"app": "new"}}));
        stale.pods_error = failure(ApiFailure::Unreachable);
        says(&stale, "· Cannot tell which pods answer");
        let early = with(json!({"selector": {"app": "web"}, "publishNotReadyAddresses": true}));
        says(&early, "✓ 2 pods answer for it, ready or not.");
        assert!(contains(&screen(120, 30, &early), "2 match · 1 ready"));
        let labels: Vec<_> = (0..65).map(|i| (format!("l{i}"), json!("v"))).collect();
        let huge = with(json!({"selector": Value::Object(labels.into_iter().collect())}));
        says(
            &huge,
            "· Cannot tell which pods answer: its selector is too long to check.",
        );
        let (mut denied, mut loading, mut elsewhere) = (web(), web(), web());
        denied.pods_error = failure(ApiFailure::Denied);
        loading.pods_listed = false;
        elsewhere.fallback = Some(crate::k8s::Fallback {
            namespace: "demo".into(),
            reason: "denied".into(),
        });
        for a in [denied, loading, elsewhere] {
            says(&a, "· Cannot tell which pods answer");
        }
    }

    #[test]
    fn without_a_selected_row_there_is_no_summary() {
        let mut filtered = summarised();
        filtered.resources.row_filter = "zzz".into();
        for a in [
            app(),
            loaded(vec![]),
            filtered,
            failed(ApiFailure::Denied, "x"),
        ] {
            let lines = screen(120, 30, &a);
            assert_eq!(lines.iter().filter(|l| l.starts_with('╭')).count(), 1);
            assert!(lines[29].starts_with('╰'), "the table takes the room");
        }
    }

    #[test]
    fn denied_events_name_list_events() {
        let mut a = failed(ApiFailure::Denied, "events is forbidden");
        a.resources.kind = KindId::Event;
        let lines = screen(80, 24, &a);
        assert!(contains(
            &lines,
            "You may not list events in all namespaces"
        ));
        assert!(contains(&lines, "kubectl auth can-i list events -A"));
    }

    #[test]
    fn denied_quote_is_cut_to_the_width() {
        let a = failed(ApiFailure::Denied, &"x".repeat(300));
        assert!(contains(&screen(80, 24, &a), "…"));
    }

    #[test]
    fn a_list_without_a_login_program_that_works_promises_no_retry() {
        let text = screen(80, 24, &failed(ApiFailure::LoginNeeded, "")).join("\n");
        assert!(text.contains("This list is read once you are logged in again."));
        assert!(text.contains("The login program gave no login"));
        assert!(!text.contains("Retrying"), "{text}");
    }

    #[test]
    fn a_refused_login_of_a_login_program_promises_no_retry() {
        for (width, height) in [(80, 24), (120, 36)] {
            let text = screen(width, height, &failed(ApiFailure::LoginRefused, "")).join("\n");
            assert!(text.contains("Your login has expired"));
            assert!(text.contains("This list is read once you are logged in again."));
            assert!(!text.contains("Retrying"), "{text}");
        }
    }

    #[test]
    fn login_expired_names_the_server_and_the_retry_pace() {
        let lines = screen(80, 24, &failed(ApiFailure::LoginExpired, ""));
        assert!(contains(&lines, "Your login has expired"));
        assert!(contains(
            &lines,
            "https://127.0.0.1:34263 did not accept the"
        ));
        assert!(contains(
            &lines,
            &format!("Retrying every {RETRY_SECONDS} s")
        ));
    }

    #[test]
    fn not_installed_names_the_group_and_how_to_check() {
        let lines = screen(80, 24, &failed(ApiFailure::NotFound, ""));
        assert!(contains(
            &lines,
            "Deployments is not served by this cluster"
        ));
        assert!(contains(&lines, "API group apps"));
        assert!(contains(&lines, "kubectl api-resources --api-group=apps"));
        assert!(contains(&lines, "r checks again."));
    }

    #[test]
    fn failed_quotes_the_error_and_retries() {
        let lines = screen(80, 24, &failed(ApiFailure::Unreachable, "connection reset"));
        assert!(contains(&lines, "Deployments could not be read"));
        assert!(contains(&lines, "connection reset"));
        assert!(contains(
            &lines,
            &format!("Retrying every {RETRY_SECONDS} s")
        ));
    }

    #[test]
    fn a_failure_shows_no_rows_and_a_new_request_brings_the_table_back() {
        let mut a = loaded(vec![row("lab", "web", &["1/1", "1", "1"])]);
        a.resources.error = Some(Failure {
            kind: ApiFailure::Other("boom".into()),
            text: "boom".into(),
        });
        assert!(!contains(&screen(80, 24, &a), "web"));
        a.resources.error = None;
        assert!(contains(&screen(80, 24, &a), "web"));
    }

    #[test]
    fn a_core_kind_is_named_core_not_an_empty_group() {
        assert_eq!(group_label(""), "core");
        assert_eq!(group_label("apps"), "apps");
    }

    const TAIL: [&str; 2] = ["? help", "q quit"];

    fn keys(app: &App) -> String {
        hints(app).join(" | ")
    }

    #[test]
    fn service_accounts_are_a_list_only_so_no_detail_key_is_named() {
        let mut a = loaded(vec![row("lab", "limited", &[])]);
        a.resources.kind = KindId::ServiceAccount;
        a.tab = crate::app::Tab::Resources;
        a.pods_listed = true;
        assert_eq!(
            keys(&a),
            "←/→ kind | ⇧←/→ group | j/k move | / filter | n namespace | P pods | ? help | q quit"
        );
        assert_eq!(command(&a), "kubectl get serviceaccounts -A");
        let lines = screen(120, 24, &a);
        assert!(contains(
            &lines,
            "ServiceAccounts · sa · all namespaces · 1"
        ));
    }

    #[test]
    fn a_role_keeps_when_it_was_made_and_a_binding_its_age_at_80_columns() {
        let name = "system::extension-apiserver-authentication-reader";
        let made = "2026-12-20T09:37:49Z";
        let mut a = loaded(vec![row("kube-system", name, &[made])]);
        a.resources.kind = KindId::Role;
        let narrow = screen(80, 24, &a);
        assert!(contains(&narrow, "CREATED AT") && contains(&narrow, made));
        assert_eq!(command(&a), "kubectl get roles -A");
        assert!(!keys(&a).contains("describe") && !keys(&a).contains("YAML"));
        let role = format!("Role/{name}");
        let mut a = loaded(vec![row("kube-system", name, &[&role])]);
        a.resources.kind = KindId::RoleBinding;
        assert!(contains(&screen(140, 24, &a), &role));
        let narrow = screen(80, 24, &a);
        assert!(contains(&narrow, "AGE") && contains(&narrow, "→ ROLE"));
        assert_eq!(command(&a), "kubectl get rolebindings -A");
        assert!(!keys(&a).contains("describe") && !keys(&a).contains("YAML"));
    }

    #[test]
    fn a_cluster_role_and_its_binding_are_cluster_wide_and_keep_their_time_at_80_columns() {
        let name = "system:controller:".to_owned() + &"n".repeat(70);
        let made = "2026-12-20T09:37:49Z";
        for (kind, cell, title, noun, kept) in [
            (
                KindId::ClusterRole,
                made,
                "ClusterRoles",
                "clusterroles",
                made,
            ),
            (
                KindId::ClusterRoleBinding,
                "ClusterRole/limited",
                "ClusterRoleBindings",
                "clusterrolebindings",
                "→ ROLE",
            ),
        ] {
            let mut a = loaded(vec![TableRow {
                namespace: None,
                ..row("", &name, &[cell])
            }]);
            a.resources.kind = kind;
            let narrow = screen(80, 24, &a);
            assert!(contains(&narrow, kept), "{narrow:?}");
            assert!(contains(&narrow, columns(kind).last().unwrap()));
            assert!(contains(&narrow, &format!("{title} · cluster-wide · 1")));
            assert_eq!(command(&a), format!("kubectl get {noun}"));
            assert_eq!(
                keys(&a),
                "←/→ kind | ⇧←/→ group | j/k move | / filter | ? help | q quit"
            );
        }
    }

    #[test]
    fn a_table_with_rows_names_the_keys_of_the_kinds_the_groups_and_the_row() {
        let a = loaded(vec![row("lab", "web", &["1/1"])]);
        assert_eq!(
            keys(&a),
            "←/→ kind | ⇧←/→ group | j/k move | d describe | y YAML | / filter | n namespace | ? help | q quit"
        );
        assert!(hints(&a).ends_with(&TAIL));
        let mut empty = loaded(vec![]);
        empty.resources.kind = KindId::IngressClass;
        assert_eq!(
            keys(&empty),
            "←/→ kind | ⇧←/→ group | / filter | ? help | q quit"
        );
    }

    #[test]
    fn describe_and_yaml_are_named_only_while_a_row_can_be_opened() {
        let named = |a: &App| keys(a).contains("d describe") || keys(a).contains("y YAML");
        let loading = app();
        assert!(!named(&loading));
        let empty = loaded(vec![]);
        assert!(!named(&empty));
        let mut filtered = loaded(vec![row("lab", "web", &["1/1"])]);
        assert!(named(&filtered));
        filtered.resources.row_filter = "zzz".into();
        assert!(!named(&filtered));
        filtered.resources.row_filter.clear();
        assert!(named(&filtered));
    }

    #[test]
    fn each_failure_names_how_to_ask_again_and_how_to_leave_the_kind() {
        let table = |kind| keys(&failed(kind, "x"));
        assert_eq!(
            table(ApiFailure::Denied),
            "←/→ kind | ⇧←/→ group | n namespace | r try again | ? help | q quit"
        );
        assert_eq!(
            table(ApiFailure::LoginExpired),
            "r try again | ? help | q quit"
        );
        assert_eq!(
            table(ApiFailure::NotFound),
            "←/→ kind | ⇧←/→ group | r check again | ? help | q quit"
        );
        assert_eq!(
            table(ApiFailure::Unreachable),
            "←/→ kind | ⇧←/→ group | n namespace | r try again | ? help | q quit"
        );
        let mut cluster_wide = failed(ApiFailure::Unreachable, "x");
        cluster_wide.resources.kind = KindId::StorageClass;
        assert_eq!(
            keys(&cluster_wide),
            "←/→ kind | ⇧←/→ group | r try again | ? help | q quit"
        );
    }

    #[test]
    fn the_dollar_line_follows_scope_and_state() {
        let mut a = loaded(vec![]);
        assert_eq!(command(&a), "kubectl get deployments -A");
        a.scope = Some("shop".into());
        assert_eq!(command(&a), "kubectl get deployments -n shop");
        let mut denied = failed(ApiFailure::Denied, "x");
        assert_eq!(command(&denied), "kubectl auth can-i list deployments -A");
        denied.scope = Some("shop".into());
        assert_eq!(
            command(&denied),
            "kubectl auth can-i list deployments -n shop"
        );
        assert_eq!(
            command(&failed(ApiFailure::LoginExpired, "")),
            "kubectl get nodes"
        );
        assert_eq!(
            command(&failed(ApiFailure::NotFound, "")),
            "kubectl get deployments -A"
        );
    }

    #[test]
    fn a_cluster_wide_kind_takes_no_scope_flag() {
        let nodes_like = KindEntry {
            namespaced: false,
            ..*entry(KindId::Deployment)
        };
        assert_eq!(scope_args(&nodes_like, Some("shop")), "");
        assert_eq!(scope_args(&nodes_like, None), "");
    }

    #[test]
    fn the_dollar_line_names_the_picker_and_the_row_filter() {
        let mut a = loaded(vec![]);
        a.resources.row_filter = "web".into();
        assert_eq!(command(&a), "kubectl get deployments -A | grep -i web");
        a.picker = Some(crate::app::Picker { at: 0, name: None });
        assert_eq!(command(&a), "kubectl get namespaces");
    }

    #[test]
    fn the_dollar_line_greps_for_the_filter_as_typed() {
        for (filter, grep) in [
            ("web", "grep -i web"),
            ("a b", "grep -i 'a b'"),
            ("-v", "grep -i -- -v"),
            ("a.b", "grep -iF a.b"),
            ("a; b", "grep -i 'a; b'"),
        ] {
            let mut a = loaded(vec![]);
            a.resources.row_filter = filter.into();
            assert_eq!(command(&a), format!("kubectl get deployments -A | {grep}"));
        }
    }

    #[test]
    fn a_label_filter_is_an_l_flag_in_the_dollar_line() {
        for (kind, filter, want) in [
            (KindId::Deployment, "app=web", "deployments -A -l app=web"),
            (KindId::Deployment, "a!=b", "deployments -A -l 'a!=b'"),
            (KindId::StorageClass, "a=b", "storageclasses -l a=b"),
            (
                KindId::Event,
                "app=web",
                "events -A -l app=web --sort-by=.lastTimestamp",
            ),
            (
                KindId::Event,
                "web",
                "events -A --sort-by=.lastTimestamp | grep -i web",
            ),
            (
                KindId::Event,
                "=web",
                "events -A --sort-by=.lastTimestamp | grep -i '=web'",
            ),
        ] {
            let mut a = loaded(vec![]);
            a.resources.kind = kind;
            a.resources.row_filter = filter.into();
            assert_eq!(command(&a), format!("kubectl get {want}"));
        }
    }

    #[test]
    fn a_label_filter_without_a_row_says_what_it_looked_for() {
        let whole = "A label needs its whole value: app=web.";
        for (filter, main, hint) in [
            ("app=we", "No row has the label app=we.", true),
            ("app=we,a!=b", "No row matches app=we,a!=b.", true),
            ("=web", "Write a label as key=value.", false),
        ] {
            let mut a = loaded(vec![row("lab", "web", &["1/1"])]);
            a.resources.row_filter = filter.into();
            for (w, h) in [(80, 24), (120, 36)] {
                let lines = screen(w, h, &a);
                assert!(contains(&lines, main), "{lines:#?}");
                assert_eq!(contains(&lines, whole), hint, "{lines:#?}");
                assert!(contains(&lines, "esc  clear the filter"), "{lines:#?}");
            }
        }
        let mut a = loaded(vec![row("lab", "web", &["1/1"])]);
        a.resources.row_filter = "zzz".into();
        let lines = screen(80, 24, &a);
        assert!(contains(&lines, "No name contains \"zzz\"."), "{lines:#?}");
    }

    #[test]
    fn esc_is_offered_as_clearing_while_a_filter_is_set() {
        let mut a = loaded(vec![]);
        a.resources.row_filter = "web".into();
        assert!(keys(&a).contains("n namespace | esc clear filter | ? help"));
        a.resources.row_filter.clear();
        assert!(!keys(&a).contains("esc"));
    }

    fn at(s: i64) -> Timestamp {
        Timestamp::from_second(s).unwrap()
    }

    #[test]
    fn live_cells_are_ages_drawn_from_the_timestamp_not_the_stored_cell() {
        let mut job = row("lab", "broken-job", &["Failed", "0/1", ""]);
        job.created = Some(at(0));
        job.ages = vec![("DURATION", at(0))];
        let heads = columns(crate::k8s::KindId::Job);
        assert_eq!(
            full_cells(heads, &job, at(173)),
            ["lab", "broken-job", "Failed", "0/1", "2m53s", "2m53s"]
        );
        assert_eq!(full_cells(heads, &job, at(7200))[4], "120m");
    }

    #[test]
    fn ready_and_status_take_the_colour_of_the_mark_and_other_cells_keep_their_rule() {
        let t = theme(Flavour::Mocha, true);
        for (mark, want) in [
            (Mark::Ok, t.ok),
            (Mark::Warn, t.warn),
            (Mark::Error, t.error),
            (Mark::None, t.muted),
        ] {
            assert_eq!(cell_style(&t, "READY", "1/2", mark), want);
            assert_eq!(cell_style(&t, "STATUS", "Failed", mark), want);
            assert_eq!(cell_style(&t, "ACCEPTED", "True", mark), want);
            assert_eq!(cell_style(&t, "PROGRAMMED", "False", mark), want);
            assert_eq!(cell_style(&t, "SUSPEND", "True", mark), t.warn);
            assert_eq!(cell_style(&t, "SUSPEND", "False", mark), t.text);
            assert_eq!(
                cell_style(&t, "TARGETS", "cpu: <unknown>/50%", mark),
                t.warn
            );
            assert_eq!(cell_style(&t, "TARGETS", "<nil>/2k", mark), t.warn);
            assert_eq!(cell_style(&t, "TARGETS", "cpu: 20%/50%", mark), t.text);
            assert_eq!(cell_style(&t, "TYPE", "Warning", mark), t.warn);
            assert_eq!(cell_style(&t, "TYPE", "Normal", mark), t.text);
            assert_eq!(cell_style(&t, "NAME", "Failed", mark), t.text);
        }
    }

    #[test]
    fn a_default_storage_class_is_marked_and_the_key_line_offers_yaml_only() {
        let class = TableRow {
            namespace: None,
            suffix: " (default)",
            ..row(
                "",
                "standard",
                &["rancher.io/local-path", "Delete", "Immediate", "false"],
            )
        };
        let mut a = loaded(vec![class]);
        a.scope = Some("shop".into());
        a.resources.kind = KindId::StorageClass;
        let lines = screen(120, 24, &a);
        assert!(contains(&lines, "StorageClasses · sc · cluster-wide · 1"));
        assert!(contains(
            &lines,
            "▶· standard (default) rancher.io/local-path"
        ));
        assert_eq!(command(&a), "kubectl get storageclasses");
        assert_eq!(
            keys(&a),
            "←/→ kind | ⇧←/→ group | j/k move | y YAML | / filter | ? help | q quit"
        );
    }
}
