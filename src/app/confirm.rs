use std::collections::HashMap;

use k8s_openapi::api::core::v1::Node;
use ratatui::crossterm::event::KeyCode;

use super::edit::{EditView, edit_key, open_edit};
use super::follow::{clear_followed, follow, pods_before, pods_current, saw_followed};
use super::forward::{PortInput, forward_opened, port_key};
use super::guard::{ask_for_writes, offers_writes, type_name, write_ops};
use super::logs::selected_pod;
use super::owner::read_of;
use super::reports::waiting_request;
use super::scale::open_scale;
use super::{App, Tab, kind_state, pod_object, pods_known, visible_nodes, visible_rows};
use crate::audit::name_on_screen;
use crate::delete::warnings;
use crate::drain::takes_pods;
use crate::evict::{Drained, Plan, Progress};
use crate::follow::Before;
use crate::k8s::{KindId, KindLoaded, Mark, TableRow, bounded, cordoned};
use crate::ops::{Checked, Op, Outcome, Target, Verdict, Workload};
use crate::owner::{
    Before as Version, Owner, PodOwner, ReplicaSetRef, ReplicaSets, Standing, owner_of,
};
use crate::undo::{FailingPod, no_previous, not_newest};

const NAME_CLASH: &str = "Writes are off: two kubeconfig files use the same name (x shows which)";
const NOT_LOGGED: &str = "Not sent: the audit log cannot be written.";
const WRITES_OFF: &str = "Not sent: writes are off in this context now.";

// --- START FEATURE: confirm-write ---
// A write goes out only from here, by `Enter` on an accepted dry-run. The dialog holds the target's
// uid from the moment it opened and never looks at the selection again.
#[derive(Debug, PartialEq)]
pub enum Stage {
    Asking,
    // Also what came back of a write that failed: the dialog stays open and says why.
    Answered(Verdict),
    Sending,
    // The node is closed and its pods go, one after the other.
    Draining { at: Progress, stopping: bool },
    Ended(Drained),
}

pub struct Confirm {
    pub id: u64,
    pub op: Op,
    // The pod it was opened on, when the target is that pod's owner.
    pub pod: Option<String>,
    pub consequence: Option<String>,
    pub stage: Stage,
    // The answer was on the screen, so a key can be a reply to it.
    pub seen: bool,
    pub needs_name: bool,
    pub typed: String,
    // The pods that were there when it was sent, if they were known.
    pub before: Option<Before>,
    pub replica_sets: ReplicaSets,
    // What stands behind the pod that would be deleted, once it was read.
    pub owner: Option<Owner>,
    pub plan: Option<Plan>,
    // Of a port-forward only.
    pub ports: Option<PortInput>,
    // Of an edit only.
    pub edit: Option<Box<EditView>>,
}

impl Confirm {
    pub fn can_confirm(&self) -> bool {
        let ready = self.ports.as_ref().is_none_or(PortInput::is_ready);
        self.is_allowed() && ready && (!self.needs_name || self.name_matches())
    }

    pub fn name_matches(&self) -> bool {
        // Not `told_name`: its cut could take away what is hidden.
        self.typed == name_on_screen(self.op.object().name)
    }

    pub fn has_input(&self) -> bool {
        self.needs_name && self.is_allowed()
    }

    // Letters are no keys then, `q` and `?` too: the name is typed now, or is asked for next.
    pub fn takes_letters(&self) -> bool {
        let asks_for_name = matches!(
            self.op,
            Op::DeletePod { .. } | Op::Drain { .. } | Op::ApproveCsr { .. }
        );
        self.has_input() || self.ports.is_some() || (asks_for_name && self.stage == Stage::Asking)
    }

    pub(super) fn is_allowed(&self) -> bool {
        matches!(&self.stage, Stage::Answered(verdict) if verdict.allowed)
    }

    // Sent, and not over: it cannot be closed or taken back.
    pub fn is_running(&self) -> bool {
        matches!(self.stage, Stage::Sending | Stage::Draining { .. })
    }

    // Nothing was refused yet, so closing it is a decision worth a line in the audit log.
    pub fn can_cancel(&self) -> bool {
        self.stage == Stage::Asking || self.is_allowed()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Check,
    Send,
    Cancel,
    // A drain ends before its next pod.
    Stop,
    // The guard closed since the key: only a line in the audit log.
    Refuse,
}

#[derive(Debug, PartialEq)]
pub struct OpRequest {
    pub id: u64,
    pub op: Op,
    pub step: Step,
}

// The errors are the audit log's: without its line nothing is sent.
#[derive(Debug)]
pub enum OpAnswer {
    Checked(Result<Checked, String>),
    Sent(Result<Outcome, String>),
    Draining(Progress),
    Drained(Drained),
    // Nothing was changed, because of what the node has now.
    NotDrained(Plan, Outcome),
    Cancelled(Result<(), String>),
    Refused(Result<(), String>),
}

// The line in the rule above `$`, until the next key after it was drawn. No mark: it is still going on.
#[derive(Debug, PartialEq)]
pub struct Status {
    pub mark: Option<Mark>,
    pub text: String,
    pub seen: bool,
}

// The writes that a workload takes, or a pod for its owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Restart,
    Scale,
    // Back to the version before.
    Undo,
    Edit,
}

impl Act {
    fn fits(self, kind: Workload) -> bool {
        match self {
            Self::Restart | Self::Edit => true,
            Self::Scale => kind.can_scale(),
            Self::Undo => kind == Workload::Deployment,
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Restart => "restart",
            Self::Scale => "scale",
            Self::Undo => "undo",
            Self::Edit => "edit",
        }
    }
}

// The key was pressed on a pod whose ReplicaSet is not read yet: the dialog opens with the answer.
pub struct OwnerWait {
    pub act: Act,
    pub pod: String,
    pub replica_set: ReplicaSetRef,
}

enum Goal {
    Now(Target),
    Behind(ReplicaSetRef),
}

// The first may end with its full stop already.
fn two_sentences(first: &str, then: &str) -> String {
    format!("{}. {then}", first.strip_suffix('.').unwrap_or(first))
}

// A line that was not drawn yet is not lost to a newer one: both are said, or it stays alone when the
// newer one only says that something is going on.
pub fn say(app: &mut App, mark: impl Into<Option<Mark>>, text: &str) {
    let unread = app.status.as_ref().filter(|s| !s.seen && s.mark.is_some());
    let (mark, text) = match (unread, mark.into()) {
        (None, mark) => (mark, text.to_owned()),
        (Some(_), None) => return,
        (Some(old), Some(new)) => {
            let mark = match new {
                Mark::Ok | Mark::None => old.mark,
                _ => Some(new),
            };
            (mark, two_sentences(&old.text, text))
        }
    };
    app.status = Some(Status {
        mark,
        text: bounded(&text),
        seen: false,
    });
}

// By a key. What is over must be read first: a key that came with it does not clear it.
pub fn clear_status(app: &mut App) {
    if app.status.is_none() {
        return clear_followed(app);
    }
    app.status.take_if(|s| s.seen || s.mark.is_none());
}

// After every draw, like `saw_confirm`.
pub fn saw_status(app: &mut App, drawn: bool) {
    match &mut app.status {
        Some(status) => status.seen |= drawn,
        None if drawn => saw_followed(app),
        None => {}
    }
}

fn workload(kind: KindId) -> Option<Workload> {
    match kind {
        KindId::Deployment => Some(Workload::Deployment),
        KindId::StatefulSet => Some(Workload::StatefulSet),
        KindId::DaemonSet => Some(Workload::DaemonSet),
        _ => None,
    }
}

// Of the Resources table. After a failure the rows are kept but not drawn.
fn selected_row(app: &App) -> Option<&TableRow> {
    let Some(KindLoaded::Ready(_)) = kind_state(&app.resources) else {
        return None;
    };
    visible_rows(&app.resources).get(app.selected).copied()
}

fn selected_workload(app: &App) -> Option<Target> {
    let row = selected_row(app)?;
    Some(Target {
        kind: workload(app.resources.kind)?,
        namespace: row.namespace.clone()?,
        name: row.name.clone(),
        uid: row.uid.clone()?,
    })
}

// What the key acts on here; nothing on a pod whose owner does not take it.
fn selected_goal(app: &App, act: Act) -> Option<Goal> {
    if act == Act::Undo && app.tab != Tab::Resources {
        return undo_goal(app);
    }
    let goal = selected(app)?;
    let fits = !matches!(&goal, Goal::Now(target) if !act.fits(target.kind));
    fits.then_some(goal)
}

// Of a problem only: a pod of an older version is not what going back would change.
fn undo_goal(app: &App) -> Option<Goal> {
    app.overview.as_ref().filter(|_| app.tab == Tab::Problems)?;
    let (namespace, name) = selected_pod(app)?;
    let PodOwner::Behind(rs) = owner_of(pod_object(app, &namespace, &name)?) else {
        return None;
    };
    match undo_target(app, &rs, &name) {
        None => Some(Goal::Behind(rs)),
        Some(target) => target.ok().map(Goal::Now),
    }
}

// Nothing until both its owner and the versions were read; the error says why going back is no help.
fn undo_target(app: &App, rs: &ReplicaSetRef, pod: &str) -> Option<Result<Target, String>> {
    let read = app.owner.as_ref().filter(|o| o.replica_set == *rs)?;
    let (owner, standing) = (read.owner.clone()?, read.standing.clone()?);
    let target = match taken_by(Act::Undo, pod, owner) {
        Ok(target) => target,
        Err(why) => return Some(Err(why)),
    };
    let name = target.label();
    Some(match standing {
        Ok(Standing::Newest { before, .. }) => match before {
            Some(_) => Ok(target),
            None => Err(no_previous(&name)),
        },
        Ok(Standing::Older) => Err(not_newest(pod, &name)),
        Err(why) => Err(format!("{pod}: version unknown: {why}")),
    })
}

// What `u` goes back to from the pod whose popup is open.
pub fn undo_offer(app: &App) -> Option<&Version> {
    let read = app.owner.as_ref().filter(|_| offers_undo(app))?;
    match read.standing.as_ref()? {
        Ok(Standing::Newest { before, .. }) => before.as_ref(),
        _ => None,
    }
}

// What a key says that is not offered: only what was read, never of a kind that has no versions.
fn why_no_undo(app: &App) -> Option<String> {
    app.overview.as_ref().filter(|_| app.tab == Tab::Problems)?;
    let (namespace, name) = selected_pod(app)?;
    let PodOwner::Behind(rs) = owner_of(pod_object(app, &namespace, &name)?) else {
        return None;
    };
    undo_target(app, &rs, &name)?.err()
}

fn selected(app: &App) -> Option<Goal> {
    // Until the first load no row is on the screen, although a watch may have delivered some.
    app.overview.as_ref()?;
    if app.tab == Tab::Resources {
        return selected_workload(app).map(Goal::Now);
    }
    let (namespace, name) = selected_pod(app)?;
    let owner = match owner_of(pod_object(app, &namespace, &name)?) {
        PodOwner::Known(owner) => owner,
        PodOwner::Behind(rs) => match read_of(app, &rs) {
            None => return Some(Goal::Behind(rs)),
            Some(read) => read.ok()?,
        },
    };
    match owner {
        Owner::Workload(target) => Some(Goal::Now(target)),
        Owner::None | Owner::Other { .. } => None,
    }
}

pub fn offers_restart(app: &App) -> bool {
    offers_writes(app) && selected_goal(app, Act::Restart).is_some()
}

pub fn offers_scale(app: &App) -> bool {
    offers_writes(app) && selected_goal(app, Act::Scale).is_some()
}

// Only once it is known that it would help.
pub fn offers_undo(app: &App) -> bool {
    matches!(selected_goal(app, Act::Undo), Some(Goal::Now(_))) && offers_writes(app)
}

// Also where the key has to read first.
pub fn takes_undo(app: &App) -> bool {
    offers_writes(app) && selected_goal(app, Act::Undo).is_some()
}

