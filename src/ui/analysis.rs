use std::iter;

use k8s_openapi::jiff::Timestamp;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::widgets::{Cell, Row, TableState};

use super::failure::command_rows;
use super::problems::draw_notes;
use super::resources::{
    MARK_WIDTH, SPACING, TITLE_FRAME, draw_note_row, draw_state_block, draw_summary,
    hidden_note_for, mark_style, mark_symbol, natural_widths, state_room, summary_split,
};
use super::{
    MARKER_WIDTH, WIDE, draw_message, draw_scrollbar, fit_text, inset, selectable_table, tab_row,
    titled_block, view_block,
};
use crate::app::{
    App, REPORTS, Report, ReportState, aim, api_version, certificates_unread, judged_ingresses,
    no_cert_manager, open_rows, out_of_date, report_state, unchecked, waste_unread,
};
use crate::capacity::CapacityRow;
use crate::cert_report::CertRow;
use crate::drain::{DrainRow, NAMES_SHOWN, NodeDrain, Unchecked};
use crate::k8s::{
    CERTIFICATES, CSRS, Failure, INGRESSES, KindLoaded, Mark, PDBS, PVCS, SERVICES, ShellCommand,
    TableRow, bounded, named_command, pod_scope,
};
use crate::versions::{VersionRow, or_unknown};
use crate::waste::WasteRow;

const DRAIN: &str = "Drain safety";
const NODE_HEADS: [&str; 6] = ["NODE", "PODS", "BLOCKED", "CAN MOVE", "FINISHED", "STAY"];
const CAPACITY_HEADS: [&str; 8] = [
    "NODE",
    "CPU",
    "CPU%",
    "MEMORY",
    "MEM%",
    "PODS",
    "CPU LIMITS",
    "MEMORY LIMITS",
];
// NODE to PODS: a long node name gives way to these, down to `NODE_MIN`.
const CAPACITY_KEPT: usize = 6;
const NODE_MIN: usize = 12;
const REQUESTED: &str = "   Requested is what pods reserve, not what they use.";
const POD_HEADS: [&str; 4] = ["NAMESPACE", "NAME", "DRAIN", "WHY"];
const WASTE_HEADS: [&str; 4] = ["KIND", "NAMESPACE", "NAME", "WHY"];
const VERSION_HEADS: [&str; 4] = ["NODE", "KUBELET", "COMPARED", "SUPPORTED"];
const VERSIONS_COMMAND: &str = "kubectl version && kubectl get nodes";
const CERT_HEADS: [&str; 5] = ["SOURCE", "NAME", "STATE", "EXPIRES", "AGE"];
const NO_CERT_MANAGER: &str = "cert-manager is not installed";
const KUBEADM_WIDE: [&str; 2] = [
    "   Control-plane certificates (kubeadm) are files on the control-plane node, not reachable over the API.",
    "   Check them with kubeadm certs check-expiration and renew them with kubeadm certs renew all, on that node.",
];
const KUBEADM_NARROW: [&str; 4] = [
    "   Control-plane certificates (kubeadm) are files on the control-plane node,",
    "   not reachable over the API. Check them with",
    "   kubeadm certs check-expiration and renew them with",
    "   kubeadm certs renew all, on that node.",
];
const NAMESPACE_MAX: usize = 24;
// A long pod name gives way until WHY has this much.
const WHY_MIN: usize = 22;
// A longer kubelet version is cut, so the node name keeps its room.
const KUBELET_MAX: usize = 32;
const NOT_KNOWN: &str = "–";

fn name(report: Report) -> &'static str {
    match report {
        Report::Drain => DRAIN,
        Report::Capacity => "Capacity",
        Report::Waste => "Waste",
        Report::Versions => "Versions",
        Report::Certificates => "Certificates",
    }
}

// The namespace a report is limited to: only Waste can judge a part of the cluster.
fn limit(app: &App) -> Option<String> {
    let fallback = app.fallback.as_ref();
    let fallback = fallback.filter(|_| app.report == Report::Waste);
    fallback.map(|f| bounded(&f.namespace))
}

fn waste_lists(app: &App) -> ShellCommand {
    let lists = ShellCommand::from("kubectl get services,pvc,ingress,pods");
    match limit(app) {
        None => lists.then(" -A"),
        ns => lists.namespace(ns.as_deref()),
    }
}

fn can_i(app: &App, resource: &str) -> ShellCommand {
    let list = ShellCommand::from("kubectl auth can-i list").word(resource);
    match limit(app) {
        None if resource == "pods" => list.then(" --all-namespaces"),
        ns => list.namespace(ns.as_deref()),
    }
}

