use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, TableState};

use super::{
    MARKER_WIDTH, PopupText, WIDE, draw_message, draw_popup, draw_scrollbar, fit_popup, fit_text,
    height, popup_chrome, read_pods, selectable_table, titled_block,
};
use crate::app::{App, owner_text, running_pods, unread_nodes};
use crate::k8s::{ApiFailure, ContainerRow, Failure, PodRow, ShellCommand};
use crate::rules::{Finding, Kind, Severity};
use crate::theme::Theme;

const SPACING: usize = 1;
const SYMBOL_WIDTH: usize = 1;
const TARGET_MAX: usize = 28;
const SEPARATOR: &str = " · ";
const INDENT: &str = "  ";
const DEEP: &str = "    ";
const GAP: &str = "   ";
const LABEL: usize = 12;
const INDENT_NOTE: &str = "  ";
const NOTE_MARGIN: &str = " ";
const NOTE_LABEL_WIDTH: usize = 5;
const COLUMN_GAPS: usize = 2;
const BORDERS: u16 = 2;
const SIDE_PADDING: u16 = 2;

pub(super) fn command(app: &App) -> ShellCommand {
    let first = app
        .problems
        .findings
        .get(app.selected)
        .and_then(|f| f.commands.first());
    first.map_or_else(|| read_pods(app), ShellCommand::clone)
}

pub(super) fn symbol(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "×",
        Severity::Warn => "◷",
    }
}

fn word(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warn => "warning",
    }
}

pub(super) fn style(severity: Severity, t: &Theme) -> Style {
    match severity {
        Severity::Error => t.error,
        Severity::Warn => t.warn,
    }
}

pub(super) fn target(f: &Finding) -> String {
    let base = match &f.namespace {
        Some(ns) => format!("{ns}/{}", f.name),
        None => f.name.clone(),
    };
    match &f.container {
        Some(c) => format!("{base}/{c}"),
        None => base,
    }
}

fn count(findings: &[Finding], severity: Severity) -> usize {
    findings.iter().filter(|f| f.severity == severity).count()
}

fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn title(findings: &[Finding], wide: bool) -> String {
    let mut title = format!("Problems · {}", findings.len());
    let parts = [
        (Severity::Error, "error", "errors"),
        (Severity::Warn, "warning", "warnings"),
    ];
    for (severity, one, many) in parts {
        let n = count(findings, severity);
        if wide && n > 0 {
            title += &format!(" · {}", counted(n, one, many));
        }
    }
    title
}

// The cut `STATUS · why` text with its first `status_len` characters apart, to colour the status.
fn split_status(text: &str, width: usize, status_len: usize) -> (String, String) {
    let fitted = fit_text(text, width);
    let head: String = fitted.chars().take(status_len).collect();
    let tail: String = fitted.chars().skip(status_len).collect();
    (head, tail)
}

// `STATUS · why` cut to `width`, split so the caller can colour the status.
pub(super) fn status_why(f: &Finding, width: usize) -> (String, String) {
    let text = format!("{}{SEPARATOR}{}", f.status, f.why);
    split_status(&text, width, f.status.chars().count())
}

fn row<'a>(f: &Finding, widths: &[usize; 3], t: &Theme) -> Row<'a> {
    let status = style(f.severity, t);
    let (head, tail) = status_why(f, widths[2]);
    Row::new([
        Cell::from(symbol(f.severity)).style(status),
        Cell::from(fit_text(&target(f), widths[1])).style(t.text),
        Cell::from(Line::from(vec![
            Span::styled(head, status),
            Span::styled(tail, t.text),
        ])),
    ])
}

fn widths(findings: &[Finding], room: usize) -> [usize; 3] {
    let longest = findings.iter().map(|f| target(f).chars().count());
    let target = (longest.max().unwrap_or(0) + 1).min(TARGET_MAX);
    let text = room.saturating_sub(SYMBOL_WIDTH + target + COLUMN_GAPS * SPACING);
    [SYMBOL_WIDTH, target, text]
}

