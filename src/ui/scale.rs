use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use super::confirm::{draw_dialog, marked_text, object_rows, pod_text, sentence};
use super::guard::{CURSOR, LABEL};
use crate::app::{App, ScaleInput, scale_warning};
use crate::k8s::Mark;
use crate::scale::SCALE_MAX;
use crate::theme::Theme;

const VERB: &str = "Scale";

fn border_hints(input: &ScaleInput) -> Vec<&'static str> {
    if !input.is_readable() {
        return vec!["esc close"];
    }
    let check = input.op().map(|_| "⏎ check");
    check.into_iter().chain(["esc cancel"]).collect()
}

// Inside the input `?` and `q` are text.
pub fn hints(input: &ScaleInput) -> Vec<&'static str> {
    let mut hints = border_hints(input);
    if !input.is_readable() {
        hints.extend(["? help", "q quit"]);
    }
    hints
}

fn message(app: &App, input: &ScaleInput) -> Option<(Option<Mark>, String)> {
    match &input.now {
        None => Some((None, "Reading how many are set now…".into())),
        Some(Err(why)) => Some((Some(Mark::Error), why.clone())),
        Some(Ok(_)) if input.is_refused() => {
            let text = format!("Only a number from 0 to {SCALE_MAX}.");
            Some((Some(Mark::Error), text))
        }
        Some(Ok(_)) => {
            scale_warning(app, &input.target, input.wanted()).map(|text| (Some(Mark::Warn), text))
        }
    }
}

fn number(input: &ScaleInput, t: &Theme) -> Line<'static> {
    // Marked while the first digit replaces it.
    let style = if input.fresh { t.selected } else { t.text };
    Line::from(vec![
        Span::styled(format!("  {:<LABEL$}", "Pods"), t.muted),
        Span::styled(input.typed.clone(), style),
        Span::styled(CURSOR, t.text),
    ])
}

fn lines(app: &App, input: &ScaleInput, object_most: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let mut question = format!("How many pods should {} have?", input.target.label());
    if let Some(Ok(now)) = input.now {
        question.push_str(&format!(" Now {now}."));
    }
    let pod = pod_text(VERB, input.pod.as_deref(), &input.target);
    let told = pod.iter().chain([&question]);
    let mut lines = vec![Line::default()];
    lines.extend(told.flat_map(|text| sentence(text, t)));
    lines.push(Line::default());
    let mut rows = object_rows(VERB, &input.target.object(), object_most, t);
    rows.extend(input.is_readable().then(|| number(input, t)));
    if !rows.is_empty() {
        lines.extend(rows);
        lines.push(Line::default());
    }
    if let Some((mark, text)) = message(app, input) {
        lines.extend(marked_text(mark, &text, t));
        lines.push(Line::default());
    }
    lines
}

pub fn draw_scale(frame: &mut Frame, body: Rect, app: &App, input: &ScaleInput) {
    let keys = border_hints(input);
    let head = (VERB, &input.target.object(), keys.as_slice());
    draw_dialog(
        frame,
        body,
        head,
        |most| lines(app, input, most),
        &app.theme,
    );
}

