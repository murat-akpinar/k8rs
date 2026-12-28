use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use super::confirm::{draw_dialog, marked_text, object_rows, sentence};
use super::fit_text;
use super::guard::{CURSOR, TEXT_ROOM, labelled_at};
use crate::app::{App, Confirm, Field, OpenForward, PortInput, Stage, shown_name};
use crate::k8s::Mark;
use crate::ops::Op;
use crate::theme::Theme;

pub const VERB: &str = "Forward a port";
const STOP: &str = "Stop the forward";
pub const OTHER_FIELD: &str = "tab other field";
const STOP_KEYS: [&str; 2] = ["⏎ stop", "esc keep it"];
const LABEL: usize = 12;
const MEANS: &str = "Opens a port on this computer that leads to the pod. Only this computer can reach it. It closes when k8rs quits, when you switch the context, or when the pod goes away.";
const NO_PORT: &str = "Only a number from 1 to 65535.";

// What stands in the way: the number that is typed now, else what came back of the last try.
fn problem<'a>(c: &'a Confirm, input: &PortInput) -> Option<&'a str> {
    match &c.stage {
        _ if input.is_refused() => Some(NO_PORT),
        Stage::Answered(verdict) if !verdict.allowed => Some(&verdict.message),
        _ => None,
    }
}

fn field(label: &str, typed: &str, input: Option<&PortInput>, t: &Theme) -> Line<'static> {
    // Marked while the first digit replaces it.
    let fresh = input.is_some_and(|input| input.fresh);
    let style = if fresh { t.selected } else { t.text };
    let cursor = input.map_or("", |_| CURSOR);
    Line::from(vec![
        Span::styled(format!("  {label:<LABEL$}"), t.muted),
        Span::styled(typed.to_owned(), style),
        Span::styled(cursor, t.text),
    ])
}

pub(super) fn lines(
    app: &App,
    c: &Confirm,
    input: &PortInput,
    object: Vec<Line<'static>>,
) -> Vec<Line<'static>> {
    let t = &app.theme;
    let cursor = |at| (input.at == at && !c.is_running()).then_some(input);
    let mut lines = vec![Line::default()];
    lines.extend(sentence(MEANS, t));
    lines.push(Line::default());
    lines.extend(object);
    lines.extend([
        field("Pod port", &input.remote, cursor(Field::Remote), t),
        field("Local port", &input.local, cursor(Field::Local), t),
        Line::default(),
    ]);
    if let Some(why) = problem(c, input) {
        lines.extend(marked_text(Some(Mark::Error), why, t));
        lines.push(Line::default());
        return lines;
    }
    if let Some(port) = input.local_port() {
        let address = format!("http://127.0.0.1:{port}");
        lines.extend(labelled_at(LABEL, "Then open", &[&address], t));
        lines.push(Line::default());
    }
    let context = fit_text(&shown_name(&app.raw_context), TEXT_ROOM - LABEL);
    lines.extend(labelled_at(LABEL, "Context", &[&context], t));
    lines.push(Line::default());
    if c.is_running() {
        lines.extend(marked_text(None, "Opening it…", t));
        lines.push(Line::default());
    }
    lines
}

pub fn stop_hints() -> Vec<&'static str> {
    STOP_KEYS.into_iter().chain(["? help", "q quit"]).collect()
}

pub fn draw_stop(frame: &mut Frame, body: Rect, app: &App, open: &OpenForward) {
    let Op::PortForward { remote, local, .. } = &open.op else {
        return;
    };
    let (t, object) = (&app.theme, open.op.object());
    let text = format!(
        "127.0.0.1:{local} no longer leads to port {remote} of {}.",
        object.label()
    );
    let lines = |most| {
        let mut lines = vec![Line::default()];
        lines.extend(sentence(&text, t));
        lines.push(Line::default());
        let object = object_rows(STOP, &object, most, t);
        if !object.is_empty() {
            lines.extend(object);
            lines.push(Line::default());
        }
        lines
    };
    draw_dialog(frame, body, (STOP, &object, &STOP_KEYS), lines, t);
}

fn name(open: &OpenForward) -> String {
    match &open.op {
        Op::PortForward { local, .. } => format!("{}:{local}", open.op.object().label()),
        _ => String::new(),
    }
}

