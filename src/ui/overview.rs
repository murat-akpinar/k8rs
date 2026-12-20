use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{LineGauge, Padding, Paragraph};

use super::problems::{status_why, style, symbol, target};
use super::{fit_text, titled_block};
use crate::app::{App, running_pods};
use crate::certs::{CertKind, KubeCert, Level, level, share_left};
use crate::k8s::{Overview, PodGroups};
use crate::rules::{Finding, overview_findings};
use crate::theme::Theme;
use k8s_openapi::jiff::Timestamp;

const SECONDS_PER_DAY: i64 = 86_400;
const BLOCK_GAP: u16 = 2;
const TOP_ROWS_WIDE: u16 = 11;
const TOP_ROWS_NARROW: u16 = 8;
// Borders plus wide padding: the same for the certificates and the attention block.
const WIDE_BLOCK_CHROME: u16 = 4;
const ATTENTION_MIN_ROWS: u16 = 3;
const LABEL_WIDE: usize = 14;
const LABEL_NARROW: usize = 12;
const NODE_GAUGE_WIDE: u16 = 24;
const NODE_GAUGE_NARROW: u16 = 10;
const GROUP_LABEL: usize = 11;
// Room right of the longest bar: a space, the count and some air, as in the mockup.
const BAR_RESERVE: usize = 7;
const BAR: &str = "▇";
const CERT_LABEL_WIDE: usize = 20;
const CERT_LABEL_NARROW: usize = 13;
const CERT_DAYS_WIDE: usize = 17;
const CERT_DAYS_NARROW: usize = 16;
const DATE: &str = "%Y-%m-%d";
const NAME_CAP_WIDE: usize = 30;
const NAME_CAP_NARROW: usize = 20;
const MARK_GAP: usize = 2;
const MORE_ROWS: usize = 1;
const FOOTER_ROWS: usize = 2;

// The theme plus the mockup geometry that differs between 120 and 80 columns.
#[derive(Clone, Copy)]
struct Look<'a> {
    wide: bool,
    t: &'a Theme,
}

impl Look<'_> {
    fn padding(self) -> Padding {
        if self.wide {
            Padding::new(2, 2, 1, 1)
        } else {
            Padding::horizontal(1)
        }
    }

    fn label(self) -> usize {
        if self.wide { LABEL_WIDE } else { LABEL_NARROW }
    }
}

fn wide_look(area: Rect, certs: usize) -> bool {
    let cert_rows = u16::try_from(certs.max(1)).unwrap_or(u16::MAX);
    let used = TOP_ROWS_WIDE
        .saturating_add(1)
        .saturating_add(cert_rows)
        .saturating_add(WIDE_BLOCK_CHROME * 2);
    area.width >= super::WIDE && area.height.saturating_sub(used) >= ATTENTION_MIN_ROWS
}

pub(super) fn draw_overview(frame: &mut Frame, area: Rect, app: &App, o: &Overview) {
    let t = &app.theme;
    let look = Look {
        wide: wide_look(area, o.certs.len()),
        t,
    };
    let area = if look.wide { super::inset(area) } else { area };
    let (top_rows, gap) = if look.wide {
        (TOP_ROWS_WIDE, 1)
    } else {
        (TOP_ROWS_NARROW, 0)
    };
    let cert_rows = u16::try_from(o.certs.len().max(1)).unwrap_or(u16::MAX);
    let cert_rows = cert_rows.saturating_add(look.padding().top * 2 + 2);
    let [top, _, certs, attention] = Layout::vertical([
        Constraint::Length(top_rows),
        Constraint::Length(gap),
        Constraint::Length(cert_rows),
        Constraint::Min(0),
    ])
    .areas(area);
    let [left, right] = Layout::horizontal([Constraint::Fill(1); 2])
        .spacing(BLOCK_GAP)
        .areas(top);
    draw_cluster(frame, left, o, app.now, look);
    draw_pods(frame, right, &o.counts.pods, look);
    draw_certs(frame, certs, o, app.now, look);
    draw_attention(frame, attention, app, look);
}

fn age_text(created: Timestamp, now: Timestamp) -> String {
    match (now.as_second() - created.as_second()).div_euclid(SECONDS_PER_DAY) {
        ..=0 => "today".into(),
        1 => "1 day ago".into(),
        days => format!("{days} days ago"),
    }
}

fn created_text(o: &Overview, now: Timestamp, look: Look) -> String {
    let Some(created) = o.created else {
        return "unknown".into();
    };
    let gap = if look.wide { "  " } else { " " };
    let date = created.strftime(DATE);
    format!("{date}{gap}({})", age_text(created, now))
}