fn pod_command(row: &DrainRow) -> ShellCommand {
    let scope = ShellCommand::default().namespace(Some(&row.namespace));
    match row.budgets.as_slice() {
        [] => named_command("kubectl describe pod", &[&row.name], scope),
        _ if row.budgets_changed => ShellCommand::from("kubectl get pdb").join(&scope),
        budgets => {
            let shown = &budgets[..budgets.len().min(NAMES_SHOWN)];
            named_command("kubectl describe pdb", shown, scope)
        }
    }
}

pub(super) fn command(app: &App) -> ShellCommand {
    if let ReportState::Denied { resource, .. } = report_state(app, app.report) {
        return can_i(app, resource);
    }
    if app.report == Report::Capacity {
        let node = app.capacity.get(app.selected);
        return node.map_or_else(
            || "kubectl get nodes,pods -A".into(),
            |n| {
                let name = bounded(&n.node);
                named_command("kubectl describe node", &[name], ShellCommand::default())
            },
        );
    }
    if app.report == Report::Waste {
        let row = app.waste.get(app.selected);
        return row.map_or_else(|| waste_lists(app), |r| r.command.clone());
    }
    if app.report == Report::Versions {
        return VERSIONS_COMMAND.into();
    }
    if app.report == Report::Certificates {
        let row = app.certificates.get(app.selected);
        return row.map_or_else(|| "kubectl get csr".into(), CertRow::command);
    }
    let pod = open_rows(app).and_then(|(_, rows)| rows.get(app.selected).map(pod_command));
    let node = |n: &NodeDrain| {
        let flags = " --ignore-daemonsets --dry-run=client".into();
        named_command("kubectl drain", &[bounded(&n.name)], flags)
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
    let ready = matches!(report_state(app, app.report), ReportState::Ready);
    let (empty, failed) = match app.report {
        Report::Drain => (app.drain.nodes.is_empty(), unchecked(app).budgets()),
        Report::Capacity => (app.capacity.is_empty(), false),
        Report::Waste => (app.waste.is_empty(), waste_unread(app)),
        Report::Versions => (app.versions.is_empty(), false),
        Report::Certificates => (app.certificates.is_empty(), certificates_unread(app)),
    };
    match (empty, ready && failed) {
        (false, false) if app.report != Report::Drain => {
            &["←/→ report", "j/k move", "? help", "q quit"]
        }
        (false, true) if app.report != Report::Drain => {
            &["←/→ report", "j/k move", "r try again", "? help", "q quit"]
        }
        (false, false) => &["←/→ report", "j/k move", "⏎ pods", "? help", "q quit"],
        (false, true) => &[
            "←/→ report",
            "j/k move",
            "⏎ pods",
            "r try again",
            "? help",
            "q quit",
        ],
        (true, false) => &["←/→ report", "1-6 tabs", "? help", "q quit"],
        (true, true) => &["←/→ report", "r try again", "1-6 tabs", "? help", "q quit"],
    }
}

fn unread(reason: &str) -> String {
    format!("could not be read ({reason})")
}

// Why a list has no rows; `None` when it has them or is still awaited.
fn trouble<T>(state: Option<KindLoaded<&[T]>>) -> Option<String> {
    match state? {
        KindLoaded::Ready(_) => None,
        KindLoaded::Denied { verb, .. } => Some(format!("are denied (403: {verb} + watch)")),
        KindLoaded::NotInstalled => Some(unread("404 Not Found")),
        KindLoaded::LoginExpired => Some(unread("login expired")),
        KindLoaded::Failed(reason) => Some(unread(&reason)),
    }
}

fn list_notes(app: &App) -> Vec<String> {
    let r = &app.reports;
    let notes = match app.report {
        Report::Drain => vec![
            trouble(r.pdbs.state(PDBS))
                .map(|what| format!("PDBs {what}, so budgets are not checked.")),
        ],
        Report::Capacity | Report::Versions => vec![],
        Report::Waste => vec![
            trouble(r.services.state(SERVICES))
                .map(|what| format!("Services {what}, so Services and Ingresses are not checked.")),
            trouble(r.pvcs.state(PVCS))
                .map(|what| format!("Claims {what}, so they are not checked.")),
            trouble(r.ingresses.state(INGRESSES))
                .map(|what| format!("Ingresses {what}, so they are not checked.")),
        ],
        Report::Certificates => vec![
            trouble(r.certificates.state(CERTIFICATES))
                .filter(|_| !no_cert_manager(app))
                .map(|what| format!("cert-manager Certificates {what}.")),
            trouble(r.csrs.state(CSRS))
                .map(|what| format!("CSRs {what}, so requests are not shown.")),
        ],
    };
    notes.into_iter().flatten().collect()
}

fn notes(app: &App) -> Vec<String> {
    let stale = |what: &str, error: &Option<Failure>| {
        let why = unread(&error.as_ref()?.text);
        Some(format!("{what} {why}, so this may be out of date."))
    };
    let stale = [
        stale("Nodes", &app.nodes_error)
            .filter(|_| !matches!(app.report, Report::Waste | Report::Certificates)),
        stale("Pods", &app.pods_error)
            .filter(|_| !matches!(app.report, Report::Versions | Report::Certificates)),
    ];
    let lists = list_notes(app).into_iter();
    lists.chain(stale.into_iter().flatten()).collect()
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

fn waste_grid(rows: &[WasteRow], room: usize) -> Grid<'static> {
    let rows: Vec<_> = rows.iter().map(|r| (r.kind.mark(), r.cells())).collect();
    let natural = natural_widths(&WASTE_HEADS, rows.iter().map(|(_, cells)| cells));
    let (kind, namespace) = (natural[0], natural[1].min(NAMESPACE_MAX));
    let name = natural[2].min(left_of(room, &[kind, namespace, WHY_MIN]));
    let why = left_of(room, &[kind, namespace, name]);
    Grid {
        heads: &WASTE_HEADS,
        widths: vec![kind, namespace, name, why],
        rows,
    }
}

fn version_grid(nodes: &[VersionRow], apiserver: &str, stale: bool, room: usize) -> Grid<'static> {
    let cells = |n: &VersionRow| {
        let cells = iter::once(bounded(&n.node)).chain(n.cells(apiserver, stale));
        (n.mark(stale), cells.collect())
    };
    let rows: Vec<(Mark, Vec<String>)> = nodes.iter().map(cells).collect();
    let mut widths = natural_widths(&VERSION_HEADS, rows.iter().map(|(_, cells)| cells));
    widths[1] = widths[1].min(KUBELET_MAX);
    widths[0] = widths[0].min(left_of(room, &widths[1..]));
    Grid {
        heads: &VERSION_HEADS,
        widths,
        rows,
    }
}