fn message(app: &App) -> Vec<(String, bool)> {
    match (&app.pods_error, app.pods_listed) {
        (Some(failure), false) => vec![
            ("The pods could not be read.".into(), true),
            (String::new(), false),
            (failure.text.clone(), false),
        ],
        (None, false) => vec![
            ("Reading pods and nodes…".into(), true),
            (String::new(), false),
            (
                "Nothing is wrong until this finishes; the list is not empty yet.".into(),
                false,
            ),
        ],
        _ => {
            let n = running_pods(app);
            let noun = if n == 1 { "pod" } else { "pods" };
            vec![
                (
                    format!("✓ Nothing needs attention · {n} {noun} running"),
                    true,
                ),
                (String::new(), false),
                (
                    if app.nodes_error.is_some() {
                        "Pods were checked; the nodes could not be read."
                    } else {
                        "Pods and nodes were checked; none is failing, waiting or stuck."
                    }
                    .into(),
                    false,
                ),
                ("3 Pods lists all of them.".into(), false),
            ]
        }
    }
}

fn note_text(failure: &Failure, source: &str, missing: &str) -> String {
    match failure.kind {
        ApiFailure::Denied => {
            format!("{source} are denied (403: list + watch), so {missing} are not shown.")
        }
        _ => format!(
            "{source} could not be read ({}), so {missing} may be missing.",
            failure.text
        ),
    }
}

fn notes(app: &App) -> Vec<String> {
    let events = app
        .events_error
        .as_ref()
        .or(app.creates_error.as_ref())
        .map(|f| note_text(f, "Events", "some problems"));
    let jobs = app
        .jobs_error
        .as_ref()
        .map(|f| note_text(f, "Jobs", "failed Jobs"));
    let hpas = app
        .hpas_error
        .as_ref()
        .map(|f| note_text(f, "HPAs", "stuck HPAs"));
    let nodes = unread_nodes(app).map(|f| note_text(f, "Nodes", "node problems"));
    let lists = [nodes, events, jobs, hpas];
    lists.into_iter().flatten().collect()
}

// One row per note and `gap` blank ones after them; the rest is the body.
pub(super) fn draw_notes(
    frame: &mut Frame,
    inner: Rect,
    notes: &[String],
    gap: usize,
    t: &Theme,
) -> Rect {
    if notes.is_empty() {
        return inner;
    }
    let room = usize::from(inner.width).saturating_sub(NOTE_LABEL_WIDTH);
    let lines: Vec<Line> = notes
        .iter()
        .map(|text| {
            Line::from(vec![
                Span::raw(NOTE_MARGIN),
                Span::styled("Note", t.warn),
                Span::styled(fit_text(&format!("{INDENT_NOTE}{text}"), room), t.text),
            ])
        })
        .collect();
    let used = inner
        .height
        .min(u16::try_from(lines.len() + gap).unwrap_or(u16::MAX));
    frame.render_widget(
        Paragraph::new(lines),
        Rect {
            height: used,
            ..inner
        },
    );
    Rect {
        y: inner.y + used,
        height: inner.height - used,
        ..inner
    }
}

pub(super) fn draw_problems(frame: &mut Frame, area: Rect, app: &App) {
    let t = &app.theme;
    let findings = &app.problems.findings;
    let shown = !findings.is_empty();
    let block = titled_block(title(findings, area.width >= WIDE), t);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let whole = inner;
    let inner = draw_notes(frame, inner, &notes(app), 1, t);
    if !shown {
        return draw_message(frame, inner, &message(app), t);
    }
    let room = usize::from(inner.width).saturating_sub(MARKER_WIDTH);
    let widths = widths(findings, room);
    let rows = findings.iter().map(|f| row(f, &widths, t));
    let table = selectable_table(rows, None, &widths, SPACING, t);
    let mut state = TableState::default().with_selected(Some(app.selected));
    frame.render_stateful_widget(table, inner, &mut state);
    if findings.len() > usize::from(inner.height) {
        draw_scrollbar(frame, area, app.selected, findings.len(), t);
    }
    if let Some(f) = app.detail.then(|| findings.get(app.selected)).flatten() {
        draw_detail(frame, whole, inner.y, app, f);
    }
}

fn pod_of<'a>(app: &'a App, f: &Finding) -> Option<&'a PodRow> {
    let namespace = f.namespace.as_ref().filter(|_| f.kind == Kind::Pod)?;
    let mut pods = app.pods.iter();
    pods.find(|p| &p.namespace == namespace && p.name == f.name)
}

