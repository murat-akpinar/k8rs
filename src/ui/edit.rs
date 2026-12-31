use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use super::confirm::{APPLY, marked_text, sentence};
use super::guard::{BORDERS, LABEL, labelled};
use super::undo::fit_place;
use super::yaml::cut_note;
use super::{draw_scrollbar, fit_text, view_block};
use crate::app::{
    App, CONTINUED, Confirm, EditView, Stage, edit_max_top, edit_told, edit_width, yaml_indent,
    yaml_rows,
};
use crate::changes::{Changes, ShownLine, Sign};
use crate::k8s::{Mark, bounded};
use crate::theme::Theme;

const AGAIN: &str = "m edit again";
pub const DISCARD: &str = "esc discard";
const KEPT: &str = "Your text is kept until you close this.";
const SENDING: &str = "◌ Sending…";
const GAP: &str = "⋯";
// What stands before a label.
const LEAD: usize = 2;

pub fn hints(c: &Confirm) -> Option<Vec<&'static str>> {
    if c.keeps_text() {
        return Some(vec![AGAIN, DISCARD, "? help", "q quit"]);
    }
    let (edit, changes) = c.shown_changes().filter(|_| !c.is_running())?;
    let reveal = match (changes.hides(), edit.reveal) {
        (false, _) => None,
        (true, false) => Some("v reveal values"),
        (true, true) => Some("v hide values"),
    };
    let rest = ["j/k scroll", "g/G top / bottom", "? help", "q quit"];
    let keys = [APPLY, DISCARD].into_iter().chain(reveal);
    Some(keys.chain(rest).collect())
}

pub fn border_hints(c: &Confirm) -> Option<Vec<&'static str>> {
    c.keeps_text().then(|| vec![AGAIN, DISCARD])
}