fn namespaces_text(namespaces: &Result<Vec<String>, String>) -> String {
    match namespaces {
        Ok(names) => names.len().to_string(),
        Err(e) => format!("unknown: {e}"),
    }
}

fn key_value(label: &str, value: String, width: usize, look: Look) -> Line<'static> {
    let t = look.t;
    let label_width = look.label();
    Line::from(vec![
        Span::styled(format!("{label:<label_width$}"), t.muted),
        Span::styled(fit_text(&value, width.saturating_sub(label_width)), t.text),
    ])
}

fn draw_cluster(frame: &mut Frame, area: Rect, o: &Overview, now: Timestamp, look: Look) {
    let t = look.t;
    let block = titled_block("Cluster", t).padding(look.padding());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let width = usize::from(inner.width);
    let api = if look.wide { "API server" } else { "API" };
    let rows = [
        ("Context", o.context.clone()),
        (api, o.server.clone()),
        ("Kubernetes", o.k8s_version.clone()),
        ("Created", created_text(o, now, look)),
        ("Namespaces", namespaces_text(&o.namespaces)),
    ];
    let lines: Vec<Line> = rows
        .into_iter()
        .map(|(label, value)| key_value(label, value, width, look))
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
    let gauge_row = Rect {
        y: inner.bottom().saturating_sub(1),
        height: 1,
        ..inner
    };
    draw_nodes_ready(
        frame,
        gauge_row,
        o.counts.nodes_ready,
        o.counts.nodes_total,
        look,
    );
}

fn nodes_style(ready: usize, total: usize, t: &Theme) -> Style {
    match ready {
        0 => t.error,
        r if r == total => t.ok,
        _ => t.warn,
    }
}

fn nodes_text(ready: usize, total: usize, look: Look) -> String {
    if !look.wide {
        return format!(" {ready}/{total}");
    }
    let percent = (ready * 100).checked_div(total).unwrap_or(0);
    format!("  {ready} / {total}  {percent}%")
}

fn draw_nodes_ready(frame: &mut Frame, area: Rect, ready: usize, total: usize, look: Look) {
    let t = look.t;
    let gauge_width = if look.wide {
        NODE_GAUGE_WIDE
    } else {
        NODE_GAUGE_NARROW
    };
    let label_width = u16::try_from(look.label()).unwrap_or(u16::MAX);
    let [gauge, text] = Layout::horizontal([
        Constraint::Length(label_width + gauge_width),
        Constraint::Fill(1),
    ])
    .areas(area);
    let ratio = if total == 0 {
        0.0
    } else {
        ready as f64 / total as f64
    };
    let label = format!("{:<width$}", "Nodes ready", width = look.label() - 1);
    let widget = LineGauge::default()
        .ratio(ratio)
        .label(Span::styled(label, t.muted))
        .filled_symbol("█")
        .unfilled_symbol("░")
        .filled_style(nodes_style(ready, total, t))
        .unfilled_style(t.border);
    frame.render_widget(widget, gauge);
    frame.render_widget(Span::styled(nodes_text(ready, total, look), t.text), text);
}

fn bar_len(count: usize, max: usize, room: usize) -> usize {
    if count == 0 || max == 0 {
        return 0;
    }
    ((count * room + max / 2) / max).max(1)
}

fn group_line(name: &str, count: usize, len: usize, style: Style, t: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{name:<GROUP_LABEL$}"), t.text),
        Span::styled(BAR.repeat(len), style),
        Span::styled(format!(" {count}"), t.text),
    ])
}

fn pod_lines(pods: &PodGroups, width: usize, look: Look) -> Vec<Line<'static>> {
    let t = look.t;
    let mut groups = vec![
        ("Running", pods.running, t.ok),
        ("Pending", pods.pending, t.warn),
        ("Failing", pods.failing, t.error),
        ("Completed", pods.completed, t.muted),
    ];
    if pods.unknown > 0 {
        groups.push(("Unknown", pods.unknown, t.muted));
    }
    let max = groups.iter().map(|g| g.1).max().unwrap_or(0);
    let room = width.saturating_sub(GROUP_LABEL + BAR_RESERVE);
    let spaced = look.wide && pods.unknown == 0;
    let mut lines = Vec::new();
    for (name, count, style) in groups {
        if spaced && !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(group_line(name, count, bar_len(count, max, room), style, t));
    }
    lines
}

fn draw_pods(frame: &mut Frame, area: Rect, pods: &PodGroups, look: Look) {
    let t = look.t;
    let title = if look.wide {
        format!("Pods by phase · {} total", pods.total())
    } else {
        format!("Pods · {}", pods.total())
    };
    let block = titled_block(title, t).padding(look.padding());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines = pod_lines(pods, usize::from(inner.width), look);
    frame.render_widget(Paragraph::new(lines), inner);
}

