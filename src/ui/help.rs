use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::text::Line;
use ratatui::widgets::{Clear, Paragraph};

use super::{WIDE, height, title, titled_block};
use crate::app::{
    App, LogView, Report, Subject, Tab, end_reason, entry, selected_subject, table_len,
};
use crate::k8s::{KindId, has_describe, has_yaml};
use crate::theme::Theme;

const WIDTH: u16 = 54;
const KEY_COLUMN: usize = 18;
const BORDERS: u16 = 2;
const NOTE: [&str; 2] = [
    "  k8rs only reads. It never changes your cluster.",
    "  The $ line shows the same view as kubectl.",
];

type Keys = Vec<(&'static str, &'static str)>;

const TABS: (&str, &str) = ("1-6 · Tab", "switch tab");
const MOVE: (&str, &str) = ("j k · ↑ ↓ · g G", "move · first / last row");
const SCROLL: (&str, &str) = ("j k · ↑ ↓ · g G", "scroll · top / bottom");
const CONTEXT: (&str, &str) = ("x", "switch context");
const RETRY: (&str, &str) = ("r", "try again after a failure");
const HELP: (&str, &str) = ("? · q", "help · quit");
const DETAIL: (&str, &str) = ("Enter", "open detail");
const PICK: (&str, &str) = ("Enter", "pick the highlighted name");
const PROTECT: (&str, &str) = ("p", "protect / unprotect");
const CLOSE_POPUP: (&str, &str) = ("Esc", "close popup");
const CLOSE_VIEW: (&str, &str) = ("Esc", "close view");
const CLOSE_OR_CLEAR: (&str, &str) = ("Esc", "close popup / clear filter");
const FILTER: (&str, &str) = ("/", "filter by name");
const NAMESPACE: (&str, &str) = ("n", "pick namespace, or all");
const LOGS: (&str, &str) = ("l", "logs of the selected pod");
const DESCRIBE_YAML: (&str, &str) = ("d · y", "describe · YAML");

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

// The keys of what is open under the popup, in the order `handle_key` gives them out.
fn help(app: &App) -> Help {
    if app.describe.is_some() {
        over(vec![SCROLL, HELP], "In a describe view", vec![CLOSE_VIEW])
    } else if let Some(view) = &app.yaml {
        let hidden = view.doc.as_ref().is_some_and(|d| d.hidden);
        let mut own = vec![CLOSE_VIEW];
        own.extend(hidden.then_some(("v", "show / hide values")));
        over(vec![SCROLL, HELP], "In a YAML view", own)
    } else if let Some(view) = app.log.as_ref().filter(|v| v.picker.is_none()) {
        over(vec![SCROLL, HELP], "In a log view", log_keys(app, view))
    } else if app.drain.open.is_some() {
        let own = vec![("Esc", "back to the nodes")];
        over(vec![MOVE, HELP], "In a node's pods", own)
    } else if app.contexts.is_some() {
        let mut own = vec![PICK];
        own.extend(app.marks.unread.is_none().then_some(PROTECT));
        own.push(CLOSE_POPUP);
        over(vec![MOVE, HELP], "In a picker", own)
    } else if app.log.is_some() || app.picker.is_some() {
        over(vec![MOVE, HELP], "In a picker", vec![PICK, CLOSE_POPUP])
    } else if app.detail {
        over(vec![HELP], "In a popup", popup_keys(app))
    } else {
        let title = format!("On {}", title(app.tab));
        let own = match app.overview {
            Some(_) => tab_keys(app),
            None => vec![],
        };
        let mut everywhere = vec![TABS, MOVE, CONTEXT, RETRY, HELP];
        everywhere.retain(|k| *k != MOVE || has_rows(app));
        over(everywhere, &title, own)
    }
}

fn popup_keys(app: &App) -> Keys {
    match selected_subject(app) {
        Some(Subject::Pod { .. }) => vec![CLOSE_POPUP, LOGS, DESCRIBE_YAML],
        Some(Subject::Node { .. }) => vec![CLOSE_POPUP, DESCRIBE_YAML],
        Some(Subject::Kind { .. }) | None => vec![CLOSE_POPUP],
    }
}

fn has_rows(app: &App) -> bool {
    app.overview.is_some() && table_len(app) > 0
}

fn log_keys(app: &App, view: &LogView) -> Keys {
    let resume = end_reason(app, view).is_some_and(|r| r.can_resume());
    let mut keys = vec![CLOSE_VIEW];
    keys.extend(view.can_follow().then_some(("f", "follow on / off")));
    keys.extend(
        view.can_previous()
            .then_some(("p", "previous run on / off")),
    );
    keys.extend(view.can_pick().then_some(("c", "pick container")));
    keys.extend(view.can_retry().then_some(("r", "try again")));
    keys.extend(resume.then_some(("r", "resume the log")));
    keys
}

fn tab_keys(app: &App) -> Keys {
    let rows = has_rows(app);
    match app.tab {
        Tab::Nodes if rows => vec![DETAIL, CLOSE_POPUP, DESCRIBE_YAML],
        Tab::Problems if rows => vec![DETAIL, CLOSE_POPUP, LOGS, DESCRIBE_YAML],
        Tab::Analysis => {
            let mut keys = vec![("← →", "previous / next report")];
            let pods = rows && app.report == Report::Drain;
            keys.extend(pods.then_some(("Enter", "open the pods of the node")));
            keys
        }
        Tab::Overview | Tab::Nodes | Tab::Problems => vec![],
        Tab::Pods => {
            let mut keys = vec![
                DETAIL,
                CLOSE_OR_CLEAR,
                FILTER,
                NAMESPACE,
                LOGS,
                DESCRIBE_YAML,
            ];
            keys.retain(|k| rows || ![DETAIL, LOGS, DESCRIBE_YAML].contains(k));
            keys
        }
        Tab::Resources => resource_keys(app.resources.kind, rows),
    }
}

fn resource_keys(kind: KindId, rows: bool) -> Keys {
    let (enter, view) = match (has_describe(kind), has_yaml(kind)) {
        _ if !rows => (None, None),
        (true, _) => (Some(("Enter", "open describe")), Some(DESCRIBE_YAML)),
        (false, true) => (Some(("Enter", "open YAML")), Some(("y", "YAML"))),
        _ if kind == KindId::Event => (Some(("Enter", "open the full message")), None),
        _ => (None, None),
    };
    let mut keys = vec![
        ("← →", "previous / next kind"),
        ("Shift+← →", "previous / next group"),
    ];
    keys.extend(enter);
    keys.push(if kind == KindId::Event && rows {
        CLOSE_OR_CLEAR
    } else {
        ("Esc", "clear filter")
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
        lines.extend(NOTE.map(|s| Line::styled(s, t.muted)));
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
