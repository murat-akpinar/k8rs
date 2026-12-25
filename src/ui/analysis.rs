use std::iter;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::widgets::{Cell, Row, TableState};

use super::problems::draw_notes;
use super::resources::{
    MARK_WIDTH, SPACING, TITLE_FRAME, draw_state_block, draw_summary, mark_style, mark_symbol,
    natural_widths, summary_split,
};
use super::{
    MARKER_WIDTH, WIDE, draw_message, draw_scrollbar, fit_text, inset, selectable_table, tab_row,
    titled_block, view_block,
};
use crate::app::{App, DrainState, drain_state, open_rows, unchecked};
use crate::drain::{DrainRow, NAMES_SHOWN, NodeDrain, Unchecked};
use crate::k8s::{Failure, KindLoaded, Mark, PDBS, TableRow, bounded};
use crate::theme::Theme;

const DRAIN: &str = "Drain safety";
const NODE_HEADS: [&str; 6] = ["NODE", "PODS", "BLOCKED", "CAN MOVE", "FINISHED", "STAY"];
const POD_HEADS: [&str; 4] = ["NAMESPACE", "NAME", "DRAIN", "WHY"];
const NAMESPACE_MAX: usize = 24;
// A long pod name gives way until WHY has this much.
const WHY_MIN: usize = 22;
const NOT_KNOWN: &str = "–";

fn can_i(resource: &str) -> String {
    let scope = if resource == "pods" {
        " --all-namespaces"
    } else {
        ""
    };
    format!("kubectl auth can-i list {resource}{scope}")
}

fn pod_command(row: &DrainRow) -> String {
    let (kind, name) = match row.budgets.as_slice() {
        [] => ("pod", row.name.clone()),
        budgets => ("pdb", budgets[..budgets.len().min(NAMES_SHOWN)].join(" ")),
    };
    format!("kubectl describe {kind} {name} -n {}", row.namespace)
}

pub(super) fn command(app: &App) -> String {
    if let DrainState::Denied { resource, .. } = drain_state(app) {
        return can_i(resource);
    }
    let pod = open_rows(app).and_then(|(_, rows)| rows.get(app.selected).map(pod_command));
    let node = |n: &NodeDrain| {
        let name = bounded(&n.name);
        format!("kubectl drain {name} --ignore-daemonsets --dry-run=client")
    };
    pod.or_else(|| app.drain.nodes.get(app.selected).map(node))
        .unwrap_or_else(|| "kubectl get nodes,pdb,pods -A".into())
}

pub(super) fn hints(app: &App) -> &'static [&'static str] {
    if app.drain.open.is_some() {
        return &[
            "j/k move",
            "g/G first / last",
            "esc back",
            "? help",
            "q quit",
        ];
    }
    let failed = matches!(drain_state(app), DrainState::Ready) && unchecked(app).budgets();
    match (app.drain.nodes.is_empty(), failed) {
        (false, false) => &["j/k move", "⏎ pods", "? help", "q quit"],
        (false, true) => &["j/k move", "⏎ pods", "r try again", "? help", "q quit"],
        (true, false) => &["1-6 tabs", "? help", "q quit"],
        (true, true) => &["r try again", "1-6 tabs", "? help", "q quit"],
    }
}

fn notes(app: &App) -> Vec<String> {
    let unread = |reason: &str| format!("could not be read ({reason})");
    let budgets = match app.reports.pdbs.state(PDBS) {
        None | Some(KindLoaded::Ready(_)) => None,
        Some(KindLoaded::Denied { verb, .. }) => Some(format!("are denied (403: {verb} + watch)")),
        Some(KindLoaded::NotInstalled) => Some(unread("404 Not Found")),
        Some(KindLoaded::LoginExpired) => Some(unread("login expired")),
        Some(KindLoaded::Failed(reason)) => Some(unread(&reason)),
    };
    let budgets = budgets.map(|what| format!("PDBs {what}, so budgets are not checked."));
    let stale = |what: &str, error: &Option<Failure>| {
        let why = unread(&error.as_ref()?.text);
        Some(format!("{what} {why}, so this may be out of date."))
    };
    let stale = [
        stale("Nodes", &app.nodes_error),
        stale("Pods", &app.pods_error),
    ];
    budgets
        .into_iter()
        .chain(stale.into_iter().flatten())
        .collect()
}

