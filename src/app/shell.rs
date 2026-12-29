use ratatui::crossterm::event::KeyCode;

use super::confirm::{may_write, open_ready, say};
use super::guard::offers_writes;
use super::logs::selected_pod;
use super::{App, moved, pod_object};
use crate::k8s::{LogTarget, Mark, RunState, log_targets};
use crate::ops::Op;

const PROGRAM: &str = "sh";

// Which container the shell opens in, when more than one runs.
pub struct ShellPick {
    pub namespace: String,
    pub pod: String,
    pub uid: String,
    pub targets: Vec<LogTarget>,
    pub at: usize,
}

impl ShellPick {
    fn op(&self) -> Option<Op> {
        Some(Op::Exec {
            namespace: self.namespace.clone(),
            pod: self.pod.clone(),
            uid: self.uid.clone(),
            container: self.targets.get(self.at)?.name.clone(),
            command: vec![PROGRAM.into()],
        })
    }
}

// Nothing when no container runs: there is nothing to open a shell in.
fn selected_shell(app: &App) -> Option<ShellPick> {
    app.overview.as_ref()?;
    let (namespace, pod) = selected_pod(app)?;
    let object = pod_object(app, &namespace, &pod)?;
    let uid = object.metadata.uid.clone()?;
    let mut targets = log_targets(object);
    targets.retain(|t| t.state == RunState::Running);
    (!targets.is_empty()).then_some(ShellPick {
        namespace,
        pod,
        uid,
        targets,
        at: 0,
    })
}

pub fn offers_shell(app: &App) -> bool {
    offers_writes(app) && selected_shell(app).is_some()
}

pub fn shell_key(app: &mut App) {
    let Some(pick) = selected_shell(app).filter(|_| may_write(app)) else {
        return;
    };
    match pick.op().filter(|_| pick.targets.len() == 1) {
        Some(op) => open_ready(app, op),
        None => app.shell_pick = Some(pick),
    }
}

pub fn shell_pick_key(app: &mut App, code: KeyCode) {
    let Some(pick) = &mut app.shell_pick else {
        return;
    };
    let len = pick.targets.len();
    match code {
        KeyCode::Char('j') | KeyCode::Down => pick.at = moved(pick.at, len, 1),
        KeyCode::Char('k') | KeyCode::Up => pick.at = moved(pick.at, len, -1),
        KeyCode::Char('g') => pick.at = 0,
        KeyCode::Char('G') => pick.at = len.saturating_sub(1),
        KeyCode::Enter => {
            let op = app.shell_pick.take().and_then(|pick| pick.op());
            if let Some(op) = op.filter(|_| may_write(app)) {
                open_ready(app, op);
            }
        }
        _ => {}
    }
}

