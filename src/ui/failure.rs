use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Clear, Paragraph};

use super::{fit_text, titled_block};
use crate::app::{
    App, RETRY_SECONDS, ReportState, Tab, aim, can_log_in, denied_nodes, has_unreadable,
    kind_state, login_text, namespace_command, report_state, stale_failure,
};
use crate::describe::wrap;
use crate::k8s::{ApiFailure, Failure, Fallback, KindLoaded};
use crate::theme::Theme;

pub(super) const NO_LOGIN: &str = "The login program gave no login";
const BOX_WIDTH: u16 = 64;
const BOX_FRAME: usize = 4;
// Two borders, a free row and the row that says when it is tried again.
const BORDERS_AND_RETRY: usize = 4;
const DEEPER: &str = "    ";
// Four text lines and the two borders.
pub(super) const FALLBACK_HEIGHT: u16 = 6;

// The header's connection state: what the user should believe about the data on screen.
pub(super) fn state(app: &App, t: &Theme) -> (&'static str, Style) {
    if app.overview.is_none() {
        return match (&app.failure, app.loading) {
            (Some(_), false) => failed_state(app.failure.as_ref(), t),
            _ => ("◌ loading", t.muted),
        };
    }
    if can_log_in(app) {
        return ("× login expired", t.error);
    }
    let nodes = app.nodes_error.as_ref();
    let nodes = nodes.filter(|_| denied_nodes(app).is_none());
    let watchers = [nodes, app.pods_error.as_ref()];
    if watchers
        .iter()
        .any(|f| f.is_some_and(|f| f.kind == ApiFailure::Denied))
    {
        return ("× access denied", t.error);
    }
    let dropped = |f: &Failure| f.kind != ApiFailure::Unreadable;
    if watchers.iter().any(|f| f.is_some_and(dropped)) {
        return ("◌ reconnecting", t.warn);
    }
    if let Some(label) = resources_state(app, t).filter(|_| app.tab == Tab::Resources) {
        return label;
    }
    if app.tab == Tab::Analysis && matches!(report_state(app, app.report), ReportState::Loading) {
        return ("◌ loading", t.muted);
    }
    if has_unreadable(app) {
        return ("◌ data incomplete", t.warn);
    }
    ("● connected", t.ok)
}

// Only the states that say something other than "connected": the kind's own answer is awaited or broke.
fn resources_state(app: &App, t: &Theme) -> Option<(&'static str, Style)> {
    match kind_state(&app.resources) {
        None => Some(("◌ loading", t.muted)),
        Some(KindLoaded::LoginExpired) => Some(("× login expired", t.error)),
        Some(KindLoaded::Failed(_)) => Some(("× error", t.error)),
        Some(_) => None,
    }
}

fn failed_state(failure: Option<&Failure>, t: &Theme) -> (&'static str, Style) {
    let label = match failure.map(|f| &f.kind) {
        Some(ApiFailure::Unreachable) => "× unreachable",
        Some(ApiFailure::LoginExpired | ApiFailure::LoginNeeded | ApiFailure::LoginRefused) => {
            "× login expired"
        }
        Some(ApiFailure::Denied | ApiFailure::DeniedIn(_)) => "× access denied",
        Some(ApiFailure::NotFound) => "× not found",
        _ => "× error",
    };
    (label, t.error)
}

fn unreachable_lines(server: &str, context: &str) -> Vec<String> {
    vec![
        format!("k8rs could not connect to {server}"),
        format!("for context {context}."),
        String::new(),
        "Likely causes".into(),
        "• the cluster is stopped (for kind: docker ps)".into(),
        "• a VPN or proxy is blocking the address".into(),
        "• the kubeconfig points at an old address".into(),
    ]
}

fn login_expired_lines(server: &str, context: &str) -> Vec<String> {
    vec![
        format!("{server} did not accept the credentials"),
        format!("of context {context}."),
        String::new(),
        "Log in again the way you normally do for this".into(),
        "cluster (your cloud CLI or kubelogin), then press r.".into(),
        "Check it yourself:  kubectl get nodes".into(),
    ]
}

// The command is last, because `shortened` never cuts there.
fn denied_in_lines(app: &App, namespace: &str) -> Vec<String> {
    vec![
        format!("k8rs tried all namespaces, then namespace {namespace}."),
        "Without a role, ask for one: list and watch on pods.".into(),
        String::new(),
        "With a role in another namespace, name it with this command (C copies it), then press r:"
            .into(),
        aim(app, namespace_command(app)).to_string(),
    ]
}

