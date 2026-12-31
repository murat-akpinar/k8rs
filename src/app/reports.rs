use std::collections::BTreeSet;
use std::collections::btree_map::Entry;

use k8s_openapi::api::core::v1::Node;
use k8s_openapi::api::networking::v1::Ingress;
use ratatui::crossterm::event::KeyCode;

use super::confirm::approve_key;
use super::{App, Tab, keeping_selection, moved, table_key};
use crate::capacity::{CapacityRow, capacity_report};
use crate::cert_report::{CertRow, CsrRow, CsrState, cert_rows};
use crate::drain::{DrainRow, NodeDrain, Unchecked, drain_nodes, drain_rows};
use crate::k8s::{
    ApiFailure, CERTIFICATES, CSRS, Failure, INGRESSES, KindLoaded, KindUpdate, PDBS, PVCS,
    ReportUpdate, SERVICES, bounded,
};
use crate::versions::{Skew, kubelet_skew, kubelet_version, version_rows};
use crate::waste::{WasteRow, waste_report};

// For one kubelet version that is newer than the API server.
const VERSION_READS_MAX: u8 = 3;

pub struct ReportRequest {
    pub id: u64,
    pub namespace: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Report {
    #[default]
    Drain,
    Capacity,
    Waste,
    Versions,
    Certificates,
}

pub const REPORTS: [Report; 5] = [
    Report::Drain,
    Report::Capacity,
    Report::Waste,
    Report::Versions,
    Report::Certificates,
];

#[derive(Default)]
pub struct Drain {
    // Empty unless its `report_state` is `Ready`, so no key lands on a table that is not drawn.
    pub nodes: Vec<NodeDrain>,
    // The node whose pods are shown, by its raw name.
    pub open: Option<String>,
    // A store a report reads has changed since `nodes`, `App.capacity`, `App.waste`,
    // `App.versions` and `App.certificates` were worked out.
    pub stale: bool,
}

pub enum ReportState<'a> {
    Loading,
    // The report cannot judge anything without this list, so there is no table.
    Denied {
        resource: &'static str,
        reason: &'a str,
    },
    Unread {
        resource: &'static str,
        reason: &'a str,
    },
    Ready,
}

// The lists only this report reads, whatever they answered.
fn lists_answered(app: &App, report: Report) -> bool {
    match report {
        Report::Drain => app.reports.pdbs.state(PDBS).is_some(),
        Report::Capacity => true,
        Report::Waste => {
            let r = &app.reports;
            r.services.state(SERVICES).is_some()
                && r.pvcs.state(PVCS).is_some()
                && r.ingresses.state(INGRESSES).is_some()
        }
        Report::Versions => app.overview.is_some(),
        // The kubeconfig's certificates come with the Overview.
        Report::Certificates => {
            let r = &app.reports;
            app.overview.is_some()
                && r.csrs.state(CSRS).is_some()
                && r.certificates.state(CERTIFICATES).is_some()
        }
    }
}

pub fn report_state(app: &App, report: Report) -> ReportState<'_> {
    let nodes = ("nodes", app.nodes_listed, &app.nodes_error);
    let pods = ("pods", app.pods_listed, &app.pods_error);
    // Waste judges the objects of the pods' own scope, and no node; Versions reads no pod,
    // Certificates neither.
    let reads = match report {
        Report::Drain | Report::Capacity => vec![nodes, pods],
        Report::Waste => vec![pods],
        Report::Versions => vec![nodes],
        Report::Certificates => vec![],
    };
    let every_pod = matches!(report, Report::Drain | Report::Capacity);
    let denied = |f: &&Failure| f.kind == ApiFailure::Denied;
    for &(resource, _, error) in &reads {
        if let Some(f) = error.as_ref().filter(denied) {
            let reason = &f.text;
            return ReportState::Denied { resource, reason };
        }
    }
    if let Some(f) = app.fallback.as_ref().filter(|_| every_pod) {
        return ReportState::Denied {
            resource: "pods",
            reason: &f.reason,
        };
    }
    for &(resource, listed, error) in &reads {
        if let Some(f) = error.as_ref().filter(|_| !listed) {
            let reason = &f.text;
            return ReportState::Unread { resource, reason };
        }
    }
    if lists_answered(app, report) && reads.iter().all(|(_, listed, _)| *listed) {
        ReportState::Ready
    } else {
        ReportState::Loading
    }
}

