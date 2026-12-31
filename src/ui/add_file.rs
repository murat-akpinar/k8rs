use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Clear, Paragraph};

use super::contexts::noted;
use super::guard::{BORDERS, CURSOR, TEXT_ROOM, TYPED_ROWS, WIDTH, last_rows};
use super::problems::wrap;
use super::undo::fit_start;
use super::{height, popup_block};
use crate::app::{AddFile, AddStage, App};
use crate::k8s::{Logins, hides_something};
use crate::theme::Theme;

const ABOUT: &str = "k8rs remembers only the path and reads the file each time. The file stays as it is. Its contexts start protected.";
const READING: &str = "Reading the file…";
const SAVING: &str = "Saving…";
const TOKEN_FILES: &str = "This file sends what these files hold to its clusters:";
const PROGRAMS: &str = "This file names programs that log in to its clusters:";
const STARTS: &str =
    "k8rs starts one when you switch to a context that needs it, as kubectl does. ";
const TRUST: &str = "Add the file only if you trust it.";
// How many are named; with both lists fewer, so all of the question fits at 80×24.
const MOST: usize = 5;
const MOST_PROGRAMS_OF_BOTH: usize = 3;
const MOST_FILES_OF_BOTH: usize = 2;
const ITEM_INDENT: usize = 2;

pub fn hints(add: &AddFile) -> Vec<&'static str> {
    match add.stage {
        AddStage::Typing | AddStage::Refused(_) => vec!["⏎ add", "esc cancel"],
        AddStage::Reading(_) => vec!["esc cancel"],
        AddStage::Programs(..) => vec!["⏎ add it", "esc do not add"],
        AddStage::Saving(_) => Vec::new(),
    }
}

// What cannot be seen is written out, so a refusal because of it can be understood.
fn shown_typed(typed: &str) -> String {
    let shown = |c: char| match c != ' ' && hides_something(c.encode_utf8(&mut [0; 4])) {
        true => c.escape_unicode().to_string(),
        false => c.to_string(),
    };
    typed.chars().map(shown).collect()
}

fn paragraph(text: &str, style: Style) -> Vec<Line<'static>> {
    let lines = wrap(text, TEXT_ROOM).into_iter();
    lines
        .map(|s| Line::styled(format!("  {s}"), style))
        .collect()
}

fn path_lines(add: &AddFile, t: &Theme) -> Vec<Line<'static>> {
    let room = usize::from(WIDTH - BORDERS);
    let (cursor, note) = match &add.stage {
        AddStage::Refused(why) => (CURSOR, noted("×", why, t.error, room)),
        AddStage::Reading(_) => ("", noted("◌", READING, t.muted, room)),
        AddStage::Saving(_) => ("", noted("◌", SAVING, t.muted, room)),
        AddStage::Typing | AddStage::Programs(..) => (CURSOR, Vec::new()),
    };
    let typed = format!("{}{cursor}", shown_typed(&add.typed));
    let path = last_rows("File", &typed, TYPED_ROWS, t);
    let parts = [paragraph(ABOUT, t.text), path, note];
    parted(parts)
}

// An empty line before each part and at the end.
fn parted(parts: impl IntoIterator<Item = Vec<Line<'static>>>) -> Vec<Line<'static>> {
    let parts = parts.into_iter().filter(|part| !part.is_empty());
    let parts = parts.flat_map(|part| [Line::default()].into_iter().chain(part));
    parts.chain([Line::default()]).collect()
}

fn list(title: &str, items: &[String], most: usize, t: &Theme) -> Vec<Line<'static>> {
    if items.is_empty() {
        return Vec::new();
    }
    let indent = " ".repeat(ITEM_INDENT);
    let named = items.iter().take(most);
    let named = named.map(|item| fit_start(item, TEXT_ROOM - ITEM_INDENT));
    let more = items.len().saturating_sub(most);
    let more = (more > 0).then(|| format!("+{more} more"));
    let rows = named.chain(more);
    let rows = rows.map(|row| Line::styled(format!("  {indent}{row}"), t.text));
    paragraph(title, t.text).into_iter().chain(rows).collect()
}

fn question_lines(logins: &Logins, t: &Theme) -> Vec<Line<'static>> {
    let Logins {
        programs,
        token_files,
    } = logins;
    let (files_most, programs_most) = match programs.is_empty() || token_files.is_empty() {
        true => (MOST, MOST),
        false => (MOST_FILES_OF_BOTH, MOST_PROGRAMS_OF_BOTH),
    };
    let starts = if programs.is_empty() { "" } else { STARTS };
    parted([
        list(TOKEN_FILES, token_files, files_most, t),
        list(PROGRAMS, programs, programs_most, t),
        paragraph(&format!("{starts}{TRUST}"), t.text),
    ])
}

pub fn draw_add_file(frame: &mut Frame, body: Rect, app: &App, add: &AddFile) {
    let t = &app.theme;
    let lines = match &add.stage {
        AddStage::Programs(_, logins) => question_lines(logins, t),
        _ => path_lines(add, t),
    };
    let keys = hints(add).join("   ");
    let keys = if keys.is_empty() {
        keys
    } else {
        format!(" {keys} ")
    };
    let area = body.centered(
        Constraint::Length(WIDTH),
        Constraint::Length(height(&lines).saturating_add(BORDERS)),
    );
    frame.render_widget(Clear, area);
    let block = popup_block("Add a kubeconfig file", &keys, t);
    frame.render_widget(Paragraph::new(lines).style(t.popup).block(block), area);
}
