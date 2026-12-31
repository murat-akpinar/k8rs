use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use super::problems::wrap;
use super::undo::fit_start;
use super::{fit_text, height, popup_block};
use crate::app::{App, Ask, NamePrompt, hard_wrap};
use crate::kubeconfigs::shown_file;
use crate::theme::Theme;

pub(super) const WIDTH: u16 = 72;
pub(super) const BORDERS: u16 = 2;
// The borders, two columns of indent and one after the text.
pub(super) const TEXT_ROOM: usize = 67;
pub(super) const LABEL: usize = 9;
pub(super) const CURSOR: &str = "▏";
// A longer name keeps its end: that is where the typing goes on.
pub(super) const TYPED_ROWS: usize = 3;
const NAME_ROWS: usize = 8;

const TURN_ON: &str = "This context is protected, so k8rs only reads here.";
const TURN_ON_HOW: &str = "Type its name to turn writes on until you leave it.";
const REMOVE: &str = "k8rs will be able to change this cluster again, now and after every start.";
const REMOVE_ELSEWHERE: &str = "This also opens it in the added files where you opened it before.";
const REMOVE_CLASH: &str = "Writes stay off here because of the name clash. Once that is fixed, k8rs can change this cluster.";
const REMOVE_READ_ONLY: &str =
    "Writes stay off now because of --read-only. Without it, k8rs can change this cluster.";

fn texts(app: &App, p: &NamePrompt) -> Vec<&'static str> {
    let elsewhere = p.id.file.is_none() && app.marks.opened_in_a_file(&p.id.name);
    let also = (p.ask == Ask::RemoveMark && elsewhere).then_some(REMOVE_ELSEWHERE);
    let texts = match p.ask {
        Ask::TurnWritesOn => vec![TURN_ON, TURN_ON_HOW],
        Ask::RemoveMark if p.name_clash => vec![REMOVE_CLASH],
        Ask::RemoveMark if app.read_only => vec![REMOVE_READ_ONLY],
        Ask::RemoveMark => vec![REMOVE],
    };
    texts.into_iter().chain(also).collect()
}

// `Enter` is named only once it works.
pub fn hints(p: &NamePrompt) -> Vec<&'static str> {
    let (enter, esc) = match p.ask {
        Ask::TurnWritesOn => ("⏎ turn writes on", "esc keep them off"),
        Ask::RemoveMark => ("⏎ remove", "esc keep it"),
    };
    let enter = p.matches().then_some(enter);
    enter.into_iter().chain([esc]).collect()
}

pub(super) fn labelled(label: &str, rows: &[&str], t: &Theme) -> Vec<Line<'static>> {
    labelled_at(LABEL, label, rows, t)
}

pub(super) fn labelled_at(
    width: usize,
    label: &str,
    rows: &[&str],
    t: &Theme,
) -> Vec<Line<'static>> {
    let row = |(i, text): (usize, &&str)| {
        let label = if i == 0 { label } else { "" };
        Line::from(vec![
            Span::styled(format!("  {label:<width$}"), t.muted),
            Span::styled((*text).to_owned(), t.text),
        ])
    };
    rows.iter().enumerate().map(row).collect()
}

pub(super) fn typed_name(typed: &str, most: usize, t: &Theme) -> Vec<Line<'static>> {
    let typed = format!("{typed}{CURSOR}");
    if most <= 1 {
        return labelled("Name", &[fit_start(&typed, TEXT_ROOM - LABEL).as_str()], t);
    }
    last_rows("Name", &typed, most, t)
}

// A longer text keeps its end.
pub(super) fn last_rows(label: &str, text: &str, most: usize, t: &Theme) -> Vec<Line<'static>> {
    let room = TEXT_ROOM - LABEL;
    let rows = hard_wrap(text, room, room);
    labelled(label, &rows[rows.len().saturating_sub(most)..], t)
}

fn lines(app: &App, p: &NamePrompt) -> Vec<Line<'static>> {
    let t = &app.theme;
    let room = TEXT_ROOM - LABEL;
    let text = texts(app, p).into_iter().flat_map(|s| wrap(s, TEXT_ROOM));
    let text = text.map(|s| Line::styled(format!("  {s}"), t.text));
    let name = hard_wrap(&p.shown, room, room);
    let name = &name[..name.len().min(NAME_ROWS)];
    let file = p.id.file.as_deref();
    let file = file.map(|file| fit_start(&shown_file(file), room));
    std::iter::once(Line::default())
        .chain(text)
        .chain([Line::default()])
        .chain(labelled("Context", name, t))
        .chain(file.iter().flat_map(|file| labelled("File", &[file], t)))
        .chain(typed_name(&p.typed, TYPED_ROWS, t))
        .chain([Line::default()])
        .collect()
}

pub fn draw_name_prompt(frame: &mut Frame, body: Rect, app: &App, p: &NamePrompt) {
    let title = match p.ask {
        Ask::TurnWritesOn => "Writes are off · ",
        Ask::RemoveMark => "Remove the protection · ",
    };
    let room = TEXT_ROOM.saturating_sub(title.chars().count());
    let title = format!("{title}{}", fit_text(&p.shown, room));
    let keys = format!(" {} ", hints(p).join("   "));
    let lines = lines(app, p);
    let area = body.centered(
        Constraint::Length(WIDTH),
        Constraint::Length(height(&lines).saturating_add(BORDERS)),
    );
    frame.render_widget(Clear, area);
    let block = popup_block(title, &keys, &app.theme);
    frame.render_widget(
        Paragraph::new(lines).style(app.theme.popup).block(block),
        area,
    );
}
