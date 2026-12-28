use super::App;
use super::confirm::say;
use super::guard::write_ops;
use crate::k8s::Mark;
use crate::ops::Target;

const NO_CHANGES: &str = "no changes, nothing was sent.";
// TODO: box "Edit: dry-run, diff, apply" sends it.
const NOT_SENT_YET: &str = "k8rs cannot send an edit yet, so nothing was changed.";

// Set by a key; the event loop starts the read and clears it.
pub struct EditRequest {
    pub id: u64,
    pub target: Target,
}

// The editor opens by itself once the object was read, so any key before that stops it: it must not
// take the terminal from something else.
pub fn open_edit(app: &mut App, target: Target) {
    app.confirm_ids += 1;
    let id = app.confirm_ids;
    say(
        app,
        None,
        &format!("{}: opening the editor…", target.label()),
    );
    app.edit_wait = Some(id);
    app.edit_request = Some(EditRequest { id, target });
}

pub fn stop_edit(app: &mut App) {
    (app.edit_wait, app.edit_request) = (None, None);
}

// Whether the object that was read is still wanted.
pub fn takes_draft(app: &mut App, id: u64) -> bool {
    // The guards may have closed since the key.
    let open = write_ops(app).is_some();
    let wanted = app.edit_wait.take_if(|wait| *wait == id).is_some();
    if wanted {
        app.status.take_if(|s| s.mark.is_none());
    }
    wanted && open
}

// `why` is a whole sentence.
pub fn edit_refused(app: &mut App, why: &str) {
    say(app, Mark::Error, why);
}

