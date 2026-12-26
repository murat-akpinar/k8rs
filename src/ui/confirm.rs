use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use super::guard::{BORDERS, LABEL, TEXT_ROOM, WIDTH, labelled, typed_name};
use super::problems::wrap;
use super::resources::{mark_style, mark_symbol};
use super::{fit_text, height, popup_block};
use crate::app::{App, Confirm, Stage, Status, delete_warnings, hard_wrap, shown_name};
use crate::k8s::{Mark, bounded};
use crate::ops::{ObjectRef, Op, Target};
use crate::theme::Theme;

pub const RESTART: &str = "⏎ restart";
const SCALE: &str = "⏎ scale";
const DELETE: &str = "⏎ delete";
const CORDON: &str = "⏎ cordon";
const UNCORDON: &str = "⏎ uncordon";
const ASKING: &str = "Asking Kubernetes whether it would accept this (dry-run)…";
const GOING_ON: &str = "◌";
// The mark and the space after it.
const MARK_WIDTH: usize = 2;
const SENTENCE_ROOM: usize = TEXT_ROOM - 1;
// Room for the longest sentence with a name of `LABEL_MAX` in it.
const SENTENCE_ROWS: usize = 4;
const REASON_ROWS: usize = 3;
const CONTEXT_ROWS: usize = 2;
const POD_NAME_MAX: usize = 60;
// Leaves the pod's sentence two rows when the name stands whole under it.
const OWNER_NAME_MAX: usize = 38;
// The end of a name that `Object` shows whole.
const TYPED_ROWS: usize = 2;
// A namespace of 63 characters, the slash and a name of 253.
const OBJECT_ROWS: usize = 6;
// The two `─` before the status line's text, and the least that closes the rule after it.
const RULE_START: u16 = 2;
const RULE_ENDS: usize = 4;

fn symbol(mark: Option<Mark>) -> &'static str {
    mark.map_or(GOING_ON, mark_symbol)
}

fn style(mark: Option<Mark>, t: &Theme) -> Style {
    mark.map_or(t.accent, |mark| mark_style(t, mark))
}

// To the number, which is still there to be changed.
pub fn goes_back(c: &Confirm) -> bool {
    matches!(c.op, Op::Scale { .. })
}

fn enter(c: &Confirm) -> &'static str {
    match c.op {
        Op::RolloutRestart { .. } => RESTART,
        Op::Scale { .. } => SCALE,
        Op::DeletePod { .. } => DELETE,
        Op::Cordon { cordon: true, .. } => CORDON,
        Op::Cordon { cordon: false, .. } => UNCORDON,
    }
}

fn esc(c: &Confirm) -> Option<&'static str> {
    match c.stage {
        Stage::Sending => None,
        _ if c.can_cancel() && goes_back(c) => Some("esc back"),
        _ if c.can_cancel() => Some("esc cancel"),
        _ => Some("esc close"),
    }
}

// `Enter` is named only once it works.
fn border_hints(c: &Confirm) -> impl Iterator<Item = &'static str> {
    c.can_confirm().then(|| enter(c)).into_iter().chain(esc(c))
}

pub fn hints(c: &Confirm) -> Vec<&'static str> {
    if c.stage == Stage::Sending {
        return vec!["Ctrl+C quit"];
    }
    let more = ["? help", "q quit"].into_iter().filter(|_| !c.has_input());
    border_hints(c).chain(more).collect()
}

fn cut_rows(text: &str, width: usize, most: usize) -> Vec<String> {
    let mut rows = wrap(text, width);
    if rows.len() > most {
        rows.truncate(most);
        if let Some(last) = rows.last_mut() {
            *last = fit_text(&format!("{last} …"), width);
        }
    }
    rows
}

fn answer(c: &Confirm, t: &Theme) -> Vec<Line<'static>> {
    let (mark, message) = match &c.stage {
        Stage::Asking => (None, ASKING),
        Stage::Sending => (None, "Sending…"),
        Stage::Answered(v) if v.allowed => (Some(Mark::Ok), v.message.as_str()),
        Stage::Answered(v) => (Some(Mark::Error), v.message.as_str()),
    };
    marked_text(mark, message, t)
}

// The first line of a message is the sentence of docs/screens.md, the others are reasons.
pub(super) fn marked_text(mark: Option<Mark>, message: &str, t: &Theme) -> Vec<Line<'static>> {
    let width = TEXT_ROOM - MARK_WIDTH;
    let rows = message.lines().enumerate().flat_map(|(i, line)| {
        let most = if i == 0 { SENTENCE_ROWS } else { REASON_ROWS };
        let rows = cut_rows(line, width, most);
        rows.into_iter()
            .enumerate()
            .map(move |(j, row)| (i, j, row))
    });
    let line = |(i, j, row): (usize, usize, String)| {
        let lead = if (i, j) == (0, 0) { symbol(mark) } else { " " };
        let text = if i == 0 { style(mark, t) } else { t.text };
        Line::from(vec![
            Span::styled(format!("  {lead} "), style(mark, t)),
            Span::styled(row, text),
        ])
    };
    rows.map(line).collect()
}