// A pod with one container does not name it in the finding; the row's list still has it.
fn container_of<'a>(pod: &'a PodRow, f: &Finding) -> Option<&'a ContainerRow> {
    match (&f.container, pod.containers.as_slice()) {
        (Some(name), all) => all.iter().find(|c| &c.name == name),
        (None, [only]) => Some(only),
        _ => None,
    }
}

// True of what waits, what failed, a node and a Job alike.
pub(super) const EVENTS_PURPOSE: &str = "its Events list says what happened to it";

fn purpose(command: &str) -> &'static str {
    match command {
        c if c.contains("--previous") => "shows the output of the run that was stopped",
        c if c.contains("jsonpath") => "lists what is holding the pod back",
        c if c.starts_with("kubectl get events") => "lists every warning Kubernetes recorded",
        c if c.starts_with("kubectl logs") => "shows what the container printed",
        _ => EVENTS_PURPOSE,
    }
}

pub(super) fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

// Greedy word wrap; a word longer than the line is cut with `…`.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + word.chars().count() <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(fit_text(word, width)),
        }
    }
    lines
}

fn labelled(label: &str, value: Span<'static>, t: &Theme) -> Line<'static> {
    let label = Span::styled(format!("{INDENT}{label:<LABEL$}"), t.muted);
    Line::from(vec![label, value])
}

fn plain(text: String, style: Style, width: usize) -> Line<'static> {
    Line::styled(fit_text(&text, width), style)
}

fn container_lines(pod: &PodRow, f: &Finding, width: usize, t: &Theme) -> Vec<Line<'static>> {
    let Some(c) = container_of(pod, f) else {
        return Vec::new();
    };
    let room = width.saturating_sub(INDENT.len() + LABEL);
    let head = fit_text(&format!("{}{GAP}{}", c.name, c.image), room);
    let last = c
        .last_run
        .as_ref()
        .map_or_else(String::new, |l| format!("{GAP}last run {l}"));
    vec![
        labelled("Container", Span::styled(head, t.text), t),
        plain(
            format!("{DEEP}restarts {}{last}", c.restarts),
            t.text,
            width,
        ),
        Line::default(),
    ]
}

fn detail_text(
    f: &Finding,
    pod: Option<(&PodRow, String)>,
    wide: bool,
    width: usize,
    t: &Theme,
) -> PopupText {
    let room = width.saturating_sub(INDENT.len() + LABEL);
    let status = format!(
        "{} {}{SEPARATOR}{}",
        symbol(f.severity),
        word(f.severity),
        f.status
    );
    let status = Span::styled(fit_text(&status, room), style(f.severity, t));
    let mut top = vec![
        labelled("Status", status, t),
        Line::default(),
        Line::styled(format!("{INDENT}What it means"), t.muted),
    ];
    let text_room = width.saturating_sub(DEEP.len());
    for l in wrap(&sentence(&f.why), text_room) {
        top.push(plain(format!("{DEEP}{l}"), t.text, width));
    }
    top.push(Line::default());
    let (mut cut, mut place, mut end) = (Vec::new(), Vec::new(), Vec::new());
    if let Some((pod, owner)) = pod {
        cut = container_lines(pod, f, width, t);
        if wide {
            let node = format!("node {}{GAP}pod IP {}", pod.node, pod.ip);
            let value = Span::styled(fit_text(&node, room), t.text);
            place.push(labelled("Where", value, t));
        }
        let owner = Span::styled(fit_text(&owner, room), t.text);
        place.extend([labelled("Owner", owner, t), Line::default()]);
    }
    end.push(Line::styled(format!("{INDENT}Next step to learn"), t.muted));
    for command in &f.commands {
        end.push(plain(format!("{DEEP}$ {command}"), t.accent, width));
        let purpose = purpose(command.as_ref());
        end.push(plain(format!("{DEEP}{purpose}"), t.muted, width));
    }
    if wide {
        top.insert(0, Line::default());
        end.push(Line::default());
    }
    PopupText {
        top,
        cut,
        place,
        end,
    }
}

