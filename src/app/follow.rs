use std::collections::HashMap;

use k8s_openapi::api::core::v1::Pod;

use super::confirm::{Confirm, Status};
use super::{App, findings_of, pods_known};
use crate::follow::{
    Before, Goal, Progress, Rollout, before, belongs_to, count, goal_of, has_ended, is_leaving,
    is_new, is_ready, may_be_adopted, progress,
};
use crate::k8s::{ApiFailure, Failure, KindUpdate, Mark, bounded};
use crate::ops::{Op, Target};
use crate::owner::ReplicaSets;
use crate::rules::Severity;

// --- START FEATURE: follow-write ---
// The restart, undo or scale whose progress stands in the status line. It carries the id of its dialog,
// so an answer about an older one is dropped; `App.status` is drawn over it and never replaced by it.
pub struct Follow {
    pub id: u64,
    pub target: Target,
    goal: Goal,
    // `None` when the pod list could not tell.
    before: Option<Before>,
    replica_sets: ReplicaSets,
    // Of this restart or undo; from the first look at the workload when the answer did not say.
    template: Option<u64>,
    // What the status line says of the write until there is progress.
    accepted: String,
    now: Option<Rollout>,
    line: Option<Status>,
    // Nothing more is watched; the line goes with the next key after it was drawn.
    pub over: bool,
}

fn pods_of<'a>(app: &'a App, target: &Target, replica_sets: &ReplicaSets) -> Vec<&'a Pod> {
    let none = HashMap::new();
    let replica_sets = replica_sets.as_ref().unwrap_or(&none);
    let all = app.pod_objs.iter();
    all.filter(|p| belongs_to(p, target, replica_sets))
        .collect()
}

pub(super) fn pods_current(app: &App) -> bool {
    let failure = app.pods_error.as_ref();
    failure.is_none_or(Failure::is_unreadable)
}

// When the write is sent, so no pod that it starts is among them.
pub fn pods_before(app: &App, c: &Confirm) -> Option<Before> {
    if let Op::RolloutUndo { to, .. } = &c.op {
        return Some([to.as_ref()?.replica_set.clone()].into());
    }
    let (target, goal) = (c.op.workload()?, goal_of(&c.op)?);
    let known = pods_current(app) && pods_known(app, &target.namespace);
    known.then(|| before(goal, &pods_of(app, target, &c.replica_sets)))
}

pub fn follow(app: &mut App, c: Confirm, accepted: String, template: Option<u64>) {
    let followed = c.op.workload().cloned().zip(goal_of(&c.op));
    app.follow = followed.map(|(target, goal)| Follow {
        id: c.id,
        target,
        goal,
        before: c.before,
        replica_sets: c.replica_sets,
        template,
        accepted,
        now: None,
        line: None,
        over: false,
    });
}

// The line above `$`: what has to be read first, else the progress.
pub fn shown_status(app: &App) -> Option<&Status> {
    let progress = || app.follow.as_ref()?.line.as_ref();
    app.status.as_ref().or_else(progress)
}

// By a key: only a line that is over goes, and only once it was on the screen itself.
pub fn clear_followed(app: &mut App) {
    let read = |f: &mut Follow| f.over && f.line.as_ref().is_some_and(|l| l.seen);
    app.follow.take_if(read);
}

pub fn saw_followed(app: &mut App) {
    if let Some(line) = app.follow.as_mut().and_then(|f| f.line.as_mut()) {
        line.seen = true;
    }
}

pub fn apply_followed(app: &mut App, id: u64, update: KindUpdate<Rollout>) {
    let Some(f) = app.follow.as_mut().filter(|f| f.id == id && !f.over) else {
        return;
    };
    let now = match update {
        KindUpdate::Listed(all) => all.into_iter().next(),
        KindUpdate::Applied(now) => Some(now),
        KindUpdate::Deleted(_) => None,
        KindUpdate::Failed(failure) => return not_followed(app, &failure),
    };
    let now = now.filter(|now| now.uid.as_ref() == Some(&f.target.uid));
    let label = f.target.label();
    // Then the pods that come are not the ones this write asked for.
    let changed = |asked| now.as_ref().is_some_and(|now| now.template != asked);
    let undone = f.goal.replaces() && f.template.is_some_and(changed);
    f.template = f.template.or(now.as_ref().map(|now| now.template));
    f.now = now;
    if undone {
        return overtaken(app);
    }
    if f.now.is_none() {
        let text = format!("{label} was deleted, so there is nothing left to follow");
        end(app, Mark::Error, &text);
    }
}

fn not_followed(app: &mut App, failure: &Failure) {
    let Some(f) = &app.follow else {
        return;
    };
    // A new login starts its watch again.
    if failure.kind.retries_on_its_own() || failure.waits_for_login() {
        return;
    }
    let why = match failure.kind {
        ApiFailure::Denied => {
            let resource = f.target.kind.resource().plural;
            format!("you may not list or watch {resource} (403)")
        }
        _ => failure.text.clone(),
    };
    cannot_show(app, &why);
}

// The number or the template is another one than this write asked for.
fn overtaken(app: &mut App) {
    if let Some(f) = &app.follow {
        let what = match f.goal {
            Goal::Restart => "this restart was undone, replaced or paused",
            Goal::Undo => "this rollback was undone, replaced or paused",
            Goal::Scale { .. } => "this scale was undone or replaced",
        };
        let text = format!(
            "{}: {what}, so it is not followed any more",
            f.target.label()
        );
        end(app, Mark::Warn, &text);
    }
}