// The pods or nodes stopped updating.
pub fn out_of_date(app: &App) -> bool {
    app.nodes_error.is_some() || app.pods_error.is_some()
}

// What the API server said last; empty until k8rs is connected.
pub fn api_version(app: &App) -> &str {
    app.overview.as_ref().map_or("", |o| &o.k8s_version)
}

pub fn apply_version(app: &mut App, version: String) {
    if let Some(o) = app.overview.as_mut() {
        app.version_reads
            .retain(|k, _| matches!(kubelet_skew(&version, k), Skew::Newer(_)));
        o.k8s_version = version;
        app.drain.stale = true;
    }
}

pub fn apply_namespaces(app: &mut App, names: Vec<String>) {
    if let Some(o) = app.overview.as_mut() {
        o.namespaces = Ok(names);
    }
}

fn newer_kubelets(app: &App, nodes: &[Node]) -> BTreeSet<String> {
    let kubelets = nodes.iter().map(kubelet_version);
    kubelets
        .filter(|k| matches!(kubelet_skew(api_version(app), k), Skew::Newer(_)))
        .map(bounded)
        .collect()
}

// A kubelet newer than the API server mostly means that the control plane was upgraded.
pub fn ask_for_newer_kubelets(app: &mut App, update: &KindUpdate<Node>) {
    let nodes = match update {
        KindUpdate::Listed(nodes) => nodes.as_slice(),
        KindUpdate::Applied(node) => std::slice::from_ref(node),
        KindUpdate::Deleted(_) | KindUpdate::Failed(_) => return,
    };
    for kubelet in newer_kubelets(app, nodes) {
        if let Entry::Vacant(reads) = app.version_reads.entry(kubelet) {
            reads.insert(1);
            app.version_request = true;
        }
    }
}

fn kubelets_to_ask_for(app: &App) -> BTreeSet<String> {
    let reads = |k: &String| app.version_reads.get(k).copied().unwrap_or(0);
    let mut kubelets = newer_kubelets(app, &app.node_objs);
    kubelets.retain(|k| reads(k) < VERSION_READS_MAX);
    kubelets
}

// After a read, answered or not: true when the caller should start the timer for one more. The
// read may have failed, or reached an API server that is not upgraded yet.
pub fn wants_version_retry(app: &mut App) -> bool {
    let start = !app.version_retry_pending && !kubelets_to_ask_for(app).is_empty();
    app.version_retry_pending |= start;
    start
}

pub fn retry_version(app: &mut App) {
    app.version_retry_pending = false;
    for kubelet in kubelets_to_ask_for(app) {
        *app.version_reads.entry(kubelet).or_default() += 1;
        app.version_request = true;
    }
}

pub fn unchecked(app: &App) -> Unchecked {
    match app.reports.pdbs.state(PDBS) {
        Some(KindLoaded::Denied { .. }) => Unchecked::BudgetsDenied,
        Some(KindLoaded::Ready(_)) if out_of_date(app) => Unchecked::OutOfDate,
        Some(KindLoaded::Ready(_)) => Unchecked::Nothing,
        _ => Unchecked::BudgetsUnread,
    }
}

fn rows_of<T>(state: Option<KindLoaded<&[T]>>) -> &[T] {
    match state {
        Some(KindLoaded::Ready(rows)) => rows,
        _ => &[],
    }
}

fn failed<T>(state: Option<KindLoaded<&[T]>>) -> bool {
    !matches!(state, None | Some(KindLoaded::Ready(_)))
}

// A list Waste reads is denied or could not be read, so it has no rows of it.
pub fn waste_unread(app: &App) -> bool {
    let r = &app.reports;
    failed(r.services.state(SERVICES))
        || failed(r.pvcs.state(PVCS))
        || failed(r.ingresses.state(INGRESSES))
}

// Only a 404 says so: a 403 comes whether it is installed or not.
pub fn no_cert_manager(app: &App) -> bool {
    let state = app.reports.certificates.state(CERTIFICATES);
    matches!(state, Some(KindLoaded::NotInstalled))
}