// The owner the write keys act on here, once it is known.
pub fn restart_owner(app: &App) -> Option<Target> {
    match selected_goal(app, Act::Restart).filter(|_| offers_writes(app))? {
        Goal::Now(target) => Some(target),
        Goal::Behind(_) => None,
    }
}

// The pod itself, by the uid it has now.
fn selected_deletion(app: &App) -> Option<Op> {
    app.overview.as_ref()?;
    let (namespace, name) = selected_pod(app)?;
    let uid = pod_object(app, &namespace, &name)?.metadata.uid.clone()?;
    Some(Op::DeletePod {
        namespace,
        name,
        uid,
        gone: false,
    })
}

pub fn offers_delete(app: &App) -> bool {
    offers_writes(app) && selected_deletion(app).is_some()
}

pub fn delete_key(app: &mut App) {
    if let Some(op) = selected_deletion(app).filter(|_| may_write(app)) {
        open_confirm(app, op, None);
    }
}

// What `o` would do to the selected node: close it (`true`) or open it again.
pub fn offers_cordon(app: &App) -> Option<bool> {
    match selected_cordon(app).filter(|_| offers_writes(app))? {
        Op::Cordon { cordon, .. } => Some(cordon),
        _ => None,
    }
}

fn selected_cordon(app: &App) -> Option<Op> {
    let (node, uid, closed) = selected_node(app)?;
    let cordon = !closed;
    Some(Op::Cordon { node, uid, cordon })
}

// Its name, its uid and whether it is closed to new pods.
fn selected_node(app: &App) -> Option<(String, String, bool)> {
    app.overview.as_ref()?;
    let rows = visible_nodes(app);
    let row = rows.get(app.selected).filter(|_| app.tab == Tab::Nodes)?;
    let is = |n: &&Node| n.metadata.name.as_ref() == Some(&row.name);
    let node = app.node_objs.iter().find(is)?;
    let uid = node.metadata.uid.clone()?;
    Some((row.name.clone(), uid, cordoned(node)))
}

pub fn cordon_key(app: &mut App) {
    if let Some(op) = selected_cordon(app).filter(|_| may_write(app)) {
        open_confirm(app, op, None);
    }
}

// What `z` would do to the selected CronJob: suspend it (`true`) or resume it.
pub fn offers_suspend(app: &App) -> Option<bool> {
    match selected_suspension(app).filter(|_| offers_writes(app))? {
        Op::Suspend { suspend, .. } => Some(suspend),
        _ => None,
    }
}

fn selected_cronjob(app: &App) -> Option<&TableRow> {
    app.overview.as_ref()?;
    let row = selected_row(app).filter(|_| app.tab == Tab::Resources)?;
    row.suspended.map(|_| row)
}

// The row on the screen decides which of the two it is; the dialog keeps it.
fn selected_suspension(app: &App) -> Option<Op> {
    let row = selected_cronjob(app)?;
    Some(Op::Suspend {
        suspend: !row.suspended?,
        namespace: row.namespace.clone()?,
        name: row.name.clone(),
        uid: row.uid.clone()?,
        told: None,
    })
}

pub fn suspend_key(app: &mut App) {
    if let Some(op) = selected_suspension(app).filter(|_| may_write(app)) {
        open_confirm(app, op, None);
    }
}

pub fn offers_run_now(app: &App) -> bool {
    offers_writes(app) && selected_run(app).is_some()
}

fn selected_run(app: &App) -> Option<Op> {
    let row = selected_cronjob(app)?;
    Some(Op::RunNow {
        namespace: row.namespace.clone()?,
        name: row.name.clone(),
        uid: row.uid.clone()?,
        run: None,
    })
}

pub fn run_key(app: &mut App) {
    if let Some(op) = selected_run(app).filter(|_| may_write(app)) {
        open_confirm(app, op, None);
    }
}

fn selected_drain(app: &App) -> Option<Op> {
    let (node, uid, _) = selected_node(app)?;
    Some(Op::Drain { node, uid })
}

pub fn offers_drain(app: &App) -> bool {
    offers_writes(app) && selected_drain(app).is_some()
}

pub fn drain_key(app: &mut App) {
    if let Some(op) = selected_drain(app).filter(|_| may_write(app)) {
        open_confirm(app, op, None);
    }
}

fn selected_approval(app: &App) -> Option<Op> {
    let (name, uid) = waiting_request(app)?;
    Some(Op::ApproveCsr {
        name,
        uid,
        approval: None,
    })
}

pub fn offers_approve(app: &App) -> bool {
    offers_writes(app) && selected_approval(app).is_some()
}

pub fn approve_key(app: &mut App) {
    if let Some(op) = selected_approval(app).filter(|_| may_write(app)) {
        open_confirm(app, op, None);
    }
}

// From the nodes as they are now.
pub fn drain_warnings(app: &App, c: &Confirm) -> Vec<String> {
    let Some(plan) = &c.plan else {
        return Vec::new();
    };
    let other = |n: &&Node| n.metadata.name.as_deref() != Some(&plan.drain.name);
    let mut others = app.node_objs.iter().filter(other);
    plan.warnings(!others.any(takes_pods))
}

// From the pods as they are now, so one that stopped since the dialog opened counts.
pub fn delete_warnings(app: &App, c: &Confirm) -> Vec<String> {
    let (Op::DeletePod { namespace, uid, .. }, Some(owner)) = (&c.op, &c.owner) else {
        return Vec::new();
    };
    let mut pods = app.pod_objs.iter();
    let Some(pod) = pods.find(|p| p.metadata.uid.as_ref() == Some(uid)) else {
        return Vec::new();
    };
    let known = pods_current(app) && pods_known(app, namespace);
    let none = HashMap::new();
    let replica_sets = c.replica_sets.as_ref().unwrap_or(&none);
    warnings(pod, owner, known.then_some(&app.pod_objs[..]), replica_sets)
}

// Says why not, or asks for the name of a protected context.
pub(super) fn may_write(app: &mut App) -> bool {
    if app.read_only {
        return false;
    }
    if app.name_clash {
        say(app, Mark::Error, NAME_CLASH);
        return false;
    }
    let open = write_ops(app).is_some();
    if !open {
        ask_for_writes(app);
    }
    open
}

pub fn write_key(app: &mut App, act: Act) {
    let why = why_no_undo(app).filter(|_| act == Act::Undo && offers_writes(app));
    if let Some(why) = why {
        return say(app, Mark::Error, &why);
    }
    let Some(goal) = selected_goal(app, act).filter(|_| may_write(app)) else {
        return;
    };
    let pod = selected_pod(app).map(|(_, name)| name);
    match (goal, pod) {
        (Goal::Now(target), pod) => open(app, act, target, pod),
        (Goal::Behind(replica_set), Some(pod)) => {
            say(app, None, &format!("{pod}: reading what it belongs to…"));
            app.owner_wait = Some(OwnerWait {
                act,
                pod,
                replica_set,
            });
        }
        (Goal::Behind(_), None) => {}
    }
}

fn open(app: &mut App, act: Act, target: Target, pod: Option<String>) {
    match act {
        Act::Restart => open_confirm(app, Op::restart(target), pod),
        Act::Undo => {
            let failing = app.owner.as_ref().zip(pod.clone());
            let failing = failing.map(|(read, name)| FailingPod {
                name,
                replica_set: read.replica_set.uid.clone(),
            });
            let (pod_of, to) = (failing, None);
            let op = Op::RolloutUndo {
                target,
                pod: pod_of,
                to,
            };
            open_confirm(app, op, pod);
        }
        Act::Scale => open_scale(app, target, pod),
        Act::Edit => open_edit(app, target),
    }
}

pub fn open_confirm(app: &mut App, op: Op, pod: Option<String>) {
    let id = open_dialog(app, op.clone(), pod);
    let step = Step::Check;
    app.op_requests.push(OpRequest { id, op, step });
}

// For what has no dry-run: `Enter` works as soon as the dialog was seen.
pub(super) fn open_ready(app: &mut App, op: Op) {
    open_dialog(app, op, None);
    if let Some(c) = &mut app.confirm {
        c.stage = Stage::Answered(Verdict {
            allowed: true,
            message: String::new(),
        });
    }
}

// For what cannot even be tried.
pub(super) fn open_refused(app: &mut App, op: Op, message: String) {
    let id = open_dialog(app, op, None);
    refuse(app, id, message);
}

fn open_dialog(app: &mut App, op: Op, pod: Option<String>) -> u64 {
    app.confirm_ids += 1;
    let id = app.confirm_ids;
    app.confirm = Some(Confirm {
        id,
        op,
        pod,
        consequence: None,
        stage: Stage::Asking,
        seen: false,
        needs_name: false,
        typed: String::new(),
        before: None,
        replica_sets: Ok(HashMap::new()),
        owner: None,
        plan: None,
        ports: None,
        edit: None,
    });
    id
}

// What the key acts on, or the sentence why not.
fn taken_by(act: Act, pod: &str, owner: Result<Owner, String>) -> Result<Target, String> {
    let verb = act.verb();
    let cannot = |kind: &str, name: &str| {
        format!("{pod} belongs to the {kind} {name}, which k8rs cannot {verb}")
    };
    match owner {
        Ok(Owner::Workload(target)) if act.fits(target.kind) => Ok(target),
        Ok(Owner::Workload(target)) => Err(cannot(&target.kind.kind(), &target.name)),
        Ok(Owner::Other { kind, name }) => Err(cannot(&kind, &name)),
        Ok(Owner::None) => Err(format!("{pod} belongs to nothing that k8rs can {verb}")),
        Err(why) => Err(format!("{pod}: owner unknown: {why}")),
    }
}

// Something of `read` is there. A key may wait for another one by now: keys and answers that arrive
// together are applied before `refresh_owner` sees either.
pub fn apply_wait(app: &mut App, read: &ReplicaSetRef) {
    let Some(wait) = app.owner_wait.as_ref().filter(|w| w.replica_set == *read) else {
        return;
    };
    let (act, pod) = (wait.act, wait.pod.clone());
    let target = match act {
        Act::Undo => undo_target(app, read, &pod),
        Act::Restart | Act::Scale | Act::Edit => {
            read_of(app, read).map(|owner| taken_by(act, &pod, owner))
        }
    };
    // The other half is still on its way, or `refresh_owner` asks for it.
    let Some(target) = target else {
        return;
    };
    app.owner_wait = None;
    app.status.take_if(|s| s.mark.is_none());
    match target {
        Ok(target) => open(app, act, target, Some(pod)),
        Err(why) => say(app, Mark::Error, &why),
    }
}

pub fn confirm_key(app: &mut App, code: KeyCode) {
    if code == KeyCode::Enter {
        return send(app);
    }
    if code == KeyCode::Esc {
        stop_drain(app);
    }
    let Some(c) = app.confirm.as_mut().filter(|c| !c.is_running()) else {
        return;
    };
    match code {
        code if c.ports.is_some() && code != KeyCode::Esc => port_key(c, code),
        KeyCode::Char('j' | 'k' | 'g' | 'G' | 'v' | 'm') | KeyCode::Down | KeyCode::Up
            if c.edit.is_some() =>
        {
            edit_key(app, code);
        }
        // Before the input was drawn a letter is dropped: `q` of a name typed early must not quit.
        KeyCode::Char(_) | KeyCode::Backspace if c.takes_letters() => {
            if c.has_input() && c.seen {
                type_name(&mut c.typed, code);
            }
        }
        KeyCode::Char('?') => app.help = true,
        // A failure is not closed unread; `Esc` on anything else only stops what was asked.
        KeyCode::Esc if c.can_cancel() || c.seen => {
            // Back to the number, unless there is no way on from here.
            app.scale.take_if(|_| !c.can_cancel());
            cancel_confirm(app);
        }
        _ => {}
    }
}

