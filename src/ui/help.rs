use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::text::Line;
use ratatui::widgets::{Clear, Paragraph};

use super::confirm::goes_back;
use super::{WIDE, height, title, titled_block};
use crate::app::{
    App, LogView, Report, Search, Subject, Tab, can_reread, dialog_lets_quit, entry, is_protected,
    kind_failed, object_name, offers_approve, offers_cordon, offers_delete, offers_drain,
    offers_forward, offers_pods_of, offers_previous, offers_restart, offers_run_now, offers_scale,
    offers_shell, offers_suspend, offers_undo, offers_window, offers_writes, selected_subject,
    table_len, takes_undo,
};
use crate::k8s::{KindId, has_describe, has_yaml};
use crate::theme::Theme;

const WIDTH: u16 = 54;
const KEY_COLUMN: usize = 18;
const BORDERS: u16 = 2;
// The rows of the open tab at 80×24, under those of `Everywhere`.
const TAB_ROWS: usize = 9;
const READS: [&str; 2] = [
    "  k8rs only reads. It never changes your cluster.",
    "  The $ line shows the same view as kubectl.",
];
const WRITES: [&str; 2] = [
    "  k8rs changes the cluster only after you confirm.",
    "  Every try is written to the audit log.",
];
const PROTECTED: [&str; 2] = [
    "  Writes are off: this context is protected.",
    "  Any write key asks for its name to turn them on.",
];
const NAME_CLASH: [&str; 2] = [
    "  Writes are off: two files use the same name.",
    "  x shows which. Rename it, or start with one file.",
];

// What stands in the way of a write, as the words in the header.
fn note(app: &App) -> [&'static str; 2] {
    match () {
        () if app.read_only => READS,
        () if app.name_clash => NAME_CLASH,
        () if !offers_writes(app) => READS,
        () if is_protected(app) && !app.writes_on => PROTECTED,
        () => WRITES,
    }
}

type Keys = Vec<(&'static str, &'static str)>;

