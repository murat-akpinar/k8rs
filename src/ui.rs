use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Tabs, Wrap};

use crate::app::{App, TABS, Tab};
use crate::certs::{KubeCert, Level, level};
use crate::k8s::Overview;
use crate::theme::Theme;

const MIN_WIDTH: u16 = 80;
const MIN_HEIGHT: u16 = 24;
const WIDE: u16 = 120;
const HELP_WIDTH: u16 = 52;
const HELP_KEY_COLUMN: usize = 16;
const PARITY: &str = "kubectl parity";
const PLACEHOLDER_HEIGHT: u16 = 6;

const HELP_KEYS: [(&str, &str); 10] = [
    ("1 2 3 · Tab", "switch tab"),
    ("j k · ↑ ↓", "move selection"),
    ("g G", "first / last row"),
    ("Enter", "open detail"),
    ("Esc", "close popup / clear filter"),
    ("/", "filter by name"),
    ("n", "pick namespace (or all)"),
    ("r", "retry now (when disconnected)"),
    ("?", "this help"),
    ("q", "quit"),
];

fn title(tab: Tab) -> &'static str {
    match tab {
        Tab::Overview => "Overview",
        Tab::Nodes => "Nodes",
        Tab::Pods => "Pods",
    }
}

fn command(tab: Tab) -> &'static str {
    match tab {
        Tab::Overview => "kubectl cluster-info && kubectl get nodes && kubectl get pods -A",
        Tab::Nodes => "kubectl get nodes -o wide",
        Tab::Pods => "kubectl get pods -A",
    }
}

fn inset(area: Rect) -> Rect {
    area.inner(Margin::new(1, 0))
}

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        return too_small(frame, area, &app.theme);
    }
    let [header, tabs, top_rule, body, bottom_rule, dollar, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let t = &app.theme;
    draw_header(frame, header, app.overview.as_ref(), t);
    draw_tabs(frame, tabs, app);
    let rule = Block::new().borders(Borders::TOP).border_style(t.border);
    frame.render_widget(&rule, top_rule);
    frame.render_widget(&rule, bottom_rule);
    draw_placeholder(frame, body, app, t);
    if app.help {
        draw_help(frame, body, t);
    }
    draw_command(frame, dollar, command(app.tab), t);
    draw_keys(frame, keys, app.help, t);
}

fn cluster_spans<'a>(o: &'a Overview, wide: bool, t: &Theme) -> Vec<Span<'a>> {
    if wide {
        vec![
            Span::styled(" context ", t.muted),
            Span::styled(o.context.as_str(), t.text),
            Span::styled("  cluster ", t.muted),
            Span::styled(o.server.as_str(), t.text),
            Span::styled("  kubernetes ", t.muted),
            Span::styled(o.k8s_version.as_str(), t.text),
        ]
    } else {
        vec![
            Span::styled(" ", t.text),
            Span::styled(o.context.as_str(), t.text),
            Span::styled(" · ", t.muted),
            Span::styled(o.k8s_version.as_str(), t.text),
        ]
    }
}

fn draw_header(frame: &mut Frame, area: Rect, overview: Option<&Overview>, t: &Theme) {
    let area = inset(area);
    let mut name = vec![
        Span::styled("⬢ k8rs", t.accent),
        Span::styled(" │", t.border),
    ];
    let state = match overview {
        Some(o) => {
            name.extend(cluster_spans(o, area.width + 2 >= WIDE, t));
            Span::styled("● connected", t.ok)
        }
        None => Span::styled("○ not connected yet", t.muted),
    };
    frame.render_widget(Line::from(state).right_aligned(), area);
    frame.render_widget(Line::from(name), area);
}

fn draw_tabs(frame: &mut Frame, area: Rect, app: &App) {
    let selected = TABS.iter().position(|&tab| tab == app.tab);
    let titles = TABS
        .iter()
        .enumerate()
        .map(|(i, &tab)| format!(" {} {} ", i + 1, title(tab)));
    let tabs = Tabs::new(titles)
        .select(selected)
        .padding("", "")
        .divider(" ")
        .style(app.theme.text)
        .highlight_style(app.theme.tab_selected);
    frame.render_widget(tabs, inset(area));
}

fn titled_block<'a>(name: &'a str, t: &Theme) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(t.border)
        .title(Line::from(vec![
            Span::styled("─ ", t.border),
            Span::styled(name, t.text),
            Span::styled(" ", t.border),
        ]))
}

// TODO: Overview tab box replaces this line with the cards of docs/screens.md.
fn summary(o: &Overview) -> String {
    let c = &o.counts;
    let total: usize = c.pods_by_phase.values().sum();
    let phases: Vec<String> = c
        .pods_by_phase
        .iter()
        .map(|(p, n)| format!("{p} {n}"))
        .collect();
    let created = o
        .created
        .as_ref()
        .map_or("unknown".into(), |t| t.0.to_string());
    format!(
        "nodes {}/{} ready · pods {total} ({}) · created {created}",
        c.nodes_ready,
        c.nodes_total,
        phases.join(", ")
    )
}

