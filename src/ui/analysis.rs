use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Padding, Paragraph};

use super::{fit_text, titled_block};
use crate::app::App;
use crate::k8s::KindLoaded;
use crate::theme::Theme;

const INTRO: &str = "What the reports will read. The reports themselves are not here yet.";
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

pub(super) fn draw_analysis(frame: &mut Frame, body: Rect, app: &App) {
    let t = &app.theme;
    let block = titled_block("Analysis", t).padding(Padding::horizontal(1));
    let inner = block.inner(body);
    let room = usize::from(inner.width).saturating_sub(NAME_WIDTH);
    let rows = app.reports.counts().into_iter().map(|(name, state)| {
        let (text, style) = state_text(state, t);
        Line::from(vec![
            Span::styled(format!("{name:<NAME_WIDTH$}"), t.text),
            Span::styled(fit_text(&text, room), style),
        ])
    });
    let lines: Vec<Line> = [Line::styled(INTRO, t.muted), Line::default()]
        .into_iter()
        .chain(rows)
        .collect();
    frame.render_widget(Paragraph::new(lines).block(block), body);
}