const TABS: (&str, &str) = ("1-6 · Tab", "switch tab");
const MOVE: (&str, &str) = ("j k · ↑ ↓ · g G", "move · first / last row");
const SCROLL: (&str, &str) = ("j k · ↑ ↓ · g G", "scroll · top / bottom");
const CONTEXT: (&str, &str) = ("x", "switch context");
const CONTEXT_KIND: (&str, &str) = ("x · :", "switch context · go to a kind");
const RETRY_COPY: (&str, &str) = ("r · C", "try again · copy $ line");
const RETRY_COPY_NAME: (&str, &str) = ("r · C · Y", "try again · copy $ line · name");
const COPY: (&str, &str) = ("C", "copy $ line");
const COPY_NAME: (&str, &str) = ("C · Y", "copy $ line · name");
const HELP: (&str, &str) = ("? · q", "help · quit");
const DETAIL: (&str, &str) = ("Enter", "open detail");
const PICK: (&str, &str) = ("Enter", "pick the highlighted name");
const PROTECT: (&str, &str) = ("p", "protect / unprotect");
const ADD_FILE: (&str, &str) = ("A", "add a kubeconfig file");
const FORGET: (&str, &str) = ("D", "take the file off the list");
const FORGET_DIR: (&str, &str) = ("D", "take the directory off the list");
const CLOSE_POPUP: (&str, &str) = ("Esc", "close popup");
const CLOSE_VIEW: (&str, &str) = ("Esc", "close view");
const CLEAR_OR_CLOSE_VIEW: (&str, &str) = ("Esc", "clear search / close view");
const CLOSE_OR_CLEAR: (&str, &str) = ("Esc", "close popup / clear filter");
const CLEAR_OR_BACK: (&str, &str) = ("Esc", "clear filter / back");
const CLEAR_FILTER: (&str, &str) = ("Esc", "clear filter");
const FILTER: (&str, &str) = ("/", "filter by name or label");
const NAMESPACE: (&str, &str) = ("n", "pick namespace, or all");
const FILTER_NAMESPACE: (&str, &str) = ("/ · n", "filter · pick namespace, or all");
const SORT: (&str, &str) = ("b", "sort by restarts or age");
const KIND: (&str, &str) = ("← →", "previous / next kind");
const GROUP: (&str, &str) = ("Shift+← →", "previous / next group");
const KIND_GROUP: (&str, &str) = ("← → · Shift+← →", "kind · group, previous / next");
const PODS: (&str, &str) = ("P", "pods of this object");
const SEARCH: (&str, &str) = ("/", "search");
const MATCHES: (&str, &str) = ("n · N", "next / previous match");
const LOGS: (&str, &str) = ("l", "logs of the selected pod");
const RESTART: (&str, &str) = ("t", "restart");
const RESTART_OWNER: (&str, &str) = ("t", "restart its owner");
const WRITES_KEYS: (&str, &str) = ("t · s", "restart · scale");
const WRITES_OWNER: (&str, &str) = ("t · s", "restart · scale its owner");
const EDIT: (&str, &str) = ("m", "edit, shows hidden values");
const EDIT_OWNER: (&str, &str) = ("m", "edit owner, shows hidden values");
const UNDO: (&str, &str) = ("u", "go back to the previous version");
const DELETE: (&str, &str) = ("Delete", "delete the pod");
const CORDON: (&str, &str) = ("o", "cordon");
const UNCORDON: (&str, &str) = ("o", "uncordon");
const DRAIN: (&str, &str) = ("i", "drain");
const SUSPEND_RUN: (&str, &str) = ("z · h", "suspend · run now");
const RESUME_RUN: (&str, &str) = ("z · h", "resume · run now");
const APPROVE: (&str, &str) = ("a", "approve the request");
const STAMPS: (&str, &str) = ("T", "time stamps");
const WINDOW: (&str, &str) = ("S", "time window");
const STAMPS_WINDOW: (&str, &str) = ("T · S", "time stamps · time window");
const SHELL: (&str, &str) = ("e", "shell");
const FORWARD: (&str, &str) = ("w", "forward a port");
const INTO_POD: (&str, &str) = ("e · w", "shell · forward a port");
const DESCRIBE_YAML: (&str, &str) = ("d · y", "describe · YAML");
const READ_POD: (&str, &str) = ("l · d · y", "logs · describe · YAML");

struct Help {
    everywhere: Keys,
    title: String,
    own: Keys,
}

fn over(everywhere: Keys, title: &str, own: Keys) -> Help {
    Help {
        everywhere,
        title: title.into(),
        own,
    }
}

fn help(app: &App) -> Help {
    let mut help = open_keys(app);
    let named = object_name(app).is_some();
    if let Some(retry) = help.everywhere.iter_mut().find(|k| **k == RETRY_COPY) {
        *retry = if named { RETRY_COPY_NAME } else { RETRY_COPY };
    } else if dialog_lets_quit(app) {
        let at = help.everywhere.len().saturating_sub(1);
        let copy = if named { COPY_NAME } else { COPY };
        help.everywhere.insert(at, copy);
    }
    help
}