#[cfg(test)]
mod tests {
    use crate::app::{
        App, Confirm, Stage, Tab, apply_current_pods, apply_hpas, apply_pods, give_ops, handle_key,
    };
    use crate::k8s::{KindId, KindUpdate, TableRow};
    use crate::ops::{Op, Target, Verdict, Workload};
    use crate::scale::{disks_consequence, scale_consequence};
    use crate::theme::{Flavour, theme};
    use crate::ui::confirm::tests::text_of;
    use k8s_openapi::serde_json::{from_value, json};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};

    fn screen(width: u16, height: u16, app: &App) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    fn dialog_rows(rows: &[String]) -> Vec<String> {
        let part = |r: &String| r.chars().skip(4).take(72).collect::<String>();
        let mut kept = Vec::new();
        for row in rows
            .iter()
            .map(part)
            .skip_while(|r| !r.starts_with("╭─ Scale"))
        {
            let last = row.starts_with('╰');
            kept.push(row);
            if last {
                break;
            }
        }
        kept
    }

    fn press(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn on(kind: KindId) -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), "kind-k8rs".into(), "s".into());
        a.tab = Tab::Resources;
        a.resources.kind = kind;
        a.resources.listed = true;
        a.resources.rows = vec![TableRow {
            namespace: Some("lab".into()),
            name: "web".into(),
            uid: Some("u".into()),
            cells: ["2/2", "2", "2"].map(String::from).to_vec(),
            ..TableRow::default()
        }];
        give_ops(&mut a);
        a
    }

    fn asked(typed: &str) -> App {
        let mut a = on(KindId::Deployment);
        let hpa = json!({"metadata": {"name": "web", "namespace": "lab"},
            "spec": {"scaleTargetRef": {"apiVersion": "apps/v1", "kind": "Deployment",
                "name": "web"}, "minReplicas": 1, "maxReplicas": 10}});
        apply_hpas(&mut a, KindUpdate::Applied(from_value(hpa).unwrap()));
        press(&mut a, KeyCode::Char('s'));
        let id = a.scale_request.take().unwrap().id;
        apply_current_pods(&mut a, id, Ok(2));
        typed.chars().for_each(|c| press(&mut a, KeyCode::Char(c)));
        a
    }

    #[test]
    fn the_number_is_drawn_as_in_the_mockup_at_80x24() {
        let rows = screen(80, 24, &asked("3"));
        assert_eq!(
            dialog_rows(&rows),
            [
                "╭─ Scale · Deployment · lab/web ───────────────────────────────────────╮",
                "│                                                                      │",
                "│  How many pods should lab/web have? Now 2.                           │",
                "│                                                                      │",
                "│  Pods     3▏                                                         │",
                "│                                                                      │",
                "│  ◷ The HPA lab/web also sets this number (1 to 10) and may change it │",
                "│    back.                                                             │",
                "│                                                                      │",
                "╰─────────────────────────────────────────────── ⏎ check   esc cancel ─╯",
            ],
            "{}",
            rows.join("\n")
        );
        assert!(rows[22].contains("$ kubectl scale deployment web --replicas=3 -n lab"));
        assert_eq!(rows[23].trim_end(), "  ⏎ check  esc cancel");
    }

    #[test]
    fn a_refused_number_stays_as_typed_and_says_what_is_taken() {
        let rows = screen(80, 24, &asked("250"));
        assert_eq!(
            dialog_rows(&rows),
            [
                "╭─ Scale · Deployment · lab/web ───────────────────────────────────────╮",
                "│                                                                      │",
                "│  How many pods should lab/web have? Now 2.                           │",
                "│                                                                      │",
                "│  Pods     250▏                                                       │",
                "│                                                                      │",
                "│  × Only a number from 0 to 100.                                      │",
                "│                                                                      │",
                "╰───────────────────────────────────────────────────────── esc cancel ─╯",
            ],
            "{}",
            rows.join("\n")
        );
        assert!(!rows[22].contains("kubectl scale"), "{}", rows[22]);
        assert_eq!(rows[23].trim_end(), "  esc cancel");
    }

    #[test]
    fn the_number_that_the_first_digit_replaces_is_marked() {
        for (typed, marked) in [("", true), ("3", false)] {
            let a = asked(typed);
            let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &a)).unwrap();
            let buf = terminal.backend().buffer();
            let y = (0..24)
                .find(|y| {
                    (0..80)
                        .map(|x| buf[(x, *y)].symbol())
                        .collect::<String>()
                        .contains("  Pods     ")
                })
                .unwrap();
            let bg = buf[(16, y)].bg;
            assert_eq!(Some(bg) == a.theme.selected.bg, marked, "{typed:?}");
        }
    }

    #[test]
    fn while_the_number_is_read_and_when_it_cannot_be_the_dialog_says_so() {
        let mut a = on(KindId::Deployment);
        press(&mut a, KeyCode::Char('s'));
        let all = screen(80, 24, &a).join("\n");
        assert!(
            all.contains("│  How many pods should lab/web have? "),
            "{all}"
        );
        assert!(all.contains("│  ◌ Reading how many are set now… "), "{all}");
        let id = a.scale_request.take().unwrap().id;
        let why = "You may not do this: 403, get deployments in namespace lab.";
        apply_current_pods(&mut a, id, Err(why.into()));
        let rows = screen(80, 24, &a);
        let all = rows.join("\n");
        assert!(all.contains(&format!("│  × {why} ")), "{all}");
        assert!(
            !all.contains("  Pods     ") && all.contains(" esc close ─╯"),
            "{all}"
        );
        assert_eq!(rows[23].trim_end(), "  esc close  ? help  q quit");
        press(&mut a, KeyCode::Char('?'));
        let all = screen(120, 36, &a).join("\n");
        assert!(
            all.contains("In a dialog") && all.contains("Esc               close "),
            "{all}"
        );
    }

    #[test]
    fn a_long_name_and_a_pod_keep_every_part_of_the_number_on_the_screen() {
        let mut a = asked("3");
        let i = a.scale.as_mut().unwrap();
        i.target.name = "w".repeat(253);
        i.pod = Some("p".repeat(253));
        a.hpas_error = Some(crate::k8s::Failure::from_error(&anyhow::anyhow!("x")));
        let all = screen(80, 24, &a).join("\n");
        for part in [
            "╭─ Scale · Deployment · lab/www",
            "belongs to the Deployment",
            "Now 2.",
            "Pods     3▏",
            "◷ k8rs cannot read the HPAs here.",
            "⏎ check   esc cancel ─╯",
        ] {
            assert!(all.contains(part), "{part}: {all}");
        }
    }

    #[test]
    fn the_confirmation_of_a_scale_names_its_own_keys() {
        let mut a = asked("3");
        a.confirm = Some(Confirm {
            plan: None,
            ports: None,
            edit: None,
            owner: None,
            replica_sets: Ok(std::collections::HashMap::new()),
            id: 9,
            op: Op::Scale {
                target: Target {
                    kind: Workload::Deployment,
                    namespace: "lab".into(),
                    name: "web".into(),
                    uid: "u".into(),
                },
                from: 2,
                to: 3,
                disks_go: false,
            },
            pod: None,
            consequence: Some("2 → 3: one more pod is started.".into()),
            stage: Stage::Answered(Verdict {
                allowed: true,
                message: "Dry-run passed: Kubernetes would accept this.".into(),
            }),
            seen: true,
            needs_name: false,
            typed: String::new(),
            before: Default::default(),
        });
        let rows = screen(80, 24, &a);
        assert_eq!(
            dialog_rows(&rows),
            [
                "╭─ Scale · Deployment · lab/web ───────────────────────────────────────╮",
                "│                                                                      │",
                "│  2 → 3: one more pod is started.                                     │",
                "│                                                                      │",
                "│  ◷ The HPA lab/web also sets this number (1 to 10) and may change it │",
                "│    back.                                                             │",
                "│                                                                      │",
                "│  Context  kind-k8rs                                                  │",
                "│                                                                      │",
                "│  ✓ Dry-run passed: Kubernetes would accept this.                     │",
                "│                                                                      │",
                "╰───────────────────────────────────────────────── ⏎ scale   esc back ─╯",
            ],
            "{}",
            rows.join("\n")
        );
        assert_eq!(rows[23].trim_end(), "  ⏎ scale  esc back  ? help  q quit");
        press(&mut a, KeyCode::Char('?'));
        let all = screen(120, 36, &a).join("\n");
        assert!(all.contains("Enter             scale "), "{all}");
        assert!(all.contains("Esc               back "), "{all}");
    }

    fn disks_dialog(typed: &str) -> App {
        let mut a = asked("1");
        apply_hpas(&mut a, KindUpdate::Listed(vec![]));
        a.confirm = Some(Confirm {
            plan: None,
            ports: None,
            edit: None,
            owner: None,
            replica_sets: Ok(std::collections::HashMap::new()),
            id: 9,
            op: Op::Scale {
                target: Target {
                    kind: Workload::StatefulSet,
                    namespace: "lab".into(),
                    name: "db".into(),
                    uid: "u".into(),
                },
                from: 3,
                to: 1,
                disks_go: true,
            },
            pod: None,
            consequence: Some(
                "3 → 1: 2 pods are stopped. Their disks (PersistentVolumeClaims) are deleted \
                 too, with the data on them."
                    .into(),
            ),
            stage: Stage::Answered(Verdict {
                allowed: true,
                message: "Dry-run passed: Kubernetes would accept this.".into(),
            }),
            seen: true,
            needs_name: true,
            typed: typed.into(),
            before: Default::default(),
        });
        a
    }

    #[test]
    fn a_scale_that_deletes_disks_asks_for_the_name() {
        let rows = screen(80, 24, &disks_dialog("d"));
        assert_eq!(
            dialog_rows(&rows),
            [
                "╭─ Scale · StatefulSet · lab/db ───────────────────────────────────────╮",
                "│                                                                      │",
                "│  3 → 1: 2 pods are stopped. Their disks (PersistentVolumeClaims)     │",
                "│  are deleted too, with the data on them.                             │",
                "│                                                                      │",
                "│  Context  kind-k8rs                                                  │",
                "│                                                                      │",
                "│  ✓ Dry-run passed: Kubernetes would accept this.                     │",
                "│                                                                      │",
                "│  Name     d▏                                                         │",
                "│           Type the StatefulSet's name to scale it.                   │",
                "│                                                                      │",
                "╰─────────────────────────────────────────────────────────── esc back ─╯",
            ],
            "{}",
            rows.join("\n")
        );
        assert_eq!(rows[23].trim_end(), "  esc back", "? and q are text");
        let rows = screen(80, 24, &disks_dialog("db"));
        let all = rows.join("\n");
        assert!(all.contains("⏎ scale   esc back ─╯"), "{all}");
        assert!(
            all.contains("Name     db▏") && !all.contains("Type the"),
            "{all}"
        );
        assert_eq!(rows[23].trim_end(), "  ⏎ scale  esc back");
    }

    #[test]
    fn a_long_typed_name_keeps_its_end_and_every_part_at_80x24() {
        let mut a = disks_dialog(&format!("{}end", "d".repeat(250)));
        a.raw_context = "c".repeat(253);
        a.confirm.as_mut().unwrap().pod = Some("p".repeat(253));
        let all = screen(80, 24, &a).join("\n");
        for part in [
            "╭─ Scale",
            "belongs to",
            "with the data on them.",
            "Context",
            "✓ Dry-run",
            "dend▏",
            "Type the StatefulSet's name",
            "esc back ─╯",
        ] {
            assert!(all.contains(part), "{part}: {all}");
        }
    }

    #[test]
    fn the_check_of_a_scale_repeats_what_the_hpa_does() {
        let mut a = disks_dialog("");
        let Op::Scale { target, .. } = &a.confirm.as_ref().unwrap().op else {
            panic!("not a scale");
        };
        let hpa = json!({"metadata": {"name": "it", "namespace": target.namespace},
            "spec": {"scaleTargetRef": {"apiVersion": "apps/v1", "kind": target.kind.kind(),
                "name": target.name}, "minReplicas": 1, "maxReplicas": 10}});
        a.hpa_objs = vec![from_value(hpa).unwrap()];
        for (width, height) in [(80, 24), (120, 36)] {
            let all = screen(width, height, &a).join("\n");
            assert!(
                all.contains("◷ The HPA lab/it also sets this number (1 to 10)"),
                "{all}"
            );
        }
        // It fits without the empty rows.
        a.raw_context = "c".repeat(100);
        a.confirm.as_mut().unwrap().pod = Some("p".repeat(253));
        let all = screen(80, 24, &a).join("\n");
        assert!(all.contains("◷ The HPA lab/it"), "{all}");
    }

    #[test]
    fn a_scale_and_its_number_show_a_name_whole_that_the_title_cuts() {
        let ns = "n".repeat(63);
        for end in ["a", "b"] {
            let name = format!("{}{end}", "w".repeat(252));
            let whole = format!("{ns}/{name}");

            let mut a = asked("3");
            let i = a.scale.as_mut().unwrap();
            (i.target.namespace, i.target.name) = (ns.clone(), name.clone());
            i.pod = Some("p".repeat(253));
            a.hpas_error = Some(crate::k8s::Failure::from_error(&anyhow::anyhow!("x")));
            let rows = screen(80, 24, &a);
            let all = rows.join("\n");
            assert_eq!(text_of("Object", &rows), whole, "{all}");
            assert!(all.contains("Pods     3▏"), "{all}");
            assert!(all.contains("change it back."), "{all}");

            for (typed, to) in [("", 1), (&name[..252], 1), (&name[..252], 0)] {
                let mut a = disks_dialog(typed);
                // The longest warning takes its rows too.
                a.hpas_error = Some(crate::k8s::Failure::from_error(&anyhow::anyhow!("x")));
                a.raw_context = "c".repeat(253);
                let c = a.confirm.as_mut().unwrap();
                c.pod = Some("p".repeat(253));
                if let Op::Scale { target, .. } = &mut c.op {
                    (target.namespace, target.name) = (ns.clone(), name.clone());
                }
                if to == 0 {
                    let text = scale_consequence(&name, 100, 0);
                    c.consequence = Some(format!("{text} {}", disks_consequence(100, 0)));
                }
                let rows = screen(80, 24, &a);
                let all = rows.join("\n");
                assert_eq!(text_of("Object", &rows), whole, "{all}");
                assert!(all.contains("with the data on them."), "{all}");
                assert!(all.contains("Type the StatefulSet's name"), "{all}");
            }
        }
    }

    #[test]
    fn a_daemonset_names_the_restart_only() {
        let mut a = on(KindId::DaemonSet);
        assert!(screen(120, 36, &a)[35].contains("t restart   m edit   / filter"));
        press(&mut a, KeyCode::Char('?'));
        let all = screen(120, 36, &a).join("\n");
        assert!(
            all.contains("t                 restart ") && !all.contains("· scale"),
            "{all}"
        );

        let mut a = on(KindId::DaemonSet);
        a.tab = Tab::Pods;
        let pod = json!({"metadata": {"name": "p", "namespace": "lab", "ownerReferences": [
            {"apiVersion": "apps/v1", "kind": "DaemonSet", "name": "ds", "uid": "u",
             "controller": true}]}});
        apply_pods(&mut a, KindUpdate::Listed(vec![from_value(pod).unwrap()]));
        press(&mut a, KeyCode::Enter);
        let all = screen(120, 36, &a).join("\n");
        assert!(
            all.contains("│  t restart  m edit    on the DaemonSet lab/ds "),
            "{all}"
        );
        press(&mut a, KeyCode::Char('?'));
        let all = screen(120, 36, &a).join("\n");
        assert!(
            all.contains("t                 restart its owner "),
            "{all}"
        );
    }

    #[test]
    fn the_pods_help_names_both_keys_for_the_owner() {
        let mut a = on(KindId::Deployment);
        a.tab = Tab::Pods;
        let pod = json!({"metadata": {"name": "p", "namespace": "lab"}});
        apply_pods(&mut a, KindUpdate::Listed(vec![from_value(pod).unwrap()]));
        press(&mut a, KeyCode::Char('?'));
        let all = screen(120, 36, &a).join("\n");
        assert!(
            all.contains("t · s             restart · scale its owner "),
            "{all}"
        );
    }
}