fn content(app: &App, failure: &Failure) -> (&'static str, Vec<String>) {
    let (server, context) = (&app.server, &app.context);
    let text = failure.text.clone();
    match &failure.kind {
        ApiFailure::Unreachable => (
            "Can't reach the API server",
            unreachable_lines(server, context),
        ),
        ApiFailure::LoginExpired | ApiFailure::LoginRefused => (
            "Your login has expired",
            login_expired_lines(server, context),
        ),
        ApiFailure::LoginNeeded => (NO_LOGIN, vec![login_text(app)]),
        ApiFailure::DeniedIn(namespace) => (
            "You may not list pods here (403 Forbidden)",
            denied_in_lines(app, namespace),
        ),
        ApiFailure::Denied => (
            "You may not read this cluster",
            vec![
                "Kubernetes answered 403 Forbidden:".into(),
                text,
                String::new(),
                "Ask for a role that allows get / list / watch on it.".into(),
                "Check it yourself:  kubectl auth can-i --list".into(),
            ],
        ),
        ApiFailure::NotFound => (
            "The API server does not know this address",
            vec![
                "Kubernetes answered 404 Not Found:".into(),
                text,
                String::new(),
                format!("{server} may not be a Kubernetes API server"),
                "(a wrong port or path in the kubeconfig?).".into(),
                "Check it yourself:  kubectl cluster-info".into(),
            ],
        ),
        ApiFailure::Unreadable | ApiFailure::NoClient | ApiFailure::Other(_) => {
            ("Something went wrong talking to the cluster", vec![text])
        }
    }
}

pub(super) fn retrying() -> String {
    format!("Retrying every {RETRY_SECONDS} s")
}

fn retry_line(failure: &Failure) -> String {
    let again = if failure.kind.retries_on_its_own() {
        retrying()
    } else {
        "Press r to try again".into()
    };
    match failure.kind {
        ApiFailure::Unreachable => format!("{again} · last error: {}", failure.text),
        _ => again,
    }
}

// The rows of a refused watch stay, but are no longer live.
pub(super) fn stale_notice(app: &App) -> Option<String> {
    stale_failure(app).map(|failure| {
        format!(
            "Kubernetes answered 403 Forbidden: {} · live updates stopped, rows may be stale",
            failure.text
        )
    })
}

// One text is wrapped as it is. Of several lines, each goes on in rows that are deeper than any line
// starts, or a long name in one could end in a row that reads as the next line.
fn wrapped(text: &str, room: usize) -> Vec<Vec<String>> {
    if text.lines().count() < 2 {
        return vec![wrap(text, "", "", room)];
    }
    let part = |line: &str| {
        let words = line.trim_start();
        let indent = &line[..line.len() - words.len()];
        wrap(words, indent, &format!("{indent}{DEEPER}"), room)
    };
    text.lines().map(part).collect()
}

// The longest part gives way, but never the last one: it is the command to check it with.
fn shortened(mut parts: Vec<Vec<String>>, rows: usize, room: usize) -> Vec<Vec<String>> {
    while parts.iter().map(Vec::len).sum::<usize>() > rows {
        let others = parts.iter_mut().rev().skip(1);
        let longest = others.max_by_key(|part| part.len());
        let Some(part) = longest.filter(|part| part.len() > 1) else {
            break;
        };
        part.pop();
        if let Some(last) = part.last_mut() {
            *last = fit_text(&format!("{last} …"), room);
        }
    }
    parts
}

// --- START FEATURE: failure-screen ---
// Shown in place of the tab body when the first load failed. Text comes from `Failure`, which is
// already stripped and bounded; the server and context come from the kubeconfig and are stripped.
pub(super) fn draw_failure(frame: &mut Frame, body: Rect, app: &App, failure: &Failure) {
    let t = &app.theme;
    let (title, lines) = content(app, failure);
    let width = BOX_WIDTH.min(body.width);
    let room = usize::from(width).saturating_sub(BOX_FRAME);
    // This text is all the block says, so it is shown whole.
    let lines = match failure.kind {
        ApiFailure::DeniedIn(_)
        | ApiFailure::Other(_)
        | ApiFailure::NoClient
        | ApiFailure::LoginNeeded => {
            let parts = lines.iter().flat_map(|text| wrapped(text, room)).collect();
            let rows = usize::from(body.height).saturating_sub(BORDERS_AND_RETRY);
            shortened(parts, rows, room).concat()
        }
        _ => lines,
    };
    let mut shown: Vec<Line> = lines
        .iter()
        .map(|l| Line::styled(format!(" {}", fit_text(l, room)), t.text))
        .collect();
    shown.extend([
        Line::default(),
        Line::styled(
            format!(" {}", fit_text(&retry_line(failure), room)),
            t.muted,
        ),
    ]);
    let height = u16::try_from(shown.len() + 2)
        .unwrap_or(u16::MAX)
        .min(body.height);
    let area = body.centered(Constraint::Length(width), Constraint::Length(height));
    let block = titled_block(title, t);
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    frame.render_widget(Paragraph::new(shown).alignment(Alignment::Left), inner);
}
// --- END FEATURE: failure-screen ---

pub(super) fn draw_fallback(frame: &mut Frame, area: Rect, fallback: &Fallback, t: &Theme) {
    let block = titled_block("You may not list pods in all namespaces", t);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let room = usize::from(inner.width).saturating_sub(2);
    let ns = &fallback.namespace;
    let lines = [
        format!("Kubernetes answered 403 Forbidden: {}", fallback.reason),
        format!("Showing namespace {ns} instead (from your kubeconfig context)."),
        "Missing permission: list + watch on pods, all namespaces (a ClusterRole).".into(),
        "Check it yourself:  kubectl auth can-i list pods --all-namespaces".into(),
    ];
    let lines: Vec<Line> = lines
        .iter()
        .map(|l| Line::styled(format!(" {}", fit_text(l, room)), t.text))
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}