// Of a text that was refused: why, and that it is not lost.
pub fn refused(c: &Confirm, object: Vec<Line<'static>>, t: &Theme) -> Option<Vec<Line<'static>>> {
    let (Stage::Answered(verdict), true) = (&c.stage, c.keeps_text()) else {
        return None;
    };
    let mut lines = vec![Line::default()];
    if !object.is_empty() {
        lines.extend(object);
        lines.push(Line::default());
    }
    lines.extend(marked_text(Some(Mark::Error), &verdict.message, t));
    lines.push(Line::default());
    lines.extend(sentence(KEPT, t));
    lines.push(Line::default());
    Some(lines)
}

fn style(sign: Sign, t: &Theme) -> Style {
    match sign {
        Sign::Same => t.text,
        Sign::Added => t.ok,
        Sign::Removed => t.error,
        Sign::Gap => t.muted,
    }
}

fn change_lines<'a>(change: &ShownLine, width: usize, t: &Theme) -> Vec<Line<'a>> {
    let (style, text) = (style(change.sign, t), &change.line.text);
    let sign = match change.sign {
        Sign::Gap => return vec![Line::styled(format!(" {GAP}"), style)],
        Sign::Same => " ",
        Sign::Added => "+",
        Sign::Removed => "-",
    };
    let line = |lead: String, text: String| {
        let sign = format!(" {sign} ");
        Line::from(vec![
            Span::styled(sign, style),
            Span::styled(lead, t.muted),
            Span::styled(text, style),
        ])
    };
    let more = format!("{:1$}{CONTINUED}", "", yaml_indent(text, width));
    let rows = yaml_rows(text, width).into_iter().enumerate();
    let lead = |i| if i == 0 { String::new() } else { more.clone() };
    let mut lines: Vec<Line> = rows.map(|(i, row)| line(lead(i), row.to_owned())).collect();
    let cut = change.line.cut_from;
    lines.extend(cut.map(|whole| line(more.clone(), cut_note(whole))));
    lines
}

fn title(c: &Confirm, (edit, changes): (&EditView, &Changes), room: usize) -> String {
    let object = c.op.object();
    let name = format!("{}/{}", object.namespace.unwrap_or_default(), object.name);
    let count = |sign| changes.count(edit.reveal, sign);
    let (added, removed) = (count(Sign::Added), count(Sign::Removed));
    let counts = format!(" · {added} added, {removed} removed");
    let what = format!("Edit · {} · {}", object.kind(), bounded(&name));
    let kept = fit_text(&what, room.saturating_sub(counts.chars().count()));
    format!("{kept}{counts}")
}

fn head<'a>(app: &App, c: &Confirm) -> Vec<Line<'a>> {
    let t = &app.theme;
    let answer = match &c.stage {
        Stage::Answered(verdict) => Line::styled(format!("  ✓ {}", verdict.message), t.ok),
        _ => Line::styled(format!("  {SENDING}"), t.accent),
    };
    let told = edit_told(app, c).into_iter();
    let told = told.map(|row| Line::styled(format!("  {row}"), t.text));
    let taken = usize::from(BORDERS) + LEAD + LABEL + 1;
    let room = usize::from(app.width).saturating_sub(taken);
    let context = fit_place(&app.context_id(), room);
    labelled("Context", &[context.as_str()], t)
        .into_iter()
        .chain([answer])
        .chain(told)
        .chain([Line::default()])
        .collect()
}

pub fn draw_changes(
    frame: &mut Frame,
    body: Rect,
    app: &App,
    c: &Confirm,
    shown: (&EditView, &Changes),
) {
    let t = &app.theme;
    let (edit, changes) = shown;
    let state = match (changes.hides(), edit.reveal) {
        (false, _) => "",
        (true, false) => " values hidden ",
        (true, true) => " values shown ",
    };
    let keys = match c.is_running() {
        true => String::new(),
        false => format!(" {APPLY}   {DISCARD} "),
    };
    // The corners, the `─` and the spaces around the title, and one `─` on either side of the state.
    let room = usize::from(body.width).saturating_sub(state.chars().count() + 8);
    let block = view_block(title(c, shown, room), &keys, t);
    let state = Line::from(vec![
        Span::styled(state, t.muted),
        Span::styled("─", t.border),
    ]);
    let block = block.title(state.right_aligned());
    let mut lines = head(app, c);
    let (width, max) = (edit_width(app), edit_max_top(app, c));
    let top = edit.top.min(max);
    let rows = changes.lines(edit.reveal).iter();
    let rows = rows.flat_map(|change| change_lines(change, width, t));
    lines.extend(rows.skip(top).take(usize::from(body.height)));
    frame.render_widget(Clear, body);
    frame.render_widget(Paragraph::new(lines).block(block), body);
    if max > 0 {
        draw_scrollbar(frame, body, top, max, t);
    }
}

#[cfg(test)]
mod tests {
    use super::super::confirm::tests::{on_web, screen};
    use super::*;
    use crate::app::{EditStart, edit_over, handle_key, open_changes};
    use crate::edit::{Ended, edit_file};
    use crate::ops::{Edited, Target, Workload};
    use k8s_openapi::serde_json::{Value, json};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn web(replicas: i32, secret: &str) -> Value {
        json!({ "apiVersion": "apps/v1", "kind": "Deployment", "metadata": { "name": "web" },
            "spec": { "replicas": replicas, "selector": {}, "template": { "spec": {
                "containers": [{ "name": "c", "env": [{ "name": "PASS", "value": secret }] }]
            } } } })
    }

    fn edited(object: Result<Value, String>) -> App {
        let mut a = on_web();
        let start = EditStart {
            target: Target {
                kind: Workload::Deployment,
                namespace: "lab".into(),
                name: "web".into(),
                uid: "u".into(),
            },
            from: Edited(json!({}).into()),
        };
        let ended = Ended {
            draft: Some(edit_file(&json!({ "kind": "Deployment" })).unwrap()),
            object: object.map(Some),
        };
        edit_over(&mut a, start, true, Some(ended));
        a
    }

    fn changed() -> App {
        let mut a = edited(Ok(json!({})));
        let (old, new) = (web(2, "made-up-1"), web(3, "made-up-2"));
        let changes = Changes::of(Workload::Deployment, &old, &new).unwrap();
        open_changes(&mut a, "2 → 3: one more pod is started.", changes.unwrap());
        a
    }

    fn at(a: &mut App, width: u16, height: u16) -> Vec<String> {
        (a.width, a.height) = (width, height);
        screen(width, height, a)
    }

    #[test]
    fn the_changes_say_which_context_they_go_to() {
        let mut a = changed();
        a.raw_context = "arn:aws:eks:eu-central-1:123456789012:cluster/prod-eu-1".into();
        a.kubeconfig =
            Some("/srv/a-directory-name-for-a-cloud-account/production/kube-cfg.yaml".into());
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = at(&mut a, width, height);
            let all = rows.join("\n");
            assert!(rows[4].starts_with("│  Context  "), "{all}");
            assert!(rows[4].contains("prod-eu-1 · "), "{all}");
            assert!(rows[4].contains("kube-cfg.yaml "), "{all}");
        }
    }

    #[test]
    fn the_changes_are_drawn_as_in_the_mockup_at_80x24() {
        let mut a = changed();
        let rows = at(&mut a, 80, 24);
        let want = [
            "╭─ Edit · Deployment · lab/web · 2 added, 2 removed ─────────── values hidden ─╮",
            "│  Context  kind-k8rs                                                          ",
            "│  ✓ Dry-run passed: Kubernetes would accept this.                             ",
            "│  2 → 3: one more pod is started.                                             ",
            "│                                                                              ",
            "│ ⋯                                                                            ",
            "│   metadata:                                                                  ",
            "│     name: web                                                                ",
            "│   spec:                                                                      ",
            "│ -   replicas: 2                                                              ",
            "│ +   replicas: 3                                                              ",
            "│     selector: {}                                                             ",
            "│     template:                                                                ",
            "│       spec:                                                                  ",
            "│         containers:                                                          ",
            "│         - env:                                                               ",
            "│           - name: PASS                                                       ",
        ];
        // The last column is the scrollbar.
        for (row, want) in rows.iter().skip(3).zip(want) {
            assert!(row.starts_with(want), "{want}\n{}", rows.join("\n"));
        }
        assert!(
            rows[20].ends_with(" ⏎ apply   esc discard ─╯"),
            "{}",
            rows[20]
        );
        assert!(rows[22].contains("$ kubectl edit deployment web -n lab"));
        assert_eq!(
            rows[23].trim_end(),
            "  ⏎ apply  esc discard  v reveal values  j/k scroll  ? help  q quit"
        );
    }

    #[test]
    fn v_shows_the_values_and_says_so() {
        let mut a = changed();
        assert!(!at(&mut a, 120, 36).join("\n").contains("made-up"));
        crate::app::saw_confirm(&mut a, true);
        handle_key(
            &mut a,
            KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
        );
        let all = at(&mut a, 120, 36).join("\n");
        for text in [
            "value: made-up-1",
            "value: made-up-2",
            " values shown ",
            "v hide values",
            "g/G top / bottom",
        ] {
            assert!(all.contains(text), "no {text}: {all}");
        }
        // The rows of a line that goes on keep the sign.
        let mut a = edited(Ok(json!({})));
        let (old, new) = (web(2, "a"), web(2, &"long ".repeat(40)));
        let changes = Changes::of(Workload::Deployment, &old, &new).unwrap();
        open_changes(&mut a, "", changes.unwrap());
        crate::app::saw_confirm(&mut a, true);
        handle_key(
            &mut a,
            KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
        );
        let rows = at(&mut a, 80, 24);
        assert!(
            rows.iter()
                .any(|r| r.contains(" + ") && r.contains(CONTINUED))
        );
    }

    #[test]
    fn a_text_that_is_kept_says_so_and_names_its_key() {
        let mut a = edited(Err("line 7 of the file is not valid YAML".into()));
        let rows = at(&mut a, 80, 24);
        let popup: Vec<String> = rows
            .iter()
            .map(|r| r.chars().skip(4).take(72).collect::<String>())
            .skip_while(|r| !r.starts_with("╭─ Edit"))
            .take(8)
            .collect();
        let want = [
            "╭─ Edit · Deployment · lab/web ────────────────────────────────────────╮",
            "│                                                                      │",
            "│  × The text cannot be sent, so nothing was changed.                  │",
            "│    line 7 of the file is not valid YAML                              │",
            "│                                                                      │",
            "│  Your text is kept until you close this.                             │",
            "│                                                                      │",
            "╰───────────────────────────────────────── m edit again   esc discard ─╯",
        ];
        assert_eq!(popup, want, "{}", rows.join("\n"));
        assert_eq!(
            rows[23].trim_end(),
            "  m edit again  esc discard  ? help  q quit"
        );
    }
}
