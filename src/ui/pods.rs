use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::TableState;
use ratatui::widgets::{Cell, Clear, HighlightSpacing, List, ListState, Padding, Paragraph, Row};

use super::{
    MARKER_WIDTH, WIDE, draw_scrollbar, fit_text, format_age, height, popup_block,
    selectable_table, titled_block,
};
use crate::app::{App, in_scope, namespaces, visible_pods};
use crate::k8s::{Health, PodRow};
use crate::theme::Theme;
use k8s_openapi::jiff::Timestamp;

const COLUMNS: [&str; 6] = ["NAMESPACE", "NAME", "READY", "STATUS", "RESTARTS", "AGE"];
const SPACING: usize = 1;
const STATUS_COLUMN: usize = 3;
// " / " before the filter text and the cursor after it.
const PROMPT_FRAME: usize = 4;
// Border and padding on each side of the picker: one column, two rows.
const PICKER_FRAME_COLUMNS: usize = 4;
const PICKER_FRAME_ROWS: u16 = 4;
// At 80 columns the mockup cuts NAMESPACE to this and gives NAME what is left.
const NAMESPACE_CUT: usize = 12;
const NAME_MIN: usize = 10;
const POPUP_WIDTH: u16 = 76;
const POPUP_MARGIN: u16 = 3;
const LABEL: usize = 11;
const INDENT: &str = "  ";
const DEEP: &str = "    ";
const GAP: &str = "   ";
const PICKER_WIDTH: u16 = 34;
const ALL_NAMESPACES: &str = "all namespaces";

type Cells = [String; COLUMNS.len()];

fn restarts_text(pod: &PodRow, now: Timestamp) -> String {
    match pod.last_restart {
        Some(at) if pod.restarts != 0 => format!("{} ({} ago)", pod.restarts, format_age(at, now)),
        _ => pod.restarts.to_string(),
    }
}

fn cells(pod: &PodRow, now: Timestamp) -> Cells {
    let age = pod
        .created
        .map_or_else(|| "<unknown>".into(), |c| format_age(c, now));
    [
        pod.namespace.clone(),
        pod.name.clone(),
        pod.ready.clone(),
        pod.status.clone(),
        restarts_text(pod, now),
        age,
    ]
}

fn total(widths: &[usize]) -> usize {
    widths.iter().sum::<usize>() + SPACING * widths.len().saturating_sub(1)
}

// Every column stays; when they don't fit, NAMESPACE and then NAME are cut with `…`.
fn widths(rows: &[Cells], room: usize) -> [usize; COLUMNS.len()] {
    let mut widths: [usize; COLUMNS.len()] = std::array::from_fn(|i| {
        let longest = rows.iter().map(|r| r[i].chars().count());
        longest.fold(COLUMNS[i].len(), usize::max)
    });
    if total(&widths) > room {
        widths[0] = widths[0].min(NAMESPACE_CUT);
        let others = total(&widths) - widths[1];
        widths[1] = room.saturating_sub(others).max(NAME_MIN).min(widths[1]);
    }
    widths
}

fn health_style(health: Health, t: &Theme) -> Style {
    match health {
        Health::Fine => t.ok,
        Health::Waiting => t.warn,
        Health::Failing => t.error,
        Health::Done => t.muted,
    }
}

fn scope_text(scope: Option<&str>) -> String {
    scope.map_or_else(|| ALL_NAMESPACES.into(), |ns| format!("namespace {ns}"))
}

fn title(app: &App, shown: usize, total: usize) -> String {
    let count = if app.filter.is_empty() {
        total.to_string()
    } else {
        format!("{shown} of {total} match")
    };
    format!("Pods · {} · {count}", scope_text(app.scope.as_deref()))
}

pub(super) fn command(app: &App) -> String {
    let pods = visible_pods(app);
    match pods.get(app.selected) {
        _ if app.picker.is_some() => "kubectl get namespaces".into(),
        Some(p) if app.detail => format!("kubectl describe pod {} -n {}", p.name, p.namespace),
        _ => {
            let base = match &app.scope {
                Some(ns) => format!("kubectl get pods -n {ns}"),
                None => "kubectl get pods -A".into(),
            };
            match app.filter.as_str() {
                "" => base,
                filter => format!("{base} | grep {filter}"),
            }
        }
    }
}

