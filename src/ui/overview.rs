use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{LineGauge, Padding, Paragraph};

use super::problems::{status_why, style, symbol, target};
use super::{fit_text, height, styled_title_block, titled_block};
use crate::app::{App, Report, ReportState, out_of_date, report_state, running_pods, unread_nodes};
use crate::capacity::{Share, fullest_node, nearly_full, total};
use crate::certs::{CertKind, KubeCert, Level, date_text, days_left, days_text, level};
use crate::k8s::{ApiFailure, Overview, PodGroups, bounded};
use crate::rules::{Finding, overview_findings};
use crate::theme::Theme;
use k8s_openapi::jiff::Timestamp;

const SECONDS_PER_DAY: i64 = 86_400;
const BLOCK_GAP: u16 = 2;
// The pods and How full blocks, one above the other; the Cluster block beside them is as high.
const TOP_ROWS_WIDE: u16 = 15;
const TOP_ROWS_NARROW: u16 = 11;
// Three rows and the borders, plus the padding of the wide layout.
const ROOM_ROWS_WIDE: u16 = 7;
const ROOM_ROWS_NARROW: u16 = 5;
// Borders plus wide padding of the attention block.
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
const CERT_LABEL_NARROW: usize = 12;
const CERT_DAYS: usize = 14;
const ROOM_LABEL_WIDE: usize = 9;
const ROOM_LABEL_NARROW: usize = 8;
const ROOM_AMOUNT_WIDE: usize = 20;
const ROOM_TEXT_NARROW: usize = 17;
// The corners and the `─ ` and space around a title.
const TITLE_CHROME: usize = 5;
const NODES_READY: &str = "Nodes ready";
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

// `more`: rows the top needs beyond its usual height.
fn wide_look(area: Rect, more: u16) -> bool {
    let used = TOP_ROWS_WIDE
        .saturating_add(1)
        .saturating_add(more)
        .saturating_add(WIDE_BLOCK_CHROME);
    area.width >= super::WIDE && area.height.saturating_sub(used) >= ATTENTION_MIN_ROWS
}

pub(super) fn draw_overview(frame: &mut Frame, area: Rect, app: &App, o: &Overview) {
    let t = &app.theme;
    let more = u16::from(o.counts.pods.unknown > 0);
    let look = Look {
        wide: wide_look(area, more),
        t,
    };
    let area = if look.wide { super::inset(area) } else { area };
    let (top_rows, room_rows, gap) = if look.wide {
        (TOP_ROWS_WIDE, ROOM_ROWS_WIDE, 1)
    } else {
        (TOP_ROWS_NARROW, ROOM_ROWS_NARROW, 0)
    };
    let [top, _, attention] = Layout::vertical([
        Constraint::Length(top_rows + more),
        Constraint::Length(gap),
        Constraint::Min(0),
    ])
    .areas(area);
    let [left, right] = Layout::horizontal([Constraint::Fill(1); 2])
        .spacing(BLOCK_GAP)
        .areas(top);
    let [pods, room] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(room_rows)]).areas(right);
    draw_cluster(frame, left, app, o, look);
    draw_pods(frame, pods, &o.counts.pods, look);
    draw_room(frame, room, app, look);
    draw_attention(frame, attention, app, look);
}