// For the header, the longest first: every name, fewer of them with `+N`, and only the number.
pub(super) fn header_texts(open: &[OpenForward]) -> Vec<String> {
    let names: Vec<String> = open.iter().map(name).collect();
    let some = |shown: usize| {
        let more = names.len() - shown;
        let more = (more > 0).then(|| format!(" +{more}"));
        format!(
            "⇄ {}{}",
            names[..shown].join("  "),
            more.unwrap_or_default()
        )
    };
    let number = (!names.is_empty()).then(|| format!("⇄ {}", names.len()));
    (1..=names.len()).rev().map(some).chain(number).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Tab, apply_pods, give_ops, handle_key, saw_confirm};
    use crate::k8s::KindUpdate;
    use crate::ops::Verdict;
    use crate::theme::{Flavour, theme};
    use k8s_openapi::serde_json::{from_value, json};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn screen(width: u16, height: u16, app: &App) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    fn press(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::new(code, KeyModifiers::NONE));
    }

    // On the pod lab/http, which names port 80.
    fn on_http() -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), "kind-k8rs".into(), "s".into());
        a.tab = Tab::Pods;
        give_ops(&mut a);
        let pod = json!({
            "metadata": {"name": "http", "namespace": "lab", "uid": "u"},
            "spec": {"containers": [{"name": "c", "ports": [{"containerPort": 80}]}]},
            "status": {"phase": "Running"}});
        apply_pods(&mut a, KindUpdate::Listed(vec![from_value(pod).unwrap()]));
        a
    }

    fn open(name: &str, local: u16) -> OpenForward {
        OpenForward {
            id: 7,
            op: Op::PortForward {
                namespace: "lab".into(),
                pod: name.into(),
                uid: "u".into(),
                remote: 80,
                local,
            },
        }
    }

    // The rows of the open box.
    fn dialog(a: &App) -> Vec<String> {
        let rows = screen(80, 24, a);
        let cut = |row: &String| row.chars().skip(4).take(72).collect::<String>();
        let rows: Vec<String> = rows.iter().map(cut).collect();
        let first = rows.iter().position(|r| r.starts_with('╭')).unwrap();
        let last = rows.iter().position(|r| r.starts_with('╰')).unwrap();
        rows[first..=last].to_vec()
    }

    #[test]
    fn the_dialog_is_drawn_as_in_the_mockup() {
        let mut a = on_http();
        press(&mut a, KeyCode::Char('w'));
        assert_eq!(
            dialog(&a),
            [
                "╭─ Forward a port · Pod · lab/http ────────────────────────────────────╮",
                "│                                                                      │",
                "│  Opens a port on this computer that leads to the pod. Only this      │",
                "│  computer can reach it. It closes when k8rs quits, when you switch   │",
                "│  the context, or when the pod goes away.                             │",
                "│                                                                      │",
                "│  Pod port    80                                                      │",
                "│  Local port  8080▏                                                   │",
                "│                                                                      │",
                "│  Then open   http://127.0.0.1:8080                                   │",
                "│                                                                      │",
                "│  Context     kind-k8rs                                               │",
                "│                                                                      │",
                "╰─────────────────────────── ⏎ forward   tab other field   esc cancel ─╯",
            ]
        );
        let rows = screen(80, 24, &a);
        assert!(rows[22].starts_with(" $ kubectl port-forward pod/http 8080:80 -n lab "));
        assert_eq!(
            rows[23].trim_end(),
            "  ⏎ forward  tab other field  esc cancel"
        );
    }

    #[test]
    fn a_port_in_use_is_drawn_as_in_the_mockup_and_a_wrong_number_like_it() {
        let mut a = on_http();
        press(&mut a, KeyCode::Char('w'));
        let c = a.confirm.as_mut().unwrap();
        c.stage = Stage::Answered(Verdict {
            allowed: false,
            message: "Port 8080 is already in use on this computer. Type another one.".into(),
        });
        let rows = dialog(&a);
        assert_eq!(
            rows[6..],
            [
                "│  Pod port    80                                                      │",
                "│  Local port  8080▏                                                   │",
                "│                                                                      │",
                "│  × Port 8080 is already in use on this computer. Type another one.   │",
                "│                                                                      │",
                "╰─────────────────────────────────────── tab other field   esc cancel ─╯",
            ]
        );
        saw_confirm(&mut a, true);
        for c in "99999".chars() {
            press(&mut a, KeyCode::Char(c));
        }
        let rows = dialog(&a);
        assert!(rows[7].contains("Local port  99999▏"), "{rows:#?}");
        assert!(rows[9].contains("× Only a number from 1 to 65535."));
        assert!(!rows.last().unwrap().contains("forward"));
    }

    #[test]
    fn while_it_opens_no_key_is_named_that_does_not_work() {
        let mut a = on_http();
        press(&mut a, KeyCode::Char('w'));
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Enter);
        let rows = dialog(&a);
        assert!(rows.iter().any(|r| r.contains("◌ Opening it…")));
        assert!(!rows.last().unwrap().contains("esc") && !rows[7].contains('▏'));
    }

    #[test]
    fn a_long_name_leaves_every_part_of_the_dialog_on_the_screen() {
        let mut a = on_http();
        press(&mut a, KeyCode::Char('w'));
        a.raw_context = "c".repeat(253);
        if let Op::PortForward { namespace, pod, .. } = &mut a.confirm.as_mut().unwrap().op {
            (*namespace, *pod) = ("n".repeat(63), "p".repeat(253));
        }
        let all = dialog(&a).join("\n");
        for part in [
            "Pod port    80 ",
            "8080▏",
            "Then open",
            "Context     cc",
            "esc cancel ─╯",
        ] {
            assert!(all.contains(part), "{part}: {all}");
        }
    }

    #[test]
    fn stopping_is_drawn_as_in_the_mockup() {
        let mut a = on_http();
        a.forwards = vec![open("http", 8080)];
        press(&mut a, KeyCode::Char('w'));
        assert_eq!(
            dialog(&a),
            [
                "╭─ Stop the forward · Pod · lab/http ──────────────────────────────────╮",
                "│                                                                      │",
                "│  127.0.0.1:8080 no longer leads to port 80 of lab/http.              │",
                "│                                                                      │",
                "╰─────────────────────────────────────────────── ⏎ stop   esc keep it ─╯",
            ]
        );
        let rows = screen(80, 24, &a);
        assert!(rows[22].contains("$ kubectl port-forward pod/http 8080:80 -n lab"));
        assert_eq!(rows[23].trim_end(), "  ⏎ stop  esc keep it  ? help  q quit");
        press(&mut a, KeyCode::Char('?'));
        let all = screen(80, 24, &a).join("\n");
        assert!(all.contains("  Enter             stop ") && all.contains("keep it"));
    }

    fn header(width: u16, open: Vec<OpenForward>) -> String {
        let mut a = on_http();
        let o = a.overview.as_mut().unwrap();
        (o.server, o.k8s_version) = ("https://127.0.0.1:45481".into(), "v1.37.0".into());
        a.forwards = open;
        screen(width, 36, &a)[0].clone()
    }

    #[test]
    fn the_header_names_the_forwards_as_in_the_mockup() {
        let wide = header(120, vec![open("http", 8080)]);
        let start =
            " ⬢ k8rs │ context kind-k8rs  cluster https://127.0.0.1:45481  kubernetes v1.37.0";
        assert!(
            wide.starts_with(&format!("{start}  ⇄ lab/http:8080 ")),
            "{wide}"
        );
        assert!(wide.ends_with("● connected "));
        let narrow = header(80, vec![open("http", 8080)]);
        let start = " ⬢ k8rs │ kind-k8rs · v1.37.0  ⇄ lab/http:8080 ";
        assert!(narrow.starts_with(start), "{narrow}");
    }

    #[test]
    fn forwards_that_do_not_fit_drop_the_address_then_names_then_leave_a_number() {
        let three = || vec![open("http", 8080), open("web-1", 9080), open("db-0", 5432)];
        let wide = header(120, three());
        assert!(!wide.contains("cluster"), "{wide}");
        assert!(
            wide.contains("v1.37.0  ⇄ lab/http:8080  lab/web-1:9080  lab/db-0:5432 "),
            "{wide}"
        );
        let narrow = header(80, three());
        assert!(
            narrow.contains("v1.37.0  ⇄ lab/http:8080  lab/web-1:9080 +1 "),
            "{narrow}"
        );
        let long = vec![open(&"p".repeat(60), 1), open("b", 2)];
        let narrow = header(80, long);
        assert!(
            narrow.starts_with(" ⬢ k8rs │ kind-k8rs · v1.37.0  ⇄ 2 "),
            "{narrow}"
        );
        assert!(narrow.ends_with("● connected "));
    }

    #[test]
    fn the_key_is_named_in_the_line_the_popup_and_the_help_only_where_it_works() {
        let mut a = on_http();
        assert!(screen(120, 36, &a)[35].contains("   w forward   "));
        a.detail = true;
        let popup = "  l logs     d describe   y YAML    w forward a port ";
        assert!(screen(80, 24, &a).join("\n").contains(popup));
        for detail in [true, false] {
            a.detail = detail;
            press(&mut a, KeyCode::Char('?'));
            let all = screen(80, 24, &a).join("\n");
            assert!(all.contains("  w                 forward a port "), "{all}");
            press(&mut a, KeyCode::Char('?'));
        }
        a.read_only = true;
        for detail in [true, false] {
            a.detail = detail;
            assert!(!screen(120, 36, &a).join("\n").contains("w forward"));
        }
    }
}