pub(super) fn draw_pods(frame: &mut Frame, area: Rect, app: &App, now: Timestamp) {
    let t = &app.theme;
    let pods = visible_pods(app);
    let mut block = titled_block(title(app, pods.len(), in_scope(app).count()), t);
    if area.width >= WIDE {
        let keys = vec![
            Span::styled(" / filter · n namespace ", t.muted),
            Span::styled("─", t.border),
        ];
        block = block.title_top(Line::from(keys).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let prompt = app.typing || !app.filter.is_empty();
    let body = Rect {
        height: inner.height.saturating_sub(u16::from(prompt)),
        ..inner
    };
    let rows: Vec<(&PodRow, Cells)> = pods.iter().map(|&p| (p, cells(p, now))).collect();
    let room = usize::from(body.width).saturating_sub(MARKER_WIDTH);
    // Sized from every pod, so filtering or an empty namespace does not move the columns.
    let all: Vec<Cells> = app.pods.iter().map(|p| cells(p, now)).collect();
    let widths = widths(&all, room);
    draw_table(frame, body, app, &rows, &widths);
    let rows_room = usize::from(body.height.saturating_sub(1));
    if rows.len() > rows_room {
        draw_scrollbar(frame, area, app.selected, rows.len(), t);
    }
    if pods.is_empty() {
        draw_empty(frame, body, app);
    }
    if prompt {
        draw_prompt(frame, inner, app);
    }
    if let Some(pod) = app.detail.then(|| pods.get(app.selected)).flatten() {
        draw_detail(frame, inner, pod, t);
    }
    if let Some(at) = app.picker {
        draw_picker(frame, inner, app, at);
    }
}

fn draw_table(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    rows: &[(&PodRow, Cells)],
    widths: &[usize],
) {
    let t = &app.theme;
    let header = Row::new(COLUMNS).style(t.muted);
    let body = rows.iter().map(|(pod, cells)| {
        let cell = |(i, (text, &w)): (usize, (&String, &usize))| {
            let style = if i == STATUS_COLUMN {
                health_style(pod.health, t)
            } else {
                t.text
            };
            Cell::from(fit_text(text, w)).style(style)
        };
        Row::new(cells.iter().zip(widths).enumerate().map(cell))
    });
    let table = selectable_table(body, header, widths, SPACING, t);
    let mut state = TableState::default().with_selected(Some(app.selected));
    frame.render_stateful_widget(table, area, &mut state);
}

fn draw_prompt(frame: &mut Frame, inner: Rect, app: &App) {
    let t = &app.theme;
    let area = Rect {
        y: inner.bottom().saturating_sub(1),
        height: 1,
        ..inner
    };
    let cursor = if app.typing { "█" } else { "" };
    let room = usize::from(area.width).saturating_sub(PROMPT_FRAME);
    let line = Line::from(vec![
        Span::styled(" / ", t.muted),
        Span::styled(fit_text(&app.filter, room), t.text),
        Span::styled(cursor, t.text),
    ]);
    frame.render_widget(line, area);
}

// "a", "a and b", "a, b and c".
fn spoken_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn empty_lines(app: &App, width: usize) -> Vec<(String, bool)> {
    let loaded = "The list is loaded; there is just nothing running here.";
    if !app.filter.is_empty() {
        return vec![
            (format!("No pod name contains \"{}\".", app.filter), true),
            (String::new(), false),
            ("esc  clear the filter".into(), false),
        ];
    }
    let Some(ns) = &app.scope else {
        return vec![
            ("No pods in any namespace.".into(), true),
            (String::new(), false),
            (loaded.into(), false),
        ];
    };
    let mut others: Vec<String> = app.pods.iter().map(|p| p.namespace.clone()).collect();
    others.dedup();
    others.retain(|n| n != ns);
    let short = "n  pick another namespace";
    let long = format!("{short} ({} have pods)", spoken_list(&others));
    let pick = if others.is_empty() || long.chars().count() > width {
        short.into()
    } else {
        long
    };
    vec![
        (format!("No pods in namespace {ns}."), true),
        (String::new(), false),
        (loaded.into(), false),
        (pick, false),
    ]
}

fn draw_empty(frame: &mut Frame, body: Rect, app: &App) {
    let t = &app.theme;
    let width = usize::from(body.width);
    let lines: Vec<Line> = empty_lines(app, width)
        .into_iter()
        .map(|(text, main)| {
            Line::styled(fit_text(&text, width), if main { t.text } else { t.muted })
        })
        .collect();
    let height = height(&lines);
    let text = Paragraph::new(lines).alignment(Alignment::Center);
    frame.render_widget(text, body.centered_vertically(Constraint::Length(height)));
}

type Explanation = (&'static [&'static str], &'static [&'static str]);

