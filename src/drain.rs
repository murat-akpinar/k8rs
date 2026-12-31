use std::collections::{BTreeMap, HashMap, HashSet};

use k8s_openapi::api::core::v1::{Node, Pod};
use k8s_openapi::api::policy::v1::PodDisruptionBudget;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference;

use crate::audit::told_name;
use crate::k8s::{
    MIRROR_ANNOTATION, Mark, Summary, bounded, condition_true, cordoned, cut_text, is_ready,
    labels_match, plain,
};
use crate::owner::controller;

pub const NAMES_SHOWN: usize = 4;

// The texts are as the API sent them, because a later call needs the exact name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PodRef {
    pub namespace: String,
    pub name: String,
    pub uid: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SkipReason {
    DaemonSet,
    Static,
    Finished,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Blocker {
    Pdb {
        namespace: String,
        name: String,
        pods: Vec<PodRef>,
    },
    NoController(PodRef),
    EmptyDir(PodRef),
}

impl Blocker {
    pub fn pods(&self) -> &[PodRef] {
        match self {
            Self::Pdb { pods, .. } => pods,
            Self::NoController(pod) | Self::EmptyDir(pod) => std::slice::from_ref(pod),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrainReport {
    pub evicted: Vec<PodRef>,
    pub skipped: Vec<(PodRef, SkipReason)>,
    pub blockers: Vec<Blocker>,
    pub short: Vec<ShortBudget>,
    // Those of the budgets in `blockers` that can never have room, as the screen tells them.
    pub never: Vec<String>,
}

// Whether the budget of a pod lets it go now.
#[derive(Clone, Debug, PartialEq)]
pub enum Room {
    Free,
    Full(String),
    Never(String),
    // More than one budget: no waiting helps.
    Shared,
}

// A budget that lets some of its leaving pods go, but not all of them at once.
#[derive(Clone, Debug, PartialEq)]
pub struct ShortBudget {
    pub namespace: String,
    pub name: String,
    pub allowed: i32,
    pub pods: usize,
}

fn pod_ref(pod: &Pod) -> PodRef {
    let meta = &pod.metadata;
    PodRef {
        namespace: meta.namespace.clone().unwrap_or_default(),
        name: meta.name.clone().unwrap_or_default(),
        uid: meta.uid.clone().unwrap_or_default(),
    }
}

pub fn node_name(pod: &Pod) -> Option<&str> {
    pod.spec.as_ref().and_then(|s| s.node_name.as_deref())
}

pub fn phase(pod: &Pod) -> &str {
    let status = pod.status.as_ref();
    status.and_then(|s| s.phase.as_deref()).unwrap_or_default()
}

fn skip_reason(pod: &Pod) -> Option<SkipReason> {
    let annotations = pod.metadata.annotations.as_ref();
    // OpenKruise has a DaemonSet of its own, which kubectl does not leave alone.
    let of_daemonset = |o: &OwnerReference| o.kind == "DaemonSet" && o.api_version == "apps/v1";
    if annotations.is_some_and(|a| a.contains_key(MIRROR_ANNOTATION)) {
        Some(SkipReason::Static)
    } else if matches!(phase(pod), "Succeeded" | "Failed") {
        Some(SkipReason::Finished)
    } else if controller(&pod.metadata).is_some_and(of_daemonset) {
        Some(SkipReason::DaemonSet)
    } else {
        None
    }
}

// By a drain: nothing starts it again, or its data goes with it. A finished one has nothing to lose.
pub fn would_be_lost(pod: &Pod) -> bool {
    skip_reason(pod).is_none() && (controller(&pod.metadata).is_none() || has_empty_dir(pod))
}

fn has_empty_dir(pod: &Pod) -> bool {
    let spec = pod.spec.as_ref();
    let mut volumes = spec.and_then(|s| s.volumes.as_ref()).into_iter().flatten();
    volumes.any(|v| v.empty_dir.is_some())
}

// The API server evicts a pending, finished or terminating pod without asking its budget.
fn asks_budget(pod: &Pod) -> bool {
    !matches!(phase(pod), "Pending" | "Succeeded" | "Failed")
        && pod.metadata.deletion_timestamp.is_none()
}

fn budget_covers(pdb: &PodDisruptionBudget, pod: &Pod) -> bool {
    let selector = pdb.spec.as_ref().and_then(|s| s.selector.as_ref());
    let labels = pod.metadata.labels.as_ref();
    selector.is_some_and(|s| labels_match(s, labels.unwrap_or(&Default::default())))
}

// The rules of the API server's eviction call: a pod that is not ready may leave, without being
// counted, when the policy says so or the healthy ones are enough.
fn is_counted(pdb: &PodDisruptionBudget, pod: &Pod) -> bool {
    let status = pdb.status.clone().unwrap_or_default();
    let policy = pdb.spec.as_ref();
    let policy = policy.and_then(|s| s.unhealthy_pod_eviction_policy.as_deref());
    let (healthy, wanted) = (
        status.current_healthy.unwrap_or(0),
        status.desired_healthy.unwrap_or(0),
    );
    let conditions = pod.status.as_ref().and_then(|s| s.conditions.as_deref());
    let ready = condition_true(conditions.unwrap_or_default(), "Ready");
    ready || !(policy == Some("AlwaysAllow") || (healthy >= wanted && wanted > 0))
}

fn allowed(pdb: &PodDisruptionBudget) -> i32 {
    let status = pdb.status.as_ref();
    status.and_then(|s| s.disruptions_allowed).unwrap_or(0)
}

// A budget its controller has not caught up with allows nothing.
fn is_full(pdb: &PodDisruptionBudget) -> bool {
    let seen = pdb.status.as_ref().and_then(|s| s.observed_generation);
    allowed(pdb) <= 0 || seen.unwrap_or(0) < pdb.metadata.generation.unwrap_or(0)
}

// It wants every pod that it counts, so even with all of them ready none may leave.
fn is_never_free(pdb: &PodDisruptionBudget) -> bool {
    let status = pdb.status.clone().unwrap_or_default();
    let (wanted, all) = (status.desired_healthy, status.expected_pods);
    let seen = status.observed_generation.unwrap_or(0) >= pdb.metadata.generation.unwrap_or(0);
    seen && all.is_some_and(|all| all > 0) && wanted >= all
}

fn budget_label(pdb: &PodDisruptionBudget) -> String {
    let meta = &pdb.metadata;
    let namespace = bounded(meta.namespace.as_deref().unwrap_or_default());
    let name = told_name(meta.name.as_deref().unwrap_or_default());
    format!("{namespace}/{name}")
}

pub fn room_for(pod: &Pod, pdbs: &[PodDisruptionBudget]) -> Room {
    let mut over = pdbs.iter().filter(|b| budget_covers(b, pod));
    match (over.next(), over.next()) {
        (Some(_), Some(_)) => Room::Shared,
        (Some(b), None) if asks_budget(pod) && is_counted(b, pod) && is_full(b) => {
            let name = cut_text(&budget_label(b));
            if is_never_free(b) {
                Room::Never(name)
            } else {
                Room::Full(name)
            }
        }
        _ => Room::Free,
    }
}

// --- START FEATURE: drain-report ---
// What `kubectl drain --ignore-daemonsets` would evict, leave or refuse, plus the budgets, which
// its client dry run does not check. `disruptionsAllowed` is read, never recomputed. `evicted` is
// every pod that has to go, the blocked ones too. `pdbs` are sorted by namespace, as their store is.
pub fn drain_report<'a>(
    node: &Node,
    pods: impl IntoIterator<Item = &'a Pod>,
    pdbs: &[PodDisruptionBudget],
) -> DrainReport {
    let name = node.metadata.name.as_deref();
    let here = |p: &&Pod| name.is_some() && node_name(p) == name;
    let mut skipped = Vec::new();
    let mut leaving = Vec::new();
    for pod in pods.into_iter().filter(here) {
        match skip_reason(pod) {
            Some(reason) => skipped.push((pod_ref(pod), reason)),
            None => leaving.push(pod),
        }
    }

    let (budgets, short, never) = budget_blockers(&leaving, pdbs);
    let alone = leaving.iter().filter(|p| controller(&p.metadata).is_none());
    let local = leaving.iter().filter(|p| has_empty_dir(p));
    let blockers = budgets
        .into_iter()
        .chain(alone.map(|p| Blocker::NoController(pod_ref(p))))
        .chain(local.map(|p| Blocker::EmptyDir(pod_ref(p))))
        .collect();

    DrainReport {
        evicted: leaving.iter().map(|p| pod_ref(p)).collect(),
        skipped,
        blockers,
        short,
        never,
    }
}

// The budgets that hold a leaving pod back, those with too little room, in the order they are given,
// and those of the first that never have room.
fn budget_blockers(
    leaving: &[&Pod],
    pdbs: &[PodDisruptionBudget],
) -> (Vec<Blocker>, Vec<ShortBudget>, Vec<String>) {
    debug_assert!(pdbs.is_sorted_by_key(|b| &b.metadata.namespace));
    let mut held: BTreeMap<usize, Vec<PodRef>> = BTreeMap::new();
    let mut let_go: BTreeMap<usize, usize> = BTreeMap::new();
    for pod in leaving.iter().filter(|p| asks_budget(p)) {
        let namespace = &pod.metadata.namespace;
        let first = pdbs.partition_point(|b| b.metadata.namespace < *namespace);
        let same = |(_, b): &(usize, &PodDisruptionBudget)| b.metadata.namespace == *namespace;
        let all = pdbs.iter().enumerate().skip(first).take_while(same);
        // Two decide the answer; a namespace can hold thousands, so no more than are named are kept.
        let over = all.filter(|(_, b)| budget_covers(b, pod));
        let over: Vec<_> = over.take(NAMES_SHOWN + 1).collect();
        // The API server cannot evict a pod of two budgets, whatever they allow.
        for (i, b) in &over {
            if over.len() > 1 || (is_counted(b, pod) && is_full(b)) {
                held.entry(*i).or_default().push(pod_ref(pod));
            } else if is_counted(b, pod) {
                *let_go.entry(*i).or_default() += 1;
            }
        }
    }
    let named = |i: usize| {
        let meta = &pdbs[i].metadata;
        let namespace = meta.namespace.clone().unwrap_or_default();
        (namespace, meta.name.clone().unwrap_or_default())
    };
    let blocker = |(i, pods)| {
        let (namespace, name) = named(i);
        Blocker::Pdb {
            namespace,
            name,
            pods,
        }
    };
    let short = |(i, pods): (usize, usize)| {
        let (namespace, name) = named(i);
        let allowed = allowed(&pdbs[i]);
        let is_short = usize::try_from(allowed).is_ok_and(|n| n < pods);
        is_short.then_some(ShortBudget {
            namespace,
            name,
            allowed,
            pods,
        })
    };
    let never = held.keys().map(|i| &pdbs[*i]).filter(|b| is_never_free(b));
    let never = never.map(budget_label).collect();
    (
        held.into_iter().map(blocker).collect(),
        let_go.into_iter().filter_map(short).collect(),
        never,
    )
}

impl DrainReport {
    // How many pods block; one with two reasons counts once.
    pub fn blocked(&self) -> usize {
        let pods = self.blockers.iter().flat_map(Blocker::pods);
        pods.collect::<HashSet<_>>().len()
    }
}
// --- END FEATURE: drain-report ---

// --- START FEATURE: drain-rows ---
// The report as the Analysis tab words it. Names come raw from the API and are cleaned here.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeDrain {
    // As the API sent it.
    pub name: String,
    pub blocked: usize,
    // No other node is ready and open to new pods.
    pub nowhere_to_go: bool,
    pub report: DrainReport,
}

// What the report could not check; anything but `Nothing` keeps a node from being called safe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unchecked {
    Nothing,
    BudgetsDenied,
    BudgetsUnread,
    // Budgets are known, but the pods or nodes stopped updating.
    OutOfDate,
}

impl Unchecked {
    pub fn budgets(self) -> bool {
        matches!(self, Self::BudgetsDenied | Self::BudgetsUnread)
    }
}

#[derive(Debug, PartialEq)]
pub struct DrainRow {
    pub namespace: String,
    pub name: String,
    pub mark: Mark,
    pub drain: &'static str,
    pub why: String,
    // The names of the budgets that hold the pod, as the screen tells them, all in its namespace; at
    // most `NAMES_SHOWN` + 1.
    pub budgets: Vec<String>,
    // One of the first `NAMES_SHOWN` is not told as the API sent it, so no command can name it.
    pub budgets_changed: bool,
}

#[derive(Default)]
struct Held {
    budgets: Vec<String>,
    changed: bool,
}

pub fn rank(mark: Mark) -> u8 {
    match mark {
        Mark::Error => 0,
        Mark::Warn => 1,
        Mark::Ok => 2,
        Mark::None => 3,
    }
}

pub fn takes_pods(node: &Node) -> bool {
    is_ready(node) && !cordoned(node)
}

// Sorted by mark; `nodes` are sorted by name.
pub fn drain_nodes(
    nodes: &[Node],
    pods: &[Pod],
    pdbs: &[PodDisruptionBudget],
    unchecked: Unchecked,
) -> Vec<NodeDrain> {
    let open = nodes.iter().filter(|n| takes_pods(n)).count();
    let mut on: HashMap<Option<&str>, Vec<&Pod>> = HashMap::new();
    for pod in pods {
        on.entry(node_name(pod)).or_default().push(pod);
    }
    let row = |node: &Node| {
        let name = node.metadata.name.as_deref();
        let here = on.get(&name).into_iter().flatten().copied();
        NodeDrain::of(node, here, pdbs, open == usize::from(takes_pods(node)))
    };
    let mut rows: Vec<NodeDrain> = nodes.iter().map(row).collect();
    rows.sort_by_key(|r| rank(r.mark(unchecked)));
    rows
}

fn budgets_of(report: &DrainReport) -> HashMap<&PodRef, Held> {
    let mut held: HashMap<&PodRef, Held> = HashMap::new();
    for blocker in &report.blockers {
        // Outside the loop over the pods: a name can be very long, and this runs on every draw.
        let budget = match blocker {
            Blocker::Pdb { name, .. } => Some((name, told_name(name))),
            Blocker::NoController(_) | Blocker::EmptyDir(_) => None,
        };
        for pod in blocker.pods() {
            let of_pod = held.entry(pod).or_default();
            if let Some((name, told)) = &budget {
                of_pod.changed |= of_pod.budgets.len() < NAMES_SHOWN && told != *name;
                of_pod.budgets.push(told.clone());
            }
        }
    }
    held
}

fn blocked_why(pod: &PodRef, budgets: &[String], alone: bool) -> String {
    let named = |b: &String| format!("{}/{b}", bounded(&pod.namespace));
    match budgets {
        [one] => format!("budget {} allows no eviction right now", named(one)),
        [] if alone => "no controller: nothing starts it again".into(),
        [] => "its emptyDir data would be lost".into(),
        many => {
            let count = match many.len() {
                n if n > NAMES_SHOWN => format!("more than {NAMES_SHOWN}"),
                n => n.to_string(),
            };
            let names: Vec<String> = many.iter().take(NAMES_SHOWN).map(named).collect();
            let names = names.join(", ");
            format!("{count} budgets match it, so Kubernetes refuses to evict it: {names}")
        }
    }
}

fn skip_why(reason: SkipReason) -> &'static str {
    match reason {
        SkipReason::DaemonSet => "run by a DaemonSet: the drain leaves it",
        SkipReason::Static => "static pod: the node itself runs it",
        SkipReason::Finished => "finished: the drain deletes it and its logs",
    }
}