// The shell is over, or never opened: the dialog goes and the status line says how it ended.
pub fn shell_over(app: &mut App, id: u64, mark: Mark, text: &str) {
    app.confirm.take_if(|c| c.id == id);
    say(app, mark, text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Stage, Step, Tab, give_ops, handle_key, saw_confirm};
    use crate::k8s::PodRow;
    use crate::theme::{Flavour, theme};
    use k8s_openapi::api::core::v1::Pod;
    use k8s_openapi::serde_json::{from_value, json};
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers};

    fn press(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::new(code, KeyModifiers::NONE));
    }

    // One pod with a container for each name; `true` runs.
    fn on_pod(containers: &[(&str, bool)]) -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), "kind".into(), "s".into());
        give_ops(&mut a);
        let state = |runs: bool| match runs {
            true => json!({ "running": {} }),
            false => json!({ "waiting": { "reason": "CrashLoopBackOff" } }),
        };
        let spec: Vec<_> = containers.iter().map(|c| json!({ "name": c.0 })).collect();
        let status = containers.iter().map(|c| {
            json!({ "name": c.0, "image": "i", "imageID": "i", "ready": c.1,
                "restartCount": 0, "state": state(c.1) })
        });
        let pod: Pod = from_value(json!({
            "metadata": { "namespace": "lab", "name": "web-1", "uid": "u-1" },
            "spec": { "containers": spec },
            "status": { "phase": "Running", "containerStatuses": status.collect::<Vec<_>>() },
        }))
        .unwrap();
        a.pods = vec![PodRow::from(&pod)];
        a.pod_objs = vec![pod];
        a.pods_listed = true;
        a.tab = Tab::Pods;
        a
    }

    fn container(a: &App) -> Option<&str> {
        match &a.confirm.as_ref()?.op {
            Op::Exec {
                container, command, ..
            } if command == &["sh"] => Some(container),
            _ => None,
        }
    }

    #[test]
    fn e_asks_first_and_enter_sends_only_what_was_drawn() {
        for detail in [false, true] {
            let mut a = on_pod(&[("c", true)]);
            a.detail = detail;
            press(&mut a, KeyCode::Char('e'));
            assert_eq!(container(&a), Some("c"), "detail {detail}");
            assert!(a.op_requests.is_empty(), "there is no dry-run for a shell");
            press(&mut a, KeyCode::Enter);
            assert!(a.op_requests.is_empty(), "typed ahead of the dialog");
            saw_confirm(&mut a, true);
            press(&mut a, KeyCode::Enter);
            assert_eq!(a.op_requests[0].step, Step::Send);
            assert_eq!(a.confirm.as_ref().unwrap().stage, Stage::Sending);
        }
    }

    #[test]
    fn esc_leaves_a_line_for_the_audit_log_and_nothing_open() {
        let mut a = on_pod(&[("c", true)]);
        press(&mut a, KeyCode::Char('e'));
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_none());
        assert_eq!(a.op_requests[0].step, Step::Cancel);
    }

    #[test]
    fn more_than_one_running_container_is_picked_first() {
        let mut a = on_pod(&[("a", true), ("b", false), ("c", true)]);
        press(&mut a, KeyCode::Char('e'));
        let names = |a: &App| -> Vec<String> {
            let pick = a.shell_pick.as_ref().unwrap();
            pick.targets.iter().map(|t| t.name.clone()).collect()
        };
        assert_eq!(
            names(&a),
            ["a", "c"],
            "the one that does not run is no choice"
        );
        for key in ['r', 'x', 't', '3', 'n'] {
            press(&mut a, KeyCode::Char(key));
            assert!(a.shell_pick.is_some() && a.confirm.is_none(), "{key}");
        }
        assert!(!a.contexts_loading && !a.retry_now && a.picker.is_none());
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Enter);
        assert!(a.shell_pick.is_none());
        assert_eq!(container(&a), Some("c"));
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Char('e'));
        press(&mut a, KeyCode::Esc);
        assert!(a.shell_pick.is_none() && a.confirm.is_none());
        assert_eq!(a.tab, Tab::Pods);
    }

    #[test]
    fn e_does_nothing_without_a_running_container_or_with_writes_off() {
        let mut a = on_pod(&[("c", false)]);
        assert!(!offers_shell(&a));
        press(&mut a, KeyCode::Char('e'));
        assert!(a.confirm.is_none() && a.shell_pick.is_none());

        let mut a = on_pod(&[("c", true)]);
        assert!(offers_shell(&a));
        a.read_only = true;
        assert!(!offers_shell(&a));
        press(&mut a, KeyCode::Char('e'));
        assert!(a.confirm.is_none() && a.shell_pick.is_none());
    }

    #[test]
    fn the_end_closes_the_dialog_and_is_said() {
        let mut a = on_pod(&[("c", true)]);
        press(&mut a, KeyCode::Char('e'));
        let id = a.confirm.as_ref().unwrap().id;
        shell_over(&mut a, id, Mark::Ok, "over");
        assert!(a.confirm.is_none());
        assert_eq!(a.status.as_ref().unwrap().text, "over");
    }

    // A shell of a connection that was left ends while the next one is asked for.
    #[test]
    fn the_end_of_another_shell_leaves_the_dialog_open() {
        let mut a = on_pod(&[("c", true)]);
        press(&mut a, KeyCode::Char('e'));
        let id = a.confirm.as_ref().unwrap().id;
        shell_over(&mut a, id - 1, Mark::Warn, "over");
        assert!(a.confirm.is_some(), "the dialog of another shell is gone");
        assert_eq!(a.status.as_ref().unwrap().text, "over");
    }
}