// One or two sentences per status kubectl prints; Init:* and exit codes are matched below.
const EXPLANATIONS: [Explanation; 15] = [
    (
        &["ContainerCreating"],
        &["The container is being set up: its image is pulled and its volumes mounted."],
    ),
    (
        &["PodInitializing"],
        &["The init containers have finished; the main containers start next."],
    ),
    (
        &["Running"],
        &["Every container has started and is running."],
    ),
    (
        &["Pending"],
        &[
            "Kubernetes accepted the pod but has not started it yet:",
            "it waits for a node with room, or for its images.",
        ],
    ),
    (
        &["Completed", "Succeeded"],
        &[
            "Every container finished its work and exited successfully.",
            "This is normal for a Job; the pod does not run again.",
        ],
    ),
    (
        &["CrashLoopBackOff"],
        &[
            "The container starts, exits with an error, and is restarted.",
            "Kubernetes waits longer before each new try (up to 5 minutes).",
        ],
    ),
    (
        &["Error"],
        &[
            "The container exited with an error.",
            "Kubernetes restarts it if the pod's restart policy allows.",
        ],
    ),
    (
        &["OOMKilled"],
        &["The container used more memory than its limit and was stopped."],
    ),
    (
        &["ImagePullBackOff", "ErrImagePull"],
        &[
            "The container image could not be downloaded.",
            "Check the image name and tag, and access to the registry.",
        ],
    ),
    (
        &["CreateContainerConfigError"],
        &[
            "The container cannot be created: a Secret or ConfigMap",
            "it needs is missing or lacks a key.",
        ],
    ),
    (
        &["Terminating"],
        &["The pod is being deleted and gives its containers time to stop."],
    ),
    (
        &["NotReady"],
        &[
            "A container runs but does not pass its readiness check,",
            "so the pod gets no traffic yet.",
        ],
    ),
    (
        &["Unknown"],
        &["The node running this pod stopped reporting, so its state is unknown."],
    ),
    (
        &["Evicted"],
        &["The node ran short of memory or disk and removed this pod."],
    ),
    (
        &["SchedulingGated"],
        &[
            "The pod waits for its scheduling gates to be removed",
            "before Kubernetes picks a node for it.",
        ],
    ),
];

pub(super) fn explain(pod: &PodRow) -> &'static [&'static str] {
    let status = pod.status.as_str();
    if let Some((_, lines)) = EXPLANATIONS
        .iter()
        .find(|(names, _)| names.contains(&status))
    {
        return lines;
    }
    match status {
        s if s.starts_with("Init:") && pod.health == Health::Waiting => &[
            "Init containers run first, one after another, before the",
            "main containers; they have not all finished yet.",
        ],
        s if s.starts_with("Init:") => &[
            "An init container, which must finish before the main containers",
            "start, failed. Its logs say why.",
        ],
        s if s.starts_with("ExitCode:") || s.starts_with("Signal:") => {
            &["The container exited with an error."]
        }
        _ => &["Kubernetes reports this status; the Events of kubectl describe say why."],
    }
}