fn drain_row(pod: &PodRef, mark: Mark, drain: &'static str, why: String) -> DrainRow {
    DrainRow {
        namespace: bounded(&pod.namespace),
        name: bounded(&pod.name),
        mark,
        drain,
        why,
        budgets: Vec::new(),
        budgets_changed: false,
    }
}

// The pods of one node, sorted as docs/screens.md (Marks and order) says.
pub fn drain_rows(node: &NodeDrain, unchecked: Unchecked) -> Vec<DrainRow> {
    let report = &node.report;
    let mut held = budgets_of(report);
    let alone = |b: &Blocker| match b {
        Blocker::NoController(pod) => Some(pod.clone()),
        _ => None,
    };
    let alone: HashSet<PodRef> = report.blockers.iter().filter_map(alone).collect();
    let leaving = report.evicted.iter().map(|pod| match held.remove(pod) {
        Some(Held { budgets, changed }) => {
            let why = blocked_why(pod, &budgets, alone.contains(pod));
            DrainRow {
                budgets,
                budgets_changed: changed,
                ..drain_row(pod, Mark::Error, "blocked", why)
            }
        }
        None if unchecked.budgets() => {
            let why = "budgets could not be checked".into();
            drain_row(pod, Mark::None, "not known", why)
        }
        None if node.nowhere_to_go => {
            let why = "no other node can take its new pod".into();
            drain_row(pod, Mark::Warn, "waits", why)
        }
        None => {
            let why = "its controller starts a new one".into();
            drain_row(pod, Mark::Ok, "can move", why)
        }
    });
    let mut rows: Vec<DrainRow> = leaving.collect();
    let staying = report.skipped.iter();
    rows.extend(staying.map(|(pod, reason)| {
        // Nothing holds a finished pod back, and `kubectl drain` evicts it like the others.
        let drain = match reason {
            SkipReason::Finished => "removed",
            SkipReason::DaemonSet | SkipReason::Static => "stays",
        };
        drain_row(pod, Mark::None, drain, skip_why(*reason).into())
    }));
    rows.sort_by(|a, b| {
        (rank(a.mark), &a.namespace, &a.name).cmp(&(rank(b.mark), &b.namespace, &b.name))
    });
    rows
}