fn level_style(level: Level, t: &Theme) -> Style {
    match level {
        Level::Ok => t.ok,
        Level::Warn => t.warn,
        Level::Error => t.error,
    }
}

fn days_text(days_left: i64) -> String {
    if days_left < 0 {
        "expired".into()
    } else {
        format!("{days_left} days left")
    }
}

fn cert_line(cert: &KubeCert, t: &Theme) -> Line<'static> {
    let name = Span::styled(format!("{}  ", cert.name), t.text);
    match &cert.info {
        Ok(info) => Line::from(vec![
            name,
            Span::styled(
                days_text(info.days_left),
                level_style(level(info.days_left), t),
            ),
            Span::styled(
                format!(
                    " · {} to {} · {}",
                    info.not_before.strftime("%Y-%m-%d"),
                    info.not_after.strftime("%Y-%m-%d"),
                    info.subject
                ),
                t.muted,
            ),
        ]),
        Err(e) => Line::from(vec![name, Span::styled(e.clone(), t.error)]),
    }
}

fn draw_placeholder(frame: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let block = titled_block(title(app.tab), t);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let text = match (&app.overview, app.tab) {
        (Some(o), Tab::Overview) => {
            let certs = o.certs.iter().map(|c| cert_line(c, t));
            Paragraph::new(
                [Line::styled(summary(o), t.text)]
                    .into_iter()
                    .chain(certs)
                    .collect::<Vec<_>>(),
            )
        }
        _ => Paragraph::new("This tab fills in once k8rs connects to the cluster.").style(t.muted),
    };
    frame.render_widget(
        text.alignment(Alignment::Center).wrap(Wrap { trim: true }),
        inner.centered_vertically(Constraint::Length(PLACEHOLDER_HEIGHT)),
    );
}

fn help_lines(wide: bool, t: &Theme) -> Vec<Line<'static>> {
    let keys = HELP_KEYS
        .iter()
        .map(|(key, what)| Line::styled(format!("  {key:<HELP_KEY_COLUMN$}{what}"), t.text));
    let note = [
        "  k8rs only reads. It never changes your cluster.",
        "  The $ line shows the same view as kubectl.",
    ]
    .map(|s| Line::styled(s, t.muted));
    let mut lines: Vec<Line> = keys.chain([Line::default()]).chain(note).collect();
    if wide {
        lines.insert(0, Line::default());
        lines.push(Line::default());
    }
    lines
}

fn height(lines: &[Line]) -> u16 {
    u16::try_from(lines.len()).unwrap_or(u16::MAX)
}

fn draw_help(frame: &mut Frame, body: Rect, t: &Theme) {
    let lines = help_lines(body.width >= WIDE, t);
    let height = height(&lines).saturating_add(2);
    let area = body.centered(Constraint::Length(HELP_WIDTH), Constraint::Length(height));
    frame.render_widget(Clear, area);
    let popup = Paragraph::new(lines)
        .style(t.popup)
        .block(titled_block("Keys", t).style(t.popup));
    frame.render_widget(popup, area);
}

fn draw_command(frame: &mut Frame, area: Rect, cmd: &str, t: &Theme) {
    let area = inset(area);
    let line = Line::from(vec![Span::styled("$ ", t.muted), Span::styled(cmd, t.text)]);
    frame.render_widget(&line, area);
    if line.width() + 1 + PARITY.len() <= usize::from(area.width) {
        frame.render_widget(
            Line::from(Span::styled(PARITY, t.muted)).right_aligned(),
            area,
        );
    }
}

fn draw_keys(frame: &mut Frame, area: Rect, help: bool, t: &Theme) {
    let hints: &[&str] = if help {
        &["? close help", "q quit"]
    } else {
        &["1-3 tabs", "? help", "q quit"]
    };
    let sep = if area.width >= WIDE { "   " } else { "  " };
    let text = format!(" {}", hints.join(sep));
    frame.render_widget(Line::styled(text, t.muted), inset(area));
}