struct Grid<'a> {
    heads: &'a [&'static str],
    widths: Vec<usize>,
    rows: Vec<(Mark, Vec<String>)>,
}

fn draw_grid(frame: &mut Frame, area: Rect, inner: Rect, grid: &Grid, app: &App) {
    let t = &app.theme;
    let header = iter::once("").chain(grid.heads.iter().copied());
    let header = Row::new(header).style(t.muted);
    let rows = grid.rows.iter().map(|(mark, cells)| {
        let marked = mark_style(t, *mark);
        let symbol = Cell::from(mark_symbol(*mark)).style(marked);
        let cells = cells.iter().zip(&grid.widths).zip(grid.heads);
        let cells = cells.map(|((text, &width), &head)| {
            Cell::from(fit_text(text, width)).style(if head == "DRAIN" { marked } else { t.text })
        });
        Row::new(iter::once(symbol).chain(cells).collect::<Vec<_>>())
    });
    let mut widths = vec![MARK_WIDTH - SPACING];
    widths.extend(&grid.widths);
    let table = selectable_table(rows, Some(header), &widths, SPACING, t);
    let mut state = TableState::default().with_selected(Some(app.selected));
    frame.render_stateful_widget(table, inner, &mut state);
    if grid.rows.len() > usize::from(inner.height.saturating_sub(1)) {
        draw_scrollbar(frame, area, app.selected, grid.rows.len(), t);
    }
}

// What the first column may take when the others keep `rest`.
fn left_of(room: usize, rest: &[usize]) -> usize {
    room.saturating_sub(rest.iter().sum::<usize>() + SPACING * rest.len())
}

fn node_grid(nodes: &[NodeDrain], unchecked: Unchecked, room: usize) -> Grid<'static> {
    let cells = |n: &NodeDrain| {
        let can_move = if unchecked.budgets() {
            NOT_KNOWN.into()
        } else {
            n.can_move().to_string()
        };
        let cells = vec![
            bounded(&n.name),
            n.pods().to_string(),
            n.blocked.to_string(),
            can_move,
            n.finished().to_string(),
            n.stay().to_string(),
        ];
        (n.mark(unchecked), cells)
    };
    let rows: Vec<_> = nodes.iter().map(cells).collect();
    let mut widths = natural_widths(&NODE_HEADS, rows.iter().map(|(_, cells)| cells));
    widths[0] = widths[0].min(left_of(room, &widths[1..]));
    Grid {
        heads: &NODE_HEADS,
        widths,
        rows,
    }
}

fn pod_grid(pods: Vec<DrainRow>, room: usize) -> Grid<'static> {
    let cells = |p: DrainRow| (p.mark, vec![p.namespace, p.name, p.drain.to_owned(), p.why]);
    let rows: Vec<_> = pods.into_iter().map(cells).collect();
    let natural = natural_widths(&POD_HEADS, rows.iter().map(|(_, cells)| cells));
    let (namespace, drain) = (natural[0].min(NAMESPACE_MAX), natural[2]);
    let name = natural[1].min(left_of(room, &[namespace, drain, WHY_MIN]));
    let why = left_of(room, &[namespace, name, drain]);
    Grid {
        heads: &POD_HEADS,
        widths: vec![namespace, name, drain, why],
        rows,
    }
}

fn table_room(inner: Rect) -> usize {
    usize::from(inner.width).saturating_sub(MARKER_WIDTH + MARK_WIDTH)
}