fn certificate_grid(rows: &[CertRow], now: Timestamp, room: usize) -> Grid<'static> {
    let rows: Vec<_> = rows.iter().map(|r| (r.mark(now), r.cells(now))).collect();
    let mut widths = natural_widths(&CERT_HEADS, rows.iter().map(|(_, cells)| cells));
    widths[1] = widths[1].min(left_of(room, &[widths[0], widths[2], widths[3], widths[4]]));
    Grid {
        heads: &CERT_HEADS,
        widths,
        rows,
    }
}

fn table_room(inner: Rect) -> usize {
    usize::from(inner.width).saturating_sub(MARKER_WIDTH + MARK_WIDTH)
}

// The columns that fit, dropped from the right, and the note that names the others.
fn capacity_grid(nodes: &[CapacityRow], stale: bool, room: usize) -> (Grid<'static>, String) {
    let cells = |n: &CapacityRow| {
        let cells = iter::once(bounded(&n.node)).chain(n.cells()).collect();
        (n.mark(stale), cells)
    };
    let rows: Vec<_> = nodes.iter().map(cells).collect();
    let mut widths = natural_widths(&CAPACITY_HEADS, rows.iter().map(|(_, cells)| cells));
    let fits = |n: &usize| {
        let name = if *n > CAPACITY_KEPT {
            widths[0]
        } else {
            widths[0].min(NODE_MIN)
        };
        left_of(room, &widths[1..*n]) >= name
    };
    let shown = (1..=widths.len()).rev().find(fits).unwrap_or(1);
    let note = if shown < widths.len() {
        let kept: Vec<usize> = (0..shown).collect();
        hidden_note_for(&CAPACITY_HEADS, &kept, &widths)
    } else {
        String::new()
    };
    widths.truncate(shown);
    widths[0] = widths[0].min(left_of(room, &widths[1..]));
    let grid = Grid {
        heads: &CAPACITY_HEADS[..shown],
        widths,
        rows,
    };
    (grid, note)
}

struct Panes {
    table: Rect,
    inner: Rect,
    summary: Rect,
}

