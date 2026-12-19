use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, HighlightSpacing, List, ListState, Row, TableState};

use super::{
    MARKER, MARKER_WIDTH, WIDE, draw_message, draw_scrollbar, fit_text, format_age,
    selectable_table, titled_block,
};
use crate::app::{App, KindLine, Pane, Resources, entry, kind_lines, visible_rows};
use crate::k8s::{KINDS, KindEntry, TableRow, columns};
use k8s_openapi::jiff::Timestamp;

const OTHER_MARKER: &str = "▷";
const LIST_WIDE: u16 = 28;
const LIST_NARROW: u16 = 24;
const SPACING: usize = 1;
const NAME_MIN: usize = 10;
const BORDERS: usize = 2;
const UNKNOWN: &str = "<unknown>";
const KIND_INDENT: &str = "   ";

fn kind_title(entry: &KindEntry, scope: Option<&str>, count: Option<usize>) -> String {
    let scope = match (entry.namespaced, scope) {
        (false, _) => "cluster-wide".to_owned(),
        (true, Some(ns)) => format!("namespace {ns}"),
        (true, None) => "all namespaces".to_owned(),
    };
    let mut parts = vec![format!("{:?} › {}", entry.group, entry.title)];
    parts.extend(entry.short.map(str::to_owned));
    parts.push(scope);
    parts.extend(count.map(|n| n.to_string()));
    parts.join(" · ")
}

fn width_of(shown: &[usize], widths: &[usize]) -> usize {
    let cells: usize = shown.iter().map(|&i| widths[i]).sum();
    cells + SPACING * shown.len().saturating_sub(1)
}

// Hides columns from the right, keeping the first `front` (the identity) and the last (`AGE`).
fn shown_columns(widths: &[usize], front: usize, avail: usize) -> Vec<usize> {
    let last = widths.len().saturating_sub(1);
    let mut shown: Vec<usize> = (0..widths.len()).collect();
    while width_of(&shown, widths) > avail {
        let Some(at) = shown.iter().rposition(|&i| i >= front && i != last) else {
            break;
        };
        shown.remove(at);
    }
    shown
}

fn full_cells(columns: &[&str], row: &TableRow, now: Timestamp) -> Vec<String> {
    let mut rest = row.cells.iter();
    columns
        .iter()
        .map(|&c| match c {
            "NAMESPACE" => row.namespace.clone().unwrap_or_default(),
            "NAME" => row.name.clone(),
            "AGE" => row
                .created
                .map_or_else(|| UNKNOWN.into(), |created| format_age(created, now)),
            _ => rest.next().cloned().unwrap_or_default(),
        })
        .collect()
}

fn natural_widths(columns: &[&str], rows: &[Vec<String>]) -> Vec<usize> {
    (0..columns.len())
        .map(|i| {
            let cells = rows.iter().map(|r| r[i].chars().count());
            cells.fold(columns[i].chars().count(), usize::max)
        })
        .collect()
}

fn short_of_ready(text: &str) -> bool {
    text.split_once('/').is_some_and(|(ready, desired)| {
        matches!((ready.parse::<u32>(), desired.parse::<u32>()), (Ok(r), Ok(d)) if r < d)
    })
}

fn message(r: &Resources, entry: &KindEntry, scope: Option<&str>) -> Option<String> {
    // TODO: the in-table state blocks in "Resources in-table states" (Box C)
    if let Some(failure) = &r.error {
        return Some(failure.text.clone());
    }
    if !r.listed {
        return Some(format!("◌ Loading {}…", entry.kubectl));
    }
    if !visible_rows(r).is_empty() {
        return None;
    }
    Some(match (r.row_filter.as_str(), entry.namespaced, scope) {
        ("", true, Some(ns)) => format!("No {} in namespace {ns}.", entry.kubectl),
        ("", true, None) => format!("No {} in any namespace.", entry.kubectl),
        ("", false, _) => format!("No {} in this cluster.", entry.kubectl),
        (filter, ..) => format!("No name contains \"{filter}\"."),
    })
}

fn hidden_note(hidden: &[&str], list_shown: bool, full: usize) -> String {
    let how = if list_shown {
        "b hides the kind list".to_owned()
    } else {
        format!("a wider terminal shows them (≥ {full} columns)")
    };
    format!(" → {}: {how}", hidden.join(", "))
}