fn draw_nodes(frame: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let (nodes, unchecked) = (&app.drain.nodes, unchecked(app));
    let selected = nodes.get(app.selected);
    let (table, summary) = match selected {
        Some(_) => {
            let [table, summary] = summary_split(area);
            (table, Some(summary))
        }
        None => (area, None),
    };
    let noun = if nodes.len() == 1 { "node" } else { "nodes" };
    let block = titled_block(format!("{DRAIN} · {} {noun}", nodes.len()), t);
    let inner = block.inner(table);
    frame.render_widget(block, table);
    let inner = draw_notes(frame, inner, &notes(app), 0, t);
    let (Some(node), Some(summary)) = (selected, summary) else {
        return draw_message(
            frame,
            inner,
            &[("This cluster has no nodes.".into(), true)],
            t,
        );
    };
    let grid = node_grid(nodes, unchecked, table_room(inner));
    draw_grid(frame, table, inner, &grid, app);
    let row = TableRow {
        name: bounded(&node.name),
        mark: node.mark(unchecked),
        summary: node.summary(unchecked),
        ..TableRow::default()
    };
    draw_summary(frame, summary, &row, app);
}

fn pods_title(node: &NodeDrain, unchecked: Unchecked, wide: bool) -> String {
    let title = format!(
        "{DRAIN} · {} · {} blocked",
        bounded(&node.name),
        node.blocked
    );
    if !wide {
        return title;
    }
    let left = node.not_blocked();
    let what = if unchecked.budgets() {
        "not known"
    } else if node.nowhere_to_go {
        "wait"
    } else {
        "can move"
    };
    format!(
        "{title} · {left} {what} · {} finished · {} stay",
        node.finished(),
        node.stay()
    )
}

fn draw_pods(frame: &mut Frame, area: Rect, app: &App, node: &NodeDrain, pods: Vec<DrainRow>) {
    let t = &app.theme;
    let title = pods_title(node, unchecked(app), area.width >= WIDE);
    let room = usize::from(area.width).saturating_sub(TITLE_FRAME);
    let block = view_block(fit_text(&title, room), " esc back ", t);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let inner = draw_notes(frame, inner, &notes(app), 0, t);
    if pods.is_empty() {
        let text = "No pod runs on this node.".into();
        return draw_message(frame, inner, &[(text, true)], t);
    }
    let grid = pod_grid(pods, table_room(inner));
    draw_grid(frame, area, inner, &grid, app);
}

fn draw_denied(frame: &mut Frame, area: Rect, app: &App, resource: &str, reason: &str) {
    let scope = if resource == "pods" {
        "all namespaces"
    } else {
        "the whole cluster"
    };
    let block = titled_block(
        format!("You may not list {resource} in {scope}"),
        &app.theme,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let room = table_room(inner);
    let lines = [
        "Kubernetes answered 403 Forbidden:".into(),
        fit_text(reason, room),
        String::new(),
        format!("Missing permission: list + watch on {resource} (core), {scope}."),
        "A node is judged by all of its pods, so this report needs all nodes and pods.".into(),
        String::new(),
        "Check it yourself:".into(),
        format!("  {}", can_i(resource)),
    ];
    draw_state_block(frame, inner, &lines, app);
}

fn draw_note(frame: &mut Frame, area: Rect, main: String, more: String, t: &Theme) {
    let block = titled_block(DRAIN, t);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines = [(main, true), (String::new(), false), (more, false)];
    draw_message(frame, inner, &lines, t);
}

pub(super) fn draw_analysis(frame: &mut Frame, body: Rect, app: &App) {
    let t = &app.theme;
    let [reports, area] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(body);
    let names = vec![format!("‹{DRAIN}›")];
    frame.render_widget(tab_row(names, Some(0), t.accent, t), inset(reports));
    match drain_state(app) {
        DrainState::Loading => {
            let more = "No node is called safe until this finishes.".into();
            draw_note(
                frame,
                area,
                "Reading nodes, pods and budgets…".into(),
                more,
                t,
            );
        }
        DrainState::Unread { resource, reason } => {
            let main = format!("The {resource} could not be read.");
            draw_note(frame, area, main, reason.to_owned(), t);
        }
        DrainState::Denied { resource, reason } => {
            draw_denied(frame, area, app, resource, reason);
        }
        DrainState::Ready => match open_rows(app) {
            Some((node, pods)) => draw_pods(frame, area, app, node, pods),
            None => draw_nodes(frame, area, app),
        },
    }
}
