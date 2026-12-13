use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Cell, Clear, HighlightSpacing, Paragraph, Row, Scrollbar, ScrollbarOrientation, ScrollbarState,
    Table, TableState,
};

use super::{WIDE, fit_text, format_age, titled_block};
use crate::app::App;
use crate::k8s::NodeRow;
use crate::theme::Theme;
use k8s_openapi::jiff::Timestamp;

// The `kubectl get nodes -o wide` headers in order, each with the widest it may grow.
const COLUMNS: [(&str, usize); 10] = [
    ("NAME", 40),
    ("STATUS", 30),
    ("ROLES", 30),
    ("AGE", 8),
    ("VERSION", 20),
    ("INTERNAL-IP", 40),
    ("EXTERNAL-IP", 40),
    ("OS-IMAGE", 15),
    ("KERNEL-VERSION", 40),
    ("CONTAINER-RUNTIME", 40),
];
const SPACING: usize = 1;
const MARKER: &str = "▶";
const MARKER_WIDTH: usize = 1;
const FRAME_COLUMNS: usize = 2 + MARKER_WIDTH;
const POPUP_WIDTH: u16 = 80;
const POPUP_MARGIN: u16 = 3;
const POPUP_LABEL: usize = 12;
const RESOURCE_LABEL: usize = 14;
const RESOURCE_COLUMN: usize = 12;
const INDENT: &str = "  ";
const GAP: &str = "   ";
const NO_PRESSURE: &str = "no memory, disk or PID pressure";

type Cells = [String; COLUMNS.len()];

fn cells(row: &NodeRow, now: Timestamp) -> Cells {
    let age = row
        .created
        .map_or_else(|| "<unknown>".into(), |c| format_age(c, now));
    [
        row.name.clone(),
        row.status.clone(),
        row.roles.clone(),
        age,
        row.version.clone(),
        row.internal_ip.clone(),
        row.external_ip.clone(),
        row.os_image.clone(),
        row.kernel.clone(),
        row.runtime.clone(),
    ]
}

fn widths(rows: &[Cells]) -> [usize; COLUMNS.len()] {
    std::array::from_fn(|i| {
        let (header, max) = COLUMNS[i];
        let longest = rows.iter().map(|r| r[i].chars().count());
        longest.fold(header.len(), usize::max).min(max)
    })
}

fn span(widths: &[usize]) -> usize {
    widths.iter().sum::<usize>() + SPACING * widths.len().saturating_sub(1)
}

// Columns are kept from the left while they fit; NAME always stays.
fn shown(widths: &[usize], room: usize) -> usize {
    (1..=widths.len())
        .take_while(|&n| n == 1 || span(&widths[..n]) <= room)
        .last()
        .unwrap_or(1)
}

fn hidden_line(widths: &[usize], shown: usize, wide: bool) -> Option<String> {
    let names: Vec<&str> = COLUMNS[shown..].iter().map(|(name, _)| *name).collect();
    if names.is_empty() {
        return None;
    }
    let need = span(widths) + FRAME_COLUMNS;
    let how = if wide {
        format!("a terminal {need} columns wide")
    } else {
        format!("≥ {need} columns")
    };
    Some(format!(" → {}: Enter, or {how}", names.join(", ")))
}

fn status_style(row: &NodeRow, t: &Theme) -> Style {
    if row.ready { t.ok } else { t.error }
}

fn table_row<'a>(cells: &Cells, widths: &[usize], style: Style, t: &Theme) -> Row<'a> {
    let cell = |(i, (text, &w)): (usize, (&String, &usize))| {
        Cell::from(fit_text(text, w)).style(if i == 1 { style } else { t.text })
    };
    Row::new(cells.iter().zip(widths).enumerate().map(cell))
}

