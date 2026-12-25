use std::collections::HashMap;

use k8s_openapi::api::core::v1::Pod;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Padding, Paragraph};

use super::{fit_text, titled_block};
use crate::app::App;
use crate::drain::{drain_report, node_name};
use crate::k8s::{KindLoaded, PDBS};
use crate::theme::Theme;

const INTRO: &str = "What the reports read. Their tables are not here yet.";
const NAME_WIDTH: usize = 28;

pub(super) fn command(app: &App) -> String {
    let scope = match &app.fallback {
        Some(f) => format!("-n {}", f.namespace),
        None => "-A".into(),
    };
    format!("kubectl get pdb,services,pvc,csr {scope}")
}

// `r` also works on a list that is not installed, but is offered only when something is wrong.
pub(super) fn hints(app: &App) -> &'static [&'static str] {
    use KindLoaded::{NotInstalled, Ready};
    let fine = |s: &Option<KindLoaded<usize>>| matches!(s, None | Some(Ready(_) | NotInstalled));
    if app.reports.counts().iter().all(|(_, state)| fine(state)) {
        &["1-6 tabs", "? help", "q quit"]
    } else {
        &["r try again", "1-6 tabs", "? help", "q quit"]
    }
}

fn state_text(state: Option<KindLoaded<usize>>, t: &Theme) -> (String, Style) {
    match state {
        None => ("◌ loading".into(), t.muted),
        Some(KindLoaded::Ready(n)) => (format!("✓ {n} read"), t.ok),
        Some(KindLoaded::Denied { verb, .. }) => {
            (format!("× denied (403: {verb} + watch)"), t.error)
        }
        Some(KindLoaded::NotInstalled) => ("· not installed".into(), t.muted),
        Some(KindLoaded::LoginExpired) => ("× login expired".into(), t.error),
        Some(KindLoaded::Failed(text)) => (format!("× could not be read ({text})"), t.error),
    }
}

// Never `✓` while a list it depends on is missing.
fn drain_text(app: &App, t: &Theme) -> (String, Style) {
    if app.fallback.is_some() || app.pods_error.is_some() || app.nodes_error.is_some() {
        return ("· cannot tell: pods or nodes not readable".into(), t.muted);
    }
    let budgets = app.reports.pdbs.state(PDBS);
    if !app.pods_listed || !app.nodes_listed || budgets.is_none() {
        return ("◌ loading".into(), t.muted);
    }
    let (pdbs, at_least) = match budgets {
        Some(KindLoaded::Ready(pdbs)) => (pdbs, ""),
        _ => (&[][..], "at least "),
    };
    let mut on: HashMap<Option<&str>, Vec<&Pod>> = HashMap::new();
    for pod in &app.pod_objs {
        on.entry(node_name(pod)).or_default().push(pod);
    }
    let blocked = app.node_objs.iter().filter(|n| {
        let pods = on.get(&n.metadata.name.as_deref()).into_iter().flatten();
        drain_report(n, pods.copied(), pdbs).blocked() > 0
    });
    match (blocked.count(), app.node_objs.len()) {
        (_, 0) => ("· the cluster has no nodes".into(), t.muted),
        (0, _) if !at_least.is_empty() => ("· cannot tell: budgets not readable".into(), t.muted),
        (0, _) => ("✓ nothing blocks a drain of any node".into(), t.ok),
        (n, all) => (
            format!("× nodes not safe to drain now: {at_least}{n} of {all}"),
            t.error,
        ),
    }
}

pub(super) fn draw_analysis(frame: &mut Frame, body: Rect, app: &App) {
    let t = &app.theme;
    let block = titled_block("Analysis", t).padding(Padding::horizontal(1));
    let inner = block.inner(body);
    let room = usize::from(inner.width).saturating_sub(NAME_WIDTH);
    let row = |name: &str, (text, style): (String, Style)| {
        Line::from(vec![
            Span::styled(format!("{name:<NAME_WIDTH$}"), t.text),
            Span::styled(fit_text(&text, room), style),
        ])
    };
    let counts = app.reports.counts().into_iter();
    let rows = counts.map(|(name, state)| row(name, state_text(state, t)));
    let lines: Vec<Line> = [Line::styled(INTRO, t.muted), Line::default()]
        .into_iter()
        .chain(rows)
        .chain([Line::default(), row("Drain safety", drain_text(app, t))])
        .collect();
    frame.render_widget(Paragraph::new(lines).block(block), body);
}