// The pod that is stopping is waited for; the task ends before the next one.
fn stop_drain(app: &mut App) {
    let Some(c) = &mut app.confirm else {
        return;
    };
    if let Stage::Draining { stopping, .. } = &mut c.stage
        && !std::mem::replace(stopping, true)
    {
        app.op_requests.push(OpRequest {
            id: c.id,
            op: c.op.clone(),
            step: Step::Stop,
        });
    }
}

fn send(app: &mut App) {
    let ready = app.confirm.as_ref().filter(|c| c.can_confirm() && c.seen);
    let before = ready.map(|c| pods_before(app, c));
    if let (Some(c), Some(before)) = (&mut app.confirm, before) {
        c.before = before;
        c.stage = Stage::Sending;
        app.op_requests.push(OpRequest {
            id: c.id,
            op: c.op.clone(),
            step: Step::Send,
        });
    }
}

// By `Esc`, and by leaving k8rs with the dialog open. What is being sent cannot be taken back.
pub fn cancel_confirm(app: &mut App) {
    let open = app.confirm.take_if(|c| !c.is_running());
    let cancelled = open.filter(Confirm::can_cancel);
    app.op_requests.extend(cancelled.map(|c| OpRequest {
        id: c.id,
        op: c.op,
        step: Step::Cancel,
    }));
}

// After every draw: keys that were typed ahead, or into a window too small for the dialog, must not
// confirm or close what nobody could read.
pub fn saw_confirm(app: &mut App, drawn: bool) {
    let shown = drawn && !app.help;
    if let Some(c) = &mut app.confirm {
        c.seen = shown && matches!(c.stage, Stage::Answered(_) | Stage::Ended(_));
    }
    if let Some(asked) = &mut app.forward_stop {
        asked.seen = shown;
    }
}

fn refuse(app: &mut App, id: u64, message: String) {
    if let Some(c) = app.confirm.as_mut().filter(|c| c.id == id) {
        c.seen = false;
        c.stage = Stage::Answered(Verdict {
            allowed: false,
            message,
        });
    }
}

fn checked(app: &mut App, id: u64, checked: Checked) {
    if let Some(c) = app.confirm.as_mut().filter(|c| c.id == id) {
        match &mut c.op {
            Op::RolloutRestart { told, .. } | Op::Suspend { told, .. } => {
                told.clone_from(&checked.consequence)
            }
            Op::RolloutUndo { to, .. } => *to = checked.undo.map(|to| *to),
            Op::ApproveCsr { approval, .. } => *approval = checked.approval,
            Op::RunNow { run, .. } => *run = checked.run,
            Op::Scale { disks_go, .. } => *disks_go = checked.needs_name,
            Op::DeletePod { gone, .. } => *gone = checked.owner == Some(Owner::None),
            _ => {}
        }
        c.consequence = checked.consequence;
        c.needs_name = checked.needs_name;
        c.replica_sets = checked.replica_sets;
        c.owner = checked.owner;
        c.plan = checked.plan.map(|plan| *plan);
        if let Some(edit) = &mut c.edit {
            edit.changes = checked.changes;
        }
        c.stage = Stage::Answered(checked.verdict);
    }
}

pub fn apply_op(app: &mut App, id: u64, answer: OpAnswer) {
    match answer {
        OpAnswer::Checked(Ok(answer)) => checked(app, id, answer),
        OpAnswer::Sent(Ok(outcome)) if outcome.ok => done(app, id, &outcome),
        OpAnswer::Sent(Ok(outcome)) => refuse(app, id, outcome.message),
        OpAnswer::NotDrained(plan, outcome) => {
            if let Some(c) = app.confirm.as_mut().filter(|c| c.id == id) {
                c.plan = Some(plan);
            }
            refuse(app, id, outcome.message);
        }
        OpAnswer::Checked(Err(why)) | OpAnswer::Sent(Err(why)) => {
            refuse(app, id, format!("{NOT_LOGGED}\n{why}"));
        }
        OpAnswer::Refused(logged) => refuse(app, id, writes_off(logged)),
        OpAnswer::Draining(at) => {
            if let Some(c) = app.confirm.as_mut().filter(|c| c.id == id) {
                let stopping = matches!(c.stage, Stage::Draining { stopping: true, .. });
                c.stage = Stage::Draining { at, stopping };
            }
        }
        OpAnswer::Drained(drained) => {
            if let Some(c) = app.confirm.as_mut().filter(|c| c.id == id) {
                c.seen = false;
                c.stage = Stage::Ended(drained);
            }
        }
        OpAnswer::Cancelled(Ok(())) => {}
        OpAnswer::Cancelled(Err(why)) => {
            let text = format!("The audit log has no line for the cancel: {why}");
            say(app, Mark::Warn, &text);
        }
    }
}

pub fn writes_off(logged: Result<(), String>) -> String {
    let lost = |why| format!("{WRITES_OFF}\nThe audit log has no line for this: {why}");
    logged.map_or_else(lost, |()| WRITES_OFF.into())
}

