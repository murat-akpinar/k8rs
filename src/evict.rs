use std::time::Duration;

use anyhow::Result;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::drain::{
    InTheWay, NodeDrain, PodRef, Room, ShortBudget, SkipReason, budgets_in_the_way, listed,
    pods_text, shared_text, short_name,
};
use crate::k8s::{Mark, bounded};
use crate::ops::{
    NOTHING, Op, Ops, Outcome, is_held, no_line, node_label, object_label, unless, without_lead,
};

// --- START FEATURE: drain-node ---
// The one write that changes more than one object (decision 014). One pod at a time, and nothing is
// sent after a refusal, a stop or a pod that does not go. Every call is an `Op` of its own, so it
// has its dry-run and its audit lines.
const LAST_SHOWN: usize = 2;
const MORE_TRIES: usize = 3;

// How long a pod is waited for: its own grace period and `spare`, within the two others.
pub struct Pace {
    least: Duration,
    most: Duration,
    spare: Duration,
    poll: Duration,
    slowest_poll: Duration,
    // How long a pod waits for room in its budget, over all its tries, and how often it is read.
    room: Duration,
    room_poll: Duration,
}

pub const PACE: Pace = Pace {
    least: Duration::from_secs(120),
    most: Duration::from_mins(15),
    spare: Duration::from_secs(30),
    poll: Duration::from_secs(1),
    slowest_poll: Duration::from_secs(8),
    room: Duration::from_mins(5),
    room_poll: Duration::from_secs(5),
};

impl Pace {
    fn limit(&self, grace: Option<i64>) -> Duration {
        let grace = grace.and_then(|s| u64::try_from(s).ok()).unwrap_or(0);
        let whole = Duration::from_secs(grace).saturating_add(self.spare);
        whole.clamp(self.least, self.most)
    }
}