// A name that needs more rows keeps its end: that is where long names differ.
fn name_rows(label: &str, name: &str, most: usize, t: &Theme) -> Vec<Line<'static>> {
    let room = TEXT_ROOM - LABEL - 1;
    let rows = hard_wrap(name, room, room);
    let from = rows.len().saturating_sub(most);
    let mut kept: Vec<String> = rows[from..].iter().map(|row| (*row).to_owned()).collect();
    if from > 0 {
        kept[0].insert(0, '…');
    }
    let kept: Vec<&str> = kept.iter().map(String::as_str).collect();
    labelled(label, &kept, t)
}

fn whole_name(object: &ObjectRef) -> String {
    match object.namespace {
        Some(namespace) => bounded(&format!("{namespace}/{}", object.name)),
        None => bounded(object.name),
    }
}

fn title(verb: &str, object: &ObjectRef) -> String {
    format!("{verb} · {} · {}", object.kind(), whole_name(object))
}

fn title_cuts(verb: &str, object: &ObjectRef) -> bool {
    title(verb, object).chars().count() > TEXT_ROOM
}

pub(super) fn object_rows(
    verb: &str,
    object: &ObjectRef,
    most: usize,
    t: &Theme,
) -> Vec<Line<'static>> {
    if !title_cuts(verb, object) {
        return Vec::new();
    }
    name_rows("Object", &whole_name(object), most, t)
}

// Whose pod it is, when the dialog was opened on one.
pub(super) fn pod_text(verb: &str, pod: Option<&str>, target: &Target) -> Option<String> {
    let pod = fit_text(&bounded(pod?), POD_NAME_MAX);
    let kind = target.kind.kind();
    let mut owner = target.label();
    if title_cuts(verb, &target.object()) {
        owner = fit_text(&owner, OWNER_NAME_MAX);
    }
    Some(format!("{pod} belongs to the {kind} {owner}."))
}

pub(super) fn sentence(text: &str, t: &Theme) -> Vec<Line<'static>> {
    let rows = wrap(text, SENTENCE_ROOM).into_iter();
    rows.map(|row| Line::styled(format!("  {row}"), t.text))
        .collect()
}

fn name_input(c: &Confirm, t: &Theme) -> Vec<Line<'static>> {
    let mut rows = typed_name(&c.typed, TYPED_ROWS, t);
    if !c.name_matches() {
        let object = c.op.object();
        let kind = match c.op {
            Op::DeletePod { .. } => "pod",
            _ => object.kind(),
        };
        let how = format!("Type the {kind}'s name to {} it.", c.op.verb());
        rows.extend(labelled("", &[how.as_str()], t));
    }
    rows
}

fn verb(c: &Confirm) -> &'static str {
    match c.op {
        Op::RolloutRestart { .. } => "Restart",
        Op::Scale { .. } => "Scale",
        Op::DeletePod { .. } => "Delete",
        Op::Cordon { cordon: true, .. } => "Close to new pods",
        Op::Cordon { cordon: false, .. } => "Open to new pods",
    }
}

fn lines(app: &App, c: &Confirm, object_most: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let owner = c.op.workload();
    let pod = owner.and_then(|owner| pod_text(verb(c), c.pod.as_deref(), owner));
    let mut lines = vec![Line::default()];
    let told = pod.iter().chain(&c.consequence);
    lines.extend(told.flat_map(|text| sentence(text, t)));
    if lines.len() > 1 {
        lines.push(Line::default());
    }
    let warnings = delete_warnings(app, c);
    if !warnings.is_empty() {
        let rows = |text: &String| marked_text(Some(Mark::Warn), text, t);
        lines.extend(warnings.iter().flat_map(rows));
        lines.push(Line::default());
    }
    lines.extend(object_rows(verb(c), &c.op.object(), object_most, t));
    let context = shown_name(&app.raw_context);
    lines.extend(name_rows("Context", &context, CONTEXT_ROWS, t));
    lines.push(Line::default());
    lines.extend(answer(c, t));
    lines.push(Line::default());
    if c.has_input() {
        lines.extend(name_input(c, t));
        lines.push(Line::default());
    }
    lines
}

pub fn draw_confirm(frame: &mut Frame, body: Rect, app: &App, c: &Confirm) {
    let keys: Vec<&str> = border_hints(c).collect();
    draw_dialog(
        frame,
        body,
        (verb(c), &c.op.object(), &keys),
        |most| lines(app, c, most),
        &app.theme,
    );
}