// What follows the first line of the message is that its audit line is missing.
fn done(app: &mut App, id: u64, outcome: &Outcome) {
    let Some(c) = app.confirm.take_if(|c| c.id == id) else {
        return;
    };
    app.scale = None;
    // The version that was left. A read would come before Kubernetes has numbered them anew.
    if let (Op::RolloutUndo { .. }, Some(read)) = (&c.op, &mut app.owner) {
        read.standing = Some(Ok(Standing::Older));
    }
    forward_opened(app, id, &c.op);
    let text = c.op.accepted();
    match outcome.message.split_once('\n') {
        None => say(app, Mark::Ok, &text),
        Some((_, more)) => say(app, Mark::Warn, &two_sentences(&text, more)),
    }
    follow(app, c, text, outcome.template);
}
// --- END FEATURE: confirm-write ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::guard::give_ops;
    use crate::app::{
        Tab, apply_kind, apply_owner, apply_pods, handle_key, refresh_owner, reset_for_context,
    };
    use crate::cronjob::JobRun;
    use crate::k8s::MAX_ERROR_CHARS;
    use crate::k8s::{CronJobRow, DeploymentRow, KindUpdate, row_of};
    use crate::marks::Marks;
    use crate::owner::Standing;
    use crate::theme::{Flavour, theme};
    use k8s_openapi::api::core::v1::Pod;
    use k8s_openapi::serde_json::{Value, from_value, json};
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers};

    fn press(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn row(name: &str) -> TableRow {
        TableRow {
            namespace: Some("lab".into()),
            name: name.into(),
            uid: Some(format!("u-{name}")),
            ..TableRow::default()
        }
    }

    fn target(kind: Workload, name: &str) -> Target {
        Target {
            kind,
            namespace: "lab".into(),
            name: name.into(),
            uid: format!("u-{name}"),
        }
    }

    fn app(tab: Tab) -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        a.tab = tab;
        give_ops(&mut a);
        a
    }

    // Resources, on the Deployment lab/web.
    fn on_web() -> App {
        let mut a = app(Tab::Resources);
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Listed(vec![row("web")]));
        a
    }

    fn pod(name: &str, api: &str, kind: &str, owner: &str) -> Pod {
        from_value(
            json!({"metadata": {"name": name, "namespace": "lab", "ownerReferences": [
            {"apiVersion": api, "kind": kind, "name": owner, "uid": format!("u-{owner}"),
             "controller": true}]}}),
        )
        .unwrap()
    }

    fn on_pod(pod: Pod) -> App {
        let mut a = app(Tab::Pods);
        apply_pods(&mut a, KindUpdate::Listed(vec![pod]));
        a
    }

    fn behind() -> App {
        on_pod(pod("web-1-x", "apps/v1", "ReplicaSet", "web-1"))
    }

    fn steps(a: &mut App) -> Vec<Step> {
        std::mem::take(&mut a.op_requests)
            .into_iter()
            .map(|r| r.step)
            .collect()
    }

    fn passed(allowed: bool) -> OpAnswer {
        OpAnswer::Checked(Ok(Checked {
            approval: None,
            run: None,
            changes: None,
            owner: None,
            undo: None,
            replica_sets: Ok(HashMap::new()),
            consequence: Some("c".into()),
            needs_name: false,
            plan: None,
            verdict: Verdict {
                allowed,
                message: "m".into(),
            },
        }))
    }

    fn sent(ok: bool, message: &str) -> OpAnswer {
        OpAnswer::Sent(Ok(Outcome {
            ok,
            template: None,
            message: message.into(),
        }))
    }

    // On lab/web with the dry-run accepted.
    fn accepted() -> App {
        let mut a = on_web();
        press(&mut a, KeyCode::Char('t'));
        assert_eq!(steps(&mut a), [Step::Check]);
        apply_op(&mut a, 1, passed(true));
        saw_confirm(&mut a, true);
        a
    }

    #[test]
    fn esc_does_not_close_a_failure_before_it_was_on_the_screen() {
        let mut a = accepted();
        press(&mut a, KeyCode::Enter);
        apply_op(&mut a, 1, sent(false, "Not done."));
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_some(), "typed before the failure was drawn");
        saw_confirm(&mut a, false);
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_some(), "the window is too small to read it");
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_none());
        assert_eq!(steps(&mut a), [Step::Send]);
    }

    #[test]
    fn a_restart_is_sent_with_the_sentence_that_was_on_the_screen() {
        let mut a = accepted();
        press(&mut a, KeyCode::Enter);
        let told = Some("c".to_owned());
        assert!(
            matches!(&a.op_requests[0].op, Op::RolloutRestart { told: t, .. } if *t == told),
            "{:?}",
            a.op_requests
        );
    }

    #[test]
    fn enter_works_only_on_a_dialog_that_was_on_the_screen() {
        let mut a = on_web();
        press(&mut a, KeyCode::Char('t'));
        saw_confirm(&mut a, true);
        apply_op(&mut a, 1, passed(true));
        steps(&mut a);
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [], "typed ahead of the answer");
        saw_confirm(&mut a, false);
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [], "the window is too small");
        press(&mut a, KeyCode::Char('?'));
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [], "the help was over it");
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [Step::Send]);
    }

    #[test]
    fn t_does_nothing_on_rows_that_an_error_hides() {
        let mut a = on_web();
        let failure = crate::k8s::Failure::from_error(&anyhow::anyhow!("refused"));
        a.resources.error = Some(failure);
        assert!(!a.resources.rows.is_empty() && !offers_restart(&a));
        press(&mut a, KeyCode::Char('t'));
        assert!(a.confirm.is_none());
    }

    #[test]
    fn t_does_nothing_while_the_rows_are_not_on_the_screen_yet() {
        for clash in [false, true] {
            let mut a = on_web();
            a.name_clash = clash;
            a.overview = None;
            assert!(!offers_restart(&a));
            press(&mut a, KeyCode::Char('t'));
            assert!(a.confirm.is_none() && a.status.is_none());
        }
    }

    fn status(a: &App) -> Option<(Option<Mark>, &str)> {
        a.status.as_ref().map(|s| (s.mark, s.text.as_str()))
    }

    #[test]
    fn t_on_a_workload_asks_for_a_dry_run_of_exactly_that_object() {
        for (kind, workload) in [
            (KindId::Deployment, Workload::Deployment),
            (KindId::StatefulSet, Workload::StatefulSet),
            (KindId::DaemonSet, Workload::DaemonSet),
        ] {
            let mut a = on_web();
            a.resources.kind = kind;
            assert!(offers_restart(&a));
            press(&mut a, KeyCode::Char('t'));
            let op = Op::restart(target(workload, "web"));
            let step = Step::Check;
            assert_eq!(a.op_requests, [OpRequest { id: 1, op, step }]);
            assert!(a.confirm.as_ref().is_some_and(|c| c.pod.is_none()));
        }
        let mut a = on_web();
        a.resources.kind = KindId::Job;
        press(&mut a, KeyCode::Char('t'));
        assert!(a.confirm.is_none() && !offers_restart(&a));
        let mut a = on_web();
        a.resources.rows.clear();
        press(&mut a, KeyCode::Char('t'));
        assert!(a.confirm.is_none(), "no row, no target");
    }

    #[test]
    fn a_watch_event_does_not_change_the_target_of_an_open_dialog() {
        let mut a = accepted();
        let id = a.resources.id;
        let mut anew = row("web");
        anew.uid = Some("u-new".into());
        apply_kind(&mut a, id, KindUpdate::Applied(anew));
        apply_kind(&mut a, id, KindUpdate::Applied(row("a-first")));
        apply_kind(&mut a, id, KindUpdate::Deleted(row("web")));
        press(&mut a, KeyCode::Enter);
        let request = &a.op_requests[0];
        assert_eq!(request.step, Step::Send);
        assert_eq!(
            *request.op.workload().unwrap(),
            target(Workload::Deployment, "web")
        );
    }

    #[test]
    fn enter_sends_once_and_only_after_an_accepted_dry_run() {
        let mut a = on_web();
        press(&mut a, KeyCode::Char('t'));
        steps(&mut a);
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [], "still asking");
        apply_op(&mut a, 1, passed(false));
        saw_confirm(&mut a, true);
        assert!(!a.confirm.as_ref().unwrap().can_confirm());
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [], "rejected");
        press(&mut a, KeyCode::Esc);
        assert_eq!(steps(&mut a), [], "nothing is left to cancel");
        assert!(a.confirm.is_none());

        let mut a = accepted();
        for code in [KeyCode::Enter, KeyCode::Enter, KeyCode::Esc] {
            press(&mut a, code);
        }
        "q?t1x"
            .chars()
            .for_each(|c| press(&mut a, KeyCode::Char(c)));
        assert_eq!(steps(&mut a), [Step::Send]);
        assert!(!a.quit && !a.help && a.tab == Tab::Resources);
        assert_eq!(a.confirm.as_ref().unwrap().stage, Stage::Sending);
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        handle_key(&mut a, ctrl_c);
        assert!(a.quit);
    }

    #[test]
    fn a_name_that_has_to_be_typed_unlocks_only_when_it_is_exact() {
        let mut a = accepted();
        let c = a.confirm.as_mut().unwrap();
        c.needs_name = true;
        for (typed, opens) in [("", false), ("we", false), ("webs", false), ("web", true)] {
            c.typed = typed.into();
            assert_eq!(c.can_confirm(), opens, "{typed}");
        }
    }

    #[test]
    fn esc_makes_no_call_and_leaves_a_cancelled_line() {
        let mut a = accepted();
        press(&mut a, KeyCode::Esc);
        assert_eq!(steps(&mut a), [Step::Cancel]);
        assert!(a.confirm.is_none());
        press(&mut a, KeyCode::Char('t'));
        press(&mut a, KeyCode::Esc);
        assert_eq!(steps(&mut a), [Step::Check, Step::Cancel], "while asking");
        apply_op(&mut a, 2, passed(true));
        assert!(a.confirm.is_none(), "a late answer opens nothing");
        apply_op(&mut a, 2, OpAnswer::Cancelled(Err("disk full".into())));
        let says = "The audit log has no line for the cancel: disk full";
        assert_eq!(status(&a), Some((Some(Mark::Warn), says)));
    }

    #[test]
    fn an_answer_to_an_older_dialog_is_dropped() {
        let mut a = accepted();
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Char('t'));
        apply_op(&mut a, 1, passed(true));
        assert_eq!(a.confirm.as_ref().unwrap().stage, Stage::Asking);
        apply_op(&mut a, 2, passed(true));
        assert!(a.confirm.as_ref().unwrap().can_confirm());
    }

    #[test]
    fn a_done_write_closes_the_dialog_and_its_line_goes_with_the_next_key() {
        let mut a = accepted();
        press(&mut a, KeyCode::Enter);
        apply_op(&mut a, 1, sent(true, "Done."));
        assert!(a.confirm.is_none());
        let done = "lab/web: restart accepted";
        assert_eq!(status(&a), Some((Some(Mark::Ok), done)));
        saw_status(&mut a, true);
        press(&mut a, KeyCode::Char('j'));
        assert!(a.status.is_none());

        let mut a = accepted();
        press(&mut a, KeyCode::Enter);
        apply_op(&mut a, 1, sent(true, "Done.\nThe audit log has no line."));
        let says = "lab/web: restart accepted. The audit log has no line.";
        assert_eq!(status(&a), Some((Some(Mark::Warn), says)));
    }

    #[test]
    fn a_key_that_comes_with_the_answer_does_not_clear_its_line() {
        let done = Some((Some(Mark::Ok), "lab/web: restart accepted"));
        for code in [KeyCode::Char('j'), KeyCode::Esc, KeyCode::Char('?')] {
            let mut a = accepted();
            press(&mut a, KeyCode::Enter);
            apply_op(&mut a, 1, sent(true, "Done."));
            press(&mut a, code);
            assert_eq!(status(&a), done, "{code:?} before the line was drawn");
            saw_status(&mut a, false);
            press(&mut a, code);
            assert_eq!(status(&a), done, "{code:?} in a window that is too small");
            saw_status(&mut a, true);
            press(&mut a, code);
            assert_eq!(status(&a), None, "{code:?} after it was drawn");
        }
    }

    #[test]
    fn waiting_for_an_owner_does_not_replace_a_line_nobody_saw() {
        let lost = "The audit log has no line for the cancel: disk full";
        let lost = Some((Some(Mark::Warn), lost));
        let cancel_failed = || OpAnswer::Cancelled(Err("disk full".into()));
        let web = || Ok(Owner::Workload(target(Workload::Deployment, "web")));

        let mut a = behind();
        apply_op(&mut a, 1, cancel_failed());
        press(&mut a, KeyCode::Char('t'));
        assert!(a.owner_wait.is_some());
        assert_eq!(status(&a), lost, "t was pressed before the line was drawn");

        let mut a = behind();
        press(&mut a, KeyCode::Char('t'));
        apply_op(&mut a, 1, cancel_failed());
        answer(&mut a, web());
        assert!(a.confirm.is_some());
        assert_eq!(status(&a), lost, "the owner came with the line");
    }

    #[test]
    fn an_owner_answer_does_not_clear_a_line_that_was_only_just_drawn() {
        let mut a = behind();
        press(&mut a, KeyCode::Char('t'));
        apply_op(&mut a, 1, OpAnswer::Cancelled(Err("disk full".into())));
        saw_status(&mut a, true);
        answer(
            &mut a,
            Ok(Owner::Workload(target(Workload::Deployment, "web"))),
        );
        let says = "The audit log has no line for the cancel: disk full";
        assert_eq!(status(&a), Some((Some(Mark::Warn), says)), "no key yet");
    }

    #[test]
    fn two_lines_that_come_together_are_both_said() {
        let mut a = behind();
        press(&mut a, KeyCode::Char('t'));
        apply_op(&mut a, 1, OpAnswer::Cancelled(Err("disk full".into())));
        answer(&mut a, Err("not allowed (403)".into()));
        let says = "The audit log has no line for the cancel: disk full. \
                    web-1-x: owner unknown: not allowed (403)";
        assert_eq!(status(&a), Some((Some(Mark::Error), says)));

        let mut a = accepted();
        press(&mut a, KeyCode::Enter);
        apply_op(&mut a, 7, OpAnswer::Cancelled(Err("disk full".into())));
        apply_op(&mut a, 1, sent(true, "Done."));
        let says = "The audit log has no line for the cancel: disk full. \
                    lab/web: restart accepted";
        let warn = Some((Some(Mark::Warn), says));
        assert_eq!(status(&a), warn, "a ✓ must not hide the warning");
    }

    #[test]
    fn a_failed_write_stays_open_with_its_reason_and_cannot_be_sent_again() {
        let shown = |a: &App| match &a.confirm.as_ref().unwrap().stage {
            Stage::Answered(v) => v.message.clone(),
            other => format!("{other:?}"),
        };
        let audit = "Not sent: the audit log cannot be written.\ndisk full";
        for (answer, says) in [
            (sent(false, "Not done.\nquota"), "Not done.\nquota"),
            (OpAnswer::Sent(Err("disk full".into())), audit),
        ] {
            let mut a = accepted();
            press(&mut a, KeyCode::Enter);
            steps(&mut a);
            apply_op(&mut a, 1, answer);
            assert_eq!(shown(&a), says);
            saw_confirm(&mut a, true);
            press(&mut a, KeyCode::Enter);
            press(&mut a, KeyCode::Esc);
            assert_eq!(steps(&mut a), []);
            assert!(a.confirm.is_none());
        }
        let mut a = on_web();
        press(&mut a, KeyCode::Char('t'));
        apply_op(&mut a, 1, OpAnswer::Checked(Err("disk full".into())));
        assert_eq!(shown(&a), audit);
        apply_op(&mut a, 1, OpAnswer::Refused(Ok(())));
        assert_eq!(shown(&a), "Not sent: writes are off in this context now.");
    }

    #[test]
    fn help_and_quit_work_in_a_dialog_and_esc_closes_the_help_first() {
        let mut a = accepted();
        press(&mut a, KeyCode::Char('?'));
        assert!(a.help);
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [], "not through the help");
        press(&mut a, KeyCode::Esc);
        assert!(!a.help && a.confirm.is_some());
        press(&mut a, KeyCode::Char('q'));
        assert!(a.quit);
        cancel_confirm(&mut a);
        assert_eq!(steps(&mut a), [Step::Cancel]);
    }

    #[test]
    fn leaving_the_context_drops_the_dialog_the_status_and_the_waiting() {
        let mut a = accepted();
        reset_for_context(&mut a, "other".into());
        assert!(a.confirm.is_none() && a.op_requests.is_empty());
        assert_eq!(a.confirm_ids, 1, "an old answer must stay old");
        let mut a = behind();
        press(&mut a, KeyCode::Char('t'));
        assert!(a.owner_wait.is_some() && a.status.is_some());
        reset_for_context(&mut a, "other".into());
        assert!(a.owner_wait.is_none() && a.status.is_none());
    }

    #[test]
    fn under_read_only_t_does_nothing_and_on_a_name_clash_it_says_why() {
        let mut a = on_web();
        a.read_only = true;
        a.name_clash = true;
        press(&mut a, KeyCode::Char('t'));
        assert!(a.confirm.is_none() && a.status.is_none() && !offers_restart(&a));
        a.read_only = false;
        press(&mut a, KeyCode::Char('t'));
        assert!(a.confirm.is_none() && !offers_restart(&a));
        let says = "Writes are off: two kubeconfig files use the same name (x shows which)";
        assert_eq!(status(&a), Some((Some(Mark::Error), says)));
    }

    #[test]
    fn in_a_protected_context_t_asks_for_the_name_and_then_has_to_be_pressed_again() {
        let mut a = behind();
        a.marks = Marks::of(&["dev"]);
        press(&mut a, KeyCode::Enter);
        assert!(offers_restart(&a));
        press(&mut a, KeyCode::Char('t'));
        assert!(a.name_prompt.is_some() && a.confirm.is_none() && a.owner_wait.is_none());
        "dev".chars().for_each(|c| press(&mut a, KeyCode::Char(c)));
        press(&mut a, KeyCode::Enter);
        assert!(a.writes_on && a.confirm.is_none() && a.detail);
        press(&mut a, KeyCode::Char('t'));
        assert!(a.owner_wait.is_some());
    }

    #[test]
    fn t_on_a_pod_restarts_its_owner_and_names_the_pod() {
        for popup in [false, true] {
            let mut a = on_pod(pod("db-0", "apps/v1", "StatefulSet", "db"));
            if popup {
                press(&mut a, KeyCode::Enter);
            }
            press(&mut a, KeyCode::Char('t'));
            let c = a.confirm.as_ref().unwrap();
            assert_eq!(
                *c.op.workload().unwrap(),
                target(Workload::StatefulSet, "db")
            );
            assert_eq!(c.pod.as_deref(), Some("db-0"));
            press(&mut a, KeyCode::Esc);
            assert_eq!(a.detail, popup, "back to where it was opened");
        }
        let mut a = on_pod(pod("j-x", "batch/v1", "Job", "j"));
        press(&mut a, KeyCode::Char('t'));
        assert!(a.confirm.is_none() && a.owner_wait.is_none() && !offers_restart(&a));
    }

    fn answer(a: &mut App, owner: Result<Owner, String>) {
        refresh_owner(a);
        let request = a.owner_request.take().unwrap();
        assert_eq!(request.replica_set.name, "web-1");
        apply_owner(a, request.id, owner);
        refresh_owner(a);
    }

    #[test]
    fn t_on_a_row_reads_the_replicaset_and_the_dialog_opens_with_the_answer() {
        let mut a = behind();
        assert!(offers_restart(&a));
        press(&mut a, KeyCode::Char('t'));
        let says = "web-1-x: reading what it belongs to…";
        assert_eq!(status(&a), Some((None, says)));
        let web = Owner::Workload(target(Workload::Deployment, "web"));
        answer(&mut a, Ok(web));
        let c = a.confirm.as_ref().unwrap();
        assert_eq!(
            *c.op.workload().unwrap(),
            target(Workload::Deployment, "web")
        );
        assert_eq!(c.pod.as_deref(), Some("web-1-x"));
        assert!(a.status.is_none() && a.owner_wait.is_none() && a.owner.is_none());
    }

    #[test]
    fn a_pod_whose_owner_cannot_be_restarted_or_read_says_so() {
        let other = Owner::Other {
            kind: "ReplicaSet".into(),
            name: "web-1".into(),
        };
        let cases = [
            (
                Ok(other),
                "web-1-x belongs to the ReplicaSet web-1, which k8rs cannot restart",
            ),
            (
                Err("you may not get replicasets (403)".to_owned()),
                "web-1-x: owner unknown: you may not get replicasets (403)",
            ),
        ];
        for (owner, says) in cases {
            let mut a = behind();
            press(&mut a, KeyCode::Char('t'));
            answer(&mut a, owner);
            assert!(a.confirm.is_none());
            assert_eq!(status(&a), Some((Some(Mark::Error), says)));
        }
    }

    #[test]
    fn an_older_read_never_answers_for_the_pod_t_was_pressed_on() {
        let mut a = behind();
        apply_pods(
            &mut a,
            KindUpdate::Applied(pod("web-2-x", "apps/v1", "ReplicaSet", "web-2")),
        );
        press(&mut a, KeyCode::Char('t'));
        refresh_owner(&mut a);
        let old = a.owner_request.take().unwrap().id;
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Char('t'));
        let first = Owner::Workload(target(Workload::Deployment, "first"));
        apply_owner(&mut a, old, Ok(first));
        assert!(a.confirm.is_none(), "the answer is of web-1");
        assert_eq!(a.owner_wait.as_ref().unwrap().pod, "web-2-x");
    }

    #[test]
    fn any_key_stops_the_waiting_so_no_dialog_opens_over_something_else() {
        let mut a = behind();
        press(&mut a, KeyCode::Char('t'));
        refresh_owner(&mut a);
        let id = a.owner_request.take().unwrap().id;
        press(&mut a, KeyCode::Char('/'));
        assert!(a.owner_wait.is_none() && a.status.is_none());
        refresh_owner(&mut a);
        let web = Owner::Workload(target(Workload::Deployment, "web"));
        apply_owner(&mut a, id, Ok(web));
        assert!(a.confirm.is_none() && a.owner.is_none());
    }

    // Pods, on lab/web-1-x of the Deployment web, which runs alone.
    fn on_running_pod() -> App {
        let mut p = pod("web-1-x", "apps/v1", "ReplicaSet", "web-1");
        p.metadata.uid = Some("u-x".into());
        p.status = from_value(json!({"phase": "Running",
            "conditions": [{"type": "Ready", "status": "True"}]}))
        .unwrap();
        on_pod(p)
    }

    #[test]
    fn delete_acts_on_the_pod_a_label_filter_left_on_screen() {
        for detail in [false, true] {
            let mut a = app(Tab::Pods);
            let all = ["api", "db", "web"].map(|name| {
                let mut p = pod(name, "apps/v1", "ReplicaSet", name);
                p.metadata.uid = Some(format!("pod-{name}"));
                p.metadata.labels = Some([("app".to_owned(), name.to_owned())].into());
                p
            });
            apply_pods(&mut a, KindUpdate::Listed(all.into()));
            press(&mut a, KeyCode::Char('/'));
            for c in "app=web".chars() {
                press(&mut a, KeyCode::Char(c));
            }
            press(&mut a, KeyCode::Enter);
            if detail {
                press(&mut a, KeyCode::Enter);
            }
            press(&mut a, KeyCode::Delete);
            let asked = a.confirm.map(|c| c.op.object().name.to_owned());
            assert_eq!(asked.as_deref(), Some("web"), "popup {detail}");
        }
    }

    #[test]
    fn restart_acts_on_the_workload_a_label_filter_left_on_screen() {
        let mut a = app(Tab::Resources);
        let rows = ["api", "db", "web"].map(|name| {
            let object = json!({"metadata": {"name": name, "namespace": "lab",
                "uid": format!("u-{name}"), "labels": {"app": name}}});
            row_of::<DeploymentRow>(&from_value(object).unwrap())
        });
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Listed(rows.into()));
        press(&mut a, KeyCode::Char('/'));
        for c in "app=web".chars() {
            press(&mut a, KeyCode::Char(c));
        }
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('t'));
        let asked = a.confirm.map(|c| c.op.object().name.to_owned());
        assert_eq!(asked.as_deref(), Some("web"));
    }

    #[test]
    fn delete_acts_on_the_highlighted_pod_of_a_sorted_list() {
        for detail in [false, true] {
            let mut a = app(Tab::Pods);
            let all = [("api", 0), ("db", 7), ("web", 3)].map(|(name, restarts)| {
                let mut p = pod(name, "apps/v1", "ReplicaSet", name);
                p.metadata.uid = Some(format!("pod-{name}"));
                p.status = from_value(json!({"phase": "Running", "containerStatuses": [{
                    "name": "c", "image": "", "imageID": "", "ready": true,
                    "restartCount": restarts}]}))
                .unwrap();
                p
            });
            apply_pods(&mut a, KindUpdate::Listed(all.into()));
            press(&mut a, KeyCode::Char('b'));
            if detail {
                press(&mut a, KeyCode::Enter);
            }
            press(&mut a, KeyCode::Delete);
            let asked = a.confirm.map(|c| c.op.object().name.to_owned());
            assert_eq!(asked.as_deref(), Some("db"), "popup {detail}");
        }
    }

    fn can_delete() -> OpAnswer {
        OpAnswer::Checked(Ok(Checked {
            approval: None,
            run: None,
            changes: None,
            plan: None,
            undo: None,
            owner: Some(Owner::Workload(target(Workload::Deployment, "web"))),
            replica_sets: Ok(HashMap::new()),
            consequence: Some("c".into()),
            needs_name: true,
            verdict: Verdict {
                allowed: true,
                message: "m".into(),
            },
        }))
    }

    // The dialog of a deletion, with the dry-run accepted and drawn.
    fn deleting() -> App {
        let mut a = on_running_pod();
        press(&mut a, KeyCode::Delete);
        assert_eq!(steps(&mut a), [Step::Check]);
        apply_op(&mut a, 1, can_delete());
        saw_confirm(&mut a, true);
        a
    }

    fn type_text(a: &mut App, text: &str) {
        text.chars().for_each(|c| press(a, KeyCode::Char(c)));
    }

    #[test]
    fn a_name_typed_while_the_dry_run_is_asked_does_nothing() {
        for drain in [false, true] {
            let mut p = pod("queue-1-x", "apps/v1", "ReplicaSet", "queue-1");
            p.metadata.uid = Some("u-q".into());
            let mut a = on_pod(p);
            press(&mut a, KeyCode::Delete);
            if drain {
                a.confirm.as_mut().unwrap().op = Op::Drain {
                    node: "queue-1-x".into(),
                    uid: "u-q".into(),
                };
            }
            assert_eq!(steps(&mut a), [Step::Check]);
            for seen in [false, true] {
                saw_confirm(&mut a, seen);
                type_text(&mut a, "queue-1-x?");
                assert!(!a.quit, "the q of a name typed early quit k8rs");
                assert!(!a.help, "the ? opened the help");
                assert_eq!(a.confirm.as_ref().unwrap().typed, "");
            }
            press(&mut a, KeyCode::Esc);
            assert!(a.confirm.is_none(), "Esc did not cancel");
            assert_eq!(steps(&mut a), [Step::Cancel]);
        }
    }

    #[test]
    fn delete_asks_about_the_pod_itself_from_the_row_and_from_its_popup() {
        for popup in [false, true] {
            let mut a = on_running_pod();
            if popup {
                press(&mut a, KeyCode::Enter);
            }
            assert!(offers_delete(&a));
            press(&mut a, KeyCode::Delete);
            let op = Op::DeletePod {
                namespace: "lab".into(),
                name: "web-1-x".into(),
                uid: "u-x".into(),
                gone: false,
            };
            let step = Step::Check;
            assert_eq!(a.op_requests, [OpRequest { id: 1, op, step }]);
            assert!(a.owner_wait.is_none(), "no wait for the ReplicaSet");
            press(&mut a, KeyCode::Esc);
            assert_eq!(a.detail, popup);
        }
    }

    #[test]
    fn delete_works_on_a_problem_that_has_a_pod_and_nowhere_else() {
        use crate::rules::{Kind, Problems};
        for (kind, opens) in [(Kind::Pod, true), (Kind::Job, false), (Kind::Node, false)] {
            let mut a = on_running_pod();
            a.tab = Tab::Problems;
            a.problems = Problems::default();
            a.problems.findings = vec![crate::rules::Finding {
                severity: crate::rules::Severity::Error,
                kind,
                namespace: Some("lab".into()),
                name: "web-1-x".into(),
                container: None,
                status: String::new(),
                why: String::new(),
                commands: vec![],
            }];
            assert_eq!(offers_delete(&a), opens, "{kind:?}");
            press(&mut a, KeyCode::Delete);
            assert_eq!(a.confirm.is_some(), opens, "{kind:?}");
        }
        let mut a = on_web();
        press(&mut a, KeyCode::Delete);
        assert!(a.confirm.is_none() && !offers_delete(&a), "a Deployment");
    }

    fn on_problem(pod: Pod) -> App {
        use crate::rules::{Finding, Kind, Problems, Severity};
        let name = pod.metadata.name.clone().unwrap();
        let mut a = on_pod(pod);
        a.tab = Tab::Problems;
        a.problems = Problems::default();
        a.problems.findings = vec![Finding {
            severity: Severity::Error,
            kind: Kind::Pod,
            namespace: Some("lab".into()),
            name,
            container: None,
            status: String::new(),
            why: String::new(),
            commands: vec![],
        }];
        a
    }

    fn failing() -> App {
        on_problem(pod("web-1-x", "apps/v1", "ReplicaSet", "web-1"))
    }

    fn answer_standing(a: &mut App, owner: Owner, standing: Result<Standing, String>) {
        refresh_owner(a);
        let request = a.owner_request.take().expect("a read");
        assert!(request.wants_standing);
        crate::app::apply_standing(a, request.id, standing);
        assert!(a.confirm.is_none(), "the owner is not there yet");
        apply_owner(a, request.id, Ok(owner));
    }

    fn newest(older: bool) -> Standing {
        let before = older.then(|| Version {
            revision: 1,
            image: Some("busybox:1".into()),
        });
        let revision = 2;
        Standing::Newest { revision, before }
    }

    fn undo_of_pod(to: Option<crate::undo::GoBack>) -> Op {
        let target = target(Workload::Deployment, "web");
        let pod = Some(FailingPod {
            name: "web-1-x".into(),
            replica_set: "u-web-1".into(),
        });
        Op::RolloutUndo { target, pod, to }
    }

    fn undo_of_web() -> Op {
        let target = target(Workload::Deployment, "web");
        Op::RolloutUndo {
            target,
            pod: None,
            to: None,
        }
    }

    #[test]
    fn u_goes_back_on_a_deployment_and_on_no_other_kind() {
        for (kind, opens) in [
            (KindId::Deployment, true),
            (KindId::StatefulSet, false),
            (KindId::DaemonSet, false),
            (KindId::Service, false),
        ] {
            let mut a = on_web();
            a.resources.kind = kind;
            assert_eq!(offers_undo(&a), opens, "{kind:?}");
            press(&mut a, KeyCode::Char('u'));
            let asked = a.op_requests.first().map(|r| (&r.op, r.step));
            assert_eq!(asked, opens.then_some((&undo_of_web(), Step::Check)));
        }
        let mut a = on_web();
        a.read_only = true;
        press(&mut a, KeyCode::Char('u'));
        assert!(a.confirm.is_none() && !offers_undo(&a));
    }

    #[test]
    fn u_in_the_popup_of_a_problem_works_only_on_the_newest_version_with_one_before() {
        let web = || Owner::Workload(target(Workload::Deployment, "web"));
        let other = Owner::Other {
            kind: "Rollout".into(),
            name: "web".into(),
        };
        for (owner, standing, opens) in [
            (web(), Ok(newest(true)), true),
            (web(), Ok(Standing::Older), false),
            (web(), Ok(newest(false)), false),
            (web(), Err("no".to_owned()), false),
            (other, Ok(newest(true)), false),
        ] {
            let mut a = failing();
            press(&mut a, KeyCode::Enter);
            assert!(a.detail && !offers_undo(&a), "not known yet");
            answer_standing(&mut a, owner.clone(), standing.clone());
            assert_eq!(offers_undo(&a), opens, "{owner:?} {standing:?}");
            press(&mut a, KeyCode::Char('u'));
            assert_eq!(a.confirm.is_some(), opens, "{owner:?} {standing:?}");
            assert_eq!(a.status.is_some(), !opens, "it says why not");
            if opens {
                assert_eq!(a.op_requests[0].op, undo_of_pod(None));
                assert_eq!(undo_offer(&a).map(|b| b.revision), Some(1));
                assert_eq!(a.confirm.unwrap().pod.as_deref(), Some("web-1-x"));
            }
        }
    }

    #[test]
    fn u_on_the_row_of_a_problem_reads_first_and_then_opens_or_says_why_not() {
        let web = || Owner::Workload(target(Workload::Deployment, "web"));
        for (standing, says) in [
            (Ok(newest(true)), None),
            (
                Ok(Standing::Older),
                Some(
                    "web-1-x is not of the newest version of lab/web, so going back would not \
                     help it.",
                ),
            ),
            (
                Ok(newest(false)),
                Some("lab/web has no previous version to go back to."),
            ),
            (
                Err("you may not list replicasets (403)".to_owned()),
                Some("web-1-x: version unknown: you may not list replicasets (403)"),
            ),
        ] {
            let mut a = failing();
            press(&mut a, KeyCode::Char('u'));
            assert_eq!(
                status(&a),
                Some((None, "web-1-x: reading what it belongs to…"))
            );
            answer_standing(&mut a, web(), standing);
            assert_eq!(a.confirm.is_some(), says.is_none());
            assert_eq!(status(&a), says.map(|text| (Some(Mark::Error), text)));
            assert!(a.owner_wait.is_none());
        }
    }

    #[test]
    fn u_does_nothing_where_going_back_is_not_offered() {
        let direct = |kind| on_problem(pod("db-0", "apps/v1", kind, "db"));
        let mut running = behind();
        press(&mut running, KeyCode::Enter);
        refresh_owner(&mut running);
        assert!(!running.owner_request.as_ref().unwrap().wants_standing);
        for mut a in [
            direct("StatefulSet"),
            direct("DaemonSet"),
            behind(),
            running,
        ] {
            assert!(!offers_undo(&a));
            press(&mut a, KeyCode::Char('u'));
            assert!(a.confirm.is_none() && a.owner_wait.is_none() && a.status.is_none());
        }
    }

    #[test]
    fn an_undo_keeps_what_the_check_told_and_is_said_once_it_is_done() {
        use crate::undo::GoBack;
        let mut a = failing();
        press(&mut a, KeyCode::Enter);
        let web = Owner::Workload(target(Workload::Deployment, "web"));
        answer_standing(&mut a, web, Ok(newest(true)));
        press(&mut a, KeyCode::Char('u'));
        let to = GoBack {
            revision: 1,
            replica_set: "web-0".into(),
            text: "c".into(),
            images: vec![],
            content: 0,
        };
        let OpAnswer::Checked(Ok(checked)) = passed(true) else {
            unreachable!()
        };
        let undo = Some(Box::new(to.clone()));
        apply_op(
            &mut a,
            1,
            OpAnswer::Checked(Ok(Checked { undo, ..checked })),
        );
        saw_confirm(&mut a, true);
        steps(&mut a);
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.op_requests[0].op, undo_of_pod(Some(to)));
        apply_op(&mut a, 1, sent(true, "Done."));
        let says = "lab/web goes back to revision 1";
        assert_eq!(status(&a), Some((Some(Mark::Ok), says)));
        refresh_owner(&mut a);
        assert!(a.owner_request.is_none(), "it may not be renumbered yet");
        assert!(!offers_undo(&a), "its version is an older one now");
        assert_eq!(
            crate::app::owner_text(&a, "lab", "web-1-x"),
            "Deployment lab/web"
        );
    }

    #[test]
    fn only_the_whole_name_typed_by_hand_unlocks_a_deletion() {
        let mut a = deleting();
        for text in ["", "web-1", "-", "X", "x"] {
            type_text(&mut a, text);
            let unlocks = !a.confirm.as_ref().unwrap().can_confirm();
            assert!(unlocks, "{}", a.confirm.as_ref().unwrap().typed);
            press(&mut a, KeyCode::Enter);
        }
        assert_eq!(steps(&mut a), []);
        press(&mut a, KeyCode::Backspace);
        press(&mut a, KeyCode::Backspace);
        crate::app::handle_paste(&mut a, "x");
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [], "a paste is not typing");
        type_text(&mut a, "x");
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [Step::Send]);
        assert!(!a.quit && !a.help);
    }

    #[test]
    fn a_request_is_approved_by_typing_its_name_as_the_dialog_shows_it() {
        let long = format!("{}\u{200b}", "n".repeat(MAX_ERROR_CHARS));
        for (name, typed, sends) in [
            ("good", "good", true),
            ("good\u{200b}", r"good\u{200b}", true),
            ("good\u{200b}", "good", false),
            ("good\u{200b}", "good\u{200b}", false),
            ("good ", r"good\u{20}", true),
            (r"good\u{200b}", r"good\\u{200b}", true),
            (r"good\u{200b}", r"good\u{200b}", false),
            (r"CORP\jane", r"CORP\jane", true),
            // What is hidden stands behind the part that can be shown.
            (&long, &long[..MAX_ERROR_CHARS], false),
        ] {
            let mut a = deleting();
            let op = Op::ApproveCsr {
                name: name.into(),
                uid: "u-1".into(),
                approval: None,
            };
            a.confirm.as_mut().unwrap().op = op.clone();
            type_text(&mut a, typed);
            press(&mut a, KeyCode::Enter);
            let sent: Vec<Op> = a.op_requests.drain(..).map(|r| r.op).collect();
            let want = if sends { vec![op] } else { vec![] };
            assert_eq!(sent, want, "{name:?} by {typed:?}");
        }
    }

    #[test]
    fn a_name_typed_for_one_deletion_is_not_there_for_the_next() {
        let mut a = deleting();
        type_text(&mut a, "web-1-x");
        press(&mut a, KeyCode::Esc);
        assert_eq!(steps(&mut a), [Step::Cancel]);
        press(&mut a, KeyCode::Delete);
        apply_op(&mut a, 2, can_delete());
        saw_confirm(&mut a, true);
        assert_eq!(a.confirm.as_ref().unwrap().typed, "");
        steps(&mut a);
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), []);
    }

    #[test]
    fn a_deleted_pod_is_told_and_nothing_is_followed() {
        let mut a = accepted();
        press(&mut a, KeyCode::Enter);
        apply_op(&mut a, 1, sent(true, "Done."));
        assert!(a.follow.is_some());
        saw_status(&mut a, true);
        let mut b = on_running_pod();
        std::mem::swap(&mut a.pod_objs, &mut b.pod_objs);
        std::mem::swap(&mut a.pods, &mut b.pods);
        a.tab = Tab::Pods;
        press(&mut a, KeyCode::Delete);
        apply_op(&mut a, 2, can_delete());
        saw_confirm(&mut a, true);
        type_text(&mut a, "web-1-x");
        press(&mut a, KeyCode::Enter);
        apply_op(&mut a, 2, sent(true, "Done."));
        let says = "lab/web-1-x is being deleted";
        assert_eq!(status(&a), Some((Some(Mark::Ok), says)));
        assert!(a.follow.is_none() && a.confirm.is_none());
    }

    #[test]
    fn delete_goes_through_the_same_guards_as_the_other_writes() {
        let mut a = on_running_pod();
        a.read_only = true;
        press(&mut a, KeyCode::Delete);
        assert!(a.confirm.is_none() && a.status.is_none() && !offers_delete(&a));
        a.read_only = false;
        a.name_clash = true;
        press(&mut a, KeyCode::Delete);
        assert!(a.confirm.is_none() && a.status.is_some() && !offers_delete(&a));
        a.name_clash = false;
        a.marks = Marks::of(&["dev"]);
        press(&mut a, KeyCode::Delete);
        assert!(a.confirm.is_none() && a.name_prompt.is_some());
    }

    #[test]
    fn the_warnings_follow_the_pods_while_the_dialog_is_open() {
        let mut a = on_running_pod();
        press(&mut a, KeyCode::Delete);
        let shown = |a: &App| delete_warnings(a, a.confirm.as_ref().unwrap());
        assert_eq!(
            shown(&a),
            Vec::<String>::new(),
            "the owner is not known yet"
        );
        apply_op(&mut a, 1, can_delete());
        let last =
            "It is the last running pod of lab/web. The service stops until the new one is ready.";
        assert_eq!(shown(&a), [last]);
        let mut second = a.pod_objs[0].clone();
        second.metadata.name = Some("web-1-y".into());
        second.metadata.uid = Some("u-y".into());
        apply_pods(&mut a, KindUpdate::Applied(second.clone()));
        assert_eq!(shown(&a), Vec::<String>::new());
        apply_pods(&mut a, KindUpdate::Deleted(second));
        assert_eq!(shown(&a), [last]);
        a.pod_objs.clear();
        assert_eq!(shown(&a), Vec::<String>::new(), "it is gone already");
    }

    #[test]
    fn a_deletion_is_sent_with_whether_the_user_was_told_it_is_for_good() {
        for (owner, told) in [
            (Owner::None, true),
            (Owner::Workload(target(Workload::Deployment, "web")), false),
        ] {
            let mut a = on_running_pod();
            press(&mut a, KeyCode::Delete);
            let mut answer = can_delete();
            if let OpAnswer::Checked(Ok(checked)) = &mut answer {
                checked.owner = Some(owner);
            }
            apply_op(&mut a, 1, answer);
            saw_confirm(&mut a, true);
            steps(&mut a);
            type_text(&mut a, "web-1-x");
            press(&mut a, KeyCode::Enter);
            let op = &a.op_requests[0].op;
            assert!(
                matches!(op, Op::DeletePod { gone, .. } if *gone == told),
                "{op:?}"
            );
        }
    }

    #[test]
    fn a_warning_says_when_the_pods_are_out_of_date() {
        let mut a = on_running_pod();
        press(&mut a, KeyCode::Delete);
        apply_op(&mut a, 1, can_delete());
        let first = |a: &App| delete_warnings(a, a.confirm.as_ref().unwrap())[0].clone();
        assert!(first(&a).starts_with("It is the last running pod"));
        let refused = crate::k8s::Failure::from_error(&anyhow::anyhow!("refused"));
        apply_pods(&mut a, KindUpdate::Failed(refused));
        assert!(
            first(&a).starts_with("k8rs cannot read the pods now."),
            "{}",
            first(&a)
        );
        let pod = a.pod_objs[0].clone();
        apply_pods(&mut a, KindUpdate::Listed(vec![pod]));
        assert!(first(&a).starts_with("It is the last running pod"));
    }

    fn node(name: &str, closed: bool) -> k8s_openapi::api::core::v1::Node {
        from_value(
            json!({"metadata": {"name": name, "uid": format!("u-{name}")},
            "spec": {"unschedulable": closed}}),
        )
        .unwrap()
    }

    // Nodes, on `n1`.
    fn on_node(closed: bool) -> App {
        let mut a = app(Tab::Nodes);
        let nodes = vec![node("n0", !closed), node("n1", closed)];
        crate::app::apply_nodes(&mut a, KindUpdate::Listed(nodes));
        a.selected = 1;
        a
    }

    #[test]
    fn o_closes_an_open_node_and_opens_a_closed_one_from_the_row_and_the_popup() {
        for (closed, detail) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut a = on_node(closed);
            a.detail = detail;
            assert_eq!(offers_cordon(&a), Some(!closed));
            press(&mut a, KeyCode::Char('o'));
            let op = Op::Cordon {
                node: "n1".into(),
                uid: "u-n1".into(),
                cordon: !closed,
            };
            let step = Step::Check;
            assert_eq!(a.op_requests, [OpRequest { id: 1, op, step }]);
        }
    }

    #[test]
    fn a_node_that_changes_under_the_dialog_does_not_turn_the_question_around() {
        let mut a = on_node(false);
        press(&mut a, KeyCode::Char('o'));
        apply_op(&mut a, 1, passed(true));
        saw_confirm(&mut a, true);
        crate::app::apply_nodes(&mut a, KindUpdate::Applied(node("n1", true)));
        assert_eq!(offers_cordon(&a), Some(false));
        press(&mut a, KeyCode::Enter);
        let sent = a.op_requests.last().unwrap();
        assert_eq!(sent.step, Step::Send);
        assert!(matches!(sent.op, Op::Cordon { cordon: true, .. }));
        apply_op(&mut a, 1, sent_ok());
        let says = "n1 is closed to new pods";
        assert_eq!(status(&a), Some((Some(Mark::Ok), says)));
        assert!(a.follow.is_none() && a.confirm.is_none());
    }

    fn sent_ok() -> OpAnswer {
        sent(true, "Done.")
    }

    // Three nodes, and only what matches `text` on screen.
    fn on_filtered_nodes(text: &str) -> App {
        let mut a = app(Tab::Nodes);
        let all = ["master", "worker-1", "worker-2"].map(|name| {
            let mut node = node(name, false);
            node.metadata.labels = Some([("host".to_owned(), name.to_owned())].into());
            node
        });
        crate::app::apply_nodes(&mut a, KindUpdate::Listed(all.into()));
        press(&mut a, KeyCode::Char('/'));
        for c in text.chars() {
            press(&mut a, KeyCode::Char(c));
        }
        press(&mut a, KeyCode::Enter);
        a
    }

    // The node that `key` opened a dialog or a view for, with the uid a write is sent with.
    fn node_of(key: char, detail: bool, text: &str) -> Option<(String, Option<String>)> {
        use crate::app::Subject;
        let mut a = on_filtered_nodes(text);
        if detail {
            press(&mut a, KeyCode::Enter);
        }
        press(&mut a, KeyCode::Char(key));
        let views = [
            a.describe_request.map(|r| (r.subject, None)),
            a.yaml_request.map(|r| (r.subject, None)),
        ];
        let viewed = views.into_iter().flatten().map(|(subject, uid)| {
            let Subject::Node { name } = subject else {
                panic!("not a node");
            };
            (name, uid)
        });
        let asked = a.confirm.map(|c| match c.op {
            Op::Cordon { node, uid, .. } | Op::Drain { node, uid } => (node, Some(uid)),
            _ => panic!("another write"),
        });
        viewed.chain(asked).next()
    }

    #[test]
    fn every_key_acts_on_the_node_the_filter_left_on_screen() {
        for key in ['o', 'i', 'd', 'y'] {
            for detail in [false, true] {
                let (name, uid) = node_of(key, detail, "er-2").unwrap();
                assert_eq!(name, "worker-2", "{key}, popup {detail}");
                let wanted = "oi".contains(key).then_some("u-worker-2");
                assert_eq!(uid.as_deref(), wanted, "{key}, popup {detail}");
            }
        }
    }

    #[test]
    fn every_key_acts_on_the_node_a_label_filter_left_on_screen() {
        for key in ['o', 'i', 'd', 'y'] {
            for detail in [false, true] {
                let (name, uid) = node_of(key, detail, "host=worker-2").unwrap();
                assert_eq!(name, "worker-2", "{key}, popup {detail}");
                let wanted = "oi".contains(key).then_some("u-worker-2");
                assert_eq!(uid.as_deref(), wanted, "{key}, popup {detail}");
                for none in ["host=worker", "=worker-2"] {
                    assert_eq!(node_of(key, detail, none), None, "{key} {none}");
                }
            }
        }
    }

    #[test]
    fn no_key_acts_on_a_node_when_none_matches_the_filter() {
        for key in ['o', 'i', 'd', 'y'] {
            for detail in [false, true] {
                assert_eq!(node_of(key, detail, "zzz"), None, "{key}");
            }
        }
        let mut a = on_filtered_nodes("zzz");
        press(&mut a, KeyCode::Enter);
        assert!(!a.detail && offers_cordon(&a).is_none() && !offers_drain(&a));
    }

    #[test]
    fn o_does_nothing_without_a_node_and_outside_nodes() {
        let mut empty = on_node(false);
        crate::app::apply_nodes(&mut empty, KindUpdate::Listed(vec![]));
        let mut unread = on_node(false);
        unread.overview = None;
        let mut problem = on_node(false);
        problem.tab = Tab::Problems;
        problem.problems.findings = vec![crate::rules::Finding {
            severity: crate::rules::Severity::Error,
            kind: crate::rules::Kind::Node,
            namespace: None,
            name: "n1".into(),
            container: None,
            status: String::new(),
            why: String::new(),
            commands: vec![],
        }];
        problem.selected = 0;
        for mut a in [empty, unread, problem, on_web(), on_running_pod()] {
            assert_eq!(offers_cordon(&a), None);
            for detail in [false, true] {
                a.detail = detail;
                press(&mut a, KeyCode::Char('o'));
                assert!(a.confirm.is_none() && a.op_requests.is_empty());
            }
        }
    }

    #[test]
    fn o_goes_through_the_same_guards_as_the_other_writes() {
        let mut a = on_node(false);
        a.read_only = true;
        press(&mut a, KeyCode::Char('o'));
        assert!(a.confirm.is_none() && a.status.is_none() && offers_cordon(&a).is_none());
        a.read_only = false;
        a.name_clash = true;
        press(&mut a, KeyCode::Char('o'));
        assert!(a.confirm.is_none() && a.status.is_some() && offers_cordon(&a).is_none());
        a.name_clash = false;
        a.marks = Marks::of(&["dev"]);
        press(&mut a, KeyCode::Char('o'));
        assert!(a.confirm.is_none() && a.name_prompt.is_some());
    }

    fn cronjob(suspend: Value) -> TableRow {
        let obj = json!({"metadata": {"name": "tick", "namespace": "lab", "uid": "u-tick"},
            "spec": {"schedule": "* * * * *", "suspend": suspend, "jobTemplate": {}}});
        row_of::<CronJobRow>(&from_value(obj).unwrap())
    }

    // Resources, on the CronJob lab/tick.
    fn on_cronjob(suspend: Value) -> App {
        let mut a = app(Tab::Resources);
        a.resources.kind = KindId::CronJob;
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Listed(vec![cronjob(suspend)]));
        a
    }

    fn suspend_op(suspend: bool, told: Option<&str>) -> Op {
        Op::Suspend {
            namespace: "lab".into(),
            name: "tick".into(),
            uid: "u-tick".into(),
            suspend,
            told: told.map(Into::into),
        }
    }

    #[test]
    fn z_resumes_a_suspended_cronjob_and_suspends_any_other() {
        for (now, suspend) in [
            (json!(true), false),
            (json!(false), true),
            (json!(null), true),
        ] {
            let mut a = on_cronjob(now);
            press(&mut a, KeyCode::Char('z'));
            let (op, step) = (suspend_op(suspend, None), Step::Check);
            assert_eq!(a.op_requests, [OpRequest { id: 1, op, step }]);
            assert_eq!(offers_suspend(&a), Some(suspend));
        }
    }

    #[test]
    fn a_cronjob_that_changes_under_the_dialog_does_not_turn_the_question_around() {
        let mut a = on_cronjob(json!(false));
        press(&mut a, KeyCode::Char('z'));
        apply_op(&mut a, 1, passed(true));
        saw_confirm(&mut a, true);
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Applied(cronjob(json!(true))));
        assert_eq!(offers_suspend(&a), Some(false));
        press(&mut a, KeyCode::Enter);
        let (op, step) = (suspend_op(true, Some("c")), Step::Send);
        assert_eq!(a.op_requests.last(), Some(&OpRequest { id: 1, op, step }));
        apply_op(&mut a, 1, sent_ok());
        assert_eq!(status(&a), Some((Some(Mark::Ok), "lab/tick is suspended.")));
        assert!(a.follow.is_none() && a.confirm.is_none());
    }

    #[test]
    fn a_suspension_without_its_audit_line_ends_its_sentence_once() {
        let mut a = on_cronjob(json!(false));
        press(&mut a, KeyCode::Char('z'));
        apply_op(&mut a, 1, passed(true));
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Enter);
        apply_op(&mut a, 1, sent(true, "Done.\nno line"));
        say(&mut a, Mark::Ok, "more");
        let says = "lab/tick is suspended. no line. more";
        assert_eq!(status(&a), Some((Some(Mark::Warn), says)));
        a.status = None;
        say(&mut a, Mark::Ok, "lab/tick starts Jobs again.");
        say(&mut a, Mark::Ok, "more");
        let says = "lab/tick starts Jobs again. more";
        assert_eq!(status(&a), Some((Some(Mark::Ok), says)));
    }

    #[test]
    fn esc_cancels_a_suspension() {
        let mut a = on_cronjob(json!(false));
        press(&mut a, KeyCode::Char('z'));
        apply_op(&mut a, 1, passed(true));
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_none());
        assert_eq!(steps(&mut a), [Step::Check, Step::Cancel]);
    }

    #[test]
    fn z_does_nothing_without_a_cronjob_on_the_screen() {
        let mut empty = on_cronjob(json!(false));
        let id = empty.resources.id;
        apply_kind(&mut empty, id, KindUpdate::Listed(vec![]));
        let mut failed = on_cronjob(json!(false));
        let refused = crate::k8s::Failure::from_error(&anyhow::anyhow!("refused"));
        apply_kind(&mut failed, id, KindUpdate::Failed(refused));
        assert!(!failed.resources.rows.is_empty());
        let mut unread = on_cronjob(json!(false));
        unread.overview = None;
        let mut elsewhere = on_cronjob(json!(false));
        elsewhere.tab = Tab::Overview;
        let mut filtered = on_cronjob(json!(false));
        filtered.resources.row_filter = "zzz".into();
        for mut a in [
            empty,
            failed,
            unread,
            elsewhere,
            filtered,
            on_web(),
            on_node(false),
        ] {
            assert_eq!(offers_suspend(&a), None);
            press(&mut a, KeyCode::Char('z'));
            assert!(a.confirm.is_none() && a.op_requests.is_empty() && a.status.is_none());
        }
    }

    #[test]
    fn z_works_from_the_table_only() {
        for key in ['d', 'y', '?', 'n'] {
            let mut a = on_cronjob(json!(false));
            press(&mut a, KeyCode::Char(key));
            press(&mut a, KeyCode::Char('z'));
            assert!(a.confirm.is_none() && a.op_requests.is_empty(), "{key}");
        }
    }

    #[test]
    fn z_goes_through_the_same_guards_as_the_other_writes() {
        let mut a = on_cronjob(json!(false));
        a.read_only = true;
        press(&mut a, KeyCode::Char('z'));
        assert!(a.confirm.is_none() && a.status.is_none() && offers_suspend(&a).is_none());
        a.read_only = false;
        a.name_clash = true;
        press(&mut a, KeyCode::Char('z'));
        assert!(a.confirm.is_none() && a.status.is_some() && offers_suspend(&a).is_none());
        a.name_clash = false;
        a.marks = Marks::of(&["dev"]);
        press(&mut a, KeyCode::Char('z'));
        assert!(a.confirm.is_none() && a.name_prompt.is_some() && a.op_requests.is_empty());
    }

    fn job_run() -> Option<Box<JobRun>> {
        Some(Box::new(JobRun {
            name: "tick-manual-101503".into(),
            generation: Some(3),
            warnings: vec![],
        }))
    }

    fn run_op(run: Option<Box<JobRun>>) -> Op {
        Op::RunNow {
            namespace: "lab".into(),
            name: "tick".into(),
            uid: "u-tick".into(),
            run,
        }
    }

    #[test]
    fn h_starts_the_job_that_the_check_named() {
        for suspend in [json!(true), json!(false), json!(null)] {
            let mut a = on_cronjob(suspend);
            assert!(offers_run_now(&a));
            press(&mut a, KeyCode::Char('h'));
            let (op, step) = (run_op(None), Step::Check);
            assert_eq!(a.op_requests, [OpRequest { id: 1, op, step }]);
            let mut answer = passed(true);
            if let OpAnswer::Checked(Ok(checked)) = &mut answer {
                checked.run = job_run();
            }
            apply_op(&mut a, 1, answer);
            saw_confirm(&mut a, true);
            press(&mut a, KeyCode::Enter);
            let (op, step) = (run_op(job_run()), Step::Send);
            assert_eq!(a.op_requests.last(), Some(&OpRequest { id: 1, op, step }));
            apply_op(&mut a, 1, sent_ok());
            let says = "Created the Job lab/tick-manual-101503. :jobs shows it.";
            assert_eq!(status(&a), Some((Some(Mark::Ok), says)));
            assert!(a.confirm.is_none() && a.follow.is_none());
            assert!(a.tab == Tab::Resources && a.resources.kind == KindId::CronJob);
        }
    }

    #[test]
    fn esc_cancels_a_run_now() {
        let mut a = on_cronjob(json!(false));
        press(&mut a, KeyCode::Char('h'));
        apply_op(&mut a, 1, passed(true));
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_none());
        assert_eq!(steps(&mut a), [Step::Check, Step::Cancel]);
    }

    #[test]
    fn h_does_nothing_without_a_cronjob_on_the_table() {
        let mut empty = on_cronjob(json!(false));
        let id = empty.resources.id;
        apply_kind(&mut empty, id, KindUpdate::Listed(vec![]));
        let mut failed = on_cronjob(json!(false));
        let refused = crate::k8s::Failure::from_error(&anyhow::anyhow!("refused"));
        apply_kind(&mut failed, id, KindUpdate::Failed(refused));
        for mut a in [empty, failed, on_web(), on_node(false)] {
            assert!(!offers_run_now(&a));
            press(&mut a, KeyCode::Char('h'));
            assert!(a.confirm.is_none() && a.op_requests.is_empty() && a.status.is_none());
        }
        for key in ['d', 'y', '?', 'n'] {
            let mut a = on_cronjob(json!(false));
            press(&mut a, KeyCode::Char(key));
            press(&mut a, KeyCode::Char('h'));
            assert!(a.confirm.is_none() && a.op_requests.is_empty(), "{key}");
        }
    }

    #[test]
    fn h_goes_through_the_same_guards_as_the_other_writes() {
        let mut a = on_cronjob(json!(false));
        a.read_only = true;
        press(&mut a, KeyCode::Char('h'));
        assert!(a.confirm.is_none() && a.status.is_none() && !offers_run_now(&a));
        a.read_only = false;
        a.name_clash = true;
        press(&mut a, KeyCode::Char('h'));
        assert!(a.confirm.is_none() && a.status.is_some() && !offers_run_now(&a));
        a.name_clash = false;
        a.marks = Marks::of(&["dev"]);
        press(&mut a, KeyCode::Char('h'));
        assert!(a.confirm.is_none() && a.name_prompt.is_some() && a.op_requests.is_empty());
    }

    // Nodes, on `n1`, with the question about its two pods accepted and its name typed.
    fn asked_to_drain() -> App {
        let mut a = on_node(false);
        press(&mut a, KeyCode::Char('i'));
        apply_op(&mut a, 1, can_drain());
        saw_confirm(&mut a, true);
        type_text(&mut a, "n1");
        a
    }

    fn can_drain() -> OpAnswer {
        let mut answer = passed(true);
        if let OpAnswer::Checked(Ok(checked)) = &mut answer {
            checked.needs_name = true;
            checked.plan = Some(Box::new(plan()));
        }
        answer
    }

    fn plan() -> Plan {
        let pods: Vec<Pod> = ["a", "b"]
            .map(|name| {
                let mut pod = pod(name, "apps/v1", "ReplicaSet", "web-1");
                pod.spec.get_or_insert_default().node_name = Some("n1".into());
                pod
            })
            .into();
        Plan {
            closed: false,
            drain: crate::drain::NodeDrain::of(&node("n1", false), &pods, &[], false),
            unread: None,
        }
    }

    fn draining() -> App {
        let mut a = asked_to_drain();
        press(&mut a, KeyCode::Enter);
        steps(&mut a);
        apply_op(&mut a, 1, OpAnswer::Draining(Progress::default()));
        saw_confirm(&mut a, true);
        a
    }

    fn drained() -> OpAnswer {
        OpAnswer::Drained(Drained {
            node: "n1".into(),
            end: crate::evict::End::Done,
            evicted: 2,
            total: 2,
            removed: 0,
            left: vec![],
            of_daemonsets: 0,
            of_the_node: 0,
            unlogged: None,
        })
    }

    #[test]
    fn i_asks_about_the_node_of_the_row_and_of_the_popup_also_when_it_is_closed() {
        for (closed, detail) in [(false, false), (true, false), (false, true)] {
            let mut a = on_node(closed);
            a.detail = detail;
            assert!(offers_drain(&a));
            press(&mut a, KeyCode::Char('i'));
            let op = Op::Drain {
                node: "n1".into(),
                uid: "u-n1".into(),
            };
            let step = Step::Check;
            assert_eq!(a.op_requests, [OpRequest { id: 1, op, step }]);
        }
        for mut a in [on_web(), on_running_pod()] {
            press(&mut a, KeyCode::Char('i'));
            assert!(a.confirm.is_none() && !offers_drain(&a));
        }
    }

    #[test]
    fn i_goes_through_the_same_guards_as_the_other_writes() {
        let mut a = on_node(false);
        a.read_only = true;
        press(&mut a, KeyCode::Char('i'));
        assert!(a.confirm.is_none() && a.status.is_none() && !offers_drain(&a));
        a.read_only = false;
        a.name_clash = true;
        press(&mut a, KeyCode::Char('i'));
        assert!(a.confirm.is_none() && a.status.is_some() && !offers_drain(&a));
        a.name_clash = false;
        a.marks = Marks::of(&["dev"]);
        press(&mut a, KeyCode::Char('i'));
        assert!(a.confirm.is_none() && a.name_prompt.is_some());
    }

    #[test]
    fn a_drain_needs_the_whole_name_of_the_node() {
        let mut a = asked_to_drain();
        steps(&mut a);
        press(&mut a, KeyCode::Backspace);
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), []);
        type_text(&mut a, "1");
        press(&mut a, KeyCode::Enter);
        assert_eq!(steps(&mut a), [Step::Send]);
    }

    #[test]
    fn while_a_drain_runs_only_esc_and_ctrl_c_do_something() {
        let mut a = draining();
        let others = "qx?123456jkgGiodyrtsnl/".chars().map(KeyCode::Char);
        let named = [
            KeyCode::Tab,
            KeyCode::BackTab,
            KeyCode::Enter,
            KeyCode::Delete,
            KeyCode::Backspace,
            KeyCode::Left,
            KeyCode::Right,
        ];
        for code in others.chain(named) {
            press(&mut a, code);
            let stage = &a.confirm.as_ref().expect("it keeps the screen").stage;
            let going = matches!(
                stage,
                Stage::Draining {
                    stopping: false,
                    ..
                }
            );
            assert!(going && a.op_requests.is_empty(), "{code:?}");
            assert!(!a.quit && !a.help && a.tab == Tab::Nodes, "{code:?}");
            assert!(!a.contexts_loading && a.name_prompt.is_none(), "{code:?}");
        }
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Esc);
        assert_eq!(steps(&mut a), [Step::Stop], "asked for once");
        apply_op(&mut a, 1, OpAnswer::Draining(Progress::default()));
        let stage = &a.confirm.as_ref().unwrap().stage;
        assert!(matches!(stage, Stage::Draining { stopping: true, .. }));
        handle_key(
            &mut a,
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        );
        assert!(a.quit);
        cancel_confirm(&mut a);
        assert_eq!(steps(&mut a), [], "what was sent is not cancelled");
    }

    #[test]
    fn the_end_of_a_drain_stays_until_it_was_read_and_the_next_one_starts_anew() {
        let mut a = draining();
        press(&mut a, KeyCode::Esc);
        steps(&mut a);
        apply_op(&mut a, 1, drained());
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_some(), "not on the screen yet");
        saw_confirm(&mut a, true);
        press(&mut a, KeyCode::Esc);
        assert!(a.confirm.is_none());
        assert_eq!(steps(&mut a), [], "nothing is left to cancel");
        press(&mut a, KeyCode::Char('i'));
        apply_op(&mut a, 1, OpAnswer::Draining(Progress::default()));
        apply_op(&mut a, 1, drained());
        let c = a.confirm.as_ref().unwrap();
        assert!(c.stage == Stage::Asking && c.typed.is_empty() && c.plan.is_none());
    }

    #[test]
    fn a_drain_refused_after_enter_shows_the_pods_that_refuse_it() {
        let mut a = asked_to_drain();
        press(&mut a, KeyCode::Enter);
        let mut now = plan();
        now.unread = Some("another plan".into());
        apply_op(
            &mut a,
            1,
            OpAnswer::NotDrained(now.clone(), Outcome::refused("no".into())),
        );
        let c = a.confirm.as_ref().unwrap();
        assert_eq!(c.plan, Some(now));
        assert!(matches!(&c.stage, Stage::Answered(v) if !v.allowed && v.message == "no"));
    }

    #[test]
    fn a_drain_warns_while_no_other_node_takes_pods() {
        let mut a = asked_to_drain();
        let shown = |a: &App| drain_warnings(a, a.confirm.as_ref().unwrap());
        let says = "No other node can take its pods. The new ones will wait.";
        assert_eq!(shown(&a), [says], "`n0` is closed");
        let mut n0 = node("n0", false);
        n0.status =
            from_value(json!({"conditions": [{"type": "Ready", "status": "True"}]})).unwrap();
        crate::app::apply_nodes(&mut a, KindUpdate::Applied(n0));
        assert_eq!(shown(&a), Vec::<String>::new());
    }
}