// The keys of what is open under the popup, in the order `handle_key` gives them out.
fn open_keys(app: &App) -> Help {
    if let Some(c) = &app.confirm {
        let enter = c.can_confirm().then_some(("Enter", c.op.verb()));
        let esc = match c.can_cancel() {
            true if goes_back(c) => "back",
            true => "cancel",
            false => "close",
        };
        let own = enter.into_iter().chain([("Esc", esc)]).collect();
        over(vec![HELP], "In a dialog", own)
    } else if app.forward_stop.is_some() {
        let own = vec![("Enter", "stop"), ("Esc", "keep it")];
        over(vec![HELP], "In a dialog", own)
    } else if app.scale.is_some() {
        over(vec![HELP], "In a dialog", vec![("Esc", "close")])
    } else if app.shell_pick.is_some() {
        over(vec![MOVE, HELP], "In a picker", vec![PICK, CLOSE_POPUP])
    } else if let Some(view) = &app.describe {
        let mut own = vec![close_key(&view.search)];
        own.extend(search_keys(&view.search, view.object.is_some()));
        over(vec![SCROLL, HELP], "In a describe view", own)
    } else if let Some(view) = &app.yaml {
        let hidden = view.doc.as_ref().is_some_and(|d| d.hidden);
        let mut own = vec![close_key(&view.search)];
        own.extend(hidden.then_some(("v", "show / hide values")));
        own.extend(search_keys(&view.search, !view.lines().is_empty()));
        over(vec![SCROLL, HELP], "In a YAML view", own)
    } else if let Some(view) = app.log.as_ref().filter(|v| v.picker.is_none()) {
        over(vec![SCROLL, HELP], "In a log view", log_keys(app, view))
    } else if app.drain.open.is_some() {
        let own = vec![("Esc", "back to the nodes")];
        over(vec![MOVE, HELP], "In a node's pods", own)
    } else if let Some(p) = &app.contexts {
        let picks = !p.has_problem();
        let added = p.names.get(p.at).filter(|n| n.listed.is_some());
        let protects = picks && app.marks.unread.is_none();
        let mut own: Vec<_> = picks.then_some(PICK).into_iter().collect();
        own.extend(protects.then_some(PROTECT));
        own.extend(p.can_add().then_some(ADD_FILE));
        own.extend(added.map(|n| if n.is_of_dir() { FORGET_DIR } else { FORGET }));
        own.push(CLOSE_POPUP);
        over(vec![MOVE, HELP], "In a picker", own)
    } else if app.log.is_some() || app.picker.is_some() {
        over(vec![MOVE, HELP], "In a picker", vec![PICK, CLOSE_POPUP])
    } else if app.detail {
        over(vec![HELP], "In a popup", popup_keys(app))
    } else {
        help_of_tab(app)
    }
}

fn help_of_tab(app: &App) -> Help {
    let title = format!("On {}", title(app.tab));
    let own = match app.overview {
        Some(_) => tab_keys(app),
        None => vec![],
    };
    let context = app.overview.as_ref().map_or(CONTEXT, |_| CONTEXT_KIND);
    let mut everywhere = vec![TABS, MOVE, context, RETRY_COPY, HELP];
    everywhere.retain(|k| *k != MOVE || has_rows(app));
    over(everywhere, &title, own)
}

// The first `Esc` only clears a search.
fn close_key(search: &Search) -> (&'static str, &'static str) {
    if search.text.is_empty() {
        CLOSE_VIEW
    } else {
        CLEAR_OR_CLOSE_VIEW
    }
}

fn search_keys(
    search: &Search,
    has_text: bool,
) -> impl Iterator<Item = (&'static str, &'static str)> {
    let matches = (!search.text.is_empty()).then_some(MATCHES);
    has_text.then_some(SEARCH).into_iter().chain(matches)
}

// A DaemonSet has no number to set.
fn write_keys(
    app: &App,
    restart: (&'static str, &'static str),
    both: (&'static str, &'static str),
) -> Option<(&'static str, &'static str)> {
    let keys = if offers_scale(app) { both } else { restart };
    offers_restart(app).then_some(keys)
}

fn into_pod_key(app: &App) -> Option<(&'static str, &'static str)> {
    match (offers_shell(app), offers_forward(app)) {
        (true, true) => Some(INTO_POD),
        (true, false) => Some(SHELL),
        (false, true) => Some(FORWARD),
        (false, false) => None,
    }
}

fn cordon_key(app: &App) -> Option<(&'static str, &'static str)> {
    offers_cordon(app).map(|cordon| if cordon { CORDON } else { UNCORDON })
}

fn cronjob_keys(app: &App) -> Option<(&'static str, &'static str)> {
    let suspend = offers_suspend(app).filter(|_| offers_run_now(app))?;
    Some(if suspend { SUSPEND_RUN } else { RESUME_RUN })
}