fn age_text(created: Timestamp, now: Timestamp) -> String {
    // Dates in UTC, as the one it stands beside.
    let day = |at: Timestamp| at.as_second().div_euclid(SECONDS_PER_DAY);
    match day(now) - day(created) {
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

fn namespaces_text(namespaces: &Result<Vec<String>, ApiFailure>, look: Look) -> String {
    match namespaces {
        Ok(names) => names.len().to_string(),
        Err(ApiFailure::Denied) if look.wide => "you may not list namespaces".into(),
        Err(ApiFailure::Denied) => "you may not list them".into(),
        Err(_) => "could not be read".into(),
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

fn draw_cluster(frame: &mut Frame, area: Rect, app: &App, o: &Overview, look: Look) {
    let (t, now) = (look.t, app.now);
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
        ("Namespaces", namespaces_text(&o.namespaces, look)),
    ];
    let lines: Vec<Line> = rows
        .into_iter()
        .map(|(label, value)| key_value(label, value, width, look))
        .collect();
    let gap = Constraint::Length(u16::from(look.wide));
    let [facts, _, nodes, _, certs] = Layout::vertical([
        Constraint::Length(height(&lines)),
        gap,
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .areas(inner);
    frame.render_widget(Paragraph::new(lines), facts);
    let counts = &o.counts;
    match unread_nodes(app) {
        Some(failure) => {
            let why = match failure.kind {
                ApiFailure::Denied => "you may not list nodes",
                _ => "could not be read",
            };
            let line = key_value(NODES_READY, why.into(), width, look);
            frame.render_widget(line, nodes);
        }
        // A denied load counted none.
        None if app.nodes_listed => {
            let ready = app.nodes.iter().filter(|n| n.ready).count();
            draw_nodes_ready(frame, nodes, ready, app.nodes.len(), look);
        }
        None => draw_nodes_ready(frame, nodes, counts.nodes_ready, counts.nodes_total, look),
    }
    let certs_text = cert_lines(&o.certs, now, width, look);
    frame.render_widget(Paragraph::new(certs_text), certs);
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
    let label = format!("{:<width$}", NODES_READY, width = look.label() - 1);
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

fn pod_lines(pods: &PodGroups, width: usize, t: &Theme) -> Vec<Line<'static>> {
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
    let line = |(name, count, style)| group_line(name, count, bar_len(count, max, room), style, t);
    groups.into_iter().map(line).collect()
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
    let lines = pod_lines(pods, usize::from(inner.width), t);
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

fn cert_line(cert: &KubeCert, now: Timestamp, width: usize, look: Look) -> Line<'static> {
    let t = look.t;
    let label_width = if look.wide {
        CERT_LABEL_WIDE
    } else {
        CERT_LABEL_NARROW
    };
    let label = format!("{:<label_width$}", cert_name(cert.kind, look));
    let (text, style) = match &cert.info {
        Ok(info) => {
            let days = days_left(info.not_after, now);
            let left = format!("{:>CERT_DAYS$}", days_text(days));
            let text = if look.wide {
                format!("{left} · {}", date_text(info.not_after))
            } else {
                left
            };
            (text, level_style(level(days), t))
        }
        Err(e) => (e.clone(), t.error),
    };
    Line::from(vec![
        Span::styled(label, t.muted),
        Span::styled(fit_text(&text, width.saturating_sub(label_width)), style),
    ])
}

fn cert_lines(certs: &[KubeCert], now: Timestamp, width: usize, look: Look) -> Vec<Line<'static>> {
    if certs.is_empty() {
        let place = if look.wide {
            "this kubeconfig"
        } else {
            "kubeconfig"
        };
        let text = format!("Certificates  none in {place}");
        return vec![Line::styled(text, look.t.muted)];
    }
    let line = |cert| cert_line(cert, now, width, look);
    certs.iter().map(line).collect()
}

// --- START FEATURE: how-full ---
// The Capacity report added up over all nodes: what pods reserve, not what they use.
fn room_title(app: &App, width: usize, look: Look) -> (String, Style) {
    let t = look.t;
    let ready = matches!(report_state(app, Report::Capacity), ReportState::Ready);
    if !ready {
        return ("How full".into(), t.text);
    }
    if out_of_date(app) {
        return ("How full · out of date".into(), t.warn);
    }
    let several = app.capacity.len() > 1;
    let Some((node, percent, what)) = fullest_node(&app.capacity).filter(|_| several) else {
        return ("How full · reserved by pods".into(), t.text);
    };
    let (start, end) = if look.wide {
        ("How full · fullest node: ", format!(", {what} {percent}%"))
    } else {
        ("How full · ", format!(": {what} {percent}%"))
    };
    let taken = TITLE_CHROME + start.chars().count() + end.chars().count();
    let name = fit_text(&bounded(&node.node), width.saturating_sub(taken));
    let style = if nearly_full(percent) { t.warn } else { t.text };
    (format!("{start}{name}{end}"), style)
}

fn amount(share: &Share) -> String {
    format!(
        "{} of {}",
        share.used,
        share.whole.as_deref().unwrap_or("?")
    )
}

// All as wide as the longest, so the bars line up and no digit is cut on a very large cluster.
fn share_texts(shares: &[Share], look: Look) -> Vec<String> {
    let longest = |texts: &[String], least: usize| {
        let widths = texts.iter().map(|t| t.chars().count());
        widths.max().unwrap_or(0).max(least)
    };
    let percent = |s: &Share| s.percent.map_or_else(|| "?".into(), |n| format!("{n}%"));
    if look.wide {
        let amounts: Vec<String> = shares.iter().map(amount).collect();
        let width = longest(&amounts, ROOM_AMOUNT_WIDE);
        let text = |(a, s)| format!("  {a:<width$}{:>5} ", percent(s));
        return amounts.iter().zip(shares).map(text).collect();
    }
    let text = |s: &Share| match &s.whole {
        Some(whole) => format!(" {} of {whole}", percent(s)),
        None => format!(" {}", amount(s)),
    };
    let texts: Vec<String> = shares.iter().map(text).collect();
    let width = longest(&texts, ROOM_TEXT_NARROW);
    texts.iter().map(|t| format!("{t:<width$}")).collect()
}

fn draw_share(
    frame: &mut Frame,
    row: Rect,
    (share, text): (&Share, &str),
    stale: bool,
    look: Look,
) {
    let t = look.t;
    let label_width = if look.wide {
        ROOM_LABEL_WIDE
    } else {
        ROOM_LABEL_NARROW
    };
    let text_width = u16::try_from(text.chars().count()).unwrap_or(u16::MAX);
    let [gauge, text_area] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(text_width)]).areas(row);
    let style = match share.percent {
        _ if stale => t.muted,
        Some(n) if nearly_full(n) => t.warn,
        _ => t.ok,
    };
    let room = usize::from(gauge.width).saturating_sub(label_width).max(1);
    let percent = share.percent.map_or(0, |n| n.min(100) as usize);
    // Half a cell more, so rounding down gives exactly the cells of `bar_len`.
    let ratio = (bar_len(percent, 100, room) as f64 + 0.5) / room as f64;
    let label = format!("{:<width$}", share.label, width = label_width - 1);
    let widget = LineGauge::default()
        .ratio(ratio.min(1.0))
        .label(Span::styled(label, t.muted))
        .filled_symbol("━")
        .unfilled_symbol("─")
        .filled_style(style)
        .unfilled_style(t.border);
    frame.render_widget(widget, gauge);
    let text_style = if stale { t.muted } else { t.text };
    frame.render_widget(Span::styled(text, text_style), text_area);
}

// `None` when there is a sum to show.
fn room_message(app: &App) -> Option<[String; 2]> {
    match report_state(app, Report::Capacity) {
        ReportState::Ready => None,
        ReportState::Loading => Some(["Reading nodes and pods…".into(), String::new()]),
        ReportState::Unread { resource, reason } => {
            Some([format!("The {resource} could not be read."), reason.into()])
        }
        ReportState::Denied { resource, .. } => {
            let all = if resource == "pods" {
                " in all namespaces"
            } else {
                ""
            };
            Some([
                "Cannot be added up: 403 Forbidden".into(),
                format!("list + watch {resource}{all}"),
            ])
        }
    }
}

fn draw_room(frame: &mut Frame, area: Rect, app: &App, look: Look) {
    let (title, style) = room_title(app, usize::from(area.width), look);
    let block = styled_title_block(title, style, look.t).padding(look.padding());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if let Some(lines) = room_message(app) {
        let width = usize::from(inner.width);
        let lines = lines.map(|l| Line::styled(fit_text(&l, width), look.t.muted));
        return frame.render_widget(Paragraph::new(lines.to_vec()), inner);
    }
    let stale = out_of_date(app);
    let rows = Layout::vertical([Constraint::Length(1); 3]).split(inner);
    let shares = total(&app.capacity).shares();
    let texts = share_texts(&shares, look);
    for ((share, text), row) in shares.iter().zip(&texts).zip(rows.iter()) {
        draw_share(frame, *row, (share, text), stale, look);
    }
}
// --- END FEATURE: how-full ---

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
        let body = |w, h| wide_look(Rect::new(0, 0, w, h), 0);
        assert!(body(120, 23));
        assert!(!body(120, 22));
        assert!(!body(119, 30));
        assert!(!wide_look(Rect::new(0, 0, 120, 23), 1));
    }

    #[test]
    fn age_counts_dates_and_not_24_hours() {
        let hour = |day, hour: i64| Timestamp::from_second(day * SECONDS_PER_DAY + hour * 3600);
        let age = |from, to| age_text(from, to);
        assert_eq!(
            age(hour(10, 23).unwrap(), hour(11, 1).unwrap()),
            "1 day ago"
        );
        assert_eq!(age(hour(10, 1).unwrap(), hour(10, 23).unwrap()), "today");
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
    fn a_certificate_is_a_coloured_number_and_a_date_only_when_wide() {
        let t = crate::theme::theme(crate::theme::Flavour::Mocha, true);
        let line = |left: i64, wide| {
            let cert = KubeCert {
                kind: CertKind::Client,
                info: Ok(crate::certs::CertInfo {
                    not_before: at(0),
                    not_after: at(100 + left),
                }),
            };
            let line = cert_line(&cert, at(100), 52, Look { wide, t: &t });
            (line.to_string(), line.spans[1].style)
        };
        assert_eq!(
            line(365, true),
            (
                "Client certificate   365 days left · 1971-04-11".into(),
                t.ok
            )
        );
        assert_eq!(
            line(30, false),
            ("Client cert   30 days left".into(), t.warn)
        );
        assert_eq!(line(7, false).1, t.error);
        assert_eq!(
            line(-1, false),
            ("Client cert        expired".into(), t.error)
        );
    }

    fn share(percent: Option<u64>) -> Share {
        Share {
            label: "CPU",
            used: "950m".into(),
            whole: percent.map(|_| "12".into()),
            percent,
        }
    }

    #[test]
    fn a_share_reads_like_the_mockup_and_an_unknown_size_is_a_question_mark() {
        let t = crate::theme::theme(crate::theme::Flavour::Mocha, true);
        let text = |n, wide| share_texts(&[share(n)], Look { wide, t: &t }).remove(0);
        assert_eq!(text(Some(7), true), "  950m of 12             7% ");
        assert_eq!(text(Some(7), false), " 7% of 12        ");
        assert_eq!(text(None, true), "  950m of ?               ? ");
        assert_eq!(text(None, false), " 950m of ?       ");
    }

    #[test]
    fn the_bar_warns_from_90_percent_and_is_muted_when_out_of_date() {
        let t = crate::theme::theme(crate::theme::Flavour::Mocha, true);
        let look = Look { wide: true, t: &t };
        // The cells filled, and the colour of the first one.
        let bar = |percent, stale| {
            let backend = ratatui::backend::TestBackend::new(52, 1);
            let mut terminal = ratatui::Terminal::new(backend).unwrap();
            let share = share(percent);
            let text = share_texts(std::slice::from_ref(&share), look).remove(0);
            let draw = |f: &mut Frame| draw_share(f, f.area(), (&share, &text), stale, look);
            terminal.draw(draw).unwrap();
            let cells = terminal.backend().buffer().content();
            let filled = cells.iter().filter(|c| c.symbol() == "━").count();
            (filled, Some(cells[ROOM_LABEL_WIDE].fg))
        };
        assert_eq!(bar(Some(89), false), (13, t.ok.fg));
        assert_eq!(bar(Some(90), false), (14, t.warn.fg));
        assert_eq!(bar(Some(90), true), (14, t.muted.fg));
        assert_eq!(bar(Some(1), false), (1, t.ok.fg));
        assert_eq!(bar(Some(250), false).0, 15);
        assert_eq!(bar(Some(0), false).0, 0);
        assert_eq!(bar(None, false).0, 0);
    }

    #[test]
    fn a_very_large_cluster_keeps_the_whole_amount_and_percentage() {
        let mut app = App::new(Theme::default(), "".into(), String::new());
        (app.nodes_listed, app.pods_listed) = (true, true);
        app.capacity = vec![crate::capacity::CapacityRow {
            node: "n1".into(),
            cpu_requested: 950,
            cpu_allocatable: Some(12_000),
            memory_requested: (62_000 << 30) + (1 << 29),
            memory_allocatable: Some((100_000 << 30) + (7 << 30) / 10),
            pods_used: 28,
            pods_allocatable: Some(110),
            cpu_limits: None,
            memory_limits: None,
        }];
        let t = crate::theme::theme(crate::theme::Flavour::Mocha, true);
        let rows = |wide, width: u16| {
            let backend = ratatui::backend::TestBackend::new(width, 7);
            let mut terminal = ratatui::Terminal::new(backend).unwrap();
            let look = Look { wide, t: &t };
            let draw = |f: &mut Frame| draw_room(f, f.area(), &app, look);
            terminal.draw(draw).unwrap();
            terminal.backend().to_string()
        };
        let wide = rows(true, 58);
        assert!(wide.contains(" 62000.5Gi of 100000.7Gi  62%   │"), "{wide}");
        assert!(wide.contains(" 950m of 12                7%   │"), "{wide}");
        let narrow = rows(false, 39);
        assert!(narrow.contains(" 62% of 100000.7Gi "), "{narrow}");
    }
}