fn level_style(level: Level, t: &Theme) -> Style {
    match level {
        Level::Ok => t.ok,
        Level::Warn => t.warn,
        Level::Error => t.error,
    }
}

fn cert_name(kind: CertKind, look: Look) -> &'static str {
    match (kind, look.wide) {
        (CertKind::ClusterCa, _) => "Cluster CA",
        (CertKind::Client, true) => "Client certificate",
        (CertKind::Client, false) => "Client cert",
    }
}

fn days_text(days_left: i64) -> String {
    if days_left < 0 {
        "expired".into()
    } else {
        format!("{days_left} days left")
    }
}

fn cert_right(days: &str, expires: &str, look: Look) -> String {
    if look.wide {
        format!("{days:>CERT_DAYS_WIDE$}   expires {expires} ")
    } else {
        format!("{days:>CERT_DAYS_NARROW$} · {expires}")
    }
}

fn draw_cert(frame: &mut Frame, row: Rect, cert: &KubeCert, now: Timestamp, look: Look) {
    let t = look.t;
    let label_width = if look.wide {
        CERT_LABEL_WIDE
    } else {
        CERT_LABEL_NARROW
    };
    let label = format!(
        "{:<width$}",
        cert_name(cert.kind, look),
        width = label_width - 1
    );
    let info = match &cert.info {
        Ok(info) => info,
        Err(e) => {
            let room = usize::from(row.width).saturating_sub(label_width);
            let line = Line::from(vec![
                Span::styled(format!("{label} "), t.text),
                Span::styled(fit_text(e, room), t.error),
            ]);
            return frame.render_widget(line, row);
        }
    };
    let style = level_style(level(info.days_left), t);
    let right = cert_right(
        &days_text(info.days_left),
        &info.not_after.strftime(DATE).to_string(),
        look,
    );
    let right_width = u16::try_from(right.chars().count()).unwrap_or(u16::MAX);
    let [gauge, text] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(right_width)]).areas(row);
    let widget = LineGauge::default()
        .ratio(share_left(info, now))
        .label(Span::styled(label, t.text))
        .filled_symbol("━")
        .unfilled_symbol("─")
        .filled_style(style)
        .unfilled_style(t.border);
    frame.render_widget(widget, gauge);
    frame.render_widget(Span::styled(right, style), text);
}

fn draw_certs(frame: &mut Frame, area: Rect, o: &Overview, now: Timestamp, look: Look) {
    let t = look.t;
    let title = if look.wide {
        "Certificates · from your kubeconfig"
    } else {
        "Certificates"
    };
    let block = titled_block(title, t).padding(look.padding());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if o.certs.is_empty() {
        let text = "This kubeconfig logs in without a client certificate and names no CA.";
        return frame.render_widget(Span::styled(text, t.muted), inner);
    }
    let rows = Layout::vertical(vec![Constraint::Length(1); o.certs.len()]).split(inner);
    for (cert, row) in o.certs.iter().zip(rows.iter()) {
        draw_cert(frame, *row, cert, now, look);
    }
}

// --- START FEATURE: needs-attention ---
// The first findings of the rules, errors first: the same rows as the Problems tab.
fn entry_line(f: &Finding, name_w: usize, width: usize, t: &Theme) -> Line<'static> {
    let style = style(f.severity, t);
    let name = fit_text(&target(f), name_w);
    let (status, why) = status_why(f, width.saturating_sub(MARK_GAP + name_w + MARK_GAP));
    Line::from(vec![
        Span::styled(format!("{} ", symbol(f.severity)), style),
        Span::styled(format!("{name:<name_w$}  "), t.text),
        Span::styled(status, style),
        Span::styled(why, t.muted),
    ])
}

fn attention_placeholder(app: &App, running: usize, t: &Theme) -> Option<Line<'static>> {
    if overview_findings(&app.problems).next().is_some() {
        return None;
    }
    Some(if app.pods_listed {
        let text = format!(
            "✓ Nothing needs attention · {} running",
            plural(running, "pod", "pods")
        );
        Line::styled(text, t.ok)
    } else {
        Line::styled("Reading pods…", t.muted)
    })
}

