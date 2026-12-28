use ratatui::crossterm::event::KeyCode;

use super::confirm::{Confirm, Stage, may_write, open_ready, say};
use super::follow::pods_current;
use super::guard::offers_writes;
use super::logs::selected_pod;
use super::{App, pod_object};
use crate::forward::End;
use crate::k8s::{Mark, first_port};
use crate::ops::{Op, Verdict};

const RUNNING: &str = "Running";
const PORT_DIGITS: usize = 5;
// Below it a port needs rights that a user rarely has.
const FIRST_FREE_PORT: u16 = 1024;
const RAISED_BY: u16 = 8000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Field {
    #[default]
    Remote,
    Local,
}

// The two inputs of the dialog.
#[derive(Debug, Default)]
pub struct PortInput {
    pub remote: String,
    pub local: String,
    pub at: Field,
    // Nothing was typed since the cursor came: the first digit replaces the number.
    pub fresh: bool,
    // From then on it does not follow the pod's port any more.
    local_typed: bool,
}

// One that is open. `op` has its pod and its ports.
#[derive(Debug, PartialEq)]
pub struct OpenForward {
    pub id: u64,
    pub op: Op,
}

fn port(typed: &str) -> Option<u16> {
    typed.parse().ok().filter(|port| *port != 0)
}

fn suggested(remote: &str) -> String {
    let near = |remote: u16| match remote < FIRST_FREE_PORT {
        true => remote + RAISED_BY,
        false => remote,
    };
    port(remote).map_or_else(String::new, |remote| near(remote).to_string())
}

impl PortInput {
    // The cursor starts where something is still to be decided.
    fn of(remote: Option<u16>) -> Self {
        let remote = remote.map_or_else(String::new, |port| port.to_string());
        Self {
            local: suggested(&remote),
            at: match remote.is_empty() {
                true => Field::Remote,
                false => Field::Local,
            },
            remote,
            fresh: true,
            local_typed: false,
        }
    }

    pub fn local_port(&self) -> Option<u16> {
        port(&self.local)
    }

    pub fn is_ready(&self) -> bool {
        port(&self.remote).is_some() && self.local_port().is_some()
    }

    pub fn is_refused(&self) -> bool {
        let bad = |typed: &String| !typed.is_empty() && port(typed).is_none();
        bad(&self.remote) || bad(&self.local)
    }

    fn edit(&mut self, code: KeyCode) {
        let fresh = std::mem::take(&mut self.fresh);
        let typed = match self.at {
            Field::Remote => &mut self.remote,
            Field::Local => &mut self.local,
        };
        match code {
            KeyCode::Char(c) => {
                if fresh {
                    typed.clear();
                }
                if typed.len() < PORT_DIGITS {
                    typed.push(c);
                }
            }
            _ => {
                typed.pop();
            }
        }
        self.local_typed |= self.at == Field::Local;
        if !self.local_typed {
            self.local = suggested(&self.remote);
        }
    }

    fn switch(&mut self) {
        self.fresh = true;
        self.at = match self.at {
            Field::Remote => Field::Local,
            Field::Local => Field::Remote,
        };
    }
}

// Every key but `Enter` and `Esc`, and only once the inputs were drawn. A changed number is worth
// another try after a refusal.
pub(super) fn port_key(c: &mut Confirm, code: KeyCode) {
    let Some(input) = c.ports.as_mut().filter(|_| c.seen) else {
        return;
    };
    match code {
        KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => return input.switch(),
        KeyCode::Backspace => input.edit(code),
        KeyCode::Char(digit) if digit.is_ascii_digit() => input.edit(code),
        _ => return,
    }
    if let Op::PortForward { remote, local, .. } = &mut c.op {
        *remote = port(&input.remote).unwrap_or_default();
        *local = input.local_port().unwrap_or_default();
    }
    c.stage = Stage::Answered(Verdict {
        allowed: true,
        message: String::new(),
    });
}