pub fn pods_text(n: usize) -> String {
    format!("{n} {}", if n == 1 { "pod" } else { "pods" })
}

// The first names, and how many more there are.
pub fn listed(names: &[String]) -> String {
    let shown = names[..names.len().min(NAMES_SHOWN)].join(", ");
    match names.len().saturating_sub(NAMES_SHOWN) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

fn name_list(pods: &[&PodRef]) -> String {
    let names = pods.iter().map(|p| format!("{}/{}", p.namespace, p.name));
    listed(&names.collect::<Vec<_>>())
}

// The budgets that are full, with how many pods they hold, and how many pods have more than one.
fn in_the_way(rows: &[DrainRow]) -> (BTreeMap<String, usize>, usize) {
    let mut full = BTreeMap::new();
    for row in rows {
        if let [one] = row.budgets.as_slice() {
            *full.entry(format!("{}/{one}", row.namespace)).or_default() += 1;
        }
    }
    let shared = rows.iter().filter(|r| r.budgets.len() > 1).count();
    (full, shared)
}

#[derive(Debug, Default, PartialEq)]
pub struct InTheWay {
    // Full now, and those that never have room.
    pub full: Vec<String>,
    pub never: Vec<String>,
    // How many pods have more than one budget.
    pub shared: usize,
}

pub fn budgets_in_the_way(node: &NodeDrain) -> InTheWay {
    let (all, shared) = in_the_way(&drain_rows(node, Unchecked::Nothing));
    let (never, full): (Vec<&String>, Vec<&String>) = all
        .keys()
        .partition(|name| node.report.never.contains(name));
    let told = |names: Vec<&String>| names.into_iter().map(|name| cut_text(name)).collect();
    InTheWay {
        full: told(full),
        never: told(never),
        shared,
    }
}

// Its name as the screen tells it.
pub fn short_name(budget: &ShortBudget) -> String {
    let name = told_name(&budget.name);
    cut_text(&format!("{}/{name}", bounded(&budget.namespace)))
}

pub fn shared_text(n: usize) -> String {
    let verb = if n == 1 { "matches" } else { "match" };
    format!("{} {verb} more than one budget", pods_text(n))
}

fn budgets_fact(rows: &[DrainRow], unchecked: Unchecked) -> String {
    match unchecked {
        Unchecked::BudgetsDenied => {
            return "not checked: you may not list poddisruptionbudgets".into();
        }
        Unchecked::BudgetsUnread => return "not checked: the list could not be read".into(),
        Unchecked::Nothing | Unchecked::OutOfDate => {}
    }
    let (full, shared) = in_the_way(rows);
    let full = full.iter();
    let mut parts: Vec<String> = full
        .map(|(name, n)| format!("{name} allows no eviction right now ({})", pods_text(*n)))
        .collect();
    if shared > 0 {
        parts.push(shared_text(shared));
    }
    if parts.is_empty() {
        return "none holds a pod back".into();
    }
    parts.join(" · ")
}

// The pods without a controller and those with local data, by name.
pub fn lost_names(node: &NodeDrain) -> (String, String) {
    let (alone, local) = node.lost_by_reason();
    let names = |pods: &[&PodRef]| match pods {
        [] => "none".into(),
        pods => cut_text(&name_list(pods)),
    };
    (names(&alone), names(&local))
}

pub fn budgets_text(node: &NodeDrain) -> String {
    budgets_fact(&drain_rows(node, Unchecked::Nothing), Unchecked::Nothing)
}

fn stay_fact(node: &NodeDrain) -> String {
    let stay = node.stay_text();
    match node.finished() {
        0 => stay,
        1 => format!("{stay}; the drain removes 1 finished pod"),
        n => format!("{stay}; the drain removes {n} finished pods"),
    }
}

fn stay_text(node: &NodeDrain) -> String {
    let parts = [
        (node.skipped(SkipReason::DaemonSet), "from DaemonSets"),
        (node.skipped(SkipReason::Static), "static"),
    ];
    let parts = parts.iter().filter(|(n, _)| *n > 0);
    let parts: Vec<String> = parts.map(|(n, what)| format!("{n} {what}")).collect();
    if parts.is_empty() {
        "none".into()
    } else {
        parts.join(" · ")
    }
}

impl NodeDrain {
    pub fn of<'a>(
        node: &Node,
        pods: impl IntoIterator<Item = &'a Pod>,
        pdbs: &[PodDisruptionBudget],
        nowhere_to_go: bool,
    ) -> Self {
        let report = drain_report(node, pods, pdbs);
        Self {
            name: node.metadata.name.clone().unwrap_or_default(),
            blocked: report.blocked(),
            nowhere_to_go,
            report,
        }
    }

    pub fn pods(&self) -> usize {
        self.report.evicted.len() + self.report.skipped.len()
    }

    pub fn skipped(&self, reason: SkipReason) -> usize {
        let skipped = self.report.skipped.iter();
        skipped.filter(|(_, r)| *r == reason).count()
    }

    pub fn finished(&self) -> usize {
        self.skipped(SkipReason::Finished)
    }

    pub fn stay(&self) -> usize {
        self.report.skipped.len() - self.finished()
    }

    pub fn stay_text(&self) -> String {
        stay_text(self)
    }

    // The pods without a controller, and those with emptyDir data.
    fn lost_by_reason(&self) -> (Vec<&PodRef>, Vec<&PodRef>) {
        let (mut alone, mut local) = (Vec::new(), Vec::new());
        for blocker in &self.report.blockers {
            match blocker {
                Blocker::NoController(pod) => alone.push(pod),
                Blocker::EmptyDir(pod) => local.push(pod),
                Blocker::Pdb { .. } => {}
            }
        }
        (alone, local)
    }

    // The pods a drain would delete for good, or whose data it would; each once.
    pub fn lost(&self) -> Vec<&PodRef> {
        let blockers = self.report.blockers.iter();
        let lost = blockers.filter(|b| !matches!(b, Blocker::Pdb { .. }));
        let lost: HashSet<&PodRef> = lost.flat_map(Blocker::pods).collect();
        let pods = self.report.evicted.iter();
        pods.filter(|pod| lost.contains(pod)).collect()
    }

    // The pods that have to go and that nothing holds back.
    pub fn not_blocked(&self) -> usize {
        self.report.evicted.len() - self.blocked
    }

    pub fn can_move(&self) -> usize {
        if self.nowhere_to_go {
            0
        } else {
            self.not_blocked()
        }
    }

    pub fn mark(&self, unchecked: Unchecked) -> Mark {
        match (self.blocked, unchecked) {
            (1.., _) => Mark::Error,
            (0, Unchecked::Nothing) if self.can_move() < self.not_blocked() => Mark::Warn,
            (0, Unchecked::Nothing) => Mark::Ok,
            (0, _) => Mark::None,
        }
    }

    fn sentence(&self, unchecked: Unchecked) -> String {
        match (self.blocked, unchecked) {
            (n @ 1.., _) => format!(
                "Not safe to drain now: {}{n} of its {} {} it.",
                if unchecked.budgets() { "at least " } else { "" },
                pods_text(self.pods()),
                if n == 1 { "blocks" } else { "block" }
            ),
            (0, Unchecked::Nothing) if self.mark(unchecked) == Mark::Warn => {
                "Nothing blocks a drain, but no other node can take its pods.".into()
            }
            (0, Unchecked::Nothing) => "Nothing blocks a drain.".into(),
            (0, Unchecked::OutOfDate) => "Cannot tell: the pods or nodes are out of date.".into(),
            (0, _) => "Cannot tell: budgets could not be checked.".into(),
        }
    }

    pub fn summary(&self, unchecked: Unchecked) -> Summary {
        let rows = drain_rows(self, unchecked);
        let (alone, local) = self.lost_by_reason();
        let list = |pods: &[&PodRef], one: &str, many: &str| match pods.len() {
            0 => "none".to_owned(),
            n => {
                let what = if n == 1 { one } else { many };
                format!("{} {what}: {}", pods_text(n), name_list(pods))
            }
        };
        let facts = [
            ("Budgets", budgets_fact(&rows, unchecked)),
            (
                "On their own",
                list(&alone, "has no controller", "have no controller"),
            ),
            (
                "Local data",
                list(&local, "has emptyDir data", "have emptyDir data"),
            ),
            ("Stay", stay_fact(self)),
        ];
        plain(&self.sentence(unchecked), &facts)
    }
}
// --- END FEATURE: drain-rows ---

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::serde::de::DeserializeOwned;
    use k8s_openapi::serde_json::{Value, from_value, json};

    fn object<T: DeserializeOwned>(value: Value) -> T {
        from_value(value).unwrap()
    }

    // A running pod of a ReplicaSet on node `n1`, labelled `app=web`.
    fn pod(name: &str) -> Pod {
        object(json!({
            "metadata": {"name": name, "namespace": "lab", "uid": name, "labels": {"app": "web"},
                "ownerReferences": [owner("apps/v1", "ReplicaSet")]},
            "spec": {"nodeName": "n1", "containers": []},
            "status": {"phase": "Running"}}))
    }

    fn owner(api: &str, kind: &str) -> Value {
        json!({"apiVersion": api, "kind": kind, "name": "o", "uid": "o", "controller": true})
    }

    fn owned_by(name: &str, api: &str, kind: &str) -> Pod {
        let mut p = pod(name);
        p.metadata.owner_references = Some(vec![object(owner(api, kind))]);
        p
    }

    fn in_phase(name: &str, phase: &str) -> Pod {
        let mut p = pod(name);
        p.status.as_mut().unwrap().phase = Some(phase.into());
        p
    }

    fn alone(name: &str) -> Pod {
        let mut p = pod(name);
        p.metadata.owner_references = None;
        p
    }

    fn with_empty_dir(name: &str) -> Pod {
        let mut p = pod(name);
        let volumes = json!([{"name": "config", "configMap": {}}, {"name": "tmp", "emptyDir": {}}]);
        p.spec.as_mut().unwrap().volumes = object(volumes);
        p
    }

    fn budget(selector: Value, status: Value) -> PodDisruptionBudget {
        object(json!({"metadata": {"name": "web", "namespace": "lab"},
            "spec": {"selector": selector}, "status": status}))
    }

    fn full_budget() -> PodDisruptionBudget {
        budget(
            json!({"matchLabels": {"app": "web"}}),
            json!({"disruptionsAllowed": 0}),
        )
    }

    #[test]
    fn only_a_budget_that_wants_all_its_pods_never_has_room() {
        let of = |allowed: i32, wanted: i32, all: Value, seen: i64| {
            let mut b = budget(
                json!({"matchLabels": {"app": "web"}}),
                json!({"disruptionsAllowed": allowed, "currentHealthy": 2,
                    "desiredHealthy": wanted, "expectedPods": all, "observedGeneration": seen}),
            );
            b.metadata.generation = Some(2);
            b
        };
        let labels = |app: &str| {
            object::<Pod>(
                json!({"metadata": {"name": "p", "namespace": "lab", "labels": {"app": app}},
                "status": {"phase": "Running", "conditions": [{"type": "Ready", "status": "True"}]}}),
            )
        };
        let web = labels("web");
        let (full, never) = (Room::Full("lab/web".into()), Room::Never("lab/web".into()));
        assert_eq!(room_for(&web, &[of(0, 2, json!(2), 2)]), never);
        assert_eq!(room_for(&web, &[of(0, 1, json!(2), 2)]), full);
        assert_eq!(
            room_for(&web, &[of(0, 2, json!(2), 1)]),
            full,
            "not counted yet"
        );
        assert_eq!(room_for(&web, &[of(0, 0, json!(0), 2)]), full);
        assert_eq!(room_for(&web, &[of(0, 2, Value::Null, 2)]), full);
        assert_eq!(room_for(&web, &[of(1, 1, json!(2), 2)]), Room::Free);
        assert_eq!(
            room_for(&labels("db"), &[of(0, 2, json!(2), 2)]),
            Room::Free
        );
        for over in ["Succeeded", "Failed", "Pending"] {
            let mut pod = web.clone();
            pod.status.as_mut().unwrap().phase = Some(over.into());
            assert_eq!(
                room_for(&pod, &[of(0, 1, json!(2), 2)]),
                Room::Free,
                "{over}"
            );
        }
        let two = [of(0, 1, json!(2), 2), of(1, 1, json!(2), 2)];
        assert_eq!(room_for(&web, &two), Room::Shared);
    }

    #[test]
    fn a_report_names_only_the_budgets_that_hold_a_pod_as_never_free() {
        let of = |name: &str, app: &str| {
            let mut b = budget(
                json!({"matchLabels": {"app": app}}),
                json!({"disruptionsAllowed": 0, "currentHealthy": 1, "desiredHealthy": 1,
                    "expectedPods": 1}),
            );
            b.metadata.name = Some(name.into());
            b
        };
        let web: Pod = object(json!({"metadata": {"name": "p", "namespace": "lab",
                "labels": {"app": "web"}}, "spec": {"nodeName": "n1"},
            "status": {"phase": "Running", "conditions": [{"type": "Ready", "status": "True"}]}}));
        let never = report(&[web], &[of("web", "web"), of("db", "db")]).never;
        assert_eq!(never, ["lab/web"]);
    }

    fn report(pods: &[Pod], pdbs: &[PodDisruptionBudget]) -> DrainReport {
        drain_report(
            &object(json!({"metadata": {"name": "n1"}})),
            &pods.iter().map(crate::k8s::slim).collect::<Vec<_>>(),
            &pdbs.iter().map(crate::k8s::slim_pdb).collect::<Vec<_>>(),
        )
    }

    fn refs(names: &[&str]) -> Vec<PodRef> {
        let pod = |n: &&str| PodRef {
            namespace: "lab".into(),
            name: (*n).into(),
            uid: (*n).into(),
        };
        names.iter().map(pod).collect()
    }

    fn held(names: &[&str]) -> Vec<Blocker> {
        vec![Blocker::Pdb {
            namespace: "lab".into(),
            name: "web".into(),
            pods: refs(names),
        }]
    }

    #[test]
    fn a_pod_of_a_replicaset_can_move_and_other_nodes_do_not_count() {
        let mut elsewhere = pod("b");
        elsewhere.spec.as_mut().unwrap().node_name = Some("n2".into());
        let mut unscheduled = pod("c");
        unscheduled.spec.as_mut().unwrap().node_name = None;
        let r = report(&[pod("a"), elsewhere, unscheduled], &[]);
        assert_eq!(r.evicted, refs(&["a"]));
        assert!(r.skipped.is_empty() && r.blockers.is_empty());
    }

    #[test]
    fn daemonset_static_and_finished_pods_stay_and_never_block() {
        let mut mirror = owned_by("static", "v1", "Node");
        mirror.metadata.annotations = Some([(MIRROR_ANNOTATION.into(), "hash".into())].into());
        let mut done = in_phase("done", "Succeeded");
        done.metadata.owner_references = None;
        let pods = [
            owned_by("ds", "apps/v1", "DaemonSet"),
            mirror,
            done,
            in_phase("failed", "Failed"),
        ];
        let r = report(&pods, &[full_budget()]);
        let reasons = [
            SkipReason::DaemonSet,
            SkipReason::Static,
            SkipReason::Finished,
            SkipReason::Finished,
        ];
        let names = refs(&["ds", "static", "done", "failed"]);
        assert_eq!(
            r.skipped,
            names.into_iter().zip(reasons).collect::<Vec<_>>()
        );
        assert!(r.evicted.is_empty() && r.blockers.is_empty());
    }

    #[test]
    fn a_finished_pod_of_a_daemonset_is_removed_as_kubectl_does_but_a_static_one_stays() {
        let mut evicted = owned_by("ds", "apps/v1", "DaemonSet");
        evicted.status = in_phase("ds", "Failed").status;
        let mut mirror = in_phase("static", "Failed");
        mirror.metadata.annotations = Some([(MIRROR_ANNOTATION.into(), "hash".into())].into());
        let r = report(&[evicted, mirror], &[]);
        let reasons = [SkipReason::Finished, SkipReason::Static];
        let want = refs(&["ds", "static"]).into_iter().zip(reasons);
        assert_eq!(r.skipped, want.collect::<Vec<_>>());
    }

    #[test]
    fn a_daemonset_of_another_api_group_is_evicted_as_kubectl_does() {
        let r = report(
            &[owned_by("a", "apps.kruise.io/v1alpha1", "DaemonSet")],
            &[],
        );
        assert_eq!(r.evicted, refs(&["a"]));
    }

    #[test]
    fn a_pod_without_a_controller_blocks() {
        let mut only_owned = pod("b");
        only_owned.metadata.owner_references.as_mut().unwrap()[0].controller = None;
        let r = report(&[alone("a"), only_owned], &[]);
        let blockers = refs(&["a", "b"]).into_iter().map(Blocker::NoController);
        assert_eq!(r.blockers, blockers.collect::<Vec<_>>());
    }

    #[test]
    fn a_pod_with_an_empty_dir_blocks() {
        let r = report(&[with_empty_dir("a")], &[]);
        let want = refs(&["a"]).into_iter().map(Blocker::EmptyDir);
        assert_eq!(r.blockers, want.collect::<Vec<_>>());
    }

    #[test]
    fn a_config_map_and_a_claim_do_not_block() {
        let mut p = pod("a");
        let volumes = json!([{"name": "c", "configMap": {"name": "app"}},
            {"name": "d", "persistentVolumeClaim": {"claimName": "data"}},
            {"name": "e", "ephemeral": {"volumeClaimTemplate": {"spec": {}}}}]);
        p.spec.as_mut().unwrap().volumes = object(volumes);
        assert!(report(&[p.clone()], &[]).blockers.is_empty());
        assert!(!would_be_lost(&crate::k8s::slim(&p)));
        p.spec
            .as_mut()
            .unwrap()
            .volumes
            .as_mut()
            .unwrap()
            .push(object(json!({"name": "tmp", "emptyDir": {}})));
        let want = refs(&["a"]).into_iter().map(Blocker::EmptyDir);
        assert_eq!(report(&[p], &[]).blockers, want.collect::<Vec<_>>());
    }

    #[test]
    fn a_budget_that_allows_nothing_blocks_its_pods_which_still_have_to_go() {
        let mut other = pod("c");
        other.metadata.labels = None;
        let r = report(&[pod("a"), pod("b"), other], &[full_budget()]);
        assert_eq!(r.blockers, held(&["a", "b"]));
        assert_eq!(r.evicted, refs(&["a", "b", "c"]));
        assert_eq!(r.blocked(), 2);
    }

    #[test]
    fn a_budget_blocks_only_while_it_allows_no_eviction() {
        let selector = || json!({"matchLabels": {"app": "web"}});
        let one = budget(selector(), json!({"disruptionsAllowed": 1}));
        assert!(report(&[pod("a")], &[one]).blockers.is_empty());
        let unset = budget(selector(), Value::Null);
        assert_eq!(report(&[pod("a")], &[unset]).blockers, held(&["a"]));
    }

    #[test]
    fn an_empty_budget_selector_covers_its_namespace_and_a_missing_one_nothing() {
        let zero = || json!({"disruptionsAllowed": 0});
        let mut elsewhere = pod("b");
        elsewhere.metadata.namespace = Some("shop".into());
        let pods = [pod("a"), elsewhere];
        let everything = budget(json!({}), zero());
        assert_eq!(report(&pods, &[everything]).blockers, held(&["a"]));
        let nothing = budget(Value::Null, zero());
        assert!(report(&pods, &[nothing]).blockers.is_empty());
    }

    #[test]
    fn a_pending_or_terminating_pod_is_evicted_without_its_budget() {
        let mut going = pod("b");
        going.metadata.deletion_timestamp = object(json!("2026-12-25T00:00:00Z"));
        let r = report(&[in_phase("a", "Pending"), going], &[full_budget()]);
        assert_eq!(r.evicted, refs(&["a", "b"]));
        assert!(r.blockers.is_empty());
    }

    #[test]
    fn a_pod_with_three_reasons_is_counted_once() {
        let mut p = with_empty_dir("a");
        p.metadata.owner_references = None;
        let r = report(&[p], &[full_budget()]);
        assert_eq!((r.blockers.len(), r.blocked()), (3, 1));
    }

    #[test]
    fn a_pod_of_two_budgets_is_blocked_whatever_they_allow() {
        let spare = || {
            budget(
                json!({"matchLabels": {"app": "web"}}),
                json!({"disruptionsAllowed": 1}),
            )
        };
        let mut other = pod("b");
        other.metadata.labels = None;
        let mut all = budget(json!({}), json!({"disruptionsAllowed": 1}));
        all.metadata.name = Some("all".into());
        let r = report(&[pod("a"), other], &[spare(), all]);
        assert_eq!((r.blockers.len(), r.blocked()), (2, 1));
        assert!(r.blockers.iter().all(|b| b.pods() == refs(&["a"])));
    }

    #[test]
    fn a_budget_the_controller_has_not_caught_up_with_blocks() {
        let mut stale = budget(
            json!({}),
            json!({"disruptionsAllowed": 1, "observedGeneration": 1}),
        );
        stale.metadata.generation = Some(2);
        assert_eq!(report(&[pod("a")], &[stale]).blockers, held(&["a"]));
    }

    #[test]
    fn a_pod_that_is_not_ready_may_leave_when_the_healthy_ones_are_enough() {
        let mut ready = pod("ready");
        ready.status.as_mut().unwrap().conditions =
            object(json!([{"type": "Ready", "status": "True"}]));
        let pods = [pod("a"), ready];
        let with = |healthy: i32, wanted: i32, policy: Value| {
            let status = json!({"disruptionsAllowed": 0, "currentHealthy": healthy,
                "desiredHealthy": wanted});
            let mut b = budget(json!({}), status);
            b.spec.as_mut().unwrap().unhealthy_pod_eviction_policy = object(policy);
            report(&pods, &[b]).blockers
        };
        assert_eq!(with(2, 2, Value::Null), held(&["ready"]));
        assert_eq!(with(1, 2, Value::Null), held(&["a", "ready"]));
        assert_eq!(with(0, 0, Value::Null), held(&["a", "ready"]));
        assert_eq!(with(1, 2, json!("AlwaysAllow")), held(&["ready"]));
    }

    fn in_namespace(mut b: PodDisruptionBudget, namespace: &str) -> PodDisruptionBudget {
        b.metadata.namespace = Some(namespace.into());
        b
    }

    #[test]
    fn a_pod_is_held_only_by_the_budgets_of_its_own_namespace() {
        let budgets = [
            in_namespace(full_budget(), "a"),
            full_budget(),
            in_namespace(full_budget(), "z"),
        ];
        assert_eq!(report(&[pod("a")], &budgets).blockers, held(&["a"]));
        let mut other = pod("b");
        other.metadata.namespace = Some("m".into());
        assert!(report(&[other], &budgets).blockers.is_empty());
    }

    fn node_of(report: DrainReport) -> NodeDrain {
        NodeDrain {
            name: "n1".into(),
            blocked: report.blocked(),
            nowhere_to_go: false,
            report,
        }
    }

    fn whys(node: &NodeDrain, unchecked: Unchecked) -> Vec<(String, &'static str, String)> {
        let rows = drain_rows(node, unchecked).into_iter();
        rows.map(|r| (r.name, r.drain, r.why)).collect()
    }

    #[test]
    fn each_pod_says_why_and_the_budget_comes_first() {
        let mut held_alone = alone("c");
        held_alone.metadata.labels = Some([("app".into(), "web".into())].into());
        let free = |mut p: Pod| {
            p.metadata.labels = None;
            p
        };
        let pods = [
            free(pod("z")),
            free(owned_by("ds", "apps/v1", "DaemonSet")),
            free(with_empty_dir("b")),
            held_alone,
            free(alone("a")),
            in_phase("done", "Succeeded"),
        ];
        let r = node_of(report(&pods, &[full_budget()]));
        let want = [
            ("a", "blocked", "no controller: nothing starts it again"),
            ("b", "blocked", "its emptyDir data would be lost"),
            (
                "c",
                "blocked",
                "budget lab/web allows no eviction right now",
            ),
            ("z", "can move", "its controller starts a new one"),
            (
                "done",
                "removed",
                "finished: the drain deletes it and its logs",
            ),
            ("ds", "stays", "run by a DaemonSet: the drain leaves it"),
        ];
        let want = want.map(|(name, drain, why)| (name.to_owned(), drain, why.to_owned()));
        assert_eq!(whys(&r, Unchecked::Nothing), want);
        assert_eq!(whys(&r, Unchecked::OutOfDate), want);
        let marks = drain_rows(&r, Unchecked::Nothing);
        let marks: Vec<Mark> = marks.iter().map(|r| r.mark).collect();
        let (x, none) = (Mark::Error, Mark::None);
        assert_eq!(marks, [x, x, x, Mark::Ok, none, none]);
    }

    #[test]
    fn a_pod_of_two_budgets_says_that_and_not_that_they_allow_nothing() {
        let mut second = full_budget();
        second.metadata.name = Some("all".into());
        second.status.as_mut().unwrap().disruptions_allowed = Some(1);
        let r = node_of(report(&[pod("a")], &[second, full_budget()]));
        let rows = drain_rows(&r, Unchecked::Nothing);
        assert_eq!(rows[0].budgets, ["all", "web"]);
        assert_eq!(
            rows[0].why,
            "2 budgets match it, so Kubernetes refuses to evict it: lab/all, lab/web"
        );
        assert_eq!(
            budgets_fact(&rows, Unchecked::Nothing),
            "1 pod matches more than one budget"
        );
    }

    #[test]
    fn a_budget_with_a_hidden_character_is_not_told_as_another_one() {
        let named = |name: &str| {
            let mut b = full_budget();
            b.metadata.name = Some(name.into());
            b
        };
        let row = |names: &[&str]| {
            let budgets: Vec<_> = names.iter().map(|n| named(n)).collect();
            let r = node_of(report(&[pod("a")], &budgets));
            drain_rows(&r, Unchecked::Nothing).remove(0)
        };
        for (name, told, changed) in [
            ("good", "good", false),
            ("good\u{200b}", r"good\u{200b}", true),
            // Typed out by hand: it must not read as the one above.
            (r"good\u{200b}", r"good\\u{200b}", true),
        ] {
            let row = row(&[name]);
            let why = format!("budget lab/{told} allows no eviction right now");
            assert_eq!((row.why, row.budgets_changed), (why, changed));
        }
        let both = row(&["good", "good\u{200b}"]).why;
        assert!(both.ends_with(r": lab/good, lab/good\u{200b}"), "{both}");
    }

    #[test]
    fn a_cut_budget_or_pod_name_never_ends_as_if_it_were_whole() {
        let mut full = full_budget();
        full.metadata.name = Some("x".repeat(396) + "\u{200b}");
        let mut lost = alone("a");
        lost.metadata.name = Some("p".repeat(397));
        let node = node_of(report(&[pod("b"), lost], &[full]));
        let budget = format!("lab/{}…", "x".repeat(395));
        let facts = node.summary(Unchecked::Nothing).facts;
        assert_eq!(
            facts[0]
                .value
                .text(k8s_openapi::jiff::Timestamp::UNIX_EPOCH),
            budget
        );
        assert_eq!(budgets_in_the_way(&node).full, [budget]);
        assert_eq!(lost_names(&node).0, format!("lab/{}…", "p".repeat(395)));
    }

    #[test]
    fn a_long_budget_name_is_read_once_and_not_for_each_of_its_pods() {
        let build = |n: usize| DrainReport {
            blockers: vec![Blocker::Pdb {
                namespace: "lab".into(),
                name: format!("{}\u{200b}", "a".repeat(n)),
                pods: (0..n / 25).map(|i| pod_ref(&pod(&i.to_string()))).collect(),
            }],
            ..DrainReport::default()
        };
        crate::k8s::tests::assert_linear(build, |report| {
            budgets_of(report);
        });
    }

    #[test]
    fn budgets_that_differ_by_a_hidden_character_are_counted_apart() {
        let held = |name: &str, of: &str| Blocker::Pdb {
            namespace: "lab".into(),
            name: name.into(),
            pods: vec![pod_ref(&pod(of))],
        };
        let mut r = node_of(report(&[pod("a"), pod("b")], &[]));
        r.report.blockers = vec![held("good", "a"), held("good\u{200b}", "b")];
        assert_eq!(
            budgets_text(&r),
            "lab/good allows no eviction right now (1 pod) · \
             lab/good\\u{200b} allows no eviction right now (1 pod)"
        );
    }

    #[test]
    fn a_pod_of_very_many_budgets_keeps_only_as_many_as_it_names() {
        let numbered = |i: usize| {
            let mut b = full_budget();
            b.metadata.name = Some(format!("b{i}"));
            b
        };
        let budgets: Vec<PodDisruptionBudget> = (0..1000).map(numbered).collect();
        let r = node_of(report(&[pod("a")], &budgets));
        assert_eq!((r.report.blockers.len(), r.blocked), (NAMES_SHOWN + 1, 1));
        assert_eq!(
            drain_rows(&r, Unchecked::Nothing)[0].why,
            "more than 4 budgets match it, so Kubernetes refuses to evict it: \
             lab/b0, lab/b1, lab/b2, lab/b3"
        );
    }

    #[test]
    fn names_from_the_api_are_cleaned_and_cut_in_every_text() {
        let long = "x".repeat(1000);
        let raw = format!("a\x1b[2J{long}");
        let mut p = alone(&raw);
        p.metadata.namespace = Some("lab".into());
        let mut b = full_budget();
        b.metadata.name = Some(raw);
        let r = node_of(report(&[p], &[b]));
        let row = &drain_rows(&r, Unchecked::Nothing)[0];
        for text in [&row.name, &row.budgets[0]] {
            assert_eq!(bounded(text), *text);
        }
        assert!(!row.why.contains('\x1b'));
        let now = k8s_openapi::jiff::Timestamp::UNIX_EPOCH;
        for fact in r.summary(Unchecked::Nothing).facts {
            let text = fact.value.text(now);
            assert_eq!(bounded(&text), text);
        }
    }

    #[test]
    fn finished_pods_are_removed_and_do_not_count_as_staying() {
        let pods = [
            in_phase("done", "Succeeded"),
            in_phase("failed", "Failed"),
            owned_by("ds", "apps/v1", "DaemonSet"),
        ];
        let node = |pods: &[Pod]| node_of(report(pods, &[]));
        let all = node(&pods);
        assert_eq!((all.pods(), all.finished(), all.stay()), (3, 2, 1));
        assert_eq!(
            stay_fact(&all),
            "1 from DaemonSets; the drain removes 2 finished pods"
        );
        assert_eq!(
            stay_fact(&node(&pods[..1])),
            "none; the drain removes 1 finished pod"
        );
        assert_eq!(stay_fact(&node(&[])), "none");
    }

    #[test]
    fn a_name_list_stops_at_four_and_counts_the_rest() {
        let pods = refs(&["a", "b", "c", "d", "e", "f"]);
        let pods: Vec<&PodRef> = pods.iter().collect();
        assert_eq!(name_list(&pods[..4]), "lab/a, lab/b, lab/c, lab/d");
        assert_eq!(name_list(&pods), "lab/a, lab/b, lab/c, lab/d and 2 more");
    }

    fn node(name: &str, ready: &str, cordoned: bool) -> Node {
        object(
            json!({"metadata": {"name": name}, "spec": {"unschedulable": cordoned},
            "status": {"conditions": [{"type": "Ready", "status": ready}]}}),
        )
    }

    // `n1` with one pod that nothing blocks, next to `others`.
    fn n1_beside(others: &[Node]) -> NodeDrain {
        let nodes = [&[node("n1", "True", false)], others].concat();
        let mut rows = drain_nodes(&nodes, &[pod("a")], &[], Unchecked::Nothing);
        rows.remove(rows.iter().position(|r| r.name == "n1").unwrap())
    }

    #[test]
    fn a_pod_can_move_only_when_another_node_is_ready_and_not_cordoned() {
        let usable = node("n2", "True", false);
        let row = n1_beside(&[node("n3", "False", false), usable]);
        assert_eq!(
            (row.mark(Unchecked::Nothing), row.can_move()),
            (Mark::Ok, 1)
        );
        assert_eq!(row.sentence(Unchecked::Nothing), "Nothing blocks a drain.");
        assert_eq!(whys(&row, Unchecked::Nothing)[0].1, "can move");

        let silent: Node = object(json!({"metadata": {"name": "n2"}}));
        for others in [
            vec![],
            vec![node("n2", "True", true)],
            vec![node("n2", "False", false), node("n3", "Unknown", false)],
            vec![silent],
        ] {
            let row = n1_beside(&others);
            assert_eq!(
                (row.mark(Unchecked::Nothing), row.can_move()),
                (Mark::Warn, 0)
            );
            assert_eq!(
                row.sentence(Unchecked::Nothing),
                "Nothing blocks a drain, but no other node can take its pods."
            );
            let pod = &drain_rows(&row, Unchecked::Nothing)[0];
            assert_eq!((pod.mark, pod.drain), (Mark::Warn, "waits"));
            assert_eq!(pod.why, "no other node can take its new pod");
        }
    }

    #[test]
    fn a_node_whose_pods_all_stay_needs_no_other_node() {
        let pods = [
            owned_by("ds", "apps/v1", "DaemonSet"),
            in_phase("done", "Succeeded"),
        ];
        let rows = drain_nodes(&[node("n1", "True", false)], &pods, &[], Unchecked::Nothing);
        assert_eq!(rows[0].mark(Unchecked::Nothing), Mark::Ok);
        assert_eq!(
            rows[0].sentence(Unchecked::Nothing),
            "Nothing blocks a drain."
        );
    }

    #[test]
    fn a_blocked_node_stays_blocked_and_its_free_pods_wait() {
        let pods = [pod("a"), alone("b")];
        let rows = drain_nodes(&[node("n1", "True", false)], &pods, &[], Unchecked::Nothing);
        assert_eq!(rows[0].mark(Unchecked::Nothing), Mark::Error);
        assert_eq!(
            rows[0].sentence(Unchecked::Nothing),
            "Not safe to drain now: 1 of its 2 pods blocks it."
        );
        let whys = whys(&rows[0], Unchecked::Nothing);
        assert_eq!([whys[0].1, whys[1].1], ["blocked", "waits"]);
    }

    #[test]
    fn unread_budgets_and_old_lists_are_said_before_a_missing_node() {
        let row = n1_beside(&[]);
        for unchecked in [
            Unchecked::BudgetsDenied,
            Unchecked::BudgetsUnread,
            Unchecked::OutOfDate,
        ] {
            assert_eq!(row.mark(unchecked), Mark::None);
            assert!(row.sentence(unchecked).starts_with("Cannot tell: "));
        }
        assert_eq!(whys(&row, Unchecked::BudgetsDenied)[0].1, "not known");
        // The last known rows stay, under the Note that they may be out of date.
        assert_eq!(whys(&row, Unchecked::OutOfDate)[0].1, "waits");
    }

    #[test]
    fn nodes_are_sorted_by_mark_and_then_by_name() {
        // `c` is the only usable node, so its own pod has nowhere to go.
        let nodes = [
            node("a", "True", true),
            node("b", "True", true),
            node("c", "True", false),
            node("d", "True", true),
        ];
        let on = |mut p: Pod, node: &str| {
            p.spec.as_mut().unwrap().node_name = Some(node.into());
            p
        };
        let pods = [on(pod("a"), "a"), on(pod("c"), "c"), on(alone("d"), "d")];
        let names = |unchecked| {
            let rows = drain_nodes(&nodes, &pods, &[], unchecked).into_iter();
            rows.map(|r| r.name).collect::<Vec<_>>()
        };
        assert_eq!(names(Unchecked::Nothing), ["d", "c", "a", "b"]);
        assert_eq!(names(Unchecked::BudgetsDenied), ["d", "a", "b", "c"]);
    }
}