// A list Certificates reads is denied or could not be read; "not installed" is an answer.
pub fn certificates_unread(app: &App) -> bool {
    let r = &app.reports;
    failed(r.csrs.state(CSRS))
        || (failed(r.certificates.state(CERTIFICATES)) && !no_cert_manager(app))
}

// `None` while the Services are not known: every backend would look missing.
pub fn judged_ingresses(app: &App) -> Option<&[Ingress]> {
    let r = &app.reports;
    match (r.services.state(SERVICES), r.ingresses.state(INGRESSES)) {
        (Some(KindLoaded::Ready(_)), Some(KindLoaded::Ready(ingresses))) => Some(ingresses),
        _ => None,
    }
}

fn capacity_rows(app: &App) -> Vec<CapacityRow> {
    match report_state(app, Report::Capacity) {
        ReportState::Ready => capacity_report(&app.node_objs, &app.pod_objs),
        _ => Vec::new(),
    }
}

// Once per batch of updates, not per draw: a big cluster has tens of thousands of pods. Every
// report on Analysis, not only the open one, so a key that comes right after `←` `→` finds its rows.
pub fn refresh_reports(app: &mut App) {
    if !std::mem::take(&mut app.drain.stale) {
        return;
    }
    if app.tab == Tab::Overview {
        app.capacity = capacity_rows(app);
    }
    if app.tab != Tab::Analysis {
        return;
    }
    keeping_selection(app, |app| {
        let pdbs = rows_of(app.reports.pdbs.state(PDBS));
        app.drain.nodes = match report_state(app, Report::Drain) {
            ReportState::Ready => drain_nodes(&app.node_objs, &app.pod_objs, pdbs, unchecked(app)),
            _ => Vec::new(),
        };
        app.capacity = capacity_rows(app);
        app.waste = match report_state(app, Report::Waste) {
            ReportState::Ready => {
                let services = rows_of(app.reports.services.state(SERVICES));
                let pvcs = rows_of(app.reports.pvcs.state(PVCS));
                let ingresses = judged_ingresses(app).unwrap_or_default();
                let stale = app.pods_error.is_some();
                waste_report(services, &app.pod_objs, pvcs, ingresses, stale)
            }
            _ => Vec::new(),
        };
        app.versions = match report_state(app, Report::Versions) {
            ReportState::Ready => version_rows(api_version(app), &app.node_objs),
            _ => Vec::new(),
        };
        app.certificates = match (report_state(app, Report::Certificates), &app.overview) {
            (ReportState::Ready, Some(o)) => {
                let csrs = rows_of(app.reports.csrs.state(CSRS));
                let certs = rows_of(app.reports.certificates.state(CERTIFICATES));
                cert_rows(csrs, &o.certs, certs, app.now)
            }
            _ => Vec::new(),
        };
        if app.drain.open.is_some() && open_node(app).is_none() {
            (app.drain.open, app.selected) = (None, 0);
        }
    });
}

fn open_node(app: &App) -> Option<&NodeDrain> {
    let open = app.drain.open.as_ref()?;
    app.drain.nodes.iter().find(|n| n.name == *open)
}

// The open node and its pods; `None` while the table of nodes is shown.
pub fn open_rows(app: &App) -> Option<(&NodeDrain, Vec<DrainRow>)> {
    let node = open_node(app)?;
    Some((node, drain_rows(node, unchecked(app))))
}

pub fn report_len(app: &App) -> usize {
    match app.report {
        Report::Drain => open_node(app).map_or(app.drain.nodes.len(), NodeDrain::pods),
        Report::Capacity => app.capacity.len(),
        Report::Waste => app.waste.len(),
        Report::Versions => app.versions.len(),
        Report::Certificates => app.certificates.len(),
    }
}

pub fn report_keys(app: &App) -> Vec<String> {
    match app.report {
        Report::Drain => drain_keys(app),
        Report::Capacity => app.capacity.iter().map(|n| n.node.clone()).collect(),
        Report::Waste => app.waste.iter().map(WasteRow::key).collect(),
        Report::Versions => app.versions.iter().map(|n| n.node.clone()).collect(),
        Report::Certificates => app.certificates.iter().map(CertRow::key).collect(),
    }
}

