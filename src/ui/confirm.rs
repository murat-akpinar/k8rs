use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use super::guard::{BORDERS, LABEL, TEXT_ROOM, WIDTH, labelled, typed_name};
use super::problems::wrap;
use super::resources::{mark_style, mark_symbol};
use super::{fit_text, height, popup_block};
use crate::app::{App, Confirm, Stage, Status, hard_wrap, shown_name};
use crate::k8s::{Mark, bounded};
use crate::ops::{Op, Target};
use crate::theme::Theme;

pub const RESTART: &str = "⏎ restart";
const SCALE: &str = "⏎ scale";
const ASKING: &str = "Asking Kubernetes whether it would accept this (dry-run)…";
const GOING_ON: &str = "◌";
// The mark and the space after it.
const MARK_WIDTH: usize = 2;
const SENTENCE_ROOM: usize = TEXT_ROOM - 1;
const REASON_ROWS: usize = 3;
const CONTEXT_ROWS: usize = 2;
const POD_NAME_MAX: usize = 60;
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
        Op::RolloutRestart(_) => RESTART,
        Op::Scale { .. } => SCALE,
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
        let rows = cut_rows(line, width, REASON_ROWS);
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

// A longer name keeps its end: that is where names of one provider differ.
fn context_rows(name: &str) -> Vec<String> {
    let room = TEXT_ROOM - LABEL - 1;
    let rows = hard_wrap(name, room, room);
    let from = rows.len().saturating_sub(CONTEXT_ROWS);
    let mut kept: Vec<String> = rows[from..].iter().map(|row| (*row).to_owned()).collect();
    if from > 0 {
        kept[0].insert(0, '…');
    }
    kept
}

// Whose pod it is, when the dialog was opened on one.
pub(super) fn pod_text(pod: Option<&str>, target: &Target) -> Option<String> {
    let pod = fit_text(&bounded(pod?), POD_NAME_MAX);
    let kind = target.kind.kind();
    Some(format!("{pod} belongs to the {kind} {}.", target.label()))
}

pub(super) fn sentence(text: &str, t: &Theme) -> Vec<Line<'static>> {
    let rows = wrap(text, SENTENCE_ROOM).into_iter();
    rows.map(|row| Line::styled(format!("  {row}"), t.text))
        .collect()
}

fn name_input(c: &Confirm, t: &Theme) -> Vec<Line<'static>> {
    let mut rows = typed_name(&c.typed, t);
    if !c.name_matches() {
        let kind = c.op.target().kind.kind();
        let how = format!("Type the {kind}'s name to {} it.", c.op.verb());
        rows.extend(labelled("", &[how.as_str()], t));
    }
    rows
}

fn lines(app: &App, c: &Confirm) -> Vec<Line<'static>> {
    let t = &app.theme;
    let pod = pod_text(c.pod.as_deref(), c.op.target());
    let mut lines = vec![Line::default()];
    let told = pod.iter().chain(&c.consequence);
    lines.extend(told.flat_map(|text| sentence(text, t)));
    if lines.len() > 1 {
        lines.push(Line::default());
    }
    let context = context_rows(&shown_name(&app.raw_context));
    let context: Vec<&str> = context.iter().map(String::as_str).collect();
    lines.extend(labelled("Context", &context, t));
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
    let verb = match c.op {
        Op::RolloutRestart(_) => "Restart",
        Op::Scale { .. } => "Scale",
    };
    draw_dialog(
        frame,
        body,
        (verb, c.op.target(), &keys),
        lines(app, c),
        &app.theme,
    );
}

pub(super) fn draw_dialog(
    frame: &mut Frame,
    body: Rect,
    (verb, target, keys): (&str, &Target, &[&str]),
    mut lines: Vec<Line>,
    t: &Theme,
) {
    let high = |lines: &[Line]| height(lines).saturating_add(BORDERS);
    if high(&lines) > body.height {
        lines.retain(|line| line.width() > 0);
    }
    let title = format!("{verb} · {} · {}", target.kind.kind(), target.label());
    let title = fit_text(&title, TEXT_ROOM);
    let keys = match keys {
        [] => String::new(),
        keys => format!(" {} ", keys.join("   ")),
    };
    let area = body.centered(Constraint::Length(WIDTH), Constraint::Length(high(&lines)));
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
mod tests {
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
            id: 1,
            op: Op::RolloutRestart(Target {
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
        let mut target = c.op.target().clone();
        target.name = "w".repeat(253);
        c.op = Op::RolloutRestart(target);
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
            a.status = Some(Status { mark, text });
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
        });
        assert!(screen(80, 24, &a)[21].contains(clash));
        a.status = Some(Status {
            mark,
            text: "x".repeat(400),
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
}
