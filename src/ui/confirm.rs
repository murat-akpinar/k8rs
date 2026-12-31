use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use super::guard::{BORDERS, LABEL, TEXT_ROOM, WIDTH, labelled, typed_name};
use super::problems::wrap;
use super::resources::{mark_style, mark_symbol};
use super::{drain, edit, forward};
use super::{fit_text, height, popup_block, undo};
use crate::app::{
    App, Confirm, Stage, Status, delete_warnings, drain_warnings, hard_wrap, place_name,
    scale_warning,
};
use crate::approve::{NAME_ROOM, NAME_ROWS};
use crate::audit::told_name;
use crate::evict::End;
use crate::k8s::{ContextId, Mark, bounded};
use crate::ops::{ObjectRef, Op, Target};
use crate::theme::Theme;

pub const RESTART: &str = "⏎ restart";
const GO_BACK: &str = "⏎ go back";
const SCALE: &str = "⏎ scale";
pub const APPLY: &str = "⏎ apply";
const DELETE: &str = "⏎ delete";
const CORDON: &str = "⏎ cordon";
const UNCORDON: &str = "⏎ uncordon";
const SUSPEND: &str = "⏎ suspend";
const RESUME: &str = "⏎ resume";
const RUN_NOW: &str = "⏎ run now";
const DRAIN: &str = "⏎ drain";
const OPEN: &str = "⏎ open";
const FORWARD: &str = "⏎ forward";
const APPROVE: &str = "⏎ approve";
const ASKING: &str = "Asking Kubernetes whether it would accept this (dry-run)…";
const SHELL_WARNING: &str = "What you do in there changes the running container, and k8rs does not check it. The audit log records only the start and the end.";
const MISSED_START: &str = "A start it missed while it was suspended may happen right away.";
const GOING_ON: &str = "◌";
// The mark and the space after it.
const MARK_WIDTH: usize = 2;
const NAME_ROW: usize = TEXT_ROOM - LABEL - 1;
const SENTENCE_ROOM: usize = TEXT_ROOM - 1;
// Room for the longest sentence with a name of `LABEL_MAX` in it.
const SENTENCE_ROWS: usize = 4;
const REASON_ROWS: usize = 3;
const WARNING_ROWS: usize = 2;
const CONTEXT_ROWS: usize = 2;
const IMAGES: usize = 3;
const REQUEST: &str = "CertificateSigningRequest";
const POD_NAME_MAX: usize = 60;
// Leaves the pod's sentence two rows when the name stands whole under it.
const OWNER_NAME_MAX: usize = 38;
// The end of a name that `Object` shows whole.
const TYPED_ROWS: usize = 2;
// A namespace of 63 characters, the slash and a name of 253.
const OBJECT_ROWS: usize = 6;
// Asks for the shortest text: one row each for the object's name, the context's and the typed one.
const TIGHTEST: usize = 0;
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
        Op::RolloutUndo { .. } => GO_BACK,
        Op::Scale { .. } => SCALE,
        Op::Replace { .. } => APPLY,
        Op::DeletePod { .. } => DELETE,
        Op::Cordon { cordon: true, .. } => CORDON,
        Op::Cordon { cordon: false, .. } => UNCORDON,
        Op::Suspend { suspend: true, .. } => SUSPEND,
        Op::Suspend { suspend: false, .. } => RESUME,
        Op::RunNow { .. } => RUN_NOW,
        Op::Drain { .. } | Op::Evict { .. } => DRAIN,
        Op::Exec { .. } => OPEN,
        Op::PortForward { .. } => FORWARD,
        Op::ApproveCsr { .. } => APPROVE,
    }
}

fn esc(c: &Confirm) -> Option<&'static str> {
    match c.stage {
        Stage::Draining {
            stopping: false, ..
        } => Some("esc stop"),
        Stage::Sending | Stage::Draining { .. } => None,
        _ if c.can_cancel() && c.edit.is_some() => Some(edit::DISCARD),
        _ if c.can_cancel() && goes_back(c) => Some("esc back"),
        _ if c.can_cancel() || c.ports.is_some() => Some("esc cancel"),
        _ => Some("esc close"),
    }
}

// `Enter` is named only once it works.
fn border_hints(c: &Confirm) -> impl Iterator<Item = &'static str> {
    let fields = c.ports.as_ref().filter(|_| !c.is_running());
    let enter = c.can_confirm().then(|| enter(c)).into_iter();
    let other = fields.map(|_| forward::OTHER_FIELD);
    enter.chain(other).chain(esc(c))
}

pub fn hints(c: &Confirm) -> Vec<&'static str> {
    if let Some(keys) = edit::hints(c) {
        return keys;
    }
    if c.is_running() {
        return esc(c).into_iter().chain(["Ctrl+C quit"]).collect();
    }
    let more = ["? help", "q quit"]
        .into_iter()
        .filter(|_| !c.takes_letters());
    border_hints(c).chain(more).collect()
}

pub(super) fn cut_rows(text: &str, width: usize, most: usize) -> Vec<String> {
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
        // They have rows of their own.
        Stage::Draining { .. } | Stage::Ended(_) => return Vec::new(),
    };
    marked_text(mark, message, t)
}

// The first line of a message is the sentence of docs/screens.md, the others are reasons.
pub(super) fn marked_text(mark: Option<Mark>, message: &str, t: &Theme) -> Vec<Line<'static>> {
    marked_rows(mark, message, SENTENCE_ROWS, t)
}

fn marked_rows(
    mark: Option<Mark>,
    message: &str,
    sentence_most: usize,
    t: &Theme,
) -> Vec<Line<'static>> {
    let width = TEXT_ROOM - MARK_WIDTH;
    let rows = message.lines().enumerate().flat_map(|(i, line)| {
        let most = if i == 0 { sentence_most } else { REASON_ROWS };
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
    let room = NAME_ROW;
    if most <= 1 {
        return labelled(label, &[undo::fit_start(name, room).as_str()], t);
    }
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
        None => told_name(object.name),
    }
}

fn title(verb: &str, object: &ObjectRef) -> String {
    let kind = match object.kind() {
        REQUEST => "CSR",
        kind => kind,
    };
    format!("{verb} · {kind} · {}", whole_name(object))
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

fn name_input(c: &Confirm, most: usize, t: &Theme) -> Vec<Line<'static>> {
    let mut rows = typed_name(&c.typed, most, t);
    if !c.name_matches() {
        let object = c.op.object();
        let kind = match c.op {
            Op::DeletePod { .. } => "pod",
            Op::Drain { .. } => "node",
            Op::ApproveCsr { .. } => "request",
            _ => object.kind(),
        };
        let how = format!("Type the {kind}'s name to {} it.", c.op.verb());
        rows.extend(labelled("", &[how.as_str()], t));
    }
    rows
}

fn approval_rows(op: &Op, t: &Theme) -> Vec<Line<'static>> {
    let Op::ApproveCsr {
        approval: Some(approval),
        ..
    } = op
    else {
        return Vec::new();
    };
    let rows = [
        ("User", Some(&approval.user)),
        ("Groups", Some(&approval.groups)),
        ("Names", approval.names.as_ref()),
        ("Signer", Some(&approval.signer)),
        ("Asks for", Some(&approval.asks)),
    ];
    let sender = undo::fit_start(&approval.requester, NAME_ROOM);
    let rows = rows
        .into_iter()
        .filter_map(|(label, text)| Some((label, text?)));
    rows.flat_map(|(label, text)| name_rows(label, text, NAME_ROWS, t))
        .chain(labelled("Sent by", &[sender.as_str()], t))
        .collect()
}

fn verb(c: &Confirm) -> &'static str {
    match &c.stage {
        Stage::Draining { .. } => return "Draining",
        Stage::Ended(drained) if drained.end == End::Done => return "Drain done",
        Stage::Ended(_) => return "Drain stopped",
        _ => {}
    }
    match c.op {
        Op::RolloutRestart { .. } => "Restart",
        Op::RolloutUndo { .. } => "Go back",
        Op::Scale { .. } => "Scale",
        Op::Replace { .. } => "Edit",
        Op::DeletePod { .. } => "Delete",
        Op::Cordon { cordon: true, .. } => "Close to new pods",
        Op::Cordon { cordon: false, .. } => "Open to new pods",
        Op::Suspend { suspend: true, .. } => "Suspend",
        Op::Suspend { suspend: false, .. } => "Resume",
        Op::RunNow { .. } => "Run now",
        Op::Drain { .. } | Op::Evict { .. } => "Drain",
        Op::Exec { .. } => "Shell",
        Op::PortForward { .. } => forward::VERB,
        Op::ApproveCsr { .. } => "Approve",
    }
}

fn add_part(lines: &mut Vec<Line<'static>>, part: Vec<Line<'static>>) {
    if !part.is_empty() {
        lines.extend(part);
        lines.push(Line::default());
    }
}

fn warnings(app: &App, c: &Confirm, object_most: usize) -> Vec<String> {
    let shell = matches!(c.op, Op::Exec { .. }).then(|| SHELL_WARNING.into());
    let mut all = delete_warnings(app, c);
    all.extend(drain_warnings(app, c));
    all.extend(shell);
    // It belongs to the sentence above it, so it comes and goes with that.
    let resumes = matches!(c.op, Op::Suspend { suspend: false, .. }) && c.consequence.is_some();
    all.extend(resumes.then(|| MISSED_START.into()));
    // Where there is no room for all, the name of the object needs it more: the user has read this
    // line above the number already.
    if let Op::Scale { target, to, .. } = &c.op
        && object_most == usize::MAX
    {
        all.extend(scale_warning(app, target, Some(*to)));
    }
    if let Op::RunNow { run: Some(run), .. } = &c.op {
        all.extend(run.warnings.iter().cloned());
    }
    all
}

fn shell_text(op: &Op) -> Option<String> {
    let Op::Exec {
        container, command, ..
    } = op
    else {
        return None;
    };
    let (program, container) = (command.join(" "), bounded(container));
    Some(format!(
        "Opens {program} in the container {container}. k8rs steps aside until you type exit."
    ))
}

