use ratatui::Frame;
use ratatui::layout::{Constraint, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::TableState;
use ratatui::widgets::{Cell, Clear, HighlightSpacing, List, ListState, Padding, Row};

use super::problems::{EVENTS_PURPOSE, sentence, wrap};
use super::resources::TITLE_FRAME;
use super::{
    MARKER_WIDTH, NAMESPACE_HINT, PopupText, WIDE, back_hint, draw_filter_prompt, draw_message,
    draw_popup, draw_scrollbar, fit_popup, fit_text, format_age, height, no_match_lines,
    popup_block, popup_chrome, selectable_table, titled_block,
};
use crate::app::{
    App, Picker, PodPick, PodSort, findings_of, in_scope, namespaces, owner_text, picker_row,
    pod_filter, pod_object, pod_scope, visible_pods,
};
use crate::k8s::{
    Health, PodRow, RowFilter, ShellCommand, filtered_command, filtered_list, named_command,
    strip_control,
};
use crate::rules::{Finding, INIT_LEAD, pod_findings};
use crate::theme::Theme;
use k8s_openapi::jiff::Timestamp;

const COLUMNS: [&str; 6] = ["NAMESPACE", "NAME", "READY", "STATUS", "RESTARTS", "AGE"];
const SPACING: usize = 1;
const STATUS_COLUMN: usize = 3;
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
    let count = if pod_filter(app).is_empty() {
        total.to_string()
    } else {
        format!("{shown} of {total} match")
    };
    let sort = match app.pod_sort {
        PodSort::Name => "",
        PodSort::Restarts => " · by restarts",
        PodSort::Age => " · newest first",
    };
    let whose = match &app.pods_of {
        Some(of) => match of.pick {
            PodPick::Labels(_) => format!("of {}", of.what),
            PodPick::Account(_) => format!("run as {}", of.what),
            PodPick::Node(_) => format!("on {} · {}", of.what, scope_text(pod_scope(app))),
        },
        None => scope_text(app.scope.as_deref()),
    };
    format!("Pods · {whose} · {count}{sort}")
}

// kubectl sorts the other way round, and by the first container only (docs/screens.md).
fn sort_flag(by: PodSort) -> &'static str {
    match by {
        PodSort::Name => "",
        PodSort::Restarts => " --sort-by='.status.containerStatuses[0].restartCount'",
        PodSort::Age => " --sort-by=.metadata.creationTimestamp",
    }
}

pub(super) fn command(app: &App) -> ShellCommand {
    let pods = visible_pods(app);
    match pods.get(app.selected) {
        _ if app.picker.is_some() => "kubectl get namespaces".into(),
        Some(p) if app.detail => describe_command(p),
        _ => list_command(app),
    }
}

fn list_command(app: &App) -> ShellCommand {
    let base = match pod_scope(app) {
        None => "kubectl get pods -A".into(),
        scope => ShellCommand::from("kubectl get pods").namespace(scope),
    };
    let (sort, text) = (sort_flag(app.pod_sort), pod_filter(app));
    let by_field = |field: String| {
        let base = base.clone().then(" --field-selector").word(&field);
        filtered_list(base.then(sort), text)
    };
    let selector = match app.pods_of.as_ref().map(|of| &of.pick) {
        None => return filtered_list(base.then(sort), text),
        Some(PodPick::Node(name)) => return by_field(format!("spec.nodeName={name}")),
        Some(PodPick::Account(name)) => {
            return by_field(format!("spec.serviceAccountName={name}"));
        }
        Some(PodPick::Labels(selector)) => selector,
    };
    // kubectl reads only the last `-l`, so a label filter joins the selector.
    let mut selector = selector.clone();
    let name = match RowFilter::of(text) {
        RowFilter::Labels(more) => {
            selector.extend(more);
            ""
        }
        RowFilter::Name(_) | RowFilter::Unfinished => text,
    };
    let labels = strip_control(&selector.to_string());
    filtered_command(base.then(" -l").word(&labels).then(sort), name)
}

fn border_hint(app: &App) -> String {
    let other = match app.pods_of {
        Some(_) => back_hint(app),
        None => NAMESPACE_HINT,
    };
    format!(" / filter · {other} ")
}