fn drain_keys(app: &App) -> Vec<String> {
    match open_rows(app) {
        Some((_, pods)) => {
            let key = |p: &DrainRow| format!("{}/{}", p.namespace, p.name);
            pods.iter().map(key).collect()
        }
        None => app.drain.nodes.iter().map(|n| n.name.clone()).collect(),
    }
}

fn selected_csr(app: &App) -> Option<&CsrRow> {
    if app.tab != Tab::Analysis || app.report != Report::Certificates {
        return None;
    }
    match app.certificates.get(app.selected)? {
        CertRow::Csr(row) => Some(row),
        _ => None,
    }
}

// The raw name and the uid of the selected request. The row's own name is cut and cleaned.
pub(super) fn selected_request(app: &App) -> Option<(String, String)> {
    let uid = selected_csr(app)?.uid.clone()?;
    let mut csrs = rows_of(app.reports.csrs.state(CSRS)).iter();
    let csr = csrs.find(|c| c.metadata.uid.as_ref() == Some(&uid))?;
    Some((csr.metadata.name.clone()?, uid))
}

// While nobody has decided on it.
pub(super) fn waiting_request(app: &App) -> Option<(String, String)> {
    selected_csr(app).filter(|row| row.state == CsrState::Pending)?;
    selected_request(app)
}

pub fn close_node(app: &mut App) {
    let open = app.drain.open.take();
    let mut nodes = app.drain.nodes.iter();
    let at = nodes.position(|n| Some(&n.name) == open.as_ref());
    app.selected = at.unwrap_or(0);
}

// The lists have the scope of the pod store: the namespace k8rs fell back to, never the `n` pick.
pub fn request_reports(app: &mut App) {
    app.reports = app.reports.restarted();
    ask_for_reports(app);
}

// The same lists once more; what they hold stays until the answer.
pub(super) fn ask_for_reports(app: &mut App) {
    app.reports.id += 1;
    app.drain.stale = true;
    app.version_request = true;
    app.report_request = Some(ReportRequest {
        id: app.reports.id,
        namespace: app.fallback.as_ref().map(|f| f.namespace.clone()),
    });
}

// Stops at the first and the last report; each has rows of its own, so it starts at the top.
fn step_report(app: &mut App, by: isize) {
    let at = REPORTS.iter().position(|&r| r == app.report).unwrap_or(0);
    let to = REPORTS[moved(at, REPORTS.len(), by)];
    if to != app.report {
        (app.report, app.selected) = (to, 0);
    }
}

// A denied list has no watch left to recover on its own, so `r` starts all of them again, but
// not while one could not read an object: that would lose its rows (decision 013).
pub fn analysis_key(app: &mut App, code: KeyCode) {
    use KeyCode::{Char, Down, Enter, Left, Right, Up};
    let len = report_len(app);
    match code {
        Char('j' | 'k' | 'g' | 'G') | Down | Up => table_key(app, code, len),
        // The pods of a node are a view: nothing else works until it is closed.
        _ if app.drain.open.is_some() => {}
        Char('a') => approve_key(app),
        Left => step_report(app, -1),
        Right => step_report(app, 1),
        Enter if app.report != Report::Drain => {}
        Enter => {
            if let Some(node) = app.drain.nodes.get(app.selected) {
                (app.drain.open, app.selected) = (Some(node.name.clone()), 0);
            }
        }
        Char('r') if app.reports.any_failed() && !app.reports.any_unreadable() => {
            request_reports(app)
        }
        _ => table_key(app, code, len),
    }
}

pub fn close_reports(app: &mut App) {
    app.reports = app.reports.restarted();
    app.report_request = None;
    (app.report, app.drain) = Default::default();
    (app.capacity, app.waste, app.versions) = Default::default();
    app.certificates = Vec::new();
}

pub fn apply_reports(app: &mut App, id: u64, update: ReportUpdate) {
    if app.reports.id == id {
        // The pods of a node are sorted by what is known about the budgets.
        keeping_selection(app, |app| app.reports.apply(update));
        app.drain.stale = true;
    }
}