// The name and the path share the rows, so a long path never takes the place of the name.
fn context_rows(context: &ContextId, most: usize, t: &Theme) -> Vec<Line<'static>> {
    let place = place_name(context);
    if hard_wrap(&place, NAME_ROW, NAME_ROW).len() <= most {
        return name_rows("Context", &place, most, t);
    }
    // A wide letter can leave the last cell of a row empty.
    let room = most * NAME_ROW - (most - 1);
    name_rows("Context", &undo::fit_place(context, room), most, t)
}

// Where it happens, what Kubernetes says to it, and the name to type.
fn asked(app: &App, c: &Confirm, object_most: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let context = app.context_id();
    let few = |rows: usize| rows.min(object_most.saturating_add(1));
    let mut lines = context_rows(&context, few(CONTEXT_ROWS).max(1), t);
    lines.push(Line::default());
    add_part(&mut lines, answer(c, t));
    if c.has_input() {
        lines.extend(name_input(c, few(TYPED_ROWS), t));
        // An approval has one row too many for 80×24 with it.
        if !matches!(c.op, Op::ApproveCsr { .. }) {
            lines.push(Line::default());
        }
    }
    lines
}

fn warning_rows(app: &App, c: &Confirm, object_most: usize) -> Vec<Line<'static>> {
    // Those of a drain name budgets; what is typed must stay in sight below them.
    let most = match c.plan {
        Some(_) => object_most
            .saturating_add(1)
            .clamp(WARNING_ROWS, SENTENCE_ROWS),
        None => SENTENCE_ROWS,
    };
    let rows = |text: &String| marked_rows(Some(Mark::Warn), text, most, &app.theme);
    let told = warnings(app, c, object_most);
    told.iter().flat_map(rows).collect()
}

fn lines(app: &App, c: &Confirm, object_most: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let object = object_rows(verb(c), &c.op.object(), object_most, t);
    match (&c.stage, &c.plan) {
        (Stage::Draining { at, stopping }, _) => {
            return drain::running(&c.op, (at, *stopping), object, t);
        }
        (Stage::Ended(drained), _) => return drain::ended(drained, object, t),
        (Stage::Answered(v), Some(plan)) if !v.allowed && plan.refusal().is_some() => {
            return drain::refused(plan, answer(c, t), object, t);
        }
        _ => {}
    }
    if let Some(ports) = &c.ports {
        return forward::lines(app, c, ports, object);
    }
    if let Some(lines) = edit::refused(c, object.clone(), t) {
        return lines;
    }
    let owner = c.op.workload();
    let pod = owner.and_then(|owner| pod_text(verb(c), c.pod.as_deref(), owner));
    let mut lines = vec![Line::default()];
    let opens = shell_text(&c.op);
    let told = pod.iter().chain(&c.consequence).chain(&opens);
    lines.extend(told.flat_map(|text| sentence(text, t)));
    if lines.len() > 1 {
        lines.push(Line::default());
    }
    if let Some(plan) = &c.plan {
        lines.extend(drain::facts(plan, t));
    }
    if let Op::RolloutUndo { to: Some(to), .. } = &c.op {
        // Only the first try of `fit_lines` has room for every row.
        let most = if object_most == usize::MAX { IMAGES } else { 1 };
        lines.extend(undo::images(to, most, t));
        lines.push(Line::default());
    }
    add_part(&mut lines, warning_rows(app, c, object_most));
    lines.extend(approval_rows(&c.op, t));
    lines.extend(object);
    lines.extend(asked(app, c, object_most));
    lines
}

pub fn draw_confirm(frame: &mut Frame, body: Rect, app: &App, c: &Confirm) {
    if let Some(shown) = c.shown_changes() {
        return edit::draw_changes(frame, body, app, c, shown);
    }
    let keys = edit::border_hints(c).unwrap_or_else(|| border_hints(c).collect());
    draw_dialog(
        frame,
        body,
        (verb(c), &c.op.object(), &keys),
        |most| lines(app, c, most),
        &app.theme,
    );
}