// The frame of a report's table with its notes; without a row there is no summary box.
fn draw_frame(frame: &mut Frame, area: Rect, title: String, len: usize, app: &App) -> Panes {
    let t = &app.theme;
    let [table, summary] = match len {
        0 => [area, Rect::default()],
        _ => summary_split(area),
    };
    let block = titled_block(title, t);
    let inner = block.inner(table);
    frame.render_widget(block, table);
    let inner = draw_notes(frame, inner, &notes(app), 0, t);
    Panes {
        table,
        inner,
        summary,
    }
}

fn counted(count: usize, one: &str) -> String {
    let end = match count {
        1 => "",
        _ if one.ends_with('s') => "es",
        _ => "s",
    };
    format!("{count} {one}{end}")
}

// As `draw_frame`; without a node it says so and there is no table.
fn draw_node_frame(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    len: usize,
    app: &App,
) -> Option<Panes> {
    let title = format!("{title} · {}", counted(len, "node"));
    let panes = draw_frame(frame, area, title, len, app);
    if len == 0 {
        let text = "This cluster has no nodes.".into();
        draw_message(frame, panes.inner, &[(text, true)], &app.theme);
        return None;
    }
    Some(panes)
}

fn draw_nodes(frame: &mut Frame, area: Rect, app: &App) {
    let (nodes, unchecked) = (&app.drain.nodes, unchecked(app));
    let panes = draw_node_frame(frame, area, DRAIN, nodes.len(), app);
    let (Some(node), Some(panes)) = (nodes.get(app.selected), panes) else {
        return;
    };
    let grid = node_grid(nodes, unchecked, table_room(panes.inner));
    draw_grid(frame, panes.table, panes.inner, &grid, app);
    let row = TableRow {
        name: bounded(&node.name),
        mark: node.mark(unchecked),
        summary: node.summary(unchecked),
        ..TableRow::default()
    };
    draw_summary(frame, panes.summary, &row, app);
}

fn draw_capacity(frame: &mut Frame, area: Rect, app: &App) {
    let (nodes, stale) = (&app.capacity, out_of_date(app));
    let title = format!("{} · requested / allocatable", name(Report::Capacity));
    let panes = draw_node_frame(frame, area, &title, nodes.len(), app);
    let (Some(node), Some(panes)) = (nodes.get(app.selected), panes) else {
        return;
    };
    let inner = panes.inner;
    let (grid, hidden) = capacity_grid(nodes, stale, table_room(inner));
    let note = u16::from(!hidden.is_empty());
    let rows = Rect {
        height: inner.height.saturating_sub(note),
        ..inner
    };
    draw_grid(frame, panes.table, rows, &grid, app);
    let lines = u16::try_from(nodes.len() + 1).unwrap_or(u16::MAX);
    let below = rows.y + lines.min(rows.height);
    if note > 0 {
        draw_note_row(frame, inner, below, &hidden, app);
    }
    let caption = below + note + 1;
    if caption < inner.bottom() {
        draw_note_row(frame, inner, caption, REQUESTED, app);
    }
    let row = TableRow {
        name: bounded(&node.node),
        mark: node.mark(stale),
        summary: node.summary(stale),
        ..TableRow::default()
    };
    draw_summary(frame, panes.summary, &row, app);
}

fn draw_versions(frame: &mut Frame, area: Rect, app: &App) {
    let (nodes, stale) = (&app.versions, app.nodes_error.is_some());
    let apiserver = api_version(app);
    let title = format!(
        "{} · API server {}",
        name(Report::Versions),
        or_unknown(apiserver)
    );
    let panes = draw_node_frame(frame, area, &title, nodes.len(), app);
    let (Some(node), Some(panes)) = (nodes.get(app.selected), panes) else {
        return;
    };
    let grid = version_grid(nodes, apiserver, stale, table_room(panes.inner));
    draw_grid(frame, panes.table, panes.inner, &grid, app);
    let row = TableRow {
        name: bounded(&node.node),
        mark: node.mark(stale),
        summary: node.summary(apiserver, stale),
        ..TableRow::default()
    };
    draw_summary(frame, panes.summary, &row, app);
}