// `Quit` does not wait for the pod that is stopping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Halt {
    Go,
    Stop,
    // Its context was left, so no dialog can stop it any more.
    Left,
    Quit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    // Before the drain.
    pub closed: bool,
    pub drain: NodeDrain,
    // Why the budgets could not be read.
    pub unread: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub total: usize,
    pub gone: usize,
    // How many follow after `now`.
    pub more: usize,
    // The last ones that went, oldest first.
    pub last: Vec<PodRef>,
    pub now: Option<PodRef>,
    // Since its eviction was accepted, and how long at most.
    pub waited: Option<(Duration, Duration)>,
    // The same while its budget has no room, with the name of that budget.
    pub held: Option<(String, Duration, Duration)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum End {
    Done,
    Stopped,
    Left,
    StillStopping(PodRef, Duration),
    // Without a pod it stopped before the first one.
    Refused(Option<PodRef>, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drained {
    pub node: String,
    pub end: End,
    pub evicted: usize,
    pub total: usize,
    pub removed: usize,
    pub left: Vec<PodRef>,
    pub of_daemonsets: usize,
    pub of_the_node: usize,
    pub unlogged: Option<String>,
}

fn label(pod: &PodRef) -> String {
    object_label(&pod.namespace, &pod.name)
}

fn finished_text(n: usize) -> String {
    format!("{n} finished {}", if n == 1 { "pod" } else { "pods" })
}

// The next pod of the budget is asked for as soon as the one before it is gone. The names go last,
// because a small dialog cuts the end.
fn short_text(short: &[ShortBudget]) -> Option<String> {
    const WAITS: &str = "The drain waits up to 5 minutes for each new pod to be ready.";
    let budgets = match short {
        [] => return None,
        [one] => {
            let s = if one.allowed == 1 { "" } else { "s" };
            format!(
                "The budget {} allows {} eviction{s} right now and has {} here.",
                short_name(one),
                one.allowed,
                pods_text(one.pods)
            )
        }
        many => {
            let names: Vec<String> = many.iter().map(short_name).collect();
            format!(
                "These budgets have too little room for their pods right now: {}.",
                listed(&names)
            )
        }
    };
    Some(format!("{WAITS} {budgets}"))
}

impl Plan {
    // Why it is not drained at all: k8rs offers neither `--force` nor the deletion of local data.
    pub fn refusal(&self) -> Option<String> {
        let lost = self.drain.lost().len();
        (lost > 0)
            .then(|| format!("k8rs does not drain this node: {lost} of its pods would be lost.",))
    }

    pub fn consequence(&self) -> String {
        const NEW_ONES: &str = "Their controllers start new ones on other nodes.";
        const NEW_ONE: &str = "Its controller starts a new one on another node.";
        let node = node_label(&self.drain.name);
        let pods = match self.drain.report.evicted.len() {
            0 => String::new(),
            1 => format!("its pod is evicted. {NEW_ONE}"),
            n => format!("its {n} pods are evicted one after the other. {NEW_ONES}"),
        };
        match (self.closed, pods.is_empty()) {
            (false, true) => {
                format!("{node} is closed to new pods. It has no pods that have to move.")
            }
            (true, true) => {
                format!("{node} is closed to new pods already. It has no pods that have to move.")
            }
            (false, false) => format!("{node} is closed to new pods, then {pods}"),
            (true, false) => {
                let pods = pods.replacen("its", "Its", 1);
                format!("{node} is closed to new pods already. {pods}")
            }
        }
    }

    // A budget is only a warning, because it can change while the drain runs.
    pub fn warnings(&self, nowhere_to_go: bool) -> Vec<String> {
        let InTheWay {
            full,
            never,
            shared,
        } = budgets_in_the_way(&self.drain);
        // What the drain does comes first: a small dialog cuts the names at the end.
        let told = |names: &[String], one: &str, many: &str| match names {
            [] => None,
            [name] => Some(format!("{one}: {name}.")),
            names => Some(format!("{many}: {}.", listed(names))),
        };
        let never = told(
            &never,
            "The drain will stop at a budget that never has room for an eviction",
            "The drain will stop at budgets that never have room for an eviction",
        );
        let held = told(
            &full,
            "The drain waits up to 5 minutes at a budget that has no room right now",
            "The drain waits up to 5 minutes at each budget that has no room right now",
        );
        let shared = (shared > 0).then(|| {
            let them = if shared == 1 { "it" } else { "them" };
            format!(
                "{}, so Kubernetes refuses to evict {them}. The drain will stop there.",
                shared_text(shared)
            )
        });
        let unread = self.unread.as_ref().map(|why| {
            format!(
                "The budgets could not be checked: {why}. \
                 The drain may stop at the first pod that one of them holds."
            )
        });
        let waits = nowhere_to_go && !self.drain.report.evicted.is_empty();
        let waits =
            waits.then(|| "No other node can take its pods. The new ones will wait.".to_owned());
        never
            .into_iter()
            .chain(held)
            .chain(short_text(&self.drain.report.short))
            .chain(shared)
            .chain(unread)
            .chain(waits)
            .collect()
    }

    fn came_to_be_lost(&self) -> Option<String> {
        let lost: Vec<String> = self.drain.lost().into_iter().map(label).collect();
        let why = || format!("{} came meanwhile and would be lost.", listed(&lost));
        (!lost.is_empty()).then(why)
    }

    // In the order they go: the finished ones last, so a drain that stops has not taken their logs.
    fn queue(&self) -> Vec<PodRef> {
        let report = &self.drain.report;
        let finished = report.skipped.iter();
        let finished = finished.filter(|(_, why)| *why == SkipReason::Finished);
        let finished = finished.map(|(pod, _)| pod);
        report.evicted.iter().chain(finished).cloned().collect()
    }
}

impl Drained {
    // The first row of the dialog; the server's reason may follow in the next line.
    pub fn headline(&self) -> (Mark, String) {
        match &self.end {
            End::Done => {
                let evicted = match self.evicted {
                    0 => "no pod had to move".into(),
                    n => format!("{} evicted", pods_text(n)),
                };
                let removed = match self.removed {
                    0 => String::new(),
                    n => format!(", {} removed", finished_text(n)),
                };
                let node = &self.node;
                (Mark::Ok, format!("{node} is drained: {evicted}{removed}."))
            }
            End::Stopped if self.total == 0 => (Mark::Warn, "Stopped by you.".into()),
            End::Stopped => (
                Mark::Warn,
                format!("Stopped by you after {}.", self.so_far()),
            ),
            End::Left if self.total == 0 => {
                (Mark::Warn, "Stopped: its connection was left.".into())
            }
            End::Left => {
                let text = format!("Stopped after {}: its connection was left.", self.so_far());
                (Mark::Warn, text)
            }
            End::StillStopping(pod, limit) => {
                let (pod, limit) = (label(pod), limit.as_secs());
                (
                    Mark::Warn,
                    format!("{pod} is still stopping after {limit} s."),
                )
            }
            End::Refused(Some(pod), why) => {
                (Mark::Error, format!("Stopped at {}: {why}", label(pod)))
            }
            End::Refused(None, why) => {
                (Mark::Error, format!("Stopped before the first pod: {why}"))
            }
        }
    }

    fn so_far(&self) -> String {
        format!("{} of {}", self.evicted, pods_text(self.total))
    }

    fn still_there(&self) -> String {
        let left: Vec<String> = self.left.iter().map(label).collect();
        listed(&left)
    }

    fn who_stays(&self) -> Option<String> {
        let of_daemonsets = match self.of_daemonsets {
            0 => None,
            1 => Some("1 pod of a DaemonSet".to_owned()),
            n => Some(format!("{n} pods of DaemonSets")),
        };
        let of_the_node = match self.of_the_node {
            0 => None,
            1 => Some("1 static pod".to_owned()),
            n => Some(format!("{n} static pods")),
        };
        let who: Vec<String> = of_daemonsets.into_iter().chain(of_the_node).collect();
        let verb = match self.of_daemonsets + self.of_the_node {
            1 => "stays",
            _ => "stay",
        };
        (!who.is_empty()).then(|| format!("{} {verb}.", who.join(" and ")))
    }

    // The paragraphs under it.
    pub fn details(&self) -> Vec<String> {
        if self.end == End::Done {
            let closed = "The node stays closed to new pods. Press o on it to open it again.";
            let rows = self.who_stays().into_iter().chain([closed.to_owned()]);
            return vec![rows.collect::<Vec<_>>().join("\n")];
        }
        let evicted = match (self.evicted, self.total) {
            (_, 0) => String::new(),
            (1, _) => format!("{} was evicted. ", self.so_far()),
            _ => format!("{} were evicted. ", self.so_far()),
        };
        vec![
            format!("{evicted}Still there:\n{}", self.still_there()),
            "k8rs does not go on by itself. The node stays closed to new pods: \
             press i to go on later, or o to open it again."
                .into(),
        ]
    }

    // For the audit log and for the terminal when k8rs is left.
    pub fn summary(&self) -> String {
        let (_, headline) = self.headline();
        if self.end == End::Done {
            return headline;
        }
        format!(
            "{headline} Still there: {}. The node stays closed to new pods.",
            self.still_there()
        )
    }
}

struct Run<'a, T> {
    ops: &'a Ops,
    node: &'a str,
    halt: watch::Receiver<Halt>,
    pace: Pace,
    tell: T,
    at: Progress,
    // The budgets that never have room, as they were before the first pod went: until its new pod is
    // made, a budget counts one too few and looks the same.
    never: Vec<String>,
    unlogged: Option<String>,
}

fn is_halted(halt: &watch::Receiver<Halt>) -> bool {
    *halt.borrow() != Halt::Go
}

// Also when nobody is left who could say so.
async fn quit(halt: &mut watch::Receiver<Halt>) {
    let _ = halt.wait_for(|halt| *halt == Halt::Quit).await;
}

// Until a write is sent, every halt takes it back.
async fn halted(halt: &mut watch::Receiver<Halt>) {
    let _ = halt.wait_for(|halt| *halt != Halt::Go).await;
}

// What `work` gave, or nothing when k8rs was left first.
pub async fn unless_quit<T>(
    halt: &watch::Receiver<Halt>,
    work: impl Future<Output = T>,
) -> Option<T> {
    let mut halt = halt.clone();
    unless(quit(&mut halt), work).await
}

impl<T: Fn(Progress)> Run<'_, T> {
    fn told(&mut self, change: impl FnOnce(&mut Progress)) {
        change(&mut self.at);
        (self.tell)(self.at.clone());
    }

    fn over(self, end: End, plan: &Plan, queue: &[PodRef]) -> Drained {
        let Progress { gone, total, .. } = self.at;
        let end = match end {
            End::Stopped if *self.halt.borrow() == Halt::Left => End::Left,
            end => end,
        };
        Drained {
            node: node_label(self.node),
            end,
            evicted: gone.min(total),
            total,
            removed: gone.saturating_sub(total),
            left: queue[gone..].to_vec(),
            of_daemonsets: plan.drain.skipped(SkipReason::DaemonSet),
            of_the_node: plan.drain.skipped(SkipReason::Static),
            unlogged: self.unlogged,
        }
    }

    async fn all(&mut self, queue: &[PodRef]) -> End {
        for (i, pod) in queue.iter().enumerate() {
            if is_halted(&self.halt) {
                return End::Stopped;
            }
            // The finished ones are not among the pods that move.
            let last = if i < self.at.total {
                self.at.total
            } else {
                queue.len()
            };
            self.told(|at| {
                at.now = Some(pod.clone());
                at.waited = None;
                at.held = None;
                at.more = last - i - 1;
            });
            if let Some(end) = self.one(pod).await {
                return end;
            }
            self.at.gone += 1;
            self.at.last.push(pod.clone());
            let old = self.at.last.len().saturating_sub(LAST_SHOWN);
            self.at.last.drain(..old);
        }
        End::Done
    }

    // Why the drain ends here, or nothing once the pod is gone.
    async fn one(&mut self, pod: &PodRef) -> Option<End> {
        let op = Op::Evict {
            node: self.node.to_owned(),
            pod: pod.clone(),
        };
        let mut since = None;
        for _ in 0..MORE_TRIES {
            match self.once(&op, pod).await {
                Some(End::Refused(_, why)) if is_held(&why) => {
                    let since = *since.get_or_insert_with(Instant::now);
                    if let Some(end) = self.wait_for_room(&op, pod, why, since).await {
                        return Some(end);
                    }
                }
                over => return over,
            }
        }
        self.once(&op, pod).await
    }

    // Only reads. Nothing is on its way, so a stop ends it at once. Nothing is returned once there
    // is room: the budget may have caught up only just now, so it is read again after a pause first.
    async fn wait_for_room(
        &mut self,
        op: &Op,
        pod: &PodRef,
        refused: String,
        since: Instant,
    ) -> Option<End> {
        let over = |why: String| Some(End::Refused(Some(pod.clone()), why));
        let mut halt = self.halt.clone();
        let mut budget = None;
        let mut paused = false;
        loop {
            let read = tokio::select! {
                read = self.ops.room(op) => read,
                () = halted(&mut halt) => return Some(End::Stopped),
            };
            let unread;
            match read {
                Ok(Room::Free) if paused => {
                    self.told(|at| at.held = None);
                    return None;
                }
                Ok(Room::Never(name)) if self.never.contains(&name) => {
                    return over(format!("the budget {name} never has room for an eviction."));
                }
                Ok(Room::Never(name) | Room::Full(name)) => {
                    (unread, budget) = (None, Some(name));
                }
                Ok(Room::Shared) => return over(refused),
                // The question said already that the budgets may not be read.
                Err(err) if err.is_denied && !paused => return over(refused),
                Err(err) if err.is_final => return over(unread_budget(&err.why)),
                Err(err) => unread = Some(err.why),
                Ok(Room::Free) => unread = None,
            }
            let (waited, limit) = (since.elapsed(), self.pace.room);
            if waited >= limit {
                return over(match (unread, budget) {
                    (Some(why), _) => unread_budget(&why),
                    (None, Some(name)) => {
                        format!("the budget {name} had no room for {} s.", limit.as_secs())
                    }
                    (None, None) => refused,
                });
            }
            let name = budget.clone().unwrap_or_default();
            self.told(|at| at.held = Some((name, waited, limit)));
            tokio::select! {
                () = tokio::time::sleep(self.pace.room_poll) => paused = true,
                () = halted(&mut halt) => return Some(End::Stopped),
            }
        }
    }

    // One dry-run and, when that is allowed, one eviction.
    async fn once(&mut self, op: &Op, pod: &PodRef) -> Option<End> {
        let checked = match unless_quit(&self.halt, self.ops.check(op)).await {
            Some(Ok(checked)) => Some(checked.verdict),
            Some(Err(err)) => return Some(self.no_log(pod, &err)),
            None => None,
        };
        if let Some(refused) = checked.as_ref().filter(|verdict| !verdict.allowed) {
            return self.refused(op, pod, &refused.message).await;
        }
        if checked.is_none() || is_halted(&self.halt) {
            let lost = self.ops.cancel(op).err();
            self.keep_unlogged(lost.map(|err| no_line(&err)));
            return Some(End::Stopped);
        }
        let mut halt = self.halt.clone();
        let outcome = match self.ops.apply_unless(op, halted(&mut halt)).await {
            Ok(Some(outcome)) => outcome,
            Ok(None) => return Some(End::Stopped),
            Err(err) => return Some(self.no_log(pod, &err)),
        };
        self.keep_unlogged(outcome.unlogged());
        if !outcome.ok {
            return self.refused(op, pod, outcome.reason()).await;
        }
        self.wait(op, pod).await
    }

    fn keep_unlogged(&mut self, line: Option<String>) {
        self.unlogged = self.unlogged.take().or(line);
    }

    fn no_log(&self, pod: &PodRef, err: &anyhow::Error) -> End {
        let why = format!("the audit log cannot be written.\n{}", reason(err));
        End::Refused(Some(pod.clone()), why)
    }

    // Somebody else may have deleted it first; that is no failure.
    async fn refused(&self, op: &Op, pod: &PodRef, message: &str) -> Option<End> {
        match self.ops.is_gone(op).await {
            Ok(true) => None,
            _ => Some(End::Refused(
                Some(pod.clone()),
                without_lead(message).to_owned(),
            )),
        }
    }

    // Only reads, each with its own limit; one that fails is tried again, ever more slowly.
    async fn wait(&mut self, op: &Op, pod: &PodRef) -> Option<End> {
        let start = Instant::now();
        let mut pause = self.pace.poll;
        let mut limit = self.pace.least;
        loop {
            self.told(|at| at.waited = Some((start.elapsed(), limit)));
            let mut halt = self.halt.clone();
            let there = tokio::select! {
                there = self.ops.still_there(op) => there,
                () = quit(&mut halt) => return Some(End::Stopped),
            };
            pause = match &there {
                Ok(None) => return None,
                Ok(Some(meta)) => {
                    // Only longer: somebody may shorten it when much of it is over.
                    let may_take = self.pace.limit(meta.deletion_grace_period_seconds);
                    limit = limit.max(may_take);
                    self.pace.poll
                }
                Err(_) => (pause * 2).min(self.pace.slowest_poll),
            };
            // Whoever stopped it is not held for the long time that a pod may take.
            let stopped = is_halted(&self.halt);
            if stopped {
                limit = self.pace.least;
            }
            if start.elapsed() >= limit {
                return Some(match there {
                    _ if stopped => End::Stopped,
                    Err(why) => {
                        let why = without_lead(&why).to_owned();
                        End::Refused(Some(pod.clone()), why)
                    }
                    Ok(_) => End::StillStopping(pod.clone(), limit),
                });
            }
            tokio::select! {
                () = tokio::time::sleep(pause) => {}
                () = quit(&mut halt) => return Some(End::Stopped),
            }
        }
    }
}

