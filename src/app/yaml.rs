use ratatui::buffer::CellWidth;
use ratatui::crossterm::event::KeyCode;
use ratatui::text::Span;

use super::describe::subject_and_uid;
use super::{App, Subject, log_rows};
use crate::k8s::{Failure, KindUpdate};
use crate::yaml::{YamlDoc, YamlLine};

// Columns that are not YAML text: the block's two borders and a space on either side.
const YAML_CHROME_COLUMNS: u16 = 4;
pub const CONTINUED: &str = "↪ ";
const CONTINUED_WIDTH: usize = 2;

pub struct YamlView {
    pub id: u64,
    pub subject: Subject,
    pub reveal: bool,
    pub doc: Option<YamlDoc>,
    pub error: Option<Failure>,
    pub deleted: bool,
    // The YAML line at the top of the window and the row within it: screen rows alone would point at
    // other text after a resize.
    pub at: (usize, usize),
}

pub struct YamlRequest {
    pub id: u64,
    pub subject: Subject,
    pub reveal: bool,
}

pub fn open_yaml(app: &mut App) {
    let Some((subject, _)) = subject_and_uid(app) else {
        return;
    };
    app.yaml = Some(YamlView {
        id: 0,
        subject,
        reveal: false,
        doc: None,
        error: None,
        deleted: false,
        at: (0, 0),
    });
    restart(app);
}

// Every change of `reveal` starts a new watch with a new id: the object is turned into text
// where it arrives, so hiding again needs a fresh object, not a masked copy of a revealed one.
pub(super) fn restart(app: &mut App) {
    app.yaml_ids += 1;
    let Some(view) = app.yaml.as_mut() else {
        return;
    };
    view.id = app.yaml_ids;
    view.error = None;
    app.yaml_request = Some(YamlRequest {
        id: view.id,
        subject: view.subject.clone(),
        reveal: view.reveal,
    });
}

pub fn apply_yaml(app: &mut App, id: u64, update: KindUpdate<YamlDoc>) {
    let Some(view) = app.yaml.as_mut().filter(|v| v.id == id) else {
        return;
    };
    match update {
        KindUpdate::Listed(mut found) => {
            view.deleted = found.is_empty();
            view.doc = found.pop().or(view.doc.take());
            view.error = None;
        }
        KindUpdate::Applied(doc) => (view.doc, view.deleted) = (Some(doc), false),
        KindUpdate::Deleted(_) => view.deleted = true,
        KindUpdate::Failed(failure) => view.error = Some(failure),
    }
}

pub fn close_yaml(app: &mut App) {
    app.yaml = None;
}

// Cuts text into rows of at most `first`, then `rest` cells, measured as ratatui draws them; an
// empty text is one empty row, and a row always holds at least one character.
pub fn hard_wrap(text: &str, first: usize, rest: usize) -> Vec<&str> {
    let mut rows = Vec::new();
    let (mut start, mut at, mut used, mut room) = (0, 0, 0, first);
    let span = Span::raw(text);
    for part in span.styled_graphemes(span.style) {
        let wide = usize::from(part.symbol.cell_width());
        if used > 0 && used + wide > room {
            rows.push(&text[start..at]);
            (start, used, room) = (at, 0, rest);
        }
        used += wide;
        at += part.symbol.len();
    }
    rows.push(&text[start..]);
    rows
}

pub fn yaml_width(app: &App) -> usize {
    usize::from(app.width.saturating_sub(YAML_CHROME_COLUMNS))
}

// A line's own indentation, which its continuation rows repeat.
pub fn yaml_indent(text: &str, width: usize) -> usize {
    let spaces = text.len() - text.trim_start_matches(' ').len();
    spaces.min(width / 2)
}

pub fn yaml_rows(text: &str, width: usize) -> Vec<&str> {
    let rest = width.saturating_sub(yaml_indent(text, width) + CONTINUED_WIDTH);
    hard_wrap(text, width, rest)
}

// The screen rows of a line, with the one that says it was cut.
pub fn row_count(line: &YamlLine, width: usize) -> usize {
    let rows = if line.text.len() <= width {
        1
    } else {
        yaml_rows(&line.text, width).len()
    };
    rows + usize::from(line.cut_from.is_some())
}

// The first screen row of the window. A row that a wider screen no longer has is the line's last.
pub fn yaml_top(app: &App, view: &YamlView) -> usize {
    let (line, row) = view.at;
    let width = yaml_width(app);
    let lines = view.doc.as_ref().map_or(&[][..], |d| &d.lines);
    let above: usize = lines.iter().take(line).map(|l| row_count(l, width)).sum();
    let within = lines
        .get(line)
        .map_or(0, |l| row.min(row_count(l, width) - 1));
    (above + within).min(yaml_max_top(app, view))
}

fn line_at(lines: &[YamlLine], width: usize, top: usize) -> (usize, usize) {
    let mut above = top;
    for (i, line) in lines.iter().enumerate() {
        let count = row_count(line, width);
        if above < count {
            return (i, above);
        }
        above -= count;
    }
    (0, 0)
}

pub fn yaml_max_top(app: &App, view: &YamlView) -> usize {
    let width = yaml_width(app);
    let lines = view.doc.iter().flat_map(|d| &d.lines);
    let rows: usize = lines.map(|l| row_count(l, width)).sum();
    rows.saturating_sub(log_rows(app))
}

pub fn yaml_key(app: &mut App, code: KeyCode) {
    let Some(view) = app.yaml.as_ref() else {
        return;
    };
    let (max, top, width) = (
        yaml_max_top(app, view),
        yaml_top(app, view),
        yaml_width(app),
    );
    let offered = view.doc.as_ref().is_some_and(|d| d.hidden);
    let Some(view) = app.yaml.as_mut() else {
        return;
    };
    let top = match code {
        KeyCode::Char('j') | KeyCode::Down => (top + 1).min(max),
        KeyCode::Char('k') | KeyCode::Up => top.saturating_sub(1),
        KeyCode::Char('g') => 0,
        KeyCode::Char('G') => max,
        _ => top,
    };
    if let Some(doc) = &view.doc {
        view.at = line_at(&doc.lines, width, top);
    }
    if code == KeyCode::Char('v') && offered {
        view.reveal = !view.reveal;
        if !view.reveal {
            view.doc = None;
        }
        restart(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_cut_by_cells_and_an_exact_fit_is_one_row() {
        assert_eq!(yaml_rows("  abcdef", 8), ["  abcdef"]);
        assert_eq!(yaml_rows("  abcdefghijk", 8), ["  abcdef", "ghij", "k"]);
        assert_eq!(hard_wrap("日本語", 5, 2), ["日本", "語"]);
    }

    #[test]
    fn a_huge_indent_or_no_width_still_ends() {
        let deep = format!("{}ab", " ".repeat(100));
        assert_eq!(yaml_indent(&deep, 20), 10);
        assert_eq!(yaml_rows(&deep, 20).concat(), deep);
        assert_eq!(yaml_rows("abc", 0), ["a", "b", "c"]);
        assert_eq!(yaml_rows("", 0), [""]);
    }
}