// Nothing is called fine while a list is missing or out of date.
fn nothing_wasted(app: &App) -> [(String, bool); 3] {
    let count = |n: Option<usize>, one| n.map(|n| counted(n, one));
    let services = rows_in(app.reports.services.state(SERVICES));
    let claims = rows_in(app.reports.pvcs.state(PVCS));
    let ingresses = judged_ingresses(app).map(<[_]>::len);
    let checked = [
        count(services, "Service"),
        count(claims, "claim"),
        count(ingresses, "Ingress"),
    ];
    let checked: Vec<String> = checked.into_iter().flatten().collect();
    let main = if waste_unread(app) || app.pods_error.is_some() {
        "Nothing found in what could be checked."
    } else {
        "✓ Nothing looks wasted"
    };
    let more = match checked.split_last() {
        None => "Only evicted pods were looked for.".into(),
        Some((only, [])) => format!("{only} checked."),
        Some((last, others)) => format!("{} and {last} checked.", others.join(", ")),
    };
    [(main.into(), true), (String::new(), false), (more, false)]
}

fn rows_in<T>(state: Option<KindLoaded<&[T]>>) -> Option<usize> {
    match state {
        Some(KindLoaded::Ready(rows)) => Some(rows.len()),
        _ => None,
    }
}

fn draw_waste(frame: &mut Frame, area: Rect, app: &App) {
    let rows = &app.waste;
    let scope = pod_scope(limit(app).as_deref());
    let title = format!("{} · {scope} · {}", name(Report::Waste), rows.len());
    let panes = draw_frame(frame, area, title, rows.len(), app);
    let Some(row) = rows.get(app.selected) else {
        return draw_message(frame, panes.inner, &nothing_wasted(app), &app.theme);
    };
    let grid = waste_grid(rows, table_room(panes.inner));
    draw_grid(frame, panes.table, panes.inner, &grid, app);
    let row = TableRow {
        name: row.title(),
        mark: row.kind.mark(),
        summary: row.summary(),
        ..TableRow::default()
    };
    draw_summary(frame, panes.summary, &row, app);
}

// cert-manager is read in one namespace only when the pods are.
fn certificates_title(app: &App) -> String {
    let title = format!(
        "{} · {}",
        name(Report::Certificates),
        app.certificates.len()
    );
    let listed = rows_in(app.reports.certificates.state(CERTIFICATES));
    match app.fallback.as_ref().filter(|_| listed.is_some()) {
        Some(f) => format!(
            "{title} · cert-manager in namespace {}",
            bounded(&f.namespace)
        ),
        None => title,
    }
}

// Under the last row: whether cert-manager is there, then the certificates no API can show.
fn draw_certificate_notes(frame: &mut Frame, inner: Rect, below: u16, app: &App) {
    let missing = u16::from(no_cert_manager(app));
    if missing > 0 {
        draw_note_row(frame, inner, below, &format!(" · {NO_CERT_MANAGER}"), app);
    }
    let lines: &[&str] = if frame.area().width >= WIDE {
        &KUBEADM_WIDE
    } else {
        &KUBEADM_NARROW
    };
    let first = below + missing + 1;
    if usize::from(inner.bottom().saturating_sub(first)) >= lines.len() {
        for (y, line) in (first..).zip(lines) {
            draw_note_row(frame, inner, y, line, app);
        }
    }
}

fn draw_certificates(frame: &mut Frame, area: Rect, app: &App) {
    let (rows, now) = (&app.certificates, app.now);
    let panes = draw_frame(frame, area, certificates_title(app), rows.len(), app);
    let inner = panes.inner;
    let Some(row) = rows.get(app.selected) else {
        let mut lines = vec![
            ("No certificate to show.".into(), true),
            (String::new(), false),
            ("This kubeconfig names none.".into(), false),
        ];
        if no_cert_manager(app) {
            lines.push((format!("{NO_CERT_MANAGER}."), false));
        }
        return draw_message(frame, inner, &lines, &app.theme);
    };
    let table = Rect {
        height: inner.height.saturating_sub(u16::from(no_cert_manager(app))),
        ..inner
    };
    let grid = certificate_grid(rows, now, table_room(inner));
    draw_grid(frame, panes.table, table, &grid, app);
    let lines = u16::try_from(rows.len() + 1).unwrap_or(u16::MAX);
    let below = table.y + lines.min(table.height);
    draw_certificate_notes(frame, inner, below, app);
    let row = TableRow {
        name: row.title(),
        mark: row.mark(now),
        summary: row.summary(now),
        ..TableRow::default()
    };
    draw_summary(frame, panes.summary, &row, app);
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
        pod_scope(limit(app).as_deref())
    } else {
        "the whole cluster".into()
    };
    let why = match app.report {
        Report::Drain | Report::Capacity => {
            "A node is judged by all of its pods, so this report needs all nodes and pods."
        }
        Report::Waste => {
            "A Service is judged by the pods behind it, so this report needs the pods."
        }
        Report::Versions => "Each node says which version it runs, so this report needs the nodes.",
        // Each of its lists can be missing without the others.
        Report::Certificates => "",
    };
    let block = titled_block(
        format!("You may not list {resource} in {scope}"),
        &app.theme,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let missing = format!("{resource} (core), {scope}");
    let reason = fit_text(reason, state_room(inner));
    let can_i = aim(app, can_i(app, resource));
    let lines = denied_lines(
        reason,
        &missing,
        why,
        command_rows("  ", &can_i, state_room(inner)),
    );
    draw_state_block(frame, inner, &lines, app);
}