// Only a running pod can be reached.
fn selected_target(app: &App) -> Option<(Op, PortInput)> {
    app.overview.as_ref()?;
    let (namespace, pod) = selected_pod(app)?;
    let object = pod_object(app, &namespace, &pod)?;
    let phase = object.status.as_ref().and_then(|s| s.phase.as_deref());
    let uid = object.metadata.uid.clone()?;
    let mut containers = object.spec.iter().flat_map(|spec| &spec.containers);
    let named = containers.find_map(first_port);
    let input = PortInput::of(named.and_then(|port| u16::try_from(port).ok()));
    let op = Op::PortForward {
        namespace,
        pod,
        uid,
        remote: port(&input.remote).unwrap_or_default(),
        local: input.local_port().unwrap_or_default(),
    };
    (phase == Some(RUNNING)).then_some((op, input))
}

// The forward of the selected pod.
fn selected_open(app: &App) -> Option<&OpenForward> {
    let (namespace, pod) = selected_pod(app)?;
    let uid = pod_object(app, &namespace, &pod)?.metadata.uid.as_deref()?;
    let mut open = app.forwards.iter();
    open.find(|f| f.op.object().has_uid(uid))
}

pub fn offers_forward(app: &App) -> bool {
    selected_open(app).is_some() || (offers_writes(app) && selected_target(app).is_some())
}

// Stopping changes nothing in the cluster, so it needs no right to write.
pub(super) fn forward_key(app: &mut App) {
    if let Some(open) = selected_open(app) {
        let id = open.id;
        app.forward_stop = Some(StopAsk { id, seen: false });
        return;
    }
    let Some((op, input)) = selected_target(app).filter(|_| may_write(app)) else {
        return;
    };
    open_ready(app, op);
    if let Some(c) = &mut app.confirm {
        c.ports = Some(input);
    }
}

// The open question whether to stop a forward. `seen` is set by `saw_confirm`.
pub struct StopAsk {
    id: u64,
    pub(super) seen: bool,
}

// The forward that the open question is about.
pub fn asked_forward(app: &App) -> Option<&OpenForward> {
    let id = app.forward_stop.as_ref()?.id;
    app.forwards.iter().find(|f| f.id == id)
}

pub(super) fn stop_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Enter => {
            let asked = app.forward_stop.take_if(|asked| asked.seen);
            let stopped = asked.map(|asked| (asked.id, End::Stopped));
            app.forward_ends.extend(stopped);
        }
        KeyCode::Esc => app.forward_stop = None,
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.help = true,
        _ => {}
    }
}

pub(super) fn forward_opened(app: &mut App, id: u64, op: &Op) {
    if matches!(op, Op::PortForward { .. }) {
        let op = op.clone();
        app.forwards.push(OpenForward { id, op });
    }
}

// Once per batch of updates. While the pod list has an error it may lack a pod that is still there.
pub fn refresh_forwards(app: &mut App) {
    if !app.pods_listed || !pods_current(app) {
        return;
    }
    let is_gone = |f: &&OpenForward| {
        let mut uids = app.pod_objs.iter().filter_map(|p| p.metadata.uid.as_ref());
        !uids.any(|uid| f.op.object().has_uid(uid))
    };
    let gone = app.forwards.iter().filter(is_gone);
    let gone: Vec<_> = gone.map(|f| (f.id, End::PodGone)).collect();
    app.forward_ends.extend(gone);
}

// One of a context that was left is not said, unless the audit log has no line for it.
pub fn forward_over(app: &mut App, id: u64, mark: Mark, text: &str) {
    let open = app.forwards.len();
    app.forwards.retain(|f| f.id != id);
    app.forward_stop.take_if(|asked| asked.id == id);
    if app.forwards.len() < open || mark == Mark::Warn {
        say(app, mark, text);
    }
}

