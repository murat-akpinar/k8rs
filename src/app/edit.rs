use std::sync::Arc;

use k8s_openapi::serde_json::Value;
use ratatui::crossterm::event::KeyCode;

use super::App;
use super::confirm::{Confirm, Stage, open_confirm, open_refused, say};
use super::guard::write_ops;
use super::yaml::row_count;
use crate::changes::{Changes, Sign};
use crate::edit::{Draft, Ended};
use crate::k8s::Mark;
use crate::ops::{Edited, Op, Target, is_outdated};
use crate::ui::wrap;

const NO_CHANGES: &str = "no changes, nothing was sent.";
const NOT_SENT: &str = "The text cannot be sent, so nothing was changed.";
const LEFT: &str = "the context was left while you were editing, so nothing was changed.";
// The two borders, the sign with a space on either side, and the space after the text.
const CHROME_COLUMNS: u16 = 6;
// The rows of the screen that are not the view's text: see `draw` in `ui.rs`, and its two borders.
const CHROME_ROWS: u16 = 8;
// The context, the answer to the dry-run and the empty row under them.
const HEAD_ROWS: usize = 3;

// Set by a key; the event loop starts the read and clears it.
pub struct EditRequest {
    pub id: u64,
    pub target: Target,
}

// The object an edit started from. A text is of use only together with it.
#[derive(Clone, Debug, PartialEq)]
pub struct EditStart {
    pub target: Target,
    // As it was read, status and all.
    pub from: Edited,
}

// What a dialog has of the edit it is about.
pub struct EditView {
    pub start: EditStart,
    // Its directory goes with the dialog. Nothing while an editor has it.
    pub draft: Option<Draft>,
    pub changes: Option<Changes>,
    pub reveal: bool,
    // The first row of the changes on the screen.
    pub top: usize,
    // `m` was pressed: the event loop opens the editor again.
    pub again: bool,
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

// `ended` is `None` when k8rs itself had to go; `is_here` whether the context is still the one the
// object is of.
pub fn edit_over(app: &mut App, start: EditStart, is_here: bool, ended: Option<Ended>) {
    let Some(Ended { draft, object }) = ended else {
        return;
    };
    let name = start.target.label();
    let failed = |why: &str| format!("{name}: {why}, so nothing was changed.");
    match (object, draft) {
        // The text goes: it must not reach another cluster.
        _ if !is_here => say(app, Mark::Error, &format!("{name}: {LEFT}")),
        (Ok(None), _) => {
            app.confirm.take_if(|c| c.edit.is_some());
            say(app, Mark::None, &format!("{name}: {NO_CHANGES}"));
        }
        (Ok(Some(object)), draft) => {
            open_confirm(app, replace(&start, object), None);
            keep(app, start, draft);
        }
        (Err(why), None) => say(app, Mark::Error, &failed(&why)),
        (Err(why), draft) => {
            let nothing = replace(&start, Value::Null);
            open_refused(app, nothing, format!("{NOT_SENT}\n{why}"));
            keep(app, start, draft);
        }
    }
}

fn replace(start: &EditStart, object: Value) -> Op {
    let EditStart { target, from } = start.clone();
    Op::Replace {
        target,
        from,
        object: Edited(Arc::new(object)),
    }
}

fn keep(app: &mut App, start: EditStart, draft: Option<Draft>) {
    if let Some(c) = &mut app.confirm {
        c.edit = Some(Box::new(EditView {
            start,
            draft,
            changes: None,
            reveal: false,
            top: 0,
            again: false,
        }));
    }
}

// The text of the open dialog, when `m` asked for the editor.
pub fn take_again(app: &mut App) -> Option<(EditStart, Draft)> {
    let edit = app.confirm.as_mut()?.edit.as_mut()?;
    let again = std::mem::take(&mut edit.again) && !app.quit;
    let draft = edit.draft.take_if(|_| again)?;
    Some((edit.start.clone(), draft))
}

// The editor did not open after all.
pub fn give_back(app: &mut App, draft: Draft) {
    if let Some(edit) = app.confirm.as_mut().and_then(|c| c.edit.as_mut()) {
        edit.draft = Some(draft);
    }
}

impl Confirm {
    // What the edit changes, while it can still be sent or is on its way.
    pub fn shown_changes(&self) -> Option<(&EditView, &Changes)> {
        let shows = self.is_allowed() || self.stage == Stage::Sending;
        let edit = self.edit.as_deref().filter(|_| shows)?;
        Some((edit, edit.changes.as_ref()?))
    }