fn attention_lines(app: &App, rows: usize, width: usize, look: Look) -> Vec<Line<'static>> {
    let t = look.t;
    let findings: Vec<&Finding> = overview_findings(&app.problems).collect();
    let running = running_pods(app);
    if let Some(line) = attention_placeholder(app, running, t) {
        return vec![line];
    }
    let cap = if look.wide {
        NAME_CAP_WIDE
    } else {
        NAME_CAP_NARROW
    };
    let longest = findings.iter().map(|f| target(f).chars().count());
    let name_w = longest.max().unwrap_or(0).min(cap);
    let footer_rows = if look.wide { FOOTER_ROWS } else { 0 };
    let all = findings.len() + footer_rows <= rows;
    let shown = if all {
        findings.len()
    } else {
        rows.saturating_sub(MORE_ROWS)
    };
    let mut lines: Vec<Line> = findings
        .iter()
        .take(shown)
        .map(|f| entry_line(f, name_w, width, t))
        .collect();
    let hint = "4 Problems lists everything.";
    if !all {
        let more = format!("+{} more · {hint}", findings.len() - shown);
        lines.push(Line::styled(more, t.muted));
    } else if look.wide {
        let others = match running {
            0 => String::new(),
            n => format!(
                "The {} running. ",
                plural(n, "other pod is", "other pods are")
            ),
        };
        lines.extend([
            Line::default(),
            Line::styled(format!("{others}{hint}"), t.muted),
        ]);
    }
    lines
}

fn attention_title(app: &App, look: Look) -> String {
    let listed = overview_findings(&app.problems).count();
    let running = running_pods(app);
    if listed == 0 {
        return "Needs attention".into();
    }
    if look.wide || running == 0 {
        return format!("Needs attention · {listed}");
    }
    let verb = if running == 1 { "pod is" } else { "pods are" };
    format!("Needs attention · {listed} · the other {running} {verb} running")
}
// --- END FEATURE: needs-attention ---

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn draw_attention(frame: &mut Frame, area: Rect, app: &App, look: Look) {
    let block = titled_block(attention_title(app, look), look.t).padding(look.padding());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let (rows, width) = (usize::from(inner.height), usize::from(inner.width));
    let lines = attention_lines(app, rows, width, look);
    frame.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: i64) -> Timestamp {
        Timestamp::from_second(day * SECONDS_PER_DAY).unwrap()
    }

    #[test]
    fn wide_look_needs_room_for_the_attention_block() {
        let body = |w, h| wide_look(Rect::new(0, 0, w, h), 2);
        assert!(body(120, 25));
        assert!(!body(120, 24));
        assert!(!body(120, 18));
        assert!(!body(119, 30));
        assert!(!wide_look(Rect::new(0, 0, 120, 40), usize::MAX));
    }

    #[test]
    fn age_says_today_then_counts_days() {
        assert_eq!(age_text(at(10), at(10)), "today");
        assert_eq!(age_text(at(11), at(10)), "today");
        assert_eq!(age_text(at(10), at(11)), "1 day ago");
        assert_eq!(age_text(at(10), at(17)), "7 days ago");
    }

    #[test]
    fn bars_scale_round_and_keep_one_cell_for_any_count() {
        assert_eq!(bar_len(11, 11, 34), 34);
        assert_eq!(bar_len(1, 11, 34), 3);
        assert_eq!(bar_len(1, 1000, 34), 1);
        assert_eq!(bar_len(0, 11, 34), 0);
        assert_eq!(bar_len(0, 0, 34), 0);
    }

    #[test]
    fn nodes_text_and_colour_follow_readiness() {
        let t = crate::theme::theme(crate::theme::Flavour::Mocha, true);
        let wide = Look { wide: true, t: &t };
        let narrow = Look { wide: false, t: &t };
        assert_eq!(nodes_text(1, 1, wide), "  1 / 1  100%");
        assert_eq!(nodes_text(2, 3, wide), "  2 / 3  66%");
        assert_eq!(nodes_text(0, 0, wide), "  0 / 0  0%");
        assert_eq!(nodes_text(1, 1, narrow), " 1/1");
        assert_eq!(nodes_style(1, 1, &t), t.ok);
        assert_eq!(nodes_style(1, 2, &t), t.warn);
        assert_eq!(nodes_style(0, 2, &t), t.error);
        assert_eq!(nodes_style(0, 0, &t), t.error);
    }

    #[test]
    fn cert_text_names_days_or_expired() {
        let t = crate::theme::theme(crate::theme::Flavour::Mocha, true);
        assert_eq!(days_text(365), "365 days left");
        assert_eq!(days_text(0), "0 days left");
        assert_eq!(days_text(-1), "expired");
        assert_eq!(
            cert_right("365 days left", "2027-12-13", Look { wide: true, t: &t }),
            "    365 days left   expires 2027-12-13 "
        );
        assert_eq!(
            cert_right("3650 days left", "2036-12-11", Look { wide: false, t: &t }),
            "  3650 days left · 2036-12-11"
        );
    }
}
