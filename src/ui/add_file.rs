use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use super::contexts::noted;
use super::guard::{BORDERS, CURSOR, TEXT_ROOM, TYPED_ROWS, WIDTH, last_rows};
use super::problems::wrap;
use super::{draw_scrollbar, height, popup_block};
use crate::app::{AddFile, AddStage, App, CONTINUED, hard_wrap};
use crate::k8s::{Logins, hides_something};
use crate::kubeconfigs::whole_file;
use crate::theme::Theme;

const ABOUT: &str = "k8rs remembers only the path and reads the file each time. The file stays as it is. Its contexts start protected.";
const READING: &str = "Reading the file…";
const SAVING: &str = "Saving…";
const TOKEN_FILES: &str = "This file sends what these files hold to its clusters:";
const PROGRAMS: &str = "This file names programs that log in to its clusters:";
const STARTS: &str =
    "k8rs starts one when you switch to a context that needs it, as kubectl does. ";
const TRUST: &str = "Add the file only if you trust it.";
const TRUST_FOUND: &str = "Go on only if you trust the file. k8rs remembers your answer.";
const ITEM_INDENT: usize = 2;
// Linux opens no path over 4096 bytes, and one byte is written out as up to 6 characters, so nothing
// that can run is cut.
const ITEM_CHARS: usize = 4096 * 6;

pub fn hints(add: &AddFile) -> Vec<&'static str> {
    let (yes, no) = match add.connect {
        Some(_) => ("⏎ go on", "esc do not connect"),
        None => ("⏎ add it", "esc do not add"),
    };
    match add.stage {
        AddStage::Typing | AddStage::Refused(_) => vec!["⏎ add", "esc cancel"],
        AddStage::Reading(_) => vec!["esc cancel"],
        AddStage::Programs(..) if !add.is_read() => vec!["j/k read to the end", no],
        AddStage::Programs(..) if add.is_too_long() => {
            vec!["j/k scroll", yes, no]
        }
        AddStage::Programs(..) => vec![yes, no],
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
    if let Some(file) = found_file(add, t) {
        return parted([file, note]);
    }
    let typed = format!("{}{cursor}", shown_typed(&add.typed));
    let path = last_rows("File", &typed, TYPED_ROWS, t);
    let parts = [paragraph(ABOUT, t.text), path, note];
    parted(parts)
}

// The whole path: nobody typed it, so a cut one could be taken for another file.
fn found_file(add: &AddFile, t: &Theme) -> Option<Vec<Line<'static>>> {
    let file = add.connect.as_ref()?.file.as_ref()?;
    Some(last_rows("File", &whole_file(file), usize::MAX, t))
}

// An empty line before each part and at the end.
fn parted(parts: impl IntoIterator<Item = Vec<Line<'static>>>) -> Vec<Line<'static>> {
    let parts = parts.into_iter().filter(|part| !part.is_empty());
    let parts = parts.flat_map(|part| [Line::default()].into_iter().chain(part));
    parts.chain([Line::default()]).collect()
}

// A longer one keeps its start and its end, each up to half of `ITEM_CHARS`.
fn cut_item(item: &str) -> (&str, Option<(String, &str)>) {
    let total = item.chars().count();
    if total <= ITEM_CHARS {
        return (item, None);
    }
    let half = ITEM_CHARS / 2;
    let start = item.char_indices().nth(half).map_or(item.len(), |(i, _)| i);
    let end = item
        .char_indices()
        .rev()
        .nth(half - 1)
        .map_or(0, |(i, _)| i);
    let said = format!("… cut here: {ITEM_CHARS} of {total} characters shown");
    (&item[..start], Some((said, &item[end..])))
}

// The mark stands left of where a name can start, so no name can look like the rest of another one,
// or the other way round.
fn item_rows(item: &str, t: &Theme) -> Vec<Line<'static>> {
    let wrapped = |text| hard_wrap(text, TEXT_ROOM - ITEM_INDENT, TEXT_ROOM - ITEM_INDENT);
    let (start, cut) = cut_item(item);
    let mut rows: Vec<_> = wrapped(start).into_iter().map(|s| (s, t.text)).collect();
    if let Some((said, end)) = &cut {
        rows.push((said, t.muted));
        rows.extend(wrapped(end).into_iter().map(|s| (s, t.text)));
    }
    let row = |(i, (text, style)): (usize, (&str, Style))| {
        let mark = if i == 0 { "" } else { CONTINUED };
        Line::from(vec![
            Span::styled(format!("  {mark:ITEM_INDENT$}"), t.muted),
            Span::styled(text.to_owned(), style),
        ])
    };
    rows.into_iter().enumerate().map(row).collect()
}

