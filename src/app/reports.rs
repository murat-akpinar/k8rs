use ratatui::crossterm::event::KeyCode;

use super::{App, tab_key};
use crate::k8s::ReportUpdate;

pub struct ReportRequest {
    pub id: u64,
    pub namespace: Option<String>,
}

// The lists have the scope of the pod store: the namespace k8rs fell back to, never the `n` pick.
pub fn request_reports(app: &mut App) {
    app.reports = app.reports.restarted();
    app.report_request = Some(ReportRequest {
        id: app.reports.id,
        namespace: app.fallback.as_ref().map(|f| f.namespace.clone()),
    });
}

// A denied list has no watch left to recover on its own, so `r` starts all of them again.
pub fn analysis_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Char('r') if app.reports.any_failed() => request_reports(app),
        code => tab_key(app, code),
    }
}

pub fn close_reports(app: &mut App) {
    app.reports = app.reports.restarted();
    app.report_request = None;
}

pub fn apply_reports(app: &mut App, id: u64, update: ReportUpdate) {
    if app.reports.id == id {
        app.reports.apply(update);
    }
}
