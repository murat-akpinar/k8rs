use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Row, TableState};

use super::undo::fit_start;
use super::{draw_scrollbar, popup_block, selectable_table};
use crate::app::{Jump, places};
use crate::k8s::strip_control;
use crate::theme::Theme;

const WIDTH: u16 = 44;
// The borders and the typed text.
const FRAME_ROWS: u16 = 3;
const SPACING: usize = 3;
// ` : `, the cursor and the column after it.
const PROMPT_COLUMNS: usize = 5;
const NO_MATCH: [&str; 2] = [" No kind is called \"", "\"."];

pub fn hints() -> Vec<&'static str> {
    vec!["type a kind", "↑↓ move", "⏎ open", "esc close"]
}

fn rows(count: usize) -> u16 {
    u16::try_from(count.max(1)).unwrap_or(u16::MAX)
}

pub fn draw_jump(frame: &mut Frame, body: Rect, jump: &Jump, t: &Theme) {
    let high = |count| Constraint::Length(rows(count).saturating_add(FRAME_ROWS));
    let found = places(&jump.text);
    // As high as the found places, from where the whole list starts, so the text does not move.
    let whole = body.centered(Constraint::Length(WIDTH), high(places("").len()));
    let [area] = Layout::vertical([high(found.len())]).areas(whole);
    frame.render_widget(Clear, area);
    let block = popup_block("Go to a kind", " ⏎ open  esc ", t);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [prompt, list] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);
    let text = strip_control(&jump.text);
    let columns = usize::from(inner.width);
    let typed = fit_start(&text, columns.saturating_sub(PROMPT_COLUMNS));
    let line = Line::from(vec![
        Span::styled(" : ", t.muted),
        Span::styled(format!("{typed}█"), t.text),
    ]);
    frame.render_widget(line, prompt);
    if found.is_empty() {
        let [before, after] = NO_MATCH;
        let room = columns.saturating_sub(before.len() + after.len() + 1);
        let line = format!("{before}{}{after}", fit_start(&text, room));
        return frame.render_widget(Line::styled(line, t.muted), list);
    }
    let labels: Vec<_> = found.iter().map(|place| place.label()).collect();
    let short = labels.iter().filter_map(|(short, _)| *short);
    let short = short.map(str::len).max().unwrap_or(0);
    let title = columns.saturating_sub(short + SPACING + 1);
    let cells = labels
        .iter()
        .map(|(short, title)| Row::new([short.unwrap_or_default(), title]));
    let table = selectable_table(cells, None, &[short, title], SPACING, t).style(t.popup);
    let mut state = TableState::default().with_selected(Some(jump.at));
    frame.render_stateful_widget(table, list, &mut state);
    if found.len() > usize::from(list.height) {
        let beside = Rect {
            y: prompt.y,
            height: area.height.saturating_sub(1),
            ..area
        };
        draw_scrollbar(frame, beside, jump.at, found.len(), t);
    }
}