fn popup_keys(app: &App) -> Keys {
    match selected_subject(app) {
        Some(Subject::Pod { .. }) => {
            let mut keys = vec![CLOSE_POPUP, LOGS, DESCRIBE_YAML];
            keys.extend(into_pod_key(app));
            keys.extend(write_keys(app, RESTART_OWNER, WRITES_OWNER));
            keys.extend(offers_restart(app).then_some(EDIT_OWNER));
            keys.extend(offers_undo(app).then_some(UNDO));
            keys.extend(offers_delete(app).then_some(DELETE));
            keys
        }
        Some(Subject::Node { .. }) => {
            let mut keys = vec![CLOSE_POPUP, DESCRIBE_YAML];
            keys.extend(cordon_key(app));
            keys.extend(offers_drain(app).then_some(DRAIN));
            keys
        }
        Some(Subject::Kind { .. }) | None => vec![CLOSE_POPUP],
    }
}

fn has_rows(app: &App) -> bool {
    let failed = app.tab == Tab::Resources && kind_failed(&app.resources);
    app.overview.is_some() && !failed && table_len(app) > 0
}

fn line_keys(app: &App, view: &LogView) -> Option<(&'static str, &'static str)> {
    match (view.has_lines(), offers_window(app, view)) {
        (true, true) => Some(STAMPS_WINDOW),
        (true, false) => Some(STAMPS),
        (false, true) => Some(WINDOW),
        (false, false) => None,
    }
}

fn log_keys(app: &App, view: &LogView) -> Keys {
    let resume = can_reread(app, view) && !view.can_retry();
    let mut keys = vec![close_key(&view.search)];
    keys.extend(search_keys(&view.search, view.has_lines()));
    keys.extend(view.can_follow().then_some(("f", "follow on / off")));
    keys.extend(offers_previous(app, view).then_some(("p", "previous run on / off")));
    keys.extend(line_keys(app, view));
    keys.extend(view.can_pick().then_some(("c", "pick container")));
    keys.extend(view.can_retry().then_some(("r", "try again")));
    keys.extend(resume.then_some(("r", "resume the log")));
    keys
}

fn pod_keys(app: &App, rows: bool) -> Keys {
    let of_object = app.pods_of.is_some();
    let esc = if of_object {
        CLEAR_OR_BACK
    } else {
        CLOSE_OR_CLEAR
    };
    let mut keys = vec![DETAIL, esc, FILTER];
    keys.extend((!of_object).then_some(NAMESPACE));
    keys.extend(rows.then_some(SORT));
    keys.extend([LOGS, DESCRIBE_YAML]);
    keys.extend(into_pod_key(app));
    keys.extend((rows && offers_writes(app)).then_some(WRITES_OWNER));
    keys.extend((rows && offers_writes(app)).then_some(EDIT_OWNER));
    keys.extend(offers_delete(app).then_some(DELETE));
    keys.retain(|k| rows || ![DETAIL, LOGS, DESCRIBE_YAML].contains(k));
    in_room(keys)
}

fn tab_keys(app: &App) -> Keys {
    let rows = has_rows(app);
    match app.tab {
        Tab::Nodes if rows => {
            let mut keys = vec![DETAIL, CLOSE_OR_CLEAR, FILTER, DESCRIBE_YAML];
            keys.extend(offers_pods_of(app).then_some(PODS));
            keys.extend(cordon_key(app));
            keys.extend(offers_drain(app).then_some(DRAIN));
            keys
        }
        Tab::Nodes if !app.node_filter.is_empty() => vec![CLEAR_FILTER, FILTER],
        Tab::Problems if rows => {
            let subject = selected_subject(app);
            let is_pod = matches!(subject, Some(Subject::Pod { .. }));
            let mut keys = vec![DETAIL, CLOSE_POPUP];
            keys.extend(is_pod.then_some(LOGS));
            keys.extend(subject.map(|_| DESCRIBE_YAML));
            keys.extend(into_pod_key(app));
            keys.extend(offers_writes(app).then_some(WRITES_OWNER));
            keys.extend(offers_writes(app).then_some(EDIT_OWNER));
            keys.extend(takes_undo(app).then_some(UNDO));
            keys.extend(offers_delete(app).then_some(DELETE));
            keys
        }
        Tab::Analysis => {
            let mut keys = vec![("← →", "previous / next report")];
            let pods = rows && app.report == Report::Drain;
            keys.extend(pods.then_some(("Enter", "open the pods of the node")));
            keys.extend(offers_approve(app).then_some(APPROVE));
            keys
        }
        Tab::Overview | Tab::Nodes | Tab::Problems => vec![],
        Tab::Pods => pod_keys(app, rows),
        Tab::Resources => {
            let mut keys = resource_keys(app.resources.kind, rows);
            keys.retain(|k| *k != FILTER || !kind_failed(&app.resources));
            keys.extend(offers_pods_of(app).then_some(PODS));
            keys.extend(write_keys(app, RESTART, WRITES_KEYS));
            keys.extend(offers_undo(app).then_some(UNDO));
            keys.extend(offers_restart(app).then_some(EDIT));
            keys.extend(cronjob_keys(app));
            in_room(keys)
        }
    }
}