pub(super) fn draw_nodes(frame: &mut Frame, area: Rect, app: &App, now: Timestamp) {
    let t = &app.theme;
    let ready = app.nodes.iter().filter(|n| n.ready).count();
    let block = titled_block(format!("Nodes · {ready}/{} ready", app.nodes.len()), t);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if app.nodes.is_empty() {
        return draw_empty(frame, inner, t);
    }
    let rows: Vec<Cells> = app.nodes.iter().map(|n| cells(n, now)).collect();
    let widths = widths(&rows);
    let room = usize::from(inner.width).saturating_sub(MARKER_WIDTH);
    let shown = shown(&widths, room);
    let hint = hidden_line(&widths, shown, area.width >= WIDE);
    let hint_rows = u16::from(hint.is_some());
    let rows_room = inner.height.saturating_sub(1 + hint_rows);
    let table_height = u16::try_from(rows.len()).map_or(rows_room, |n| n.min(rows_room)) + 1;
    let table_area = Rect {
        height: table_height,
        ..inner
    };
    draw_table(frame, table_area, app, &rows, &widths[..shown]);
    if rows.len() > usize::from(rows_room) {
        draw_scrollbar(frame, area, app.selected, rows.len(), t);
    }
    let below = table_area.bottom();
    if let Some(hint) = hint {
        let hint_area = Rect {
            y: below,
            height: 1,
            ..inner
        };
        frame.render_widget(
            Line::styled(fit_text(&hint, inner.width.into()), t.muted),
            hint_area,
        );
    }
    if let Some(node) = app.detail.then(|| app.nodes.get(app.selected)).flatten() {
        draw_detail(frame, inner, below + hint_rows, node, &app.theme);
    }
}

fn draw_table(frame: &mut Frame, area: Rect, app: &App, rows: &[Cells], widths: &[usize]) {
    let t = &app.theme;
    let header = Row::new(COLUMNS[..widths.len()].iter().map(|(name, _)| *name)).style(t.muted);
    let body = rows
        .iter()
        .zip(&app.nodes)
        .map(|(cells, node)| table_row(cells, widths, status_style(node, t), t));
    let constraints = widths
        .iter()
        .map(|&w| Constraint::Length(u16::try_from(w).unwrap_or(u16::MAX)));
    let table = Table::new(body, constraints)
        .header(header)
        .column_spacing(u16::try_from(SPACING).unwrap_or(1))
        .highlight_symbol(MARKER)
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(t.selected);
    let mut state = TableState::default().with_selected(Some(app.selected));
    frame.render_stateful_widget(table, area, &mut state);
}

fn draw_scrollbar(frame: &mut Frame, area: Rect, selected: usize, len: usize, t: &Theme) {
    let mut state = ScrollbarState::new(len).position(selected);
    let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight).style(t.border);
    frame.render_stateful_widget(bar, area.inner(Margin::new(0, 1)), &mut state);
}

fn draw_empty(frame: &mut Frame, area: Rect, t: &Theme) {
    let text = Paragraph::new(vec![
        Line::styled("This cluster has no nodes.", t.text),
        Line::styled("kubectl get nodes shows the same.", t.muted),
    ])
    .alignment(Alignment::Center);
    frame.render_widget(text, area.centered_vertically(Constraint::Length(2)));
}

fn labelled(label: &str, value: &str, width: usize, t: &Theme) -> Line<'static> {
    let room = width.saturating_sub(INDENT.len() + POPUP_LABEL);
    Line::from(vec![
        Span::styled(format!("{INDENT}{label:<POPUP_LABEL$}"), t.muted),
        Span::styled(fit_text(value, room), t.text),
    ])
}

fn joined_or_none(items: &[String]) -> String {
    if items.is_empty() {
        "none".into()
    } else {
        items.join("  ")
    }
}

fn conditions_line(node: &NodeRow, width: usize, t: &Theme) -> Line<'static> {
    let (ready, ready_style) = if node.ready {
        (format!("✓ {}", node.status), t.ok)
    } else {
        (format!("× {}", node.status), t.error)
    };
    let (pressure, pressure_style) = if node.problems.is_empty() {
        (format!("✓ {NO_PRESSURE}"), t.ok)
    } else {
        (format!("× {}", node.problems.join(", ")), t.error)
    };
    let used = INDENT.len() + POPUP_LABEL + ready.chars().count() + GAP.len();
    Line::from(vec![
        Span::styled(format!("{INDENT}{:<POPUP_LABEL$}", "Conditions"), t.muted),
        Span::styled(ready, ready_style),
        Span::styled(GAP, t.text),
        Span::styled(
            fit_text(&pressure, width.saturating_sub(used)),
            pressure_style,
        ),
    ])
}