pub(super) fn denied_lines(
    reason: String,
    missing: &str,
    why: &str,
    can_i: Vec<String>,
) -> Vec<String> {
    let mut lines = vec![
        "Kubernetes answered 403 Forbidden:".into(),
        reason,
        String::new(),
        format!("Missing permission: list + watch on {missing}."),
        why.into(),
        String::new(),
        "Check it yourself:".into(),
    ];
    lines.extend(can_i);
    lines
}

fn draw_note(frame: &mut Frame, area: Rect, main: String, more: String, app: &App) {
    let t = &app.theme;
    let block = titled_block(name(app.report), t);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines = [(main, true), (String::new(), false), (more, false)];
    draw_message(frame, inner, &lines, t);
}

fn loading_text(report: Report) -> (&'static str, &'static str) {
    match report {
        Report::Drain => (
            "Reading nodes, pods and budgets…",
            "No node is called safe until this finishes.",
        ),
        Report::Capacity => (
            "Reading nodes and pods…",
            "Nothing is added up until this finishes.",
        ),
        Report::Waste => (
            "Reading services, claims, ingresses and pods…",
            "Nothing is called wasted until this finishes; the list is not empty yet.",
        ),
        Report::Versions => (
            "Reading nodes…",
            "No version is compared until this finishes.",
        ),
        Report::Certificates => (
            "Reading certificates…",
            "The list is not complete until this finishes.",
        ),
    }
}

pub(super) fn draw_analysis(frame: &mut Frame, body: Rect, app: &App) {
    let t = &app.theme;
    let [reports, area] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(body);
    let titles = REPORTS.map(|r| match name(r) {
        name if r == app.report => format!("‹{name}›"),
        name => format!(" {name} "),
    });
    let at = REPORTS.iter().position(|&r| r == app.report);
    frame.render_widget(tab_row(titles.into(), at, t.accent, t), inset(reports));
    match report_state(app, app.report) {
        ReportState::Loading => {
            let (what, more) = loading_text(app.report);
            draw_note(frame, area, what.into(), more.into(), app);
        }
        ReportState::Unread { resource, reason } => {
            let main = format!("The {resource} could not be read.");
            draw_note(frame, area, main, reason.to_owned(), app);
        }
        ReportState::Denied { resource, reason } => {
            draw_denied(frame, area, app, resource, reason);
        }
        ReportState::Ready => match (app.report, open_rows(app)) {
            (Report::Capacity, _) => draw_capacity(frame, area, app),
            (Report::Waste, _) => draw_waste(frame, area, app),
            (Report::Versions, _) => draw_versions(frame, area, app),
            (Report::Certificates, _) => draw_certificates(frame, area, app),
            (Report::Drain, Some((node, pods))) => draw_pods(frame, area, app, node, pods),
            (Report::Drain, None) => draw_nodes(frame, area, app),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_budget_name_cannot_add_a_command_or_an_option_to_the_dollar_line() {
        let command = |budgets: &[&str]| {
            pod_command(&DrainRow {
                namespace: "lab".into(),
                name: "web-0".into(),
                mark: Mark::Error,
                drain: "",
                why: String::new(),
                budgets: budgets.iter().map(|b| (*b).to_owned()).collect(),
                budgets_changed: false,
            })
        };
        assert_eq!(command(&[]), "kubectl describe pod web-0 -n lab");
        assert_eq!(command(&["a", "b"]), "kubectl describe pdb a b -n lab");
        assert_eq!(
            command(&["web", "a; echo b"]),
            "kubectl describe pdb web 'a; echo b' -n lab"
        );
        assert_eq!(
            command(&["web", "--server=x"]),
            "kubectl describe pdb -n lab -- web --server=x"
        );
    }
}