    // Whether `m` opens the text again: it was refused, and not because it is of an old version.
    pub fn keeps_text(&self) -> bool {
        let has_text = self.edit.as_ref().is_some_and(|e| e.draft.is_some());
        let refused = |message: &str| has_text && !is_outdated(&self.op, message);
        matches!(&self.stage, Stage::Answered(v) if !v.allowed && refused(&v.message))
    }
}

pub fn edit_width(app: &App) -> usize {
    usize::from(app.width.saturating_sub(CHROME_COLUMNS))
}

// The sentences above the changes. They stay when the changes scroll.
pub fn edit_told(app: &App, c: &Confirm) -> Vec<String> {
    let told = c.consequence.as_deref().unwrap_or_default();
    wrap(told, edit_width(app))
}

fn change_rows(app: &App, c: &Confirm) -> usize {
    let Some((edit, changes)) = c.shown_changes() else {
        return 0;
    };
    let rows = |line: &crate::changes::ShownLine| match line.sign {
        Sign::Gap => 1,
        _ => row_count(&line.line, edit_width(app)),
    };
    changes.lines(edit.reveal).iter().map(rows).sum()
}

// The last row that can stand at the top.
pub fn edit_max_top(app: &App, c: &Confirm) -> usize {
    let room = usize::from(app.height.saturating_sub(CHROME_ROWS));
    let room = room.saturating_sub(HEAD_ROWS + edit_told(app, c).len());
    change_rows(app, c).saturating_sub(room)
}

// Only once the answer was drawn, as for every reply to it. The keys of an edit's dialog that no other one has.
pub fn edit_key(app: &mut App, code: KeyCode) {
    let Some(c) = app.confirm.as_ref().filter(|c| c.seen) else {
        return;
    };
    let max = edit_max_top(app, c);
    let (keeps, shows) = (c.keeps_text(), c.shown_changes().is_some());
    let Some(edit) = app.confirm.as_mut().and_then(|c| c.edit.as_mut()) else {
        return;
    };
    // A larger window may have fewer rows to scroll.
    let top = edit.top.min(max);
    match code {
        KeyCode::Char('m') => edit.again |= keeps,
        _ if !shows => {}
        KeyCode::Char('j') | KeyCode::Down => edit.top = (top + 1).min(max),
        KeyCode::Char('k') | KeyCode::Up => edit.top = top.saturating_sub(1),
        KeyCode::Char('g') => edit.top = 0,
        KeyCode::Char('G') => edit.top = max,
        KeyCode::Char('v') if edit.changes.as_ref().is_some_and(Changes::hides) => {
            edit.reveal = !edit.reveal;
            edit.top = 0;
        }
        _ => {}
    }
}

// The open dialog as after a dry-run that passed.
#[cfg(test)]
pub fn open_changes(app: &mut App, told: &str, changes: Changes) {
    if let Some(c) = &mut app.confirm {
        c.consequence = Some(told.into());
        c.stage = Stage::Answered(crate::ops::Verdict {
            allowed: true,
            message: "Dry-run passed: Kubernetes would accept this.".into(),
        });
        if let Some(edit) = &mut c.edit {
            edit.changes = Some(changes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::confirm::{OpAnswer, Step, apply_op, saw_confirm};
    use crate::app::guard::give_ops;
    use crate::app::{
        Tab, apply_kind, apply_owner, apply_pods, handle_key, refresh_owner, reset_for_context,
        saw_status,
    };
    use crate::k8s::{KindId, KindUpdate, TableRow};
    use crate::marks::Marks;
    use crate::ops::Workload;
    use crate::ops::{Checked, Outcome, Verdict};
    use crate::owner::Owner;
    use crate::theme::{Flavour, theme};
    use k8s_openapi::serde_json::{from_value, json};
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers};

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

    const FROM: &str = r#"{"kind":"Deployment","apiVersion":"apps/v1","metadata":{"name":"web"}}"#;

    fn draft() -> (Draft, std::path::PathBuf) {
        let object: Value = k8s_openapi::serde_json::from_str(FROM).unwrap();
        let draft = crate::edit::edit_file(&object).unwrap();
        let dir = draft.path().parent().unwrap().to_owned();
        (draft, dir)
    }

    fn start() -> EditStart {
        EditStart {
            target: web(Workload::Deployment),
            from: Edited(Arc::new(json!({ "spec": { "replicas": 2 } }))),
        }
    }

    fn ended(object: Result<Option<Value>, &str>, draft: Option<Draft>) -> Option<Ended> {
        let object = object.map_err(str::to_owned);
        Some(Ended { draft, object })
    }

    #[test]
    fn how_the_edit_ended_is_said_until_the_next_key() {
        for (is_here, object, mark, says) in [
            (
                true,
                Ok(None),
                Mark::None,
                "lab/web: no changes, nothing was sent.",
            ),
            (
                true,
                Err("the file is empty"),
                Mark::Error,
                "lab/web: the file is empty, so nothing was changed.",
            ),
            (
                false,
                Ok(Some(json!({}))),
                Mark::Error,
                "lab/web: the context was left while you were editing, so nothing was changed.",
            ),
        ] {
            let mut a = on(KindId::Deployment);
            edit_over(&mut a, start(), is_here, ended(object, None));
            assert_eq!(status(&a), Some((Some(mark), says)));
            assert!(a.confirm.is_none() && a.op_requests.is_empty());
            saw_status(&mut a, true);
            press(&mut a, 'j');
            assert!(a.status.is_none());
        }
        let mut a = on(KindId::Deployment);
        edit_over(&mut a, start(), true, None);
        assert!(a.status.is_none(), "k8rs is on its way out");
    }

    // The dialog after an edit from 2 to 3 pods.
    fn changed() -> (App, std::path::PathBuf) {
        let mut a = on(KindId::Deployment);
        (a.width, a.height) = (80, 24);
        let (draft, dir) = draft();
        let object = json!({ "spec": { "replicas": 3 } });
        edit_over(&mut a, start(), true, ended(Ok(Some(object)), Some(draft)));
        (a, dir)
    }

    fn many(from: usize) -> Value {
        let env = |i| json!({ "name": format!("V{i}"), "value": format!("made-up-{i}") });
        let env: Vec<Value> = (from..from + 40).map(env).collect();
        json!({ "spec": { "selector": {}, "template": { "spec": { "containers": [
            { "name": "c", "env": env }
        ] } } } })
    }

    fn answer(a: &mut App, allowed: bool, message: &str) {
        let c = a.confirm.as_ref().unwrap();
        let changes = Changes::of(Workload::Deployment, &many(0), &many(100)).unwrap();
        let checked = Checked {
            approval: None,
            run: None,
            changes: changes.filter(|_| allowed),
            plan: None,
            undo: None,
            owner: None,
            replica_sets: Ok(std::collections::HashMap::new()),
            consequence: allowed.then(|| "2 → 3: one more pod is started.".into()),
            needs_name: false,
            verdict: Verdict {
                allowed,
                message: message.into(),
            },
        };
        apply_op(a, c.id, OpAnswer::Checked(Ok(checked)));
        saw_confirm(a, true);
    }

    fn code(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn view(a: &App) -> &EditView {
        a.confirm.as_ref().unwrap().edit.as_ref().unwrap()
    }

    #[test]
    fn a_changed_object_is_tried_and_sent_only_by_enter() {
        let (mut a, dir) = changed();
        let asked = a.op_requests.pop().unwrap();
        assert_eq!(asked.step, Step::Check);
        let Op::Replace {
            target,
            from,
            object,
        } = &asked.op
        else {
            panic!("{:?}", asked.op);
        };
        assert_eq!((target, from), (&start().target, &start().from));
        assert_eq!(object.0["spec"]["replicas"], 3);
        code(&mut a, KeyCode::Enter);
        assert!(a.op_requests.is_empty(), "not tried yet");
        answer(&mut a, true, "m");
        assert!(a.confirm.as_ref().unwrap().shown_changes().is_some());
        code(&mut a, KeyCode::Enter);
        assert_eq!(a.op_requests.pop().unwrap().step, Step::Send);
        assert!(dir.exists(), "it may still be refused");
        let id = a.confirm.as_ref().unwrap().id;
        apply_op(&mut a, id, OpAnswer::Sent(Ok(Outcome::done())));
        assert!(a.confirm.is_none() && !dir.exists());
        assert_eq!(status(&a), Some((Some(Mark::Ok), "lab/web: edit accepted")));
    }

    #[test]
    fn esc_throws_the_text_away_and_leaves_a_line() {
        let (mut a, dir) = changed();
        a.op_requests.clear();
        answer(&mut a, true, "m");
        code(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_none() && !dir.exists());
        assert_eq!(a.op_requests.pop().unwrap().step, Step::Cancel);
    }

    #[test]
    fn m_opens_a_refused_text_again_and_never_one_of_an_old_version() {
        let (mut a, dir) = changed();
        press(&mut a, 'm');
        assert!(take_again(&mut a).is_none(), "not answered yet");
        answer(&mut a, false, "Dry-run rejected, so nothing was changed.");
        assert!(a.confirm.as_ref().unwrap().keeps_text());
        press(&mut a, 'm');
        let (from, draft) = take_again(&mut a).unwrap();
        assert_eq!(from, start());
        assert!(take_again(&mut a).is_none());
        give_back(&mut a, draft);
        assert!(a.confirm.as_ref().unwrap().keeps_text());
        // The same text, opened again and saved; the dialog is a new one.
        press(&mut a, 'm');
        let (_, draft) = take_again(&mut a).unwrap();
        let (old, object) = (a.confirm.as_ref().unwrap().id, Ok(Some(json!({}))));
        edit_over(&mut a, start(), true, ended(object, Some(draft)));
        assert!(dir.exists() && a.confirm.as_ref().unwrap().id > old);
        let outdated =
            "Someone else changed lab/web while you were editing, so nothing was changed.";
        answer(&mut a, false, outdated);
        assert!(!a.confirm.as_ref().unwrap().keeps_text());
        press(&mut a, 'm');
        assert!(take_again(&mut a).is_none());
        code(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_none() && !dir.exists());
    }

    #[test]
    fn an_editor_opened_again_that_changes_nothing_closes_the_dialog() {
        let (mut a, _dir) = changed();
        answer(&mut a, false, "m");
        press(&mut a, 'm');
        drop(take_again(&mut a));
        edit_over(&mut a, start(), true, ended(Ok(None), None));
        assert!(a.confirm.is_none() && a.status.is_some());
    }

    #[test]
    fn a_text_that_cannot_be_used_is_kept_and_nothing_is_sent() {
        let mut a = on(KindId::Deployment);
        let (draft, dir) = draft();
        let why = Err("line 7 of the file is not valid YAML");
        edit_over(&mut a, start(), true, ended(why, Some(draft)));
        let c = a.confirm.as_ref().unwrap();
        let says = "The text cannot be sent, so nothing was changed.\n\
                    line 7 of the file is not valid YAML";
        assert!(matches!(&c.stage, Stage::Answered(v) if !v.allowed && v.message == says));
        assert!(c.keeps_text() && a.op_requests.is_empty());
        saw_confirm(&mut a, true);
        code(&mut a, KeyCode::Enter);
        code(&mut a, KeyCode::Esc);
        assert!(a.op_requests.is_empty() && a.confirm.is_none() && !dir.exists());
    }

    #[test]
    fn the_changes_scroll_and_v_shows_the_values_and_hides_them_again() {
        let (mut a, _dir) = changed();
        answer(&mut a, true, "m");
        let max = edit_max_top(&a, a.confirm.as_ref().unwrap());
        assert!(max > 5, "{max}");
        for (key, top) in [
            ('j', 1),
            ('j', 2),
            ('k', 1),
            ('G', max),
            ('j', max),
            ('g', 0),
        ] {
            press(&mut a, key);
            assert_eq!(view(&a).top, top, "{key}");
        }
        code(&mut a, KeyCode::Down);
        assert_eq!(view(&a).top, 1);
        code(&mut a, KeyCode::Up);
        press(&mut a, 'v');
        assert!(view(&a).reveal);
        press(&mut a, 'v');
        assert!(!view(&a).reveal);
        press(&mut a, 'q');
        assert!(a.quit);
    }
}