fn list(title: &str, items: &[String], t: &Theme) -> Vec<Line<'static>> {
    if items.is_empty() {
        return Vec::new();
    }
    let rows = items.iter().flat_map(|item| item_rows(item, t));
    paragraph(title, t.text).into_iter().chain(rows).collect()
}

fn question_lines(add: &AddFile, logins: &Logins, t: &Theme) -> Vec<Line<'static>> {
    let Logins {
        programs,
        token_files,
        ..
    } = logins;
    let starts = if programs.is_empty() { "" } else { STARTS };
    let trust = add.connect.as_ref().map_or(TRUST, |_| TRUST_FOUND);
    parted([
        found_file(add, t).unwrap_or_default(),
        list(TOKEN_FILES, token_files, t),
        list(PROGRAMS, programs, t),
        paragraph(&format!("{starts}{trust}"), t.text),
    ])
}

// The rows of the question, and how many of them `body` has room for.
pub fn question_rows(app: &App, body: Rect) -> Option<(usize, usize)> {
    let add = app.add_file.as_ref()?;
    let AddStage::Programs(_, logins) = &add.stage else {
        return None;
    };
    let total = question_lines(add, logins, &app.theme).len();
    Some((total, usize::from(body.height.saturating_sub(BORDERS))))
}

pub fn draw_add_file(frame: &mut Frame, body: Rect, app: &App, add: &AddFile) {
    let t = &app.theme;
    let lines = match &add.stage {
        AddStage::Programs(_, logins) => question_lines(add, logins, t),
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
    let title = match add.connect {
        Some(_) => "Before k8rs connects",
        None => "Add a kubeconfig file",
    };
    let block = popup_block(title, &keys, t);
    let total = lines.len();
    let shown: Vec<_> = lines.into_iter().skip(add.top()).collect();
    frame.render_widget(Paragraph::new(shown).style(t.popup).block(block), area);
    if add.is_too_long() {
        let tops = total.saturating_sub(usize::from(area.height - BORDERS)) + 1;
        draw_scrollbar(frame, area, add.top(), tops, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(item: &str) -> Vec<String> {
        let rows = item_rows(item, &Theme::default());
        rows.iter().map(Line::to_string).collect()
    }

    // 4096 bytes, each written out as up to six characters: `\u{1b}`.
    #[test]
    fn only_a_name_longer_than_any_path_is_cut_and_says_so() {
        let of = |count: usize| rows(&format!("/start{}/end", "ş".repeat(count - 10)));
        assert!(!of(24_576).concat().contains("cut here"));
        for count in [24_577, 100_000] {
            let rows = of(count);
            let said = format!("  ↪ … cut here: 24576 of {count} characters shown");
            assert_eq!(rows.iter().filter(|row| **row == said).count(), 1);
            assert!(rows[0].starts_with("    /startş"), "{}", rows[0]);
            // The end has 12288 characters: 189 rows of 65, and 3 more.
            let last = &rows[rows.len() - 2..];
            assert!(last[0].ends_with("ş/") && last[1] == "  ↪ end", "{last:?}");
            let kept = rows.concat().matches('ş').count();
            assert_eq!(kept, 24_576 - 10);
        }
    }
}
