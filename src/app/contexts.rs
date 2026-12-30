use std::path::Path;

use ratatui::crossterm::event::KeyCode;

use super::describe::resume_describe;
use super::guard::mark_key;
use super::reports::ask_for_reports;
use super::resources::ask_for_kind;
use super::yaml::restart as restart_yaml;
use super::{App, Resources, Tab, moved, request_kind, request_reports};
use crate::k8s::{
    Clashes, ContextId, ShellCommand, bounded, contexts_command, is_ambiguous, path_end, tilde,
};

const UNPRINTABLE: &str = "(unprintable name)";

// `id` is what `connect` matches; `shown` is the only copy that is ever drawn or compared with
// `App.context`.
pub struct ContextName {
    pub id: ContextId,
    pub shown: String,
    // Why it may not be the context the user means (decision 015).
    pub warnings: Vec<String>,
}

// Names only, as read from the kubeconfig when `x` was pressed; `error` is why that read failed.
pub struct ContextPicker {
    pub names: Vec<ContextName>,
    pub at: usize,
    // The row of the context the session is on (matched by its id); `⏎` on it changes nothing.
    pub current: Option<usize>,
    pub error: Option<String>,
    // Why the last key did nothing; the next key takes it away.
    pub note: Option<String>,
}

// A row, and a name to type, is never blank.
pub fn shown_name(raw: &str) -> String {
    Some(bounded(raw))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| UNPRINTABLE.to_owned())
}

// The same with the file, where two contexts have to be told apart by more than the name.
pub fn place_name(id: &ContextId) -> String {
    let name = shown_name(&id.name);
    match &id.file {
        Some(file) => format!("{name} · {}", shown_file(file)),
        None => name,
    }
}

pub fn shown_file(file: &Path) -> String {
    path_end(&tilde(file, std::env::home_dir().as_deref()))
}

// The command with what takes it to the open context, when kubectl alone would not go there. A name
// that could be read as another one goes into no command: the list of the contexts shows them all.
// Nor does an empty one, which kubectl takes for none.
pub fn aim(app: &App, command: ShellCommand) -> ShellCommand {
    let flags = app.context_id().flags(app.off_current);
    if flags.as_ref().is_empty() || command.as_ref().is_empty() {
        return command;
    }
    if app.raw_context.is_empty() || is_ambiguous(&app.raw_context) {
        return contexts_command(app.kubeconfig.as_deref());
    }
    command.to_cluster(&flags)
}

// The picker opens on the current context, so `x` then `Enter` changes nothing.
pub fn open_contexts(
    app: &mut App,
    read: Result<(Vec<String>, Clashes), String>,
    current: impl Into<ContextId>,
) {
    let ((names, clashes), error) = match read {
        Ok(read) => (read, None),
        Err(text) => (Default::default(), Some(text)),
    };
    let names: Vec<ContextName> = names
        .into_iter()
        .map(|raw| ContextName {
            shown: shown_name(&raw),
            warnings: clashes.get(&raw).cloned().unwrap_or_default(),
            id: raw.into(),
        })
        .collect();
    let current = current.into();
    let current = names.iter().position(|n| n.id == current);
    let at = current.unwrap_or(0);
    app.contexts_loading = false;
    app.contexts = Some(ContextPicker {
        names,
        at,
        current,
        error,
        note: None,
    });
}

pub fn contexts_key(app: &mut App, code: KeyCode) {
    let Some(p) = app.contexts.as_mut() else {
        return;
    };
    let len = p.names.len();
    match code {
        KeyCode::Char('j') | KeyCode::Down => p.at = moved(p.at, len, 1),
        KeyCode::Char('k') | KeyCode::Up => p.at = moved(p.at, len, -1),
        KeyCode::Char('g') => p.at = 0,
        KeyCode::Char('G') => p.at = len.saturating_sub(1),
        KeyCode::Char('p') => mark_key(app),
        KeyCode::Enter => {
            let chosen = p.names.get(p.at).filter(|_| p.current != Some(p.at));
            app.switch_request = chosen.map(|n| n.id.clone());
            app.contexts = None;
        }
        _ => {}
    }
}

// --- START FEATURE: context-reset ---
// Nothing of the old context may show under the new name: the state is rebuilt from `Default`.
// Kept: the marks and why the last one was not written, the theme, the clock and window size, the open tab, a quit already asked for, and every counter that tells a
// stale answer from a current one (log, describe, YAML, owner, write, kind-watch and report ids only ever grow).
// Not kept: `timer_pending`. A retry timer already sleeping carries the old epoch and is dropped
// on arrival, so the flag would stay set with no timer behind it.
// Every later box that adds a store or a watch adds it to the reset test.
pub fn reset_for_context(app: &mut App, context: ContextId) {
    let resources = Resources {
        id: app.resources.id + 1,
        ..Resources::default()
    };
    let reports = app.reports.restarted();
    *app = App {
        tab: app.tab,
        read_only: app.read_only,
        marks: std::mem::take(&mut app.marks),
        mark_error: app.mark_error.take(),
        now: app.now,
        width: app.width,
        height: app.height,
        quit: app.quit,
        log_ids: app.log_ids,
        describe_ids: app.describe_ids,
        yaml_ids: app.yaml_ids,
        owner_ids: app.owner_ids,
        confirm_ids: app.confirm_ids,
        resources,
        reports,
        // Until the connection says whether it is.
        off_current: true,
        ..App::new(app.theme, context, String::new())
    };
}
// --- END FEATURE: context-reset ---

// Two tabs have watches of their own: they start when the tab is opened, and again once a new
// connection exists.
pub fn resume_view(app: &mut App) {
    match app.tab {
        Tab::Resources => request_kind(app),
        Tab::Analysis => request_reports(app),
        Tab::Overview | Tab::Nodes | Tab::Pods | Tab::Problems => {}
    }
}

// The same after a new login, also for an open describe or YAML view. It is the same cluster, so
// what is on screen stays until the answers come.
pub fn renew_view(app: &mut App) {
    resume_describe(app);
    restart_yaml(app);
    match app.tab {
        Tab::Resources => ask_for_kind(app),
        Tab::Analysis => ask_for_reports(app),
        Tab::Overview | Tab::Nodes | Tab::Pods | Tab::Problems => {}
    }
}