fn unread_budget(why: &str) -> String {
    format!("its budget could not be read.\n{}", without_lead(why))
}

fn reason(err: &anyhow::Error) -> String {
    bounded(&format!("{err:#}"))
}

// With what the drain would do now, when that is why.
pub type NotDrained = (Outcome, Option<Plan>);

// The plan again and, on an open node, the cordon; with the line the audit log did not take. The
// outcome says why nothing was changed.
async fn close_node(
    ops: &Ops,
    (node, uid): (&str, &str),
    halt: &watch::Receiver<Halt>,
) -> Result<Result<(Plan, Option<String>), NotDrained>> {
    let op = whole(node, uid);
    let left = || Ok(Err((Outcome::refused(NOTHING.into()), None)));
    let plan = match unless_quit(halt, ops.plan(&op)).await {
        Some(Ok(plan)) => match plan.refusal() {
            None => plan,
            Some(message) => return not_drained(ops, &op, message, Some(plan)),
        },
        Some(Err(message)) => return not_drained(ops, &op, message, None),
        None => {
            ops.cancel(&op)?;
            return left();
        }
    };
    if is_halted(halt) {
        ops.cancel(&op)?;
        return left();
    }
    if plan.closed {
        return Ok(Ok((plan, None)));
    }
    // The question may have been about a closed node, so nothing tried this yet.
    let closing = closing(node, uid);
    let tried = ops.dry_run(&closing).await?;
    if !tried.allowed {
        return Ok(Err((Outcome::refused(tried.message), None)));
    }
    let mut leaves = halt.clone();
    match ops.apply_unless(&closing, halted(&mut leaves)).await? {
        Some(closed) if closed.ok => Ok(Ok((plan, closed.unlogged()))),
        Some(refused) => Ok(Err((refused, None))),
        None => left(),
    }
}

fn not_drained<T>(
    ops: &Ops,
    op: &Op,
    message: String,
    plan: Option<Plan>,
) -> Result<Result<T, NotDrained>> {
    ops.ended(op, &format!("refused: {message}"))?;
    Ok(Err((Outcome::refused(message), plan)))
}

// The outcome says why nothing was drained; the error is the audit log's.
pub async fn drain(
    ops: &Ops,
    (node, uid): (&str, &str),
    halt: watch::Receiver<Halt>,
    pace: Pace,
    tell: impl Fn(Progress),
) -> Result<Result<Drained, NotDrained>> {
    let op = whole(node, uid);
    let (asked, lost_line) = match close_node(ops, (node, uid), &halt).await? {
        Ok(closed) => closed,
        Err(refused) => return Ok(Err(refused)),
    };
    // A pod may have come until the node was closed.
    let (plan, stop) = match unless_quit(&halt, ops.plan(&op)).await {
        Some(Ok(plan)) => {
            let stop = plan.came_to_be_lost();
            (plan, stop.map(|why| End::Refused(None, why)))
        }
        Some(Err(why)) => {
            let why = without_lead(&why).to_owned();
            (asked, Some(End::Refused(None, why)))
        }
        None => (asked, Some(End::Stopped)),
    };
    let queue = plan.queue();
    let at = Progress {
        total: plan.drain.report.evicted.len(),
        ..Progress::default()
    };
    let mut run = Run {
        ops,
        node,
        halt,
        pace,
        tell,
        at,
        never: budgets_in_the_way(&plan.drain).never,
        unlogged: lost_line,
    };
    let end = match stop {
        Some(end) => end,
        None => run.all(&queue).await,
    };
    let mut drained = run.over(end, &plan, &queue);
    if let Err(err) = ops.ended(&op, &drained.summary()) {
        drained.unlogged.get_or_insert_with(|| no_line(&err));
    }
    Ok(Ok(drained))
}

fn whole(node: &str, uid: &str) -> Op {
    Op::Drain {
        node: node.to_owned(),
        uid: uid.to_owned(),
    }
}