// `area` can lie under a notice; the popups take the whole `tab`.
pub(super) fn draw_pods(frame: &mut Frame, area: Rect, tab: Rect, app: &App, now: Timestamp) {
    let t = &app.theme;
    let pods = visible_pods(app);
    let hint = (area.width >= WIDE).then(|| border_hint(app));
    let reserved = hint.as_ref().map_or(0, |text| text.chars().count() + 1);
    let room = usize::from(area.width).saturating_sub(TITLE_FRAME + reserved);
    let title = title(app, pods.len(), in_scope(app).count());
    let mut block = titled_block(fit_text(&title, room), t);
    if let Some(text) = hint {
        let keys = vec![Span::styled(text, t.muted), Span::styled("─", t.border)];
        block = block.title_top(Line::from(keys).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let body = draw_filter_prompt(frame, inner, (pod_filter(app), app.typing), t);
    let rows: Vec<(&PodRow, Cells)> = pods.iter().map(|&p| (p, cells(p, now))).collect();
    let room = usize::from(body.width).saturating_sub(MARKER_WIDTH);
    // Sized from every pod (of the object), so filtering or an empty namespace does not move the columns.
    let all: Vec<Cells> = match &app.pods_of {
        Some(_) => in_scope(app).map(|p| cells(p, now)).collect(),
        None => app.pods.iter().map(|p| cells(p, now)).collect(),
    };
    let widths = widths(&all, room);
    draw_table(frame, body, app, &rows, &widths);
    let rows_room = usize::from(body.height.saturating_sub(1));
    if rows.len() > rows_room {
        draw_scrollbar(frame, area, app.selected, rows.len(), t);
    }
    if pods.is_empty() {
        draw_empty(frame, body, app);
    }
    let over = tab.inner(Margin::new(1, 1));
    if let Some(pod) = app.detail.then(|| pods.get(app.selected)).flatten() {
        draw_detail(frame, over, app, pod);
    }
    if let Some(p) = &app.picker {
        draw_picker(frame, over, app, p);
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
    let table = selectable_table(body, Some(header), widths, SPACING, t);
    let mut state = TableState::default().with_selected(Some(app.selected));
    frame.render_stateful_widget(table, area, &mut state);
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
    let filter = pod_filter(app);
    if !filter.is_empty() {
        return no_match_lines("pod", filter);
    }
    if let Some(of) = &app.pods_of {
        let stale = "The pod list is out of date, so one may be missing.";
        let none = match (&of.pick, &of.namespace) {
            (PodPick::Labels(_), _) => format!("No pod matches {}.", of.what),
            (PodPick::Account(_), _) => "No pod runs as this ServiceAccount.".into(),
            (PodPick::Node(_), None) => "No pod runs on this node.".into(),
            (PodPick::Node(_), Some(ns)) => format!("No pod of namespace {ns} runs on this node."),
        };
        let mut lines = vec![(none, true)];
        lines.extend(app.pods_error.as_ref().map(|_| (stale.into(), false)));
        lines.extend([(String::new(), false), ("esc  go back".into(), false)]);
        return lines;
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
    let lines = empty_lines(app, usize::from(body.width));
    draw_message(frame, body, &lines, &app.theme);
}

// What the rules say about this pod, as wrapped lines; nothing when no rule flags it.
fn why_lines(app: &App, pod: &PodRow, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut findings: Vec<Finding> = findings_of(app, &pod.namespace, &pod.name)
        .cloned()
        .collect();
    // Problems leaves out the pods of a failed Job, because the Job has a row; here they are explained.
    if findings.is_empty() {
        let object = pod_object(app, &pod.namespace, &pod.name);
        findings.extend(object.into_iter().flat_map(|p| pod_findings(p, app.now)));
    }
    for f in &findings {
        let text = match &f.container {
            Some(c) if !f.why.starts_with(INIT_LEAD) => format!("{c}: {}", sentence(&f.why)),
            _ => sentence(&f.why),
        };
        lines.extend(wrap(&text, width));
    }
    lines
}

fn describe_command(pod: &PodRow) -> ShellCommand {
    let scope = ShellCommand::default().namespace(Some(&pod.namespace));
    named_command("kubectl describe pod", &[&pod.name], scope)
}

fn next_step(pod: &PodRow) -> (ShellCommand, &'static str) {
    let all = if pod.containers.len() > 1 {
        " --all-containers"
    } else {
        ""
    };
    let flags = ShellCommand::default().namespace(Some(&pod.namespace));
    let logs = named_command("kubectl logs", &[&pod.name], flags.then(all));
    let crashed = pod.containers.iter().any(|c| c.last_run.is_some());
    let not_started = pod.containers.iter().any(|c| c.cannot_start);
    match pod.health {
        Health::Failing if not_started => (describe_command(pod), EVENTS_PURPOSE),
        Health::Failing if crashed => (logs.then(" --previous"), "shows why the last run crashed"),
        Health::Fine | Health::Done => (logs, "shows what the container printed"),
        _ => (describe_command(pod), EVENTS_PURPOSE),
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

fn detail_text(pod: &PodRow, why: &[String], owner: &str, width: usize, t: &Theme) -> PopupText {
    let room = width.saturating_sub(INDENT.len() + LABEL);
    let status = Span::styled(fit_text(&pod.status, room), health_style(pod.health, t));
    let mut top = vec![Line::default(), labelled("Status", status, t)];
    if !why.is_empty() {
        top.push(Line::styled(format!("{INDENT}What it means"), t.muted));
        top.extend(
            why.iter()
                .map(|l| plain(format!("{DEEP}{l}"), t.text, width)),
        );
    }
    top.push(Line::default());
    let place = format!("node {}{GAP}pod IP {}", pod.node, pod.ip);
    let place = Span::styled(fit_text(&place, room), t.text);
    let (cmd, why) = next_step(pod);
    let place = vec![
        Line::default(),
        labelled("Where", place, t),
        labelled("Owner", Span::styled(fit_text(owner, room), t.text), t),
        Line::default(),
    ];
    let end = vec![
        Line::styled(format!("{INDENT}Next step to learn"), t.muted),
        plain(format!("{DEEP}$ {cmd}"), t.accent, width),
        plain(format!("{DEEP}{why}"), t.muted, width),
        Line::default(),
    ];
    let cut = container_lines(pod, width, t);
    PopupText {
        top,
        cut,
        place,
        end,
    }
}

fn draw_detail(frame: &mut Frame, inner: Rect, app: &App, pod: &PodRow) {
    let t = &app.theme;
    // The body's borders take two columns.
    let wide = inner.width + 2 >= WIDE;
    let width = POPUP_WIDTH.min(inner.width.saturating_sub(2 * POPUP_MARGIN));
    let room = usize::from(width.saturating_sub(2));
    let why = why_lines(app, pod, room.saturating_sub(DEEP.len()));
    let chrome = popup_chrome(app);
    let rows_room = usize::from(inner.height.saturating_sub(chrome));
    let owner = owner_text(app, &pod.namespace, &pod.name);
    let text = detail_text(pod, &why, &owner, room, t);
    let lines = fit_popup(text, wide, rows_room);
    let height = height(&lines) + chrome;
    let area = inner.centered(Constraint::Length(width), Constraint::Length(height));
    let title = format!("Pod · {}/{}", pod.namespace, pod.name);
    draw_popup(frame, area, title, lines, app);
}

pub(super) fn draw_picker(frame: &mut Frame, inner: Rect, app: &App, p: &Picker) {
    let t = &app.theme;
    let width = PICKER_WIDTH.min(inner.width);
    let room = usize::from(width).saturating_sub(PICKER_FRAME_COLUMNS);
    let names = namespaces(app);
    let at = picker_row(&names, p);
    let items: Vec<String> = std::iter::once(ALL_NAMESPACES.to_owned())
        .chain(names)
        .map(|n| fit_text(&n, room))
        .collect();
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
        assert_eq!(
            next_step(&pod).1,
            "its Events list says what happened to it"
        );
        pod.health = Health::Fine;
        pod.containers.push(Default::default());
        assert_eq!(
            next_step(&pod).0,
            "kubectl logs api -n demo --all-containers"
        );
    }

    #[test]
    fn a_container_that_never_started_has_no_previous_log_to_show() {
        use k8s_openapi::serde_json::{from_value, json};
        let step = |reason: &str| {
            let run = json!({"terminated": {"exitCode": 128, "reason": reason}});
            let pod = from_value(json!({
                "metadata": {"name": "api", "namespace": "demo"},
                "spec": {"containers": [{"name": "app"}]},
                "status": {"phase": "Running", "containerStatuses": [{
                    "name": "app", "image": "", "imageID": "", "ready": false, "restartCount": 2,
                    "state": {"waiting": {"reason": "CrashLoopBackOff"}}, "lastState": run}]}
            }));
            next_step(&PodRow::from(&pod.unwrap())).0
        };
        assert_eq!(step("StartError"), "kubectl describe pod api -n demo");
        assert_eq!(step("Error"), "kubectl logs api -n demo --previous");
    }

    #[test]
    fn a_container_that_cannot_start_goes_before_one_that_restarted_once() {
        use k8s_openapi::serde_json::{from_value, json};
        let running = json!({"running": {}});
        let failed = json!({"terminated": {"exitCode": 128, "reason": "StartError"}});
        let waits = json!({"waiting": {"reason": "CrashLoopBackOff"}});
        let step = |app: [&_; 2], proxy: &_| {
            let old = json!({"terminated": {"exitCode": 1, "reason": "Error"}});
            let status = |name: &str, state: &_, last: &_| {
                json!({"name": name, "image": "", "imageID": "", "ready": false,
                    "restartCount": 1, "state": state, "lastState": last})
            };
            let pod = from_value(json!({
                "metadata": {"name": "api", "namespace": "demo"},
                "spec": {"containers": [{"name": "app"}, {"name": "proxy"}]},
                "status": {"phase": "Running", "containerStatuses": [
                    status("app", app[0], app[1]), status("proxy", proxy, &old)]}
            }));
            next_step(&PodRow::from(&pod.unwrap())).0
        };
        let describe = "kubectl describe pod api -n demo";
        assert_eq!(step([&waits, &failed], &running), describe);
        assert_eq!(step([&failed, &json!({})], &running), describe);
        // It started in the end, and the other one crashes.
        assert_eq!(
            step([&running, &failed], &waits),
            "kubectl logs api -n demo --all-containers --previous"
        );
    }

    #[test]
    fn a_pod_of_a_failed_job_is_explained_although_problems_lists_only_the_job() {
        use crate::app::refresh_problems;
        use crate::theme::{Flavour, theme};
        use k8s_openapi::serde_json::from_str;
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        app.now = "2027-01-01T00:00:00Z".parse().unwrap();
        app.pod_objs = vec![
            from_str(include_str!(
                "../../tests/fixtures/jobs/broken-job-pod.json"
            ))
            .unwrap(),
        ];
        app.job_objs =
            vec![from_str(include_str!("../../tests/fixtures/jobs/broken-job.json")).unwrap()];
        app.pods = vec![PodRow::from(&app.pod_objs[0])];
        let now = app.now;
        refresh_problems(&mut app, now);
        assert_eq!(app.problems.findings.len(), 1);
        let text = why_lines(&app, &app.pods[0], 70).join(" ");
        assert!(text.contains("exit code 1"), "{text}");
    }

    #[test]
    fn the_popup_names_a_crashed_init_container_once() {
        use crate::app::refresh_problems;
        use crate::theme::{Flavour, theme};
        let text = include_str!("../../tests/fixtures/pods/init-crash.json");
        let pod: k8s_openapi::api::core::v1::Pod = k8s_openapi::serde_json::from_str(text).unwrap();
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        (app.pods, app.pod_objs) = (vec![PodRow::from(&pod)], vec![pod]);
        refresh_problems(&mut app, "2027-01-01T00:00:00Z".parse().unwrap());
        assert_eq!(
            why_lines(&app, &app.pods[0], 90),
            ["Init container init crashed (exit code 1); the app has not started"]
        );
    }

    #[test]
    fn the_popup_text_is_the_findings_why_for_every_fixture() {
        use crate::app::refresh_problems;
        use crate::rules::pod_findings;
        use crate::theme::{Flavour, theme};
        use k8s_openapi::api::core::v1::Pod;
        use k8s_openapi::serde_json;
        let dir = format!("{}/tests/fixtures/pods", env!("CARGO_MANIFEST_DIR"));
        let now: Timestamp = "2027-01-01T00:00:00Z".parse().unwrap();
        let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let (mut checked, mut explained) = (0, 0);
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let pod: Pod = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
            (app.pods, app.pod_objs) = (vec![PodRow::from(&pod)], vec![pod.clone()]);
            refresh_problems(&mut app, now);
            let shown = squash(&why_lines(&app, &app.pods[0], 70).join(" "));
            let findings = pod_findings(&pod, now);
            let wanted: Vec<String> = findings.iter().map(|f| sentence(&f.why)).collect();
            assert_eq!(wanted.is_empty(), shown.is_empty(), "{path:?}");
            assert!(
                wanted.iter().all(|w| shown.contains(&squash(w))),
                "{path:?}"
            );
            checked += 1;
            explained += usize::from(!wanted.is_empty());
        }
        assert!(checked >= 16 && explained >= 11, "{checked} {explained}");
    }
}