fn draw_kinds(frame: &mut Frame, area: Rect, app: &App) {
    let (t, r) = (&app.theme, &app.resources);
    let mut block = titled_block("Kinds", t);
    if area.width >= LIST_WIDE {
        let hint = vec![
            Span::styled(" / filter ", t.muted),
            Span::styled("─", t.border),
        ];
        block = block.title_top(Line::from(hint).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines = kind_lines(KINDS, r.kind, &r.kind_filter);
    let room = usize::from(inner.width).saturating_sub(MARKER_WIDTH);
    let items: Vec<String> = lines
        .iter()
        .map(|line| match line {
            KindLine::Group { group, expanded } => {
                let fold = if *expanded { '▾' } else { '▸' };
                fit_text(&format!("{fold} {group:?}"), room)
            }
            KindLine::Kind(id) => fit_text(&format!("{KIND_INDENT}{}", entry(*id).title), room),
        })
        .collect();
    let at = lines.iter().position(|l| *l == KindLine::Kind(r.kind));
    let focused = r.focus == Pane::Kinds;
    let list = List::new(items)
        .highlight_symbol(if focused { MARKER } else { OTHER_MARKER })
        .highlight_spacing(HighlightSpacing::Always)
        .highlight_style(if focused { t.selected } else { t.text });
    frame.render_stateful_widget(list, inner, &mut ListState::default().with_selected(at));
    if lines.len() > usize::from(inner.height) {
        draw_scrollbar(frame, area, at.unwrap_or(0), lines.len(), t);
    }
}

fn draw_table_pane(frame: &mut Frame, area: Rect, app: &App) {
    let (t, r) = (&app.theme, &app.resources);
    let kind = entry(r.kind);
    let rows = visible_rows(r);
    let count = (r.listed && r.error.is_none()).then_some(rows.len());
    let mut block = titled_block(kind_title(kind, app.scope.as_deref(), count), t);
    if area.width >= WIDE {
        let text = if kind.namespaced {
            " / filter · n namespace "
        } else {
            " / filter "
        };
        let keys = vec![Span::styled(text, t.muted), Span::styled("─", t.border)];
        block = block.title_top(Line::from(keys).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if let Some(text) = message(r, kind, app.scope.as_deref()) {
        return draw_message(frame, inner, &[(text, true)], t);
    }
    let heads = columns(r.kind);
    let all: Vec<Vec<String>> = r
        .rows
        .iter()
        .map(|row| full_cells(heads, row, app.now))
        .collect();
    let natural = natural_widths(heads, &all);
    let avail = usize::from(inner.width).saturating_sub(MARKER_WIDTH);
    let name = heads.iter().position(|&c| c == "NAME").unwrap_or(0);
    let shown = shown_columns(&natural, name + 1, avail);
    let mut widths: Vec<usize> = shown.iter().map(|&i| natural[i]).collect();
    let over = width_of(&shown, &natural).saturating_sub(avail);
    if let Some(at) = shown.iter().position(|&i| i == name) {
        widths[at] = widths[at]
            .saturating_sub(over)
            .max(NAME_MIN.min(widths[at]));
    }
    let header = Row::new(shown.iter().map(|&i| heads[i])).style(t.muted);
    let body = rows.iter().map(|row| {
        let cells = full_cells(heads, row, app.now);
        Row::new(shown.iter().zip(&widths).map(|(&i, &w)| {
            let warn = heads[i] == "READY" && short_of_ready(&cells[i]);
            Cell::from(fit_text(&cells[i], w)).style(if warn { t.warn } else { t.text })
        }))
    });
    let table = selectable_table(body, Some(header), &widths, SPACING, t);
    let table = if r.focus == Pane::Table {
        table
    } else {
        table
            .highlight_symbol(OTHER_MARKER)
            .row_highlight_style(t.text)
    };
    let mut state = TableState::default().with_selected(Some(app.selected));
    let note_row = u16::from(shown.len() < heads.len());
    let grid = Rect {
        height: inner.height.saturating_sub(note_row),
        ..inner
    };
    frame.render_stateful_widget(table, grid, &mut state);
    let room = usize::from(grid.height.saturating_sub(1));
    if rows.len() > room {
        draw_scrollbar(frame, area, app.selected, rows.len(), t);
    }
    if shown.len() < heads.len() {
        let hidden: Vec<&str> = (0..heads.len())
            .filter(|i| !shown.contains(i))
            .map(|i| heads[i])
            .collect();
        let full =
            width_of(&(0..heads.len()).collect::<Vec<_>>(), &natural) + MARKER_WIDTH + BORDERS;
        let note = hidden_note(&hidden, !r.hidden, full);
        let below_rows = grid.y + 2 + u16::try_from(rows.len().min(room)).unwrap_or(0);
        let y = below_rows.min(inner.bottom().saturating_sub(1));
        if y < inner.bottom() {
            let line = Line::styled(fit_text(&note, usize::from(inner.width)), t.muted);
            frame.render_widget(
                line,
                Rect {
                    y,
                    height: 1,
                    ..inner
                },
            );
        }
    }
}

pub(super) fn draw_resources(frame: &mut Frame, body: Rect, app: &App) {
    if app.resources.hidden {
        return draw_table_pane(frame, body, app);
    }
    let width = if body.width >= WIDE {
        LIST_WIDE
    } else {
        LIST_NARROW
    };
    let [list, table] =
        Layout::horizontal([Constraint::Length(width), Constraint::Min(0)]).areas(body);
    draw_kinds(frame, list, app);
    draw_table_pane(frame, table, app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::{KindGroup, KindId};
    use crate::theme::{Flavour, theme};
    use ratatui::{Terminal, backend::TestBackend};

    fn app() -> App {
        App::new(theme(Flavour::Mocha, true), String::new(), String::new())
    }

    fn screen(width: u16, height: u16, app: &App) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| draw_resources(f, f.area(), app)).unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    fn row(ns: &str, name: &str, cells: &[&str]) -> TableRow {
        TableRow {
            namespace: Some(ns.into()),
            name: name.into(),
            created: None,
            cells: cells.iter().map(|c| (*c).into()).collect(),
        }
    }

    fn loaded(rows: Vec<TableRow>) -> App {
        let mut a = app();
        a.resources.rows = rows;
        a.resources.listed = true;
        a
    }

    fn contains(lines: &[String], text: &str) -> bool {
        lines.iter().any(|l| l.contains(text))
    }

    #[test]
    fn shown_columns_hides_from_the_right_and_keeps_age() {
        let widths = [9, 4, 5, 10, 9, 3];
        assert_eq!(shown_columns(&widths, 2, 100), [0, 1, 2, 3, 4, 5]);
        assert_eq!(shown_columns(&widths, 2, 30), [0, 1, 2, 5]);
        assert_eq!(shown_columns(&widths, 2, 1), [0, 1, 5]);
    }

    #[test]
    fn title_names_group_short_name_scope_and_count() {
        let deploy = entry(KindId::Deployment);
        assert_eq!(
            kind_title(deploy, None, Some(3)),
            "Workloads › Deployments · deploy · all namespaces · 3"
        );
        assert_eq!(
            kind_title(deploy, Some("shop"), None),
            "Workloads › Deployments · deploy · namespace shop"
        );
        let cluster_wide = KindEntry {
            namespaced: false,
            short: None,
            group: KindGroup::Storage,
            title: "StorageClasses",
            ..*deploy
        };
        assert_eq!(
            kind_title(&cluster_wide, Some("shop"), Some(1)),
            "Storage › StorageClasses · cluster-wide · 1"
        );
    }

    #[test]
    fn ready_is_short_only_when_fewer_than_desired() {
        assert!(short_of_ready("0/1"));
        assert!(!short_of_ready("2/2"));
        assert!(!short_of_ready("<none>"));
    }

    #[test]
    fn deployments_table_beside_the_kind_list_at_80x24() {
        let mut a = loaded(vec![row("lab", "web", &["1/1", "1", "1"])]);
        a.resources.focus = Pane::Table;
        let lines = screen(80, 24, &a);
        assert!(lines[0].contains("Kinds"));
        assert!(contains(&lines, "▾ Workloads"));
        assert!(contains(&lines, "▷  "), "list marker is the other pane's");
        assert!(contains(&lines, "▶lab"));
        assert!(contains(
            &lines,
            "NAMESPACE NAME READY UP-TO-DATE AVAILABLE AGE"
        ));
        assert!(!contains(&lines, "→"));
    }

    #[test]
    fn a_wide_row_hides_columns_and_names_them() {
        let mut a = loaded(vec![row(
            "kube-system",
            "coredns-with-a-long-name",
            &["1/1", "1", "1"],
        )]);
        a.resources.focus = Pane::Table;
        let lines = screen(80, 24, &a);
        assert!(contains(
            &lines,
            "→ UP-TO-DATE, AVAILABLE: b hides the kind list"
        ));
        assert!(contains(&lines, "NAMESPACE   NAME"));
        a.resources.hidden = true;
        let lines = screen(80, 24, &a);
        assert!(contains(&lines, "UP-TO-DATE"), "the whole width fits them");
        assert!(!contains(&lines, "→"));
    }

    #[test]
    fn the_hidden_columns_note_survives_a_full_table() {
        let rows = (0..40)
            .map(|i| {
                row(
                    "kube-system",
                    &format!("coredns-with-a-long-name-{i:02}"),
                    &["1/1", "1", "1"],
                )
            })
            .collect();
        let mut a = loaded(rows);
        a.resources.focus = Pane::Table;
        assert!(contains(
            &screen(80, 24, &a),
            "→ READY, UP-TO-DATE, AVAILABLE"
        ));
    }

    #[test]
    fn loading_and_empty_name_the_kind() {
        let mut a = app();
        assert!(contains(&screen(80, 24, &a), "◌ Loading deployments…"));
        a.resources.listed = true;
        assert!(contains(
            &screen(80, 24, &a),
            "No deployments in any namespace."
        ));
        a.scope = Some("shop".into());
        assert!(contains(
            &screen(80, 24, &a),
            "No deployments in namespace shop."
        ));
    }
}