fn closing(node: &str, uid: &str) -> Op {
    Op::Cordon {
        node: node.to_owned(),
        uid: uid.to_owned(),
        cordon: true,
    }
}
// --- END FEATURE: drain-node ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::AuditLog;
    use crate::drain::Blocker;
    use crate::ops::tests::{clean, ops, outcomes, scratch, stub_with};
    use k8s_openapi::serde_json::{Value, json};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use tokio::runtime::Runtime;

    const QUICK: Pace = Pace {
        least: Duration::from_millis(60),
        most: Duration::from_secs(5),
        spare: Duration::ZERO,
        poll: Duration::from_millis(2),
        slowest_poll: Duration::from_millis(4),
        room: Duration::from_millis(400),
        room_poll: Duration::from_millis(4),
    };
    // Far longer than a busy computer takes for a drain, so an end that comes sooner did not wait.
    const LONG: Duration = Duration::from_secs(60);
    const SOON: Duration = Duration::from_secs(20);
    const ROOMY: Pace = Pace {
        room: LONG,
        ..QUICK
    };

    // A cluster of one node, `worker-2`, that answers like a v1.37.0 server.
    #[derive(Clone, Default)]
    struct Fake {
        closed: bool,
        pods: Vec<Value>,
        // One that is placed there while the node is being closed.
        late: Option<Value>,
        // The pods of `lab/web`, by the call that is refused: the dry-run or the eviction itself.
        held: Option<(&'static str, bool)>,
        // What the namespace's budgets are; without any they may not be listed.
        budgets: Vec<Value>,
        // How often they are read until the pod above is let go.
        room_after: Option<usize>,
        // From the first eviction on they count one pod too few: its new one is not made yet.
        gap: bool,
        // From this read of them on there is an answer with this code.
        budgets_fail: Option<(usize, u16)>,
        // Its eviction gets no answer in time; the dry-run does.
        unanswered: Option<&'static str>,
        // It stays although its eviction was accepted.
        stays: Option<&'static str>,
        // How often it is still read after that.
        slow: Option<(&'static str, usize)>,
        // Its grace period from the 20th read on.
        hurried: Option<(&'static str, i64)>,
        // No read of a pod is answered once its eviction was accepted.
        mute: bool,
        reads: usize,
        sent: bool,
        // Gone, or without a controller, when its turn comes.
        gone: Option<&'static str>,
        orphaned: Option<&'static str>,
        // Nobody may close the node.
        fixed: bool,
    }

    fn pod(name: &str) -> Value {
        json!({"apiVersion": "v1", "kind": "Pod",
            "metadata": {"namespace": "shop", "name": name, "uid": format!("u-{name}"),
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet", "name": "rs",
                    "uid": "u-rs", "controller": true}]},
            "spec": {"nodeName": "worker-2", "containers": []}, "status": {"phase": "Running"}})
    }

    fn with(mut pod: Value, path: &str, value: Value) -> Value {
        *pod.pointer_mut(path).unwrap() = value;
        pod
    }

    fn finished(name: &str) -> Value {
        with(pod(name), "/status/phase", json!("Succeeded"))
    }

    fn alone(name: &str) -> Value {
        with(pod(name), "/metadata/ownerReferences", json!([]))
    }

    fn of_daemonset(name: &str) -> Value {
        with(
            pod(name),
            "/metadata/ownerReferences/0/kind",
            json!("DaemonSet"),
        )
    }

    const HELD: &str = r#"{"kind":"Status","apiVersion":"v1","metadata":{},"status":"Failure",
        "message":"Cannot evict pod as it would violate the pod's disruption budget.",
        "reason":"TooManyRequests","details":{"causes":[{"reason":"DisruptionBudget",
        "message":"The disruption budget web needs 2 healthy pods and has 2 currently"}]},"code":429}"#;
    const TIMED_OUT: &str = r#"{"kind":"Status","apiVersion":"v1","metadata":{},"status":"Failure",
        "message":"Timeout: request did not complete within the allotted timeout",
        "reason":"Timeout","code":504}"#;
    const NOT_FOUND: &str =
        r#"{"kind":"Status","status":"Failure","reason":"NotFound","code":404,"message":"no"}"#;
    const ACCEPTED: &str =
        r#"{"kind":"Status","apiVersion":"v1","metadata":{},"status":"Success","code":201}"#;

    fn leaked(value: Value) -> &'static str {
        Box::leak(value.to_string().into_boxed_str())
    }

    impl Fake {
        fn of(pods: Vec<Value>) -> Self {
            Self {
                pods,
                ..Self::default()
            }
        }

        fn answer(&mut self, request: &str) -> (u16, &'static str) {
            let list = |kind: &str, items: &[Value]| {
                leaked(json!({"apiVersion": "v1", "kind": kind, "metadata": {}, "items": items}))
            };
            let node = |closed: bool| {
                leaked(json!({"apiVersion": "v1", "kind": "Node",
                    "metadata": {"name": "worker-2", "uid": "u-n"},
                    "spec": {"unschedulable": closed}}))
            };
            let dry = request.contains("dryRun=All");
            if request.starts_with("PATCH ") && self.fixed {
                return (
                    403,
                    r#"{"kind":"Status","status":"Failure","reason":"Forbidden","code":403,"message":"nodes \"worker-2\" is forbidden: User \"half\" cannot patch resource \"nodes\" in API group \"\" at the cluster scope"}"#,
                );
            }
            if request.starts_with("PATCH ") {
                if !dry {
                    self.closed = true;
                    self.pods.extend(self.late.take());
                }
                return (200, node(self.closed));
            }
            if request.contains("/nodes/worker-2") {
                return (200, node(self.closed));
            }
            if request.contains("/namespaces/shop/poddisruptionbudgets") {
                if self.budgets.is_empty() {
                    return (
                        403,
                        r#"{"kind":"Status","status":"Failure","reason":"Forbidden","code":403,"message":"no"}"#,
                    );
                }
                if let Some(left) = &mut self.room_after {
                    *left -= 1;
                    if *left == 0 {
                        (self.held, self.room_after) = (None, None);
                        self.budgets[0]["status"]["disruptionsAllowed"] = json!(1);
                    }
                }
                if let Some((left, code)) = &mut self.budgets_fail {
                    *left = left.saturating_sub(1);
                    if *left == 0 {
                        return (
                            *code,
                            leaked(json!({"kind": "Status", "status": "Failure", "code": *code,
                                "message": "etcd is slow"})),
                        );
                    }
                }
                return (200, list("PodDisruptionBudgetList", &self.budgets));
            }
            if request.contains("/poddisruptionbudgets") {
                let mut budgets = self.budgets.clone();
                if self.gap {
                    budgets[0]["status"]["expectedPods"] = json!(3);
                }
                return (200, list("PodDisruptionBudgetList", &budgets));
            }
            if request.contains("/pods?") {
                return (200, list("PodList", &self.pods));
            }
            let name = request.split("/pods/").nth(1).unwrap();
            let name = name.split(['/', '?', ' ']).next().unwrap().to_owned();
            if self.gone == Some(&name) {
                self.pods.retain(|p| p["metadata"]["name"] != name);
            }
            let Some(at) = self.pods.iter().position(|p| p["metadata"]["name"] == name) else {
                return (404, NOT_FOUND);
            };
            if request.starts_with("GET ") && self.sent {
                self.reads += 1;
                if self.mute {
                    return (500, r#"{"message":"etcd is slow","code":500}"#);
                }
                if let Some((_, grace)) =
                    self.hurried.filter(|(n, _)| *n == name && self.reads == 20)
                {
                    self.pods[at]["metadata"]["deletionGracePeriodSeconds"] = json!(grace);
                }
            }
            if let (true, Some((slow, left))) = (request.starts_with("GET "), &mut self.slow)
                && *slow == name
            {
                *left -= 1;
                if *left == 0 {
                    self.pods.remove(at);
                    return (404, NOT_FOUND);
                }
            }
            if request.starts_with("GET ") {
                if self.orphaned == Some(&name) {
                    self.pods[at]["metadata"]["ownerReferences"] = json!([]);
                }
                return (200, leaked(self.pods[at].clone()));
            }
            if self.held == Some((&name, dry)) {
                return (429, HELD);
            }
            if !dry && self.unanswered == Some(&name) {
                return (504, TIMED_OUT);
            }
            let slow = self.slow.is_some_and(|(slow, _)| slow == name);
            self.sent |= !dry;
            if !dry && !slow && self.stays != Some(&name) {
                self.pods.remove(at);
            }
            (201, ACCEPTED)
        }
    }

    struct Ran {
        result: Result<Result<Drained, NotDrained>>,
        told: Vec<Progress>,
        // Every request that is not a read, without its protocol.
        writes: Vec<String>,
        lines: Vec<String>,
    }

    impl Ran {
        fn drained(&self) -> &Drained {
            self.result.as_ref().unwrap().as_ref().unwrap()
        }

        fn headline(&self) -> String {
            self.drained().headline().1
        }

        fn sent(&self) -> Vec<&str> {
            let short = |w: &'_ String| -> &'static str {
                let line = w.lines().next().unwrap();
                let line = line.split(" HTTP").next().unwrap();
                Box::leak(line.replace("/api/v1/", "").into_boxed_str())
            };
            self.writes.iter().map(short).collect()
        }
    }

    // `halt` is told every step and may answer it.
    fn run(test: &str, fake: Fake, halt: impl Fn(&Progress) -> Option<Halt> + Sync) -> Ran {
        run_at(QUICK, test, fake, halt)
    }

    fn run_at(
        pace: Pace,
        test: &str,
        mut fake: Fake,
        halt: impl Fn(&Progress) -> Option<Halt> + Sync,
    ) -> Ran {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub_with(move |request| fake.answer(request));
        let path = scratch(&format!("drain-{test}"));
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let (stop, halted) = watch::channel(Halt::Go);
        let told = Mutex::new(Vec::new());
        let tell = |progress: Progress| {
            if let Some(halt) = halt(&progress) {
                stop.send_replace(halt);
            }
            told.lock().unwrap().push(progress);
        };
        let node = ("worker-2", "u-n");
        let result = runtime.block_on(drain(&ops, node, halted, pace, tell));
        let lines = outcomes(&path);
        clean(&path);
        Ran {
            result,
            told: told.into_inner().unwrap(),
            writes: requests
                .try_iter()
                .filter(|r| !r.starts_with("GET "))
                .collect(),
            lines,
        }
    }

    fn go(_: &Progress) -> Option<Halt> {
        None
    }

    fn names(pods: &[PodRef]) -> Vec<&str> {
        pods.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn a_drain_closes_the_node_then_evicts_one_pod_after_the_other_and_the_finished_last() {
        let pods = vec![finished("done"), of_daemonset("agent"), pod("a"), pod("b")];
        let ran = run("whole", Fake::of(pods), go);
        assert_eq!(
            ran.sent(),
            [
                "PATCH nodes/worker-2?&dryRun=All&fieldManager=k8rs",
                "PATCH nodes/worker-2?&fieldManager=k8rs",
                "POST namespaces/shop/pods/a/eviction?&dryRun=All",
                "POST namespaces/shop/pods/a/eviction?",
                "POST namespaces/shop/pods/b/eviction?&dryRun=All",
                "POST namespaces/shop/pods/b/eviction?",
                "POST namespaces/shop/pods/done/eviction?&dryRun=All",
                "POST namespaces/shop/pods/done/eviction?",
            ]
        );
        for body in &ran.writes[2..4] {
            assert!(body.contains(r#""preconditions":{"uid":"u-a"}"#), "{body}");
            assert!(!body.contains("gracePeriodSeconds"), "{body}");
        }
        let tried = "dry-run: Dry-run passed: Kubernetes would accept this.";
        let evicted = [tried, "sending", "Done."];
        let mut lines = vec![tried, "sending", "Done."];
        lines.extend(evicted.iter().cycle().take(9));
        lines.push("worker-2 is drained: 2 pods evicted, 1 finished pod removed.");
        assert_eq!(ran.lines, lines);
        assert_eq!(ran.drained().end, End::Done);
        assert!(ran.drained().left.is_empty());
        assert_eq!(
            (ran.drained().of_daemonsets, ran.drained().of_the_node),
            (1, 0)
        );
        let last = ran.told.iter().rfind(|p| p.gone == 1).unwrap();
        assert_eq!(
            (last.total, last.more),
            (2, 0),
            "the finished one is no move"
        );
        assert_eq!(names(&last.last), ["a"]);
        assert_eq!(last.now.as_ref().unwrap().name, "b");
        assert!(ran.told.iter().any(|p| p.waited.is_some()));
    }

    // The question may have been about a closed node, which somebody opened since.
    #[test]
    fn an_open_node_is_not_closed_before_a_dry_run_allowed_it() {
        let fake = Fake {
            fixed: true,
            ..Fake::of(vec![pod("a")])
        };
        let ran = run("fixed", fake, go);
        assert_eq!(
            ran.sent(),
            ["PATCH nodes/worker-2?&dryRun=All&fieldManager=k8rs"]
        );
        let (refused, _) = ran.result.unwrap().unwrap_err();
        let says = "You may not do this: 403, patch nodes.";
        assert_eq!((refused.ok, refused.message.as_str()), (false, says));
        assert_eq!(ran.lines, [format!("dry-run: {says}")]);
    }

    // The audit log takes no line for the first eviction that `answer` gets, and every line after it.
    fn line_lost(
        test: &str,
        mut answer: impl FnMut(&str) -> (u16, &'static str) + Send + 'static,
    ) -> Drained {
        let runtime = Runtime::new().unwrap();
        let path = scratch(&format!("drain-line-lost-{test}"));
        let log = path.clone();
        let mut lost = false;
        let (url, _requests) = stub_with(move |request| {
            let evicts = request.starts_with("POST ") && !request.contains("dryRun=All");
            if log.is_dir() {
                std::fs::remove_dir(&log).unwrap();
            }
            if evicts && !std::mem::replace(&mut lost, true) {
                std::fs::remove_file(&log).unwrap();
                std::fs::create_dir(&log).unwrap();
            }
            answer(request)
        });
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let (_stop, halt) = watch::channel(Halt::Go);
        let node = ("worker-2", "u-n");
        let result = runtime.block_on(drain(&ops, node, halt, QUICK, |_| {}));
        clean(&path);
        result.unwrap().unwrap()
    }

    fn says_lost(drained: &Drained) -> bool {
        let told = drained.unlogged.as_deref().unwrap_or_default();
        told.starts_with("The audit log has no line for this result: ")
    }

    #[test]
    fn a_line_the_audit_log_did_not_take_is_said_also_when_the_pod_went_anyway() {
        let mut fake = Fake::of(vec![pod("a")]);
        let drained = line_lost("gone", move |request| {
            let answer = fake.answer(request);
            if request.starts_with("POST ") && !request.contains("dryRun=All") {
                return (500, r#"{"message":"etcd is slow","code":500}"#);
            }
            answer
        });
        assert_eq!(drained.end, End::Done);
        assert!(says_lost(&drained), "{:?}", drained.unlogged);
    }

    #[test]
    fn a_line_lost_for_a_refused_eviction_is_said_once() {
        let mut fake = Fake {
            held: Some(("b", false)),
            room_after: Some(3),
            ..held(0, 1)
        };
        let drained = line_lost("again", move |request| fake.answer(request));
        assert_eq!(drained.end, End::Done);
        assert!(says_lost(&drained), "{:?}", drained.unlogged);

        let mut fake = Fake {
            unanswered: Some("a"),
            ..Fake::of(vec![pod("a")])
        };
        let drained = line_lost("ended", move |request| fake.answer(request));
        assert!(matches!(drained.end, End::Refused(Some(_), _)));
        assert!(says_lost(&drained), "{:?}", drained.unlogged);
        let (_, headline) = drained.headline();
        assert!(
            !headline.contains("The audit log has no line"),
            "{headline}"
        );
    }

    type Halted = (
        Result<Result<Drained, NotDrained>>,
        Vec<String>,
        Vec<String>,
    );

    // Halts while the server answers the first request that `at` takes; with the writes it got.
    fn halted_at(
        test: &str,
        how: Halt,
        mut at: impl FnMut(&str) -> bool + Send + 'static,
    ) -> Halted {
        let runtime = Runtime::new().unwrap();
        let path = scratch(&format!("drain-quit-{test}"));
        let mut fake = Fake::of(vec![pod("a"), pod("b")]);
        let (stop, halt) = watch::channel(Halt::Go);
        let (url, requests) = stub_with(move |request| {
            if at(request) {
                stop.send_replace(how);
            }
            fake.answer(request)
        });
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let node = ("worker-2", "u-n");
        let result = runtime.block_on(drain(&ops, node, halt, QUICK, |_| {}));
        let lines = outcomes(&path);
        clean(&path);
        let writes = requests.try_iter().filter(|r| !r.starts_with("GET "));
        (result, writes.collect(), lines)
    }

    fn nth_read(nth: usize) -> impl FnMut(&str) -> bool + Send + 'static {
        let mut reads = 0;
        move |request| {
            reads += usize::from(request.starts_with("GET ") && request.contains("/pods/a"));
            reads == nth
        }
    }

    fn quit_at_read(test: &str, nth: usize) -> (Drained, Vec<String>, Vec<String>) {
        let (result, mut writes, lines) = halted_at(test, Halt::Quit, nth_read(nth));
        writes.retain(|r| r.starts_with("POST "));
        (result.unwrap().unwrap(), writes, lines)
    }

    #[test]
    fn a_stop_right_before_a_call_is_sent_takes_it_back() {
        for how in [Halt::Stop, Halt::Left] {
            let (result, writes, _) = halted_at(&format!("evict-{how:?}"), how, nth_read(2));
            let drained = result.unwrap().unwrap();
            assert_eq!((drained.evicted, drained.total), (0, 2), "{how:?}");
            let evicted = |r: &String| r.starts_with("POST ") && !r.contains("dryRun=All");
            assert!(!writes.iter().any(evicted), "{how:?}: {writes:?}");

            let dry_cordon = |r: &str| r.starts_with("PATCH ") && r.contains("dryRun=All");
            let (result, writes, lines) = halted_at(&format!("cordon-{how:?}"), how, dry_cordon);
            assert_eq!(writes.len(), 1, "{how:?}: the node was closed: {writes:?}");
            assert_eq!(lines.last().map(String::as_str), Some("cancelled"));
            let (refused, _) = result.unwrap().unwrap_err();
            assert_eq!(refused.message, NOTHING);
        }
    }

    #[test]
    fn leaving_before_an_eviction_was_sent_takes_it_back() {
        for (test, nth, tried) in [("check", 1, 0), ("apply", 2, 1)] {
            let (drained, posts, lines) = quit_at_read(test, nth);
            assert_eq!(drained.end, End::Stopped, "{test}");
            assert_eq!(names(&drained.left), ["a", "b"]);
            assert_eq!(posts.len(), tried, "{posts:?}");
            assert!(posts.iter().all(|r| r.contains("dryRun=All")), "{posts:?}");
            assert_eq!(lines[lines.len() - 2], "cancelled", "{lines:?}");
        }
    }

    #[test]
    fn a_refused_drain_brings_the_plan_that_names_the_pods() {
        let ran = run("names", Fake::of(vec![pod("a"), alone("tool")]), go);
        let (_, plan) = ran.result.unwrap().unwrap_err();
        let plan = plan.expect("the plan of now");
        assert_eq!(plan.drain.lost()[0].name, "tool");
    }

    #[test]
    fn a_pod_of_two_budgets_is_not_called_a_full_budget() {
        let budget = |name: &str, app: &str, allowed: i32| {
            let budget = json!({"metadata": {"namespace": "shop", "name": name},
                "spec": {"selector": {"matchLabels": {"app": app}}},
                "status": {"disruptionsAllowed": allowed, "currentHealthy": 2,
                    "desiredHealthy": 1, "expectedPods": 2}});
            k8s_openapi::serde_json::from_value(budget).unwrap()
        };
        let labelled = |name: &str, app: &str| {
            let mut pod = pod(name);
            pod["metadata"]["labels"] = json!({"app": app});
            pod["status"]["conditions"] = json!([{"type": "Ready", "status": "True"}]);
            pod
        };
        let budgets = [
            budget("a", "web", 1),
            budget("b", "web", 1),
            budget("c", "db", 0),
        ];
        let warned = |pods: &[Value]| {
            let mut plan = plan(pods, false);
            let node = json!({"metadata": {"name": "worker-2"}});
            let node = k8s_openapi::serde_json::from_value(node).unwrap();
            let pods: Vec<_> = pods
                .iter()
                .map(|p| k8s_openapi::serde_json::from_value(p.clone()).unwrap())
                .collect();
            plan.drain = NodeDrain::of(&node, &pods, &budgets, false);
            plan.warnings(false)
        };
        assert_eq!(
            warned(&[labelled("w", "web")]),
            [
                "1 pod matches more than one budget, so Kubernetes refuses to evict it. The drain will stop there."
            ]
        );
        assert_eq!(
            warned(&[
                labelled("w", "web"),
                labelled("v", "web"),
                labelled("d", "db")
            ]),
            [
                "The drain waits up to 5 minutes at a budget that has no room right now: shop/c.",
                "2 pods match more than one budget, so Kubernetes refuses to evict them. The drain will stop there."
            ]
        );
    }

    #[test]
    fn a_budget_with_room_for_fewer_pods_than_leave_is_a_warning() {
        let budget = |name: &str, allowed: i32, policy: Value| {
            let budget = json!({"metadata": {"namespace": "shop", "name": name},
                "spec": {"selector": {"matchLabels": {"app": name}},
                    "unhealthyPodEvictionPolicy": policy},
                "status": {"disruptionsAllowed": allowed, "currentHealthy": 3,
                    "desiredHealthy": 2}});
            k8s_openapi::serde_json::from_value(budget).unwrap()
        };
        let labelled = |name: &str, app: &str, ready: &str| {
            let mut pod = pod(name);
            pod["metadata"]["labels"] = json!({"app": app});
            pod["status"]["conditions"] = json!([{"type": "Ready", "status": ready}]);
            pod
        };
        let warned = |pods: &[Value], budgets: &[_]| {
            let node = json!({"metadata": {"name": "worker-2"}});
            let node = k8s_openapi::serde_json::from_value(node).unwrap();
            let of = |p: &Value| k8s_openapi::serde_json::from_value(p.clone()).unwrap();
            let all: Vec<_> = pods.iter().map(of).collect();
            let mut plan = plan(pods, false);
            plan.drain = NodeDrain::of(&node, &all, budgets, false);
            plan.warnings(false)
        };
        let web = |n: usize, ready: &str| -> Vec<Value> {
            let one = |i: usize| labelled(&format!("web-{i}"), "web", ready);
            (0..n).map(one).collect()
        };
        let one = || budget("web", 1, Value::Null);
        assert_eq!(
            warned(&web(2, "True"), &[one()]),
            [
                "The drain waits up to 5 minutes for each new pod to be ready. The budget shop/web allows \
                 1 eviction right now and has 2 pods here."
            ]
        );
        assert_eq!(
            warned(&web(3, "True"), &[budget("web", 2, Value::Null)])[0],
            "The drain waits up to 5 minutes for each new pod to be ready. The budget shop/web allows \
             2 evictions right now and has 3 pods here."
        );
        assert!(warned(&web(1, "True"), &[one()]).is_empty());
        // The server lets these go without counting them.
        assert!(warned(&web(3, "False"), &[one()]).is_empty());
        let mut mixed = web(1, "True");
        mixed.push(labelled("new", "web", "False"));
        assert!(warned(&mixed, &[budget("web", 1, json!("AlwaysAllow"))]).is_empty());

        let mut both = web(2, "True");
        both.extend(["d1", "d2"].map(|n| labelled(n, "db", "True")));
        assert_eq!(
            warned(&both, &[budget("db", 1, Value::Null), one()]),
            [
                "The drain waits up to 5 minutes for each new pod to be ready. These budgets have too little \
                 room for their pods right now: shop/db, shop/web."
            ]
        );
        // One that is full says more, and is told once.
        assert_eq!(
            warned(&both, &[budget("db", 0, Value::Null), one()]),
            [
                "The drain waits up to 5 minutes at a budget that has no room right now: \
                 shop/db.",
                "The drain waits up to 5 minutes for each new pod to be ready. The budget shop/web allows \
                 1 eviction right now and has 2 pods here."
            ]
        );
    }

    #[test]
    fn a_closed_node_is_drained_without_a_cordon() {
        let fake = Fake {
            closed: true,
            ..Fake::of(vec![pod("a")])
        };
        let ran = run("closed", fake, go);
        assert_eq!(ran.drained().end, End::Done);
        assert_eq!(ran.sent().len(), 2);
        assert!(ran.sent().iter().all(|r| r.starts_with("POST ")));
    }

    #[test]
    fn after_a_refused_eviction_nothing_else_is_sent_and_the_budget_is_named() {
        for dry in [true, false] {
            let fake = Fake {
                held: Some(("b", dry)),
                ..Fake::of(vec![pod("a"), pod("b"), pod("c")])
            };
            let ran = run(&format!("held-{dry}"), fake, go);
            let b = "namespaces/shop/pods/b/eviction?";
            let of_b = ran.sent().iter().filter(|r| r.contains(b)).count();
            assert_eq!(of_b, if dry { 1 } else { 2 });
            assert!(!ran.sent().iter().any(|r| r.contains("/pods/c/")));
            let says = "Stopped at shop/b: the budget shop/web allows no eviction now.";
            assert_eq!(ran.headline(), says);
            assert_eq!(names(&ran.drained().left), ["b", "c"]);
            let details = ran.drained().details().join("\n");
            assert!(details.contains("1 of 3 pods was evicted."), "{details}");
            assert!(details.contains("shop/b, shop/c"), "{details}");
            assert!(details.contains("The node stays closed"), "{details}");
            assert!(ran.lines.last().unwrap().starts_with(says));
        }
    }

    // `b` is held by the budget `web`, which has `allowed` room and wants `wanted` of its 2 pods.
    fn held(allowed: i32, wanted: i32) -> Fake {
        let mut b = pod("b");
        b["metadata"]["labels"] = json!({"app": "web"});
        b["status"]["conditions"] = json!([{"type": "Ready", "status": "True"}]);
        Fake {
            held: Some(("b", true)),
            budgets: vec![json!({"metadata": {"namespace": "shop", "name": "web"},
                "spec": {"selector": {"matchLabels": {"app": "web"}}},
                "status": {"disruptionsAllowed": allowed, "currentHealthy": 1,
                    "desiredHealthy": wanted, "expectedPods": 2}})],
            ..Fake::of(vec![pod("a"), b, pod("c")])
        }
    }

    fn sent_for(ran: &Ran, name: &str) -> (usize, usize) {
        let of = format!("/pods/{name}/eviction?");
        let sent = ran.sent();
        let (dry, real): (Vec<&str>, Vec<&str>) = sent
            .into_iter()
            .filter(|r| r.contains(&of))
            .partition(|r| r.contains("dryRun=All"));
        (dry.len(), real.len())
    }

    #[test]
    fn a_pod_waits_for_room_in_its_budget_and_is_then_sent_once() {
        let fake = Fake {
            room_after: Some(5),
            ..held(0, 1)
        };
        let ran = run_at(ROOMY, "room", fake, go);
        assert_eq!(ran.drained().end, End::Done);
        assert_eq!(
            sent_for(&ran, "b"),
            (2, 1),
            "one more dry-run, one eviction"
        );
        let shown = ran.told.iter().filter_map(|p| p.held.as_ref());
        assert!(shown.clone().count() >= 4 && shown.clone().all(|(name, ..)| name == "shop/web"));
        let refused = ran
            .lines
            .iter()
            .filter(|l| l.contains("allows no eviction now."));
        assert_eq!(refused.count(), 1, "{:?}", ran.lines);
        let after = ran.told.iter().skip_while(|p| p.held.is_none());
        assert!(
            after
                .skip_while(|p| p.held.is_some())
                .all(|p| p.held.is_none())
        );
    }

    #[test]
    fn a_budget_that_never_has_room_is_not_waited_for() {
        let ran = run("never", held(0, 2), go);
        assert_eq!(
            ran.headline(),
            "Stopped at shop/b: the budget shop/web never has room for an eviction."
        );
        assert_eq!(sent_for(&ran, "b"), (1, 0));
        assert!(ran.told.iter().all(|p| p.held.is_none()));
    }

    #[test]
    fn a_budget_that_cannot_be_read_any_more_is_not_called_full() {
        let start = std::time::Instant::now();
        let fake = Fake {
            budgets_fail: Some((2, 403)),
            ..held(0, 1)
        };
        let ran = run_at(ROOMY, "denied-later", fake, go);
        assert_eq!(
            ran.headline(),
            "Stopped at shop/b: its budget could not be read.\n\
             you may not list poddisruptionbudgets (403)"
        );
        assert!(start.elapsed() < SOON, "at once");
        let waits = ran.told.iter().filter(|p| p.held.is_some());
        assert_eq!(waits.count(), 1, "not read again after the refusal");
        let fake = Fake {
            budgets_fail: Some((1, 401)),
            ..held(0, 1)
        };
        let headline = run("login-gone", fake, go).headline();
        let says = "Stopped at shop/b: its budget could not be read.\n";
        assert!(headline.starts_with(says), "{headline}");
        for from in [1, 2] {
            let fake = Fake {
                budgets_fail: Some((from, 500)),
                ..held(0, 1)
            };
            let ran = run(&format!("unread-{from}"), fake, go);
            let headline = ran.headline();
            assert!(
                headline.starts_with("Stopped at shop/b: its budget could not be read.\n")
                    && headline.contains("etcd is slow"),
                "{headline}"
            );
            let waits = ran.told.iter().filter(|p| p.held.is_some());
            assert!(waits.count() > 2, "one failed read does not end it");
            assert_eq!(sent_for(&ran, "b"), (1, 0));
        }
    }

    #[test]
    fn a_budget_whose_new_pod_is_not_made_yet_is_waited_for() {
        let fake = Fake {
            gap: true,
            room_after: Some(4),
            ..held(0, 2)
        };
        let ran = run_at(ROOMY, "gap", fake, go);
        assert_eq!(ran.drained().end, End::Done, "{}", ran.headline());
        assert_eq!(sent_for(&ran, "b"), (2, 1));
    }

    #[test]
    fn the_wait_for_a_budget_has_an_end_in_time_and_in_tries() {
        let ran = run("no-room", held(0, 1), go);
        let says = "Stopped at shop/b: the budget shop/web had no room for 0 s.";
        assert_eq!(ran.headline(), says);
        assert_eq!(sent_for(&ran, "b"), (1, 0), "only read");
        assert_eq!(names(&ran.drained().left), ["b", "c"]);
        // The budget says that it has room, the server refuses all the same.
        let ran = run("tries", held(1, 1), go);
        let says = "Stopped at shop/b: the budget shop/web allows no eviction now.";
        assert_eq!(ran.headline(), says);
        assert_eq!(sent_for(&ran, "b"), (4, 0), "3 more");
    }

    #[test]
    fn a_stop_ends_the_wait_for_a_budget_at_once() {
        for (how, end) in [(Halt::Stop, End::Stopped), (Halt::Left, End::Left)] {
            let start = std::time::Instant::now();
            let stop = |p: &Progress| p.held.as_ref().map(|_| how);
            // It ends the pause between two reads too.
            let pace = Pace {
                room_poll: LONG,
                ..ROOMY
            };
            let ran = run_at(pace, &format!("held-{how:?}"), held(0, 1), stop);
            assert!(start.elapsed() < SOON, "{how:?}");
            assert_eq!(ran.drained().end, end);
            assert_eq!(sent_for(&ran, "b"), (1, 0));
            assert_eq!(names(&ran.drained().left), ["b", "c"]);
        }
    }

    #[test]
    fn an_eviction_without_an_answer_is_not_sent_again_and_ends_the_drain() {
        let fake = Fake {
            unanswered: Some("a"),
            ..Fake::of(vec![pod("a"), pod("b")])
        };
        let ran = run("unanswered", fake, go);
        let says = "Stopped at shop/a: No answer. It may have been done";
        assert!(ran.headline().starts_with(says), "{}", ran.headline());
        let sent = ran.sent();
        let of_a = sent.iter().filter(|r| r.contains("/pods/a/eviction?"));
        assert_eq!(of_a.filter(|r| !r.contains("dryRun")).count(), 1);
        assert!(!sent.iter().any(|r| r.contains("/pods/b/")));
        assert_eq!(names(&ran.drained().left), ["a", "b"]);
        assert!(ran.lines.last().unwrap().starts_with(says));
    }

    #[test]
    fn a_pod_that_does_not_go_ends_the_drain() {
        let fake = Fake {
            stays: Some("a"),
            ..Fake::of(vec![pod("a"), pod("b")])
        };
        let ran = run("stays", fake, go);
        assert_eq!(ran.headline(), "shop/a is still stopping after 0 s.");
        assert_eq!(ran.drained().headline().0, Mark::Warn);
        assert!(!ran.sent().iter().any(|r| r.contains("/pods/b/")));
        assert_eq!(names(&ran.drained().left), ["a", "b"]);
    }

    fn slow_pod(name: &str, grace: i64) -> Value {
        let mut slow = pod(name);
        slow["metadata"]["deletionGracePeriodSeconds"] = json!(grace);
        slow
    }

    #[test]
    fn a_pod_is_waited_for_as_long_as_it_may_take_to_stop() {
        let limit = |grace| PACE.limit(grace).as_secs();
        let of = [None, Some(-1), Some(30), Some(90), Some(300), Some(3600)].map(limit);
        assert_eq!(of, [120, 120, 120, 120, 330, 900]);
        assert_eq!(limit(Some(i64::MAX)), 900);
        // Longer than the least wait, which would end it at 60 ms.
        let fake = Fake {
            slow: Some(("a", 100)),
            ..Fake::of(vec![slow_pod("a", 3), pod("b")])
        };
        let ran = run("slow", fake, go);
        assert_eq!(ran.drained().end, End::Done);
        let limits = ran.told.iter().filter_map(|p| p.waited);
        assert!(limits.clone().any(|(waited, _)| waited > QUICK.least));
        assert!(limits.clone().any(|(_, limit)| limit.as_secs() == 3));
    }

    #[test]
    fn a_shorter_grace_period_does_not_end_the_wait() {
        let fake = Fake {
            slow: Some(("a", 100)),
            hurried: Some(("a", 0)),
            ..Fake::of(vec![slow_pod("a", 3)])
        };
        assert_eq!(run("hurried", fake, go).drained().end, End::Done);
    }

    #[test]
    fn a_stop_is_told_as_one_also_when_the_pod_cannot_be_read() {
        let fake = Fake {
            stays: Some("a"),
            mute: true,
            ..Fake::of(vec![pod("a")])
        };
        let stop = |p: &Progress| p.waited.map(|_| Halt::Stop);
        assert_eq!(run("stop-mute", fake, stop).drained().end, End::Stopped);
    }

    #[test]
    fn a_stop_does_not_wait_for_the_long_time_that_a_pod_may_take() {
        let fake = Fake {
            stays: Some("a"),
            ..Fake::of(vec![slow_pod("a", 4), pod("b")])
        };
        let start = std::time::Instant::now();
        let stop = |p: &Progress| p.waited.map(|_| Halt::Stop);
        let ran = run("stop-slow", fake, stop);
        assert!(start.elapsed() < Duration::from_secs(3));
        assert_eq!(ran.headline(), "Stopped by you after 0 of 2 pods.");
        assert_eq!(names(&ran.drained().left), ["a", "b"]);
    }

    #[test]
    fn a_stop_finishes_the_pod_on_its_way_and_sends_no_other() {
        let stop = |p: &Progress| p.waited.map(|_| Halt::Stop);
        let ran = run("stop", Fake::of(vec![pod("a"), pod("b")]), stop);
        assert_eq!(ran.headline(), "Stopped by you after 1 of 2 pods.");
        assert!(!ran.sent().iter().any(|r| r.contains("/pods/b/")));
        assert_eq!(names(&ran.drained().left), ["b"]);
    }

    #[test]
    fn a_drain_whose_context_was_left_stops_and_does_not_say_that_the_user_did_it() {
        let left = |p: &Progress| p.waited.map(|_| Halt::Left);
        let ran = run("left", Fake::of(vec![pod("a"), pod("b")]), left);
        let says = "Stopped after 1 of 2 pods: its connection was left.";
        assert_eq!(ran.headline(), says);
        assert!(!ran.sent().iter().any(|r| r.contains("/pods/b/")));
        assert!(ran.lines.last().unwrap().starts_with(says));
        let nothing_to_move = Drained {
            total: 0,
            evicted: 0,
            ..drained(End::Left)
        };
        let says = "Stopped: its connection was left.";
        assert_eq!(nothing_to_move.headline().1, says);
    }

    #[test]
    fn a_stop_before_an_eviction_is_sent_takes_it_back() {
        let stop = |p: &Progress| (p.now.is_some() && p.waited.is_none()).then_some(Halt::Stop);
        let ran = run("stop-dry", Fake::of(vec![pod("a")]), stop);
        assert_eq!(ran.headline(), "Stopped by you after 0 of 1 pod.");
        assert!(ran.sent().iter().all(|r| !r.ends_with("eviction?")));
        assert_eq!(names(&ran.drained().left), ["a"]);
    }

    #[test]
    fn leaving_does_not_wait_for_the_pod_that_is_stopping() {
        let fake = Fake {
            stays: Some("a"),
            ..Fake::of(vec![pod("a"), pod("b")])
        };
        let ran = run("quit", fake, |p| p.waited.map(|_| Halt::Quit));
        assert_eq!(ran.drained().end, End::Stopped);
        assert_eq!(names(&ran.drained().left), ["a", "b"]);
        assert!(!ran.sent().iter().any(|r| r.contains("/pods/b/")));
    }

    #[test]
    fn a_node_with_a_pod_that_would_be_lost_is_not_even_closed() {
        let ran = run("lost", Fake::of(vec![pod("a"), alone("b")]), go);
        let (refused, _) = ran.result.unwrap().unwrap_err();
        let says = "k8rs does not drain this node: 1 of its pods would be lost.";
        assert_eq!((refused.ok, refused.message.as_str()), (false, says));
        assert!(ran.writes.is_empty(), "{:?}", ran.writes);
        assert_eq!(ran.lines, [format!("refused: {says}")]);
    }

    #[test]
    fn a_pod_that_came_while_the_node_was_closed_goes_too_unless_it_would_be_lost() {
        let late = |late| Fake {
            late: Some(late),
            ..Fake::of(vec![pod("a")])
        };
        let ran = run("late", late(pod("b")), go);
        assert_eq!((ran.drained().evicted, ran.drained().total), (2, 2));
        let ran = run("late-lost", late(alone("b")), go);
        assert!(
            ran.sent().iter().all(|r| r.starts_with("PATCH ")),
            "only the node was closed"
        );
        assert_eq!(
            ran.headline(),
            "Stopped before the first pod: shop/b came meanwhile and would be lost."
        );
        assert_eq!(names(&ran.drained().left), ["a", "b"]);
    }

    #[test]
    fn a_pod_that_went_by_itself_is_not_a_failure() {
        let fake = Fake {
            gone: Some("a"),
            ..Fake::of(vec![pod("a"), pod("b")])
        };
        let ran = run("went", fake, go);
        assert_eq!(ran.drained().end, End::Done);
        assert!(!ran.sent().iter().any(|r| r.contains("/pods/a/")));
    }

    #[test]
    fn a_pod_that_lost_its_controller_meanwhile_is_not_evicted() {
        let fake = Fake {
            orphaned: Some("a"),
            ..Fake::of(vec![pod("a")])
        };
        let ran = run("orphaned", fake, go);
        assert_eq!(
            ran.headline(),
            "Stopped at shop/a: nothing would start it again now."
        );
        assert!(
            ran.sent().iter().all(|r| r.starts_with("PATCH ")),
            "only the node was closed"
        );
    }

    #[test]
    fn without_an_audit_log_nothing_is_sent() {
        let runtime = Runtime::new().unwrap();
        let mut fake = Fake::of(vec![pod("a")]);
        let (url, requests) = stub_with(move |request| fake.answer(request));
        let blocked = PathBuf::from("/dev/null/k8rs/audit.log");
        let ops = ops(&runtime, &url, AuditLog::new(Some(blocked)));
        let (_stop, halt) = watch::channel(Halt::Go);
        let node = ("worker-2", "u-n");
        let result = runtime.block_on(drain(&ops, node, halt, QUICK, |_| {}));
        assert!(result.is_err());
        assert!(requests.try_iter().all(|r| r.starts_with("GET ")));
    }

    fn plan(pods: &[Value], closed: bool) -> Plan {
        let pods: Vec<_> = pods
            .iter()
            .map(|p| k8s_openapi::serde_json::from_value(p.clone()).unwrap())
            .collect();
        let node = k8s_openapi::serde_json::from_value(json!({"metadata": {"name": "worker-2"}}));
        Plan {
            closed,
            drain: NodeDrain::of(&node.unwrap(), &pods, &[], false),
            unread: None,
        }
    }

    #[test]
    fn the_question_counts_the_pods_and_says_what_happens_to_them() {
        let one = [pod("a")];
        let two = [pod("a"), pod("b"), finished("done"), of_daemonset("d")];
        for (pods, closed, says) in [
            (
                &two[..],
                false,
                "worker-2 is closed to new pods, then its 2 pods are evicted one after the \
                 other. Their controllers start new ones on other nodes.",
            ),
            (
                &one[..],
                false,
                "worker-2 is closed to new pods, then its pod is evicted. Its controller starts \
                 a new one on another node.",
            ),
            (
                &[],
                false,
                "worker-2 is closed to new pods. It has no pods that have to move.",
            ),
            (
                &two[..],
                true,
                "worker-2 is closed to new pods already. Its 2 pods are evicted one after the \
                 other. Their controllers start new ones on other nodes.",
            ),
            (
                &one[..],
                true,
                "worker-2 is closed to new pods already. Its pod is evicted. Its controller \
                 starts a new one on another node.",
            ),
            (
                &[],
                true,
                "worker-2 is closed to new pods already. It has no pods that have to move.",
            ),
        ] {
            assert_eq!(plan(pods, closed).consequence(), says);
        }
    }

    #[test]
    fn a_pod_with_two_reasons_to_be_lost_counts_once_and_a_budget_does_not_count() {
        let mut both = alone("a");
        both["spec"]["volumes"] = json!([{"name": "v", "emptyDir": {}}]);
        let mut plan = plan(&[both, pod("b"), pod("c")], false);
        let says = "k8rs does not drain this node: 1 of its pods would be lost.";
        assert_eq!(plan.refusal().as_deref(), Some(says));
        let moves = plan.drain.report.evicted.clone();
        let held = |name: &str, pod: usize| Blocker::Pdb {
            namespace: "shop".into(),
            name: name.into(),
            pods: vec![moves[pod].clone()],
        };
        plan.drain.report.blockers = vec![held("web", 1)];
        assert_eq!(plan.refusal(), None);
        assert_eq!(
            plan.warnings(false),
            ["The drain waits up to 5 minutes at a budget that has no room right now: shop/web."]
        );
        plan.drain.report.blockers.push(held("db\u{1b}", 2));
        plan.unread = Some("timed out".into());
        assert_eq!(
            plan.warnings(true),
            [
                "The drain waits up to 5 minutes at each budget that has no room right now: \
                 shop/db\\u{1b}, shop/web.",
                "The budgets could not be checked: timed out. The drain may stop at the first pod \
                 that one of them holds.",
                "No other node can take its pods. The new ones will wait.",
            ]
        );
    }

    fn drained(end: End) -> Drained {
        let left = ["a", "b", "c", "d", "e", "f"].map(|name| PodRef {
            namespace: "shop".into(),
            name: name.into(),
            uid: String::new(),
        });
        Drained {
            node: "worker-2".into(),
            left: if end == End::Done {
                vec![]
            } else {
                left.to_vec()
            },
            end,
            evicted: 8,
            total: 14,
            removed: 1,
            of_daemonsets: 2,
            of_the_node: 0,
            unlogged: None,
        }
    }

    #[test]
    fn the_end_is_said_in_words_with_the_pods_that_are_left() {
        let done = drained(End::Done);
        assert_eq!(
            done.headline(),
            (
                Mark::Ok,
                "worker-2 is drained: 8 pods evicted, 1 finished pod removed.".into()
            )
        );
        assert_eq!(
            done.details(),
            [
                "2 pods of DaemonSets stay.\nThe node stays closed to new pods. Press o on it to \
                 open it again."
            ]
        );
        let stopped = drained(End::Stopped);
        assert_eq!(
            stopped.headline(),
            (Mark::Warn, "Stopped by you after 8 of 14 pods.".into())
        );
        assert_eq!(
            stopped.details(),
            [
                "8 of 14 pods were evicted. Still there:\nshop/a, shop/b, shop/c, shop/d and 2 \
                 more",
                "k8rs does not go on by itself. The node stays closed to new pods: press i \
                 to go on later, or o to open it again.",
            ]
        );
        assert_eq!(
            stopped.summary(),
            "Stopped by you after 8 of 14 pods. Still there: shop/a, shop/b, shop/c, shop/d and \
             2 more. The node stays closed to new pods."
        );
    }

    #[test]
    fn the_pods_that_stay_and_a_drain_with_nothing_to_move_have_their_own_words() {
        let stay = |of_daemonsets, of_the_node| {
            let drained = Drained {
                of_daemonsets,
                of_the_node,
                ..drained(End::Done)
            };
            drained.details()[0].lines().next().unwrap().to_owned()
        };
        assert_eq!(stay(1, 0), "1 pod of a DaemonSet stays.");
        assert_eq!(stay(0, 1), "1 static pod stays.");
        assert_eq!(stay(2, 4), "2 pods of DaemonSets and 4 static pods stay.");
        assert!(stay(0, 0).starts_with("The node stays closed"));
        let nothing = Drained {
            evicted: 0,
            total: 0,
            removed: 0,
            ..drained(End::Done)
        };
        let says = "worker-2 is drained: no pod had to move.";
        assert_eq!(nothing.headline().1, says);
    }
}