// `changed` is `None` when k8rs itself had to go.
pub fn edit_over(app: &mut App, name: &str, changed: Option<Result<bool, String>>) {
    let (mark, text) = match changed {
        None => return,
        Some(Ok(false)) => (Mark::None, NO_CHANGES.to_owned()),
        Some(Ok(true)) => (Mark::Warn, NOT_SENT_YET.to_owned()),
        Some(Err(why)) => (Mark::Error, format!("{why}, so nothing was changed.")),
    };
    say(app, mark, &format!("{name}: {text}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::guard::give_ops;
    use crate::app::{
        Tab, apply_kind, apply_owner, apply_pods, handle_key, refresh_owner, reset_for_context,
        saw_status,
    };
    use crate::k8s::{KindId, KindUpdate, TableRow};
    use crate::marks::Marks;
    use crate::ops::Workload;
    use crate::owner::Owner;
    use crate::theme::{Flavour, theme};
    use k8s_openapi::serde_json::{from_value, json};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn press(a: &mut App, key: char) {
        handle_key(a, KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
    }

    fn app(tab: Tab) -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        a.tab = tab;
        give_ops(&mut a);
        a
    }

    fn on(kind: KindId) -> App {
        let mut a = app(Tab::Resources);
        a.resources.kind = kind;
        let id = a.resources.id;
        let web = TableRow {
            namespace: Some("lab".into()),
            name: "web".into(),
            uid: Some("u-web".into()),
            ..TableRow::default()
        };
        apply_kind(&mut a, id, KindUpdate::Listed(vec![web]));
        a
    }

    fn on_pod(api: &str, kind: &str) -> App {
        let mut a = app(Tab::Pods);
        let pod = from_value(json!({ "metadata": { "name": "web-1-x", "namespace": "lab",
            "uid": "u", "ownerReferences": [{ "apiVersion": api, "kind": kind, "name": "web",
            "uid": "u-web", "controller": true }] } }));
        apply_pods(&mut a, KindUpdate::Listed(vec![pod.unwrap()]));
        a
    }

    fn web(kind: Workload) -> Target {
        Target {
            kind,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u-web".into(),
        }
    }

    fn status(a: &App) -> Option<(Option<Mark>, &str)> {
        a.status.as_ref().map(|s| (s.mark, s.text.as_str()))
    }

    fn asked(a: &mut App) -> Option<Target> {
        a.edit_request.take().map(|r| r.target)
    }

    #[test]
    fn m_asks_for_the_workload_of_the_row_and_for_nothing_of_other_kinds() {
        for (kind, workload) in [
            (KindId::Deployment, Workload::Deployment),
            (KindId::StatefulSet, Workload::StatefulSet),
            (KindId::DaemonSet, Workload::DaemonSet),
        ] {
            let mut a = on(kind);
            press(&mut a, 'm');
            assert_eq!(status(&a), Some((None, "lab/web: opening the editor…")));
            assert_eq!(asked(&mut a), Some(web(workload)));
        }
        for kind in [KindId::ConfigMap, KindId::Job, KindId::Service] {
            let mut a = on(kind);
            press(&mut a, 'm');
            assert!(asked(&mut a).is_none() && a.status.is_none(), "{kind:?}");
        }
    }

    #[test]
    fn m_on_a_pod_asks_for_its_owner_also_in_the_popup() {
        for detail in [false, true] {
            let mut a = on_pod("apps/v1", "StatefulSet");
            a.detail = detail;
            press(&mut a, 'm');
            assert_eq!(asked(&mut a), Some(web(Workload::StatefulSet)));
        }
        let mut a = on_pod("apps/v1", "ReplicaSet");
        press(&mut a, 'm');
        assert!(asked(&mut a).is_none());
        refresh_owner(&mut a);
        let id = a.owner_request.take().unwrap().id;
        apply_owner(&mut a, id, Ok(Owner::Workload(web(Workload::Deployment))));
        assert_eq!(asked(&mut a), Some(web(Workload::Deployment)));

        let mut a = on_pod("apps/v1", "ReplicaSet");
        press(&mut a, 'm');
        refresh_owner(&mut a);
        let id = a.owner_request.take().unwrap().id;
        let other = Owner::Other {
            kind: "ReplicaSet".into(),
            name: "web".into(),
        };
        apply_owner(&mut a, id, Ok(other));
        let says = "web-1-x belongs to the ReplicaSet web, which k8rs cannot edit";
        assert_eq!(status(&a), Some((Some(Mark::Error), says)));
        let mut a = on_pod("batch/v1", "Job");
        press(&mut a, 'm');
        assert!(asked(&mut a).is_none() && a.owner_wait.is_none());
    }

    #[test]
    fn m_does_nothing_with_writes_off_and_asks_for_the_name_of_a_protected_context() {
        let mut a = on(KindId::Deployment);
        a.read_only = true;
        press(&mut a, 'm');
        assert!(asked(&mut a).is_none() && a.status.is_none());
        let mut a = on(KindId::Deployment);
        a.name_clash = true;
        press(&mut a, 'm');
        assert!(asked(&mut a).is_none());
        let mut a = on(KindId::Deployment);
        a.marks = Marks::of(&["dev"]);
        press(&mut a, 'm');
        assert!(asked(&mut a).is_none() && a.name_prompt.is_some());
    }

    #[test]
    fn the_answer_opens_the_editor_once_and_only_when_no_key_came_since() {
        let mut a = on(KindId::Deployment);
        press(&mut a, 'm');
        let id = a.edit_request.take().unwrap().id;
        assert!(!takes_draft(&mut a, id + 1), "of another key");
        assert!(takes_draft(&mut a, id));
        assert!(a.status.is_none(), "it is not opening any more");
        assert!(!takes_draft(&mut a, id));

        press(&mut a, 'm');
        press(&mut a, 'j');
        assert!(asked(&mut a).is_none(), "not even read");
        press(&mut a, 'm');
        let id = a.edit_request.take().unwrap().id;
        press(&mut a, '?');
        assert!(!takes_draft(&mut a, id) && a.status.is_none());

        let mut a = on(KindId::Deployment);
        press(&mut a, 'm');
        let id = a.edit_request.take().unwrap().id;
        a.marks = Marks::of(&["dev"]);
        assert!(!takes_draft(&mut a, id), "writes went off meanwhile");

        let mut a = on(KindId::Deployment);
        press(&mut a, 'm');
        let id = a.edit_request.as_ref().unwrap().id;
        reset_for_context(&mut a, "other".into());
        assert!(asked(&mut a).is_none() && !takes_draft(&mut a, id));
        assert_eq!(a.confirm_ids, id, "an old answer must stay old");
    }

    #[test]
    fn how_the_edit_ended_is_said_until_the_next_key() {
        for (changed, mark, says) in [
            (
                Ok(false),
                Mark::None,
                "lab/web: no changes, nothing was sent.",
            ),
            (
                Ok(true),
                Mark::Warn,
                "lab/web: k8rs cannot send an edit yet, so nothing was changed.",
            ),
            (
                Err("the file is empty".to_owned()),
                Mark::Error,
                "lab/web: the file is empty, so nothing was changed.",
            ),
        ] {
            let mut a = on(KindId::Deployment);
            edit_over(&mut a, "lab/web", Some(changed));
            assert_eq!(status(&a), Some((Some(mark), says)));
            saw_status(&mut a, true);
            press(&mut a, 'j');
            assert!(a.status.is_none());
        }
        let mut a = on(KindId::Deployment);
        edit_over(&mut a, "lab/web", None);
        assert!(a.status.is_none(), "k8rs is on its way out");
    }
}
