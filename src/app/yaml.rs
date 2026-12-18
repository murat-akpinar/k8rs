use ratatui::crossterm::event::KeyCode;

use super::describe::subject_and_uid;
use super::{App, Subject, log_rows};
use crate::k8s::{Failure, KindUpdate};
use crate::yaml::YamlDoc;

pub struct YamlView {
    pub id: u64,
    pub subject: Subject,
    pub reveal: bool,
    pub doc: Option<YamlDoc>,
    pub error: Option<Failure>,
    pub deleted: bool,
    pub top: usize,
}

pub struct YamlRequest {
    pub id: u64,
    pub subject: Subject,
    pub reveal: bool,
}

pub fn open_yaml(app: &mut App) {
    let Some((subject, _)) = subject_and_uid(app) else {
        return;
    };
    app.yaml = Some(YamlView {
        id: 0,
        subject,
        reveal: false,
        doc: None,
        error: None,
        deleted: false,
        top: 0,
    });
    restart(app);
}

// Every change of `reveal` starts a new watch with a new id: the object is turned into text
// where it arrives, so hiding again needs a fresh object, not a masked copy of a revealed one.
fn restart(app: &mut App) {
    app.yaml_ids += 1;
    let Some(view) = app.yaml.as_mut() else {
        return;
    };
    view.id = app.yaml_ids;
    view.error = None;
    app.yaml_request = Some(YamlRequest {
        id: view.id,
        subject: view.subject.clone(),
        reveal: view.reveal,
    });
}

pub fn apply_yaml(app: &mut App, id: u64, update: KindUpdate<YamlDoc>) {
    let Some(view) = app.yaml.as_mut().filter(|v| v.id == id) else {
        return;
    };
    match update {
        KindUpdate::Listed(mut found) => {
            view.deleted = found.is_empty();
            view.doc = found.pop().or(view.doc.take());
            view.error = None;
        }
        KindUpdate::Applied(doc) => (view.doc, view.deleted) = (Some(doc), false),
        KindUpdate::Deleted(_) => view.deleted = true,
        KindUpdate::Failed(failure) => view.error = Some(failure),
    }
}

pub fn close_yaml(app: &mut App) {
    app.yaml = None;
}

fn max_top(app: &App, view: &YamlView) -> usize {
    let lines = view.doc.as_ref().map_or(0, |d| d.lines.len());
    lines.saturating_sub(log_rows(app))
}

pub fn yaml_key(app: &mut App, code: KeyCode) {
    let Some(view) = app.yaml.as_ref() else {
        return;
    };
    let max = max_top(app, view);
    let offered = view.doc.as_ref().is_some_and(|d| d.hidden);
    let Some(view) = app.yaml.as_mut() else {
        return;
    };
    let top = view.top.min(max);
    view.top = match code {
        KeyCode::Char('j') | KeyCode::Down => (top + 1).min(max),
        KeyCode::Char('k') | KeyCode::Up => top.saturating_sub(1),
        KeyCode::Char('g') => 0,
        KeyCode::Char('G') => max,
        _ => top,
    };
    if code == KeyCode::Char('v') && offered {
        view.reveal = !view.reveal;
        if !view.reveal {
            view.doc = None;
        }
        restart(app);
    }
}