// Without a word only while the line still says `accepted`.
fn nothing_to_follow(app: &mut App) {
    match app.follow.as_ref().is_some_and(|f| f.line.is_some()) {
        true => overtaken(app),
        false => app.follow = None,
    }
}

fn cannot_show(app: &mut App, why: &str) {
    if let Some(f) = &app.follow {
        let text = format!("{}. Its progress cannot be shown: {why}", f.accepted);
        end(app, Mark::Warn, &text);
    }
}

fn end(app: &mut App, mark: Mark, text: &str) {
    tell(app, Some(mark), text);
    if let Some(f) = &mut app.follow {
        f.over = true;
    }
}

fn tell(app: &mut App, mark: Option<Mark>, text: &str) {
    let Some(f) = &mut app.follow else {
        return;
    };
    let text = bounded(text);
    let accepted = |s: &mut Status| s.mark == Some(Mark::Ok) && s.text == bounded(&f.accepted);
    app.status.take_if(accepted);
    if f.line
        .as_ref()
        .is_none_or(|l| (l.mark, &l.text) != (mark, &text))
    {
        let seen = false;
        f.line = Some(Status { mark, text, seen });
    }
}

// Once per batch of updates, after the findings.
pub fn refresh_follow(app: &mut App) {
    let Some(f) = app.follow.as_ref().filter(|f| !f.over) else {
        return;
    };
    let Some(now) = &f.now else {
        return;
    };
    let (label, namespace) = (f.target.label(), &f.target.namespace);
    if f.goal.replaces() && now.replaced <= 0 {
        return nothing_to_follow(app);
    }
    if !pods_known(app, namespace) {
        let why = format!("the pods of {} cannot be read", bounded(namespace));
        return cannot_show(app, &why);
    }
    let pods = pods_of(app, &f.target, &f.replica_sets);
    let Some(before) = &f.before else {
        let pods = format!("the pods of {}", bounded(namespace));
        return cannot_show(app, &format!("{pods} were not known when it was sent"));
    };
    // Out of date until the watch is back.
    if !pods_current(app) {
        return;
    }
    if let Some(why) = hidden(app, f, now) {
        return cannot_show(app, &why);
    }
    match progress(f.goal, now, &count(f.goal, &pods, before)) {
        Progress::Nothing => nothing_to_follow(app),
        Progress::Done(text) => end(app, Mark::Ok, &format!("{label}: {text}")),
        Progress::Going(text) => match why_stuck(app, f.goal, before, &pods) {
            None => tell(app, None, &format!("{label}: {text}")),
            Some((mark, why)) => tell(app, Some(mark), &format!("{label}: {text} · {why}")),
        },
    }
}

// Why the pods cannot be told: one that is here may be of the workload or not.
fn hidden(app: &App, f: &Follow, now: &Rollout) -> Option<String> {
    let why = f.replica_sets.as_ref().err()?;
    let selector = now.selector.as_ref()?;
    let mut all = app.pod_objs.iter();
    let unclear = all.any(|p| may_be_adopted(p, &f.target, selector));
    unclear.then(|| why.clone())
}