// A browser tries again and again: the same reason is said once.
pub fn forward_failed(app: &mut App, id: u64, why: &str) {
    let said = app.status.as_ref().is_some_and(|s| s.text.ends_with(why));
    if app.forwards.iter().any(|f| f.id == id) && !said {
        say(app, Mark::Error, why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::confirm::{OpAnswer, Step, apply_op, saw_confirm};
    use crate::app::{Tab, apply_pods, give_ops, handle_key, reset_for_context, saw_status};
    use crate::k8s::KindUpdate;
    use crate::marks::Marks;
    use crate::ops::Outcome;
    use crate::theme::{Flavour, theme};
    use k8s_openapi::api::core::v1::Pod;
    use k8s_openapi::serde_json::{Value, from_value, json};
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers};

    fn press(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn type_text(a: &mut App, text: &str) {
        text.chars().for_each(|c| press(a, KeyCode::Char(c)));
    }

    fn pod(uid: &str, phase: &str, ports: Value) -> Pod {
        from_value(json!({
            "metadata": { "namespace": "lab", "name": "http", "uid": uid },
            "spec": { "containers": [{ "name": "c", "ports": ports }] },
            "status": { "phase": phase },
        }))
        .unwrap()
    }

    fn on(pod: Pod) -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), "kind".into(), "s".into());
        give_ops(&mut a);
        a.tab = Tab::Pods;
        apply_pods(&mut a, KindUpdate::Listed(vec![pod]));
        a
    }

    fn on_port(port: u16) -> App {
        on(pod("u", "Running", json!([{ "containerPort": port }])))
    }

    // The dialog is open and was drawn.
    fn asked(mut a: App) -> App {
        press(&mut a, KeyCode::Char('w'));
        saw_confirm(&mut a, true);
        a
    }

    fn inputs(a: &App) -> (&str, &str) {
        let input = a.confirm.as_ref().unwrap().ports.as_ref().unwrap();
        (&input.remote, &input.local)
    }

    fn sent(ok: bool, message: &str) -> OpAnswer {
        OpAnswer::Sent(Ok(Outcome {
            ok,
            template: None,
            message: message.into(),
        }))
    }

    fn forwarded() -> App {
        let mut a = asked(on_port(80));
        press(&mut a, KeyCode::Enter);
        let id = a.op_requests.pop().unwrap().id;
        apply_op(&mut a, id, sent(true, "Done."));
        a
    }

    #[test]
    fn the_ports_are_filled_in_and_enter_sends_them() {
        for (port, local) in [(80, 8080), (1023, 9023), (1024, 1024), (8080, 8080)] {
            let mut a = asked(on_port(port));
            let wanted = (port.to_string(), local.to_string());
            assert_eq!(inputs(&a), (wanted.0.as_str(), wanted.1.as_str()));
            assert!(a.op_requests.is_empty(), "there is no dry-run");
            press(&mut a, KeyCode::Enter);
            let sent = a.op_requests.pop().unwrap();
            assert_eq!(sent.step, Step::Send);
            let op = Op::PortForward {
                namespace: "lab".into(),
                pod: "http".into(),
                uid: "u".into(),
                remote: port,
                local,
            };
            assert_eq!(sent.op, op);
        }
    }

    #[test]
    fn a_pod_that_names_no_port_waits_for_one_and_the_local_one_follows_it() {
        let mut a = asked(on(pod("u", "Running", json!([]))));
        assert_eq!(inputs(&a), ("", ""));
        press(&mut a, KeyCode::Enter);
        assert!(a.op_requests.is_empty());
        type_text(&mut a, "q8?0x");
        assert!(!a.quit && !a.help && !a.contexts_loading);
        assert_eq!(inputs(&a), ("80", "8080"));
        press(&mut a, KeyCode::Tab);
        type_text(&mut a, "9");
        press(&mut a, KeyCode::BackTab);
        type_text(&mut a, "443");
        assert_eq!(inputs(&a), ("443", "9"), "it was typed by hand");
        press(&mut a, KeyCode::Backspace);
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Backspace);
        assert_eq!(inputs(&a), ("44", ""));
        press(&mut a, KeyCode::Enter);
        assert!(a.op_requests.is_empty(), "no local port");
        type_text(&mut a, "655369");
        assert_eq!(inputs(&a), ("44", "65536"));
        assert!(
            a.confirm
                .as_ref()
                .unwrap()
                .ports
                .as_ref()
                .unwrap()
                .is_refused()
        );
        press(&mut a, KeyCode::Enter);
        assert!(a.op_requests.is_empty(), "no such port");
    }

    #[test]
    fn keys_typed_ahead_of_the_dialog_change_and_send_nothing() {
        let mut a = on_port(80);
        press(&mut a, KeyCode::Char('w'));
        type_text(&mut a, "99");
        press(&mut a, KeyCode::Enter);
        assert_eq!(inputs(&a), ("80", "8080"));
        assert!(a.op_requests.is_empty());
    }

    #[test]
    fn after_a_refusal_another_port_can_be_tried_and_esc_closes() {
        let mut a = asked(on_port(80));
        press(&mut a, KeyCode::Enter);
        let id = a.op_requests.pop().unwrap().id;
        type_text(&mut a, "1");
        assert_eq!(inputs(&a), ("80", "8080"), "it is on its way");
        apply_op(&mut a, id, sent(false, "Port 8080 is already in use."));
        assert!(a.forwards.is_empty());
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Enter);
        assert!(a.op_requests.is_empty(), "not the same one again");
        type_text(&mut a, "8081");
        press(&mut a, KeyCode::Enter);
        let Op::PortForward { local, .. } = a.op_requests.pop().unwrap().op else {
            panic!("no forward");
        };
        assert_eq!(local, 8081);
        apply_op(&mut a, id, sent(false, "no"));
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_none() && a.op_requests.is_empty());

        let mut a = asked(on_port(80));
        press(&mut a, KeyCode::Esc);
        assert_eq!(a.op_requests[0].step, Step::Cancel);
    }

    #[test]
    fn w_on_a_forwarded_pod_asks_to_stop_it_also_with_writes_off() {
        for detail in [false, true] {
            let mut a = forwarded();
            assert_eq!(a.forwards.len(), 1);
            let said = a.status.as_ref().unwrap().text.clone();
            assert_eq!(said, "127.0.0.1:8080 now leads to port 80 of lab/http");
            a.marks = Marks::of(&["kind"]);
            a.detail = detail;
            for key in [KeyCode::Esc, KeyCode::Enter] {
                press(&mut a, KeyCode::Char('w'));
                saw_confirm(&mut a, true);
                assert!(a.confirm.is_none() && a.name_prompt.is_none());
                assert!(asked_forward(&a).is_some(), "detail {detail}");
                for c in ['w', '3', 'x', 'r', 't'] {
                    press(&mut a, KeyCode::Char(c));
                }
                assert!(asked_forward(&a).is_some() && a.tab == Tab::Pods);
                assert!(a.forward_ends.is_empty());
                press(&mut a, key);
                assert!(a.forward_stop.is_none() && !a.contexts_loading);
            }
            assert_eq!(a.forward_ends, [(a.forwards[0].id, End::Stopped)]);
        }
    }

    #[test]
    fn w_is_offered_on_a_running_pod_with_writes_and_on_a_forwarded_one() {
        assert!(offers_forward(&on_port(80)));
        let mut a = on(pod("u", "Pending", json!([{ "containerPort": 80 }])));
        assert!(!offers_forward(&a));
        press(&mut a, KeyCode::Char('w'));
        assert!(a.confirm.is_none());
        let mut a = on_port(80);
        a.read_only = true;
        assert!(!offers_forward(&a));
        press(&mut a, KeyCode::Char('w'));
        assert!(a.confirm.is_none());
        let mut a = forwarded();
        a.read_only = true;
        assert!(offers_forward(&a));
        // Made anew under the same name.
        apply_pods(
            &mut a,
            KindUpdate::Listed(vec![pod("u-2", "Running", json!([]))]),
        );
        assert!(!offers_forward(&a));
    }

    #[test]
    fn a_pod_that_goes_away_ends_its_forward_and_closes_the_question() {
        let mut a = forwarded();
        let id = a.forwards[0].id;
        refresh_forwards(&mut a);
        assert!(a.forward_ends.is_empty(), "it is there");
        press(&mut a, KeyCode::Char('w'));
        apply_pods(&mut a, KindUpdate::Listed(vec![]));
        refresh_forwards(&mut a);
        assert_eq!(a.forward_ends, [(id, End::PodGone)]);
        saw_status(&mut a, true);
        forward_over(&mut a, id, Mark::Error, "gone");
        assert!(a.forwards.is_empty() && a.forward_stop.is_none());
        assert_eq!(a.status.as_ref().unwrap().text, "gone");
    }

    #[test]
    fn a_pod_list_with_an_error_ends_nothing() {
        let mut a = forwarded();
        apply_pods(&mut a, KindUpdate::Listed(vec![]));
        a.pods_error = Some(crate::k8s::Failure::from_error(&anyhow::anyhow!("no")));
        refresh_forwards(&mut a);
        assert!(a.forward_ends.is_empty());
    }

    // The watch goes on, and a list that lacks an object is never taken.
    #[test]
    fn a_deleted_pod_ends_its_forward_also_while_another_object_cannot_be_read() {
        let mut a = forwarded();
        a.pods_error = Some(crate::k8s::Failure {
            kind: crate::k8s::ApiFailure::Unreadable,
            text: "one of them".into(),
        });
        refresh_forwards(&mut a);
        assert!(a.forward_ends.is_empty(), "it is there");
        a.pod_objs.clear();
        refresh_forwards(&mut a);
        assert_eq!(a.forward_ends, [(a.forwards[0].id, End::PodGone)]);
    }

    #[test]
    fn a_stop_is_not_confirmed_before_the_question_was_drawn() {
        let mut a = forwarded();
        press(&mut a, KeyCode::Char('w'));
        press(&mut a, KeyCode::Enter);
        saw_confirm(&mut a, false);
        press(&mut a, KeyCode::Enter);
        assert!(a.forward_ends.is_empty() && asked_forward(&a).is_some());
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Char('w'));
        press(&mut a, KeyCode::Enter);
        assert!(a.forward_ends.is_empty(), "it is a new question");
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.forward_ends.len(), 1);
    }

    #[test]
    fn a_reason_is_said_once_and_only_of_an_open_forward() {
        let mut a = forwarded();
        let id = a.forwards[0].id;
        saw_status(&mut a, true);
        for _ in 0..3 {
            forward_failed(&mut a, id, "Nothing answers.");
        }
        assert_eq!(a.status.as_ref().unwrap().text, "Nothing answers.");
        a.status = None;
        forward_failed(&mut a, id + 1, "Nothing answers.");
        assert!(a.status.is_none());
    }

    #[test]
    fn leaving_the_context_forgets_the_forwards_and_says_only_a_lost_line() {
        let mut a = forwarded();
        let id = a.forwards[0].id;
        a.forward_stop = Some(StopAsk { id, seen: true });
        a.forward_ends = vec![(id, End::Stopped)];
        reset_for_context(&mut a, "other".into());
        assert!(a.forwards.is_empty() && a.forward_stop.is_none() && a.forward_ends.is_empty());
        forward_over(&mut a, id, Mark::Ok, "closed");
        assert!(a.status.is_none());
        forward_over(&mut a, id, Mark::Warn, "no line");
        assert_eq!(a.status.as_ref().unwrap().text, "no line");
    }
}