// What does not fit gives up its empty rows first, then the start of the object's name, then those of
// the context's and of what is typed, and the end of a drain's warnings.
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
    let most = std::iter::once(usize::MAX)
        .chain((1..=OBJECT_ROWS).rev())
        .find(|most| full(*most).len() <= room);
    full(most.unwrap_or(TIGHTEST))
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
    use crate::app::{OpAnswer, Stage, Status, apply_op, offers_restart};
    use crate::app::{Tab, give_ops, handle_key};
    use crate::approve::Approval;
    use crate::evict::{Drained, Plan, Progress};
    use crate::k8s::{Mark, TableRow};
    use crate::ops::{Outcome, Verdict, Workload};
    use crate::theme::{Flavour, theme};
    use crate::undo::{GoBack, Image};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};

    pub(in crate::ui) fn screen(width: u16, height: u16, app: &App) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    pub(in crate::ui) fn on_web() -> App {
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

    pub fn dialog(stage: Stage) -> App {
        let mut a = on_web();
        a.confirm = Some(Confirm {
            owner: None,
            plan: None,
            ports: None,
            edit: None,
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

    pub fn answered(allowed: bool, message: &str) -> Stage {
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

    fn going_back(images: &[(&str, Option<&str>, Option<&str>)]) -> App {
        let mut a = dialog(answered(
            true,
            "Dry-run passed: Kubernetes would accept this.",
        ));
        let c = a.confirm.as_mut().unwrap();
        let text = "lab/web goes back to its previous version, revision 1. Kubernetes replaces \
                    the 2 pods of lab/web with new ones, a few at a time.";
        c.consequence = Some(text.into());
        c.op = Op::RolloutUndo {
            target: c.op.workload().unwrap().clone(),
            pod: None,
            to: Some(GoBack {
                content: 0,
                revision: 1,
                replica_set: "web-0".into(),
                text: text.into(),
                images: images
                    .iter()
                    .map(|(container, old, new)| Image {
                        container: (*container).into(),
                        old: old.map(Into::into),
                        new: new.map(Into::into),
                        changed: old != new,
                    })
                    .collect(),
            }),
        };
        a
    }

    #[test]
    fn the_undo_dialog_is_drawn_as_in_the_mockup_at_80x24() {
        let a = going_back(&[("web", Some("busybox:doesnotexist"), Some("busybox:1.36.1"))]);
        let rows = screen(80, 24, &a);
        let box_rows: Vec<String> = rows
            .iter()
            .map(|r| r.chars().skip(4).take(72).collect::<String>())
            .skip_while(|r| !r.starts_with("╭─ Go back"))
            .take(13)
            .collect();
        assert_eq!(
            box_rows,
            [
                "╭─ Go back · Deployment · lab/web ─────────────────────────────────────╮",
                "│                                                                      │",
                "│  lab/web goes back to its previous version, revision 1. Kubernetes   │",
                "│  replaces the 2 pods of lab/web with new ones, a few at a time.      │",
                "│                                                                      │",
                "│  Image    busybox:doesnotexist → busybox:1.36.1                      │",
                "│           Everything else in the pod template goes back as well.     │",
                "│                                                                      │",
                "│  Context  kind-k8rs                                                  │",
                "│                                                                      │",
                "│  ✓ Dry-run passed: Kubernetes would accept this.                     │",
                "│                                                                      │",
                "╰───────────────────────────────────────────── ⏎ go back   esc cancel ─╯",
            ],
            "{}",
            rows.join("\n")
        );
        assert!(
            rows[22].contains("$ kubectl rollout undo deployment web --to-revision=1 -n lab"),
            "{}",
            rows[22]
        );
    }

    #[test]
    fn every_container_has_its_image_row() {
        let shown = image_rows_at_80;
        assert_eq!(
            shown(&[("c", Some("busybox:1.36.1"), Some("busybox:1.36.1"))]).join(" "),
            "busybox:1.36.1 in both; other settings of the template differ."
        );
        let all = [
            ("web", Some("a:2"), Some("a:1")),
            ("new", Some("n:1"), None),
            ("log", Some("l:1"), Some("l:1")),
            ("extra", Some("e:1"), Some("e:1")),
        ];
        assert_eq!(
            shown(&all),
            [
                "web: a:2 → a:1",
                "new: n:1 → none",
                "log: l:1 in both",
                "and 1 more container",
                "Everything else in the pod template goes back as well.",
            ]
        );
        let same = [("a", Some("l:1"), Some("l:1")), ("b", None, None)];
        assert_eq!(
            shown(&same).last().unwrap(),
            "Other settings of the template differ."
        );
        let old = format!("registry.example.com/{}:old", "x".repeat(80));
        let new = format!("registry.example.com/{}:new", "x".repeat(80));
        let rows = shown(&[("c", Some(&old), Some(&new))]);
        assert_eq!(
            rows,
            [
                format!(
                    "registry.example.com/{}…{}:old →",
                    "x".repeat(17),
                    "x".repeat(13)
                ),
                format!(
                    "registry.example.com/{}…{}:new",
                    "x".repeat(18),
                    "x".repeat(14)
                ),
                REST.to_owned(),
            ]
        );
        let rows = shown(&[("a", Some(&old), Some(&old)), ("b", None, None)]);
        assert_eq!(
            rows[0],
            format!(
                "a: registry.example.com/{}…{}:old in both",
                "x".repeat(11),
                "x".repeat(10)
            )
        );
    }

    const REST: &str = "Everything else in the pod template goes back as well.";
    const HIDDEN: &str = "The two names differ in a part that is not shown.";

    fn image_rows_at_80(images: &[(&str, Option<&str>, Option<&str>)]) -> Vec<String> {
        let rows = screen(80, 24, &going_back(images));
        let inner = |r: &String| r.chars().skip(5).take(70).collect::<String>();
        let rows: Vec<String> = rows.iter().map(|r| inner(r).trim_end().into()).collect();
        let first = rows.iter().position(|r| r.starts_with("  Image")).unwrap();
        let rows = rows[first..].iter().take_while(|r| !r.is_empty());
        rows.map(|r| r[9..].trim().to_owned()).collect()
    }

    #[test]
    fn two_long_images_that_differ_in_the_digest_read_differently() {
        let image = |end: &str| {
            let digest = "a".repeat(60);
            format!("registry.example.com/team/payments-service-backend@sha256:{digest}{end}")
        };
        let rows = image_rows_at_80(&[("c", Some(&image("1111")), Some(&image("2222")))]);
        assert_eq!(
            rows,
            [
                format!(
                    "registry.example.com/team/payments-ser…{}1111 →",
                    "a".repeat(13)
                ),
                format!(
                    "registry.example.com/team/payments-serv…{}2222",
                    "a".repeat(14)
                ),
                REST.to_owned(),
            ]
        );
    }

    #[test]
    fn a_long_image_with_hidden_characters_says_which_image_it_is() {
        let long = format!("busybox:1.36.1{}", r"\u{200b}".repeat(60));
        let short = r"busybox:1.36.1\u{200b}";
        let rows = image_rows_at_80(&[("c", Some(&long), Some(short))]);
        assert_eq!(
            rows[..2],
            [
                r"busybox:1.36.1\u{200b}\u{200b}\u{200b}…}\u{200b}\u{200b} →",
                short
            ]
        );
        let rows = image_rows_at_80(&[("c", Some(short), Some(&long))]);
        assert_eq!(
            rows[..2],
            [
                format!("{short} →").as_str(),
                r"busybox:1.36.1\u{200b}\u{200b}\u{200b}\…b}\u{200b}\u{200b}",
            ]
        );
    }

    #[test]
    fn a_long_image_of_wide_letters_is_cut_by_cells() {
        let (old, new) = ("宽".repeat(60), format!("{}1", "宽".repeat(60)));
        let rows = image_rows_at_80(&[("c", Some(&old), Some(&new))]);
        // The second cell of a wide letter reads as a space.
        let rows: Vec<String> = rows.iter().map(|r| r.replace(' ', "")).collect();
        assert_eq!(
            rows[..2],
            [
                format!("{}…{}→", "宽".repeat(19), "宽".repeat(8)),
                format!("{}…{}1", "宽".repeat(19), "宽".repeat(8)),
            ]
        );
        assert_eq!(rows.len(), 3, "{rows:?}");
    }

    #[test]
    fn two_images_that_each_fit_a_row_are_whole() {
        let (old, new) = (
            format!("{}:1", "o".repeat(54)),
            format!("{}:2", "n".repeat(56)),
        );
        let rows = image_rows_at_80(&[("c", Some(&old), Some(&new))]);
        assert_eq!(rows, [format!("{old} →"), new, REST.to_owned()]);
    }

    #[test]
    fn only_images_that_read_alike_get_the_row_about_a_part_not_shown() {
        let image = |middle: &str, end: &str| {
            format!(
                "registry.example.com/{}{middle}{}:{end}",
                "x".repeat(60),
                "y".repeat(60)
            )
        };
        let rows = |old: &str, new: &str| image_rows_at_80(&[("c", Some(old), Some(new))]);
        let middle = rows(&image("a", "1"), &image("b", "1"));
        assert_eq!(
            middle,
            [
                format!(
                    "registry.example.com/{}…{}:1 →",
                    "x".repeat(17),
                    "y".repeat(15)
                ),
                format!(
                    "registry.example.com/{}…{}:1",
                    "x".repeat(18),
                    "y".repeat(16)
                ),
                HIDDEN.to_owned(),
                REST.to_owned(),
            ]
        );
        let end = rows(&image("a", "1"), &image("a", "2"));
        assert!(!end.iter().any(|r| r == HIDDEN), "{end:?}");
        let start = rows(&format!("a{}", image("a", "1")), &image("a", "1"));
        assert!(!start.iter().any(|r| r == HIDDEN), "{start:?}");
        let whole = rows(&image("a", "1"), "busybox:1.36.1");
        assert!(!whole.iter().any(|r| r == HIDDEN), "{whole:?}");
    }

    // U+093E joins the letter before it and takes a cell of its own.
    #[test]
    fn a_letter_wider_than_the_start_of_a_row_does_not_push_the_end_off_it() {
        let image = |end: &str| format!("a{}/{}:{end}", "\u{93e}".repeat(44), "x".repeat(60));
        let rows = image_rows_at_80(&[("c", Some(&image("1")), Some(&image("2")))]);
        assert_eq!(
            rows,
            [
                format!("…{}:1 →", "x".repeat(15)),
                format!("…{}:2", "x".repeat(16)),
                REST.to_owned(),
            ]
        );
    }

    #[test]
    fn the_answer_to_an_undo_stays_on_the_screen_with_the_longest_names() {
        let image = |end: &str| format!("{}{end}", "i".repeat(200));
        longest_names_stay(&image("1"), &image("2"));
    }

    #[test]
    fn the_answer_to_an_undo_stays_on_the_screen_when_long_images_read_alike() {
        let image = |middle: &str| format!("{}{middle}{}", "i".repeat(100), "i".repeat(100));
        longest_names_stay(&image("1"), &image("2"));
    }

    fn longest_names_stay(old: &str, new: &str) {
        let long = "c".repeat(63);
        let one = (long.as_str(), Some(old), Some(new));
        for (allowed, message) in [
            (
                true,
                "Dry-run passed: Kubernetes would accept this.".to_owned(),
            ),
            (
                false,
                format!("Not done.\n{}", "exceeded quota ".repeat(40)),
            ),
        ] {
            let mut a = going_back(&[one; 6]);
            a.raw_context = "x".repeat(253);
            let c = a.confirm.as_mut().unwrap();
            c.stage = answered(allowed, &message);
            c.pod = Some("p".repeat(253));
            let label = format!("lab/{}…", "w".repeat(55));
            c.consequence = Some(format!(
                "{label} goes back to its previous version, revision 123. Kubernetes may stop \
                 all 3 pods of {label} before the new ones are ready. In between the app can be \
                 down."
            ));
            let Op::RolloutUndo { target, .. } = &mut c.op else {
                unreachable!()
            };
            target.name = "w".repeat(253);
            let all = screen(80, 24, &a).join("\n");
            for part in ["Image", "Context", message.lines().next().unwrap(), " ─╯"] {
                assert!(all.contains(part), "{part}: {all}");
            }
            assert!(
                allowed || all.matches("exceeded quota").count() > 3,
                "{all}"
            );
        }
    }

    #[test]
    fn going_back_is_named_where_it_works() {
        let a = on_web();
        let keys = |a: &App| screen(120, 36, a)[35].clone();
        assert!(keys(&a).contains("u go back"), "{}", keys(&a));
        let mut help = on_web();
        handle_key(
            &mut help,
            KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE),
        );
        let all = screen(120, 36, &help).join("\n");
        assert!(all.contains("go back to the previous version"), "{all}");
        let mut b = on_web();
        b.resources.kind = crate::k8s::KindId::StatefulSet;
        assert!(!keys(&b).contains("u go back"), "{}", keys(&b));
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

    fn with_op(op: Op, consequence: &str) -> App {
        let mut a = dialog(answered(
            true,
            "Dry-run passed: Kubernetes would accept this.",
        ));
        let c = a.confirm.as_mut().unwrap();
        (c.op, c.consequence) = (op, Some(consequence.into()));
        a
    }

    // Every dialog that names its context, some with texts that leave it one row.
    fn every_dialog() -> Vec<(&'static str, App)> {
        let long = "n".repeat(253);
        let cordon = Op::Cordon {
            node: long.clone(),
            uid: "u".into(),
            cordon: true,
        };
        let scale = Op::Scale {
            target: Target {
                kind: Workload::StatefulSet,
                namespace: "lab".into(),
                name: long.clone(),
                uid: "u".into(),
            },
            from: 3,
            to: 1,
            disks_go: true,
        };
        let mut approve = approving(&long, "jane", "none");
        approval_of(&mut approve).names = Some("x".repeat(NAME_ROOM * 2));
        approval_of(&mut approve).asks = "x".repeat(NAME_ROOM * 2);
        let mut shell = on_pod();
        press(&mut shell, 'e');
        press_enter(&mut shell);
        let mut forward = on_pod();
        press(&mut forward, 'w');
        let passed = answered(true, "Dry-run passed: Kubernetes would close the node.");
        let plan = plan_of(
            vec![node_pod("shop", "p", owned("ReplicaSet"))],
            k8s_openapi::serde_json::json!([]),
        );
        vec![
            ("restart", dialog(Stage::Asking)),
            (
                "undo",
                going_back(&[(long.as_str(), Some(long.as_str()), Some("b")); 6]),
            ),
            ("scale", with_op(scale, &"text ".repeat(40))),
            ("delete", deleting(&long, &"text ".repeat(80))),
            ("cordon", with_op(cordon, "No new pods.")),
            ("drain", drain(passed, Some(plan))),
            ("exec", shell),
            ("port-forward", forward),
            ("approve", approve),
            ("suspend", on_tick(false, Some("It stops."))),
            ("run now", on_run(&"text ".repeat(40), &["one", "two"])),
        ]
    }

    #[test]
    fn a_long_context_name_in_two_files_gives_two_different_rows_in_every_dialog() {
        for file in ["/srv/ankara/config", "/srv/izmir/config"] {
            for (name, mut a) in every_dialog() {
                a.raw_context = "c".repeat(253);
                a.kubeconfig = Some(file.into());
                let rows = screen(80, 24, &a);
                let all = rows.join("\n");
                let context = text_of("Context", &rows);
                assert!(context.ends_with(&format!("c · {file}")), "{name}: {all}");
                // A scale goes back to its number.
                let ends = [" esc cancel ─╯", " esc back ─╯"];
                let last = |r: &String| ends.iter().any(|end| r.contains(end));
                assert!(rows.iter().any(last), "{name}: {all}");
            }
        }
    }

    #[test]
    fn a_long_path_leaves_the_end_of_the_context_name_on_screen() {
        let path = "/srv/long-directory-name-for-a-cloud-account/production/kube cfg-prd1.yaml";
        for end in ["prod-eu-1", "staging-dev-blue"] {
            for (name, mut a) in every_dialog() {
                a.raw_context = format!("arn:aws:eks:eu-central-1:123456789012:cluster/{end}");
                a.kubeconfig = Some(path.into());
                let rows = screen(80, 24, &a);
                let context = text_of("Context", &rows);
                let all = rows.join("\n");
                assert!(context.contains(&format!("{end} · ")), "{name}: {all}");
                assert!(context.ends_with("cfg-prd1.yaml"), "{name}: {all}");
            }
        }
    }

    #[test]
    fn a_path_with_a_dot_between_words_does_not_pass_for_the_name() {
        for name in ["prod", "dev"] {
            let id = ContextId {
                file: Some("/srv/customers/Cloud · Production/eu/kubeconfig.yaml".into()),
                name: name.into(),
            };
            for room in [24, 40, 55] {
                let shown = undo::fit_place(&id, room);
                assert!(shown.starts_with(&format!("{name} · ")), "{room}: {shown}");
                assert!(shown.ends_with(".yaml"), "{room}: {shown}");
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
    fn two_names_in_one_file_of_a_long_path_look_different_in_every_dialog() {
        let file = format!("/srv/{}/izmir.yaml", "d".repeat(80));
        for context in ["prod", "dev"] {
            for (name, mut a) in every_dialog() {
                a.raw_context = context.into();
                a.kubeconfig = Some(file.clone().into());
                let rows = screen(80, 24, &a);
                let all = rows.join("\n");
                let shown = text_of("Context", &rows);
                assert!(
                    shown.starts_with(&format!("{context} · …")),
                    "{name}: {all}"
                );
                assert!(shown.ends_with("d/izmir.yaml"), "{name}: {all}");
            }
        }
    }

    fn press_enter(a: &mut App) {
        handle_key(a, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    }

    #[test]
    fn the_restart_key_is_named_only_where_it_can_be_used() {
        let mut a = on_web();
        assert!(offers_restart(&a));
        let line = |a: &App| screen(120, 36, a)[35].trim_end().to_owned();
        assert!(
            line(&a).contains("y YAML   t restart   s scale   u go back   m edit   / filter"),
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
                all.contains("│  t restart  s scale      m edit    on the StatefulSet lab/db "),
                "{all}"
            );
            assert!(all.contains("│  l logs     d describe   y YAML "), "{all}");
        }
        a.read_only = true;
        assert!(!screen(120, 36, &a).join("\n").contains("t restart"));
    }

    // The `?` popup of the open tab, without its borders.
    fn help_keys(a: &mut App) -> Vec<String> {
        press(a, '?');
        let rows = screen(80, 24, a);
        press(a, '?');
        let left = rows.iter().find_map(|r| r.split_once("╭─ Keys"));
        let left = left.expect("the popup").0.chars().count() + 1;
        let inside = |r: &String| r.chars().skip(left).take(52).collect::<String>();
        rows.iter().map(|r| inside(r).trim().to_owned()).collect()
    }

    #[test]
    fn the_help_says_that_the_file_of_an_edit_shows_hidden_values_and_loses_no_key() {
        let mut a = on_web();
        let keys = help_keys(&mut a);
        for row in [
            "m                 edit, shows hidden values",
            "/ · n             filter · pick namespace, or all",
            "← →               previous / next kind",
            "t · s             restart · scale",
            "u                 go back to the previous version",
        ] {
            assert!(keys.iter().any(|k| k == row), "{row}: {keys:#?}");
        }
        a.tab = Tab::Pods;
        let mut web = pod(
            "web-1",
            k8s_openapi::serde_json::json!({ "phase": "Running", "containerStatuses": [{
                "name": "c", "image": "i", "imageID": "i", "ready": true, "restartCount": 0,
                "state": { "running": {} } }] }),
        );
        let spec = k8s_openapi::serde_json::json!({ "containers": [{ "name": "c" }] });
        web.spec = k8s_openapi::serde_json::from_value(spec).unwrap();
        crate::app::apply_pods(&mut a, crate::k8s::KindUpdate::Listed(vec![web]));
        let keys = help_keys(&mut a);
        for row in [
            "m                 edit owner, shows hidden values",
            "/ · n             filter · pick namespace, or all",
            "Enter             open detail",
            "e · w             shell · forward a port",
            "Delete            delete the pod",
        ] {
            assert!(keys.iter().any(|k| k == row), "{row}: {keys:#?}");
        }
        a.read_only = true;
        let keys = help_keys(&mut a);
        assert!(!keys.iter().any(|k| k.starts_with("m ")), "{keys:#?}");
        assert!(keys.iter().any(|k| k.starts_with("n  ")), "{keys:#?}");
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
        let top = rows.iter().position(|r| r.starts_with("╭─ D"));
        let end = rows
            .iter()
            .rposition(|r| r.ends_with("─╯") && r.contains("esc"));
        rows[top.unwrap()..=end.unwrap()].to_vec()
    }

    #[test]
    fn q_and_help_are_not_named_while_a_dialog_that_asks_for_a_name_waits() {
        let mut deletion = deleting("crash", "gone");
        let c = deletion.confirm.as_mut().unwrap();
        (c.stage, c.needs_name) = (Stage::Asking, false);
        let mut drain = drain(Stage::Asking, None);
        drain.confirm.as_mut().unwrap().needs_name = false;
        for (a, keys) in [
            (deletion, "  esc cancel"),
            (drain, "  esc cancel"),
            (dialog(Stage::Asking), "  esc cancel  ? help  q quit"),
        ] {
            assert_eq!(screen(80, 24, &a)[23].trim_end(), keys);
        }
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

    fn approving(name: &str, user: &str, groups: &str) -> App {
        let passed = answered(true, "Dry-run passed: Kubernetes would accept this.");
        let mut a = dialog(passed);
        a.tab = Tab::Analysis;
        let c = a.confirm.as_mut().unwrap();
        c.needs_name = true;
        let signer = crate::cert_report::CLIENT_SIGNER;
        c.consequence = Some(crate::approve::consequence(signer, user));
        c.op = Op::ApproveCsr {
            name: name.into(),
            uid: "u".into(),
            approval: Some(Box::new(Approval {
                user: user.into(),
                groups: groups.into(),
                names: None,
                signer: signer.into(),
                asks: "client auth · lifetime up to signer".into(),
                ca: false,
                requester: "kubernetes-admin".into(),
            })),
        };
        a
    }

    fn approval_of(a: &mut App) -> &mut Approval {
        match &mut a.confirm.as_mut().unwrap().op {
            Op::ApproveCsr {
                approval: Some(approval),
                ..
            } => approval,
            op => panic!("{op:?}"),
        }
    }

    #[test]
    fn an_approval_is_drawn_as_in_the_mockup() {
        let mut a = approving("k8rs-pending", "k8rs-pending", "none");
        a.confirm.as_mut().unwrap().typed = "k8rs-pen".into();
        for (w, h) in [(120, 36), (80, 24)] {
            let rows = screen(w, h, &a);
            let left = usize::from(w - 72) / 2;
            let inside = |r: &String| r.chars().skip(left).take(72).collect::<String>();
            let rows: Vec<String> = rows.iter().map(inside).collect();
            let top = rows
                .iter()
                .position(|r| r.starts_with("╭─ Approve"))
                .unwrap();
            assert_eq!(
                rows[top..top + 18],
                [
                    "╭─ Approve · CSR · k8rs-pending ───────────────────────────────────────╮",
                    "│                                                                      │",
                    "│  Signs a client certificate for k8rs-pending. Whoever holds it can   │",
                    "│  use the cluster as that user until it expires, and it cannot be     │",
                    "│  taken back.                                                         │",
                    "│                                                                      │",
                    "│  User     k8rs-pending                                               │",
                    "│  Groups   none                                                       │",
                    "│  Signer   kubernetes.io/kube-apiserver-client                        │",
                    "│  Asks for client auth · lifetime up to signer                        │",
                    "│  Sent by  kubernetes-admin                                           │",
                    "│  Context  kind-k8rs                                                  │",
                    "│                                                                      │",
                    "│  ✓ Dry-run passed: Kubernetes would accept this.                     │",
                    "│                                                                      │",
                    "│  Name     k8rs-pen▏                                                  │",
                    "│           Type the request's name to approve it.                     │",
                    "╰───────────────────────────────────────────────────────── esc cancel ─╯",
                ],
                "{}",
                rows.join("\n")
            );
        }
        assert!(screen(80, 24, &a)[22].contains("$ kubectl certificate approve k8rs-pending"));
        let c = a.confirm.as_mut().unwrap();
        c.typed = "k8rs-pending".into();
        let rows = screen(80, 24, &a).join("\n");
        assert!(rows.contains("⏎ approve   esc cancel ─╯"), "{rows}");
        // Letters are no keys while the name is asked for next.
        let c = a.confirm.as_mut().unwrap();
        (c.stage, c.needs_name) = (Stage::Asking, false);
        assert_eq!(screen(80, 24, &a)[23].trim_end(), "  esc cancel");
    }

    #[test]
    fn the_dialog_of_an_approval_writes_out_what_the_name_of_the_request_hides() {
        let title = |name: &str| {
            let rows = screen(80, 24, &approving(name, "jane", "none"));
            rows.into_iter().find(|r| r.contains("╭─ Approve")).unwrap()
        };
        for (name, told) in [
            ("good", "good"),
            ("good\u{200b}", r"good\u{200b}"),
            (r"good\u{200b}", r"good\\u{200b}"),
            (r"CORP\jane", r"CORP\jane"),
        ] {
            let row = title(name);
            assert!(row.contains(&format!("CSR · {told} ─")), "{name:?}: {row}");
        }
        // Too long for the title, it has rows of its own.
        let long = format!("{}\u{200b}", "n".repeat(70));
        let rows = screen(80, 24, &approving(&long, "jane", "none"));
        let told = format!("{}{}", "n".repeat(70), r"\u{200b}");
        assert_eq!(text_of("Object", &rows), told);
    }

    #[test]
    fn every_name_the_certificate_would_have_is_shown_also_with_the_longest_texts() {
        use crate::approve::{NAME_ROOM, NAME_ROWS};
        let name = format!("{}end", "n".repeat(250));
        let whole =
            |start: &str, rows: usize| format!("{start}{}!", "x".repeat(NAME_ROOM * rows - 2));
        let mut a = approving(&name, &whole("U", 1), &whole("G", 1));
        approval_of(&mut a).asks = whole("A", 2);
        approval_of(&mut a).names = Some(whole("N", NAME_ROWS - 3));
        let account = format!("system:serviceaccount:{}:builder", "n".repeat(60));
        approval_of(&mut a).requester = account;
        a.raw_context = "c".repeat(253);
        a.confirm.as_mut().unwrap().typed = "n".repeat(200);
        let rows = screen(80, 24, &a);
        let all = rows.join("\n");
        assert_eq!(text_of("User", &rows), whole("U", 1), "{all}");
        assert_eq!(text_of("Groups", &rows), whole("G", 1), "{all}");
        assert_eq!(text_of("Names", &rows), whole("N", 2), "{all}");
        assert_eq!(text_of("Asks for", &rows), whole("A", 2), "{all}");
        for part in [
            "Signer ",
            "Sent by  …",
            "Context  …",
            ":builder ",
            "end ",
            "✓ Dry-run",
            "Type the request's name",
            "esc cancel ─╯",
        ] {
            assert!(all.contains(part), "{part}: {all}");
        }
    }

    #[test]
    fn a_context_with_one_row_left_fills_it() {
        let mut a = approving(&"n".repeat(253), "jane", "none");
        approval_of(&mut a).names = Some("x".repeat(NAME_ROOM * 2));
        approval_of(&mut a).asks = "x".repeat(NAME_ROOM * 2);
        a.raw_context = format!(
            "arn:aws:eks:eu-central-1:123456789012:cluster/{}-eu",
            "p".repeat(12)
        );
        a.confirm.as_mut().unwrap().typed = "n".repeat(200);
        let rows = screen(80, 24, &a);
        let kept = format!(
            "…ws:eks:eu-central-1:123456789012:cluster/{}-eu",
            "p".repeat(12)
        );
        assert_eq!(text_of("Context", &rows), kept, "{}", rows.join("\n"));
    }

    #[test]
    fn a_name_of_wide_letters_or_a_full_row_keeps_its_end() {
        let mut a = approving(&"n".repeat(253), "jane", "none");
        approval_of(&mut a).names = Some("x".repeat(NAME_ROOM * 2));
        approval_of(&mut a).asks = "x".repeat(NAME_ROOM * 2);
        approval_of(&mut a).requester = format!("{}-ops", "界".repeat(40));
        a.raw_context = format!("{}-prod", "界".repeat(40));
        a.confirm.as_mut().unwrap().typed = "n".repeat(116);
        let rows = screen(80, 24, &a);
        let all = rows.join("\n");
        for part in ["-prod ", "-ops ", "nnn▏", "Type the request's name"] {
            assert!(all.contains(part), "{part}: {all}");
        }
    }

    #[test]
    fn a_sender_one_letter_too_long_keeps_its_end() {
        let mut a = approving("k8rs-pending", "jane", "none");
        let account = format!("system:serviceaccount:{}:builder", "n".repeat(28));
        approval_of(&mut a).requester = account;
        let rows = screen(80, 24, &a);
        let kept = format!("…stem:serviceaccount:{}:builder", "n".repeat(28));
        assert_eq!(text_of("Sent by", &rows), kept);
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

    fn on_pod() -> App {
        let mut a = on_web();
        a.tab = Tab::Pods;
        a.raw_context = "kind-k8rs".into();
        let pod = k8s_openapi::serde_json::from_value(k8s_openapi::serde_json::json!({
            "metadata": {"name": "p", "namespace": "lab", "uid": "u"},
            "spec": {"containers": [{"name": "c"}, {"name": "side"}]},
            "status": {"phase": "Running", "containerStatuses": [
                {"name": "c", "image": "i", "imageID": "i", "ready": true, "restartCount": 0,
                 "state": {"running": {}}},
                {"name": "side", "image": "i", "imageID": "i", "ready": true, "restartCount": 0,
                 "state": {"running": {}}}]}}));
        crate::app::apply_pods(&mut a, crate::k8s::KindUpdate::Listed(vec![pod.unwrap()]));
        a
    }

    #[test]
    fn the_shell_key_is_named_in_the_line_the_popup_and_the_help_only_where_it_works() {
        let mut a = on_pod();
        let line = "  l logs  d describe  y YAML  ⏎ detail  e shell  w forward  / filter  n namespace  ? help  q quit";
        assert_eq!(screen(100, 24, &a)[23].trim_end(), line);
        assert!(screen(80, 24, &a)[23].contains("⏎ detail  e shell  "));
        a.detail = true;
        let popup = "  l logs     d describe   y YAML    e shell ";
        assert!(screen(80, 24, &a).join("\n").contains(popup));
        for detail in [true, false] {
            a.detail = detail;
            press(&mut a, '?');
            let all = screen(80, 24, &a).join("\n");
            assert!(
                all.contains("  e · w             shell · forward a port "),
                "{all}"
            );
            press(&mut a, '?');
        }
        a.read_only = true;
        for detail in [true, false] {
            a.detail = detail;
            assert!(!screen(120, 36, &a).join("\n").contains("e shell"));
        }
    }

    #[test]
    fn a_shell_picks_the_container_and_says_what_it_means() {
        let mut a = on_pod();
        press(&mut a, 'e');
        let all = screen(80, 24, &a);
        assert!(all.join("\n").contains("╭─ Container ─"), "{all:?}");
        assert!(all.iter().any(|row| row.contains("▶c ")));
        assert_eq!(
            all[23].trim_end(),
            "  j/k move  ⏎ pick  esc close  ? help  q quit"
        );
        handle_key(&mut a, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let all = screen(80, 24, &a);
        for row in [
            "╭─ Shell · Pod · lab/p ────────────────────────────────────────────────╮",
            "│  Opens sh in the container c. k8rs steps aside until you type exit.  │",
            "│  ◷ What you do in there changes the running container, and k8rs does │",
            "│    not check it. The audit log records only the start and the end.   │",
            "│  Context  kind-k8rs                                                  │",
            "╰──────────────────────────────────────────────── ⏎ open   esc cancel ─╯",
        ] {
            assert!(all.join("\n").contains(row), "no {row}: {all:#?}");
        }
        assert!(all[22].contains("$ kubectl exec -it p -n lab -c c -- sh"));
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
                let wanted = format!("⏎ detail{gap}{line}{gap}i drain{gap}j/k move");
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

    // Resources, on the CronJob lab/tick, with the answer to `z` when there is one.
    fn on_tick(suspended: bool, consequence: Option<&str>) -> App {
        let passed = answered(true, "Dry-run passed: Kubernetes would accept this.");
        let mut a = dialog(passed);
        a.resources.kind = crate::k8s::KindId::CronJob;
        let row = &mut a.resources.rows[0];
        (row.name, row.suspended) = ("tick".into(), Some(suspended));
        let Some(consequence) = consequence else {
            a.confirm = None;
            return a;
        };
        let c = a.confirm.as_mut().unwrap();
        c.op = Op::Suspend {
            namespace: "lab".into(),
            name: "tick".into(),
            uid: "u".into(),
            suspend: !suspended,
            told: Some(consequence.into()),
        };
        c.consequence = Some(consequence.into());
        a
    }

    #[test]
    fn a_suspension_and_a_resumption_are_drawn_as_in_the_mockups() {
        let suspension: &[&str] = &[
            "╭─ Suspend · CronJob · lab/tick ───────────────────────────────────────╮",
            "│                                                                      │",
            "│  lab/tick starts no new Jobs until it is resumed. Jobs that are      │",
            "│  running go on.                                                      │",
            "│                                                                      │",
            "│  Context  kind-k8rs                                                  │",
            "│                                                                      │",
            "│  ✓ Dry-run passed: Kubernetes would accept this.                     │",
            "│                                                                      │",
            "╰───────────────────────────────────────────── ⏎ suspend   esc cancel ─╯",
        ];
        let resumption: &[&str] = &[
            "╭─ Resume · CronJob · lab/tick ────────────────────────────────────────╮",
            "│                                                                      │",
            "│  lab/tick starts Jobs by its schedule again: * * * * *.              │",
            "│                                                                      │",
            "│  ◷ A start it missed while it was suspended may happen right away.   │",
            "│                                                                      │",
            "│  Context  kind-k8rs                                                  │",
            "│                                                                      │",
            "│  ✓ Dry-run passed: Kubernetes would accept this.                     │",
            "│                                                                      │",
            "╰────────────────────────────────────────────── ⏎ resume   esc cancel ─╯",
        ];
        let no_new =
            "lab/tick starts no new Jobs until it is resumed. Jobs that are running go on.";
        let again = "lab/tick starts Jobs by its schedule again: * * * * *.";
        for (suspended, says, drawn) in [(false, no_new, suspension), (true, again, resumption)] {
            for (w, h, left) in [(80, 24, 4), (120, 36, 24)] {
                let rows = screen(w, h, &on_tick(suspended, Some(says)));
                let cut = |r: &String| r.chars().skip(left).take(72).collect::<String>();
                let all: Vec<String> = rows.iter().map(cut).collect();
                let from = all
                    .iter()
                    .position(|r| r.starts_with("╭─ ") && r.contains("CronJob · "));
                let from = from.unwrap_or_else(|| panic!("{}", rows.join("\n")));
                assert_eq!(all[from..from + drawn.len()], *drawn, "{}", rows.join("\n"));
                let command = format!(
                    r#" $ kubectl patch cronjob tick -n lab -p '{{"spec":{{"suspend":{}}}}}' "#,
                    !suspended
                );
                assert!(
                    rows[usize::from(h) - 2].starts_with(&command),
                    "{}",
                    rows.join("\n")
                );
            }
        }
    }

    #[test]
    fn a_resumption_warns_of_a_missed_start_only_beside_what_it_does() {
        let mut a = on_tick(true, None);
        let confirm = |stage| dialog(stage).confirm;
        for stage in [Stage::Asking, answered(false, "lab/tick is not suspended.")] {
            a.confirm = confirm(stage);
            let c = a.confirm.as_mut().unwrap();
            c.op = on_tick(true, Some("")).confirm.unwrap().op;
            c.consequence = None;
            for (w, h) in [(80, 24), (120, 36)] {
                let all = screen(w, h, &a).join("\n");
                assert!(all.contains("Resume · CronJob · lab/tick"), "{all}");
                assert!(!all.contains("A start it missed"), "{all}");
            }
        }
    }

    #[test]
    fn z_is_named_after_what_it_would_do_and_only_where_it_works() {
        for (suspended, key) in [(false, "z suspend"), (true, "z resume")] {
            for (w, h) in [(80, 24), (120, 36)] {
                let mut a = on_tick(suspended, None);
                let line = |a: &App| screen(w, h, a)[usize::from(h) - 1].clone();
                assert!(line(&a).contains(key), "{}", line(&a));
                a.read_only = true;
                assert!(!line(&a).contains(" z "), "{}", line(&a));
                a.read_only = false;
                a.name_clash = true;
                assert!(!line(&a).contains(" z "), "{}", line(&a));
            }
        }
    }

    // The same CronJob after `h`, with this text and these warnings.
    fn on_run(consequence: &str, warnings: &[&str]) -> App {
        let mut a = on_tick(true, Some(consequence));
        a.confirm.as_mut().unwrap().op = Op::RunNow {
            namespace: "lab".into(),
            name: "tick".into(),
            uid: "u".into(),
            run: Some(Box::new(crate::cronjob::JobRun {
                name: "tick-manual-101503".into(),
                generation: Some(3),
                warnings: warnings.iter().map(|w| (*w).into()).collect(),
            })),
        };
        a
    }

    #[test]
    fn the_command_of_a_run_now_waits_for_the_name_of_its_job() {
        let named = "kubectl create job tick-manual-101503 --from=cronjob/tick -n lab";
        let mut a = on_run("", &[]);
        let copied = |a: &mut App| {
            handle_key(a, KeyEvent::new(KeyCode::Char('C'), KeyModifiers::NONE));
            a.copy_request.take()
        };
        assert_eq!(copied(&mut a).as_deref(), Some(named));
        let row = |a: &App| screen(120, 36, a)[34].clone();
        assert!(row(&a).contains(&format!("$ {named}")), "{}", row(&a));

        // While Kubernetes is asked, and when it was refused before the name was read.
        for stage in [Stage::Asking, answered(false, "Not done.")] {
            let c = a.confirm.as_mut().unwrap();
            c.stage = stage;
            if let Op::RunNow { run, .. } = &mut c.op {
                *run = None;
            }
            assert_eq!(copied(&mut a), None);
            assert_eq!(row(&a).trim(), "");
        }
    }

    #[test]
    fn a_run_now_is_drawn_as_in_the_mockup() {
        let drawn = [
            "╭─ Run now · CronJob · lab/tick ───────────────────────────────────────╮",
            "│                                                                      │",
            "│  Kubernetes creates the Job lab/tick-manual-101503 from the          │",
            "│  template of lab/tick. It starts right away.                         │",
            "│                                                                      │",
            "│  ◷ lab/tick is suspended and stays so: its schedule starts no Jobs.  │",
            "│                                                                      │",
            "│  Context  kind-k8rs                                                  │",
            "│                                                                      │",
            "│  ✓ Dry-run passed: Kubernetes would accept this.                     │",
            "│                                                                      │",
            "╰───────────────────────────────────────────── ⏎ run now   esc cancel ─╯",
        ];
        let says = "Kubernetes creates the Job lab/tick-manual-101503 from the template of \
                    lab/tick. It starts right away.";
        let warning = "lab/tick is suspended and stays so: its schedule starts no Jobs.";
        let a = on_run(says, &[warning]);
        for (w, h, left) in [(80, 24, 4), (120, 36, 24)] {
            let rows = screen(w, h, &a);
            let cut = |r: &String| r.chars().skip(left).take(72).collect::<String>();
            let all: Vec<String> = rows.iter().map(cut).collect();
            let from = all.iter().position(|r| r.starts_with("╭─ Run now"));
            let from = from.unwrap_or_else(|| panic!("{}", rows.join("\n")));
            assert_eq!(all[from..from + drawn.len()], drawn, "{}", rows.join("\n"));
            let command = " $ kubectl create job tick-manual-101503 --from=cronjob/tick -n lab ";
            assert!(
                rows[usize::from(h) - 2].starts_with(command),
                "{}",
                rows.join("\n")
            );
        }
    }

    #[test]
    fn every_warning_of_a_run_now_fits_at_80x24() {
        let name = "n".repeat(60);
        let long = format!("{name} is suspended and stays so: its schedule starts no Jobs.");
        let beside = format!("12 Jobs of {name} are running now. This one runs beside them.");
        let says = format!(
            "Kubernetes creates the Job {name} from the template of {name}. It starts right away."
        );
        let all = screen(80, 24, &on_run(&says, &[&long, &beside])).join("\n");
        for part in [
            "starts no Jobs.",
            "runs beside them.",
            "Dry-run passed",
            "⏎ run now",
        ] {
            assert!(all.contains(part), "no {part} in\n{all}");
        }
    }

    #[test]
    fn h_is_named_after_z_and_only_where_it_works() {
        for (w, h, gap) in [(80, 24, "  "), (120, 36, "   ")] {
            let mut a = on_tick(true, None);
            let line = |a: &App| screen(w, h, a)[usize::from(h) - 1].clone();
            assert!(
                line(&a).contains(&format!("z resume{gap}h run now")),
                "{}",
                line(&a)
            );
            a.read_only = true;
            assert!(!line(&a).contains("run now"), "{}", line(&a));
            a.read_only = false;
            a.name_clash = true;
            assert!(!line(&a).contains("run now"), "{}", line(&a));
            a.name_clash = false;
            a.resources.kind = crate::k8s::KindId::Job;
            a.resources.rows[0].suspended = None;
            assert!(!line(&a).contains("run now"), "{}", line(&a));
        }
    }

    fn node_pod(
        namespace: &str,
        name: &str,
        more: k8s_openapi::serde_json::Value,
    ) -> k8s_openapi::serde_json::Value {
        let mut pod = k8s_openapi::serde_json::json!({
            "metadata": {"namespace": namespace, "name": name, "uid": name},
            "spec": {"nodeName": "worker-2", "containers": []}, "status": {"phase": "Running"}});
        for (key, value) in more.as_object().unwrap() {
            pod["metadata"][key] = value.clone();
        }
        pod
    }

    fn owned(kind: &str) -> k8s_openapi::serde_json::Value {
        k8s_openapi::serde_json::json!({"ownerReferences": [{"apiVersion": "apps/v1",
            "kind": kind, "name": "o", "uid": "o", "controller": true}]})
    }

    fn plan_of(
        pods: Vec<k8s_openapi::serde_json::Value>,
        pdbs: k8s_openapi::serde_json::Value,
    ) -> Plan {
        use k8s_openapi::serde_json::{from_value, json};
        let pods: Vec<k8s_openapi::api::core::v1::Pod> = from_value(json!(pods)).unwrap();
        let pdbs: Vec<k8s_openapi::api::policy::v1::PodDisruptionBudget> =
            from_value(pdbs).unwrap();
        let node = from_value(json!({"metadata": {"name": "worker-2"}})).unwrap();
        Plan {
            closed: false,
            drain: crate::drain::NodeDrain::of(&node, &pods, &pdbs, false),
            unread: None,
        }
    }

    // The Nodes tab with `worker-2` and another node that takes pods, and a drain in `stage`.
    pub fn drain(stage: Stage, plan: Option<Plan>) -> App {
        use k8s_openapi::serde_json::{from_value, json};
        let mut a = dialog(stage);
        a.tab = Tab::Nodes;
        let node = |name: &str| {
            json!({"metadata": {"name": name, "uid": "u"},
            "status": {"conditions": [{"type": "Ready", "status": "True"}]}})
        };
        let nodes = from_value(json!([node("worker-1"), node("worker-2")])).unwrap();
        crate::app::apply_nodes(&mut a, crate::k8s::KindUpdate::Listed(nodes));
        let c = a.confirm.as_mut().unwrap();
        c.op = Op::Drain {
            node: "worker-2".into(),
            uid: "u".into(),
        };
        c.consequence = plan.as_ref().map(Plan::consequence);
        c.needs_name = true;
        c.plan = plan;
        a
    }

    // What the box shows, without its frame's left and right end and trailing space.
    fn inside(rows: &[String]) -> Vec<String> {
        boxed(rows)
            .iter()
            .map(|r| r.trim_matches('│').trim_end().to_owned())
            .collect()
    }

    fn pod_refs(names: &[&str]) -> Vec<crate::drain::PodRef> {
        let one = |name: &&str| crate::drain::PodRef {
            namespace: "shop".into(),
            name: (*name).into(),
            uid: String::new(),
        };
        names.iter().map(one).collect()
    }

    #[test]
    fn the_question_of_a_drain_is_drawn_as_in_the_mockup() {
        let mut pods: Vec<_> = (0..8)
            .map(|i| node_pod("shop", &format!("p{i}"), owned("ReplicaSet")))
            .collect();
        pods.extend(["d1", "d2"].map(|n| node_pod("kube-system", n, owned("DaemonSet"))));
        let mut finished = node_pod("shop", "done", owned("Job"));
        finished["status"]["phase"] = "Succeeded".into();
        pods.push(finished);
        let passed = answered(true, "Dry-run passed: Kubernetes would close the node.");
        let mut a = drain(
            passed,
            Some(plan_of(pods, k8s_openapi::serde_json::json!([]))),
        );
        a.confirm.as_mut().unwrap().typed = "worker-2".into();
        let rows = screen(80, 24, &a);
        assert_eq!(
            boxed(&rows),
            [
                "╭─ Drain · Node · worker-2 ────────────────────────────────────────────╮",
                "│                                                                      │",
                "│  worker-2 is closed to new pods, then its 8 pods are evicted one     │",
                "│  after the other. Their controllers start new ones on other nodes.   │",
                "│                                                                      │",
                "│  Stay     2 from DaemonSets                                          │",
                "│  Removed  1 finished pod, with its logs                              │",
                "│                                                                      │",
                "│  Context  kind-k8rs                                                  │",
                "│                                                                      │",
                "│  ✓ Dry-run passed: Kubernetes would close the node.                  │",
                "│                                                                      │",
                "│  Name     worker-2▏                                                  │",
                "│                                                                      │",
                "╰─────────────────────────────────────────────── ⏎ drain   esc cancel ─╯",
            ],
            "{}",
            rows.join("\n")
        );
        assert!(rows[22].starts_with(" $ kubectl drain worker-2 --ignore-daemonsets "));
        a.confirm.as_mut().unwrap().typed.pop();
        let all = screen(80, 24, &a).join("\n");
        assert!(all.contains("Type the node's name to drain it.") && !all.contains("⏎ drain"));
    }

    #[test]
    fn a_drain_past_a_budget_with_too_little_room_is_drawn_as_in_the_mockup() {
        use k8s_openapi::serde_json::json;
        let mut pods: Vec<_> = (0..6)
            .map(|i| node_pod("shop", &format!("p{i}"), owned("ReplicaSet")))
            .collect();
        for name in ["web-1", "web-2"] {
            let mut web = owned("ReplicaSet");
            web["labels"] = json!({"app": "web"});
            let mut web = node_pod("lab", name, web);
            web["status"]["conditions"] = json!([{"type": "Ready", "status": "True"}]);
            pods.push(web);
        }
        pods.push(node_pod("kube-system", "d1", owned("DaemonSet")));
        let pdbs = json!([{"metadata": {"namespace": "lab", "name": "web"},
            "spec": {"selector": {"matchLabels": {"app": "web"}}},
            "status": {"disruptionsAllowed": 1, "currentHealthy": 2, "desiredHealthy": 1}}]);
        let passed = answered(true, "Dry-run passed: Kubernetes would close the node.");
        let mut a = drain(passed, Some(plan_of(pods, pdbs)));
        a.confirm.as_mut().unwrap().typed = "worker-2".into();
        let rows = screen(80, 24, &a);
        assert_eq!(
            inside(&rows),
            [
                "╭─ Drain · Node · worker-2 ────────────────────────────────────────────╮",
                "",
                "  worker-2 is closed to new pods, then its 8 pods are evicted one",
                "  after the other. Their controllers start new ones on other nodes.",
                "",
                "  Stay     1 from DaemonSets",
                "",
                "  ◷ The drain waits up to 5 minutes for each new pod to be ready. The",
                "    budget lab/web allows 1 eviction right now and has 2 pods here.",
                "",
                "  Context  kind-k8rs",
                "",
                "  ✓ Dry-run passed: Kubernetes would close the node.",
                "",
                "  Name     worker-2▏",
                "",
                "╰─────────────────────────────────────────────── ⏎ drain   esc cancel ─╯",
            ],
            "{}",
            rows.join("\n")
        );
    }

    // As many warnings as a drain can have at once, each with names of an ordinary Helm chart.
    #[test]
    fn a_drain_with_every_warning_shows_its_end_and_the_typed_name_at_80x24() {
        use k8s_openapi::serde_json::{from_value, json};
        let mut pods = vec![node_pod("kube-system", "d1", owned("DaemonSet"))];
        let mut finished = node_pod("shop", "done", owned("Job"));
        finished["status"]["phase"] = "Succeeded".into();
        pods.push(finished);
        let mut pdbs = Vec::new();
        let mut covered = |app: &str, allowed: i32, budgets: &[String]| {
            for i in 0..2 {
                let mut of = owned("ReplicaSet");
                of["labels"] = json!({"app": app});
                let mut pod = node_pod("monitoring", &format!("{app}-{i}"), of);
                pod["status"]["conditions"] = json!([{"type": "Ready", "status": "True"}]);
                pods.push(pod);
            }
            pdbs.extend(budgets.iter().map(|name| {
                json!({"metadata": {"namespace": "monitoring", "name": name},
                    "spec": {"selector": {"matchLabels": {"app": app}}},
                    "status": {"disruptionsAllowed": allowed}})
            }));
        };
        for i in 0..4 {
            let name = |what: &str| format!("kube-prometheus-stack-{what}-{i}-alertmanager");
            covered(&format!("full{i}"), 0, &[name("full")]);
            covered(&format!("short{i}"), 1, &[name("short")]);
        }
        covered("both", 1, &["a".into(), "b".into()]);
        let passed = answered(true, "Dry-run passed: Kubernetes would close the node.");
        let mut a = drain(passed, Some(plan_of(pods, json!(pdbs))));
        let only = json!([{"metadata": {"name": "worker-2", "uid": "u"}}]);
        let only = crate::k8s::KindUpdate::Listed(from_value(only).unwrap());
        crate::app::apply_nodes(&mut a, only);
        a.confirm.as_mut().unwrap().typed = "worker-2".into();
        let all = screen(80, 24, &a).join("\n");
        for part in [
            "The drain waits up to 5 minutes at each budget",
            "The drain waits up to 5 minutes for each new pod",
            "match more than one budget",
            "No other node can take its pods.",
            "Dry-run passed",
            "Name     worker-2▏",
            "⏎ drain",
        ] {
            assert!(all.contains(part), "no {part} in\n{all}");
        }
    }

    #[test]
    fn a_refused_drain_is_drawn_as_in_the_mockup() {
        let none = k8s_openapi::serde_json::json!({});
        let mut pods = vec![node_pod("demo", "api", none.clone())];
        let named = ["bad-config", "bad-image", "bad-name"].map(String::from);
        let rest = (0..10).map(|i| format!("x{i}"));
        pods.extend(
            named
                .into_iter()
                .chain(rest)
                .map(|n| node_pod("lab", &n, none.clone())),
        );
        let mut web = owned("ReplicaSet");
        web["labels"] = k8s_openapi::serde_json::json!({"app": "web"});
        pods.extend(["web-1", "web-2"].map(|n| node_pod("lab", n, web.clone())));
        let pdbs = k8s_openapi::serde_json::json!([{"metadata": {"namespace": "lab", "name": "web"},
            "spec": {"selector": {"matchLabels": {"app": "web"}}}}]);
        let plan = plan_of(pods, pdbs);
        let refused = answered(false, &plan.refusal().unwrap_or_default());
        let rows = screen(80, 24, &drain(refused, Some(plan)));
        assert_eq!(
            inside(&rows),
            [
                "╭─ Drain · Node · worker-2 ────────────────────────────────────────────╮",
                "",
                "  × k8rs does not drain this node: 14 of its pods would be lost.",
                "",
                "  No controller  demo/api, lab/bad-config, lab/bad-image,",
                "                 lab/bad-name and 10 more",
                "  Local data     none",
                "  Budgets        lab/web allows no eviction right now (2 pods)",
                "",
                "  k8rs has no --force and deletes no local data. Delete or move these",
                "  pods yourself first.",
                "",
                "╰────────────────────────────────────────────────────────── esc close ─╯",
            ],
            "{}",
            rows.join("\n")
        );
    }

    fn progress() -> Progress {
        let mut pods = pod_refs(&[
            "cart-7d9f5c6b8-2kq4x",
            "web-6b8f9d7c5-p8zlm",
            "web-6b8f9d7c5-xw2vd",
        ]);
        Progress {
            total: 8,
            gone: 5,
            more: 2,
            now: pods.pop(),
            last: pods,
            waited: Some((
                std::time::Duration::from_millis(12_900),
                std::time::Duration::from_secs(330),
            )),
            held: None,
        }
    }

    #[test]
    fn a_running_drain_is_drawn_as_in_the_mockup() {
        let stage = |stopping| Stage::Draining {
            at: progress(),
            stopping,
        };
        let rows = screen(80, 24, &drain(stage(false), None));
        assert_eq!(
            inside(&rows),
            [
                "╭─ Draining · Node · worker-2 ─────────────────────────────────────────╮",
                "",
                "  5 of 8 pods are gone   ━━━━━━━━━━━━━━━━━━──────────",
                "",
                "  ✓ closed to new pods",
                "  ✓ shop/cart-7d9f5c6b8-2kq4x",
                "  ✓ shop/web-6b8f9d7c5-p8zlm",
                "  ◌ shop/web-6b8f9d7c5-xw2vd   stopping · 12 s of 330 s",
                "  · 2 more to go",
                "",
                "  Esc stops before the next pod. worker-2 then stays closed.",
                "",
                "╰─────────────────────────────────────────────────────────── esc stop ─╯",
            ],
            "{}",
            rows.join("\n")
        );
        assert_eq!(rows[23].trim_end(), "  esc stop  Ctrl+C quit");
        let rows = screen(80, 24, &drain(stage(true), None));
        let all = rows.join("\n");
        assert!(
            all.contains("│  ◌ Stopping after shop/web-6b8f9d7c5-xw2vd…"),
            "{all}"
        );
        assert!(
            !all.contains("esc stop") && !all.contains("Esc stops"),
            "{all}"
        );
        assert_eq!(rows[23].trim_end(), "  Ctrl+C quit");
    }

    // The key that the last row of "Terminal too small" names, and whether `q` leaves k8rs then.
    fn way_out_when_too_small(a: &mut App) -> (String, bool) {
        let rows = screen(70, 20, a);
        let last = rows.iter().rfind(|r| !r.trim().is_empty()).unwrap();
        handle_key(a, KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        (last.trim().to_owned(), std::mem::take(&mut a.quit))
    }

    #[test]
    fn a_window_too_small_names_the_key_that_quits_while_a_write_runs() {
        let running = ("Ctrl+C  quit".to_owned(), false);
        let over = ("q  quit".to_owned(), true);
        let draining = |stopping| Stage::Draining {
            at: progress(),
            stopping,
        };
        let sent = |ok| {
            OpAnswer::Sent(Ok(Outcome {
                ok,
                template: None,
                message: "Said.".into(),
            }))
        };
        let Stage::Ended(end) = drained(End::Done, &[]) else {
            unreachable!()
        };
        for (mut a, answer) in [
            (dialog(Stage::Sending), sent(true)),
            (dialog(Stage::Sending), sent(false)),
            (drain(Stage::Sending, None), sent(false)),
            (drain(draining(false), None), OpAnswer::Drained(end.clone())),
            (drain(draining(true), None), OpAnswer::Drained(end)),
        ] {
            let stage = format!("{:?}", a.confirm.as_ref().unwrap().stage);
            assert_eq!(way_out_when_too_small(&mut a), running, "{stage}");
            apply_op(&mut a, 1, answer);
            assert_eq!(way_out_when_too_small(&mut a), over, "after {stage}");
        }
    }

    #[test]
    fn a_window_too_small_names_the_key_that_quits_while_a_text_is_typed() {
        use crate::app::{OpenForward, apply_current_pods, apply_yaml, open_contexts};
        use crate::marks::Marks;
        let typing = ("Ctrl+C  quit".to_owned(), false);
        let closed = ("q  quit".to_owned(), true);
        let esc = KeyCode::Esc;
        let keys = |mut a: App, text: &str| {
            text.chars().for_each(|c| press(&mut a, c));
            a
        };
        let named = |mut a: App| {
            a.raw_context = "kind-k8rs".into();
            a.marks = Marks::of(&["kind-k8rs"]);
            a
        };
        let mut picker = named(on_web());
        let names = vec!["kind-k8rs".into()];
        open_contexts(
            &mut picker,
            Ok((names, Default::default())),
            Default::default(),
            "kind-k8rs",
        );
        let mut yaml = keys(on_web(), "y");
        let doc = crate::yaml::YamlDoc {
            lines: vec![crate::yaml::YamlLine {
                text: "kind: Deployment".into(),
                cut_from: None,
            }],
            hidden: false,
        };
        let id = yaml.yaml.as_ref().unwrap().id;
        apply_yaml(&mut yaml, id, crate::k8s::KindUpdate::Listed(vec![doc]));
        let asking = |mut a: App| {
            let c = a.confirm.as_mut().unwrap();
            (c.stage, c.needs_name) = (Stage::Asking, false);
            a
        };
        let passed = || answered(true, "Dry-run passed: Kubernetes would accept this.");
        for (what, mut a, close) in [
            ("filter of Pods", keys(on_pod(), "/"), esc),
            ("filter of Nodes", keys(on_node(false), "/"), esc),
            ("filter of Resources", keys(on_web(), "/"), esc),
            ("search in YAML", keys(yaml, "/"), KeyCode::Enter),
            ("go to", keys(on_web(), ":"), esc),
            ("name that turns writes on", keys(named(on_web()), "t"), esc),
            ("name that unprotects", keys(picker, "p"), esc),
            ("number of pods", keys(on_web(), "s"), esc),
            ("ports", keys(on_pod(), "w"), esc),
            ("deletion, asking", asking(deleting("p", "gone")), esc),
            ("deletion", deleting("p", "gone"), esc),
            ("drain, asking", asking(drain(passed(), None)), esc),
            ("drain", drain(passed(), None), esc),
            ("approval, asking", asking(approving("c", "u", "g")), esc),
            ("approval", approving("c", "u", "g"), esc),
        ] {
            assert_eq!(way_out_when_too_small(&mut a), typing, "{what}");
            handle_key(&mut a, KeyEvent::new(close, KeyModifiers::NONE));
            assert_eq!(way_out_when_too_small(&mut a), closed, "after {what}");
        }

        // The dialog over the number takes no text, and `Esc` goes back to the number.
        let mut a = keys(on_web(), "s");
        let id = a.scale.as_ref().unwrap().id;
        apply_current_pods(&mut a, id, Ok(2));
        press(&mut a, '3');
        handle_key(&mut a, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(a.confirm.is_some());
        assert_eq!(way_out_when_too_small(&mut a), closed, "over the number");
        handle_key(&mut a, KeyEvent::new(esc, KeyModifiers::NONE));
        assert_eq!(way_out_when_too_small(&mut a), typing, "back at the number");
        apply_current_pods(&mut a, id, Err("no".into()));
        assert_eq!(way_out_when_too_small(&mut a), closed, "no number to type");
        let mut stop = on_pod();
        let op = Op::PortForward {
            namespace: "lab".into(),
            pod: "p".into(),
            uid: "u".into(),
            remote: 80,
            local: 8080,
        };
        stop.forwards = vec![OpenForward { id: 1, op }];
        let stop = keys(stop, "w");
        assert!(stop.forward_stop.is_some());
        for mut a in [dialog(Stage::Asking), dialog(passed()), stop, on_web()] {
            assert_eq!(way_out_when_too_small(&mut a), closed);
            press(&mut a, '?');
            assert!(a.help);
            assert_eq!(way_out_when_too_small(&mut a), closed, "in the help");
        }
    }

    #[test]
    fn a_drain_that_waits_for_a_budget_names_it_and_how_long() {
        let state = |budget: &str| {
            let seconds = std::time::Duration::from_secs;
            let mut at = progress();
            at.waited = None;
            at.held = Some((budget.into(), seconds(12), seconds(300)));
            let stage = Stage::Draining {
                at,
                stopping: false,
            };
            let rows = inside(&screen(80, 24, &drain(stage, None)));
            let row = rows.iter().position(|r| r.contains("-xw2vd")).unwrap();
            rows[row..row + 2].join("\n")
        };
        let says =
            |state: &str| state.ends_with("\n    waiting for the budget shop/web · 12 s of 300 s");
        assert!(says(&state("shop/web")), "{}", state("shop/web"));
        assert!(state("").contains("waiting for its budget · 12 s of 300 s"));
        let long = state(&format!("shop/{}", "w".repeat(60)));
        assert!(long.contains("w… · 12 s of 300 s"), "{long}");
    }

    #[test]
    fn a_long_name_keeps_its_end_and_its_state_goes_to_the_next_row() {
        let name = format!("{}-nhzbc", "p".repeat(52));
        let mut at = progress();
        at.now = pod_refs(&[&name]).pop();
        let stage = Stage::Draining {
            at,
            stopping: false,
        };
        let rows = inside(&screen(80, 24, &drain(stage, None)));
        let row = rows.iter().position(|r| r.ends_with("-nhzbc")).unwrap();
        assert_eq!(rows[row + 1], "    stopping · 12 s of 330 s");
    }

    fn drained(end: End, left: &[&str]) -> Stage {
        Stage::Ended(Drained {
            node: "worker-2".into(),
            evicted: if end == End::Done { 8 } else { 5 },
            end,
            total: 8,
            removed: 1,
            left: pod_refs(left),
            of_daemonsets: 2,
            of_the_node: 0,
            unlogged: None,
        })
    }

    #[test]
    fn the_ends_of_a_drain_are_drawn_as_in_the_mockups() {
        let rows = screen(80, 24, &drain(drained(End::Done, &[]), None));
        assert_eq!(
            inside(&rows),
            [
                "╭─ Drain done · Node · worker-2 ───────────────────────────────────────╮",
                "",
                "  ✓ worker-2 is drained: 8 pods evicted, 1 finished pod removed.",
                "",
                "  2 pods of DaemonSets stay.",
                "  The node stays closed to new pods. Press o on it to open it again.",
                "",
                "╰────────────────────────────────────────────────────────── esc close ─╯",
            ],
            "{}",
            rows.join("\n")
        );
        assert_eq!(rows[23].trim_end(), "  esc close  ? help  q quit");
        let left = ["db-0", "db-1", "web-6b8f9d7c5-xw2vd"];
        let why = "the budget shop/db allows no eviction now.";
        let end = End::Refused(pod_refs(&left[..1]).pop(), why.into());
        let rows = screen(80, 24, &drain(drained(end, &left), None));
        assert_eq!(
            inside(&rows),
            [
                "╭─ Drain stopped · Node · worker-2 ────────────────────────────────────╮",
                "",
                "  × Stopped at shop/db-0: the budget shop/db allows no eviction now.",
                "",
                "  5 of 8 pods were evicted. Still there:",
                "  shop/db-0, shop/db-1, shop/web-6b8f9d7c5-xw2vd",
                "",
                "  k8rs does not go on by itself. The node stays closed to new pods:",
                "  press i to go on later, or o to open it again.",
                "",
                "╰────────────────────────────────────────────────────────── esc close ─╯",
            ],
            "{}",
            rows.join("\n")
        );
    }

    #[test]
    fn long_names_do_not_hide_how_many_pods_are_left() {
        let names = ["a", "b", "c", "d", "e"].map(|n| n.repeat(50));
        let left: Vec<&str> = names.iter().map(String::as_str).collect();
        let end = End::StillStopping(
            pod_refs(&left[..1]).remove(0),
            std::time::Duration::from_secs(120),
        );
        let rows = inside(&screen(80, 24, &drain(drained(end, &left), None)));
        let all = rows.join("\n");
        assert!(
            all.contains(&names[3]) && all.contains("and 1 more"),
            "{all}"
        );
        assert!(
            all.contains("or o to open it again.") && all.contains("esc close"),
            "{all}"
        );
    }

    #[test]
    fn the_drain_key_is_named_in_the_line_the_popup_and_the_help() {
        let mut a = on_node(false);
        let line = "  d describe  y YAML  ⏎ detail  o cordon  i drain  j/k move  ? help  q quit";
        assert_eq!(screen(80, 24, &a)[23].trim_end(), line);
        press(&mut a, '?');
        assert!(
            screen(80, 24, &a)
                .join("\n")
                .contains("  i                 drain")
        );
        press(&mut a, '?');
        a.detail = true;
        let all = screen(80, 24, &a).join("\n");
        assert!(
            all.contains("  d describe   y YAML   o close to new pods   i drain "),
            "{all}"
        );
        a.read_only = true;
        assert!(!screen(80, 24, &a).join("\n").contains("i drain"));
    }
}
