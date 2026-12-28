use ratatui::crossterm::event::KeyCode;

use super::App;
use super::confirm::open_confirm;
use crate::k8s::Fallback;
use crate::ops::{Op, Target};
use crate::scale::{hpa_warning, wanted_pods};

const TYPED_MAX: usize = 20;
const HPAS_UNREAD: &str =
    "k8rs cannot read the HPAs here. If one sets this number, it may change it back.";
const HPAS_LOADING: &str =
    "k8rs is still reading the HPAs. If one sets this number, it may change it back.";

// --- START FEATURE: scale-input ---
// The number is typed by hand and refused whole when it is not one. It only opens the dialog of
// confirm-write; nothing is sent from here.
pub struct ScaleInput {
    pub id: u64,
    pub target: Target,
    // The pod it was opened on, when the target is that pod's owner.
    pub pod: Option<String>,
    // The number that is set, once it was read, or why it could not be.
    pub now: Option<Result<i32, String>>,
    pub typed: String,
    // Nothing was typed yet: the first character replaces the number.
    pub fresh: bool,
}

// Set by a key; the event loop starts the read and clears it.
pub struct ScaleRequest {
    pub id: u64,
    pub target: Target,
}

impl ScaleInput {
    fn current(&self) -> Option<i32> {
        self.now.as_ref()?.as_ref().ok().copied()
    }

    // Without it there is no input, only the reason.
    pub fn is_readable(&self) -> bool {
        !matches!(self.now, Some(Err(_)))
    }

    pub fn wanted(&self) -> Option<i32> {
        wanted_pods(&self.typed)
    }

    pub fn is_refused(&self) -> bool {
        !self.typed.is_empty() && self.wanted().is_none()
    }

    // What `Enter` asks for; nothing when the number is the one that is set.
    pub fn op(&self) -> Option<Op> {
        let (from, to) = (self.current()?, self.wanted()?);
        let target = self.target.clone();
        (from != to).then_some(Op::Scale {
            target,
            from,
            to,
            disks_go: false,
        })
    }
}

pub fn open_scale(app: &mut App, target: Target, pod: Option<String>) {
    app.confirm_ids += 1;
    let id = app.confirm_ids;
    app.scale_request = Some(ScaleRequest {
        id,
        target: target.clone(),
    });
    app.scale = Some(ScaleInput {
        id,
        target,
        pod,
        now: None,
        typed: String::new(),
        fresh: true,
    });
}

pub fn apply_current_pods(app: &mut App, id: u64, now: Result<i32, String>) {
    let Some(input) = app.scale.as_mut().filter(|i| i.id == id) else {
        return;
    };
    match &now {
        Ok(pods) if input.fresh => input.typed = pods.to_string(),
        Ok(_) => {}
        Err(_) => input.typed.clear(),
    }
    input.now = Some(now);
}

pub fn scale_key(app: &mut App, code: KeyCode) {
    let Some(input) = app.scale.as_mut() else {
        return;
    };
    match code {
        KeyCode::Esc => app.scale = None,
        KeyCode::Char('q') if !input.is_readable() => app.quit = true,
        KeyCode::Char('?') if !input.is_readable() => app.help = true,
        _ if !input.is_readable() => {}
        KeyCode::Backspace => {
            input.fresh = false;
            input.typed.pop();
        }
        KeyCode::Char(c) if !c.is_control() => {
            if std::mem::take(&mut input.fresh) {
                input.typed.clear();
            }
            // Longer than any number that is taken, so a cut text is refused too.
            if input.typed.chars().count() < TYPED_MAX {
                input.typed.push(c);
            }
        }
        KeyCode::Enter => {
            if let Some(op) = input.op() {
                let pod = input.pod.clone();
                open_confirm(app, op, pod);
            }
        }
        _ => {}
    }
}