// `table` is the row where the table begins, under the notes.
fn draw_detail(frame: &mut Frame, inner: Rect, table: u16, app: &App, f: &Finding) {
    let t = &app.theme;
    let wide = inner.width + BORDERS >= WIDE;
    let width = usize::from(inner.width.saturating_sub(BORDERS));
    let pod = pod_of(app, f).map(|p| (p, owner_text(app, &p.namespace, &p.name)));
    let text = detail_text(
        f,
        pod,
        wide,
        width.saturating_sub(usize::from(SIDE_PADDING)),
        t,
    );
    // The first row stays visible above the popup, unless the notes leave too little room
    // (docs/screens.md).
    let chrome = popup_chrome(app);
    let room = usize::from(inner.height.saturating_sub(1 + chrome));
    let lines = fit_popup(text, true, room);
    let rows = height(&lines) + chrome;
    let area = Rect {
        y: (table + 1).min(inner.bottom().saturating_sub(rows)),
        height: rows,
        ..inner
    };
    let area = area.centered_horizontally(Constraint::Length(inner.width));
    draw_popup(frame, area, format!("Problem · {}", target(f)), lines, app);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(sev: Severity, ns: &str, name: &str, container: Option<&str>) -> Finding {
        Finding {
            severity: sev,
            kind: crate::rules::Kind::Pod,
            namespace: Some(ns.into()),
            name: name.into(),
            container: container.map(Into::into),
            status: "OOMKilled".into(),
            why: "it ran out of memory".into(),
            commands: vec!["kubectl logs oom -n lab --previous".into()],
        }
    }

    #[test]
    fn title_counts_findings_and_names_severities_only_when_wide() {
        let fs = [
            finding(Severity::Error, "lab", "a", None),
            finding(Severity::Warn, "lab", "b", None),
            finding(Severity::Error, "lab", "c", None),
        ];
        assert_eq!(title(&fs, true), "Problems · 3 · 2 errors · 1 warning");
        assert_eq!(title(&fs, false), "Problems · 3");
        assert_eq!(title(&[], true), "Problems · 0");
    }

    #[test]
    fn target_names_namespace_pod_and_container() {
        let f = finding(Severity::Error, "lab", "init-crash", Some("init"));
        assert_eq!(target(&f), "lab/init-crash/init");
        let node = Finding {
            namespace: None,
            container: None,
            ..f
        };
        assert_eq!(target(&node), "init-crash");
    }

    #[test]
    fn wrap_breaks_at_words_and_cuts_a_word_that_never_fits() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("abcdefghij k", 5), ["abcd…", "k"]);
        assert!(wrap("", 5).is_empty());
    }

    #[test]
    fn split_status_keeps_the_status_apart_after_the_cut() {
        assert_eq!(
            split_status("Error · it crashed", 40, 5),
            ("Error".into(), " · it crashed".into())
        );
        assert_eq!(
            split_status("Error · it crashed", 8, 5),
            ("Error".into(), " ·…".into())
        );
        assert_eq!(
            split_status("Error · it crashed", 3, 5),
            ("Er…".into(), String::new())
        );
    }

    #[test]
    fn purpose_follows_the_command() {
        assert!(purpose("kubectl logs a --previous").contains("stopped"));
        assert!(purpose("kubectl logs a").contains("printed"));
        assert!(
            purpose("kubectl get pod a -o jsonpath='{.metadata.finalizers}'").contains("holding")
        );
        assert!(purpose("kubectl describe pod a").contains("Events"));
        // Said of a pod that was rejected, a node and a Job too: none of them waits.
        assert!(!purpose("kubectl describe pod a").contains("waiting"));
    }

    #[test]
    fn widths_leave_the_rest_to_the_text_and_cap_the_target() {
        let fs = [finding(Severity::Error, "lab", "init-crash", Some("init"))];
        assert_eq!(widths(&fs, 100), [1, 20, 77]);
        let long = [finding(Severity::Error, "lab", &"x".repeat(100), None)];
        assert_eq!(widths(&long, 100)[1], TARGET_MAX);
        assert_eq!(widths(&[], 5), [1, 1, 1]);
    }

    #[test]
    fn sentence_capitalises_the_first_letter() {
        assert_eq!(sentence("it crashed"), "It crashed");
        assert_eq!(sentence(""), "");
    }
}
