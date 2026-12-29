use std::ops::Range;

use super::App;
use super::describe::step_describe;
use super::logs::{go_to_match, keep_top, log_rows};
use super::yaml::step_yaml;

// --- START FEATURE: search-view ---
#[derive(Default)]
pub struct Search {
    pub text: String,
    // The number of the current line. In a log it counts from the first line ever read, so it
    // stays on its text while old lines fall off.
    pub line: Option<u64>,
}

// Letter by letter: `str::to_lowercase` writes a sigma at the end of a word in another way.
fn lower(text: &str) -> String {
    if text.is_ascii() {
        text.to_ascii_lowercase()
    } else {
        text.chars().flat_map(char::to_lowercase).collect()
    }
}

// Whether a line has a match, without its places.
pub(super) fn finder(query: &str) -> impl Fn(&str) -> bool + use<> {
    let query = lower(query);
    move |text| !query.is_empty() && lower(text).contains(&query)
}

// Where `query` stands in `text`, ignoring case. A lower case can be longer than its letter (`İ`),
// so the places found in it are taken back to the letters they came from.
pub fn match_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let (low, query) = (lower(text), lower(query));
    let found: Vec<_> = low
        .match_indices(&query)
        .map(|(at, part)| at..at + part.len())
        .collect();
    if found.is_empty() || text.is_ascii() {
        return found;
    }
    let letters: Vec<Range<usize>> = text
        .char_indices()
        .flat_map(|(at, c)| {
            let len = c.to_lowercase().map(char::len_utf8).sum();
            std::iter::repeat_n(at..at + c.len_utf8(), len)
        })
        .collect();
    found
        .into_iter()
        .map(|r| letters[r.start].start..letters[r.end - 1].end)
        .collect()
}

// The first match from `from` on, itself included; past the last one it starts at the other end.
pub fn next_match(matches: &[u64], from: u64, forward: bool) -> Option<u64> {
    if forward {
        let next = matches.iter().find(|&&m| m >= from);
        next.or(matches.first()).copied()
    } else {
        let previous = matches.iter().rfind(|&&m| m <= from);
        previous.or(matches.last()).copied()
    }
}

// The numbers of the lines that have a match.
pub fn matching_lines(texts: impl IntoIterator<Item = impl AsRef<str>>, query: &str) -> Vec<u64> {
    let finds = finder(query);
    let numbered = (0..).zip(texts);
    numbered
        .filter(|(_, text)| finds(text.as_ref()))
        .map(|(n, _)| n)
        .collect()
}

// Where the next match is looked for: beside the current line, or from the first line on screen.
pub(super) fn step_from(line: Option<u64>, first: u64, forward: bool) -> u64 {
    match line {
        Some(line) if forward => line + 1,
        None if forward => first,
        Some(at) => at.wrapping_sub(1),
        None => first.wrapping_sub(1),
    }
}

// The search of the open view; none while a list is open over it.
pub fn open_search(app: &mut App) -> Option<&mut Search> {
    if let Some(view) = app.yaml.as_mut() {
        return Some(&mut view.search);
    }
    if let Some(view) = app.describe.as_mut() {
        return Some(&mut view.search);
    }
    let view = app.log.as_mut().filter(|v| v.picker.is_none())?;
    Some(&mut view.search)
}

// Whether the last row of the open view is the prompt's.
pub(super) fn has_prompt(app: &App) -> bool {
    let yaml = app.yaml.as_ref().map(|v| &v.search);
    let search = yaml
        .or(app.describe.as_ref().map(|v| &v.search))
        .or(app.log.as_ref().map(|v| &v.search));
    search.is_some_and(|s| app.typing || !s.text.is_empty())
}

pub fn clear_search(app: &mut App) -> bool {
    let typing = app.typing;
    if !open_search(app).is_some_and(|s| typing || !s.text.is_empty()) {
        return false;
    }
    keep_top(app, |app| {
        app.typing = false;
        if let Some(search) = open_search(app) {
            *search = Search::default();
        }
        if let Some(view) = app.log.as_mut() {
            view.matches.clear();
        }
    });
    true
}

// After a change of the text: the first match from the top of the window down.
pub(super) fn find_from_top(app: &mut App) {
    if let Some(search) = open_search(app) {
        search.line = None;
    }
    if let Some(view) = app.log.as_mut() {
        view.matches.clear();
        view.find_in_newest(usize::MAX);
    }
    step_match(app, true);
}

pub(super) fn step_match(app: &mut App, forward: bool) {
    if app.yaml.is_some() {
        return step_yaml(app, forward);
    }
    if app.describe.is_some() {
        return step_describe(app, forward);
    }
    let rows = log_rows(app);
    if let Some(view) = app.log.as_mut() {
        go_to_match(view, rows, forward);
    }
}
// --- END FEATURE: search-view ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::tests::assert_linear;

    #[test]
    fn a_match_ignores_case_and_gives_the_positions_of_the_text_as_it_is() {
        for (text, query, want) in [
            ("an Error, an ERROR", "error", &[(3, 8), (13, 18)][..]),
            ("aaaaa", "aa", &[(0, 2), (2, 4)][..]),
            ("İx", "x", &[(2, 3)][..]),
            ("İstanbul", "i", &[(0, 2)][..]),
            ("Straße ÇAY", "çay", &[(8, 12)][..]),
            ("ΟΔΟΣ", "οδοσ", &[(0, 8)][..]),
            ("ΟΔΟΣ", "ΟΔΟΣ", &[(0, 8)][..]),
            ("a.c abc", "a.c", &[(0, 3)][..]),
            ("abc", "", &[][..]),
            ("", "a", &[][..]),
            ("", "", &[][..]),
            ("ab", "abc", &[][..]),
        ] {
            let got: Vec<_> = match_ranges(text, query)
                .iter()
                .map(|r| (r.start, r.end))
                .collect();
            assert_eq!(got, want, "{query:?} in {text:?}");
        }
    }

    #[test]
    fn the_time_to_match_grows_with_the_line_only() {
        let query = format!("{}b", "a".repeat(200));
        for part in ["a", "é", "aaaaaaaab"] {
            assert_linear(|n| part.repeat(n), |text| drop(match_ranges(text, &query)));
        }
        assert_linear(|n| "é".repeat(n), |text| drop(match_ranges(text, "É")));
    }

    #[test]
    fn the_next_match_starts_again_at_the_other_end() {
        let at = [3, 7, 9];
        for (from, forward, want) in [
            (0, true, 3),
            (3, true, 3),
            (4, true, 7),
            (10, true, 3),
            (9, false, 9),
            (8, false, 7),
            (2, false, 9),
        ] {
            assert_eq!(
                next_match(&at, from, forward),
                Some(want),
                "{from} {forward}"
            );
        }
        assert_eq!(next_match(&[], 0, true), None);
        assert_eq!(next_match(&[], 0, false), None);
    }
}