// Two rows become one, then the next two, when a terminal of 80×24 would cut the last.
fn in_room(mut keys: Keys) -> Keys {
    let joined = [
        (FILTER, NAMESPACE, FILTER_NAMESPACE),
        (KIND, GROUP, KIND_GROUP),
        (LOGS, DESCRIBE_YAML, READ_POD),
    ];
    for (first, second, both) in joined {
        if keys.len() > TAB_ROWS && [first, second].iter().all(|k| keys.contains(k)) {
            keys.retain(|k| *k != second);
            keys.iter_mut()
                .filter(|k| **k == first)
                .for_each(|k| *k = both);
        }
    }
    keys
}

fn resource_keys(kind: KindId, rows: bool) -> Keys {
    let (enter, view) = match (has_describe(kind), has_yaml(kind)) {
        _ if !rows => (None, None),
        (true, _) => (Some(("Enter", "open describe")), Some(DESCRIBE_YAML)),
        (false, true) => (Some(("Enter", "open YAML")), Some(("y", "YAML"))),
        _ if kind == KindId::Event => (Some(("Enter", "open the full message")), None),
        _ => (None, None),
    };
    let mut keys = vec![KIND, GROUP];
    keys.extend(enter);
    keys.push(if kind == KindId::Event && rows {
        CLOSE_OR_CLEAR
    } else {
        CLEAR_FILTER
    });
    keys.push(FILTER);
    keys.extend(entry(kind).namespaced.then_some(NAMESPACE));
    keys.extend(view);
    keys
}

fn lines(app: &App, roomy: bool) -> Vec<Line<'static>> {
    let t = &app.theme;
    let help = help(app);
    let blank = || roomy.then(Line::default);
    let mut lines: Vec<Line> = blank().into_iter().collect();
    lines.extend(group("Everywhere", &help.everywhere, t));
    lines.extend(blank());
    if !help.own.is_empty() {
        lines.extend(group(&help.title, &help.own, t));
        lines.extend(blank());
    }
    if roomy {
        lines.extend(note(app).map(|s| Line::styled(s, t.muted)));
        lines.push(Line::default());
    }
    lines
}

fn group(title: &str, keys: &[(&str, &str)], t: &Theme) -> Vec<Line<'static>> {
    let keys = keys
        .iter()
        .map(|(key, what)| Line::styled(format!("  {key:<KEY_COLUMN$}{what}"), t.text));
    std::iter::once(Line::styled(format!("  {title}"), t.accent))
        .chain(keys)
        .collect()
}

// The blank lines and the note are the first to go: no key is ever cut.
pub(super) fn draw_help(frame: &mut Frame, body: Rect, app: &App) {
    let t = &app.theme;
    let framed = |lines: &[Line]| height(lines).saturating_add(BORDERS);
    let shown = Some(lines(app, true))
        .filter(|l| body.width >= WIDE && framed(l) <= body.height)
        .unwrap_or_else(|| lines(app, false));
    let area = body.centered(
        Constraint::Length(WIDTH),
        Constraint::Length(framed(&shown)),
    );
    frame.render_widget(Clear, area);
    let popup = Paragraph::new(shown)
        .style(t.popup)
        .block(titled_block("Keys", t).style(t.popup));
    frame.render_widget(popup, area);
}
