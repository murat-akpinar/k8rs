use std::sync::Arc;

use ratatui::crossterm::event::KeyCode;

use super::App;
use super::confirm::Step;
use super::contexts::shown_name;
use crate::audit::{AuditLog, audit_path};
use crate::k8s::{Cluster, ContextId, MAX_ERROR_CHARS};
use crate::marks::Marks;
use crate::ops::Ops;

// --- START FEATURE: production-guard ---
// A protected context starts with writes off, and only typing its name turns them on, until it is left
// (decision 014). Under `--read-only` and on a name clash nothing does (decision 015).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ask {
    TurnWritesOn,
    RemoveMark,
}

// `id` is what the marks are asked for; `shown` is what is drawn and has to be typed.
pub struct NamePrompt {
    pub ask: Ask,
    pub id: ContextId,
    pub shown: String,
    pub name_clash: bool,
    pub typed: String,
}

impl NamePrompt {
    pub fn matches(&self) -> bool {
        self.typed == self.shown
    }
}

// Set by a key; the event loop has the marks file written and clears it.
pub struct MarkRequest {
    pub context: ContextId,
    pub protect: bool,
}

pub fn is_protected(app: &App) -> bool {
    app.marks.covers(app.context_id())
}

// What a write key does in a protected context.
pub fn ask_for_writes(app: &mut App) {
    if is_protected(app) && !app.writes_on && can_turn_on(app) {
        app.name_prompt = Some(NamePrompt {
            ask: Ask::TurnWritesOn,
            id: app.context_id(),
            shown: shown_name(&app.raw_context),
            name_clash: false,
            typed: String::new(),
        });
    }
}

// Whether a write key does more here than say why it cannot: also while the context's name still
// has to be typed.
pub fn offers_writes(app: &App) -> bool {
    can_turn_on(app) && app.ops.is_some()
}

fn can_turn_on(app: &App) -> bool {
    !app.read_only && !app.name_clash
}

// Called with every new connection, after `name_clash` is set. Leaving the context drops it.
pub fn connect_ops(app: &mut App, cluster: &Cluster) {
    app.ops = can_turn_on(app).then(|| {
        let path = audit_path(|name| std::env::var(name).ok());
        let client = cluster.watch_client.clone();
        let ops = Ops::new(cluster.context.clone(), client, AuditLog::new(path));
        let ops = ops.with_off_current(cluster.off_current);
        let ops = ops.with_login(cluster.login.as_ref());
        Arc::new(ops.with_shells(cluster.shell_client.clone()))
    });
}

// Every write starts here: a protected context gives nothing until its name was typed.
pub fn write_ops(app: &App) -> Option<Arc<Ops>> {
    let open = can_turn_on(app) && (!is_protected(app) || app.writes_on);
    app.ops.clone().filter(|_| open)
}

// What may run of `step` now. A closed guard sends nothing, but the audit log still gets its line.
pub fn ops_for(app: &App, step: Step) -> Option<(Arc<Ops>, Step)> {
    let ops = app.ops.clone()?;
    let step = match step {
        Step::Check | Step::Send if write_ops(app).is_none() => Step::Refuse,
        step => step,
    };
    Some((ops, step))
}

// Writes as on a connected context, with a client that reaches nothing.
#[cfg(test)]
pub fn give_ops(app: &mut App) {
    give_ops_with(app, AuditLog::new(None));
}

#[cfg(test)]
pub fn give_ops_with_log(app: &mut App, path: &std::path::Path) {
    give_ops_with(app, AuditLog::new(Some(path.to_owned())));
}

#[cfg(test)]
pub fn give_ops_with(app: &mut App, audit: AuditLog) {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    give_ops_at(app, &runtime, "http://127.0.0.1:1", audit);
}

#[cfg(test)]
pub fn give_ops_at(app: &mut App, runtime: &tokio::runtime::Runtime, url: &str, audit: AuditLog) {
    let _guard = runtime.enter();
    let config = kube::Config::new(url.parse().unwrap());
    let client = kube::Client::try_from(config).unwrap();
    app.overview = Some(crate::k8s::Overview {
        context: app.context.clone(),
        server: String::new(),
        k8s_version: String::new(),
        counts: Default::default(),
        namespaces: Ok(vec![]),
        created: None,
        certs: vec![],
    });
    app.ops = Some(Arc::new(Ops::new(Default::default(), client, audit)));
}

#[cfg(test)]
pub fn has_ops(app: &App) -> bool {
    app.ops.is_some()
}

// A name is typed by hand, in every prompt that asks for one.
pub fn type_name(typed: &mut String, code: KeyCode) {
    type_text(typed, code, MAX_ERROR_CHARS);
}

pub fn type_text(typed: &mut String, code: KeyCode, most: usize) {
    match code {
        KeyCode::Backspace => {
            typed.pop();
        }
        KeyCode::Char(c) if !c.is_control() && typed.chars().count() < most => {
            typed.push(c);
        }
        _ => {}
    }
}

pub fn prompt_key(app: &mut App, code: KeyCode) {
    let Some(p) = app.name_prompt.as_mut() else {
        return;
    };
    match code {
        KeyCode::Esc => app.name_prompt = None,
        KeyCode::Enter if p.matches() => {
            if let Some(p) = app.name_prompt.take() {
                confirmed(app, p);
            }
        }
        code => type_name(&mut p.typed, code),
    }
}

fn confirmed(app: &mut App, p: NamePrompt) {
    match p.ask {
        Ask::TurnWritesOn => app.writes_on = can_turn_on(app),
        Ask::RemoveMark => {
            app.mark_request = Some(MarkRequest {
                context: p.id,
                protect: false,
            });
        }
    }
}

// `p` in the context picker: protecting needs no question, removing the protection does.
pub fn mark_key(app: &mut App) {
    let Some(p) = app.contexts.as_mut() else {
        return;
    };
    let Some(name) = p.names.get(p.at) else {
        return;
    };
    if app.marks.unread.is_some() {
        return;
    }
    // Its exception would change nothing, and the mark protects other contexts too.
    if name.id.file.is_some() && app.marks.by_name(&name.id) {
        p.note = Some(format!(
            "{0} is protected by its name, in every file. Take that off on the {0} without a file, or in {1}.",
            name.shown, app.marks.file
        ));
    } else if app.marks.covers(&name.id) {
        app.name_prompt = Some(NamePrompt {
            ask: Ask::RemoveMark,
            id: name.id.clone(),
            shown: name.shown.clone(),
            name_clash: !name.warnings.is_empty(),
            typed: String::new(),
        });
    } else {
        app.mark_request = Some(MarkRequest {
            context: name.id.clone(),
            protect: true,
        });
    }
}

// Writes turned on earlier belong to the mark as it was: a changed one starts with them off.
pub fn apply_marks(app: &mut App, marks: Marks) {
    app.writes_on &= app.marks.agree(&marks, &app.context_id());
    app.marks = marks;
}

// The answer to a `MarkRequest`; the picker may be closed by now, so the reason waits for the next one.
pub fn apply_mark_change(app: &mut App, marks: Marks, error: Option<String>) {
    apply_marks(app, marks);
    app.mark_error = error;
}
// --- END FEATURE: production-guard ---