fn next_step(pod: &PodRow) -> (String, &'static str) {
    let all = if pod.containers.len() > 1 {
        " --all-containers"
    } else {
        ""
    };
    let logs = format!("kubectl logs {} -n {}{all}", pod.name, pod.namespace);
    let crashed = pod.containers.iter().any(|c| c.last_run.is_some());
    match pod.health {
        Health::Failing if crashed => (
            format!("{logs} --previous"),
            "shows why the last run crashed",
        ),
        Health::Fine | Health::Done => (logs, "shows what the container printed"),
        _ => (
            format!("kubectl describe pod {} -n {}", pod.name, pod.namespace),
            "its Events list says what Kubernetes is waiting on",
        ),
    }
}

fn labelled(label: &str, value: Span<'static>, t: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{INDENT}{label:<LABEL$}"), t.muted),
        value,
    ])
}

fn plain(text: String, style: Style, width: usize) -> Line<'static> {
    Line::styled(fit_text(&text, width), style)
}

fn container_lines(pod: &PodRow, width: usize, t: &Theme) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for c in &pod.containers {
        let head = format!("{}{GAP}{}", c.name, c.image);
        let room = width.saturating_sub(INDENT.len() + LABEL);
        lines.push(labelled(
            "Container",
            Span::styled(fit_text(&head, room), t.text),
            t,
        ));
        let last = c
            .last_run
            .as_ref()
            .map_or_else(String::new, |l| format!("{GAP}last run {l}"));
        lines.push(plain(
            format!("{DEEP}restarts {}{last}", c.restarts),
            t.text,
            width,
        ));
        let ready = if c.ready { "yes" } else { "no" };
        lines.push(plain(format!("{DEEP}ready    {ready}"), t.text, width));
    }
    lines
}

fn detail_lines(pod: &PodRow, wide: bool, width: usize, t: &Theme) -> Vec<Line<'static>> {
    let room = width.saturating_sub(INDENT.len() + LABEL);
    let status = Span::styled(fit_text(&pod.status, room), health_style(pod.health, t));
    let mut lines = vec![
        labelled("Status", status, t),
        Line::styled(format!("{INDENT}What it means"), t.muted),
    ];
    lines.extend(
        explain(pod)
            .iter()
            .map(|l| plain(format!("{DEEP}{l}"), t.text, width)),
    );
    lines.push(Line::default());
    lines.extend(container_lines(pod, width, t));
    lines.push(Line::default());
    let place = format!("node {}{GAP}pod IP {}", pod.node, pod.ip);
    let room = width.saturating_sub(INDENT.len() + LABEL);
    lines.push(labelled(
        "Where",
        Span::styled(fit_text(&place, room), t.text),
        t,
    ));
    lines.push(Line::default());
    let (cmd, why) = next_step(pod);
    lines.extend([
        Line::styled(format!("{INDENT}Next step to learn"), t.muted),
        plain(format!("{DEEP}$ {cmd}"), t.accent, width),
        plain(format!("{DEEP}{why}"), t.muted, width),
    ]);
    if wide {
        lines.insert(0, Line::default());
        lines.push(Line::default());
    }
    lines
}

fn draw_detail(frame: &mut Frame, inner: Rect, pod: &PodRow, t: &Theme) {
    // The body's borders take two columns.
    let wide = inner.width + 2 >= WIDE;
    let width = POPUP_WIDTH.min(inner.width.saturating_sub(2 * POPUP_MARGIN));
    let lines = detail_lines(pod, wide, usize::from(width.saturating_sub(2)), t);
    let height = height(&lines).saturating_add(2).min(inner.height);
    let area = inner.centered(Constraint::Length(width), Constraint::Length(height));
    frame.render_widget(Clear, area);
    let title = format!("Pod · {}/{}", pod.namespace, pod.name);
    let block = popup_block(title, " esc close ", t);
    frame.render_widget(Paragraph::new(lines).style(t.popup).block(block), area);
}