// --- START FEATURE: too-small-screen ---
// Below 80×24 the frame would break, so only this message is drawn; it redraws on resize.
fn too_small(frame: &mut Frame, area: Rect, t: &Theme) {
    let lines = vec![
        Line::styled("Terminal too small", t.warn),
        Line::default(),
        Line::styled(
            format!("k8rs needs at least {MIN_WIDTH} × {MIN_HEIGHT}"),
            t.text,
        ),
        Line::styled(format!("now: {} × {}", area.width, area.height), t.muted),
        Line::default(),
        Line::styled("make the window bigger, or", t.muted),
        Line::from(vec![
            Span::styled("q", t.accent),
            Span::styled("  quit", t.muted),
        ]),
    ];
    let height = height(&lines);
    let text = Paragraph::new(lines).alignment(Alignment::Center);
    frame.render_widget(text, area.centered_vertically(Constraint::Length(height)));
}
// --- END FEATURE: too-small-screen ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Flavour, theme};
    use ratatui::{Terminal, backend::TestBackend};

    fn screen(width: u16, height: u16, app: &App) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    #[test]
    fn draws_the_frame_rows_at_the_minimum_size() {
        let rows = screen(80, 24, &App::new(theme(Flavour::Mocha, true)));
        assert!(rows[0].starts_with(" ⬢ k8rs │"));
        assert!(rows[0].ends_with("○ not connected yet "));
        assert!(rows[1].starts_with("  1 Overview   2 Nodes   3 Pods"));
        assert!(rows[2].chars().all(|c| c == '─'));
        assert!(rows[3].starts_with("╭─ Overview ─"));
        assert!(rows[21].chars().all(|c| c == '─'));
        assert_eq!(
            rows[22].trim_end(),
            " $ kubectl cluster-info && kubectl get nodes && kubectl get pods -A"
        );
        assert_eq!(rows[23].trim_end(), "  1-3 tabs  ? help  q quit");
    }

    fn connected() -> App {
        let mut app = App::new(theme(Flavour::Mocha, true));
        app.overview = Some(Overview {
            context: "kind-k8rs".into(),
            server: "https://127.0.0.1:34263".into(),
            k8s_version: "v1.37.0".into(),
            counts: Default::default(),
            created: None,
            certs: vec![],
        });
        app
    }

    #[test]
    fn header_shows_the_cluster_at_both_widths() {
        let wide = screen(120, 36, &connected());
        assert!(wide[0].starts_with(
            " ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:34263  kubernetes v1.37.0 "
        ));
        assert!(wide[0].ends_with("● connected "));
        let narrow = screen(80, 24, &connected());
        assert!(narrow[0].starts_with(" ⬢ k8rs │ kind-k8rs · v1.37.0 "));
        assert!(narrow[0].ends_with("● connected "));
    }

    #[test]
    fn summary_counts_nodes_and_pods_by_phase() {
        let mut app = connected();
        let o = app.overview.as_mut().unwrap();
        o.counts.nodes_ready = 1;
        o.counts.nodes_total = 2;
        o.counts.pods_by_phase = [("Pending".to_owned(), 1), ("Running".to_owned(), 3)].into();
        assert_eq!(
            summary(o),
            "nodes 1/2 ready · pods 4 (Pending 1, Running 3) · created unknown"
        );
    }

    #[test]
    fn cert_line_shows_days_dates_and_errors() {
        use crate::certs::CertInfo;
        use k8s_openapi::jiff::Timestamp;
        let t = theme(Flavour::Mocha, true);
        let cert = |days_left| KubeCert {
            name: "Cluster CA",
            info: Ok(CertInfo {
                subject: "CN=kubernetes".into(),
                not_before: Timestamp::UNIX_EPOCH,
                not_after: Timestamp::UNIX_EPOCH,
                days_left,
            }),
        };
        let text = |c: &KubeCert| cert_line(c, &t).to_string();
        assert_eq!(
            text(&cert(365)),
            "Cluster CA  365 days left · 1970-01-01 to 1970-01-01 · CN=kubernetes"
        );
        assert!(text(&cert(-1)).starts_with("Cluster CA  expired · "));
        assert_eq!(cert_line(&cert(7), &t).spans[1].style, t.error);
        let broken = KubeCert {
            name: "Client certificate",
            info: Err("not an X.509 certificate".into()),
        };
        assert_eq!(
            text(&broken),
            "Client certificate  not an X.509 certificate"
        );
    }

    #[test]
    fn shows_kubectl_parity_when_the_command_fits() {
        let mut app = App::new(theme(Flavour::Mocha, true));
        app.tab = Tab::Pods;
        let rows = screen(80, 24, &app);
        assert!(rows[22].trim_end().ends_with(PARITY));
    }

    #[test]
    fn help_popup_draws_keys_note_and_footer_at_both_widths() {
        let mut app = App::new(theme(Flavour::Mocha, true));
        app.help = true;
        let narrow = screen(80, 24, &app);
        let wide = screen(120, 36, &app);
        for rows in [&narrow, &wide] {
            assert!(rows.iter().any(|r| r.contains("╭─ Keys")));
            assert!(rows.iter().any(|r| r.contains("k8rs only reads")));
        }
        assert_eq!(narrow[23].trim_end(), "  ? close help  q quit");
        assert_eq!(wide[35].trim_end(), "  ? close help   q quit");
    }

    #[test]
    fn wide_help_adds_a_blank_first_and_last_line() {
        let t = theme(Flavour::Mocha, true);
        let narrow = help_lines(false, &t);
        let wide = help_lines(true, &t);
        assert_eq!(wide.len(), narrow.len() + 2);
        assert_eq!(wide[0].width(), 0);
        assert_eq!(wide[wide.len() - 1].width(), 0);
        assert_eq!(wide[1..wide.len() - 1], narrow[..]);
    }

    #[test]
    fn shows_terminal_too_small_below_80_by_24() {
        let rows = screen(50, 12, &App::new(theme(Flavour::Mocha, true)));
        let trimmed: Vec<&str> = rows.iter().map(|r| r.trim()).collect();
        assert!(trimmed.contains(&"Terminal too small"));
        assert!(trimmed.contains(&"now: 50 × 12"));
        assert!(
            screen(79, 24, &App::new(theme(Flavour::Mocha, true)))
                .iter()
                .any(|r| r.contains("Terminal too small"))
        );
    }
}