pub fn scale_warning(app: &App, input: &ScaleInput) -> Option<String> {
    let known = hpa_warning(&app.hpa_objs, &input.target, input.wanted());
    let elsewhere = |f: &Fallback| f.namespace != input.target.namespace;
    let unread = app.hpas_error.is_some() || app.fallback.as_ref().is_some_and(elsewhere);
    let unknown = match () {
        () if unread => Some(HPAS_UNREAD),
        () if !app.hpas_listed => Some(HPAS_LOADING),
        () => None,
    };
    known.or_else(|| unknown.map(str::to_owned))
}
// --- END FEATURE: scale-input ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::guard::give_ops;
    use crate::app::{
        OpAnswer, Stage, Step, Tab, apply_hpas, apply_kind, apply_op, apply_owner, apply_pods,
        handle_key, handle_paste, offers_scale, refresh_owner, reset_for_context, saw_confirm,
    };
    use crate::k8s::{Failure, Fallback, KindId, KindUpdate, Mark, TableRow};
    use crate::marks::Marks;
    use crate::ops::{Checked, Outcome, Verdict, Workload};
    use crate::owner::Owner;
    use crate::theme::{Flavour, theme};
    use k8s_openapi::serde_json::{from_value, json};
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers};

    fn press(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn type_in(a: &mut App, text: &str) {
        text.chars().for_each(|c| press(a, KeyCode::Char(c)));
    }

    fn app(tab: Tab) -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        a.tab = tab;
        give_ops(&mut a);
        a
    }

    // Resources, on the object lab/web of `kind`.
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

    fn web() -> Target {
        Target {
            kind: Workload::Deployment,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u-web".into(),
        }
    }

    // The number input of lab/web, which has `now` pods.
    fn asked(now: i32) -> App {
        let mut a = on(KindId::Deployment);
        press(&mut a, KeyCode::Char('s'));
        let request = a.scale_request.take().expect("s asks for the number");
        assert_eq!(request.target, web());
        apply_hpas(&mut a, KindUpdate::Listed(vec![]));
        apply_current_pods(&mut a, request.id, Ok(now));
        a
    }

    fn input(a: &App) -> &ScaleInput {
        a.scale.as_ref().expect("the input is open")
    }

    fn typed(a: &App) -> &str {
        &input(a).typed
    }

    fn steps(a: &mut App) -> Vec<(Step, Op)> {
        let requests = std::mem::take(&mut a.op_requests);
        requests.into_iter().map(|r| (r.step, r.op)).collect()
    }

    fn to(from: i32, to: i32) -> Op {
        let target = web();
        Op::Scale {
            target,
            from,
            to,
            disks_go: false,
        }
    }

    fn answer(a: &mut App, allowed: bool) {
        answer_with(a, allowed, false);
        saw_confirm(a, true);
    }

    // Not drawn yet.
    fn answer_with(a: &mut App, allowed: bool, needs_name: bool) {
        let id = a.confirm.as_ref().unwrap().id;
        let checked = Checked {
            approval: None,
            changes: None,
            plan: None,
            undo: None,
            owner: None,
            replica_sets: Ok(std::collections::HashMap::new()),
            consequence: allowed.then(|| "c".into()),
            needs_name,
            verdict: Verdict {
                allowed,
                message: "m".into(),
            },
        };
        apply_op(a, id, OpAnswer::Checked(Ok(checked)));
    }

    // The confirmation of 3 → 1 on lab/web, which deletes disks; not drawn yet.
    fn asked_for_the_name() -> App {
        let mut a = asked(3);
        type_in(&mut a, "1");
        press(&mut a, KeyCode::Enter);
        steps(&mut a);
        answer_with(&mut a, true, true);
        a
    }

    fn name(a: &App) -> &str {
        &a.confirm.as_ref().expect("the dialog is open").typed
    }

    #[test]
    fn disks_go_only_after_the_exact_name_was_typed() {
        let mut a = asked_for_the_name();
        type_in(&mut a, "web?q");
        assert_eq!(name(&a), "", "typed before the dialog was drawn");
        assert!(!a.help && !a.quit, "a letter of a name typed early");
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Enter);
        crate::app::handle_paste(&mut a, "web");
        assert_eq!(name(&a), "", "a paste types nothing");
        type_in(&mut a, "wex");
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), []);
        press(&mut a, KeyCode::Backspace);
        type_in(&mut a, "b?q");
        assert!(!a.help && !a.quit);
        assert_eq!(name(&a), "web?q", "? and q are text");
        press(&mut a, KeyCode::Backspace);
        press(&mut a, KeyCode::Backspace);
        press(&mut a, KeyCode::Enter);
        let told = Op::Scale {
            target: web(),
            from: 3,
            to: 1,
            disks_go: true,
        };
        assert_eq!(steps(&mut a), [(Step::Send, told)]);
    }

    #[test]
    fn the_typed_name_is_gone_after_esc_and_the_next_scale_may_not_need_one() {
        let mut a = asked_for_the_name();
        saw_confirm(&mut a, true);
        type_in(&mut a, "web");
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_none() && typed(&a) == "1");
        press(&mut a, KeyCode::Enter);
        answer_with(&mut a, true, true);
        saw_confirm(&mut a, true);
        assert_eq!(name(&a), "");
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Backspace);
        type_in(&mut a, "4");
        press(&mut a, KeyCode::Enter);
        steps(&mut a);
        answer(&mut a, true);
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [(Step::Send, to(3, 4))]);
    }

    #[test]
    fn the_input_opens_with_the_current_number_and_the_first_digit_replaces_it() {
        let mut a = asked(2);
        assert_eq!(typed(&a), "2");
        press(&mut a, KeyCode::Enter);
        assert!(a.confirm.is_none(), "2 is what it has");
        type_in(&mut a, "10");
        assert_eq!(typed(&a), "10");
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [(Step::Check, to(2, 10))]);

        let mut a = asked(12);
        press(&mut a, KeyCode::Backspace);
        assert_eq!(typed(&a), "1", "Backspace edits it");
        type_in(&mut a, "3");
        assert_eq!(typed(&a), "13");
    }

    #[test]
    fn what_is_not_a_number_of_the_range_stays_as_typed_and_enter_does_nothing() {
        for text in ["250", "1k", "-1", "q", "?", "s 42", "3 ", &"0".repeat(40)] {
            let mut a = asked(2);
            type_in(&mut a, text);
            assert!(text.starts_with(typed(&a)) && !typed(&a).is_empty());
            assert!(input(&a).is_refused(), "{text}");
            press(&mut a, KeyCode::Enter);
            assert!(a.confirm.is_none() && steps(&mut a).is_empty(), "{text}");
            assert!(!a.quit && !a.help && a.tab == Tab::Resources);
        }
        let mut a = asked(2);
        press(&mut a, KeyCode::Backspace);
        press(&mut a, KeyCode::Enter);
        assert!(a.confirm.is_none() && !input(&a).is_refused(), "empty");
    }

    #[test]
    fn a_current_number_above_the_limit_is_shown_but_only_one_in_the_range_is_sent() {
        let mut a = asked(250);
        assert_eq!(typed(&a), "250");
        assert!(input(&a).is_refused());
        press(&mut a, KeyCode::Enter);
        assert!(a.confirm.is_none());
        type_in(&mut a, "100");
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [(Step::Check, to(250, 100))]);
    }

    #[test]
    fn a_paste_into_the_number_does_nothing() {
        let mut a = asked(2);
        handle_paste(&mut a, "1000\n");
        assert!(typed(&a) == "2" && input(&a).fresh && a.confirm.is_none());
        assert!(a.resources.row_filter.is_empty());
    }

    #[test]
    fn digits_typed_before_the_number_was_read_are_kept_but_enter_waits_for_it() {
        let mut a = on(KindId::Deployment);
        press(&mut a, KeyCode::Char('s'));
        let id = a.scale_request.take().unwrap().id;
        type_in(&mut a, "10");
        press(&mut a, KeyCode::Enter);
        assert!(a.confirm.is_none());
        apply_current_pods(&mut a, id, Ok(2));
        assert_eq!(typed(&a), "10");
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [(Step::Check, to(2, 10))]);
    }

    #[test]
    fn a_number_that_could_not_be_read_says_why_and_only_closes() {
        let mut a = on(KindId::Deployment);
        press(&mut a, KeyCode::Char('s'));
        let id = a.scale_request.take().unwrap().id;
        apply_current_pods(&mut a, id, Err("no".into()));
        type_in(&mut a, "3");
        press(&mut a, KeyCode::Enter);
        assert!(a.confirm.is_none() && typed(&a).is_empty());
        press(&mut a, KeyCode::Char('?'));
        assert!(a.help, "without an input ? is a key");
        press(&mut a, KeyCode::Esc);
        assert!(!a.help && a.scale.is_some());
        press(&mut a, KeyCode::Esc);
        assert!(a.scale.is_none());
    }

    #[test]
    fn an_answer_for_an_input_that_was_left_is_dropped() {
        let mut a = on(KindId::Deployment);
        press(&mut a, KeyCode::Char('s'));
        let old = a.scale_request.take().unwrap().id;
        press(&mut a, KeyCode::Esc);
        assert!(
            a.scale.is_none() && steps(&mut a).is_empty(),
            "nothing to cancel"
        );
        apply_current_pods(&mut a, old, Ok(9));
        assert!(a.scale.is_none());
        press(&mut a, KeyCode::Char('s'));
        apply_current_pods(&mut a, old, Ok(9));
        assert!(input(&a).now.is_none());
    }

    #[test]
    fn esc_in_the_confirmation_comes_back_to_the_number() {
        let mut a = asked(2);
        type_in(&mut a, "3");
        press(&mut a, KeyCode::Enter);
        answer(&mut a, true);
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_none());
        assert_eq!(typed(&a), "3");
        let done = steps(&mut a);
        assert_eq!(done, [(Step::Check, to(2, 3)), (Step::Cancel, to(2, 3))]);
        type_in(&mut a, "0");
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [(Step::Check, to(2, 30))]);
    }

    #[test]
    fn a_refusal_closes_the_number_too_and_so_does_a_scale_that_was_done() {
        let mut a = asked(2);
        type_in(&mut a, "3");
        press(&mut a, KeyCode::Enter);
        answer(&mut a, false);
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_none() && a.scale.is_none());

        let mut a = asked(2);
        type_in(&mut a, "3");
        press(&mut a, KeyCode::Enter);
        answer(&mut a, true);
        press(&mut a, KeyCode::Enter);
        let c = a.confirm.as_ref().unwrap();
        assert_eq!(c.stage, Stage::Sending);
        let (id, message) = (c.id, "Done.".into());
        apply_op(
            &mut a,
            id,
            OpAnswer::Sent(Ok(Outcome {
                ok: true,
                template: None,
                message,
            })),
        );
        assert!(a.confirm.is_none() && a.scale.is_none());
        let status = a.status.as_ref().unwrap();
        assert_eq!(status.mark, Some(Mark::Ok));
        assert_eq!(status.text, "lab/web: scaling to 3 accepted");
    }

    #[test]
    fn s_is_offered_only_where_there_is_a_number_to_set() {
        for (kind, opens) in [
            (KindId::Deployment, true),
            (KindId::StatefulSet, true),
            (KindId::DaemonSet, false),
            (KindId::Job, false),
        ] {
            let mut a = on(kind);
            assert_eq!(offers_scale(&a), opens, "{kind:?}");
            press(&mut a, KeyCode::Char('s'));
            assert_eq!(a.scale.is_some(), opens, "{kind:?}");
        }
        let mut a = on(KindId::Deployment);
        a.read_only = true;
        press(&mut a, KeyCode::Char('s'));
        assert!(a.scale.is_none() && !offers_scale(&a) && a.status.is_none());
        let mut a = on(KindId::Deployment);
        a.marks = Marks::of(&["dev"]);
        press(&mut a, KeyCode::Char('s'));
        assert!(a.scale.is_none() && a.name_prompt.is_some());
    }

    fn on_pod(kind: &str, owner: &str) -> App {
        let mut a = app(Tab::Pods);
        let pod = json!({"metadata": {"name": "p", "namespace": "lab", "ownerReferences": [
            {"apiVersion": "apps/v1", "kind": kind, "name": owner, "uid": "u-web",
             "controller": true}]}});
        apply_pods(&mut a, KindUpdate::Listed(vec![from_value(pod).unwrap()]));
        a
    }

    #[test]
    fn s_on_a_pod_scales_its_owner_from_the_list_and_from_the_popup() {
        for popup in [false, true] {
            let mut a = on_pod("StatefulSet", "db");
            if popup {
                press(&mut a, KeyCode::Enter);
            }
            press(&mut a, KeyCode::Char('s'));
            let i = input(&a);
            assert_eq!(
                (i.target.kind, i.target.name.as_str()),
                (Workload::StatefulSet, "db")
            );
            assert_eq!(i.pod.as_deref(), Some("p"));
            press(&mut a, KeyCode::Esc);
            assert_eq!(a.detail, popup);

            let mut a = on_pod("DaemonSet", "ds");
            if popup {
                press(&mut a, KeyCode::Enter);
            }
            press(&mut a, KeyCode::Char('s'));
            assert!(a.scale.is_none() && !offers_scale(&a));
        }
    }

    #[test]
    fn s_on_a_pod_of_a_deployment_waits_for_its_replicaset() {
        let read = |owner: Owner| {
            let mut a = on_pod("ReplicaSet", "web-1");
            assert!(offers_scale(&a));
            press(&mut a, KeyCode::Char('s'));
            assert!(a.scale.is_none() && a.status.is_some());
            refresh_owner(&mut a);
            let id = a.owner_request.take().unwrap().id;
            apply_owner(&mut a, id, Ok(owner));
            a
        };
        let a = read(Owner::Workload(web()));
        assert_eq!(input(&a).target, web());
        assert!(a.confirm.is_none() && a.scale_request.is_some());
        let a = read(Owner::Other {
            kind: "ReplicaSet".into(),
            name: "web-1".into(),
        });
        let says = "p belongs to the ReplicaSet web-1, which k8rs cannot scale";
        assert_eq!(a.status.unwrap().text, says);
    }

    #[test]
    fn leaving_the_context_drops_the_input() {
        let mut a = asked(2);
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Char('s'));
        let ids = a.confirm_ids;
        reset_for_context(&mut a, "other".into());
        assert!(a.scale.is_none() && a.scale_request.is_none());
        assert_eq!(a.confirm_ids, ids, "an old answer must stay old");
    }

    #[test]
    fn the_warning_follows_the_hpa_store_and_says_when_it_cannot_know() {
        let mut a = asked(2);
        assert_eq!(scale_warning(&a, input(&a)), None);
        let hpa = json!({"metadata": {"name": "web", "namespace": "lab"},
            "spec": {"scaleTargetRef": {"apiVersion": "apps/v1", "kind": "Deployment",
                "name": "web"}, "minReplicas": 1, "maxReplicas": 10}});
        apply_hpas(&mut a, KindUpdate::Applied(from_value(hpa).unwrap()));
        let says = "The HPA lab/web also sets this number (1 to 10) and may change it back.";
        assert_eq!(scale_warning(&a, input(&a)).as_deref(), Some(says));

        let unknown = "k8rs cannot read the HPAs here. If one sets this number, it may change \
                       it back.";
        let mut a = on(KindId::Deployment);
        press(&mut a, KeyCode::Char('s'));
        let loading = "k8rs is still reading the HPAs. If one sets this number, it may change it \
                       back.";
        assert_eq!(scale_warning(&a, input(&a)).as_deref(), Some(loading));
        apply_hpas(&mut a, KindUpdate::Listed(vec![]));
        assert_eq!(scale_warning(&a, input(&a)), None);
        let mut a = asked(2);
        let failure = Failure::from_error(&anyhow::anyhow!("x"));
        apply_hpas(&mut a, KindUpdate::Failed(failure));
        assert_eq!(scale_warning(&a, input(&a)).as_deref(), Some(unknown));
        let mut a = asked(2);
        for (namespace, says) in [("lab", None), ("demo", Some(unknown))] {
            a.fallback = Some(Fallback {
                namespace: namespace.into(),
                reason: "403".into(),
            });
            assert_eq!(scale_warning(&a, input(&a)).as_deref(), says);
        }
    }
}