// What does not fit gives up its empty rows first, then the start of the object's name.
fn fit_lines(lines: impl Fn(usize) -> Vec<Line<'static>>, room: usize) -> Vec<Line<'static>> {
    let all = lines(usize::MAX);
    if all.len() <= room {
        return all;
    }
    let full = |most| {
        let mut kept = lines(most);
        kept.retain(|line| line.width() > 0);
        kept
    };
    let most = (1..=OBJECT_ROWS)
        .rev()
        .find(|most| full(*most).len() <= room);
    full(most.unwrap_or(1))
}

// `lines` builds the text with at most that many rows for the object's name.
pub(super) fn draw_dialog(
    frame: &mut Frame,
    body: Rect,
    (verb, object, keys): (&str, &ObjectRef, &[&str]),
    lines: impl Fn(usize) -> Vec<Line<'static>>,
    t: &Theme,
) {
    let lines = fit_lines(lines, usize::from(body.height.saturating_sub(BORDERS)));
    let high = height(&lines).saturating_add(BORDERS);
    let title = fit_text(&title(verb, object), TEXT_ROOM);
    let keys = match keys {
        [] => String::new(),
        keys => format!(" {} ", keys.join("   ")),
    };
    let area = body.centered(Constraint::Length(WIDTH), Constraint::Length(high));
    frame.render_widget(Clear, area);
    let block = popup_block(title, &keys, t);
    let text = Paragraph::new(lines).style(t.popup).block(block);
    frame.render_widget(text, area);
}

pub fn draw_status(frame: &mut Frame, rule: Rect, status: &Status, t: &Theme) {
    let symbol = symbol(status.mark);
    let room = usize::from(rule.width).saturating_sub(RULE_ENDS + MARK_WIDTH);
    let text = format!(
        " {symbol} {} ",
        fit_text(&status.text, room.saturating_sub(2))
    );
    let line = Line::styled(text, style(status.mark, t));
    let width = u16::try_from(line.width()).unwrap_or(u16::MAX);
    let start = RULE_START.min(rule.width);
    let area = Rect {
        x: rule.x + start,
        width: width.min(rule.width - start),
        ..rule
    };
    frame.render_widget(line, area);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::app::{Stage, Status, offers_restart};
    use crate::app::{Tab, give_ops, handle_key};
    use crate::k8s::{Mark, TableRow};
    use crate::ops::{Verdict, Workload};
    use crate::theme::{Flavour, theme};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};

    fn screen(width: u16, height: u16, app: &App) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    fn on_web() -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), "kind-k8rs".into(), "s".into());
        a.tab = Tab::Resources;
        a.resources.listed = true;
        a.resources.rows = vec![TableRow {
            namespace: Some("lab".into()),
            name: "web".into(),
            uid: Some("u".into()),
            cells: ["2/2", "2", "2"].map(String::from).to_vec(),
            ..TableRow::default()
        }];
        give_ops(&mut a);
        a
    }

    fn dialog(stage: Stage) -> App {
        let mut a = on_web();
        a.confirm = Some(Confirm {
            owner: None,
            replica_sets: Ok(std::collections::HashMap::new()),
            id: 1,
            op: Op::restart(Target {
                kind: Workload::Deployment,
                namespace: "lab".into(),
                name: "web".into(),
                uid: "u".into(),
            }),
            pod: None,
            consequence: Some(
                "Kubernetes replaces the 2 pods of lab/web with new ones, a few at a time. \
                 Nothing else about lab/web changes."
                    .into(),
            ),
            stage,
            seen: false,
            needs_name: false,
            typed: String::new(),
            before: Default::default(),
        });
        a
    }

    fn answered(allowed: bool, message: &str) -> Stage {
        Stage::Answered(Verdict {
            allowed,
            message: message.into(),
        })
    }

    #[test]
    fn the_dialog_is_drawn_as_in_the_mockup_at_80x24() {
        let a = dialog(answered(
            true,
            "Dry-run passed: Kubernetes would accept this.",
        ));
        let rows = screen(80, 24, &a);
        let box_rows: Vec<String> = rows
            .iter()
            .map(|r| r.chars().skip(4).take(72).collect::<String>())
            .skip_while(|r| !r.starts_with("╭─ Restart"))
            .take(10)
            .collect();
        assert_eq!(
            box_rows,
            [
                "╭─ Restart · Deployment · lab/web ─────────────────────────────────────╮",
                "│                                                                      │",
                "│  Kubernetes replaces the 2 pods of lab/web with new ones, a few at   │",
                "│  a time. Nothing else about lab/web changes.                         │",
                "│                                                                      │",
                "│  Context  kind-k8rs                                                  │",
                "│                                                                      │",
                "│  ✓ Dry-run passed: Kubernetes would accept this.                     │",
                "│                                                                      │",
                "╰───────────────────────────────────────────── ⏎ restart   esc cancel ─╯",
            ],
            "{}",
            rows.join("\n")
        );
        assert!(rows[22].contains("$ kubectl rollout restart deployment web -n lab"));
        assert_eq!(
            rows[23].trim_end(),
            "  ⏎ restart  esc cancel  ? help  q quit"
        );
    }

    #[test]
    fn enter_is_named_only_when_it_works() {
        for (stage, says, border, keys) in [
            (
                Stage::Asking,
                "◌ Asking Kubernetes whether it would accept this (dry-run)…",
                "── esc cancel ─╯",
                "  esc cancel  ? help  q quit",
            ),
            (
                answered(false, "Not done.\nquota"),
                "× Not done.",
                "── esc close ─╯",
                "  esc close  ? help  q quit",
            ),
            (Stage::Sending, "◌ Sending…", "───────╯", "  Ctrl+C quit"),
        ] {
            let a = dialog(stage);
            let rows = screen(80, 24, &a);
            let all = rows.join("\n");
            assert!(all.contains(&format!("│  {says} ")), "{all}");
            assert!(all.contains(border) && !all.contains("⏎ restart"), "{all}");
            assert_eq!(rows[23].trim_end(), keys);
        }
    }

    #[test]
    fn a_long_answer_keeps_the_box_on_the_screen_and_every_part_in_it() {
        let reason = "exceeded quota ".repeat(40);
        let message = format!("Not done.\n{reason}\nThe audit log has no line for this result: x");
        let mut a = dialog(answered(false, &message));
        a.raw_context = "c".repeat(253);
        let c = a.confirm.as_mut().unwrap();
        c.pod = Some("p".repeat(253));
        let mut target = c.op.workload().unwrap().clone();
        target.name = "w".repeat(253);
        c.op = Op::restart(target);
        let all = screen(80, 24, &a).join("\n");
        assert_eq!(
            all.matches("exceeded quota").count(),
            12,
            "three rows: {all}"
        );
        for part in [
            "╭─ Restart · Deployment · lab/www",
            "ppp… ",
            "belongs to the Deployment",
            "Context",
            "× Not done.",
            "…",
            "The audit log has no line",
            "esc close ─╯",
        ] {
            assert!(all.contains(part), "{part}: {all}");
        }
    }

    #[test]
    fn a_refusal_keeps_its_last_sentence_with_the_longest_name() {
        let label = format!("lab/{}…", "w".repeat(55));
        let message = format!(
            "A restart of {label} would now do something else than it says above, so it was not \
             sent. Close this and choose restart again."
        );
        for context in ["kind-k8rs".to_owned(), "c".repeat(253)] {
            let mut a = dialog(answered(false, &message));
            a.raw_context = context;
            let c = a.confirm.as_mut().unwrap();
            let mut target = c.op.workload().unwrap().clone();
            target.name = "w".repeat(253);
            c.op = Op::restart(target);
            c.consequence = Some(format!(
                "Kubernetes replaces the 2 pods of {label} with new ones, a few at a time. \
                 Nothing else about {label} changes."
            ));
            let rows = screen(80, 24, &a);
            let inside = |r: &String| r.chars().skip(5).take(70).collect::<String>();
            let inside = rows.iter().map(inside).collect::<Vec<_>>().join(" ");
            let words: Vec<&str> = inside.split_whitespace().collect();
            let all = words.join(" ");
            assert!(
                all.contains("so it was not sent. Close this and choose restart again."),
                "{}",
                rows.join("\n")
            );
            assert!(all.contains("esc close"), "{}", rows.join("\n"));
        }
    }

    #[test]
    fn two_long_context_names_that_differ_at_the_end_look_different() {
        for (start, cut) in [(45, false), (60, false), (90, false), (200, true)] {
            for end in ["staging", "prod-eu"] {
                let mut a = dialog(Stage::Asking);
                a.raw_context = format!("{}-{end}", "c".repeat(start));
                let rows = screen(80, 24, &a);
                let first = rows.iter().position(|r| r.contains("  Context  ")).unwrap();
                let name: String = rows[first..first + 2]
                    .iter()
                    .map(|r| r.trim_matches([' ', '│']).trim_start_matches("Context"))
                    .map(str::trim)
                    .collect();
                assert!(name.ends_with(&format!("c-{end}")), "{name}");
                assert_eq!(name.starts_with('…'), cut, "{name}");
                assert!(cut || name == a.raw_context, "{name}");
            }
        }
    }

    // The whole text of a labelled row, joined from the rows it goes on in.
    pub(in crate::ui) fn text_of(label: &str, rows: &[String]) -> String {
        let inner = |r: &String| r.chars().skip(5).take(70).collect::<String>();
        let rows: Vec<String> = rows.iter().map(inner).collect();
        let first = rows
            .iter()
            .position(|r| r.starts_with(&format!("  {label:<9}")));
        let Some(first) = first else {
            return String::new();
        };
        let next = rows[first + 1..]
            .iter()
            .take_while(|r| r.starts_with(&" ".repeat(11)) && !r.trim().is_empty());
        std::iter::once(&rows[first])
            .chain(next)
            .map(|r| r[11..].trim())
            .collect()
    }

    #[test]
    fn a_restart_shows_a_name_whole_that_the_title_cuts() {
        use k8s_openapi::serde_json::json;
        let spec = |spec| json!({ "spec": spec });
        for (kind, object) in [
            (Workload::Deployment, spec(json!({"replicas": 20}))),
            (
                Workload::Deployment,
                spec(json!({"replicas": 20, "strategy": {"type": "Recreate"}})),
            ),
            (Workload::StatefulSet, spec(json!({"replicas": 20}))),
            (
                Workload::StatefulSet,
                spec(json!({"replicas": 20, "updateStrategy":
                    {"type": "RollingUpdate", "rollingUpdate": {"partition": 5}}})),
            ),
            (Workload::DaemonSet, spec(json!({}))),
        ] {
            for end in ["a", "b"] {
                let target = Target {
                    kind,
                    namespace: "n".repeat(63),
                    name: format!("{}{end}", "w".repeat(252)),
                    uid: "u".into(),
                };
                let mut a = dialog(answered(
                    true,
                    "Dry-run passed: Kubernetes would accept this.",
                ));
                a.raw_context = "c".repeat(253);
                let c = a.confirm.as_mut().unwrap();
                c.pod = Some("p".repeat(253));
                c.consequence = Some(crate::restart::consequence(&target, &object).unwrap());
                c.op = Op::restart(target);
                // Its notice takes the first row of the body.
                a.tab = Tab::Pods;
                a.pods_error = Some(crate::k8s::Failure {
                    kind: crate::k8s::ApiFailure::Denied,
                    text: "x".into(),
                });
                assert!(crate::app::stale_failure(&a).is_some());
                let rows = screen(80, 24, &a);
                let all = rows.join("\n");
                let whole = format!("{}/{}{end}", "n".repeat(63), "w".repeat(252));
                assert_eq!(text_of("Object", &rows), whole, "{all}");
                assert!(all.contains("✓ Dry-run passed"), "{all}");
            }
        }
    }

    #[test]
    fn the_object_row_is_there_only_when_the_title_cuts_the_name() {
        // "Restart · Deployment · lab/" is 27 of the title's 67 columns.
        for (long, shown) in [(40, false), (41, true)] {
            let mut a = dialog(Stage::Asking);
            let name = "w".repeat(long);
            let c = a.confirm.as_mut().unwrap();
            let mut target = c.op.workload().unwrap().clone();
            target.name = name.clone();
            c.op = Op::restart(target);
            let rows = screen(80, 24, &a);
            let expected = if shown {
                format!("lab/{name}")
            } else {
                String::new()
            };
            assert_eq!(text_of("Object", &rows), expected, "{}", rows.join("\n"));
        }
    }

    #[test]
    fn a_refusal_that_fills_the_window_keeps_the_end_of_the_name_and_the_last_reason() {
        let reason = "exceeded quota ".repeat(40);
        let message = format!("Not done.\n{reason}\nThe audit log has no line for this result: x");
        let mut a = dialog(answered(false, &message));
        a.raw_context = "c".repeat(253);
        let c = a.confirm.as_mut().unwrap();
        c.pod = Some("p".repeat(253));
        let mut target = c.op.workload().unwrap().clone();
        target.namespace = "n".repeat(63);
        target.name = format!("{}end", "w".repeat(250));
        c.op = Op::restart(target);
        let rows = screen(80, 24, &a);
        let all = rows.join("\n");
        let object = text_of("Object", &rows);
        assert!(object.starts_with('…') && object.ends_with("wend"), "{all}");
        assert!(all.contains("The audit log has no line"), "{all}");
    }

    #[test]
    fn a_dialog_opened_on_a_pod_names_it_first() {
        let mut a = dialog(Stage::Asking);
        a.confirm.as_mut().unwrap().pod = Some("web-1-x".into());
        let all = screen(80, 24, &a).join("\n");
        assert!(
            all.contains("│  web-1-x belongs to the Deployment lab/web. "),
            "{all}"
        );
    }

    #[test]
    fn the_status_line_stands_in_the_rule_above_the_command() {
        let mut a = on_web();
        for (mark, symbol) in [
            (Some(Mark::Ok), "✓"),
            (Some(Mark::Warn), "◷"),
            (Some(Mark::Error), "×"),
            (None, "◌"),
        ] {
            let text = "lab/web: restart accepted".into();
            a.status = Some(Status {
                mark,
                text,
                seen: true,
            });
            let rule = &screen(80, 24, &a)[21];
            assert!(
                rule.starts_with(&format!("── {symbol} lab/web: restart accepted ───")),
                "{rule}"
            );
            assert!(rule.ends_with('─'));
        }
        let clash = "Writes are off: two kubeconfig files use the same name (x shows which)";
        let mark = Some(Mark::Error);
        a.status = Some(Status {
            mark,
            text: clash.into(),
            seen: true,
        });
        assert!(screen(80, 24, &a)[21].contains(clash));
        a.status = Some(Status {
            mark,
            text: "x".repeat(400),
            seen: true,
        });
        assert!(screen(80, 24, &a)[21].ends_with("x… ──"));
    }

    fn press(a: &mut App, c: char) {
        handle_key(a, KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }

    #[test]
    fn the_restart_key_is_named_only_where_it_can_be_used() {
        let mut a = on_web();
        assert!(offers_restart(&a));
        let line = |a: &App| screen(120, 36, a)[35].trim_end().to_owned();
        assert!(
            line(&a).contains("y YAML   t restart   s scale   / filter"),
            "{}",
            line(&a)
        );
        press(&mut a, '?');
        let all = screen(120, 36, &a).join("\n");
        for part in [
            "t · s             restart · scale ",
            "k8rs changes the cluster only after you confirm.",
            "Every try is written to the audit log.",
        ] {
            assert!(all.contains(part), "{part}: {all}");
        }
    }

    #[test]
    fn the_help_says_what_stands_in_the_way_of_a_write() {
        let mut a = on_web();
        press(&mut a, '?');
        a.marks = crate::marks::Marks::of(&["kind-k8rs"]);
        let all = screen(120, 36, &a).join("\n");
        assert!(
            all.contains("Writes are off: this context is protected."),
            "{all}"
        );
        assert!(
            all.contains("Any write key asks for its name to turn them on. "),
            "{all}"
        );
        a.writes_on = true;
        assert!(
            screen(120, 36, &a)
                .join("\n")
                .contains("k8rs changes the cluster")
        );
        a.name_clash = true;
        let all = screen(120, 36, &a).join("\n");
        assert!(
            all.contains("Writes are off: two files use the same name."),
            "{all}"
        );
        assert!(
            all.contains("x shows which. Rename it, or start with one file. "),
            "{all}"
        );
        assert!(!all.contains("restart"), "{all}");
        a.read_only = true;
        let all = screen(120, 36, &a).join("\n");
        assert!(
            all.contains("k8rs only reads. It never changes your cluster."),
            "{all}"
        );
        press(&mut a, '?');
        assert!(!screen(120, 36, &a)[35].contains("t restart"));
    }

    #[test]
    fn the_help_over_a_dialog_names_its_keys() {
        let mut a = dialog(answered(true, "m"));
        press(&mut a, '?');
        let all = screen(120, 36, &a).join("\n");
        assert!(all.contains("In a dialog"), "{all}");
        assert!(all.contains("Enter             restart "), "{all}");
        assert!(all.contains("Esc               cancel "), "{all}");
        assert!(!all.contains("switch tab"));
        a.confirm.as_mut().unwrap().stage = answered(false, "m");
        let all = screen(120, 36, &a).join("\n");
        assert!(
            !all.contains("Enter  ") && all.contains("Esc               close "),
            "{all}"
        );
    }

    #[test]
    fn a_pods_popup_names_the_owner_it_restarts() {
        use crate::app::apply_pods;
        use k8s_openapi::serde_json::{from_value, json};
        let pod = from_value(json!({"metadata": {"name": "db-0", "namespace": "lab",
            "ownerReferences": [{"apiVersion": "apps/v1", "kind": "StatefulSet", "name": "db",
                "uid": "u", "controller": true}]}}))
        .unwrap();
        let mut a = on_web();
        a.tab = Tab::Pods;
        apply_pods(&mut a, crate::k8s::KindUpdate::Listed(vec![pod]));
        for (w, h) in [(120, 36), (80, 24)] {
            a.detail = false;
            assert!(screen(w, h, &a)[usize::from(h) - 1].contains("⏎ detail"));
            assert!(screen(w, h, &a)[usize::from(h) - 1].contains("t restart"));
            a.detail = true;
            let all = screen(w, h, &a).join("\n");
            assert!(
                all.contains("│  t restart  s scale  on the StatefulSet lab/db "),
                "{all}"
            );
            assert!(all.contains("│  l logs     d describe   y YAML "), "{all}");
        }
        a.read_only = true;
        assert!(!screen(120, 36, &a).join("\n").contains("t restart"));
    }

    fn pod(name: &str, status: k8s_openapi::serde_json::Value) -> k8s_openapi::api::core::v1::Pod {
        use k8s_openapi::serde_json::{from_value, json};
        from_value(
            json!({"metadata": {"name": name, "namespace": "lab", "uid": "u",
            "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet", "name": "web-1",
                "uid": "u-rs", "controller": true}]}, "status": status}),
        )
        .unwrap()
    }

    fn deleting(name: &str, consequence: &str) -> App {
        let passed = answered(true, "Dry-run passed: Kubernetes would accept this.");
        let mut a = dialog(passed);
        (a.tab, a.pods_listed) = (Tab::Pods, true);
        let c = a.confirm.as_mut().unwrap();
        c.op = Op::DeletePod {
            namespace: "lab".into(),
            name: name.into(),
            uid: "u".into(),
            gone: false,
        };
        c.needs_name = true;
        c.consequence = Some(consequence.into());
        a
    }

    fn boxed(rows: &[String]) -> Vec<String> {
        let inside = |r: &String| r.chars().skip(4).take(72).collect::<String>();
        let rows: Vec<String> = rows.iter().map(inside).collect();
        let top = rows.iter().position(|r| r.starts_with("╭─ Delete"));
        let end = rows
            .iter()
            .rposition(|r| r.ends_with("─╯") && r.contains("esc"));
        rows[top.unwrap()..=end.unwrap()].to_vec()
    }

    #[test]
    fn a_deletion_is_drawn_as_in_the_mockups() {
        use k8s_openapi::serde_json::json;
        let mut a = deleting(
            "crash",
            "lab/crash is gone for good: nothing starts it again.",
        );
        let mut crash = pod(
            "crash",
            json!({"phase": "Running", "containerStatuses": [{"name": "c", "image": "i",
                "imageID": "", "ready": false, "restartCount": 3,
                "state": {"waiting": {"reason": "CrashLoopBackOff"}}}]}),
        );
        crash.metadata.owner_references = None;
        a.pod_objs = vec![crash];
        let c = a.confirm.as_mut().unwrap();
        c.owner = Some(crate::owner::Owner::None);
        c.typed = "cra".into();
        let rows = screen(80, 24, &a);
        assert_eq!(
            boxed(&rows),
            [
                "╭─ Delete · Pod · lab/crash ───────────────────────────────────────────╮",
                "│                                                                      │",
                "│  lab/crash is gone for good: nothing starts it again.                │",
                "│                                                                      │",
                "│  ◷ It keeps crashing (CrashLoopBackOff). Deleting it will probably   │",
                "│    not fix that; read its logs first.                                │",
                "│                                                                      │",
                "│  Context  kind-k8rs                                                  │",
                "│                                                                      │",
                "│  ✓ Dry-run passed: Kubernetes would accept this.                     │",
                "│                                                                      │",
                "│  Name     cra▏                                                       │",
                "│           Type the pod's name to delete it.                          │",
                "│                                                                      │",
                "╰───────────────────────────────────────────────────────── esc cancel ─╯",
            ],
            "{}",
            rows.join("\n")
        );
        assert!(rows[22].contains("$ kubectl delete pod crash -n lab"));
    }

    fn of_web() -> Option<crate::owner::Owner> {
        Some(crate::owner::Owner::Workload(Target {
            kind: Workload::Deployment,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u-web".into(),
        }))
    }

    fn running() -> k8s_openapi::serde_json::Value {
        k8s_openapi::serde_json::json!({"phase": "Running",
            "conditions": [{"type": "Ready", "status": "True"}],
            "containerStatuses": [
                {"name": "a", "image": "i", "imageID": "", "ready": true, "restartCount": 0,
                    "state": {"running": {}}},
                {"name": "b", "image": "i", "imageID": "", "ready": false, "restartCount": 3,
                    "state": {"waiting": {"reason": "CrashLoopBackOff"}}}]})
    }

    #[test]
    fn enter_is_named_once_the_name_of_the_pod_is_typed() {
        let name = "web-55ff88695f-l9gft";
        let says = "A new pod replaces it: the Deployment lab/web starts one.";
        let mut a = deleting(name, says);
        let mut status = running();
        status["containerStatuses"].as_array_mut().unwrap().pop();
        a.pod_objs = vec![pod(name, status)];
        let c = a.confirm.as_mut().unwrap();
        (c.owner, c.typed) = (of_web(), name.into());
        let rows = screen(80, 24, &a);
        assert_eq!(
            boxed(&rows),
            [
                "╭─ Delete · Pod · lab/web-55ff88695f-l9gft ────────────────────────────╮",
                "│                                                                      │",
                "│  A new pod replaces it: the Deployment lab/web starts one.           │",
                "│                                                                      │",
                "│  ◷ It is the last running pod of lab/web. The service stops until    │",
                "│    the new one is ready.                                             │",
                "│                                                                      │",
                "│  Context  kind-k8rs                                                  │",
                "│                                                                      │",
                "│  ✓ Dry-run passed: Kubernetes would accept this.                     │",
                "│                                                                      │",
                "│  Name     web-55ff88695f-l9gft▏                                      │",
                "│                                                                      │",
                "╰────────────────────────────────────────────── ⏎ delete   esc cancel ─╯",
            ],
            "{}",
            rows.join("\n")
        );
    }

    #[test]
    fn a_deletion_with_long_names_and_both_warnings_fits_with_every_part() {
        // The longest name Kubernetes gives a pod it makes by itself.
        let (namespace, name) = ("n".repeat(63), format!("{}x", "w".repeat(62)));
        let owner = Target {
            namespace: namespace.clone(),
            name: "w".repeat(253),
            kind: Workload::Deployment,
            uid: "u-web".into(),
        };
        let mut a = deleting(&name, "");
        let mut this = pod(&name, running());
        this.metadata.namespace = Some(namespace.clone());
        let owner = crate::owner::Owner::Workload(owner);
        let says = crate::delete::consequence(&this, &owner).unwrap();
        a.pod_objs = vec![this];
        a.raw_context = "c".repeat(253);
        let c = a.confirm.as_mut().unwrap();
        (c.consequence, c.owner) = (Some(says), Some(owner));
        if let Op::DeletePod { namespace: ns, .. } = &mut c.op {
            ns.clone_from(&namespace);
        }
        for listed in [true, false] {
            a.pods_listed = listed;
            let rows = screen(80, 24, &a);
            let all = rows.join("\n");
            assert_eq!(all.contains("cannot read the pods"), !listed, "{all}");
            assert_eq!(
                text_of("Object", &rows),
                format!("{namespace}/{name}"),
                "{all}"
            );
            for part in [
                "starts one.",
                "ready.",
                "read its logs first.",
                "✓ Dry-run passed",
                "Type the pod's name",
                "esc cancel ─╯",
            ] {
                assert!(all.contains(part), "{part}: {all}");
            }
        }
    }

    #[test]
    fn the_delete_key_is_named_in_the_popup_and_the_help_only_where_it_works() {
        let mut a = on_web();
        a.tab = Tab::Pods;
        crate::app::apply_pods(
            &mut a,
            crate::k8s::KindUpdate::Listed(vec![pod("p", running())]),
        );
        for (w, h) in [(120, 36), (80, 24)] {
            a.detail = true;
            let all = screen(w, h, &a).join("\n");
            assert!(all.contains("│  Delete  delete this pod "), "{all}");
            for detail in [true, false] {
                a.detail = detail;
                press(&mut a, '?');
                let all = screen(w, h, &a).join("\n");
                assert!(all.contains("Delete            delete the pod "), "{all}");
                press(&mut a, '?');
            }
        }
        a.read_only = true;
        for detail in [true, false] {
            a.detail = detail;
            assert!(!screen(120, 36, &a).join("\n").contains("delete this pod"));
            press(&mut a, '?');
            assert!(!screen(120, 36, &a).join("\n").contains("delete the pod"));
            press(&mut a, '?');
        }
    }

    fn on_node(closed: bool) -> App {
        let mut a = on_web();
        a.tab = Tab::Nodes;
        let node = k8s_openapi::serde_json::from_value(k8s_openapi::serde_json::json!({
            "metadata": {"name": "worker-2", "uid": "u"}, "spec": {"unschedulable": closed}}));
        crate::app::apply_nodes(&mut a, crate::k8s::KindUpdate::Listed(vec![node.unwrap()]));
        a
    }

    fn cordoning(cordon: bool, consequence: &str) -> Vec<String> {
        let passed = answered(true, "Dry-run passed: Kubernetes would accept this.");
        let mut a = dialog(passed);
        a.tab = Tab::Nodes;
        let c = a.confirm.as_mut().unwrap();
        c.op = Op::Cordon {
            node: "worker-2".into(),
            uid: "u".into(),
            cordon,
        };
        c.consequence = Some(consequence.into());
        screen(80, 24, &a)
    }

    #[test]
    fn a_cordon_and_an_uncordon_are_drawn_as_in_the_mockups() {
        let rows = cordoning(
            true,
            "No new pods are placed on worker-2. The pods that run there stay. \
             Kubernetes calls this cordon.",
        );
        let all = rows.join("\n");
        for row in [
            "╭─ Close to new pods · Node · worker-2 ────────────────────────────────╮",
            "│  No new pods are placed on worker-2. The pods that run there stay.   │",
            "│  Kubernetes calls this cordon.                                       │",
            "╰────────────────────────────────────────────── ⏎ cordon   esc cancel ─╯",
        ] {
            assert!(all.contains(row), "{row}\n{all}");
        }
        assert!(rows[22].starts_with(" $ kubectl cordon worker-2 "), "{all}");

        let rows = cordoning(
            false,
            "worker-2 takes new pods again. Pods that left it do not come back by themselves. \
             Kubernetes calls this uncordon.",
        );
        let all = rows.join("\n");
        for row in [
            "╭─ Open to new pods · Node · worker-2 ─────────────────────────────────╮",
            "│  worker-2 takes new pods again. Pods that left it do not come back   │",
            "│  by themselves. Kubernetes calls this uncordon.                      │",
            "╰──────────────────────────────────────────── ⏎ uncordon   esc cancel ─╯",
        ] {
            assert!(all.contains(row), "{row}\n{all}");
        }
        assert!(
            rows[22].starts_with(" $ kubectl uncordon worker-2 "),
            "{all}"
        );
    }

    #[test]
    fn the_cordon_key_is_named_after_what_it_would_do_and_only_where_it_works() {
        for (closed, line, popup, help) in [
            (
                false,
                "o cordon",
                "o close to new pods",
                "o                 cordon ",
            ),
            (
                true,
                "o uncordon",
                "o open to new pods",
                "o                 uncordon ",
            ),
        ] {
            let mut a = on_node(closed);
            for (w, h, gap) in [(120, 36, "   "), (80, 24, "  ")] {
                let rows = screen(w, h, &a);
                let wanted = format!("⏎ detail{gap}{line}{gap}j/k move");
                assert!(
                    rows[usize::from(h) - 1].contains(&wanted),
                    "{}",
                    rows.join("\n")
                );
                for detail in [false, true] {
                    a.detail = detail;
                    press(&mut a, '?');
                    let all = screen(w, h, &a).join("\n");
                    assert!(all.contains(help), "{all}");
                    press(&mut a, '?');
                }
                let all = screen(w, h, &a).join("\n");
                let row = format!("│  d describe   y YAML   {popup} ");
                assert!(all.contains(&row), "{all}");
                a.detail = false;
            }
            a.read_only = true;
            for detail in [false, true] {
                a.detail = detail;
                assert!(
                    !screen(120, 36, &a)
                        .join("\n")
                        .contains(line.split(' ').nth(1).unwrap())
                );
                assert!(!screen(120, 36, &a).join("\n").contains(popup));
                press(&mut a, '?');
                assert!(!screen(120, 36, &a).join("\n").contains(help));
                press(&mut a, '?');
            }
        }
    }
}