// What Problems says of a new pod that is not ready.
fn why_stuck(app: &App, goal: Goal, before: &Before, pods: &[&Pod]) -> Option<(Mark, String)> {
    let over = |p: &Pod| is_leaving(p) || has_ended(p) || is_ready(p);
    let waited_for = |p: &&&Pod| is_new(goal, p, before) && !over(p);
    let mut names = pods.iter().filter(waited_for).filter_map(|p| {
        let meta = &p.metadata;
        Some((meta.namespace.as_deref()?, meta.name.as_deref()?))
    });
    names.find_map(|(namespace, name)| {
        let finding = findings_of(app, namespace, name).next()?;
        // A first failed probe is normal for a pod that is still starting.
        let mark = match finding.severity {
            Severity::Error => Mark::Error,
            Severity::Warn => Mark::Warn,
        };
        Some((mark, format!("{}: {}", finding.status, finding.why)))
    })
}
// --- END FEATURE: follow-write ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        OpAnswer, Tab, apply_kind, apply_op, apply_pods, give_ops, handle_key, refresh_problems,
        reset_for_context, saw_confirm, saw_status,
    };
    use crate::k8s::TableRow;
    use crate::ops::{Checked, Outcome, Verdict};
    use crate::theme::{Flavour, theme};
    use crate::undo::GoBack;
    use k8s_openapi::jiff::Timestamp;
    use k8s_openapi::serde_json::{from_value, json};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    const WAITING: &str = "ImagePullBackOff";

    fn press(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::new(code, KeyModifiers::NONE));
    }

    // `old-…` is of the template from before the restart.
    fn pod(uid: &str, ready: bool) -> Pod {
        let hash = if uid.starts_with("old") { "5f" } else { "7c" };
        let state = match ready {
            true => json!({"running": {}}),
            false => json!({"waiting": {"reason": "ContainerCreating"}}),
        };
        let is = if ready { "True" } else { "False" };
        from_value(json!({
            "metadata": {"name": uid, "namespace": "lab", "uid": uid,
                "labels": {"pod-template-hash": hash},
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet",
                    "name": format!("web-{hash}"), "uid": "u-rs", "controller": true}]},
            "spec": {"containers": [{"name": "web", "image": "busybox:no"}]},
            "status": {"phase": "Running",
                "conditions": [{"type": "Ready", "status": is}],
                "containerStatuses": [{"name": "web", "image": "busybox:no", "imageID": "",
                    "ready": ready, "restartCount": 0, "state": state}]},
        }))
        .unwrap()
    }

    fn stuck(uid: &str) -> Pod {
        let mut pod = pod(uid, false);
        let all = pod.status.as_mut().unwrap().container_statuses.as_mut();
        let state = json!({"waiting": {"reason": WAITING, "message": "Back-off"}});
        all.unwrap()[0].state = from_value(state).unwrap();
        pod
    }

    fn see(a: &mut App, pods: Vec<Pod>) {
        apply_pods(a, KindUpdate::Listed(pods));
        refresh_problems(a, Timestamp::UNIX_EPOCH);
        refresh_follow(a);
    }

    fn set(pods: i64) -> Rollout {
        Rollout {
            uid: Some("u-web".into()),
            pods,
            replaced: pods,
            ..Rollout::default()
        }
    }

    fn told(a: &mut App, update: KindUpdate<Rollout>) {
        apply_followed(a, 1, update);
        refresh_follow(a);
    }

    fn line(a: &App) -> Option<(Option<Mark>, &str)> {
        shown_status(a).map(|s| (s.mark, s.text.as_str()))
    }

    // Two old pods; the restart of lab/web was just accepted.
    fn sent_with(message: &str) -> App {
        sent_after(message, |a| {
            see(a, vec![pod("old-1", true), pod("old-2", true)])
        })
    }

    fn sent_after(message: &str, pods: impl FnOnce(&mut App)) -> App {
        sent_by(message, None, &[], pods)
    }

    fn sent_by(
        message: &str,
        template: Option<u64>,
        replica_sets: &[&str],
        pods: impl FnOnce(&mut App),
    ) -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        a.tab = Tab::Resources;
        give_ops(&mut a);
        pods(&mut a);
        let web = TableRow {
            namespace: Some("lab".into()),
            name: "web".into(),
            uid: Some("u-web".into()),
            ..TableRow::default()
        };
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Listed(vec![web]));
        confirm(&mut a, 't', None, replica_sets);
        // It is here before the answer to the write.
        see(
            &mut a,
            vec![pod("old-1", true), pod("old-2", true), pod("new-1", false)],
        );
        let outcome = Outcome {
            ok: true,
            template,
            message: message.into(),
        };
        apply_op(&mut a, 1, OpAnswer::Sent(Ok(outcome)));
        a
    }

    fn confirm(a: &mut App, key: char, undo: Option<GoBack>, replica_sets: &[&str]) {
        press(a, KeyCode::Char(key));
        let verdict = Verdict {
            allowed: true,
            message: "m".into(),
        };
        let checked = Checked {
            approval: None,
            run: None,
            changes: None,
            plan: None,
            undo: undo.map(Box::new),
            owner: None,
            replica_sets: Ok(replica_sets.iter().map(|&uid| (uid.into(), true)).collect()),
            consequence: None,
            needs_name: false,
            verdict,
        };
        apply_op(a, 1, OpAnswer::Checked(Ok(checked)));
        saw_confirm(a, true);
        press(a, KeyCode::Enter);
    }

    fn sent() -> App {
        sent_with("Done.")
    }

    fn followed() -> App {
        let mut a = sent();
        told(&mut a, KindUpdate::Listed(vec![set(2)]));
        a
    }

    #[test]
    fn progress_takes_the_place_of_accepted_and_stays_until_it_is_done() {
        let mut a = sent();
        assert_eq!(
            line(&a),
            Some((Some(Mark::Ok), "lab/web: restart accepted"))
        );
        told(&mut a, KindUpdate::Listed(vec![set(2)]));
        assert_eq!(line(&a), Some((None, "lab/web: 0 of 2 new pods ready")));
        saw_status(&mut a, true);
        press(&mut a, KeyCode::Char('j'));
        let half = Some((None, "lab/web: 1 of 2 new pods ready"));
        see(
            &mut a,
            vec![pod("old-1", true), pod("new-1", true), pod("new-2", false)],
        );
        assert_eq!(line(&a), half);
        saw_status(&mut a, true);
        press(&mut a, KeyCode::Char('j'));
        assert_eq!(line(&a), half, "no key clears it");
        see(&mut a, vec![pod("new-1", true), pod("new-2", true)]);
        let done = Some((Some(Mark::Ok), "lab/web: all 2 new pods are ready"));
        assert_eq!(line(&a), done);
        assert!(a.follow.as_ref().unwrap().over, "the watch ends");
        press(&mut a, KeyCode::Char('j'));
        assert_eq!(line(&a), done, "typed before it was drawn");
        saw_status(&mut a, true);
        see(&mut a, vec![pod("new-1", false), pod("new-2", true)]);
        assert_eq!(line(&a), done, "what comes later is not this restart's");
        press(&mut a, KeyCode::Char('j'));
        assert!(line(&a).is_none() && a.follow.is_none());
    }

    #[test]
    fn a_stuck_new_pod_says_what_problems_says_until_it_runs() {
        let mut a = followed();
        see(
            &mut a,
            vec![stuck("old-1"), pod("old-2", true), pod("new-1", false)],
        );
        let going = Some((None, "lab/web: 0 of 2 new pods ready"));
        assert_eq!(line(&a), going, "an old pod is not this restart's");
        see(
            &mut a,
            vec![pod("old-1", true), pod("old-2", true), stuck("new-1")],
        );
        let why = a.problems.findings[0].why.clone();
        assert!(why.contains("busybox:no"), "{why}");
        let says = format!("lab/web: 0 of 2 new pods ready · {WAITING}: {why}");
        assert_eq!(line(&a), Some((Some(Mark::Error), says.as_str())));
        saw_status(&mut a, true);
        press(&mut a, KeyCode::Char('j'));
        assert_eq!(line(&a), Some((Some(Mark::Error), says.as_str())));
        see(
            &mut a,
            vec![pod("old-1", true), pod("old-2", true), pod("new-1", false)],
        );
        assert_eq!(line(&a), going);
    }

    // At the end of every grace period Problems has a row for a moment, also when all goes well.
    #[test]
    fn a_pod_that_is_slow_to_stop_is_still_going_on() {
        let mut a = sent();
        a.follow.as_mut().unwrap().goal = Goal::Scale { from: 3 };
        let mut leaving = pod("old-1", true);
        let deadline = json!("1970-01-01T00:00:00Z");
        leaving.metadata.deletion_timestamp = from_value(deadline).unwrap();
        told(&mut a, KindUpdate::Listed(vec![set(0)]));
        see(&mut a, vec![leaving]);
        assert_eq!(a.problems.findings.len(), 1);
        let going = "lab/web: 1 pod still has to stop";
        assert_eq!(line(&a), Some((None, going)));
        see(&mut a, vec![]);
        let done = "lab/web: every pod has stopped";
        assert_eq!(line(&a), Some((Some(Mark::Ok), done)));
    }

    #[test]
    fn pods_that_were_not_known_when_it_was_sent_are_not_called_new() {
        let down = |a: &mut App| {
            see(a, vec![pod("old-1", true)]);
            let (kind, text) = (ApiFailure::Unreachable, "down".into());
            apply_pods(a, KindUpdate::Failed(Failure { kind, text }));
        };
        for mut a in [sent_after("Done.", |_| {}), sent_after("Done.", down)] {
            told(&mut a, KindUpdate::Listed(vec![set(2)]));
            let says = "lab/web: restart accepted. Its progress cannot be shown: \
                        the pods of lab were not known when it was sent";
            assert_eq!(line(&a), Some((Some(Mark::Warn), says)));
        }
    }

    #[test]
    fn a_pod_made_again_from_the_old_template_is_not_new() {
        let mut a = followed();
        see(
            &mut a,
            vec![pod("old-3", true), pod("old-4", true), pod("new-1", false)],
        );
        let going = "lab/web: 0 of 2 new pods ready";
        assert_eq!(line(&a), Some((None, going)));
    }

    #[test]
    fn a_new_pod_that_ended_is_not_what_it_waits_for() {
        let mut a = followed();
        let mut evicted = stuck("new-1");
        evicted.status.as_mut().unwrap().phase = Some("Failed".into());
        see(
            &mut a,
            vec![pod("old-1", true), evicted, pod("new-2", false)],
        );
        assert!(!a.problems.findings.is_empty());
        let going = "lab/web: 0 of 2 new pods ready";
        assert_eq!(line(&a), Some((None, going)));
    }

    #[test]
    fn a_scale_up_waits_for_the_pods_that_were_missing_before_it_too() {
        let mut a = sent();
        a.follow.as_mut().unwrap().goal = Goal::Scale { from: 3 };
        let old = [pod("old-1", true), pod("old-2", true)];
        let old = before(Goal::Scale { from: 3 }, &[&old[0], &old[1]]);
        a.follow.as_mut().unwrap().before = Some(old);
        told(&mut a, KindUpdate::Listed(vec![set(5)]));
        let mut pods = vec![pod("old-1", true), pod("old-2", true)];
        pods.extend([pod("new-1", true), pod("new-2", true)]);
        see(&mut a, pods);
        let going = "lab/web: 2 of 3 new pods ready";
        assert_eq!(line(&a), Some((None, going)));
    }

    fn scaled(from: i64, old: &[Pod], set: Rollout) -> App {
        let mut a = sent();
        let goal = Goal::Scale { from };
        let f = a.follow.as_mut().unwrap();
        (f.goal, f.before) = (goal, Some(before(goal, &old.iter().collect::<Vec<_>>())));
        see(&mut a, old.to_vec());
        told(&mut a, KindUpdate::Listed(vec![set]));
        a
    }

    fn leaving(uid: &str) -> Pod {
        let mut pod = pod(uid, true);
        pod.metadata.deletion_timestamp = from_value(json!("2100-01-01T00:00:00Z")).unwrap();
        pod
    }

    #[test]
    fn a_restart_that_was_undone_or_followed_by_another_ends_it() {
        let at = |template| Rollout { template, ..set(2) };
        for later in [set(2), at(2)] {
            let mut a = sent();
            told(&mut a, KindUpdate::Listed(vec![at(1)]));
            told(&mut a, KindUpdate::Applied(at(1)));
            assert_eq!(line(&a), Some((None, "lab/web: 0 of 2 new pods ready")));
            told(&mut a, KindUpdate::Applied(later));
            let says = "lab/web: this restart was undone, replaced or paused, so it is not followed any more";
            assert_eq!(line(&a), Some((Some(Mark::Warn), says)));
            assert!(a.follow.as_ref().unwrap().over);
        }
    }

    #[test]
    fn a_restart_undone_before_the_first_look_at_the_workload_ends_it() {
        let at = |template| Rollout { template, ..set(2) };
        let old = |a: &mut App| see(a, vec![pod("old-1", true), pod("old-2", true)]);
        let mut a = sent_by("Done.", Some(7), &[], old);
        told(&mut a, KindUpdate::Listed(vec![at(7)]));
        assert_eq!(line(&a), Some((None, "lab/web: 0 of 2 new pods ready")));
        let mut a = sent_by("Done.", Some(7), &[], old);
        told(&mut a, KindUpdate::Listed(vec![at(1)]));
        let says =
            "lab/web: this restart was undone, replaced or paused, so it is not followed any more";
        assert_eq!(line(&a), Some((Some(Mark::Warn), says)));
    }

    // As after a Deployment was deleted with `--cascade=orphan` and made again as `web`: the pods
    // keep the ReplicaSet and the hash of the old name.
    fn adopted(uid: &str) -> Pod {
        let mut pod = pod(uid, true);
        let owner = &mut pod.metadata.owner_references.as_mut().unwrap()[0];
        (owner.name, owner.uid) = ("shop-5f".into(), "u-adopted".into());
        pod
    }

    #[test]
    fn the_pods_of_an_adopted_replicaset_are_counted_and_are_not_new_after_a_restart() {
        let old = || vec![adopted("old-1"), adopted("old-2")];
        let mut a = sent_by("Done.", None, &["u-adopted"], |a| see(a, old()));
        let (min_ready, available) = (5, 2);
        let now = Rollout {
            min_ready,
            available,
            ..set(2)
        };
        told(&mut a, KindUpdate::Listed(vec![now]));
        see(&mut a, old());
        assert_eq!(line(&a), Some((None, "lab/web: 0 of 2 new pods ready")));
        // Kubernetes counts on two of the three, so on one new pod at most.
        let new = [pod("new-1", true), pod("new-2", true)];
        see(&mut a, [vec![adopted("old-1")], new.to_vec()].concat());
        assert_eq!(line(&a).unwrap().0, None);
        see(&mut a, new.to_vec());
        let done = "lab/web: all 2 new pods are ready";
        assert_eq!(line(&a), Some((Some(Mark::Ok), done)));
    }

    #[test]
    fn pods_whose_replicasets_may_not_be_listed_are_not_called_gone() {
        const WHY: &str = "you may not list replicasets (403)";
        let says = format!("lab/web: restart accepted. Its progress cannot be shown: {WHY}");
        let app = |label: &str| Some(from_value(json!({"matchLabels": {"app": label}})).unwrap());
        let shop = |mut pod: Pod| {
            let labels = pod.metadata.labels.as_mut().unwrap();
            labels.insert("app".into(), "shop".into());
            pod
        };
        let of = |from, now: Rollout, label, pods: Vec<Pod>| {
            let mut a = scaled(from, &[], set(9));
            let f = a.follow.as_mut().unwrap();
            (f.replica_sets, f.line, f.over) = (Err(WHY.into()), None, false);
            see(&mut a, pods.into_iter().map(shop).collect());
            let selector = app(label);
            told(
                &mut a,
                KindUpdate::Listed(vec![Rollout { selector, ..now }]),
            );
            line(&a).map(|(mark, text)| (mark, text.to_owned()))
        };
        let hidden = || Some((Some(Mark::Warn), says.clone()));
        let done = |text: &str| Some((Some(Mark::Ok), format!("lab/web: {text}")));
        assert_eq!(of(3, set(0), "shop", vec![adopted("old-1")]), hidden());
        assert_eq!(of(0, set(1), "shop", vec![adopted("old-1")]), hidden());
        let both = || vec![pod("new-1", true), adopted("old-1")];
        assert_eq!(of(5, set(1), "shop", both()), hidden(), "one by name");
        assert_eq!(of(5, set(1), "web", both()), done("1 pod is running"));
        let mut ended = adopted("old-1");
        ended.status.as_mut().unwrap().phase = Some("Failed".into());
        let ended = vec![pod("new-1", true), ended];
        assert_eq!(of(5, set(1), "shop", ended), done("1 pod is running"));
        // The status may be older than the pods.
        let late = Rollout {
            available: 1,
            ..set(0)
        };
        assert_eq!(of(1, late, "shop", vec![]), done("every pod has stopped"));
    }

    #[test]
    fn a_scale_down_does_not_wait_for_the_extra_pod_of_a_stuck_rollout() {
        let old = [1, 2, 3].map(|n| pod(&format!("old-{n}"), true));
        let [one, two, three] = old;
        let all = [one.clone(), two.clone(), three, stuck("new-1")];
        let surge = 1;
        let mut a = scaled(3, &all, Rollout { surge, ..set(2) });
        let going = "lab/web: 1 pod still has to stop";
        assert_eq!(line(&a), Some((None, going)));
        see(
            &mut a,
            vec![one.clone(), two.clone(), leaving("old-3"), stuck("new-1")],
        );
        assert_eq!(line(&a), Some((None, going)));
        see(&mut a, vec![one, two, stuck("new-1")]);
        let done = "lab/web: 2 pods are running";
        assert_eq!(line(&a), Some((Some(Mark::Ok), done)));
    }

    #[test]
    fn a_scale_down_waits_for_the_extra_pod_of_a_rollout_that_goes_well() {
        let all = [pod("old-1", true), pod("new-1", true)];
        let surge = 1;
        let mut a = scaled(2, &all, Rollout { surge, ..set(1) });
        assert_eq!(line(&a), Some((None, "lab/web: 1 pod still has to stop")));
        see(&mut a, all[1..].to_vec());
        let done = "lab/web: 1 pod is running";
        assert_eq!(line(&a), Some((Some(Mark::Ok), done)));
    }

    #[test]
    fn a_reason_that_is_only_a_warning_in_problems_is_one_here_too() {
        let mut a = followed();
        let mut waits = pod("new-1", false);
        let no_node = json!([{"type": "PodScheduled", "status": "False",
            "reason": "Unschedulable", "message": "0/1 nodes"}]);
        waits.status.as_mut().unwrap().conditions = from_value(no_node).unwrap();
        see(&mut a, vec![pod("old-1", true), waits]);
        let says = "lab/web: 0 of 2 new pods ready · Pending: no node can accept it: 0/1 nodes";
        assert_eq!(line(&a), Some((Some(Mark::Warn), says)));
        saw_status(&mut a, true);
        press(&mut a, KeyCode::Char('j'));
        assert_eq!(line(&a), Some((Some(Mark::Warn), says)), "until it changes");
    }

    #[test]
    fn a_restart_that_replaces_nothing_needs_no_pods_to_say_so() {
        let mut a = sent_after("Done.", |_| {});
        let nothing = Rollout {
            replaced: 0,
            ..set(2)
        };
        told(&mut a, KindUpdate::Listed(vec![nothing]));
        assert_eq!(
            line(&a),
            Some((Some(Mark::Ok), "lab/web: restart accepted"))
        );
    }

    #[test]
    fn progress_never_goes_away_without_a_word() {
        let mut a = followed();
        told(&mut a, KindUpdate::Applied(set(0)));
        let says = "lab/web: this restart was undone, replaced or paused, \
                    so it is not followed any more";
        assert_eq!(line(&a), Some((Some(Mark::Warn), says)));

        let old = [pod("old-1", true), pod("old-2", true), pod("old-3", false)];
        let mut a = scaled(3, &old, set(2));
        assert_eq!(line(&a).unwrap().0, None);
        told(&mut a, KindUpdate::Applied(set(3)));
        let says = "lab/web: this scale was undone or replaced, so it is not followed any more";
        assert_eq!(line(&a), Some((Some(Mark::Warn), says)));
    }

    #[test]
    fn nothing_is_said_from_pods_that_are_out_of_date() {
        let mut a = followed();
        let going = Some((None, "lab/web: 0 of 2 new pods ready"));
        let (kind, text) = (ApiFailure::Unreachable, "down".into());
        apply_pods(&mut a, KindUpdate::Failed(Failure { kind, text }));
        told(&mut a, KindUpdate::Applied(set(1)));
        assert_eq!(line(&a), going, "the pods may be other ones by now");
        see(&mut a, vec![pod("new-1", true)]);
        let done = "lab/web: the new pod is ready";
        assert_eq!(line(&a), Some((Some(Mark::Ok), done)));
    }

    #[test]
    fn a_scale_down_that_went_too_far_waits_for_the_pods_to_come() {
        let old = [1, 2, 3, 4, 5].map(|n| pod(&format!("old-{n}"), true));
        let mut a = scaled(5, &old, set(2));
        see(&mut a, vec![old[0].clone(), leaving("old-2")]);
        told(&mut a, KindUpdate::Applied(set(4)));
        see(&mut a, old[..2].to_vec());
        let going = "lab/web: 0 of 2 new pods ready";
        assert_eq!(line(&a), Some((None, going)));
        see(&mut a, old[..4].to_vec());
        let done = "lab/web: 4 pods are running";
        assert_eq!(line(&a), Some((Some(Mark::Ok), done)));
    }

    #[test]
    fn a_pod_on_its_way_out_does_not_stand_for_the_one_that_is_missing() {
        let old = [1, 2, 3].map(|n| pod(&format!("old-{n}"), true));
        let mut a = scaled(3, &old, set(5));
        let mut now = vec![old[0].clone(), old[1].clone(), leaving("old-3")];
        now.extend([pod("new-1", true), pod("new-2", true)]);
        see(&mut a, now);
        assert_eq!(line(&a).unwrap().0, None, "one is still missing");
    }

    #[test]
    fn an_object_that_is_gone_ends_it() {
        let anew = || Rollout {
            uid: Some("u-2".into()),
            ..set(2)
        };
        for update in [
            KindUpdate::Deleted(set(2)),
            KindUpdate::Listed(vec![]),
            KindUpdate::Listed(vec![anew()]),
            KindUpdate::Applied(anew()),
        ] {
            let mut a = followed();
            told(&mut a, update);
            let gone = "lab/web was deleted, so there is nothing left to follow";
            assert_eq!(line(&a), Some((Some(Mark::Error), gone)));
            assert!(a.follow.as_ref().unwrap().over);
            saw_status(&mut a, true);
            press(&mut a, KeyCode::Char('j'));
            assert!(line(&a).is_none());
        }
    }

    #[test]
    fn what_cannot_be_followed_says_why() {
        let failed = |kind| {
            let text = "no".into();
            KindUpdate::Failed(Failure { kind, text })
        };
        let mut a = followed();
        told(&mut a, failed(ApiFailure::Unreachable));
        let going = Some((None, "lab/web: 0 of 2 new pods ready"));
        assert_eq!(line(&a), going, "the watch goes on by itself");

        let mut a = sent();
        told(&mut a, failed(ApiFailure::Denied));
        let says = "lab/web: restart accepted. Its progress cannot be shown: \
                    you may not list or watch deployments (403)";
        assert_eq!(line(&a), Some((Some(Mark::Warn), says)));

        let mut a = sent();
        apply_pods(
            &mut a,
            KindUpdate::Failed(Failure {
                kind: ApiFailure::Denied,
                text: "no".into(),
            }),
        );
        told(&mut a, KindUpdate::Listed(vec![set(2)]));
        let says = "lab/web: restart accepted. Its progress cannot be shown: \
                    the pods of lab cannot be read";
        assert_eq!(line(&a), Some((Some(Mark::Warn), says)));
    }

    #[test]
    fn a_login_that_ran_out_does_not_end_the_progress() {
        for kind in [ApiFailure::LoginNeeded, ApiFailure::LoginRefused] {
            let mut a = followed();
            let text = "x".into();
            let failure = Failure { kind, text };
            told(&mut a, KindUpdate::Failed(failure.clone()));
            a.pods_error = Some(failure);
            refresh_follow(&mut a);
            assert_eq!(line(&a), Some((None, "lab/web: 0 of 2 new pods ready")));
            assert!(!a.follow.as_ref().unwrap().over);
        }
    }

    #[test]
    fn a_restart_that_replaces_nothing_keeps_its_first_line() {
        let mut a = sent();
        let on_delete = Rollout {
            replaced: 0,
            ..set(2)
        };
        told(&mut a, KindUpdate::Listed(vec![on_delete]));
        assert_eq!(
            line(&a),
            Some((Some(Mark::Ok), "lab/web: restart accepted"))
        );
        assert!(a.follow.is_none());
    }

    #[test]
    fn progress_never_covers_a_line_that_has_to_be_read() {
        let mut a = sent_with("Done.\nThe audit log has no line.");
        let lost = "lab/web: restart accepted. The audit log has no line.";
        told(&mut a, KindUpdate::Listed(vec![set(2)]));
        assert_eq!(line(&a), Some((Some(Mark::Warn), lost)));
        see(&mut a, vec![pod("new-1", true), pod("new-2", true)]);
        saw_status(&mut a, true);
        assert_eq!(line(&a), Some((Some(Mark::Warn), lost)));
        press(&mut a, KeyCode::Char('j'));
        let done = "lab/web: all 2 new pods are ready";
        assert_eq!(line(&a), Some((Some(Mark::Ok), done)), "not seen until now");
        saw_status(&mut a, true);
        press(&mut a, KeyCode::Char('j'));
        assert!(line(&a).is_none());
    }

    #[test]
    fn an_answer_about_an_older_write_and_a_left_context_change_nothing() {
        let mut a = followed();
        apply_followed(&mut a, 7, KindUpdate::Listed(vec![]));
        refresh_follow(&mut a);
        assert_eq!(line(&a), Some((None, "lab/web: 0 of 2 new pods ready")));
        reset_for_context(&mut a, "other".into());
        assert!(a.follow.is_none() && line(&a).is_none());
        told(&mut a, KindUpdate::Listed(vec![set(2)]));
        assert!(line(&a).is_none());
    }

    // `prev-…` is of the version that the undo goes back to, `bad-…` of the one it leaves.
    fn version_pod(uid: &str, ready: bool) -> Pod {
        let mut pod = match uid.starts_with("bad") && !ready {
            true => stuck(uid),
            false => pod(uid, ready),
        };
        let (name, rs) = match uid.starts_with("prev") {
            true => ("web-5f", "u-prev"),
            false => ("web-7c", "u-bad"),
        };
        let owner = &mut pod.metadata.owner_references.as_mut().unwrap()[0];
        (owner.name, owner.uid) = (name.into(), rs.into());
        let labels = pod.metadata.labels.as_mut().unwrap();
        labels.insert("pod-template-hash".into(), name[4..].into());
        pod
    }

    fn undone(pods: &[(&str, bool)]) -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        a.tab = Tab::Resources;
        give_ops(&mut a);
        see_versions(&mut a, pods);
        let web = TableRow {
            namespace: Some("lab".into()),
            name: "web".into(),
            uid: Some("u-web".into()),
            ..TableRow::default()
        };
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Listed(vec![web]));
        let to = GoBack {
            revision: 1,
            replica_set: "web-5f".into(),
            text: "c".into(),
            images: vec![],
            content: 0,
        };
        confirm(&mut a, 'u', Some(to), &["u-prev", "u-bad"]);
        let outcome = Outcome {
            ok: true,
            template: Some(1),
            message: "Done.".into(),
        };
        apply_op(&mut a, 1, OpAnswer::Sent(Ok(outcome)));
        let accepted = "lab/web goes back to revision 1";
        assert_eq!(line(&a), Some((Some(Mark::Ok), accepted)));
        a
    }

    fn see_versions(a: &mut App, pods: &[(&str, bool)]) {
        see(
            a,
            pods.iter()
                .map(|(uid, ready)| version_pod(uid, *ready))
                .collect(),
        );
    }

    fn undo_set(pods: i64) -> Rollout {
        Rollout {
            template: 1,
            ..set(pods)
        }
    }

    #[test]
    fn an_undo_of_a_stuck_rollout_counts_the_pods_that_never_stopped() {
        let mut a = undone(&[("prev-1", true), ("prev-2", true), ("bad-1", false)]);
        told(&mut a, KindUpdate::Listed(vec![undo_set(2)]));
        let done = "lab/web: all 2 pods of the previous version are ready";
        assert_eq!(line(&a), Some((Some(Mark::Ok), done)));
        assert!(a.follow.as_ref().unwrap().over);
    }

    #[test]
    fn an_undo_of_a_finished_rollout_counts_the_pods_that_come_back() {
        let mut a = undone(&[("bad-1", true), ("bad-2", true)]);
        told(&mut a, KindUpdate::Listed(vec![undo_set(2)]));
        let of = |ready| format!("lab/web: {ready} of 2 pods of the previous version ready");
        assert_eq!(line(&a), Some((None, of(0).as_str())));
        see_versions(
            &mut a,
            &[("bad-1", true), ("prev-1", true), ("prev-2", false)],
        );
        assert_eq!(line(&a), Some((None, of(1).as_str())));
        see_versions(&mut a, &[("prev-1", true), ("prev-2", true)]);
        let done = "lab/web: all 2 pods of the previous version are ready";
        assert_eq!(line(&a), Some((Some(Mark::Ok), done)));
    }

    #[test]
    fn an_undo_says_why_a_pod_of_the_previous_version_does_not_start() {
        let mut a = undone(&[("bad-1", false)]);
        told(&mut a, KindUpdate::Listed(vec![undo_set(1)]));
        let going = "lab/web: 0 of 1 pods of the previous version ready";
        assert_eq!(
            line(&a),
            Some((None, going)),
            "the version it leaves is not asked"
        );
        let mut prev = version_pod("prev-1", false);
        prev.status = stuck("prev-1").status;
        see(&mut a, vec![version_pod("bad-1", false), prev]);
        let (mark, text) = line(&a).unwrap();
        assert_eq!(mark, Some(Mark::Error));
        assert!(
            text.starts_with(&format!("{going} · {WAITING}: ")),
            "{text}"
        );
        see_versions(&mut a, &[("prev-1", true)]);
        let done = "lab/web: the pod of the previous version is ready";
        assert_eq!(line(&a), Some((Some(Mark::Ok), done)));
    }

    #[test]
    fn an_undo_waits_until_kubernetes_counts_on_its_pods() {
        let mut a = undone(&[("bad-1", true)]);
        see_versions(&mut a, &[("prev-1", true), ("prev-2", true)]);
        let min_ready = 30;
        let now = |available| Rollout {
            min_ready,
            available,
            ..undo_set(2)
        };
        told(&mut a, KindUpdate::Listed(vec![now(1)]));
        let ready = "lab/web: all 2 pods of the previous version are ready";
        let wait = format!("{ready} · must stay ready for 30 s");
        assert_eq!(line(&a), Some((None, wait.as_str())));
        told(&mut a, KindUpdate::Applied(now(2)));
        assert_eq!(line(&a), Some((Some(Mark::Ok), ready)));
    }

    #[test]
    fn an_undo_that_does_not_hold_any_more_ends_it() {
        let says =
            "lab/web: this rollback was undone, replaced or paused, so it is not followed any more";
        let paused = Rollout {
            replaced: 0,
            ..undo_set(2)
        };
        for later in [
            Rollout {
                template: 2,
                ..set(2)
            },
            paused,
        ] {
            let mut a = undone(&[("bad-1", true)]);
            told(&mut a, KindUpdate::Listed(vec![undo_set(2)]));
            told(&mut a, KindUpdate::Applied(later));
            assert_eq!(line(&a), Some((Some(Mark::Warn), says)));
            assert!(a.follow.as_ref().unwrap().over);
        }
    }

    #[test]
    fn an_undo_without_pods_to_replace_says_only_that_it_was_accepted() {
        let mut a = undone(&[]);
        told(&mut a, KindUpdate::Listed(vec![undo_set(0)]));
        let accepted = "lab/web goes back to revision 1";
        assert_eq!(line(&a), Some((Some(Mark::Ok), accepted)));
        assert!(a.follow.is_none());
    }

    #[test]
    fn an_undo_counts_the_pods_of_its_replicaset_when_that_was_made_again() {
        let mut a = undone(&[("bad-1", true)]);
        told(&mut a, KindUpdate::Listed(vec![undo_set(1)]));
        let mut again = version_pod("prev-1", true);
        again.metadata.owner_references.as_mut().unwrap()[0].uid = "u-again".into();
        see(&mut a, vec![again]);
        let done = "lab/web: the pod of the previous version is ready";
        assert_eq!(line(&a), Some((Some(Mark::Ok), done)));
    }
}