fn draw_picker(frame: &mut Frame, inner: Rect, app: &App, at: usize) {
    let t = &app.theme;
    let width = PICKER_WIDTH.min(inner.width);
    let room = usize::from(width).saturating_sub(PICKER_FRAME_COLUMNS);
    let names = std::iter::once(ALL_NAMESPACES.to_owned()).chain(namespaces(app));
    let items: Vec<String> = names.map(|n| fit_text(&n, room)).collect();
    let rows = u16::try_from(items.len()).unwrap_or(u16::MAX);
    let height = rows.saturating_add(PICKER_FRAME_ROWS).min(inner.height);
    let area = inner.centered(Constraint::Length(width), Constraint::Length(height));
    frame.render_widget(Clear, area);
    let block = popup_block("Namespace", " ⏎ pick  esc ", t).padding(Padding::vertical(1));
    let list = List::new(items)
        .block(block)
        .style(t.popup)
        .highlight_symbol("▶ ")
        .highlight_spacing(HighlightSpacing::Always)
        .highlight_style(t.selected);
    let mut state = ListState::default().with_selected(Some(at));
    frame.render_stateful_widget(list, area, &mut state);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells_of(ns: &str, name: &str, restarts: &str) -> Cells {
        [ns, name, "1/1", "CrashLoopBackOff", restarts, "5m"].map(String::from)
    }

    #[test]
    fn widths_keep_every_column_and_cut_namespace_then_name() {
        let rows = [
            cells_of(
                "local-path-storage",
                "kube-controller-manager-k8rs-control-plane",
                "5 (2m ago)",
            ),
            cells_of("demo", "api", "0"),
        ];
        assert_eq!(widths(&rows, 117), [18, 42, 5, 16, 10, 3]);
        assert_eq!(widths(&rows, 77), [12, 26, 5, 16, 10, 3]);
        assert_eq!(widths(&rows, 20)[1], NAME_MIN);
        let short_names = [cells_of(&"x".repeat(63), "api", "0")];
        assert_eq!(widths(&short_names, 77)[..2], [NAMESPACE_CUT, "NAME".len()]);
    }

    #[test]
    fn restarts_show_how_long_ago_the_last_one_was() {
        let now = Timestamp::from_second(600).unwrap();
        let mut pod = PodRow {
            restarts: 5,
            last_restart: Some(Timestamp::from_second(480).unwrap()),
            ..PodRow::default()
        };
        assert_eq!(restarts_text(&pod, now), "5 (2m ago)");
        pod.restarts = 0;
        assert_eq!(restarts_text(&pod, now), "0");
        pod.last_restart = None;
        pod.restarts = 3;
        assert_eq!(restarts_text(&pod, now), "3");
    }

    #[test]
    fn spoken_list_joins_with_commas_and_and() {
        let list =
            |items: &[&str]| spoken_list(&items.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(list(&[]), "");
        assert_eq!(list(&["demo"]), "demo");
        assert_eq!(list(&["demo", "shop"]), "demo and shop");
        assert_eq!(
            list(&["demo", "kube-system", "shop"]),
            "demo, kube-system and shop"
        );
    }

    #[test]
    fn next_step_follows_the_pod_health() {
        let mut pod = PodRow {
            namespace: "demo".into(),
            name: "api".into(),
            health: Health::Failing,
            containers: vec![Default::default()],
            ..PodRow::default()
        };
        pod.containers[0].last_run = Some("Terminated · Error · exit code 1".into());
        assert_eq!(next_step(&pod).0, "kubectl logs api -n demo --previous");
        pod.containers[0].last_run = None;
        assert_eq!(next_step(&pod).0, "kubectl describe pod api -n demo");
        pod.health = Health::Fine;
        pod.containers.push(Default::default());
        assert_eq!(
            next_step(&pod).0,
            "kubectl logs api -n demo --all-containers"
        );
    }

    #[test]
    fn explain_has_a_sentence_for_init_progress_and_failure() {
        let pod = |status: &str, health| PodRow {
            status: status.into(),
            health,
            ..PodRow::default()
        };
        assert!(
            explain(&pod("Init:0/2", Health::Waiting))[0].starts_with("Init containers run first")
        );
        assert!(explain(&pod("Init:Error", Health::Failing))[0].starts_with("An init container"));
        assert!(explain(&pod("Whatever", Health::Failing))[0].starts_with("Kubernetes reports"));
        for status in [
            "ContainerCreating",
            "PodInitializing",
            "Succeeded",
            "ErrImagePull",
        ] {
            assert!(!explain(&pod(status, Health::Waiting))[0].starts_with("Kubernetes reports"));
        }
    }
}
