use ratatui::text::{Line, Span};

use super::confirm::{cut_rows, marked_text, sentence};
use super::fit_text;
use super::guard::{TEXT_ROOM, labelled, labelled_at};
use crate::app::hard_wrap;
use crate::drain::{NAMES_SHOWN, PodRef, SkipReason, budgets_text, lost_names};
use crate::evict::{Drained, Plan, Progress};
use crate::k8s::{Mark, bounded};
use crate::ops::{Op, object_label};
use crate::theme::Theme;

const BAR: usize = 28;
const FACT_LABEL: usize = 15;
const FACT_ROWS: usize = 3;
// One for each name that is shown, and one for how many more there are.
const LEFT_ROWS: usize = NAMES_SHOWN + 1;
// The two columns before a mark, the mark and the space after it.
const INDENT: usize = 4;
const NAME_ROOM: usize = TEXT_ROOM - 2;
// With the words around it the state then fits in one row.
const BUDGET_ROOM: usize = 24;
const NO_FORCE: &str =
    "k8rs has no --force and deletes no local data. Delete or move these pods yourself first.";

fn fact(label: &str, text: &str, t: &Theme) -> Vec<Line<'static>> {
    let rows = cut_rows(text, TEXT_ROOM - FACT_LABEL, FACT_ROWS);
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    labelled_at(FACT_LABEL, label, &rows, t)
}

// What stays and what goes with its logs; nothing when there is neither.
pub(super) fn facts(plan: &Plan, t: &Theme) -> Vec<Line<'static>> {
    let node = &plan.drain;
    let mut rows = Vec::new();
    if node.stay() > 0 {
        rows.extend(labelled("Stay", &[&node.stay_text()], t));
    }
    match node.skipped(SkipReason::Finished) {
        0 => {}
        1 => rows.extend(labelled("Removed", &["1 finished pod, with its logs"], t)),
        n => {
            let text = format!("{n} finished pods, with their logs");
            rows.extend(labelled("Removed", &[&text], t));
        }
    }
    if !rows.is_empty() {
        rows.push(Line::default());
    }
    rows
}

// The object's rows are those of a name the title cuts, in all three.
fn boxed(parts: impl IntoIterator<Item = Vec<Line<'static>>>) -> Vec<Line<'static>> {
    let parts = parts.into_iter().filter(|part| !part.is_empty());
    let parts = parts.flat_map(|part| part.into_iter().chain([Line::default()]));
    std::iter::once(Line::default()).chain(parts).collect()
}

pub(super) fn refused(
    plan: &Plan,
    answer: Vec<Line<'static>>,
    object: Vec<Line<'static>>,
    t: &Theme,
) -> Vec<Line<'static>> {
    let (alone, local) = lost_names(&plan.drain);
    let budgets = match &plan.unread {
        Some(why) => format!("not checked: {why}"),
        None => budgets_text(&plan.drain),
    };
    let facts = [
        ("No controller", alone),
        ("Local data", local),
        ("Budgets", budgets),
    ];
    let facts = facts.iter().flat_map(|(label, text)| fact(label, text, t));
    let how = cut_rows(NO_FORCE, TEXT_ROOM, FACT_ROWS).into_iter();
    let how = how.map(|row| Line::styled(format!("  {row}"), t.text));
    boxed([answer, facts.collect(), object, how.collect()])
}

fn bar(at: &Progress, t: &Theme) -> Line<'static> {
    let gone = at.gone.min(at.total);
    let filled = (gone * BAR).div_ceil(at.total.max(1));
    let what = if at.total == 1 { "pod is" } else { "pods are" };
    Line::from(vec![
        Span::styled(format!("  {gone} of {} {what} gone   ", at.total), t.text),
        Span::styled("━".repeat(filled), t.accent),
        Span::styled("─".repeat(BAR - filled), t.border),
    ])
}

fn state(at: &Progress) -> String {
    if let Some((budget, waited, limit)) = &at.held {
        let budget = match budget.as_str() {
            "" => "its budget".to_owned(),
            name => format!("the budget {}", fit_text(name, BUDGET_ROOM)),
        };
        let (waited, limit) = (waited.as_secs(), limit.as_secs());
        return format!("waiting for {budget} · {waited} s of {limit} s");
    }
    match at.waited {
        None => "asking for its eviction".into(),
        Some((waited, limit)) => {
            format!("stopping · {} s of {} s", waited.as_secs(), limit.as_secs())
        }
    }
}

// The state goes to a row of its own when it does not fit; the name goes on in the next one, because
// its end tells the pods of one owner apart.
fn now(name: &str, state: &str, t: &Theme) -> Vec<Line<'static>> {
    const GAP: &str = "   ";
    let names = hard_wrap(name, NAME_ROOM, NAME_ROOM);
    let mut rows: Vec<Line> = names
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let lead = if i == 0 { "  ◌ " } else { "    " };
            let lead = Span::styled(lead, t.accent);
            Line::from(vec![lead, Span::styled((*row).to_owned(), t.text)])
        })
        .collect();
    let state = Span::styled(state.to_owned(), t.muted);
    let room = NAME_ROOM + INDENT;
    match rows.last_mut() {
        Some(row) if row.width() + GAP.len() + state.width() <= room => {
            row.push_span(GAP);
            row.push_span(state);
        }
        _ => rows.push(Line::from(vec![Span::raw(" ".repeat(INDENT)), state])),
    }
    rows
}

pub(super) fn running(
    op: &Op,
    (at, stopping): (&Progress, bool),
    object: Vec<Line<'static>>,
    t: &Theme,
) -> Vec<Line<'static>> {
    let name = |pod: &PodRef| object_label(&pod.namespace, &pod.name);
    let mut pods = marked_text(Some(Mark::Ok), "closed to new pods", t);
    pods.extend(
        at.last
            .iter()
            .flat_map(|p| marked_text(Some(Mark::Ok), &name(p), t)),
    );
    if let Some(pod) = &at.now {
        let whole = bounded(&format!("{}/{}", pod.namespace, pod.name));
        pods.extend(now(&whole, &state(at), t));
    }
    if at.more > 0 {
        pods.push(Line::styled(format!("  · {} more to go", at.more), t.muted));
    }
    let node = op.object().label();
    let end = match at.now.as_ref().map(name).filter(|_| stopping) {
        Some(current) => marked_text(None, &format!("Stopping after {current}…"), t),
        None => sentence(
            &format!("Esc stops before the next pod. {node} then stays closed."),
            t,
        ),
    };
    boxed([vec![bar(at, t)], pods, object, end])
}

pub(super) fn ended(
    drained: &Drained,
    object: Vec<Line<'static>>,
    t: &Theme,
) -> Vec<Line<'static>> {
    let (mark, headline) = drained.headline();
    let details = drained.details();
    let details = details.iter().map(|text| {
        let rows = text
            .lines()
            .flat_map(|line| cut_rows(line, TEXT_ROOM - 1, LEFT_ROWS));
        rows.map(|row| Line::styled(format!("  {row}"), t.text))
            .collect()
    });
    let unlogged = drained.unlogged.iter();
    let unlogged = unlogged.flat_map(|text| marked_text(Some(Mark::Warn), text, t));
    let head = marked_text(Some(mark), &headline, t);
    boxed(
        [head]
            .into_iter()
            .chain(details)
            .chain([unlogged.collect(), object]),
    )
}