fn resource_line(label: &str, capacity: &str, allocatable: &str, t: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{INDENT}{label:<RESOURCE_LABEL$}"), t.muted),
        Span::styled(format!("{capacity:<RESOURCE_COLUMN$}{allocatable}"), t.text),
    ])
}

fn detail_lines(node: &NodeRow, wide: bool, width: usize, t: &Theme) -> Vec<Line<'static>> {
    let (cap, alloc) = (&node.capacity, &node.allocatable);
    let mut lines = vec![
        conditions_line(node, width, t),
        Line::default(),
        resource_line("", "capacity", "allocatable", t),
        resource_line("CPU", &cap.cpu, &alloc.cpu, t),
        resource_line("Memory", &cap.memory, &alloc.memory, t),
        resource_line("Pods", &cap.pods, &alloc.pods, t),
    ];
    if wide {
        lines.push(Line::default());
    }
    let runtime = format!("{} · {}", node.runtime, node.os_image);
    lines.extend([
        labelled("Address", &joined_or_none(&node.addresses), width, t),
        labelled("Taints", &joined_or_none(&node.taints), width, t),
        labelled("Labels", &joined_or_none(&node.labels), width, t),
        labelled("Runtime", &runtime, width, t),
        labelled("Kernel", &node.kernel, width, t),
    ]);
    lines
}

// Placed under the table so the selected row stays visible, moved up when it would not fit.
fn draw_detail(frame: &mut Frame, inner: Rect, below: u16, node: &NodeRow, t: &Theme) {
    // The body's borders take two columns.
    let wide = inner.width + 2 >= WIDE;
    let width = POPUP_WIDTH.min(inner.width.saturating_sub(2 * POPUP_MARGIN));
    let lines = detail_lines(node, wide, usize::from(width.saturating_sub(2)), t);
    let height = super::height(&lines).saturating_add(2).min(inner.height);
    let top = (below + u16::from(wide)).min(inner.bottom().saturating_sub(height));
    let area = Rect {
        x: inner.x + inner.width.saturating_sub(width) / 2,
        y: top,
        width,
        height,
    };
    frame.render_widget(Clear, area);
    let block = titled_block(format!("Node · {}", node.name), t)
        .title_bottom(
            Line::from(vec![
                Span::styled(" esc close ", t.muted),
                Span::styled("─", t.border),
            ])
            .right_aligned(),
        )
        .style(t.popup);
    frame.render_widget(Paragraph::new(lines).style(t.popup).block(block), area);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_fit_from_the_left_and_name_always_stays() {
        let widths = [18, 6, 13, 3, 7, 11, 11, 15, 23, 18];
        assert_eq!(shown(&widths, 117), 9);
        assert_eq!(shown(&widths, 77), 7);
        assert_eq!(shown(&widths, 5), 1);
        assert_eq!(shown(&widths, 200), 10);
    }

    #[test]
    fn hidden_line_names_every_hidden_column_and_the_width_needed() {
        let widths = [18, 6, 13, 3, 7, 11, 11, 15, 23, 18];
        assert_eq!(hidden_line(&widths, 10, true), None);
        assert_eq!(
            hidden_line(&widths, 9, true).unwrap(),
            " → CONTAINER-RUNTIME: Enter, or a terminal 137 columns wide"
        );
        assert_eq!(
            hidden_line(&widths, 7, false).unwrap(),
            " → OS-IMAGE, KERNEL-VERSION, CONTAINER-RUNTIME: Enter, or ≥ 137 columns"
        );
    }

    #[test]
    fn widths_grow_to_the_longest_cell_up_to_the_cap() {
        let mut row: Cells = Default::default();
        row[0] = "n".repeat(60);
        row[7] = "Debian GNU/Linux 13 (trixie)".into();
        let w = widths(&[row]);
        assert_eq!(w[0], 40);
        assert_eq!(w[1], "STATUS".len());
        assert_eq!(w[7], 15);
    }
}
