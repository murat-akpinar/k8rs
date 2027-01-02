use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::Job;
use k8s_openapi::api::core::v1::{Event, Node, Pod};
use k8s_openapi::jiff::Timestamp;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::capacity::CapacityRow;
use crate::cert_report::CertRow;
use crate::forward::End;
use crate::k8s::{
    ContextId, Failure, Fallback, Health, KindUpdate, Loaded, NodeRow, Overview, PodRow,
    ReportData, RowFilter, TableRow, apply_update, apply_watched, by_key, strip_control, summarise,
    trim_events, trim_events_keeping,
};
use crate::marks::Marks;
use crate::ops::Ops;
use crate::rules::{
    Finding, Kind, Problems, Sources, drop_answered, is_create_event, is_reported_once,
    is_rule_event, problems,
};
use crate::theme::Theme;
use crate::ui::command;
use crate::versions::VersionRow;
use crate::waste::WasteRow;

mod add_file;
mod confirm;
mod contexts;
mod copy;
mod describe;
mod edit;
mod follow;
mod forward;
mod guard;
mod jump;
mod login;
mod logs;
mod owner;
mod pods_of;
mod reports;
mod resources;
mod scale;
mod search;
mod shell;
mod yaml;
pub use add_file::{AddFile, AddStage, apply_file_added, apply_looked, fit_question, saw_question};
use add_file::{add_file_key, paste_path};
use confirm::{
    Act, clear_status, confirm_key, cordon_key, delete_key, drain_key, run_key, suspend_key,
    write_key,
};
pub use confirm::{
    Confirm, OpAnswer, OpRequest, OwnerWait, Stage, Status, Step, apply_op, cancel_confirm,
    delete_warnings, drain_warnings, offers_approve, offers_cordon, offers_delete, offers_drain,
    offers_restart, offers_run_now, offers_scale, offers_suspend, offers_undo, restart_owner,
    saw_confirm, saw_status, say, takes_undo, undo_offer, writes_off,
};
use contexts::contexts_key;
pub use contexts::{
    ContextName, ContextPicker, FileRequest, Forgetting, Listed, OwnContexts, aim,
    apply_files_change, namespace_command, open_contexts, place_name, renew_view,
    reset_for_context, resume_view, shown_name,
};
use copy::{ask_copy, ask_name};
pub use copy::{copy_told, object_name};
pub use describe::{
    DescribeEvent, DescribeRequest, DescribeView, Object, Subject, Tone, apply_describe,
    describe_lines, describe_of, line_count, selected_subject,
};
use describe::{close_describe, describe_key, open_describe};
#[cfg(test)]
pub use edit::open_changes;
use edit::stop_edit;
pub use edit::{
    EditRequest, EditStart, EditView, edit_max_top, edit_over, edit_refused, edit_told, edit_width,
    give_back, take_again, takes_draft,
};
pub use follow::{Follow, apply_followed, refresh_follow, shown_status};
pub use forward::{
    Field, OpenForward, PortInput, StopAsk, asked_forward, forward_failed, forward_over,
    offers_forward, refresh_forwards,
};
use forward::{forward_key, stop_key};
use guard::prompt_key;
pub use guard::{
    Ask, MarkRequest, NamePrompt, apply_mark_change, apply_marks, connect_ops, is_protected,
    offers_writes, ops_for, write_ops,
};
#[cfg(test)]
pub use guard::{give_ops, give_ops_at, give_ops_with, give_ops_with_log, has_ops};
use jump::jump_key;
pub use jump::{Jump, places};
use login::login_again;
pub use login::{LOGIN_WAIT, can_log_in, is_token_refused, login_notice, login_rows, lose_login};
pub use logs::{
    EndReason, LogEvent, LogRequest, LogState, LogView, SourceState, apply_log, can_reread,
    end_reason, has_run_by, log_rows, offers_previous, offers_window, pod_object, shown_run,
    stale_failure,
};
use logs::{close_log, keep_top, log_key, open_log};
pub use owner::{OwnerRead, OwnerRequest, apply_owner, apply_standing, owner_text, refresh_owner};
#[cfg(test)]
pub use pods_of::tests as pods_of_tests;
pub use pods_of::{PodPick, PodsOf, offers_pods_of, own_scope, pod_filter, pod_scope};
use pods_of::{leave_pods_of, open_pods_of};
pub use reports::{
    Drain, REPORTS, Report, ReportRequest, ReportState, api_version, apply_namespaces,
    apply_reports, apply_version, certificates_unread, judged_ingresses, no_cert_manager,
    open_rows, out_of_date, refresh_reports, report_state, retry_version, unchecked,
    wants_version_retry, waste_unread,
};
use reports::{
    analysis_key, ask_for_newer_kubelets, close_node, close_reports, report_keys, report_len,
    request_reports,
};
pub use resources::{
    KindRequest, Resources, apply_kind, entry, groups, kind_failed, kind_state, kinds_of,
    pods_behind, pods_known, retry_kind, visible_rows,
};
use resources::{request_kind, resources_key};
use scale::scale_key;
pub use scale::{ScaleInput, ScaleRequest, apply_current_pods, scale_warning};
pub use search::{Search, match_ranges, matching_lines};
use search::{clear_search, find_from_top, step_match};
pub use shell::{ShellPick, offers_shell, shell_over};
use shell::{shell_key, shell_pick_key};
pub use yaml::{
    CONTINUED, YamlRequest, YamlView, apply_yaml, hard_wrap, row_count, yaml_indent,
    yaml_match_row, yaml_max_top, yaml_rows, yaml_top, yaml_width,
};
use yaml::{close_yaml, open_yaml, yaml_key};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Tab {
    #[default]
    Overview,
    Nodes,
    Pods,
    Problems,
    Analysis,
    Resources,
}

pub const TABS: [Tab; 6] = [
    Tab::Overview,
    Tab::Nodes,
    Tab::Pods,
    Tab::Problems,
    Tab::Analysis,
    Tab::Resources,
];

// The key and the bar's label.
pub fn number(tab: Tab) -> u32 {
    match tab {
        Tab::Overview => 1,
        Tab::Nodes => 2,
        Tab::Pods => 3,
        Tab::Problems => 4,
        Tab::Analysis => 5,
        Tab::Resources => 6,
    }
}
// The longest name Kubernetes allows; nothing longer can match.
const MAX_FILTER: usize = 253;
// One label can have 381 characters, and a comma joins several.
const MAX_LABEL_FILTER: usize = 1024;
pub const RETRY_SECONDS: u64 = 30;

// The order of the Pods tab; `Name` is kubectl's own, by namespace and name.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum PodSort {
    #[default]
    Name,
    Restarts,
    Age,
}

// `name` is the highlighted namespace (`None` = all), so a list that changes under the
// picker moves the highlight with the name; `at` is the row it was last on.
pub struct Picker {
    pub at: usize,
    pub name: Option<String>,
}

#[derive(Default)]
pub struct App {
    pub tab: Tab,
    pub help: bool,
    pub quit: bool,
    pub theme: Theme,
    // `--read-only`: no write is offered or built, in any context.
    pub read_only: bool,
    // The context the session is on may not be the one meant: no write is offered (decision 015).
    pub name_clash: bool,
    // The contexts the user protects, as last read from their file.
    pub marks: Marks,
    // Why the last change of a mark was not written, until the next change.
    pub mark_error: Option<String>,
    // The name was typed: writes are on although the context is protected, until it is left.
    pub writes_on: bool,
    // Private: a write reaches it only through `write_ops`, which checks the guards.
    ops: Option<Arc<Ops>>,
    // The open dialog of a write.
    pub confirm: Option<Confirm>,
    // Set by a key; the event loop starts them in order and clears them.
    pub op_requests: Vec<OpRequest>,
    // The number input of a scale; it stays behind the dialog that `Enter` opens.
    pub scale: Option<ScaleInput>,
    pub scale_request: Option<ScaleRequest>,
    pub confirm_ids: u64,
    // An edit whose object is still being read, by its id.
    pub edit_wait: Option<u64>,
    pub edit_request: Option<EditRequest>,
    pub status: Option<Status>,
    // Set by `C` and `Y`; the event loop writes it to the terminal before anything else may take that.
    pub copy_request: Option<String>,
    // What the last restart or scale has done so far; `shown_status` says which line is drawn.
    pub follow: Option<Follow>,
    // The port-forwards that are open, oldest first.
    pub forwards: Vec<OpenForward>,
    // The id of the one that is asked about.
    pub forward_stop: Option<StopAsk>,
    // The event loop ends them and clears it.
    pub forward_ends: Vec<(u64, End)>,
    pub owner_wait: Option<OwnerWait>,
    pub name_prompt: Option<NamePrompt>,
    // Set by a key; the event loop has the marks file written and clears it.
    pub mark_request: Option<MarkRequest>,
    pub file_request: Option<FileRequest>,
    // The box of `A`, over the context picker.
    pub add_file: Option<AddFile>,
    pub look_ids: u64,
    // When a file was added, or `Enter` was pressed too soon after it.
    pub file_added_at: Option<Timestamp>,
    // Until the list is written `D` does nothing.
    pub forgetting: Option<Forgetting>,
    // Why the list of added files was not written the last time.
    pub file_error: Option<String>,
    // Set by the event loop before every draw; AGE and certificate days count from it.
    pub now: Timestamp,
    // The context's own name; `context` is its copy for the screen.
    pub raw_context: String,
    // The added file it is from, see `ContextId`.
    pub kubeconfig: Option<PathBuf>,
    // It is not, or not known to be, the current one of the user's own kubeconfig: a command names it.
    pub off_current: bool,
    // What the header names before the first load has answered.
    pub context: String,
    pub server: String,
    pub overview: Option<Overview>,
    pub nodes: Vec<NodeRow>,
    pub pods: Vec<PodRow>,
    // The watched objects the rules read; `pods` is derived from them.
    pub pod_objs: Vec<Pod>,
    pub node_objs: Vec<Node>,
    pub event_objs: Vec<Event>,
    // Of workloads whose pods could not be made; a list of its own, so neither pushes the other out.
    pub create_objs: Vec<Event>,
    pub job_objs: Vec<Job>,
    pub hpa_objs: Vec<HorizontalPodAutoscaler>,
    pub pods_listed: bool,
    pub nodes_listed: bool,
    pub hpas_listed: bool,
    pub problems: Problems,
    pub loading: bool,
    // A login program may be running for what was asked for last.
    pub login_wait: bool,
    pub failure: Option<Failure>,
    pub retry_now: bool,
    pub timer_pending: bool,
    pub fallback: Option<Fallback>,
    pub nodes_error: Option<Failure>,
    pub pods_error: Option<Failure>,
    pub events_error: Option<Failure>,
    pub creates_error: Option<Failure>,
    pub jobs_error: Option<Failure>,
    pub hpas_error: Option<Failure>,
    // A login program gave no login to a watch; it is not run again until `r`.
    pub login_lost: bool,
    // Set by that `r`; the event loop lets the program run again and then starts the watches.
    pub login_request: bool,
    // Set by `r`; the event loop asks the lists with an unreadable object for a new LIST and clears it.
    pub relist: bool,
    // Set by `r` on nodes the user may not list: a 403 ended their watch. The event loop starts the
    // watches again and clears it.
    pub nodes_request: bool,
    pub scope: Option<String>,
    pub filter: String,
    // Pods shows only those of one object, with a filter of its own; `filter` and `scope` wait.
    pub pods_of: Option<PodsOf>,
    pub pod_sort: PodSort,
    pub node_filter: String,
    pub typing: bool,
    pub picker: Option<Picker>,
    pub shell_pick: Option<ShellPick>,
    // The box of `:`.
    pub jump: Option<Jump>,
    pub contexts: Option<ContextPicker>,
    // Set by `x` and by a pick; the event loop reads the kubeconfig names or switches, and clears them.
    pub contexts_request: bool,
    // From `x` until the names arrive or Esc: only q, Ctrl+C and Esc work, so no key lands on the screen below.
    pub contexts_loading: bool,
    pub switch_request: Option<ContextId>,
    pub selected: usize,
    pub detail: bool,
    // The row (and its popup) an open view came from, while its list does not have it.
    pub lost_row: Option<((String, String), bool)>,
    pub resources: Resources,
    // Set by a key; the event loop starts the kind's watch and clears it.
    pub kind_request: Option<KindRequest>,
    // Loading except while the Analysis tab is open.
    pub reports: ReportData,
    pub report: Report,
    // What Drain safety, Capacity, Waste, Versions and Certificates show, worked out from the stores by `refresh_reports`.
    pub drain: Drain,
    pub capacity: Vec<CapacityRow>,
    pub waste: Vec<WasteRow>,
    pub versions: Vec<VersionRow>,
    pub certificates: Vec<CertRow>,
    // The event loop reads the API server's version again and clears it.
    pub version_request: bool,
    // How many of those reads each newer kubelet version asked for: a few each, not one per
    // update of the node.
    pub version_reads: BTreeMap<String, u8>,
    // A timer for one more read is running.
    pub version_retry_pending: bool,
    // Set by a key; the event loop starts the lists' watches and clears it.
    pub report_request: Option<ReportRequest>,
    pub log: Option<LogView>,
    // Set by a key; the event loop starts the read and clears it.
    pub log_request: Option<LogRequest>,
    pub log_ids: u64,
    pub describe: Option<DescribeView>,
    // Set by a key; the event loop starts the watches and clears it.
    pub describe_request: Option<DescribeRequest>,
    pub describe_ids: u64,
    pub yaml: Option<YamlView>,
    // Set by a key; the event loop starts the object watch and clears it.
    pub yaml_request: Option<YamlRequest>,
    pub yaml_ids: u64,
    // Follows the open popup, or the pod a write key waits for: `refresh_owner` sets and drops it.
    pub owner: Option<OwnerRead>,
    // Set by `refresh_owner`; the event loop starts the read and clears it.
    pub owner_request: Option<OwnerRequest>,
    pub owner_ids: u64,
    // Set by the event loop before every draw; the size of a view's window comes from them.
    pub width: u16,
    pub height: u16,
}

impl App {
    pub fn new(theme: Theme, context: ContextId, server: String) -> Self {
        Self {
            theme,
            context: context.label(),
            raw_context: context.name,
            kubeconfig: context.file,
            server,
            loading: true,
            ..Self::default()
        }
    }

    pub fn context_id(&self) -> ContextId {
        ContextId {
            file: self.kubeconfig.clone(),
            name: self.raw_context.clone(),
        }
    }
}

fn tab_after(tab: Tab, steps: usize) -> Tab {
    let i = TABS.iter().position(|&t| t == tab).unwrap_or(0);
    TABS[(i + steps) % TABS.len()]
}

fn moved(selected: usize, len: usize, step: isize) -> usize {
    selected
        .saturating_add_signed(step)
        .min(len.saturating_sub(1))
}

fn numbered(c: char) -> Option<Tab> {
    let n = c.to_digit(10)?;
    TABS.into_iter().find(|&tab| number(tab) == n)
}

pub fn filter_rows<'a>(rows: &'a [TableRow], query: &str) -> Vec<&'a TableRow> {
    let filter = RowFilter::of(query);
    rows.iter()
        .filter(|r| filter.takes(&r.name, &r.labels))
        .collect()
}

// Pods that are Running and ready and have no finding; the count the Overview and Problems tabs
// call "running" next to the findings.
pub fn running_pods(app: &App) -> usize {
    let fine = |p: &&PodRow| {
        p.health == Health::Fine && findings_of(app, &p.namespace, &p.name).next().is_none()
    };
    app.pods.iter().filter(fine).count()
}

pub fn findings_of<'a>(
    app: &'a App,
    namespace: &'a str,
    name: &'a str,
) -> impl Iterator<Item = &'a Finding> {
    let same = move |f: &&Finding| {
        f.kind == Kind::Pod && f.namespace.as_deref() == Some(namespace) && f.name == name
    };
    app.problems.findings.iter().filter(same)
}

pub fn in_scope(app: &App) -> impl Iterator<Item = &PodRow> {
    let (scope, of) = (pod_scope(app), app.pods_of.as_ref());
    app.pods
        .iter()
        .filter(move |p| scope.is_none_or(|ns| ns == p.namespace))
        .filter(move |p| of.is_none_or(|of| of.pick.takes(p)))
}

// --- START FEATURE: pod-sort ---
// `App.selected` counts the sorted rows, and a write acts on the selected one: sort nowhere else.
fn sort_pods(rows: &mut [&PodRow], by: PodSort) {
    let by_name = |a: &PodRow, b: &PodRow| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name));
    match by {
        // `App.pods` has this order already.
        PodSort::Name => {}
        PodSort::Restarts => rows.sort_by(|a, b| {
            let most = (b.restarts, b.last_restart).cmp(&(a.restarts, a.last_restart));
            most.then_with(|| by_name(a, b))
        }),
        PodSort::Age => {
            rows.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| by_name(a, b)));
        }
    }
}

fn sort_key(app: &mut App) {
    app.pod_sort = match app.pod_sort {
        PodSort::Name => PodSort::Restarts,
        PodSort::Restarts => PodSort::Age,
        PodSort::Age => PodSort::Name,
    };
    app.selected = 0;
}
// --- END FEATURE: pod-sort ---

pub fn visible_pods(app: &App) -> Vec<&PodRow> {
    let filter = RowFilter::of(pod_filter(app));
    let mut rows: Vec<&PodRow> = in_scope(app)
        .filter(|p| filter.takes(&p.name, &p.labels))
        .collect();
    sort_pods(&mut rows, app.pod_sort);
    rows
}

// The rows of Nodes; `App.selected` counts these, so no key may index `App.nodes` with it.
pub fn visible_nodes(app: &App) -> Vec<&NodeRow> {
    let filter = RowFilter::of(&app.node_filter);
    let shown = |n: &&NodeRow| filter.takes(&n.name, &n.label_map);
    app.nodes.iter().filter(shown).collect()
}

// A denied namespace list falls back to the namespaces the pods are in or are read from.
pub fn namespaces(app: &App) -> Vec<String> {
    match app.overview.as_ref().map(|o| &o.namespaces) {
        Some(Ok(names)) => names.clone(),
        _ => {
            let mut names: Vec<String> = app.pods.iter().map(|p| p.namespace.clone()).collect();
            names.extend(app.fallback.as_ref().map(|f| f.namespace.clone()));
            names.sort();
            names.dedup();
            names
        }
    }
}

pub fn apply_nodes(app: &mut App, update: KindUpdate<Node>) {
    ask_for_newer_kubelets(app, &update);
    keeping_selection(app, |app| {
        let rows = update.map(|n| NodeRow::from(n));
        app.nodes_listed |= matches!(update, KindUpdate::Listed(_));
        apply_update(&mut app.node_objs, update, by_key);
        app.drain.stale = true;
        apply_watched(&mut app.nodes, &mut app.nodes_error, rows, |a, b| {
            a.name.cmp(&b.name)
        });
    });
}

// The nodes were never read, so an empty list says nothing about the cluster.
pub fn unread_nodes(app: &App) -> Option<&Failure> {
    let unread = !app.nodes_listed && app.nodes.is_empty();
    app.nodes_error.as_ref().filter(|_| unread)
}

// One list the user may not read, not a tool that stopped.
pub fn denied_nodes(app: &App) -> Option<&Failure> {
    unread_nodes(app).filter(|f| f.kind == crate::k8s::ApiFailure::Denied)
}

pub fn apply_pods(app: &mut App, update: KindUpdate<Pod>) {
    keeping_selection(app, |app| {
        let rows = update.map(|p| PodRow::from(p));
        app.pods_listed |= matches!(update, KindUpdate::Listed(_));
        apply_update(&mut app.pod_objs, update, by_key);
        app.drain.stale = true;
        let by_name =
            |a: &PodRow, b: &PodRow| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name));
        apply_watched(&mut app.pods, &mut app.pods_error, rows, by_name);
    });
}

pub fn apply_events(app: &mut App, update: KindUpdate<Event>) {
    apply_watched(&mut app.event_objs, &mut app.events_error, update, by_key);
    app.event_objs.retain(is_rule_event);
    trim_events_keeping(&mut app.event_objs, is_reported_once);
}

pub fn apply_creates(app: &mut App, update: KindUpdate<Event>) {
    apply_watched(&mut app.create_objs, &mut app.creates_error, update, by_key);
    app.create_objs.retain(is_create_event);
    trim_events(&mut app.create_objs);
}

pub fn apply_hpas(app: &mut App, update: KindUpdate<HorizontalPodAutoscaler>) {
    app.hpas_listed |= matches!(update, KindUpdate::Listed(_));
    apply_watched(&mut app.hpa_objs, &mut app.hpas_error, update, by_key);
}

pub fn apply_jobs(app: &mut App, update: KindUpdate<Job>) {
    apply_watched(&mut app.job_objs, &mut app.jobs_error, update, by_key);
}

// A list the screen reads whose watch goes on although it could not read an object; only a new
// LIST clears it. The report lists are empty while their tab is closed.
pub fn has_unreadable(app: &App) -> bool {
    list_failures(app).any(Failure::is_unreadable)
}

// Of every list that is read for the open tab.
fn list_failures(app: &App) -> impl Iterator<Item = &Failure> {
    let stores = [
        &app.nodes_error,
        &app.pods_error,
        &app.events_error,
        &app.creates_error,
        &app.jobs_error,
        &app.hpas_error,
    ];
    let kind = (app.tab == Tab::Resources).then_some(&app.resources.error);
    let read = stores.into_iter().chain(kind).flatten();
    read.chain(app.reports.failures())
}

// Once per batch of updates, and again when `next_wake` passes.
pub fn refresh_problems(app: &mut App, now: Timestamp) {
    keeping_selection(app, |app| {
        // Only the pods tell whether it is over.
        let creates = app.pods_listed.then_some(&mut app.create_objs);
        let creates = creates.map(|events| {
            drop_answered(events, &app.pod_objs, &app.job_objs, now);
            events.as_slice()
        });
        let sources = Sources {
            pods: &app.pod_objs,
            nodes: &app.node_objs,
            events: &app.event_objs,
            creates: creates.unwrap_or_default(),
            jobs: &app.job_objs,
            hpas: &app.hpa_objs,
        };
        app.problems = problems(&sources, now);
    });
    // Until the watch has listed, the groups of the load stand. The nodes are counted when drawn.
    if let Some(o) = app.overview.as_mut().filter(|_| app.pods_listed) {
        o.counts.pods = summarise(&[], &app.pod_objs, now).pods;
    }
}

// How long the event loop may sleep before a finding appears on its own; None = until an event.
pub fn wake_in(app: &App, now: Timestamp) -> Option<Duration> {
    let left = app.problems.next_wake?.duration_since(now);
    Some(if left.is_negative() {
        Duration::ZERO
    } else {
        left.unsigned_abs()
    })
}

pub fn apply_loaded(app: &mut App, loaded: Loaded) {
    app.overview = Some(loaded.overview);
    app.drain.stale = true;
    app.nodes = loaded.nodes;
    app.nodes_error = loaded.nodes_denied;
    app.pods = loaded.pods;
    app.failure = None;
    app.loading = false;
    app.login_wait = false;
    app.scope = loaded.fallback.as_ref().map(|f| f.namespace.clone());
    app.fallback = loaded.fallback;
}

// True when the caller should start the 30 s timer: one at a time, however often `r` is pressed.
pub fn apply_load_failure(app: &mut App, failure: Failure) -> bool {
    let schedule = failure.kind.retries_on_its_own() && !app.timer_pending;
    app.timer_pending |= schedule;
    app.failure = Some(failure);
    app.loading = false;
    app.login_wait = false;
    schedule
}

// Asked for by `r` or by the 30 s timer, and only while a failure is on screen.
pub fn wants_retry(app: &mut App, timer: bool) -> bool {
    app.timer_pending &= !timer;
    let asked = timer || std::mem::take(&mut app.retry_now);
    // A timer of an earlier failure is not a wish to run a login program.
    let heals = |f: &Failure| !timer || f.kind.retries_on_its_own();
    let start = asked && app.failure.as_ref().is_some_and(heals) && !app.loading;
    app.loading |= start;
    let login = |f: &Failure| {
        use crate::k8s::ApiFailure::{LoginNeeded, LoginRefused};
        matches!(f.kind, LoginNeeded | LoginRefused)
    };
    app.login_wait |= start && app.failure.as_ref().is_some_and(login);
    start
}

// What identifies each row of the current tab, so a row arriving above the cursor does not
// move the selection (or an open popup) to another object.
fn row_keys(app: &App) -> Vec<(String, String)> {
    let plain = |k: String| (k, String::new());
    match app.tab {
        Tab::Nodes => visible_nodes(app)
            .iter()
            .map(|n| plain(n.name.clone()))
            .collect(),
        Tab::Pods => visible_pods(app)
            .iter()
            .map(|p| plain(format!("{}/{}", p.namespace, p.name)))
            .collect(),
        // The status is apart from the identity: a crash-looping container flips between
        // CrashLoopBackOff and Error, and that is still the same row.
        Tab::Problems => app
            .problems
            .findings
            .iter()
            .map(|f| {
                (
                    format!(
                        "{:?}/{:?}/{}/{:?}",
                        f.kind, f.namespace, f.name, f.container
                    ),
                    f.status.clone(),
                )
            })
            .collect(),
        Tab::Resources => visible_rows(&app.resources)
            .iter()
            .map(|r| plain(r.key()))
            .collect(),
        Tab::Analysis => report_keys(app).into_iter().map(plain).collect(),
        Tab::Overview => vec![],
    }
}

fn view_open(app: &App) -> bool {
    app.log.is_some() || app.describe.is_some() || app.yaml.is_some()
}

fn selected_key(app: &App) -> Option<(String, String)> {
    row_keys(app).into_iter().nth(app.selected)
}

fn keeping_selection(app: &mut App, change: impl FnOnce(&mut App)) {
    let detail = app.detail;
    let before = app
        .lost_row
        .take()
        .or_else(|| selected_key(app).map(|key| (key, detail)));
    change(app);
    if let Some((key, detail)) = before {
        let keys = row_keys(app);
        let same = |(id, status): &(String, String)| *id == key.0 && *status == key.1;
        match keys
            .iter()
            .position(same)
            .or_else(|| keys.iter().position(|(id, _)| *id == key.0))
        {
            Some(at) => (app.selected, app.detail) = (at, detail),
            None => {
                app.detail = false;
                app.lost_row = view_open(app).then_some((key, detail));
            }
        }
    }
    clamp_selection(app);
}

// The rows of the open tab's table, after scope and filter.
pub fn table_len(app: &App) -> usize {
    match app.tab {
        Tab::Overview => 0,
        Tab::Analysis => report_len(app),
        Tab::Nodes => visible_nodes(app).len(),
        Tab::Pods => visible_pods(app).len(),
        Tab::Problems => app.problems.findings.len(),
        Tab::Resources => visible_rows(&app.resources).len(),
    }
}

fn clamp_selection(app: &mut App) {
    let len = table_len(app);
    app.selected = app.selected.min(len.saturating_sub(1));
    app.detail &= len > 0;
}

// --- START FEATURE: key-map ---
// The keys of docs/screens.md. Inside the name, path, number, filter and kind prompts every key but Ctrl+C is the prompt's;
// while a popup is open only the popup's own keys, ?, q, C and Y work.
// While the context names load only Esc (cancel), q, C, Y and Ctrl+C work.
pub fn handle_key(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    app.owner_wait = None;
    stop_edit(app);
    clear_status(app);
    if let Some(p) = app.contexts.as_mut() {
        (p.note, p.wanted) = (None, None);
    }
    match key.code {
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => app.quit = true,
        // Ctrl+U is no `u`. Some terminals send AltGr as Ctrl+Alt.
        KeyCode::Char(_) if key.modifiers.contains(KeyModifiers::CONTROL) && !is_alt(key) => {}
        KeyCode::Char('q') if q_quits(app) => app.quit = true,
        KeyCode::Char('C') if q_quits(app) => ask_copy(app, command(app).as_ref()),
        KeyCode::Char('Y') if q_quits(app) => ask_name(app),
        code if app.name_prompt.is_some() => prompt_key(app, code),
        code if app.add_file.is_some() => add_file_key(app, code),
        code if app.confirm.is_some() && !app.help => confirm_key(app, code),
        code if app.forward_stop.is_some() && !app.help => stop_key(app, code),
        code if app.scale.is_some() && !app.help => scale_key(app, code),
        code if app.typing => filter_key(app, code),
        code if app.jump.is_some() => jump_key(app, code),
        KeyCode::Esc => close(app),
        _ if app.contexts_loading => {}
        KeyCode::Char('?') => app.help = !app.help,
        KeyCode::Char('r') if only_failure_shown(app) => app.retry_now = true,
        KeyCode::Char('r') if can_log_in(app) && !choosing(app) => login_again(app),
        KeyCode::Char('x') if nothing_open(app) => {
            app.contexts_request = true;
            app.contexts_loading = true;
        }
        KeyCode::Char(':') if nothing_open(app) && app.overview.is_some() => {
            app.jump = Some(Jump::default());
        }
        _ if app.help => {}
        code if app.describe.is_some() => describe_key(app, code),
        code if app.yaml.is_some() => yaml_key(app, code),
        code if app.log.is_some() => log_key(app, code),
        code if app.contexts.is_some() => contexts_key(app, code),
        code if app.picker.is_some() => picker_key(app, code),
        code if app.shell_pick.is_some() => shell_pick_key(app, code),
        code if app.detail => detail_key(app, code),
        _ => tab_own_key(app, key),
    }
}

fn is_alt(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::ALT)
}

// Not while `q` is text, or while a write runs. "Terminal too small" names the key by this too,
// and `C` and `Y` work where `q` does.
pub fn q_quits(app: &App) -> bool {
    let prompt = app.name_prompt.is_some() || app.typing || app.jump.is_some();
    let prompt = prompt || app.add_file.is_some();
    !prompt && (app.help || dialog_lets_quit(app))
}

// Also asked by the help, for the dialog under it.
pub fn dialog_lets_quit(app: &App) -> bool {
    match (&app.confirm, &app.scale) {
        (Some(c), _) => !c.is_running() && !c.takes_letters(),
        (None, Some(input)) => !input.is_readable(),
        (None, None) => true,
    }
}

// The cluster could not be loaded, and nothing is open over what says so.
fn only_failure_shown(app: &App) -> bool {
    app.overview.is_none()
        && app.log.is_none()
        && app.describe.is_none()
        && app.yaml.is_none()
        && app.picker.is_none()
        && app.shell_pick.is_none()
        && app.contexts.is_none()
        && !app.help
}

// No view, popup, picker or help covers the tab. The prompts and dialogs take their keys earlier.
fn nothing_open(app: &App) -> bool {
    !view_open(app) && !choosing(app) && app.drain.open.is_none() && !app.detail
}

// A list to pick from or the help is open.
fn choosing(app: &App) -> bool {
    let in_log = app.log.as_ref().is_some_and(|v| v.picker.is_some());
    in_log || app.help || app.picker.is_some() || app.shell_pick.is_some() || app.contexts.is_some()
}

// Text for the filter or the path of a file, or nothing: a name or a number is typed by hand, and no paste is a key.
pub fn handle_paste(app: &mut App, text: &str) {
    if app.add_file.is_some() {
        return paste_path(app, text);
    }
    if app.name_prompt.is_some() || !app.typing {
        return;
    }
    let text = strip_control(text);
    let room = filter_room(app, &text);
    set_filter(app, |f| f.extend(text.chars().take(room)));
}

// Nothing is open over the tab. It sees `r` too: Analysis and Resources retry their own lists.
fn tab_own_key(app: &mut App, key: KeyEvent) {
    let code = key.code;
    app.relist |= code == KeyCode::Char('r') && app.drain.open.is_none() && has_unreadable(app);
    match app.tab {
        // The prompt and the picker are not drawn before the first load.
        _ if matches!(code, KeyCode::Char('/' | 'n')) && app.overview.is_none() => {}
        _ if code == KeyCode::Char('t') => write_key(app, Act::Restart),
        _ if code == KeyCode::Char('s') => write_key(app, Act::Scale),
        _ if code == KeyCode::Char('u') => write_key(app, Act::Undo),
        _ if code == KeyCode::Char('m') => write_key(app, Act::Edit),
        _ if code == KeyCode::Delete => delete_key(app),
        _ if code == KeyCode::Char('e') => shell_key(app),
        _ if code == KeyCode::Char('w') => forward_key(app),
        _ if code == KeyCode::Char('z') => suspend_key(app),
        _ if code == KeyCode::Char('h') => run_key(app),
        Tab::Nodes => node_key(app, code),
        Tab::Pods => pod_key(app, code),
        Tab::Problems => problem_key(app, code),
        Tab::Resources => resources_key(app, key),
        Tab::Analysis => analysis_key(app, code),
        Tab::Overview => tab_key(app, code),
    }
}

fn close(app: &mut App) {
    if app.contexts_loading {
        app.contexts_loading = false;
    } else if app.shell_pick.is_some() && !app.help {
        app.shell_pick = None;
    } else if app.help {
        app.help = false;
    } else if clear_search(app) {
        // The view stays open; the next Esc closes it.
    } else if app.yaml.is_some() {
        close_yaml(app);
    } else if app.describe.is_some() {
        close_describe(app);
    } else if app.log.is_some() {
        close_log(app);
    } else if app.drain.open.is_some() {
        close_node(app);
    } else if app.detail || app.picker.is_some() || app.contexts.is_some() {
        (app.detail, app.picker, app.contexts) = (false, None, None);
    } else if app.pods_of.is_some() && filter_mut(app).is_empty() {
        leave_pods_of(app);
    } else if app.tab == Tab::Pods
        || (matches!(app.tab, Tab::Nodes | Tab::Resources) && !filter_mut(app).is_empty())
    {
        set_filter(app, String::clear);
    }
    if !view_open(app) {
        app.lost_row = None;
    }
}

// The text the `/` prompt edits: the search of an open view, the filter of Resources or Nodes,
// the Pods filter elsewhere.
fn filter_mut(app: &mut App) -> &mut String {
    match (&mut app.yaml, &mut app.describe, &mut app.log, app.tab) {
        (Some(view), _, _, _) => &mut view.search.text,
        (None, Some(view), _, _) => &mut view.search.text,
        (None, None, Some(view), _) => &mut view.search.text,
        (None, None, None, Tab::Resources) => &mut app.resources.row_filter,
        (None, None, None, Tab::Nodes) => &mut app.node_filter,
        (None, None, None, _) => match &mut app.pods_of {
            Some(of) => &mut of.filter,
            None => &mut app.filter,
        },
    }
}

// How many characters of `more` fit into the prompt. No name holds a `/` or a `=`, and a label key
// too long for a name has a `/`. A search takes no labels.
fn filter_room(app: &mut App, more: &str) -> usize {
    let searches = view_open(app);
    let text = filter_mut(app);
    let label = |text: &str| text.contains(['/', '=']);
    let most = match !searches && (label(text) || label(more)) {
        true => MAX_LABEL_FILTER,
        false => MAX_FILTER,
    };
    most.saturating_sub(text.chars().count())
}

fn set_filter(app: &mut App, change: impl FnOnce(&mut String)) {
    change(filter_mut(app));
    // The row under a view stays selected: `Esc` comes back to it.
    if view_open(app) {
        find_from_top(app);
    } else {
        app.selected = 0;
        app.resources.wanted_row = None;
        // The rows kept under a failure are not seen: the first one is not a choice to come back to.
        if app.tab == Tab::Resources && kind_failed(&app.resources) {
            app.resources.rows.clear();
            app.resources.listed = false;
        }
    }
}

fn step_filtered(app: &mut App, by: isize) {
    if view_open(app) {
        return step_match(app, by > 0);
    }
    if app.tab == Tab::Resources && kind_failed(&app.resources) {
        return;
    }
    app.selected = moved(app.selected, table_len(app), by);
    app.resources.wanted_row = None;
}

fn filter_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Esc if clear_search(app) => {}
        KeyCode::Esc => {
            app.typing = false;
            set_filter(app, String::clear);
        }
        KeyCode::Enter => keep_top(app, |app| app.typing = false),
        KeyCode::Backspace => set_filter(app, |f| {
            f.pop();
        }),
        KeyCode::Up => step_filtered(app, -1),
        KeyCode::Down => step_filtered(app, 1),
        KeyCode::Char(c) if !c.is_control() && filter_room(app, c.encode_utf8(&mut [0; 4])) > 0 => {
            set_filter(app, |f| f.push(c));
        }
        _ => {}
    }
}

// The row of `p` in the list as it is now: its name's position (+1, row 0 is "all"), or, if
// the name is gone, the old row clamped to the last one.
pub fn picker_row(names: &[String], p: &Picker) -> usize {
    match &p.name {
        None => 0,
        Some(n) => names
            .iter()
            .position(|x| x == n)
            .map_or_else(|| p.at.min(names.len()), |i| i + 1),
    }
}

fn picker_at(names: &[String], at: usize) -> Picker {
    Picker {
        at,
        name: at.checked_sub(1).and_then(|i| names.get(i).cloned()),
    }
}

fn picker_key(app: &mut App, code: KeyCode) {
    let names = namespaces(app);
    let Some(p) = app.picker.as_ref() else {
        return;
    };
    let at = picker_row(&names, p);
    let len = names.len() + 1;
    let to = match code {
        KeyCode::Char('j') | KeyCode::Down => moved(at, len, 1),
        KeyCode::Char('k') | KeyCode::Up => moved(at, len, -1),
        KeyCode::Char('g') => 0,
        KeyCode::Char('G') => len - 1,
        KeyCode::Enter => {
            // Only the pods were refused; a kind on Resources asks for itself.
            let denied = app.fallback.as_ref().filter(|_| app.tab != Tab::Resources);
            let every = || denied.map(|f| f.namespace.clone());
            app.scope = picker_at(&names, at).name.or_else(every);
            app.selected = 0;
            app.picker = None;
            if app.tab == Tab::Resources {
                request_kind(app);
            }
            return;
        }
        _ => at,
    };
    app.picker = Some(picker_at(&names, to));
}

fn node_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Char('d') => open_describe(app),
        KeyCode::Char('y') => open_yaml(app),
        KeyCode::Char('o') => cordon_key(app),
        KeyCode::Char('i') => drain_key(app),
        KeyCode::Char('P') => open_pods_of(app),
        KeyCode::Char('r') if denied_nodes(app).is_some() => app.nodes_request = true,
        // The block in place of the table has no prompt.
        KeyCode::Char('/') if unread_nodes(app).is_some() => {}
        KeyCode::Char('/') => app.typing = true,
        code => table_key(app, code, visible_nodes(app).len()),
    }
}

fn problem_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Char('l') => open_log(app),
        KeyCode::Char('d') => open_describe(app),
        KeyCode::Char('y') => open_yaml(app),
        code => table_key(app, code, app.problems.findings.len()),
    }
}

fn pod_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Char('l') => open_log(app),
        KeyCode::Char('d') => open_describe(app),
        KeyCode::Char('y') => open_yaml(app),
        KeyCode::Char('/') => app.typing = true,
        KeyCode::Char('n') if app.pods_of.is_none() => open_picker(app),
        KeyCode::Char('b') if app.overview.is_some() && table_len(app) > 0 => sort_key(app),
        code => table_key(app, code, visible_pods(app).len()),
    }
}

// The popup shows the selected row, so its keys are the row's; `detail` stays set and `Esc` from
// the view comes back to it.
fn detail_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Char('l') => open_log(app),
        KeyCode::Char('d') => open_describe(app),
        KeyCode::Char('y') => open_yaml(app),
        KeyCode::Char('t') => write_key(app, Act::Restart),
        KeyCode::Char('s') => write_key(app, Act::Scale),
        KeyCode::Char('u') => write_key(app, Act::Undo),
        KeyCode::Char('m') => write_key(app, Act::Edit),
        KeyCode::Delete => delete_key(app),
        KeyCode::Char('e') => shell_key(app),
        KeyCode::Char('w') => forward_key(app),
        KeyCode::Char('o') => cordon_key(app),
        KeyCode::Char('i') => drain_key(app),
        _ => {}
    }
}

fn open_picker(app: &mut App) {
    let names = namespaces(app);
    let current = app
        .scope
        .as_ref()
        .and_then(|s| names.iter().position(|n| n == s));
    app.picker = Some(picker_at(&names, current.map_or(0, |i| i + 1)));
}

fn table_key(app: &mut App, code: KeyCode, len: usize) {
    if matches!(
        code,
        KeyCode::Up | KeyCode::Down | KeyCode::Char('j' | 'k' | 'g' | 'G')
    ) {
        app.resources.wanted_row = None;
    }
    match code {
        KeyCode::Char('j') | KeyCode::Down => app.selected = moved(app.selected, len, 1),
        KeyCode::Char('k') | KeyCode::Up => app.selected = moved(app.selected, len, -1),
        KeyCode::Char('g') => app.selected = 0,
        KeyCode::Char('G') => app.selected = len.saturating_sub(1),
        KeyCode::Enter => app.detail = len > 0,
        _ => tab_key(app, code),
    }
}

// Each tab's rows differ, so a new tab starts at its first row.
fn tab_key(app: &mut App, code: KeyCode) {
    let tab = match code {
        KeyCode::Char(c) => numbered(c),
        KeyCode::Tab => Some(tab_after(app.tab, 1)),
        KeyCode::BackTab => Some(tab_after(app.tab, TABS.len() - 1)),
        _ => None,
    };
    // Over the pods of an object, `3` is a way to all pods.
    if let Some(tab) = tab.filter(|&tab| tab != app.tab || app.pods_of.is_some()) {
        go_to(app, tab);
    }
}

fn go_to(app: &mut App, tab: Tab) {
    if app.tab == Tab::Analysis {
        close_reports(app);
    }
    app.pods_of = None;
    app.resources.wanted_row = None;
    app.drain.stale |= tab == Tab::Overview;
    (app.tab, app.selected) = (tab, 0);
    resume_view(app);
}
// --- END FEATURE: key-map ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::AddedContexts;
    use crate::k8s::{
        ApiFailure, Clashes, DeploymentRow, EventListRow, GatewayKind, KINDS, KindId, KindLoaded,
        ReportUpdate, bounded, gateway_row, row_of,
    };
    use crate::theme::{Flavour, theme};
    use k8s_openapi::serde_json;
    use ratatui::crossterm::event::KeyEventState;

    fn app() -> App {
        App::new(theme(Flavour::Mocha, true), "".into(), String::new())
    }

    fn press(app: &mut App, code: KeyCode) {
        handle_key(app, KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn with_contexts(names: &[&str], current: &str) -> App {
        let mut a = app();
        a.context = current.into();
        press(&mut a, KeyCode::Char('x'));
        assert!(std::mem::take(&mut a.contexts_request));
        open_contexts(
            &mut a,
            Ok((
                names.iter().map(|n| (*n).to_owned()).collect(),
                Clashes::new(),
            )),
            Default::default(),
            current,
        );
        a
    }

    #[test]
    fn x_opens_the_context_picker_on_the_current_one_and_enter_picks_another() {
        let mut a = with_contexts(&["dead", "kind-k8rs"], "kind-k8rs");
        assert_eq!(a.contexts.as_ref().map(|p| p.at), Some(1));
        press(&mut a, KeyCode::Char('k'));
        press(&mut a, KeyCode::Char('2'));
        assert_eq!(a.tab, Tab::Overview);
        press(&mut a, KeyCode::Enter);
        assert!(a.contexts.is_none());
        assert_eq!(
            a.switch_request.as_ref().map(|c| c.name.as_str()),
            Some("dead")
        );
    }

    #[test]
    fn the_picker_moves_with_j_k_arrows_g_and_capital_g() {
        let mut a = with_contexts(&["a", "b", "c"], "a");
        let at = |a: &App| a.contexts.as_ref().map(|p| p.at);
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Down);
        assert_eq!(at(&a), Some(2));
        press(&mut a, KeyCode::Up);
        assert_eq!(at(&a), Some(1));
        press(&mut a, KeyCode::Char('G'));
        assert_eq!(at(&a), Some(2));
        press(&mut a, KeyCode::Char('g'));
        assert_eq!(at(&a), Some(0));
    }

    #[test]
    fn picking_the_current_context_or_pressing_esc_switches_nothing() {
        let mut a = with_contexts(&["dead", "kind-k8rs"], "kind-k8rs");
        press(&mut a, KeyCode::Enter);
        assert!((a.contexts.is_none(), a.switch_request.is_none()) == (true, true));
        let mut a = with_contexts(&["dead", "kind-k8rs"], "kind-k8rs");
        press(&mut a, KeyCode::Char('g'));
        press(&mut a, KeyCode::Esc);
        assert!(a.contexts.is_none() && a.switch_request.is_none());
    }

    #[test]
    fn x_is_not_a_picker_key_inside_a_popup_a_view_help_or_the_filter() {
        let mut a = app();
        a.tab = Tab::Pods;
        a.picker = Some(Picker { at: 0, name: None });
        press(&mut a, KeyCode::Char('x'));
        a.picker = None;
        a.help = true;
        press(&mut a, KeyCode::Char('x'));
        a.help = false;
        a.typing = true;
        press(&mut a, KeyCode::Char('x'));
        assert!(!a.contexts_request);
        assert_eq!(a.filter, "x");
        let mut a = with_contexts(&["a"], "a");
        press(&mut a, KeyCode::Char('x'));
        assert!(!a.contexts_request);
        press(&mut a, KeyCode::Char('r'));
        assert!(!a.retry_now);
    }

    #[test]
    fn while_the_names_load_only_q_ctrl_c_and_esc_work_and_x_asks_once() {
        let mut a = app();
        a.tab = Tab::Pods;
        press(&mut a, KeyCode::Char('x'));
        assert!(std::mem::take(&mut a.contexts_request) && a.contexts_loading);
        for code in [
            KeyCode::Char('x'),
            KeyCode::Char('j'),
            KeyCode::Char('?'),
            KeyCode::Char('r'),
            KeyCode::Char('/'),
            KeyCode::Enter,
            KeyCode::Char('2'),
        ] {
            press(&mut a, code);
        }
        assert!(!a.contexts_request && !a.help && !a.retry_now && !a.typing);
        assert_eq!((a.selected, a.tab, a.detail), (0, Tab::Pods, false));
        press(&mut a, KeyCode::Esc);
        assert!(!a.contexts_loading && !a.quit);
        press(&mut a, KeyCode::Char('x'));
        press(&mut a, KeyCode::Char('q'));
        assert!(a.quit);
        let mut a = app();
        press(&mut a, KeyCode::Char('x'));
        handle_key(
            &mut a,
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        );
        assert!(a.quit);
    }

    #[test]
    fn a_name_that_is_not_safe_to_draw_is_listed_cleaned_and_picked_by_its_raw_name() {
        let long = "x".repeat(1000);
        let raw = ["a\x1b[2Jb".to_owned(), long.clone(), "ok".to_owned()];
        let mut a = app();
        a.context = bounded("a\x1b[2Jb");
        open_contexts(
            &mut a,
            Ok((raw.to_vec(), Clashes::new())),
            Default::default(),
            "a\x1b[2Jb",
        );
        let p = a.contexts.as_ref().unwrap();
        assert_eq!(p.at, 0);
        assert!(p.names.iter().all(|n| bounded(&n.shown) == n.shown));
        assert_eq!(p.names[0].shown, "a[2Jb");
        assert_eq!(p.names.len(), 3);
        press(&mut a, KeyCode::Enter);
        assert!(a.switch_request.is_none());
        open_contexts(
            &mut a,
            Ok((raw.to_vec(), Clashes::new())),
            Default::default(),
            "a\x1b[2Jb",
        );
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Enter);
        assert_eq!(
            a.switch_request.as_ref().map(|c| c.name.as_str()),
            Some(long.as_str())
        );
    }

    #[test]
    fn a_clashing_context_carries_its_warning_by_its_raw_name_and_can_still_be_picked() {
        let mut a = app();
        let clashes = Clashes::from([("d\x1bev".to_owned(), vec!["why".to_owned()])]);
        let names = vec!["d\x1bev".to_owned(), "dev".to_owned()];
        open_contexts(&mut a, Ok((names, clashes)), Default::default(), "dev");
        let p = a.contexts.as_ref().unwrap();
        assert_eq!(p.names[0].warnings, ["why"]);
        assert!(p.names[1].warnings.is_empty());
        press(&mut a, KeyCode::Char('k'));
        press(&mut a, KeyCode::Enter);
        assert_eq!(
            a.switch_request.as_ref().map(|c| c.name.as_str()),
            Some("d\x1bev")
        );
    }

    #[test]
    fn a_context_name_repeated_in_one_file_has_its_warning_on_every_row() {
        let mut a = app();
        let clashes = Clashes::from([("dev".to_owned(), vec!["why".to_owned()])]);
        let names = vec!["dev".to_owned(), "dev".to_owned()];
        open_contexts(&mut a, Ok((names, clashes)), Default::default(), "");
        let p = a.contexts.as_ref().unwrap();
        assert!(p.names.iter().all(|n| n.warnings == ["why"]));
    }

    #[test]
    fn two_names_with_the_same_cleaned_copy_are_still_told_apart() {
        let (first, second) = ("p\x1bq".to_owned(), "p\x07q".to_owned());
        let mut a = app();
        a.context = bounded(&first);
        open_contexts(
            &mut a,
            Ok((vec![first, second.clone()], Clashes::new())),
            Default::default(),
            "p\x1bq",
        );
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Enter);
        assert_eq!(
            a.switch_request.as_ref().map(|c| c.name.as_str()),
            Some(second.as_str())
        );
    }

    #[test]
    fn a_name_of_control_characters_only_is_not_a_blank_row() {
        let mut a = app();
        open_contexts(
            &mut a,
            Ok((vec!["\x1b".into()], Clashes::new())),
            Default::default(),
            "",
        );
        assert_eq!(
            a.contexts.as_ref().unwrap().names[0].shown,
            "(unprintable name)"
        );
    }

    #[test]
    fn d_and_y_open_nothing_on_a_resources_table_without_a_row() {
        let mut a = app();
        a.tab = Tab::Resources;
        for listed in [false, true] {
            a.resources.listed = listed;
            press(&mut a, KeyCode::Char('d'));
            press(&mut a, KeyCode::Char('y'));
            press(&mut a, KeyCode::Enter);
            assert!(a.describe.is_none() && a.yaml.is_none());
            assert!(a.describe_request.is_none() && a.yaml_request.is_none());
        }
    }

    #[test]
    fn opening_the_picker_ends_the_loading_state() {
        let mut a = app();
        press(&mut a, KeyCode::Char('x'));
        open_contexts(
            &mut a,
            Ok((vec!["a".into()], Clashes::new())),
            Default::default(),
            "a",
        );
        assert!(!a.contexts_loading && a.contexts.is_some());
    }

    #[test]
    fn a_kubeconfig_that_cannot_be_read_opens_the_picker_with_the_reason() {
        let mut a = app();
        open_contexts(
            &mut a,
            Err("no kubeconfig found".into()),
            Default::default(),
            "",
        );
        let p = a.contexts.as_ref().unwrap();
        assert!(p.names.is_empty() && p.error.is_some());
        press(&mut a, KeyCode::Enter);
        assert!(a.contexts.is_none() && a.switch_request.is_none());
    }

    // On `context` with `prod` protected.
    fn guarded(context: &str) -> App {
        let mut a = App::new(theme(Flavour::Mocha, true), context.into(), String::new());
        a.marks = Marks::of(&["prod"]);
        a
    }

    fn turn_writes_on(a: &mut App) {
        guard::ask_for_writes(a);
        type_text(a, "prod");
        press(a, KeyCode::Enter);
    }

    #[test]
    fn the_guard_follows_the_context_and_a_switch_turns_writes_off_again() {
        let mut a = guarded("prod");
        assert!(is_protected(&a) && !a.writes_on);
        turn_writes_on(&mut a);
        assert!(a.writes_on && a.name_prompt.is_none());
        reset_for_context(&mut a, "dev".into());
        assert!(!is_protected(&a) && !a.writes_on);
        guard::ask_for_writes(&mut a);
        assert!(a.name_prompt.is_none());
        reset_for_context(&mut a, "prod".into());
        assert!(is_protected(&a) && !a.writes_on);
        guard::ask_for_writes(&mut a);
        reset_for_context(&mut a, "prod".into());
        assert!(a.name_prompt.is_none());
    }

    #[test]
    fn nothing_turns_writes_on_under_read_only_or_on_a_name_clash() {
        for block in [(|a: &mut App| a.read_only = true) as fn(&mut App), |a| {
            a.name_clash = true
        }] {
            let mut a = guarded("prod");
            block(&mut a);
            guard::ask_for_writes(&mut a);
            assert!(a.name_prompt.is_none());
            let mut a = guarded("prod");
            guard::ask_for_writes(&mut a);
            block(&mut a);
            type_text(&mut a, "prod");
            press(&mut a, KeyCode::Enter);
            assert!(!a.writes_on);
        }
    }

    #[test]
    fn marks_that_could_not_be_read_protect_every_context_and_p_is_dead() {
        let mut a = with_contexts(&["dev"], "dev");
        a.raw_context = "dev".into();
        a.marks.unread = Some("broken".into());
        assert!(is_protected(&a));
        press(&mut a, KeyCode::Char('p'));
        assert!(a.mark_request.is_none() && a.name_prompt.is_none());
    }

    fn added_files(files: &[(&str, Result<&[&str], &str>)]) -> Listed {
        let file = |(path, names): &(&str, Result<&[&str], &str>)| AddedContexts {
            path: path.into(),
            names: names
                .map(|names| names.iter().map(|n| (*n).to_owned()).collect())
                .map_err(str::to_owned),
            open_to_others: false,
            listed: Some(path.into()),
            found_too: false,
            is_dir: false,
        };
        (files.iter().map(file).collect(), None)
    }

    fn rows(a: &App) -> Vec<(Option<&str>, &str)> {
        let names = a.contexts.iter().flat_map(|p| &p.names);
        names
            .map(|n| {
                (
                    n.id.file.as_deref().and_then(|f| f.to_str()),
                    n.id.name.as_str(),
                )
            })
            .collect()
    }

    // `dev` clashes in the own kubeconfig; it is in both files too, and the session is on that of `b`.
    fn with_files() -> App {
        let mut a = app();
        let clashes = Clashes::from([("dev".to_owned(), vec!["why".to_owned()])]);
        let added = added_files(&[
            ("/c/a.yaml", Ok(&["dev", "prod"])),
            ("/c/b.yaml", Ok(&["dev"])),
            ("/c/old.yaml", Err("is not there")),
        ]);
        let own = Ok((vec!["dev".into()], clashes));
        open_contexts(&mut a, own, added, of_file("/c/b.yaml", "dev"));
        a
    }

    #[test]
    fn the_contexts_of_added_files_follow_the_own_ones_file_by_file() {
        let a = with_files();
        let expected = [
            (None, "dev"),
            (Some("/c/a.yaml"), "dev"),
            (Some("/c/a.yaml"), "prod"),
            (Some("/c/b.yaml"), "dev"),
            (Some("/c/old.yaml"), ""),
        ];
        assert_eq!(rows(&a), expected);
        let p = a.contexts.as_ref().unwrap();
        assert_eq!((p.at, p.current), (3, Some(3)));
        assert_eq!(p.names[4].shown, "/c/old.yaml");
        let problems = p.names.iter().map(|n| n.problem.as_deref());
        let problems: Vec<_> = problems.collect();
        let why = Some("/c/old.yaml is not there.");
        assert_eq!(problems, [None, None, None, None, why]);
    }

    #[test]
    fn enter_on_one_of_two_equal_names_asks_for_its_file() {
        for (up, file) in [(3, None), (2, Some("/c/a.yaml")), (0, Some("/c/b.yaml"))] {
            let mut a = with_files();
            (0..up).for_each(|_| press(&mut a, KeyCode::Char('k')));
            press(&mut a, KeyCode::Enter);
            let asked = a.switch_request.take();
            // The session is on that of `b.yaml` already.
            let expected = (up > 0).then(|| ContextId {
                file: file.map(Into::into),
                name: "dev".into(),
            });
            assert_eq!(asked, expected, "{file:?}");
            assert!(a.contexts.is_none());
        }
    }

    #[test]
    fn a_clash_of_the_own_kubeconfig_is_no_clash_of_an_added_file() {
        let mut a = with_files();
        let warned = |a: &App| -> Vec<bool> {
            let names = a.contexts.iter().flat_map(|p| &p.names);
            names.map(|n| !n.warnings.is_empty()).collect()
        };
        assert_eq!(warned(&a), [true, false, false, false, false]);
        press(&mut a, KeyCode::Char('p'));
        let prompt = a.name_prompt.as_ref().unwrap();
        assert!(!prompt.name_clash && prompt.id == of_file("/c/b.yaml", "dev"));
    }

    #[test]
    fn a_file_that_others_can_read_is_warned_about_and_can_still_be_changed_and_picked() {
        let read = |files: &[(&str, Result<&[&str], &str>)]| {
            let (mut listed, problem) = added_files(files);
            listed.iter_mut().for_each(|f| f.open_to_others = true);
            let mut a = app();
            open_contexts(&mut a, Ok(Default::default()), (listed, problem), "");
            a
        };
        let mut a = read(&[("/c/a.yaml", Ok(&["dev"]))]);
        let name = &a.contexts.as_ref().unwrap().names[0];
        assert!(name.exposed.is_some() && name.warnings.is_empty());
        press(&mut a, KeyCode::Char('p'));
        assert!(!a.name_prompt.as_ref().unwrap().name_clash);
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.switch_request, Some(of_file("/c/a.yaml", "dev")));
        // The list may hold a secret, so no path without contexts is named.
        let a = read(&[
            ("/c/a.yaml", Err("is not valid YAML")),
            ("secret", Err("is not a path that k8rs can use")),
        ]);
        let names = &a.contexts.as_ref().unwrap().names;
        assert!(names.iter().all(|n| n.is_hidden && n.exposed.is_none()));
    }

    #[test]
    fn enter_and_p_do_nothing_on_a_file_without_contexts() {
        let mut a = with_files();
        press(&mut a, KeyCode::Char('G'));
        for code in [KeyCode::Enter, KeyCode::Char('p')] {
            press(&mut a, code);
            assert_eq!(a.contexts.as_ref().map(|p| p.at), Some(4), "{code:?}");
            assert!(a.switch_request.is_none() && a.mark_request.is_none());
            assert!(a.name_prompt.is_none());
        }
    }

    fn will_say(a: &App) -> Option<&str> {
        a.forgetting.as_ref().map(|f| f.told.as_str())
    }

    fn forgets(path: &str) -> Option<FileRequest> {
        Some(FileRequest::Forget(path.into()))
    }

    #[test]
    fn d_asks_to_forget_the_file_of_the_row_whatever_is_wrong_with_it() {
        for (at, path, told) in [
            (1, "/c/a.yaml", "Forgot /c/a.yaml. The file is still there."),
            (2, "/c/a.yaml", "Forgot /c/a.yaml. The file is still there."),
            (4, "/c/old.yaml", "Forgot /c/old.yaml."),
        ] {
            let mut a = with_files();
            a.contexts.as_mut().unwrap().at = at;
            press(&mut a, KeyCode::Char('D'));
            assert_eq!(a.file_request.take(), forgets(path), "{at}");
            assert_eq!(will_say(&a), Some(told));
            assert!(
                a.contexts.is_some() && a.status.is_none(),
                "not said before it is done"
            );
            press(&mut a, KeyCode::Char('D'));
            assert_eq!(a.file_request, None, "the first one is on its way");
        }
    }

    // Made up, as in `a_line_that_is_no_path_is_not_shown_because_it_may_hold_a_secret`.
    #[test]
    fn d_on_a_line_that_may_hold_a_secret_takes_it_off_without_naming_it() {
        let mut a = app();
        let bad = Err("is not a path that k8rs can use");
        let files = added_files(&[("MadeUpToken", bad), ("/c/a.yaml", Ok(&["dev"]))]);
        open_contexts(&mut a, Ok(Default::default()), files, "");
        press(&mut a, KeyCode::Char('g'));
        press(&mut a, KeyCode::Char('D'));
        assert_eq!(a.file_request, forgets("MadeUpToken"));
        assert_eq!(will_say(&a), Some("Took the line off the list."));
    }

    // Without the line that gives the list away, the next read would show the others.
    #[test]
    fn d_keeps_the_last_line_that_is_no_path_while_others_are_hidden_because_of_it() {
        let bad = Err("is not a path that k8rs can use");
        let gone = Err("is not there");
        let picker = |files: &[(&str, Result<&[&str], &str>)], problem: Option<&str>| {
            let mut a = app();
            let listed = (added_files(files).0, problem.map(str::to_owned));
            open_contexts(&mut a, Ok(Default::default()), listed, "");
            a
        };
        let good = ("/c/a.yaml", Ok(&["dev"][..]));
        let files = [("/MadeUpKey", gone), ("MadeUpKey", bad), good];
        let refused = |a: &mut App| {
            a.contexts.as_mut().unwrap().at = 1;
            press(a, KeyCode::Char('D'));
            let note = a.contexts.as_ref().unwrap().note.clone();
            (a.file_request.is_none() && a.forgetting.is_none(), note)
        };
        let why = "Because of this line, others that may hold a secret are not shown. Take those off first, or edit the list by hand.";
        assert_eq!(refused(&mut picker(&files, None)), (true, Some(why.into())));
        // More lines than the picker has rows for.
        let long = [good, ("MadeUpKey", bad)];
        assert_eq!(
            refused(&mut picker(&long, Some("too long"))),
            (true, Some(why.into()))
        );
        // A second one keeps the others hidden, and so the first may go.
        let two = [("/MadeUpKey", gone), ("MadeUpKey", bad), ("MadeUpEnd", bad)];
        assert_eq!(refused(&mut picker(&two, None)), (false, None));
        let mut a = picker(&files, None);
        press(&mut a, KeyCode::Char('g'));
        press(&mut a, KeyCode::Char('D'));
        assert_eq!(a.file_request, forgets("/MadeUpKey"));
    }

    #[test]
    fn enter_never_connects_through_a_file_that_is_being_forgotten() {
        let mut a = with_files();
        a.contexts.as_mut().unwrap().at = 1;
        press(&mut a, KeyCode::Char('D'));
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Enter);
        assert!(a.switch_request.is_none() && a.contexts.is_some());
        press(&mut a, KeyCode::Char('g'));
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.switch_request, Some("dev".into()));
    }

    // The contexts may take long to be read again.
    #[test]
    fn the_rows_of_a_forgotten_file_go_at_once_and_only_when_it_is_off_the_list() {
        for (row, left) in [
            (1, of_file("/c/b.yaml", "dev")),
            (4, of_file("/c/b.yaml", "dev")),
        ] {
            let mut a = with_files();
            a.contexts.as_mut().unwrap().at = row;
            press(&mut a, KeyCode::Char('D'));
            let before = rows(&a).len();
            apply_files_change(&mut a, Marks::default(), None);
            assert!(rows(&a).len() < before);
            let p = a.contexts.as_ref().unwrap();
            assert_eq!(p.names[p.at].id, left, "{row}");
            let current = &p.names[p.current.unwrap()].id;
            assert_eq!(current, &of_file("/c/b.yaml", "dev"));
        }
        let mut a = with_files();
        a.contexts.as_mut().unwrap().at = 1;
        press(&mut a, KeyCode::Char('D'));
        apply_files_change(&mut a, Marks::default(), Some("full".into()));
        assert_eq!(rows(&a).len(), 5);
    }

    #[test]
    fn a_failed_mark_and_a_failed_list_are_told_until_their_own_next_change() {
        let mut a = with_files();
        apply_mark_change(&mut a, Marks::default(), Some("mark".into()));
        apply_files_change(&mut a, Marks::default(), None);
        assert_eq!(a.mark_error.as_deref(), Some("mark"));
        apply_files_change(&mut a, Marks::default(), Some("list".into()));
        apply_mark_change(&mut a, Marks::default(), None);
        assert_eq!(
            (a.mark_error.as_deref(), a.file_error.as_deref()),
            (None, Some("list"))
        );
        apply_files_change(&mut a, Marks::default(), None);
        assert_eq!(a.file_error, None);
    }

    // The next `D` asks nothing, so it must not stand on another file.
    #[test]
    fn a_file_that_answers_in_the_second_read_keeps_the_highlight() {
        let mut a = with_files();
        press(&mut a, KeyCode::Char('G'));
        let files = added_files(&[("/c/b.yaml", Ok(&["dev"])), ("/c/old.yaml", Ok(&["prod"]))]);
        let own = Ok((vec!["dev".into()], Clashes::new()));
        open_contexts(&mut a, own, files, of_file("/c/b.yaml", "dev"));
        let p = a.contexts.as_ref().unwrap();
        assert_eq!(p.names[p.at].id, of_file("/c/old.yaml", "prod"));
    }

    #[test]
    fn d_does_nothing_on_an_own_context_under_the_help_and_without_a_row() {
        let mut a = with_files();
        press(&mut a, KeyCode::Char('g'));
        press(&mut a, KeyCode::Char('D'));
        assert!(a.file_request.is_none() && a.forgetting.is_none());
        let mut a = with_files();
        a.contexts.as_mut().unwrap().at = 1;
        press(&mut a, KeyCode::Char('?'));
        press(&mut a, KeyCode::Char('D'));
        assert!(a.file_request.is_none() && a.forgetting.is_none());
        let mut a = with_contexts(&[], "");
        press(&mut a, KeyCode::Char('D'));
        assert!(a.file_request.is_none() && a.forgetting.is_none());
    }

    #[test]
    fn d_on_the_file_of_the_connected_context_only_says_why_until_the_next_key() {
        let mut a = with_files();
        a.kubeconfig = Some("/c/a.yaml".into());
        // Also on another context of that file, and not on another file.
        for at in [1, 2] {
            a.contexts.as_mut().unwrap().at = at;
            press(&mut a, KeyCode::Char('D'));
            assert!(a.file_request.is_none() && a.forgetting.is_none());
            let note = a.contexts.as_ref().unwrap().note.as_deref();
            let why = "k8rs is connected through this file. Pick a context of another file first.";
            assert_eq!(note, Some(why));
        }
        press(&mut a, KeyCode::Char('j'));
        assert_eq!(a.contexts.as_ref().unwrap().note, None);
        press(&mut a, KeyCode::Char('D'));
        assert_eq!(a.file_request, forgets("/c/b.yaml"));
    }

    #[test]
    fn a_picker_that_is_read_again_keeps_its_row_or_the_nearest_one() {
        let own = || Ok((vec!["dev".into()], Clashes::new()));
        let again = |a: &mut App, files: &[(&str, Result<&[&str], &str>)]| {
            open_contexts(a, own(), added_files(files), of_file("/c/b.yaml", "dev"));
            let p = a.contexts.as_ref().unwrap();
            let id = &p.names[p.at].id;
            (id.file.clone(), id.name.clone())
        };
        let at = |file: &str, name: &str| (Some(PathBuf::from(file)), name.to_owned());
        let a_file = ("/c/a.yaml", Ok(&["dev", "prod"][..]));
        let b_file = ("/c/b.yaml", Ok(&["dev"][..]));
        let old = ("/c/old.yaml", Err("is not there"));
        for (row, files, expected) in [
            (2, &[a_file, b_file][..], at("/c/a.yaml", "prod")),
            (1, &[b_file, old], at("/c/b.yaml", "dev")),
            (4, &[a_file, b_file], at("/c/b.yaml", "dev")),
            (4, &[a_file], at("/c/a.yaml", "prod")),
            (3, &[], (None, "dev".to_owned())),
        ] {
            let mut a = with_files();
            let p = a.contexts.as_mut().unwrap();
            (p.at, p.note) = (row, Some("why".into()));
            assert_eq!(again(&mut a, files), expected, "{row}");
            let note = a.contexts.as_ref().unwrap().note.as_deref();
            assert_eq!(note, Some("why"), "only a key takes it away");
        }
    }

    // `kubectl` takes an empty name for none, so the session can only have failed there.
    #[test]
    fn a_file_without_contexts_is_never_the_current_row() {
        let mut a = app();
        let added = added_files(&[("/c/a.yaml", Err("is not there"))]);
        let own = Ok((vec!["dev".into()], Clashes::new()));
        open_contexts(&mut a, own, added, of_file("/c/a.yaml", ""));
        let p = a.contexts.as_ref().unwrap();
        assert_eq!((p.at, p.current), (0, None));
    }

    #[test]
    fn a_line_that_hides_something_is_written_out_in_its_row() {
        let mut a = app();
        let bad = Err("is not a path that k8rs can use");
        let added = added_files(&[("/c/a\u{200b}.yaml", bad), ("/c/a.yaml", Ok(&["dev"]))]);
        open_contexts(&mut a, Ok(Default::default()), added, "");
        let row = &a.contexts.as_ref().unwrap().names[0];
        assert_eq!(row.shown, r"/c/a\u{200b}.yaml");
        let why = r"/c/a\u{200b}.yaml is not a path that k8rs can use.";
        assert_eq!(row.problem.as_deref(), Some(why));
    }

    // Made up: a kubeconfig or a key written into the list instead of a path.
    #[test]
    fn a_line_that_is_no_path_is_not_shown_because_it_may_hold_a_secret() {
        let bad = Err("is not a path that k8rs can use");
        let gone = Err("is not there");
        let hidden = "A line of the list is not a path that k8rs can use. It is not shown, because it may hold a secret.";
        let dollar = |a: &App| crate::ui::command(a).to_string();
        for line in ["    token: MadeUpToken", "MadeUpToken", ""] {
            let mut a = app();
            // A line of a key can start with a slash too.
            let files = [
                (line, bad),
                ("/MadeUpKey", gone),
                ("/c/a.yaml", Ok(&["dev"][..])),
            ];
            open_contexts(&mut a, Ok(Default::default()), added_files(&files), "");
            for at in [0, 1] {
                a.contexts.as_mut().unwrap().at = at;
                let row = &a.contexts.as_ref().unwrap().names[at];
                assert_eq!(row.shown, "A line of the list");
                assert_eq!(row.problem.as_deref(), Some(hidden));
                assert_eq!(dollar(&a), "kubectl config get-contexts");
            }
            assert_eq!(a.contexts.as_ref().unwrap().names[2].shown, "dev");
        }
        let mut a = app();
        let files = [("/c/old.yaml", gone), ("~/a.yaml", bad)];
        open_contexts(&mut a, Ok(Default::default()), added_files(&files), "");
        let names = &a.contexts.as_ref().unwrap().names;
        assert_eq!(
            (names[0].shown.as_str(), names[1].shown.as_str()),
            ("/c/old.yaml", "~/a.yaml")
        );
    }

    #[test]
    fn in_the_name_prompt_every_key_is_text_and_only_the_exact_name_confirms() {
        let mut a = guarded("prod");
        guard::ask_for_writes(&mut a);
        let typed = |a: &App| a.name_prompt.as_ref().map(|p| p.typed.clone());
        type_text(&mut a, "q?rx2");
        assert_eq!(typed(&a).as_deref(), Some("q?rx2"));
        assert!(!a.quit && !a.help && !a.contexts_request && a.tab == Tab::Overview);
        press(&mut a, KeyCode::Enter);
        assert!(a.name_prompt.is_some() && !a.writes_on);
        (0..6).for_each(|_| press(&mut a, KeyCode::Backspace));
        type_text(&mut a, "Prod");
        press(&mut a, KeyCode::Enter);
        assert!(a.name_prompt.is_some() && !a.writes_on);
        press(&mut a, KeyCode::Esc);
        assert!(a.name_prompt.is_none() && !a.writes_on);
        guard::ask_for_writes(&mut a);
        assert_eq!(typed(&a).as_deref(), Some(""));
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        handle_key(&mut a, ctrl_c);
        assert!(a.quit);
    }

    #[test]
    fn a_name_that_cannot_be_drawn_is_typed_as_it_is_shown() {
        let mut a = guarded("\x1b");
        a.marks = Marks::of(&["\x1b"]);
        guard::ask_for_writes(&mut a);
        press(&mut a, KeyCode::Enter);
        assert!(!a.writes_on);
        type_text(&mut a, "(unprintable name)");
        press(&mut a, KeyCode::Enter);
        assert!(a.writes_on);
    }

    #[test]
    fn p_protects_at_once_and_removing_the_mark_asks_for_the_raw_contexts_shown_name() {
        let mut a = with_contexts(&["d\x1bev", "prod"], "prod");
        a.marks = Marks::of(&["d\x1bev"]);
        press(&mut a, KeyCode::Char('p'));
        let asked = a.mark_request.take().unwrap();
        assert!(asked.protect && asked.context == "prod".into() && a.name_prompt.is_none());
        press(&mut a, KeyCode::Char('k'));
        press(&mut a, KeyCode::Char('p'));
        assert!(a.mark_request.is_none());
        press(&mut a, KeyCode::Esc);
        assert!(a.name_prompt.is_none() && a.contexts.is_some());
        press(&mut a, KeyCode::Char('p'));
        type_text(&mut a, "dev");
        press(&mut a, KeyCode::Enter);
        let asked = a.mark_request.take().unwrap();
        assert!(!asked.protect && asked.context == "d\x1bev".into());
        assert!(a.name_prompt.is_none() && a.contexts.is_some() && !a.writes_on);
    }

    fn of_file(file: &str, name: &str) -> ContextId {
        ContextId {
            file: Some(file.into()),
            name: name.into(),
        }
    }

    // `dev` of the own kubeconfig, of `a.yaml` and of `b.yaml`, on the one of `b.yaml`.
    fn with_added() -> App {
        let mut a = with_contexts(&["dev", "dev", "dev"], "dev");
        let p = a.contexts.as_mut().unwrap();
        p.names[1].id = of_file("/c/a.yaml", "dev");
        p.names[2].id = of_file("/c/b.yaml", "dev");
        p.at = 2;
        a
    }

    #[test]
    fn p_on_a_context_of_an_added_file_asks_for_the_exception_of_that_file_only() {
        let mut a = with_added();
        press(&mut a, KeyCode::Char('p'));
        assert!(a.mark_request.is_none() && a.name_prompt.is_some());
        type_text(&mut a, "dev");
        press(&mut a, KeyCode::Enter);
        let asked = a.mark_request.take().expect("a request");
        assert!(!asked.protect && asked.context == of_file("/c/b.yaml", "dev"));
        press(&mut a, KeyCode::Char('g'));
        press(&mut a, KeyCode::Char('p'));
        let asked = a.mark_request.take().expect("a request");
        assert!(asked.protect && asked.context == "dev".into());
    }

    #[test]
    fn p_on_a_name_that_is_marked_itself_only_says_why_until_the_next_key() {
        for next in ['j', 'k', '?', 'C'] {
            let mut a = with_added();
            a.marks = Marks::of(&["dev"]);
            press(&mut a, KeyCode::Char('p'));
            assert!(a.mark_request.is_none() && a.name_prompt.is_none());
            let note = |a: &App| a.contexts.as_ref().unwrap().note.clone();
            assert!(note(&a).is_some());
            press(&mut a, KeyCode::Char(next));
            assert_eq!(note(&a), None, "{next}");
        }
        let mut a = with_added();
        a.marks = Marks::of(&["dev"]);
        press(&mut a, KeyCode::Char('g'));
        press(&mut a, KeyCode::Char('p'));
        assert!(a.name_prompt.is_some(), "the one without a file is asked");
    }

    #[test]
    fn writes_turned_on_in_an_added_context_go_off_when_its_exception_goes() {
        let dir = std::env::temp_dir().join(format!("k8rs-exception-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = crate::marks::MarksFile::new(dir.to_str(), None);
        let here = of_file("/c/a.yaml", "dev");
        let mut a = App::new(theme(Flavour::Mocha, true), here.clone(), String::new());
        assert!(is_protected(&a));
        let (opened, _) = file.change(&here, false);
        apply_marks(&mut a, opened);
        assert!(!is_protected(&a));
        a.writes_on = true;
        apply_marks(&mut a, file.change(of_file("/c/b.yaml", "dev"), false).0);
        assert!(a.writes_on);
        apply_marks(&mut a, file.change(&here, true).0);
        assert!(!a.writes_on && is_protected(&a));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn p_is_not_a_picker_key_under_the_help_popup() {
        let mut a = with_contexts(&["dev"], "dev");
        press(&mut a, KeyCode::Char('?'));
        press(&mut a, KeyCode::Char('p'));
        assert!(a.mark_request.is_none());
    }

    #[test]
    fn a_changed_mark_turns_writes_off_only_in_its_own_context() {
        let mut a = guarded("prod");
        turn_writes_on(&mut a);
        apply_mark_change(&mut a, Marks::of(&["dev", "prod"]), None);
        assert!(a.writes_on);
        apply_mark_change(&mut a, Marks::of(&["dev", "prod"]), Some("full".into()));
        assert!(a.writes_on);
        apply_mark_change(&mut a, Marks::of(&[]), None);
        assert!(!a.writes_on && !is_protected(&a));
        apply_mark_change(&mut a, Marks::of(&["prod"]), None);
        assert!(!a.writes_on && is_protected(&a));
    }

    #[test]
    fn why_a_mark_failed_waits_for_the_next_picker_and_goes_away_with_the_next_change() {
        let mut a = with_contexts(&["dev"], "dev");
        press(&mut a, KeyCode::Char('p'));
        press(&mut a, KeyCode::Esc);
        apply_mark_change(&mut a, Marks::default(), Some("full".into()));
        reset_for_context(&mut a, "prod".into());
        apply_marks(&mut a, Marks::default());
        open_contexts(
            &mut a,
            Ok((vec!["dev".into()], Clashes::new())),
            Default::default(),
            "prod",
        );
        assert_eq!(a.mark_error.as_deref(), Some("full"));
        apply_mark_change(&mut a, Marks::default(), None);
        assert!(a.mark_error.is_none());
    }

    #[test]
    fn a_reset_takes_the_file_of_the_new_context_and_drops_that_of_the_old() {
        let izmir = ContextId {
            file: Some("/home/me/izmir/config".into()),
            name: "admin".into(),
        };
        let mut a = guarded("dev");
        reset_for_context(&mut a, izmir.clone());
        assert_eq!(a.kubeconfig, izmir.file);
        assert_eq!(a.context_id(), izmir);
        assert_eq!(a.context, "izmir/config · admin");
        reset_for_context(&mut a, "admin".into());
        assert_eq!((a.kubeconfig.as_ref(), a.context.as_str()), (None, "admin"));
        assert_eq!(a.context_id(), "admin".into());
    }

    #[test]
    fn a_context_that_was_switched_to_is_not_known_to_be_the_current_one() {
        let mut a = guarded("dev");
        assert!(!a.off_current);
        reset_for_context(&mut a, "prod".into());
        assert!(a.off_current);
    }

    #[test]
    fn the_picker_does_not_take_the_same_name_of_another_file_for_the_current_context() {
        let mut a = guarded("dev");
        let izmir = ContextId {
            file: Some("/home/me/izmir/config".into()),
            name: "dev".into(),
        };
        open_contexts(
            &mut a,
            Ok((vec!["dev".into()], Clashes::new())),
            Default::default(),
            &izmir,
        );
        assert_eq!(a.contexts.as_ref().unwrap().current, None);
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.switch_request, Some("dev".into()));
    }

    #[test]
    fn a_context_switch_clears_every_store_and_keeps_the_counters() {
        let mut a = every_store_filled();
        a.read_only = true;
        a.name_clash = true;
        a.marks = Marks::of(&["prod"]);
        a.forgetting = Some(Forgetting {
            file: "/c/a.yaml".into(),
            told: "Forgot".into(),
            stays: false,
        });
        a.file_error = Some("full".into());
        reset_for_context(&mut a, "dead".into());
        assert!(a.forgetting.is_some(), "the list is still being written");
        assert!(a.file_error.is_some(), "the next picker tells it");
        assert!(a.read_only && !a.name_clash && a.marks.covers("prod"));
        assert_eq!((a.context.as_str(), a.server.as_str()), ("dead", ""));
        assert!(a.nodes.is_empty() && a.pods.is_empty() && a.pod_objs.is_empty());
        assert!(a.node_objs.is_empty() && a.event_objs.is_empty());
        assert!(!a.pods_listed && !a.nodes_listed && !a.hpas_listed);
        assert!(a.job_objs.is_empty() && a.jobs_error.is_none());
        assert!(a.create_objs.is_empty() && a.creates_error.is_none());
        assert!(a.hpa_objs.is_empty() && a.hpas_error.is_none());
        assert!(a.overview.is_none());
        assert!(a.scope.is_none() && a.filter.is_empty() && a.picker.is_none());
        assert!(a.node_filter.is_empty());
        assert_eq!(a.pod_sort, PodSort::Name);
        assert!(a.pods_of.is_none());
        assert!(!a.typing && a.log.is_none(), "a search goes with its view");
        assert!((a.selected, a.detail) == (0, false) && a.nodes_error.is_none());
        assert!(a.resources.rows.is_empty() && !a.resources.listed);
        assert!(a.resources.row_filter.is_empty() && a.resources.id == 8);
        assert!(a.resources.last_kinds.is_empty());
        assert!(a.kind_request.is_none());
        assert!(a.drain.nodes.is_empty() && a.drain.open.is_none() && !a.drain.stale);
        assert!(a.report == Report::Drain && a.capacity.is_empty() && a.waste.is_empty());
        assert!(a.versions.is_empty() && a.certificates.is_empty());
        assert!(!a.version_request && !a.version_retry_pending && a.version_reads.is_empty());
        assert!(a.reports.id == 9 && reports_are_loading(&a) && a.report_request.is_none());
        assert!(a.loading && a.failure.is_none());
        assert_eq!((a.log_ids, a.describe_ids, a.yaml_ids), (4, 5, 6));
        assert!(a.owner_ids == 7 && a.owner.is_none());
        assert_eq!((a.tab, a.width, a.height), (Tab::Resources, 90, 30));
        assert!(!a.timer_pending && !a.contexts_loading);
        assert!(a.quit);
    }

    fn reports_are_loading(a: &App) -> bool {
        a.reports.counts().iter().all(|(_, state)| state.is_none())
    }

    fn listed_services() -> ReportUpdate {
        ReportUpdate::Services(Box::new(KindUpdate::Listed(vec![])))
    }

    #[test]
    fn leaving_the_analysis_tab_puts_the_reports_back_to_loading() {
        let mut a = app();
        press(&mut a, KeyCode::Char('5'));
        let id = a
            .report_request
            .as_ref()
            .expect("the lists are asked for")
            .id;
        apply_reports(&mut a, id, listed_services());
        assert_eq!(a.reports.counts()[1].1, Some(KindLoaded::Ready(0)));
        press(&mut a, KeyCode::Char('1'));
        assert!(reports_are_loading(&a) && a.report_request.is_none());
        press(&mut a, KeyCode::Char('5'));
        assert!(a.report_request.is_some());
        apply_reports(&mut a, id, listed_services());
        assert!(reports_are_loading(&a), "a late answer is dropped");
    }

    #[test]
    fn r_asks_for_the_lists_again_only_while_one_of_them_failed() {
        let mut a = connected(app());
        press(&mut a, KeyCode::Char('5'));
        let id = a.report_request.take().unwrap().id;
        apply_reports(&mut a, id, listed_services());
        press(&mut a, KeyCode::Char('r'));
        assert!(a.report_request.is_none());
        let denied = Failure {
            kind: crate::k8s::ApiFailure::Denied,
            text: "forbidden".into(),
        };
        let update = ReportUpdate::Pdbs(Box::new(KindUpdate::Failed(denied)));
        apply_reports(&mut a, id, update);
        press(&mut a, KeyCode::Char('r'));
        assert!(a.report_request.is_some() && reports_are_loading(&a));
    }

    #[test]
    fn r_asks_for_a_new_list_beside_the_watch_of_an_unreadable_report_list() {
        let update = |kind| {
            let text = "x".into();
            ReportUpdate::Services(Box::new(KindUpdate::Failed(Failure { kind, text })))
        };
        let denied = Failure {
            kind: ApiFailure::Denied,
            text: "forbidden".into(),
        };
        let mut a = connected(app());
        press(&mut a, KeyCode::Char('5'));
        let id = a.report_request.take().unwrap().id;
        apply_reports(&mut a, id, listed_services());
        let pdbs = ReportUpdate::Pdbs(Box::new(KindUpdate::Failed(denied)));
        apply_reports(&mut a, id, pdbs);
        apply_reports(&mut a, id, update(ApiFailure::Unreadable));
        press(&mut a, KeyCode::Char('r'));
        assert!(std::mem::take(&mut a.relist));
        assert!(a.report_request.is_none() && a.reports.id == id);
        apply_reports(&mut a, id, listed_services());
        press(&mut a, KeyCode::Char('r'));
        assert!(
            !a.relist && a.report_request.is_some(),
            "only the denied one is left"
        );
        apply_reports(&mut a, id + 1, update(ApiFailure::Unreadable));
        press(&mut a, KeyCode::Char('1'));
        press(&mut a, KeyCode::Char('r'));
        assert!(!a.relist, "the tab was left");
    }

    #[test]
    fn the_report_lists_follow_the_fallback_namespace_and_not_the_pick() {
        let mut a = app();
        a.scope = Some("picked".into());
        press(&mut a, KeyCode::Char('5'));
        assert_eq!(a.report_request.as_ref().unwrap().namespace, None);
        a.fallback = Some(Fallback {
            namespace: "shop".into(),
            reason: "denied".into(),
        });
        resume_view(&mut a);
        let request = a.report_request.as_ref().unwrap();
        assert_eq!(request.namespace.as_deref(), Some("shop"));
    }

    // Two nodes, `n1` with two pods without a controller, on the Analysis tab.
    fn on_drain() -> App {
        let mut a = connected(app());
        press(&mut a, KeyCode::Char('5'));
        let ready = serde_json::json!({"conditions": [{"type": "Ready", "status": "True"}]});
        let nodes = serde_json::json!([{"metadata": {"name": "n0"}, "status": ready},
            {"metadata": {"name": "n1"}, "status": ready}]);
        apply_nodes(
            &mut a,
            KindUpdate::Listed(serde_json::from_value(nodes).unwrap()),
        );
        apply_pods(&mut a, KindUpdate::Listed(vec![on_n1("p1"), on_n1("p2")]));
        let id = a.reports.id;
        apply_reports(
            &mut a,
            id,
            ReportUpdate::Pdbs(Box::new(KindUpdate::Listed(vec![]))),
        );
        refresh_reports(&mut a);
        a
    }

    fn on_n1(name: &str) -> Pod {
        serde_json::from_value(serde_json::json!({
            "metadata": {"name": name, "namespace": "lab", "uid": name},
            "spec": {"nodeName": "n1", "containers": []}}))
        .unwrap()
    }

    #[test]
    fn enter_opens_the_pods_of_a_node_and_esc_goes_back_to_it() {
        let mut a = on_drain();
        assert_eq!(a.drain.nodes[0].name, "n1", "the blocked node is first");
        press(&mut a, KeyCode::Char('G'));
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.drain.open.as_deref(), Some("n0"));
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.drain.open.as_deref(), a.selected), (None, 1));
        press(&mut a, KeyCode::Char('g'));
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Down);
        assert_eq!((table_len(&a), a.selected), (2, 1));
        press(&mut a, KeyCode::Char('k'));
        assert_eq!(a.selected, 0);
    }

    #[test]
    fn in_the_pods_of_a_node_only_moving_help_esc_and_q_work() {
        let mut a = on_drain();
        let denied = Failure {
            kind: ApiFailure::Denied,
            text: "forbidden".into(),
        };
        let id = a.reports.id;
        apply_reports(
            &mut a,
            id,
            ReportUpdate::Csrs(Box::new(KindUpdate::Failed(denied))),
        );
        a.report_request = None;
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('j'));
        for code in [
            KeyCode::Char('1'),
            KeyCode::Char('x'),
            KeyCode::Char('r'),
            KeyCode::Tab,
            KeyCode::BackTab,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Enter,
            KeyCode::Char('d'),
            KeyCode::Char('/'),
        ] {
            press(&mut a, code);
            let still = (a.tab, a.drain.open.as_deref(), a.selected, a.detail);
            assert_eq!(still, (Tab::Analysis, Some("n1"), 1, false), "{code:?}");
        }
        assert!(!a.contexts_loading && a.report_request.is_none() && !a.typing);
        press(&mut a, KeyCode::Char('?'));
        press(&mut a, KeyCode::Esc);
        assert!(
            !a.help && a.drain.open.is_some(),
            "Esc closes the help first"
        );
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Char('1'));
        assert_eq!(a.tab, Tab::Overview);
    }

    #[test]
    fn the_drain_selection_follows_its_row_and_a_lost_node_closes_its_pods() {
        let mut a = on_drain();
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('j'));
        apply_pods(&mut a, KindUpdate::Applied(on_n1("a")));
        refresh_reports(&mut a);
        assert_eq!((table_len(&a), a.selected), (3, 2));
        let n1 = a.node_objs[1].clone();
        apply_nodes(&mut a, KindUpdate::Deleted(n1));
        refresh_reports(&mut a);
        assert_eq!((a.drain.open.as_deref(), a.selected), (None, 0));
        assert_eq!(table_len(&a), 1);
    }

    #[test]
    fn the_same_pod_stays_selected_when_the_budgets_fail_and_recover() {
        let mut a = on_drain();
        let owned = |name: &str, kind: &str| {
            let owner = serde_json::json!([{"apiVersion": "apps/v1", "kind": kind, "name": "o",
                "uid": "o", "controller": true}]);
            let mut pod = on_n1(name);
            pod.metadata.owner_references = serde_json::from_value(owner).unwrap();
            pod
        };
        let pods = vec![owned("a", "DaemonSet"), owned("z", "ReplicaSet")];
        apply_pods(&mut a, KindUpdate::Listed(pods));
        refresh_reports(&mut a);
        press(&mut a, KeyCode::Char('G'));
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.drain.open.as_deref(), Some("n1"));
        let selected = |a: &App| open_rows(a).unwrap().1[a.selected].name.clone();
        assert_eq!(selected(&a), "z");
        let failed = KindUpdate::Failed(Failure {
            kind: ApiFailure::Unreachable,
            text: "refused".into(),
        });
        for update in [failed, KindUpdate::Listed(vec![])] {
            let id = a.reports.id;
            apply_reports(&mut a, id, ReportUpdate::Pdbs(Box::new(update)));
            refresh_reports(&mut a);
            assert_eq!(selected(&a), "z");
        }
    }

    #[test]
    fn leaving_the_tab_or_reloading_drops_the_drain_report() {
        let mut a = on_drain();
        press(&mut a, KeyCode::Char('3'));
        assert!(a.drain.nodes.is_empty() && a.drain.open.is_none());
        apply_pods(&mut a, KindUpdate::Applied(on_n1("a")));
        refresh_reports(&mut a);
        assert!(a.drain.nodes.is_empty(), "worked out only on its tab");
        let mut a = on_drain();
        press(&mut a, KeyCode::Enter);
        resume_view(&mut a);
        refresh_reports(&mut a);
        assert!(a.drain.nodes.is_empty() && a.drain.open.is_none());
        press(&mut a, KeyCode::Enter);
        assert!(
            a.drain.open.is_none() && !a.detail,
            "no row to open while loading"
        );
    }

    #[test]
    fn left_and_right_change_the_report_and_stop_at_the_ends() {
        let mut a = on_drain();
        press(&mut a, KeyCode::Left);
        press(&mut a, KeyCode::Char('j'));
        assert_eq!((a.report, a.selected), (Report::Drain, 1));
        press(&mut a, KeyCode::Right);
        assert_eq!(
            (a.report, a.selected, table_len(&a)),
            (Report::Capacity, 0, 2)
        );
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Enter);
        assert_eq!((a.report, a.selected), (Report::Capacity, 1));
        assert!(a.drain.open.is_none() && !a.detail);
        press(&mut a, KeyCode::Right);
        assert_eq!((a.report, a.selected), (Report::Waste, 0));
        press(&mut a, KeyCode::Right);
        assert_eq!((a.report, a.selected), (Report::Versions, 0));
        for _ in 0..2 {
            press(&mut a, KeyCode::Right);
            assert_eq!((a.report, a.selected), (Report::Certificates, 0));
        }
        for _ in 0..4 {
            press(&mut a, KeyCode::Left);
        }
        assert_eq!((a.report, a.selected), (Report::Drain, 0));
    }

    fn claims(a: &mut App, names: &[&str]) {
        let claim = |name: &&str| {
            let value = serde_json::json!({"metadata": {"name": name, "namespace": "lab"},
                "status": {"phase": "Pending"}});
            serde_json::from_value(value).unwrap()
        };
        let update = KindUpdate::Listed(names.iter().map(claim).collect());
        let id = a.reports.id;
        apply_reports(a, id, ReportUpdate::Pvcs(Box::new(update)));
        refresh_reports(a);
    }

    #[test]
    fn waste_waits_for_its_lists_moves_follows_its_row_and_goes_with_the_tab() {
        let mut a = on_drain();
        press(&mut a, KeyCode::Right);
        press(&mut a, KeyCode::Right);
        claims(&mut a, &["b", "c"]);
        assert_eq!(table_len(&a), 0, "the Services are not read yet");
        let id = a.reports.id;
        apply_reports(&mut a, id, listed_services());
        refresh_reports(&mut a);
        assert_eq!(table_len(&a), 0, "the Ingresses are not read yet");
        ingress(&mut a, &[]);
        assert_eq!(table_len(&a), 2);
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Enter);
        assert!(a.selected == 1 && !a.detail && a.drain.open.is_none());
        claims(&mut a, &["a", "b", "c"]);
        assert_eq!((a.selected, a.waste[2].name.as_str()), (2, "c"));
        press(&mut a, KeyCode::Char('1'));
        assert!(a.waste.is_empty() && a.report == Report::Drain);
    }

    fn ingress(a: &mut App, paths: &[&str]) {
        let path = |path: &&str| {
            serde_json::json!({"path": path, "pathType": "Prefix",
                "backend": {"service": {"name": "gone"}}})
        };
        let paths: Vec<_> = paths.iter().map(path).collect();
        let value = serde_json::json!({"metadata": {"name": "i", "namespace": "lab"},
            "spec": {"rules": [{"http": {"paths": paths}}]}});
        let update = KindUpdate::Listed(vec![serde_json::from_value(value).unwrap()]);
        let id = a.reports.id;
        apply_reports(a, id, ReportUpdate::Ingresses(Box::new(update)));
        refresh_reports(a);
    }

    #[test]
    fn the_waste_selection_follows_its_path_among_the_rows_of_one_ingress() {
        let mut a = on_drain();
        press(&mut a, KeyCode::Right);
        press(&mut a, KeyCode::Right);
        claims(&mut a, &[]);
        let id = a.reports.id;
        apply_reports(&mut a, id, listed_services());
        ingress(&mut a, &["/a", "/b"]);
        press(&mut a, KeyCode::Char('j'));
        ingress(&mut a, &["/new", "/a", "/b"]);
        assert!(a.selected == 2 && a.waste[2].why.contains("; /b sends"));
    }

    #[test]
    fn the_report_outlives_r_but_not_the_tab() {
        let mut a = on_drain();
        press(&mut a, KeyCode::Right);
        let id = a.reports.id;
        let denied = Failure {
            kind: ApiFailure::Denied,
            text: "forbidden".into(),
        };
        let update = ReportUpdate::Csrs(Box::new(KindUpdate::Failed(denied)));
        apply_reports(&mut a, id, update);
        press(&mut a, KeyCode::Char('r'));
        refresh_reports(&mut a);
        assert!(a.reports.id > id);
        assert_eq!((a.report, a.capacity.len()), (Report::Capacity, 2));
        press(&mut a, KeyCode::Char('1'));
        assert_eq!((a.report, a.capacity.len()), (Report::Drain, 0));
        press(&mut a, KeyCode::Char('5'));
        assert_eq!(a.report, Report::Drain);
    }

    #[test]
    fn the_capacity_selection_follows_its_node() {
        let mut a = on_drain();
        press(&mut a, KeyCode::Right);
        press(&mut a, KeyCode::Char('G'));
        let n0 = a.node_objs[0].clone();
        apply_nodes(&mut a, KindUpdate::Deleted(n0));
        refresh_reports(&mut a);
        assert_eq!((a.selected, a.capacity[0].node.as_str()), (0, "n1"));
    }

    fn loaded_with(fallback: Option<Fallback>) -> Loaded {
        let overview = Overview {
            context: String::new(),
            server: String::new(),
            k8s_version: String::new(),
            counts: Default::default(),
            namespaces: Ok(vec![]),
            created: None,
            certs: vec![],
        };
        Loaded {
            overview,
            nodes: vec![],
            pods: vec![pod("shop", "w")],
            fallback,
            nodes_denied: None,
        }
    }

    #[test]
    fn versions_wait_for_the_api_server_follow_their_node_and_go_with_the_tab() {
        let mut a = on_drain();
        for _ in 0..3 {
            press(&mut a, KeyCode::Right);
        }
        a.overview = None;
        a.drain.stale = true;
        refresh_reports(&mut a);
        assert_eq!(table_len(&a), 0, "the API server's version is not read yet");
        let mut loaded = loaded_with(None);
        loaded.overview.k8s_version = "v1.37.0".into();
        apply_loaded(&mut a, loaded);
        refresh_reports(&mut a);
        assert_eq!(table_len(&a), 2);
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Enter);
        assert!(a.selected == 1 && !a.detail && a.drain.open.is_none());
        let n0 = a.node_objs[0].clone();
        apply_nodes(&mut a, KindUpdate::Deleted(n0));
        refresh_reports(&mut a);
        assert_eq!((a.selected, a.versions[0].node.as_str()), (0, "n1"));
        press(&mut a, KeyCode::Char('1'));
        assert!(a.versions.is_empty() && a.report == Report::Drain);
    }

    #[test]
    fn certificates_follow_their_row_and_go_with_the_tab() {
        let mut a = on_drain();
        for _ in 0..4 {
            press(&mut a, KeyCode::Right);
        }
        apply_loaded(&mut a, loaded_with(None));
        let list = |a: &mut App, names: &[&str]| {
            let csr = |name: &&str| {
                let value = serde_json::json!({"metadata": {"name": name},
                    "spec": {"request": "", "signerName": "s"}});
                serde_json::from_value(value).unwrap()
            };
            let update = KindUpdate::Listed(names.iter().map(csr).collect());
            let id = a.reports.id;
            apply_reports(a, id, ReportUpdate::Csrs(Box::new(update)));
            refresh_reports(a);
        };
        list(&mut a, &["b", "c"]);
        assert_eq!(table_len(&a), 0, "cert-manager is not read yet");
        let id = a.reports.id;
        let none = ReportUpdate::Certificates(Box::new(KindUpdate::Listed(vec![])));
        apply_reports(&mut a, id, none);
        refresh_reports(&mut a);
        assert_eq!(table_len(&a), 2);
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Enter);
        assert!(a.selected == 1 && !a.detail && a.drain.open.is_none());
        list(&mut a, &["a", "b", "c"]);
        assert_eq!(
            (a.selected, a.certificates[2].title().as_str()),
            (2, "CSR · c")
        );
        press(&mut a, KeyCode::Char('1'));
        assert!(a.certificates.is_empty() && a.report == Report::Drain);
    }

    fn node_on(name: &str, kubelet: &str) -> Node {
        let mut node = Node::default();
        node.metadata.name = Some(name.into());
        node.status.get_or_insert_default().node_info =
            Some(k8s_openapi::api::core::v1::NodeSystemInfo {
                kubelet_version: kubelet.into(),
                ..Default::default()
            });
        node
    }

    #[test]
    fn a_newer_kubelet_asks_for_the_api_servers_version_once() {
        let mut a = connected(app());
        apply_version(&mut a, "v1.37.0".into());
        let mut asks = |update| {
            apply_nodes(&mut a, update);
            std::mem::take(&mut a.version_request)
        };
        let nodes = ["v1.37.4", "v1.36.0", "odd"].map(|v| node_on(v, v));
        assert!(!asks(KindUpdate::Listed(nodes.into())), "none is newer");
        let newer = |name| KindUpdate::Applied(node_on(name, "v1.38.0"));
        assert!(asks(newer("n1")));
        assert!(!asks(newer("n1")) && !asks(newer("n2")), "asked already");
        assert!(asks(KindUpdate::Listed(vec![node_on("n3", "v1.39.0")])));
        assert!(!asks(KindUpdate::Deleted(node_on("n4", "v1.40.0"))));
    }

    #[test]
    fn a_newer_kubelet_gets_three_reads_and_none_once_the_answer_explains_it() {
        let newer = || {
            let mut a = connected(app());
            apply_version(&mut a, "v1.37.0".into());
            apply_nodes(&mut a, KindUpdate::Listed(vec![node_on("n1", "v1.38.0")]));
            assert!(std::mem::take(&mut a.version_request), "read 1");
            a
        };
        let mut a = newer();
        for read in 2..=3 {
            assert!(wants_version_retry(&mut a));
            assert!(!wants_version_retry(&mut a), "one timer at a time");
            retry_version(&mut a);
            assert!(std::mem::take(&mut a.version_request), "read {read}");
        }
        assert!(!wants_version_retry(&mut a), "no fourth read");
        apply_version(&mut a, "v1.38.0".into());
        apply_version(&mut a, "v1.37.0".into());
        assert!(
            wants_version_retry(&mut a),
            "explained once, so it starts over"
        );

        let mut a = newer();
        apply_version(&mut a, "v1.38.0".into());
        assert!(!wants_version_retry(&mut a), "the first answer was enough");

        let mut a = newer();
        assert!(wants_version_retry(&mut a));
        apply_version(&mut a, "v1.38.0".into());
        retry_version(&mut a);
        assert!(!a.version_request, "another read answered meanwhile");
        assert!(!a.version_retry_pending);
    }

    #[test]
    fn opening_the_analysis_tab_asks_for_the_api_servers_version_each_time() {
        let mut a = connected(app());
        for _ in 0..2 {
            press(&mut a, KeyCode::Char('5'));
            assert!(std::mem::take(&mut a.version_request));
            press(&mut a, KeyCode::Char('1'));
            assert!(!a.version_request);
        }
        apply_version(&mut a, "v1.37.0".into());
        apply_nodes(&mut a, KindUpdate::Applied(node_on("n1", "v1.38.0")));
        press(&mut a, KeyCode::Char('5'));
        press(&mut a, KeyCode::Char('1'));
        assert!(a.version_request, "the header and Overview show it too");
    }

    fn every_store_filled() -> App {
        let mut a = app();
        a.reports.id = 8;
        apply_reports(&mut a, 8, listed_services());
        a.drain.nodes = crate::drain::drain_nodes(
            &[Node::default()],
            &[],
            &[],
            crate::drain::Unchecked::Nothing,
        );
        a.drain.open = Some("n1".into());
        a.report = Report::Capacity;
        a.capacity = crate::capacity::capacity_report(&[Node::default()], &[]);
        a.waste = crate::waste::waste_report(&[], &[], &[Default::default()], &[], false);
        a.versions = crate::versions::version_rows("", &[Node::default()]);
        a.certificates = crate::cert_report::cert_rows(&[Default::default()], &[], &[], a.now);
        a.version_request = true;
        a.version_reads = [("v1.38.0".to_owned(), 1)].into();
        a.version_retry_pending = true;
        a.report_request = Some(ReportRequest {
            id: 8,
            namespace: None,
        });
        a.tab = Tab::Resources;
        a.server = "https://old".into();
        a.nodes = vec![NodeRow::default()];
        a.pods = vec![PodRow::default()];
        a.pod_objs = vec![Pod::default()];
        a.node_objs = vec![Node::default()];
        a.event_objs = vec![Event::default()];
        a.create_objs = vec![Event::default()];
        a.creates_error = Some(Failure::from_error(&anyhow::anyhow!("x")));
        a.job_objs = vec![Job::default()];
        a.jobs_error = Some(Failure::from_error(&anyhow::anyhow!("x")));
        a.hpa_objs = vec![HorizontalPodAutoscaler::default()];
        a.hpas_error = Some(Failure::from_error(&anyhow::anyhow!("x")));
        a.pods_listed = true;
        a.nodes_listed = true;
        a.hpas_listed = true;
        a.scope = Some("lab".into());
        a.filter = "web".into();
        a.node_filter = "worker".into();
        a.pod_sort = PodSort::Age;
        a.pods_of = Some(PodsOf {
            what: "Deployment lab/web".into(),
            namespace: Some("lab".into()),
            pick: PodPick::Labels(Default::default()),
            filter: "x".into(),
            back: (Tab::Resources, "lab/web".into()),
        });
        a.typing = true;
        a.log = Some(failed_log());
        a.picker = Some(Picker { at: 0, name: None });
        a.selected = 3;
        a.detail = true;
        a.nodes_error = Some(Failure::from_error(&anyhow::anyhow!("x")));
        a.resources.rows = vec![TableRow {
            namespace: None,
            name: "web".into(),
            created: None,
            cells: Vec::new(),
            ages: Vec::new(),
            ..TableRow::default()
        }];
        a.resources.listed = true;
        a.resources.row_filter = "w".into();
        a.resources.id = 7;
        a.resources.last_kinds = vec![KindId::Service];
        (a.log_ids, a.describe_ids, a.yaml_ids) = (4, 5, 6);
        a.owner_ids = 7;
        a.owner = Some(owner_read(7));
        a.timer_pending = true;
        a.kind_request = Some(KindRequest {
            id: 7,
            kind: KindId::Service,
            namespace: None,
        });
        (a.width, a.height) = (90, 30);
        a.quit = true;
        a.contexts_loading = true;
        a
    }

    #[test]
    fn number_keys_and_tab_switch_tabs() {
        let mut a = app();
        press(&mut a, KeyCode::Char('3'));
        assert_eq!(a.tab, Tab::Pods);
        press(&mut a, KeyCode::Tab);
        assert_eq!(a.tab, Tab::Problems);
        press(&mut a, KeyCode::Tab);
        assert_eq!(a.tab, Tab::Analysis);
        press(&mut a, KeyCode::Tab);
        assert_eq!(a.tab, Tab::Resources);
        press(&mut a, KeyCode::Tab);
        assert_eq!(a.tab, Tab::Overview);
        press(&mut a, KeyCode::Tab);
        assert_eq!(a.tab, Tab::Nodes);
        press(&mut a, KeyCode::Char('1'));
        assert_eq!(a.tab, Tab::Overview);
        press(&mut a, KeyCode::Char('0'));
        assert_eq!(a.tab, Tab::Overview);
        press(&mut a, KeyCode::Char('5'));
        assert_eq!(a.tab, Tab::Analysis);
        press(&mut a, KeyCode::Char('4'));
        assert_eq!(a.tab, Tab::Problems);
        press(&mut a, KeyCode::Char('6'));
        assert_eq!(a.tab, Tab::Resources);
        assert!(a.kind_request.is_some());
        press(&mut a, KeyCode::Tab);
        assert_eq!(a.tab, Tab::Overview);
    }

    #[test]
    fn shift_tab_goes_to_the_previous_tab_and_wraps() {
        let mut a = nodes(3);
        a.selected = 2;
        shift(&mut a, KeyCode::BackTab);
        assert_eq!((a.tab, a.selected), (Tab::Overview, 0));
        shift(&mut a, KeyCode::BackTab);
        assert_eq!(a.tab, Tab::Resources);
        assert!(a.kind_request.is_some());
        for want in [Tab::Analysis, Tab::Problems, Tab::Pods, Tab::Nodes] {
            shift(&mut a, KeyCode::BackTab);
            assert_eq!(a.tab, want);
        }
    }

    #[test]
    fn shift_tab_does_nothing_with_a_popup_picker_view_or_prompt_open() {
        let keys = ['?', 'l', 'd', 'y', 'n', '/'].map(KeyCode::Char);
        for open in keys.into_iter().chain([KeyCode::Enter]) {
            let mut a = connected(pods());
            a.pods = vec![pod("lab", "web-7d4")];
            a.pod_objs = vec![pod_json("web-7d4", None)];
            press(&mut a, open);
            let is_open = |a: &App| {
                a.help
                    || a.detail
                    || a.log.is_some()
                    || a.describe.is_some()
                    || a.yaml.is_some()
                    || a.picker.is_some()
                    || a.typing
            };
            assert!(is_open(&a), "{open:?} opened nothing");
            shift(&mut a, KeyCode::BackTab);
            assert!(is_open(&a), "{open:?} was closed");
            assert_eq!(a.tab, Tab::Pods, "{open:?}");
        }
        let mut a = with_contexts(&["a", "b"], "a");
        shift(&mut a, KeyCode::BackTab);
        assert!(a.contexts.is_some());
        assert_eq!(a.tab, Tab::Overview);
    }

    #[test]
    fn question_mark_toggles_help_and_blocks_tab_keys() {
        let mut a = app();
        press(&mut a, KeyCode::Char('?'));
        assert!(a.help);
        press(&mut a, KeyCode::Char('2'));
        assert_eq!(a.tab, Tab::Overview);
        press(&mut a, KeyCode::Char('?'));
        assert!(!a.help);
        press(&mut a, KeyCode::Char('?'));
        press(&mut a, KeyCode::Esc);
        assert!(!a.help);
    }

    fn nodes(n: usize) -> App {
        let mut a = app();
        a.tab = Tab::Nodes;
        a.nodes = (0..n).map(|_| NodeRow::default()).collect();
        a
    }

    #[test]
    fn selection_moves_and_clamps_to_the_rows() {
        let mut a = nodes(3);
        press(&mut a, KeyCode::Char('k'));
        assert_eq!(a.selected, 0);
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Down);
        assert_eq!(a.selected, 2);
        press(&mut a, KeyCode::Up);
        assert_eq!(a.selected, 1);
        press(&mut a, KeyCode::Char('g'));
        assert_eq!(a.selected, 0);
        press(&mut a, KeyCode::Char('G'));
        assert_eq!(a.selected, 2);
        let mut empty = nodes(0);
        press(&mut empty, KeyCode::Char('G'));
        press(&mut empty, KeyCode::Char('j'));
        assert_eq!(empty.selected, 0);
    }

    #[test]
    fn enter_opens_detail_which_blocks_tabs_until_esc() {
        let mut empty = nodes(0);
        press(&mut empty, KeyCode::Enter);
        assert!(!empty.detail);
        let mut a = nodes(2);
        press(&mut a, KeyCode::Enter);
        assert!(a.detail);
        press(&mut a, KeyCode::Char('1'));
        press(&mut a, KeyCode::Char('j'));
        assert_eq!((a.tab, a.selected), (Tab::Nodes, 0));
        press(&mut a, KeyCode::Esc);
        assert!(!a.detail);
        press(&mut a, KeyCode::Char('1'));
        assert_eq!(a.tab, Tab::Overview);
        press(&mut a, KeyCode::Enter);
        assert!(!a.detail);
    }

    fn with_popup(tab: Tab, kind: crate::rules::Kind) -> App {
        let mut a = connected(app());
        apply_pods(
            &mut a,
            KindUpdate::Listed(vec![pod_json("a", None), pod_json("b", None)]),
        );
        let node = serde_json::json!({"metadata": {"name": "b", "uid": "uid-n"}});
        apply_nodes(
            &mut a,
            KindUpdate::Listed(vec![serde_json::from_value(node).unwrap()]),
        );
        let namespace = (kind != crate::rules::Kind::Node).then(|| "lab".to_owned());
        a.problems.findings = vec![crate::rules::Finding {
            kind,
            namespace,
            ..finding("b")
        }];
        a.tab = tab;
        a.selected = usize::from(tab == Tab::Pods);
        press(&mut a, KeyCode::Enter);
        assert!(a.detail);
        a
    }

    fn opened(a: &App) -> Option<String> {
        let log = a
            .log
            .as_ref()
            .map(|v| format!("log {}/{}", v.namespace, v.pod));
        let describe = a.describe.as_ref();
        let yaml = a.yaml.as_ref();
        log.or(describe.map(|v| format!("describe {}", v.subject.title())))
            .or(yaml.map(|v| format!("yaml {}", v.subject.title())))
    }

    #[test]
    fn the_read_keys_work_in_a_popup_and_esc_comes_back_to_it() {
        use crate::rules::Kind;
        let (pod, node) = ("Pod · lab/b", "Node · b");
        for (tab, kind, title) in [
            (Tab::Pods, Kind::Pod, pod),
            (Tab::Problems, Kind::Pod, pod),
            (Tab::Problems, Kind::Node, node),
            (Tab::Nodes, Kind::Node, node),
        ] {
            let log = (title == pod).then(|| "log lab/b".to_owned());
            for (key, want) in [
                ('l', log),
                ('d', Some(format!("describe {title}"))),
                ('y', Some(format!("yaml {title}"))),
            ] {
                let mut a = with_popup(tab, kind);
                let at = a.selected;
                press(&mut a, KeyCode::Char(key));
                assert_eq!(opened(&a), want, "{tab:?} {key}");
                if want.is_none() {
                    continue;
                }
                press(&mut a, KeyCode::Char('j'));
                press(&mut a, KeyCode::Char('?'));
                press(&mut a, KeyCode::Esc);
                assert_eq!(opened(&a), want, "Esc closes the help first");
                press(&mut a, KeyCode::Esc);
                assert_eq!((opened(&a), a.detail, a.selected), (None, true, at));
                press(&mut a, KeyCode::Esc);
                assert_eq!((a.detail, a.selected), (false, at));
            }
        }
    }

    fn owner_read(id: u64) -> OwnerRead {
        OwnerRead {
            id,
            replica_set: crate::owner::ReplicaSetRef {
                namespace: "lab".into(),
                name: "web-1".into(),
                uid: "u-rs".into(),
            },
            owner: None,
            wants_standing: false,
            standing: None,
        }
    }

    fn owned_pod(name: &str, api: &str, kind: &str, owner: &str) -> Pod {
        let mut pod = pod_json(name, None);
        let refs = serde_json::json!([{"apiVersion": api, "kind": kind, "name": owner,
            "uid": format!("uid-{owner}"), "controller": true}]);
        pod.metadata.owner_references = serde_json::from_value(refs).unwrap();
        pod
    }

    fn asked(a: &mut App) -> Option<(u64, String)> {
        refresh_owner(a);
        let request = a.owner_request.take()?;
        Some((request.id, request.replica_set.name))
    }

    fn deployment(name: &str) -> crate::owner::Owner {
        crate::owner::Owner::Workload(crate::ops::Target {
            kind: crate::ops::Workload::Deployment,
            namespace: "lab".into(),
            name: name.into(),
            uid: "u-d".into(),
        })
    }

    #[test]
    fn an_open_popup_asks_once_for_the_owner_behind_its_replicaset() {
        for tab in [Tab::Pods, Tab::Problems] {
            let mut a = with_popup(tab, crate::rules::Kind::Pod);
            let of = |rs: &str| KindUpdate::Applied(owned_pod("b", "apps/v1", "ReplicaSet", rs));
            assert_eq!(asked(&mut a), None, "a pod without an owner");
            assert_eq!(owner_text(&a, "lab", "b"), "none · nothing replaces it");
            apply_pods(&mut a, of("web-1"));
            assert_eq!(asked(&mut a), Some((1, "web-1".into())));
            assert_eq!(asked(&mut a), None, "one read for one ReplicaSet");
            assert_eq!(owner_text(&a, "lab", "b"), "◌ reading…");
            apply_owner(&mut a, 1, Ok(deployment("web")));
            assert_eq!(owner_text(&a, "lab", "b"), "Deployment lab/web");
            press(&mut a, KeyCode::Char('d'));
            assert_eq!(asked(&mut a), None, "a view over the popup keeps it");
            press(&mut a, KeyCode::Esc);
            assert_eq!(owner_text(&a, "lab", "b"), "Deployment lab/web");

            apply_pods(&mut a, of("web-2"));
            assert_eq!(asked(&mut a), Some((2, "web-2".into())), "another owner");
            apply_owner(&mut a, 1, Ok(deployment("old")));
            assert_eq!(owner_text(&a, "lab", "b"), "◌ reading…", "a late answer");
            press(&mut a, KeyCode::Esc);
            assert_eq!(asked(&mut a), None);
            assert!(!a.detail && a.owner.is_none());
            apply_owner(&mut a, 2, Ok(deployment("old")));
            assert!(a.owner.is_none());
        }
    }

    #[test]
    fn a_failed_owner_read_is_tried_again_only_when_the_popup_is_opened_again() {
        let mut a = with_popup(Tab::Pods, crate::rules::Kind::Pod);
        let pod = owned_pod("b", "apps/v1", "ReplicaSet", "web-1");
        apply_pods(&mut a, KindUpdate::Applied(pod));
        assert_eq!(asked(&mut a), Some((1, "web-1".into())));
        apply_owner(&mut a, 1, Err("you may not get replicasets (403)".into()));
        assert_eq!(asked(&mut a), None);
        assert_eq!(
            owner_text(&a, "lab", "b"),
            "not known: you may not get replicasets (403)"
        );
        press(&mut a, KeyCode::Esc);
        assert_eq!(asked(&mut a), None);
        press(&mut a, KeyCode::Enter);
        assert_eq!(asked(&mut a), Some((2, "web-1".into())));
    }

    #[test]
    fn an_owner_that_cannot_be_changed_is_named_without_a_namespace() {
        let mut a = with_popup(Tab::Pods, crate::rules::Kind::Pod);
        for (api, kind, name, text) in [
            ("batch/v1", "Job", "nightly", "Job nightly"),
            ("example.com/v1", "Fo\x1b[2Jo", "x\ny", "Fo[2Jo xy"),
            ("apps/v1", "StatefulSet", "db", "StatefulSet lab/db"),
            ("apps/v1", "DaemonSet", "agent", "DaemonSet lab/agent"),
        ] {
            apply_pods(&mut a, KindUpdate::Applied(owned_pod("b", api, kind, name)));
            assert_eq!(asked(&mut a), None);
            assert_eq!(owner_text(&a, "lab", "b"), text);
        }
    }

    #[test]
    fn the_owner_of_a_pod_the_watch_did_not_give_is_not_known() {
        let mut a = with_popup(Tab::Pods, crate::rules::Kind::Pod);
        a.pod_objs.clear();
        assert_eq!(asked(&mut a), None);
        assert_eq!(owner_text(&a, "lab", "b"), "◌ reading…");
        a.pods_error = Some(Failure::from_error(&anyhow::anyhow!("refused")));
        assert_eq!(owner_text(&a, "lab", "b"), "not known: refused");
    }

    #[test]
    fn keys_a_popup_does_not_list_do_nothing() {
        use crate::rules::Kind;
        let others = "rx/njkgGfpcv1e".chars().map(KeyCode::Char);
        let others = others.chain([KeyCode::Enter, KeyCode::Tab, KeyCode::Down, KeyCode::Delete]);
        let jobs = ['l', 'd', 'y'].map(|c| (Tab::Problems, Kind::Job, KeyCode::Char(c)));
        for (tab, kind, key) in others
            .flat_map(|key| {
                [
                    (Tab::Pods, Kind::Pod, key),
                    (Tab::Problems, Kind::Pod, key),
                    (Tab::Nodes, Kind::Node, key),
                ]
            })
            .chain(jobs)
        {
            let mut a = with_popup(tab, kind);
            let before = (a.tab, a.selected);
            press(&mut a, key);
            assert_eq!((a.tab, a.selected), before, "{key:?}");
            assert!(a.detail && opened(&a).is_none(), "{tab:?} {key:?}");
            assert!(!a.typing && !a.contexts_loading && !a.relist && a.picker.is_none());
        }
    }

    #[test]
    fn a_pod_deleted_under_its_view_leaves_no_popup_of_another_pod() {
        let mut a = with_popup(Tab::Pods, crate::rules::Kind::Pod);
        press(&mut a, KeyCode::Char('d'));
        apply_pods(&mut a, KindUpdate::Deleted(pod_json("b", None)));
        assert_eq!(opened(&a).as_deref(), Some("describe Pod · lab/b"));
        press(&mut a, KeyCode::Esc);
        assert!(!a.detail && opened(&a).is_none());
    }

    fn set_findings(a: &mut App, names: &[&str]) {
        keeping_selection(a, |a| {
            a.problems.findings = names.iter().map(|n| finding(n)).collect();
        });
    }

    #[test]
    fn a_finding_that_leaves_and_returns_under_a_view_gets_its_popup_back() {
        for key in ['l', 'd', 'y'] {
            let mut a = with_popup(Tab::Problems, crate::rules::Kind::Pod);
            set_findings(&mut a, &["a", "b", "c"]);
            assert_eq!((a.selected, a.detail), (1, true));
            press(&mut a, KeyCode::Char(key));
            set_findings(&mut a, &["a", "c"]);
            set_findings(&mut a, &["c"]);
            set_findings(&mut a, &["a", "b", "c"]);
            press(&mut a, KeyCode::Esc);
            assert_eq!((a.selected, a.detail), (1, true), "{key}");
        }
    }

    #[test]
    fn a_finding_that_returns_after_the_view_closed_opens_nothing() {
        let mut a = with_popup(Tab::Problems, crate::rules::Kind::Pod);
        press(&mut a, KeyCode::Char('d'));
        set_findings(&mut a, &["a"]);
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.selected, a.detail), (0, false));
        press(&mut a, KeyCode::Char('d'));
        set_findings(&mut a, &["a", "b"]);
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.selected, a.detail), (0, false));
    }

    #[test]
    fn esc_closes_the_help_over_a_popup_first() {
        let mut a = with_popup(Tab::Pods, crate::rules::Kind::Pod);
        press(&mut a, KeyCode::Char('?'));
        press(&mut a, KeyCode::Char('d'));
        assert!(opened(&a).is_none());
        press(&mut a, KeyCode::Esc);
        assert!(!a.help && a.detail);
    }

    #[test]
    fn q_quits_even_with_help_open() {
        let mut a = app();
        press(&mut a, KeyCode::Char('?'));
        press(&mut a, KeyCode::Char('q'));
        assert!(a.quit);
    }

    #[test]
    fn ctrl_c_quits_but_plain_c_does_not() {
        let mut a = app();
        press(&mut a, KeyCode::Char('c'));
        assert!(!a.quit);
        handle_key(
            &mut a,
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        );
        assert!(a.quit);
    }

    #[test]
    fn key_release_is_ignored() {
        let mut a = app();
        let release = KeyEvent::new_with_kind_and_state(
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
            KeyEventState::NONE,
        );
        handle_key(&mut a, release);
        assert!(!a.quit);
    }
    fn refused() -> Failure {
        Failure {
            kind: ApiFailure::Unreachable,
            text: "refused".into(),
        }
    }

    fn failed_log() -> logs::LogView {
        logs::LogView {
            namespace: "lab".into(),
            pod: "web".into(),
            uid: None,
            targets: vec![crate::k8s::LogTarget {
                name: "app".into(),
                init: false,
                started_sidecar: false,
                state: crate::k8s::RunState::Running,
                reason: None,
                restarts: 0,
                last_exit: None,
                run: None,
            }],
            current: 0,
            all: false,
            sources: Vec::new(),
            previous: false,
            state: logs::LogState::Failed(refused()),
            from_end: 0,
            picker: None,
            id: 1,
            live: true,
            follow: true,
            ended: false,
            broke: false,
            refused: None,
            search: search::Search::default(),
            matches: Vec::new(),
            stamps: false,
            window: logs::LogWindow::default(),
        }
    }

    #[test]
    fn r_in_the_log_view_retries_the_read_and_does_not_reload_the_cluster() {
        let mut a = app();
        a.log = Some(failed_log());
        press(&mut a, KeyCode::Char('r'));
        assert!(a.log_request.is_some());
        assert!(!a.retry_now);
    }

    #[test]
    fn r_under_the_help_popup_does_not_reload_a_cluster_that_did_not_load() {
        let mut a = app();
        press(&mut a, KeyCode::Char('?'));
        press(&mut a, KeyCode::Char('r'));
        assert!(a.help && !a.retry_now);
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Char('r'));
        assert!(a.retry_now);
    }

    #[test]
    fn a_token_refused_for_describe_or_yaml_counts() {
        let expired = || Failure {
            kind: ApiFailure::LoginExpired,
            text: String::new(),
        };
        for key in ['d', 'y'] {
            let mut a = connected(pods());
            a.pods = vec![pod("lab", "web-7d4")];
            a.pod_objs = vec![pod_json("web-7d4", None)];
            press(&mut a, KeyCode::Char(key));
            assert!(!is_token_refused(&a));
            if let Some(id) = a.describe.as_ref().map(|v| v.id) {
                let failed = Box::new(KindUpdate::Failed(expired()));
                apply_describe(&mut a, id, DescribeEvent::Events(failed));
            } else {
                a.yaml.as_mut().unwrap().error = Some(expired());
            }
            assert!(is_token_refused(&a), "{key}");
            press(&mut a, KeyCode::Char('r'));
            assert!(a.login_request, "{key}");
        }
    }

    #[test]
    fn a_log_that_was_refused_once_is_read_again_with_r_and_leaves_the_connection_alone() {
        let expired = || Failure {
            kind: ApiFailure::LoginExpired,
            text: "Unauthorized".into(),
        };
        let mut a = connected(app());
        let mut view = failed_log();
        view.state = logs::LogState::Failed(expired());
        view.refused = Some(expired());
        a.log = Some(view);
        assert!(login_notice(&a).is_empty());
        press(&mut a, KeyCode::Char('r'));
        assert!(a.log_request.is_some() && !a.login_request);
    }

    #[test]
    fn r_in_the_container_list_of_a_log_asks_for_no_login() {
        for lost in [true, false] {
            let mut a = connected(app());
            a.login_lost = lost;
            a.jobs_error = Some(Failure {
                kind: ApiFailure::LoginExpired,
                text: String::new(),
            });
            let mut view = failed_log();
            view.picker = Some(0);
            a.log = Some(view);
            press(&mut a, KeyCode::Char('r'));
            assert!(!a.login_request, "lost: {lost}");
        }
    }

    #[test]
    fn describe_does_not_open_for_a_pod_without_a_uid() {
        let mut a = pods();
        a.pods = vec![pod("lab", "web-7d4")];
        let mut p = pod_json("web-7d4", None);
        p.metadata.uid = None;
        a.pod_objs = vec![p];
        press(&mut a, KeyCode::Char('d'));
        assert!(a.describe.is_none() && a.describe_request.is_none());
    }

    #[test]
    fn r_does_not_leave_a_retry_behind_in_describe_yaml_or_the_picker() {
        for open in ['d', 'y', 'n'] {
            let mut a = connected(pods());
            a.pods = vec![pod("lab", "web-7d4")];
            a.pod_objs = vec![pod_json("web-7d4", None)];
            press(&mut a, KeyCode::Char(open));
            assert!(a.describe.is_some() || a.yaml.is_some() || a.picker.is_some());
            a.overview = None;
            press(&mut a, KeyCode::Char('r'));
            assert!(!a.retry_now, "r after {open}");
        }
    }

    #[test]
    fn r_asks_for_a_retry_only_while_a_failure_is_on_screen_and_none_runs() {
        let mut a = app();
        press(&mut a, KeyCode::Char('r'));
        assert!(!wants_retry(&mut a, false));
        apply_load_failure(&mut a, refused());
        assert!(!wants_retry(&mut a, false));
        press(&mut a, KeyCode::Char('r'));
        assert!(wants_retry(&mut a, false));
        assert!(a.loading);
        press(&mut a, KeyCode::Char('r'));
        assert!(!wants_retry(&mut a, false));
        assert!(!wants_retry(&mut a, true));
        apply_load_failure(&mut a, refused());
        assert!(wants_retry(&mut a, true));
    }

    #[test]
    fn one_timer_runs_at_a_time_and_a_denied_start_sets_none() {
        let mut a = app();
        assert!(apply_load_failure(&mut a, refused()));
        assert!(!apply_load_failure(&mut a, refused()));
        assert!(wants_retry(&mut a, true));
        assert!(apply_load_failure(&mut a, refused()));
        let denied = Failure {
            kind: ApiFailure::Denied,
            text: "x".into(),
        };
        let mut b = app();
        assert!(!apply_load_failure(&mut b, denied));
    }

    #[test]
    fn a_fallback_load_scopes_the_pods_and_a_later_failure_is_not_a_load() {
        let mut a = app();
        let fallback = Fallback {
            namespace: "shop".into(),
            reason: "denied".into(),
        };
        let loaded = loaded_with(Some(fallback));
        apply_loaded(&mut a, loaded);
        assert_eq!(
            (a.scope.as_deref(), a.loading, a.failure.is_none()),
            (Some("shop"), false, true)
        );
        press(&mut a, KeyCode::Char('r'));
        assert!(!wants_retry(&mut a, false));
    }

    #[test]
    fn filter_rows_match_the_name_only() {
        let row = |ns: &str, name: &str| TableRow {
            namespace: Some(ns.into()),
            name: name.into(),
            created: None,
            cells: vec![],
            ages: Vec::new(),
            ..TableRow::default()
        };
        let rows = [row("web", "app"), row("lab", "Web-1")];
        let found = filter_rows(&rows, "web");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Web-1");
        assert_eq!(filter_rows(&rows, "").len(), 2);
    }

    fn pod(ns: &str, name: &str) -> PodRow {
        PodRow {
            namespace: ns.into(),
            name: name.into(),
            ..PodRow::default()
        }
    }

    fn pods() -> App {
        let mut a = app();
        a.tab = Tab::Pods;
        a.pods = vec![
            pod("demo", "api"),
            pod("demo", "web-1"),
            pod("lab", "web-7d4"),
        ];
        a
    }

    fn at(a: &App) -> Option<usize> {
        a.picker.as_ref().map(|p| p.at)
    }

    fn names(a: &App) -> Vec<&str> {
        visible_pods(a).iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn the_filter_prompt_takes_every_key_as_text_until_enter_or_esc() {
        let mut a = connected(pods());
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Char('/'));
        assert!(a.typing);
        assert_eq!(a.selected, 1);
        for c in "Wq?3n".chars() {
            press(&mut a, KeyCode::Char(c));
        }
        assert_eq!(
            (a.filter.as_str(), a.quit, a.help, a.tab),
            ("Wq?3n", false, false, Tab::Pods)
        );
        assert_eq!(a.selected, 0);
        for _ in 0..4 {
            press(&mut a, KeyCode::Backspace);
        }
        assert_eq!(names(&a), ["web-1", "web-7d4"]);
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Enter);
        assert!(!a.typing);
        assert_eq!((a.filter.as_str(), a.selected), ("W", 1));
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.filter.as_str(), a.selected), ("", 0));
    }

    #[test]
    fn esc_in_the_prompt_clears_and_ctrl_c_still_quits() {
        let mut a = connected(pods());
        press(&mut a, KeyCode::Char('/'));
        press(&mut a, KeyCode::Char('x'));
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.typing, a.filter.as_str()), (false, ""));
        press(&mut a, KeyCode::Char('/'));
        handle_key(
            &mut a,
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        );
        assert!(a.quit);
    }

    fn named_node(name: &str) -> Node {
        serde_json::from_value(serde_json::json!({"metadata": {"name": name}})).unwrap()
    }

    // Three nodes, with `text` typed into the `/` prompt.
    fn nodes_typed(text: &str) -> App {
        let mut a = connected(app());
        a.tab = Tab::Nodes;
        let all = ["master", "worker-1", "worker-2"].map(named_node);
        apply_nodes(&mut a, KindUpdate::Listed(all.into()));
        press(&mut a, KeyCode::Char('/'));
        for c in text.chars() {
            press(&mut a, KeyCode::Char(c));
        }
        a
    }

    fn node_names(a: &App) -> Vec<String> {
        row_keys(a).into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn the_node_filter_narrows_the_rows_and_both_esc_clear_only_it() {
        let mut a = nodes_typed("WORK");
        a.filter = "web".into();
        assert_eq!(node_names(&a), ["worker-1", "worker-2"]);
        assert_eq!((a.typing, table_len(&a)), (true, 2));
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Down);
        assert_eq!(a.selected, 1);
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.typing, table_len(&a), a.selected), (false, 3, 0));

        let mut a = nodes_typed("er-2");
        a.filter = "web".into();
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('G'));
        assert_eq!((a.typing, table_len(&a), a.selected), (false, 1, 0));
        press(&mut a, KeyCode::Char('3'));
        press(&mut a, KeyCode::Esc);
        assert!(a.filter.is_empty(), "Esc on Pods clears the filter of Pods");
        a.filter = "web".into();
        press(&mut a, KeyCode::Char('2'));
        assert_eq!(node_names(&a), ["worker-2"], "it stays with its tab");
        press(&mut a, KeyCode::Esc);
        assert_eq!((table_len(&a), a.filter.as_str()), (3, "web"));
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Esc);
        assert_eq!(a.selected, 1, "without a filter Esc moves nothing");
    }

    #[test]
    fn the_first_esc_closes_the_node_popup_and_the_second_clears_the_filter() {
        let mut a = nodes_typed("er-2");
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Enter);
        assert!(a.detail);
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.detail, table_len(&a)), (false, 1));
        press(&mut a, KeyCode::Esc);
        assert_eq!(table_len(&a), 3);
    }

    #[test]
    fn a_node_that_comes_or_goes_does_not_move_the_popup_of_a_filtered_one() {
        let mut a = nodes_typed("worker");
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Enter);
        for (update, at) in [
            (KindUpdate::Applied(named_node("worker-0")), 2),
            (KindUpdate::Applied(named_node("a")), 2),
            (KindUpdate::Deleted(named_node("worker-1")), 1),
        ] {
            apply_nodes(&mut a, update);
            assert_eq!((a.selected, a.detail), (at, true));
            assert_eq!(node_names(&a)[at], "worker-2");
        }
        apply_nodes(&mut a, KindUpdate::Deleted(named_node("worker-2")));
        assert_eq!((a.selected, a.detail), (0, false));
        assert_eq!(node_names(&a), ["worker-0"]);
    }

    #[test]
    fn a_paste_goes_into_the_node_filter() {
        let mut a = nodes_typed("er");
        handle_paste(&mut a, "-2\n");
        assert_eq!(node_names(&a), ["worker-2"]);
        assert!(a.typing && a.filter.is_empty());
    }

    fn labelled(kind: &str, name: &str, labels: serde_json::Value) -> serde_json::Value {
        serde_json::json!({"kind": kind, "metadata": {"name": name, "namespace": "demo", "labels": labels}})
    }

    // `api` without labels, `web-1` and `web-2` with app=web, as pods or as nodes.
    fn labelled_typed(tab: Tab, text: &str) -> App {
        let mut a = connected(app());
        a.tab = tab;
        let web = || serde_json::json!({"app": "web"});
        let all = [
            ("api", serde_json::json!({})),
            ("web-1", web()),
            ("web-2", web()),
        ];
        for (name, labels) in all {
            let node = serde_json::from_value(labelled("Node", name, labels.clone())).unwrap();
            apply_nodes(&mut a, KindUpdate::Applied(node));
            let pod: Pod = serde_json::from_value(labelled("Pod", name, labels)).unwrap();
            a.pods.push(PodRow::from(&pod));
        }
        press(&mut a, KeyCode::Char('/'));
        for c in text.chars() {
            press(&mut a, KeyCode::Char(c));
        }
        a
    }

    #[test]
    fn a_label_text_narrows_pods_and_nodes_and_both_esc_undo_it() {
        for tab in [Tab::Pods, Tab::Nodes] {
            for (text, rows) in [
                ("app=web", 2),
                ("app=we", 0),
                ("app!=web", 1),
                ("=web", 0),
                ("app=web,", 2),
            ] {
                let mut a = labelled_typed(tab, text);
                assert_eq!(table_len(&a), rows, "{tab:?} {text}");
                press(&mut a, KeyCode::Esc);
                assert_eq!((a.typing, table_len(&a)), (false, 3), "{tab:?} {text}");

                let mut a = labelled_typed(tab, text);
                press(&mut a, KeyCode::Enter);
                press(&mut a, KeyCode::Char('G'));
                assert_eq!(table_len(&a), rows, "{tab:?} {text}");
                press(&mut a, KeyCode::Esc);
                assert_eq!((table_len(&a), a.selected), (3, 0), "{tab:?} {text}");
            }
        }
    }

    // The longest label is 317 + 1 + 63 characters.
    #[test]
    fn a_label_filter_has_room_for_the_longest_label_typed_or_pasted() {
        let label = format!("{}/{}={}", "d".repeat(253), "k".repeat(63), "v".repeat(63));
        for tab in [Tab::Pods, Tab::Nodes] {
            let mut a = labelled_typed(tab, "");
            handle_paste(&mut a, &format!("app=web,{label},"));
            press(&mut a, KeyCode::Char('x'));
            assert_eq!(filter_mut(&mut a).as_str(), format!("app=web,{label},x"));
            handle_paste(&mut a, &"y".repeat(2000));
            press(&mut a, KeyCode::Char('z'));
            assert_eq!(filter_mut(&mut a).chars().count(), 1024);

            let mut a = labelled_typed(tab, &label);
            assert_eq!(*filter_mut(&mut a), label, "typed key by key");

            let mut a = labelled_typed(tab, "");
            handle_paste(&mut a, &"n".repeat(300));
            press(&mut a, KeyCode::Char('n'));
            assert_eq!(filter_mut(&mut a).chars().count(), 253, "a name");
        }
    }

    #[test]
    fn a_context_switch_drops_the_label_filters() {
        let mut a = labelled_typed(Tab::Pods, "app=web");
        press(&mut a, KeyCode::Enter);
        a.node_filter = "app=web".into();
        reset_for_context(&mut a, "other".into());
        assert!(a.filter.is_empty() && a.node_filter.is_empty());
    }

    #[test]
    fn a_node_that_loses_its_label_leaves_the_list_and_closes_its_popup() {
        let mut a = labelled_typed(Tab::Nodes, "app=web");
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Enter);
        assert_eq!((a.selected, a.detail), (1, true));
        let node = labelled("Node", "web-2", serde_json::json!({"app": "db"}));
        let node = serde_json::from_value(node).unwrap();
        apply_nodes(&mut a, KindUpdate::Applied(node));
        assert_eq!(node_names(&a), ["web-1"]);
        assert_eq!((a.selected, a.detail), (0, false));
    }

    #[test]
    fn slash_opens_no_prompt_on_nodes_before_the_first_load() {
        let mut a = nodes(0);
        a.overview = None;
        press(&mut a, KeyCode::Char('/'));
        assert!(!a.typing);
        press(&mut a, KeyCode::Char('q'));
        assert!(a.quit);
    }

    #[test]
    fn slash_opens_no_prompt_on_pods_and_resources_before_the_first_load() {
        for tab in [Tab::Pods, Tab::Resources] {
            let mut a = app();
            a.tab = tab;
            press(&mut a, KeyCode::Char('/'));
            assert!(!a.typing, "{tab:?}");
            press(&mut a, KeyCode::Char('q'));
            assert!(a.quit, "{tab:?}");
            let mut a = connected(app());
            a.tab = tab;
            press(&mut a, KeyCode::Char('/'));
            assert!(a.typing, "{tab:?} once loaded");
        }
    }

    #[test]
    fn n_opens_no_picker_on_pods_and_resources_before_the_first_load() {
        for tab in [Tab::Pods, Tab::Resources] {
            let mut a = app();
            a.tab = tab;
            press(&mut a, KeyCode::Char('n'));
            press(&mut a, KeyCode::Char('r'));
            assert!(a.retry_now, "{tab:?}: r asks for no retry");
            assert!(a.picker.is_none(), "{tab:?}");
            let mut a = connected(app());
            a.tab = tab;
            press(&mut a, KeyCode::Char('n'));
            assert!(a.picker.is_some(), "{tab:?} once loaded");
        }
    }

    fn listed(names: &[&str], name: Option<&str>, at: usize) -> usize {
        let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
        picker_row(
            &names,
            &Picker {
                at,
                name: name.map(str::to_owned),
            },
        )
    }

    #[test]
    fn picker_row_follows_the_name_and_clamps_when_it_is_gone() {
        assert_eq!(listed(&["a", "b", "c"], Some("c"), 1), 3);
        assert_eq!(listed(&["a", "b", "c"], None, 2), 0);
        assert_eq!(listed(&["a", "b"], Some("c"), 3), 2);
        assert_eq!(listed(&[], Some("c"), 3), 0);
    }

    fn shop_pods() -> App {
        let mut a = namespaces_from_pods(pods());
        a.pods = vec![pod("a", "p"), pod("b", "p"), pod("shop", "p")];
        a
    }

    #[test]
    fn the_picker_keeps_its_namespace_when_the_list_shrinks_before_it() {
        let mut a = shop_pods();
        press(&mut a, KeyCode::Char('n'));
        press(&mut a, KeyCode::Char('G'));
        a.pods.remove(0);
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.scope.as_deref(), Some("shop"));
    }

    #[test]
    fn the_picker_clamps_when_its_namespace_is_removed() {
        let mut a = shop_pods();
        press(&mut a, KeyCode::Char('n'));
        press(&mut a, KeyCode::Char('G'));
        a.pods.pop();
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.scope.as_deref(), Some("b"));
    }

    #[test]
    fn esc_in_the_picker_leaves_the_scope_as_it_was() {
        let mut a = shop_pods();
        a.scope = Some("a".into());
        press(&mut a, KeyCode::Char('n'));
        press(&mut a, KeyCode::Char('G'));
        press(&mut a, KeyCode::Esc);
        assert_eq!((at(&a), a.scope.as_deref()), (None, Some("a")));
    }

    #[test]
    fn the_namespace_picker_scopes_the_pods() {
        let mut a = namespaces_from_pods(pods());
        press(&mut a, KeyCode::Char('n'));
        assert_eq!(at(&a), Some(0));
        assert_eq!(namespaces(&a), ["demo", "lab"]);
        press(&mut a, KeyCode::Char('1'));
        assert_eq!(a.tab, Tab::Pods);
        press(&mut a, KeyCode::Char('G'));
        press(&mut a, KeyCode::Char('j'));
        assert_eq!(at(&a), Some(2));
        press(&mut a, KeyCode::Enter);
        assert_eq!((at(&a), a.scope.as_deref()), (None, Some("lab")));
        assert_eq!(names(&a), ["web-7d4"]);
        press(&mut a, KeyCode::Char('n'));
        assert_eq!(at(&a), Some(2));
        press(&mut a, KeyCode::Esc);
        assert_eq!((at(&a), a.scope.as_deref()), (None, Some("lab")));
        press(&mut a, KeyCode::Char('n'));
        press(&mut a, KeyCode::Char('g'));
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.scope, None);
        assert_eq!(in_scope(&a).count(), 3);
    }

    #[test]
    fn enter_opens_the_selected_visible_pod_and_tabs_reset_the_selection() {
        let mut a = pods();
        a.filter = "web".into();
        press(&mut a, KeyCode::Char('G'));
        assert_eq!(a.selected, 1);
        press(&mut a, KeyCode::Enter);
        assert!(a.detail);
        press(&mut a, KeyCode::Esc);
        assert_eq!(a.filter, "web");
        press(&mut a, KeyCode::Char('2'));
        assert_eq!((a.tab, a.selected), (Tab::Nodes, 0));
        a.filter = "nothing".into();
        a.tab = Tab::Pods;
        press(&mut a, KeyCode::Enter);
        assert!(!a.detail);
    }

    fn finding(name: &str) -> crate::rules::Finding {
        crate::rules::Finding {
            severity: crate::rules::Severity::Error,
            kind: crate::rules::Kind::Pod,
            namespace: Some("lab".into()),
            name: name.into(),
            container: None,
            status: "Error".into(),
            why: "it crashed".into(),
            commands: vec![],
        }
    }

    #[test]
    fn the_problems_tab_moves_through_findings_and_opens_a_popup() {
        let mut a = app();
        press(&mut a, KeyCode::Char('4'));
        press(&mut a, KeyCode::Enter);
        assert!(!a.detail);
        a.problems.findings = vec![finding("a"), finding("b"), finding("c")];
        press(&mut a, KeyCode::Char('G'));
        assert_eq!(a.selected, 2);
        press(&mut a, KeyCode::Enter);
        assert!(a.detail);
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Char('/'));
        assert!(!a.typing);
        press(&mut a, KeyCode::Char('n'));
        assert_eq!(at(&a), None);
        a.problems.findings.truncate(1);
        a.detail = true;
        refresh_problems(&mut a, Timestamp::UNIX_EPOCH);
        assert_eq!((a.selected, a.detail), (0, false));
    }

    #[test]
    fn a_finding_whose_status_flips_keeps_the_selection_and_the_popup() {
        let mut a = app();
        a.tab = Tab::Problems;
        let mut looping = finding("api");
        looping.status = "CrashLoopBackOff".into();
        a.problems.findings = vec![finding("a"), looping];
        a.selected = 1;
        a.detail = true;
        keeping_selection(&mut a, |a| a.problems.findings[1].status = "Error".into());
        assert_eq!((a.selected, a.detail), (1, true));
    }

    #[test]
    fn only_probe_events_are_kept_so_other_warnings_cannot_push_them_out() {
        let event = |name: &str, reason: &str, kind: &str| -> Event {
            serde_json::from_value(serde_json::json!({
                "metadata": {"name": name, "namespace": "lab"}, "reason": reason,
                "involvedObject": {"kind": kind, "name": "p"}}))
            .unwrap()
        };
        let mut a = app();
        apply_events(
            &mut a,
            KindUpdate::Listed(vec![
                event("a", "BackOff", "Pod"),
                event("b", "Unhealthy", "Pod"),
                event("c", "Unhealthy", "Node"),
            ]),
        );
        let names: Vec<_> = a
            .event_objs
            .iter()
            .filter_map(|e| e.metadata.name.as_deref())
            .collect();
        assert_eq!(names, ["b"]);
    }

    #[test]
    fn a_failure_reported_once_outlives_a_flood_of_newer_events() {
        let event = |name: &str, reason: &str, message: &str, last: &str| -> Event {
            serde_json::from_value(serde_json::json!({
                "metadata": {"name": name, "namespace": "lab"}, "reason": reason,
                "message": message, "lastTimestamp": last,
                "involvedObject": {"kind": "Pod", "name": "p"}}))
            .unwrap()
        };
        let mut all = vec![event(
            "held",
            "FailedAttachVolume",
            "Multi-Attach error for volume \"pvc-1\" Volume is already used by pod(s) db-1",
            "2026-12-26T07:00:00Z",
        )];
        all.extend((0..500).map(|i| {
            let name = format!("probe-{i}");
            event(&name, "Unhealthy", "eof", "2026-12-26T07:30:00Z")
        }));
        all.extend((0..500).map(|i| {
            let name = format!("mount-{i}");
            event(&name, "FailedMount", "boom", "2026-12-26T07:30:00Z")
        }));
        let mut a = app();
        apply_events(&mut a, KindUpdate::Listed(all));
        assert_eq!(a.event_objs.len(), 1000);
        let names = a.event_objs.iter().map(|e| e.metadata.name.as_deref());
        assert!(
            names.flatten().any(|n| n == "held"),
            "Multi-Attach is reported once"
        );
    }

    #[test]
    fn volume_events_of_pods_are_kept_for_the_rules() {
        let reasons = ["FailedMount", "FailedMapVolume", "FailedAttachVolume"];
        let event = |reason: &str, kind: &str| -> Event {
            serde_json::from_value(serde_json::json!({
                "metadata": {"name": format!("{reason}-{kind}"), "namespace": "lab"},
                "reason": reason, "involvedObject": {"kind": kind, "name": "p"}}))
            .unwrap()
        };
        let mut a = app();
        let on_pods = reasons.map(|r| event(r, "Pod"));
        let on_nodes = reasons.map(|r| event(r, "Node"));
        apply_events(&mut a, KindUpdate::Listed([on_pods, on_nodes].concat()));
        let kept = a.event_objs.iter().map(|e| e.reason.as_deref());
        assert_eq!(
            kept.collect::<Vec<_>>(),
            [
                Some("FailedAttachVolume"),
                Some("FailedMapVolume"),
                Some("FailedMount")
            ]
        );
    }

    #[test]
    fn a_jobs_failure_is_kept_until_the_watch_delivers_again() {
        let mut a = app();
        let denied = Failure::from_error(&anyhow::anyhow!("jobs is forbidden"));
        apply_jobs(&mut a, KindUpdate::Failed(denied));
        assert!(a.jobs_error.is_some());
        apply_jobs(&mut a, KindUpdate::Listed(vec![Job::default()]));
        assert!(a.jobs_error.is_none() && a.job_objs.len() == 1);
    }

    #[test]
    fn a_change_to_another_object_keeps_the_failure_of_every_store_until_the_next_list() {
        fn check<K>(
            object: fn() -> K,
            apply: fn(&mut App, KindUpdate<K>),
            error: fn(&App) -> &Option<Failure>,
        ) {
            let mut a = app();
            apply(&mut a, KindUpdate::Listed(vec![]));
            apply(&mut a, KindUpdate::Failed(refused()));
            apply(&mut a, KindUpdate::Applied(object()));
            assert_eq!(error(&a), &Some(refused()));
            apply(&mut a, KindUpdate::Deleted(object()));
            assert_eq!(error(&a), &Some(refused()));
            apply(&mut a, KindUpdate::Listed(vec![object()]));
            assert_eq!(error(&a), &None);
        }
        check(Node::default, apply_nodes, |a| &a.nodes_error);
        check(Pod::default, apply_pods, |a| &a.pods_error);
        check(Event::default, apply_events, |a| &a.events_error);
        check(Event::default, apply_creates, |a| &a.creates_error);
        check(Job::default, apply_jobs, |a| &a.jobs_error);
        check(HorizontalPodAutoscaler::default, apply_hpas, |a| {
            &a.hpas_error
        });
    }

    #[test]
    fn r_asks_for_a_new_list_only_while_an_object_is_unreadable_and_no_view_is_open() {
        let unreadable = || Failure {
            kind: ApiFailure::Unreadable,
            text: "x".into(),
        };
        let press_r = |a: &mut App| {
            press(a, KeyCode::Char('r'));
            std::mem::take(&mut a.relist)
        };
        for tab in TABS {
            let mut a = connected(app());
            a.tab = tab;
            assert!(!press_r(&mut a), "{tab:?}: nothing is wrong");
            apply_pods(&mut a, KindUpdate::Failed(refused()));
            assert!(!press_r(&mut a), "{tab:?}: a dropped watch lists by itself");
            apply_pods(&mut a, KindUpdate::Failed(denied()));
            assert!(!press_r(&mut a), "{tab:?}: denied");
            apply_pods(&mut a, KindUpdate::Failed(unreadable()));
            assert!(press_r(&mut a), "{tab:?}");
            assert!(!a.retry_now, "{tab:?}");
            a.help = true;
            assert!(!press_r(&mut a), "{tab:?}: help");
            a.help = false;
            apply_pods(&mut a, KindUpdate::Listed(vec![]));
            assert!(!press_r(&mut a), "{tab:?}: cleared by the list");
        }
        let mut a = connected(app());
        apply_jobs(&mut a, KindUpdate::Failed(unreadable()));
        a.drain.open = Some("n1".into());
        a.tab = Tab::Analysis;
        assert!(!press_r(&mut a), "the pods of a node");
        a.drain.open = None;
        assert!(press_r(&mut a), "any store");
    }

    #[test]
    fn a_denied_node_watch_is_told_on_problems_next_to_another_pod_failure() {
        let mut a = app();
        a.tab = Tab::Problems;
        a.pods_error = Some(refused());
        a.nodes_listed = true;
        assert_eq!(stale_failure(&a), None);
        a.nodes_error = Some(denied());
        assert_eq!(stale_failure(&a), Some(&denied()));
    }

    #[test]
    fn an_hpas_failure_is_kept_until_the_watch_delivers_again() {
        let mut a = app();
        let denied = Failure::from_error(&anyhow::anyhow!("horizontalpodautoscalers is forbidden"));
        apply_hpas(&mut a, KindUpdate::Failed(denied));
        assert!(a.hpas_error.is_some());
        apply_hpas(
            &mut a,
            KindUpdate::Listed(vec![HorizontalPodAutoscaler::default()]),
        );
        assert!(a.hpas_error.is_none() && a.hpa_objs.len() == 1);
    }

    #[test]
    fn a_refused_workload_waits_for_the_pods_that_tell_if_it_is_over() {
        let text = include_str!("../tests/fixtures/events/failed-create.json");
        let list: k8s_openapi::serde_json::Value = serde_json::from_str(text).unwrap();
        let events: Vec<Event> = serde_json::from_value(list["items"].clone()).unwrap();
        let now = crate::k8s::event_time(&events[0]).unwrap();
        let mut a = app();
        let odd = Event::default();
        apply_creates(&mut a, KindUpdate::Listed([events, vec![odd]].concat()));
        assert_eq!(a.create_objs.len(), 4, "only what a rule reads");
        refresh_problems(&mut a, now);
        assert!(a.problems.findings.is_empty());
        apply_pods(&mut a, KindUpdate::Listed(vec![]));
        refresh_problems(&mut a, now);
        assert_eq!(a.problems.findings.len(), 4);
    }

    #[test]
    fn a_job_finding_is_not_a_pod_finding_of_the_same_name() {
        let mut a = app();
        let mut job = finding("api");
        job.kind = Kind::Job;
        job.namespace = Some("demo".into());
        a.problems.findings = vec![job];
        assert_eq!(findings_of(&a, "demo", "api").count(), 0);
    }

    fn pod_json(name: &str, deleted: Option<&str>) -> Pod {
        let mut v = serde_json::json!({
            "metadata": {"name": name, "namespace": "lab", "uid": format!("uid-{name}")},
            "spec": {"containers": [{"name": "c", "image": "busybox"}]},
            "status": {"phase": "Running", "containerStatuses": [{
                "name": "c", "image": "busybox", "imageID": "", "ready": false, "restartCount": 1,
                "state": {"terminated": {"exitCode": 1, "reason": "Error"}}}]},
        });
        if let Some(at) = deleted {
            v["metadata"]["deletionTimestamp"] = at.into();
        }
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn a_row_arriving_above_the_cursor_keeps_the_selection_on_its_object() {
        let mut a = app();
        a.tab = Tab::Pods;
        apply_pods(
            &mut a,
            KindUpdate::Listed(vec![pod_json("b", None), pod_json("c", None)]),
        );
        a.selected = 1;
        a.detail = true;
        apply_pods(&mut a, KindUpdate::Applied(pod_json("a", None)));
        assert_eq!(
            (a.selected, visible_pods(&a)[a.selected].name.as_str()),
            (2, "c")
        );
        assert!(a.detail);
        apply_pods(&mut a, KindUpdate::Deleted(pod_json("c", None)));
        assert!(!a.detail);
    }

    #[test]
    fn pod_updates_keep_objects_rows_and_findings_in_step_and_set_the_wake_up() {
        let mut a = app();
        let now: Timestamp = "2026-12-14T10:00:00Z".parse().unwrap();
        assert!(!a.pods_listed);
        let listed = vec![
            pod_json("b", Some("2026-12-14T10:00:30Z")),
            pod_json("a", None),
        ];
        apply_pods(&mut a, KindUpdate::Listed(listed));
        refresh_problems(&mut a, now);
        assert!(a.pods_listed);
        let names: Vec<&str> = a
            .pod_objs
            .iter()
            .map(|p| p.metadata.name.as_deref().unwrap())
            .collect();
        assert_eq!(names, ["a", "b"]);
        assert_eq!(a.pods.len(), 2);
        assert_eq!(a.problems.findings.len(), 1);
        assert_eq!(wake_in(&a, now), Some(Duration::from_secs(30)));
        apply_pods(&mut a, KindUpdate::Deleted(pod_json("b", None)));
        refresh_problems(&mut a, now);
        assert_eq!((a.pods.len(), a.problems.findings.len()), (1, 1));
        assert_eq!(wake_in(&a, now), None);
        let later = "2026-12-14T11:00:00Z".parse().unwrap();
        a.problems.next_wake = Some(now);
        assert_eq!(wake_in(&a, later), Some(Duration::ZERO));
    }

    #[test]
    fn the_pod_groups_of_the_overview_follow_the_watched_pods() {
        let mut a = app();
        let mut loaded = loaded_with(None);
        loaded.overview.counts.pods.running = 1;
        apply_loaded(&mut a, loaded);
        let now = Timestamp::UNIX_EPOCH;
        let groups = |a: &App| {
            let pods = &a.overview.as_ref().unwrap().counts.pods;
            (pods.running, pods.failing, pods.total())
        };
        refresh_problems(&mut a, now);
        assert_eq!(groups(&a), (1, 0, 1), "the watch has not listed yet");
        let mut healthy = pod_json("a", None);
        healthy.status.as_mut().unwrap().container_statuses = None;
        let listed = vec![healthy, pod_json("b", None), pod_json("c", None)];
        apply_pods(&mut a, KindUpdate::Listed(listed));
        refresh_problems(&mut a, now);
        assert_eq!(groups(&a), (1, 2, 3));
        apply_pods(&mut a, KindUpdate::Deleted(pod_json("b", None)));
        refresh_problems(&mut a, now);
        assert_eq!(groups(&a), (1, 1, 2));
        apply_pods(&mut a, KindUpdate::Listed(vec![]));
        refresh_problems(&mut a, now);
        assert_eq!(groups(&a), (0, 0, 0));
    }

    fn second(s: i64) -> Option<Timestamp> {
        Some(Timestamp::from_second(s).unwrap())
    }

    fn sorted(mut rows: Vec<PodRow>, by: PodSort) -> Vec<String> {
        rows.reverse();
        let mut shown: Vec<&PodRow> = rows.iter().collect();
        sort_pods(&mut shown, by);
        let name = |p: &&PodRow| format!("{}/{}", p.namespace, p.name);
        shown.iter().map(name).collect()
    }

    #[test]
    fn restarts_sort_by_number_then_by_the_latest_one_then_by_namespace_and_name() {
        let row = |ns, name, restarts, last_restart| PodRow {
            restarts,
            last_restart,
            ..pod(ns, name)
        };
        let rows = vec![
            row("a", "nine", 9, second(900)),
            row("a", "ten", 10, second(100)),
            row("b", "hundred", 100, None),
            row("b", "hour-ago", 5, second(1_000)),
            row("b", "minutes-ago", 5, second(4_480)),
            row("b", "no-time", 5, None),
            row("c", "a", 0, None),
            row("b", "z", 0, None),
            row("b", "y", 0, None),
        ];
        let want = [
            "b/hundred",
            "a/ten",
            "a/nine",
            "b/minutes-ago",
            "b/hour-ago",
            "b/no-time",
            "b/y",
            "b/z",
            "c/a",
        ];
        assert_eq!(sorted(rows, PodSort::Restarts), want);
    }

    #[test]
    fn age_sorts_the_newest_first_and_an_unknown_age_last() {
        let row = |ns, name, created| PodRow {
            created,
            ..pod(ns, name)
        };
        let rows = vec![
            row("a", "unknown", None),
            row("a", "ten-hours", second(100_000 - 36_000)),
            row("c", "a", second(100_000 - 540)),
            row("b", "nine-minutes", second(100_000 - 540)),
            row("a", "unknown-2", None),
        ];
        let want = [
            "b/nine-minutes",
            "c/a",
            "a/ten-hours",
            "a/unknown",
            "a/unknown-2",
        ];
        assert_eq!(sorted(rows, PodSort::Age), want);
    }

    fn restarted(name: &str, restarts: i32, created: &str) -> Pod {
        let mut v = serde_json::to_value(pod_json(name, None)).unwrap();
        v["metadata"]["creationTimestamp"] = created.into();
        v["status"]["containerStatuses"][0]["restartCount"] = restarts.into();
        serde_json::from_value(v).unwrap()
    }

    // `a` 9 restarts, `b` 100, `c` 10; `c` is the newest, then `a`.
    fn restarted_pods() -> App {
        let mut a = connected(app());
        a.tab = Tab::Pods;
        let listed = vec![
            restarted("a", 9, "2026-12-14T10:00:00Z"),
            restarted("b", 100, "2026-12-13T10:00:00Z"),
            restarted("c", 10, "2026-12-14T11:00:00Z"),
        ];
        apply_pods(&mut a, KindUpdate::Listed(listed));
        a
    }

    #[test]
    fn b_sorts_by_restarts_then_by_age_then_by_name_again_from_the_first_row() {
        let mut a = restarted_pods();
        for want in [["b", "c", "a"], ["c", "a", "b"], ["a", "b", "c"]] {
            press(&mut a, KeyCode::Char('G'));
            press(&mut a, KeyCode::Char('b'));
            assert_eq!((names(&a), a.selected), (want.to_vec(), 0));
        }
        assert_eq!(a.pod_sort, PodSort::Name);
    }

    #[test]
    fn the_sort_stays_with_the_filter_and_when_the_tab_or_the_namespace_changes() {
        let mut a = restarted_pods();
        press(&mut a, KeyCode::Char('b'));
        press(&mut a, KeyCode::Char('4'));
        press(&mut a, KeyCode::Char('3'));
        assert_eq!(names(&a), ["b", "c", "a"]);
        press(&mut a, KeyCode::Char('/'));
        press(&mut a, KeyCode::Char('b'));
        assert_eq!((a.filter.as_str(), a.pod_sort), ("b", PodSort::Restarts));
        assert_eq!(names(&a), ["b"]);
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Char('n'));
        press(&mut a, KeyCode::Char('b'));
        press(&mut a, KeyCode::Enter);
        assert_eq!(names(&a), ["b", "c", "a"]);
    }

    #[test]
    fn b_does_nothing_in_the_popup_the_help_and_before_the_first_load() {
        let mut a = restarted_pods();
        press(&mut a, KeyCode::Char('b'));
        for open in [KeyCode::Enter, KeyCode::Char('?')] {
            press(&mut a, KeyCode::Char('j'));
            press(&mut a, open);
            press(&mut a, KeyCode::Char('b'));
            assert_eq!((a.pod_sort, a.selected), (PodSort::Restarts, 1));
            press(&mut a, KeyCode::Esc);
            press(&mut a, KeyCode::Char('g'));
        }
        a.overview = None;
        press(&mut a, KeyCode::Char('b'));
        assert_eq!(a.pod_sort, PodSort::Restarts);
    }

    #[test]
    fn b_does_nothing_without_a_row_and_works_again_once_the_filter_is_gone() {
        let mut a = restarted_pods();
        press(&mut a, KeyCode::Char('/'));
        for c in "zzz".chars() {
            press(&mut a, KeyCode::Char(c));
        }
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('b'));
        assert_eq!(a.pod_sort, PodSort::Name);
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Char('b'));
        assert_eq!(a.pod_sort, PodSort::Restarts);
    }

    #[test]
    fn the_read_keys_open_the_highlighted_pod_of_a_sorted_list() {
        for (key, want) in [
            ('l', "log lab/c"),
            ('d', "describe Pod · lab/c"),
            ('y', "yaml Pod · lab/c"),
        ] {
            for detail in [false, true] {
                let mut a = restarted_pods();
                press(&mut a, KeyCode::Char('b'));
                press(&mut a, KeyCode::Char('j'));
                if detail {
                    press(&mut a, KeyCode::Enter);
                }
                press(&mut a, KeyCode::Char(key));
                assert_eq!(opened(&a).as_deref(), Some(want), "popup {detail}");
            }
        }
    }

    #[test]
    fn an_update_that_moves_the_selected_pod_in_a_sorted_list_keeps_it_selected() {
        let mut a = restarted_pods();
        press(&mut a, KeyCode::Char('b'));
        press(&mut a, KeyCode::Char('G'));
        press(&mut a, KeyCode::Enter);
        let more = restarted("a", 101, "2026-12-14T10:00:00Z");
        apply_pods(&mut a, KindUpdate::Applied(more));
        assert_eq!(names(&a), ["a", "b", "c"]);
        assert_eq!((a.selected, a.detail), (0, true));
    }

    fn table_row(ns: &str, name: &str) -> TableRow {
        TableRow {
            namespace: Some(ns.into()),
            name: name.into(),
            created: None,
            cells: vec![],
            ages: Vec::new(),
            ..TableRow::default()
        }
    }

    fn resources() -> App {
        let mut a = app();
        a.tab = Tab::Resources;
        a.resources.rows = vec![
            table_row("lab", "api"),
            table_row("lab", "web"),
            table_row("shop", "web-2"),
        ];
        a
    }

    fn type_text(a: &mut App, text: &str) {
        for c in text.chars() {
            press(a, KeyCode::Char(c));
        }
    }

    fn event_rows(n: usize) -> Vec<TableRow> {
        (0..n)
            .map(|i| TableRow {
                detail: Some(format!("Count      1\nFrom       kubelet\n\nmessage {i}")),
                ..table_row("lab", &format!("e{i}"))
            })
            .collect()
    }

    fn listed_events(a: &mut App, n: usize) {
        resources::select_kind(a, KindId::Event);
        let id = a.resources.id;
        apply_kind(a, id, KindUpdate::Listed(event_rows(n)));
    }

    #[test]
    fn the_events_table_opens_at_its_newest_row_and_enter_opens_the_message_not_describe() {
        let mut a = resources();
        listed_events(&mut a, 5);
        assert_eq!(a.selected, 4, "the newest event, at the bottom");
        press(&mut a, KeyCode::Char('d'));
        press(&mut a, KeyCode::Char('y'));
        assert!(a.describe.is_none() && a.yaml.is_none() && !a.detail);
        assert!(a.describe_request.is_none() && a.yaml_request.is_none());
        press(&mut a, KeyCode::Enter);
        assert!(a.detail && a.describe.is_none() && a.describe_request.is_none());
        press(&mut a, KeyCode::Char('d'));
        assert!(
            a.describe.is_none(),
            "keys of the table do nothing under the popup"
        );
        press(&mut a, KeyCode::Esc);
        assert!(!a.detail);
        press(&mut a, KeyCode::Char('k'));
        assert_eq!(a.selected, 3);
    }

    #[test]
    fn a_relist_keeps_the_events_position() {
        let mut a = resources();
        listed_events(&mut a, 5);
        press(&mut a, KeyCode::Char('k'));
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Listed(event_rows(5)));
        assert_eq!(a.selected, 3, "only the first list opens at the bottom");
    }

    #[test]
    fn events_open_at_the_bottom_again_after_another_kind_and_back() {
        let mut a = resources();
        listed_events(&mut a, 5);
        press(&mut a, KeyCode::Char('k'));
        resources::select_kind(&mut a, KindId::Service);
        assert_eq!(a.selected, 0);
        listed_events(&mut a, 3);
        assert_eq!((a.selected, a.detail), (2, false));
    }

    #[test]
    fn the_events_store_keeps_the_newest_thousand() {
        let mut a = resources();
        resources::select_kind(&mut a, KindId::Event);
        let id = a.resources.id;
        let at = |i: usize| Timestamp::from_second(i64::try_from(i).unwrap()).unwrap();
        let rows = (0..1002)
            .map(|i| TableRow {
                ages: vec![("LAST SEEN", at(i))],
                ..table_row("lab", &format!("e{i:04}"))
            })
            .collect();
        apply_kind(&mut a, id, KindUpdate::Listed(rows));
        assert_eq!(a.resources.rows.len(), 1000);
        assert!(a.resources.rows.iter().all(|r| r.name.as_str() >= "e0002"));
    }

    #[test]
    fn an_event_that_repeats_keeps_one_row_and_goes_when_deleted() {
        let mut a = resources();
        listed_events(&mut a, 0);
        let id = a.resources.id;
        let seen = |name: &str, second: i64| TableRow {
            sort: Timestamp::from_second(second).ok(),
            ..table_row("lab", name)
        };
        apply_kind(
            &mut a,
            id,
            KindUpdate::Listed(vec![seen("a", 1), seen("b", 2)]),
        );
        apply_kind(&mut a, id, KindUpdate::Applied(seen("a", 3)));
        let names =
            |a: &App| -> Vec<String> { a.resources.rows.iter().map(|r| r.name.clone()).collect() };
        assert_eq!(names(&a), ["b", "a"]);
        apply_kind(&mut a, id, KindUpdate::Deleted(seen("a", 4)));
        assert_eq!(names(&a), ["b"]);
    }

    #[test]
    fn a_job_names_its_pods_only_when_the_pod_list_covers_its_namespace() {
        let job: Job =
            serde_json::from_str(include_str!("../tests/fixtures/jobs/broken-job.json")).unwrap();
        let pod: Pod =
            serde_json::from_str(include_str!("../tests/fixtures/jobs/broken-job-pod.json"))
                .unwrap();
        let view = DescribeView {
            id: 1,
            subject: Subject::Kind {
                kind: KindId::Job,
                namespace: Some("lab".into()),
                name: "broken-job".into(),
            },
            uid: String::new(),
            object: Some(Object::Job(Box::new(job))),
            object_error: None,
            events: Vec::new(),
            events_state: describe::EventsState::Ready,
            policies: Default::default(),
            deleted: false,
            top: 0,
            search: Default::default(),
        };
        let pods_of = |a: &App| {
            let d = describe_of(a, &view, a.now).unwrap();
            let rows = d.sections.into_iter().find(|(title, _)| title == "Pods");
            rows.map(|(_, rows)| rows[0].1.clone())
        };
        let mut a = app();
        assert_eq!(pods_of(&a), None, "not listed yet");
        a.pods_listed = true;
        assert_eq!(pods_of(&a).as_deref(), Some("none"));
        let failure = |kind| Failure {
            kind,
            text: "x".into(),
        };
        a.pods_error = Some(failure(ApiFailure::Unreachable));
        assert_eq!(pods_of(&a), None, "out of date");
        a.pod_objs = vec![pod.clone()];
        assert_eq!(pods_of(&a), pod.metadata.name);
        a.pods_error = Some(failure(ApiFailure::Denied));
        assert_eq!(pods_of(&a), None, "denied");
        a.pods_error = None;
        a.fallback = Some(Fallback {
            namespace: "dev".into(),
            reason: "denied".into(),
        });
        assert_eq!(pods_of(&a), None, "only of another namespace");
    }

    // The rows of `Used by`, when the view has that section, and the title before Events.
    fn used_by(a: &App, view: &DescribeView) -> Option<Vec<String>> {
        let sections = describe_of(a, view, a.now).unwrap().sections;
        let (title, rows) = sections.into_iter().next_back()?;
        (title == "Used by").then(|| rows.into_iter().map(|(_, v)| v).collect())
    }

    #[test]
    fn a_config_map_and_a_claim_name_their_pods_only_when_the_pod_list_can_say() {
        use k8s_openapi::api::core::v1::ConfigMap;
        let map: ConfigMap = serde_json::from_str(include_str!(
            "../tests/fixtures/configmaps/app-settings.json"
        ))
        .unwrap();
        let claim = serde_json::from_str(include_str!("../tests/fixtures/pvcs/data.json")).unwrap();
        let view = |kind, name: &str, object| DescribeView {
            id: 1,
            subject: Subject::Kind {
                kind,
                namespace: Some("lab".into()),
                name: name.into(),
            },
            uid: String::new(),
            object: Some(object),
            object_error: None,
            events: Vec::new(),
            events_state: describe::EventsState::Ready,
            policies: Default::default(),
            deleted: false,
            top: 0,
            search: Default::default(),
        };
        let map = Object::ConfigMap(Box::new(crate::k8s::ConfigMapKeys::of(&map)));
        let views = [
            view(KindId::ConfigMap, "app-settings", map),
            view(KindId::Pvc, "data", Object::Pvc(Box::new(claim))),
        ];
        let user = |namespace: &str| -> Pod {
            serde_json::from_value(serde_json::json!({
                "metadata": {"name": "user", "namespace": namespace},
                "spec": {"containers": [], "volumes": [
                    {"name": "a", "configMap": {"name": "app-settings"}},
                    {"name": "b", "persistentVolumeClaim": {"claimName": "data"}}]}}))
            .unwrap()
        };
        let failure = |kind| Failure {
            kind,
            text: "x".into(),
        };
        let (nobody, named) = (["  no pod right now"], ["  user"]);
        for view in &views {
            let mut a = app();
            assert_eq!(used_by(&a, view), None, "not listed yet");
            a.pods_listed = true;
            a.pod_objs = vec![user("shop")];
            assert_eq!(used_by(&a, view).unwrap(), nobody);
            a.pods_error = Some(failure(ApiFailure::Unreachable));
            assert_eq!(used_by(&a, view), None, "no match while out of date");
            a.pod_objs.push(user("lab"));
            assert_eq!(used_by(&a, view).unwrap(), named);
            a.pods_error = Some(failure(ApiFailure::Denied));
            assert_eq!(used_by(&a, view), None, "denied");
            a.pods_error = None;
            assert_eq!(used_by(&a, view).unwrap(), named);
            a.fallback = Some(Fallback {
                namespace: "dev".into(),
                reason: "denied".into(),
            });
            assert_eq!(used_by(&a, view), None, "only of another namespace");
        }
    }

    #[test]
    fn arrows_step_through_every_kind_and_stop_at_both_ends() {
        let mut a = resources();
        a.selected = 2;
        for want in KINDS.iter().skip(1) {
            press(&mut a, KeyCode::Right);
            assert_eq!(a.resources.kind, want.id);
            assert_eq!((a.resources.rows.len(), a.selected), (0, 0));
        }
        a.kind_request = None;
        press(&mut a, KeyCode::Right);
        assert_eq!(a.resources.kind, KindId::Event);
        assert!(a.kind_request.is_none(), "the last kind is not read again");
        for want in KINDS.iter().rev().skip(1) {
            press(&mut a, KeyCode::Left);
            assert_eq!(a.resources.kind, want.id);
        }
        a.kind_request = None;
        press(&mut a, KeyCode::Left);
        assert_eq!(a.resources.kind, KindId::Deployment);
        assert!(a.kind_request.is_none());
    }

    fn shift(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::new(code, KeyModifiers::SHIFT));
    }

    #[test]
    fn shift_arrows_step_through_the_groups_and_reopen_the_kind_last_seen_there() {
        let mut a = resources();
        press(&mut a, KeyCode::Right);
        assert_eq!(a.resources.kind, KindId::StatefulSet);
        shift(&mut a, KeyCode::Right);
        assert_eq!(a.resources.kind, KindId::Service, "never seen: its first");
        press(&mut a, KeyCode::Right);
        press(&mut a, KeyCode::Right);
        shift(&mut a, KeyCode::Left);
        assert_eq!(a.resources.kind, KindId::StatefulSet);
        shift(&mut a, KeyCode::Right);
        assert_eq!(a.resources.kind, KindId::IngressClass);
        shift(&mut a, KeyCode::Right);
        assert_eq!(a.resources.kind, KindId::Pvc);
        shift(&mut a, KeyCode::Right);
        assert_eq!(a.resources.kind, KindId::ConfigMap);
        shift(&mut a, KeyCode::Right);
        assert_eq!(a.resources.kind, KindId::ServiceAccount);
        shift(&mut a, KeyCode::Right);
        assert_eq!(a.resources.kind, KindId::Event);
        a.kind_request = None;
        shift(&mut a, KeyCode::Right);
        assert_eq!(a.resources.kind, KindId::Event);
        assert!(a.kind_request.is_none(), "the last group is not read again");
    }

    #[test]
    fn shift_left_in_the_first_group_keeps_the_kind() {
        let mut a = resources();
        press(&mut a, KeyCode::Right);
        a.kind_request = None;
        shift(&mut a, KeyCode::Left);
        assert_eq!(a.resources.kind, KindId::StatefulSet);
        assert!(a.kind_request.is_none());
    }

    #[test]
    fn a_context_switch_forgets_the_kind_and_the_last_kind_of_each_group() {
        let mut a = resources();
        press(&mut a, KeyCode::Right);
        shift(&mut a, KeyCode::Right);
        press(&mut a, KeyCode::Right);
        reset_for_context(&mut a, "other".into());
        assert_eq!(a.resources.kind, KindId::Deployment);
        assert!(a.resources.last_kinds.is_empty());
        shift(&mut a, KeyCode::Right);
        assert_eq!(a.resources.kind, KindId::Service);
    }

    #[test]
    fn the_arrows_do_nothing_under_a_view_the_prompt_or_the_picker_and_on_other_tabs() {
        let opens = [KeyCode::Char('d'), KeyCode::Char('y')];
        for open in opens.into_iter().chain("/n?x".chars().map(KeyCode::Char)) {
            let mut a = connected(resources());
            press(&mut a, open);
            press(&mut a, KeyCode::Right);
            shift(&mut a, KeyCode::Right);
            assert_eq!(a.resources.kind, KindId::Deployment, "{open:?}");
        }
        let mut a = connected(resources());
        a.tab = Tab::Pods;
        press(&mut a, KeyCode::Right);
        assert_eq!(a.resources.kind, KindId::Deployment);
    }

    #[test]
    fn g_and_shift_g_move_in_the_table_and_b_does_nothing() {
        let mut a = resources();
        shift(&mut a, KeyCode::Char('G'));
        assert_eq!(a.selected, 2);
        press(&mut a, KeyCode::Char('b'));
        assert_eq!((a.selected, a.resources.kind), (2, KindId::Deployment));
        press(&mut a, KeyCode::Char('g'));
        assert_eq!(a.selected, 0);
    }

    #[test]
    fn a_kind_or_group_change_drops_the_row_filter_of_the_previous_kind() {
        for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
            let mut a = resources();
            a.resources.row_filter = "web".into();
            handle_key(&mut a, KeyEvent::new(KeyCode::Right, modifiers));
            assert_ne!(a.resources.kind, KindId::Deployment);
            assert_eq!(a.resources.row_filter, "");
        }
    }

    // `api` without labels, `web-1` and `web-2` with app=web, read as objects of the kind.
    fn labelled_rows(kind: KindId) -> App {
        let mut a = connected(app());
        a.tab = Tab::Resources;
        resources::select_kind(&mut a, kind);
        let web = || serde_json::json!({"app": "web"});
        let object = |name: &str, labels| {
            serde_json::json!({"involvedObject": {},
                "metadata": {"name": name, "namespace": "demo", "labels": labels}})
        };
        let objects = [
            object("api", serde_json::json!({})),
            object("web-1", web()),
            object("web-2", web()),
        ];
        let rows = objects.map(|o| match kind {
            KindId::Gateway => {
                gateway_row(GatewayKind::Gateway, &serde_json::from_value(o).unwrap())
            }
            KindId::Event => row_of::<EventListRow>(&serde_json::from_value(o).unwrap()),
            _ => row_of::<DeploymentRow>(&serde_json::from_value(o).unwrap()),
        });
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Listed(rows.into()));
        a
    }

    fn row_filter_typed(kind: KindId, text: &str) -> App {
        let mut a = labelled_rows(kind);
        press(&mut a, KeyCode::Char('/'));
        type_text(&mut a, text);
        a
    }

    fn shown(a: &App) -> Vec<&str> {
        let rows = visible_rows(&a.resources);
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    const LABELLED_KINDS: [KindId; 3] = [KindId::Deployment, KindId::Event, KindId::Gateway];

    #[test]
    fn a_label_text_narrows_the_rows_of_a_kind_and_both_esc_undo_it() {
        for kind in LABELLED_KINDS {
            for (text, want) in [
                ("app=web", &["web-1", "web-2"][..]),
                ("app!=web", &["api"]),
                ("app=we", &[]),
                ("=web", &[]),
                ("WEB-2", &["web-2"]),
            ] {
                let mut a = row_filter_typed(kind, text);
                assert_eq!(shown(&a), want, "{kind:?} {text}");
                press(&mut a, KeyCode::Esc);
                assert_eq!((a.typing, shown(&a).len()), (false, 3), "{kind:?} {text}");

                let mut a = row_filter_typed(kind, text);
                press(&mut a, KeyCode::Enter);
                assert_eq!(shown(&a), want, "{kind:?} {text}");
                press(&mut a, KeyCode::Esc);
                assert_eq!((shown(&a).len(), a.selected), (3, 0), "{kind:?} {text}");
            }
        }
    }

    #[test]
    fn a_kind_a_group_and_a_context_change_drop_the_label_filter() {
        for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
            let mut a = row_filter_typed(KindId::Deployment, "app=web");
            press(&mut a, KeyCode::Enter);
            handle_key(&mut a, KeyEvent::new(KeyCode::Right, modifiers));
            assert_ne!(a.resources.kind, KindId::Deployment);
            assert_eq!(a.resources.row_filter, "");
            resources::select_kind(&mut a, KindId::Deployment);
            assert_eq!(a.resources.row_filter, "", "nor does it come back");
        }
        let mut a = row_filter_typed(KindId::Deployment, "app=web");
        reset_for_context(&mut a, "other".into());
        assert_eq!(a.resources.row_filter, "");
    }

    #[test]
    fn d_opens_the_row_a_label_filter_left_on_screen() {
        let mut a = row_filter_typed(KindId::Deployment, "app=web");
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char('d'));
        let title = subject_of(&a).map(|s| s.title());
        assert_eq!(title.as_deref(), Some("Deployment · demo/web-2"));
    }

    #[test]
    fn a_row_that_loses_its_label_leaves_the_filtered_table() {
        let mut a = row_filter_typed(KindId::Deployment, "app=web");
        press(&mut a, KeyCode::Down);
        let db = serde_json::json!({"metadata":
            {"name": "web-2", "namespace": "demo", "labels": {"app": "db"}}});
        let db = row_of::<DeploymentRow>(&serde_json::from_value(db).unwrap());
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Applied(db));
        assert_eq!((shown(&a), a.selected), (vec!["web-1"], 0));
    }

    // An RBAC name may hold a `=`, which makes the text a label.
    #[test]
    fn a_name_with_an_equals_sign_is_found_by_its_other_parts() {
        let rows = [table_row("lab", "team=web")];
        assert_eq!(filter_rows(&rows, "team=web").len(), 0);
        assert_eq!(filter_rows(&rows, "team").len(), 1);
    }

    #[test]
    fn the_table_moves_over_the_visible_rows_only() {
        let mut a = resources();
        a.resources.row_filter = "web".into();
        press(&mut a, KeyCode::Char('G'));
        assert_eq!(a.selected, 1);
        press(&mut a, KeyCode::Char('j'));
        assert_eq!(a.selected, 1);
        assert_eq!(visible_rows(&a.resources).len(), 2);
    }

    #[test]
    fn slash_filters_the_object_names_and_esc_clears_them() {
        let mut a = connected(resources());
        press(&mut a, KeyCode::Char('/'));
        assert!(a.typing);
        type_text(&mut a, "we");
        assert_eq!(
            (a.resources.row_filter.as_str(), a.filter.as_str()),
            ("we", "")
        );
        assert_eq!(visible_rows(&a.resources).len(), 2);
        press(&mut a, KeyCode::Down);
        assert_eq!(a.selected, 1);
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.typing, a.resources.row_filter.as_str()), (false, ""));
    }

    #[test]
    fn esc_clears_a_kept_filter_and_without_one_changes_nothing() {
        let mut a = resources();
        a.resources.row_filter = "web".into();
        press(&mut a, KeyCode::Esc);
        assert_eq!(a.resources.row_filter, "");
        a.selected = 2;
        press(&mut a, KeyCode::Esc);
        assert_eq!((a.selected, a.resources.kind), (2, KindId::Deployment));
    }

    #[test]
    fn n_opens_the_namespace_picker_for_a_namespaced_kind() {
        let mut a = connected(resources());
        press(&mut a, KeyCode::Char('n'));
        assert_eq!(at(&a), Some(0));
    }

    fn denied() -> Failure {
        Failure {
            kind: ApiFailure::Denied,
            text: "forbidden".into(),
        }
    }

    fn row_names(a: &App) -> Vec<&str> {
        a.resources.rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn apply_kind_sorts_a_list_keeps_the_selection_and_drops_a_stale_id() {
        let mut a = resources();
        a.resources.id = 3;
        a.resources.rows.clear();
        let listed = vec![table_row("lab", "web"), table_row("lab", "api")];
        apply_kind(&mut a, 2, KindUpdate::Listed(listed.clone()));
        assert_eq!((row_names(&a).len(), a.resources.listed), (0, false));
        apply_kind(&mut a, 3, KindUpdate::Listed(listed));
        assert_eq!(
            (row_names(&a), a.resources.listed),
            (["api", "web"].to_vec(), true)
        );
        a.selected = 1;
        apply_kind(&mut a, 3, KindUpdate::Applied(table_row("lab", "aaa")));
        assert_eq!(
            (row_names(&a), a.selected),
            (["aaa", "api", "web"].to_vec(), 2)
        );
    }

    // The hidden character is taken out for the screen, so both read `good`.
    const LOOKALIKES: [&str; 3] = ["good", "good\u{200b}", "good\u{2060}"];

    #[test]
    fn roles_that_look_the_same_stay_apart() {
        let role = |name: &str| {
            let value = serde_json::json!({"metadata": {"name": name, "uid": format!("uid of {name}")},
                "rules": []});
            crate::k8s::row_of::<crate::k8s::ClusterRoleRow>(
                &serde_json::from_value(value).unwrap(),
            )
        };
        let uid = |name: &str| Some(format!("uid of {name}"));
        for kept in LOOKALIKES {
            let mut a = resources();
            let id = a.resources.id;
            apply_kind(&mut a, id, KindUpdate::Listed(LOOKALIKES.map(role).into()));
            let at = |a: &App| a.resources.rows.iter().position(|r| r.uid == uid(kept));
            let selected = |a: &App| a.resources.rows[a.selected].uid.clone();
            a.selected = at(&a).unwrap();
            let gone = LOOKALIKES.into_iter().filter(|n| *n != kept);
            for name in gone.clone() {
                apply_kind(&mut a, id, KindUpdate::Applied(role(name)));
                assert_eq!((a.resources.rows.len(), selected(&a)), (3, uid(kept)));
            }
            let turned = LOOKALIKES.iter().rev().map(|n| role(n)).collect();
            apply_kind(&mut a, id, KindUpdate::Listed(turned));
            assert_eq!(selected(&a), uid(kept), "a new list");
            for (left, name) in [2, 1].into_iter().zip(gone) {
                apply_kind(&mut a, id, KindUpdate::Deleted(role(name)));
                assert_eq!((a.resources.rows.len(), selected(&a)), (left, uid(kept)));
            }
        }
    }

    #[test]
    fn requests_that_look_the_same_stay_apart() {
        let csr = |name: &str| -> k8s_openapi::api::certificates::v1::CertificateSigningRequest {
            let value = serde_json::json!({"metadata": {"name": name, "uid": format!("uid of {name}")},
                "spec": {"request": "", "signerName": "s"}});
            serde_json::from_value(value).unwrap()
        };
        let send = |a: &mut App, update| {
            let id = a.reports.id;
            apply_reports(a, id, ReportUpdate::Csrs(Box::new(update)));
            refresh_reports(a);
        };
        let selected = |a: &App| match &a.certificates[a.selected] {
            crate::cert_report::CertRow::Csr(row) => row.uid.clone(),
            _ => None,
        };
        for kept in LOOKALIKES {
            let mut a = on_drain();
            for _ in 0..4 {
                press(&mut a, KeyCode::Right);
            }
            apply_loaded(&mut a, loaded_with(None));
            let id = a.reports.id;
            let none = ReportUpdate::Certificates(Box::new(KindUpdate::Listed(vec![])));
            apply_reports(&mut a, id, none);
            send(&mut a, KindUpdate::Listed(LOOKALIKES.map(csr).into()));
            let uid = Some(format!("uid of {kept}"));
            while selected(&a) != uid {
                press(&mut a, KeyCode::Char('j'));
            }
            let gone = LOOKALIKES.into_iter().filter(|n| *n != kept);
            for (left, name) in [2, 1].into_iter().zip(gone) {
                send(&mut a, KindUpdate::Deleted(csr(name)));
                assert_eq!((a.certificates.len(), selected(&a)), (left, uid.clone()));
            }
        }
    }

    #[test]
    fn a_failed_watch_keeps_the_rows_and_the_next_list_clears_the_error() {
        let mut a = resources();
        a.resources.id = 1;
        apply_kind(&mut a, 1, KindUpdate::Failed(denied()));
        assert_eq!(
            (a.resources.rows.len(), a.resources.error.is_some()),
            (3, true)
        );
        apply_kind(&mut a, 1, KindUpdate::Listed(vec![table_row("lab", "x")]));
        assert_eq!(
            (row_names(&a), a.resources.error.is_none()),
            (vec!["x"], true)
        );
    }

    #[test]
    fn a_kind_change_starts_clean_but_the_request_id_only_grows() {
        let mut a = resources();
        a.resources.id = 4;
        a.resources.listed = true;
        a.resources.error = Some(denied());
        a.resources.row_filter = "web".into();
        press(&mut a, KeyCode::Right);
        let r = &a.resources;
        assert_eq!(r.kind, KindId::StatefulSet);
        assert_eq!(
            (r.rows.len(), r.listed, r.error.is_none()),
            (0, false, true)
        );
        assert_eq!(r.row_filter, "");
        let request = a.kind_request.take().unwrap();
        assert_eq!((request.id, request.kind), (5, KindId::StatefulSet));
    }

    #[test]
    fn every_entry_to_resources_and_a_namespace_pick_request_the_kind_again() {
        let mut a = namespaces_from_pods(app());
        go_to(&mut a, Tab::Resources);
        assert_eq!(a.kind_request.take().map(|r| r.id), Some(1));
        go_to(&mut a, Tab::Pods);
        a.scope = Some("lab".into());
        go_to(&mut a, Tab::Resources);
        let request = a.kind_request.take().unwrap();
        assert_eq!((request.id, request.namespace.as_deref()), (2, Some("lab")));
        a.pods.push(pod("lab", "a"));
        press(&mut a, KeyCode::Char('n'));
        press(&mut a, KeyCode::Char('k'));
        press(&mut a, KeyCode::Enter);
        let request = a.kind_request.take().unwrap();
        assert_eq!((request.id, request.namespace), (3, None));
    }

    #[test]
    fn a_new_request_closes_the_detail_popup_of_a_row_that_is_gone() {
        let mut a = resources();
        a.detail = true;
        request_kind(&mut a);
        assert!(!a.detail);
    }

    #[test]
    fn a_standing_error_survives_updates_until_the_next_list() {
        let mut a = resources();
        a.resources.id = 1;
        apply_kind(&mut a, 1, KindUpdate::Failed(denied()));
        apply_kind(&mut a, 1, KindUpdate::Applied(table_row("lab", "x")));
        assert!(a.resources.error.is_some());
        apply_kind(&mut a, 1, KindUpdate::Listed(vec![]));
        assert!(a.resources.error.is_none());
    }

    fn connected(mut a: App) -> App {
        a.overview = Some(Overview {
            context: String::new(),
            server: String::new(),
            k8s_version: String::new(),
            counts: Default::default(),
            namespaces: Ok(vec![]),
            created: None,
            certs: vec![],
        });
        a
    }

    // The namespaces cannot be listed, so the picker takes them from the pods.
    fn namespaces_from_pods(a: App) -> App {
        let mut a = connected(a);
        a.overview.as_mut().unwrap().namespaces = Err(ApiFailure::Denied);
        a
    }

    fn failure(kind: ApiFailure) -> Failure {
        Failure {
            kind,
            text: "boom".into(),
        }
    }

    const FAILURES: [fn() -> ApiFailure; 4] = [
        || ApiFailure::Denied,
        || ApiFailure::NotFound,
        || ApiFailure::LoginExpired,
        || ApiFailure::Unreachable,
    ];

    #[test]
    fn kind_state_tells_loading_empty_ready_and_each_failure() {
        let mut a = app();
        assert!(kind_state(&a.resources).is_none());
        a.resources.listed = true;
        assert!(matches!(kind_state(&a.resources), Some(KindLoaded::Ready(r)) if r.is_empty()));
        a.resources.rows.push(table_row("lab", "x"));
        assert!(matches!(kind_state(&a.resources), Some(KindLoaded::Ready(r)) if r.len() == 1));
        fn state(a: &mut App, kind: ApiFailure) -> Option<KindLoaded<&[TableRow]>> {
            a.resources.error = Some(failure(kind));
            kind_state(&a.resources)
        }
        assert!(matches!(
            state(&mut a, ApiFailure::LoginExpired),
            Some(KindLoaded::LoginExpired)
        ));
        assert!(matches!(
            state(&mut a, ApiFailure::NotFound),
            Some(KindLoaded::NotInstalled)
        ));
        assert!(matches!(
            state(&mut a, ApiFailure::Denied),
            Some(KindLoaded::Denied { verb, resource }) if (verb.as_str(), resource.as_str()) == ("list", "deployments")
        ));
        assert!(matches!(
            state(&mut a, ApiFailure::Unreachable),
            Some(KindLoaded::Failed(text)) if text == "boom"
        ));
    }

    #[test]
    fn r_asks_again_on_every_failure_and_on_nothing_else() {
        for kind in FAILURES {
            let mut a = connected(resources());
            a.resources.id = 4;
            a.resources.error = Some(failure(kind()));
            press(&mut a, KeyCode::Char('r'));
            let request = a.kind_request.take();
            // Only a new connection has another token.
            if kind() == ApiFailure::LoginExpired {
                assert!(a.login_request && request.is_none());
                continue;
            }
            assert_eq!(request.map(|r| r.id), Some(5), "{:?}", kind());
            assert!(a.resources.error.is_none() && !a.resources.retry_pending);
        }
        let mut a = connected(resources());
        a.resources.listed = true;
        press(&mut a, KeyCode::Char('r'));
        assert!(a.kind_request.is_none(), "ready");
        a.resources.listed = false;
        press(&mut a, KeyCode::Char('r'));
        assert!(a.kind_request.is_none(), "loading");
    }

    #[test]
    fn the_filter_prompt_opens_only_where_resources_has_a_table_and_esc_clears_a_kept_filter() {
        for kind in FAILURES {
            let mut a = connected(resources());
            press(&mut a, KeyCode::Char('/'));
            press(&mut a, KeyCode::Char('w'));
            press(&mut a, KeyCode::Enter);
            let id = a.resources.id;
            apply_kind(&mut a, id, KindUpdate::Failed(failure(kind())));
            press(&mut a, KeyCode::Char('/'));
            assert!(!a.typing, "{:?}", kind());
            assert_eq!(a.resources.row_filter, "w", "{:?}", kind());
            press(&mut a, KeyCode::Esc);
            assert_eq!(a.resources.row_filter, "", "{:?}", kind());
            press(&mut a, KeyCode::Char('/'));
            assert!(!a.typing, "{:?} without a filter", kind());
            press(&mut a, KeyCode::Char('r'));
            if kind() == ApiFailure::LoginExpired {
                assert!(a.login_request, "r is a key");
                continue;
            }
            assert!(a.kind_request.is_some(), "{:?}: r is a key", kind());
            press(&mut a, KeyCode::Char('/'));
            assert!(a.typing, "{:?}: loading again", kind());
        }
        let opens = |why: &str, listed: bool, rows, error| {
            let mut a = connected(resources());
            (a.resources.listed, a.resources.rows) = (listed, rows);
            a.resources.error = error;
            press(&mut a, KeyCode::Char('/'));
            assert!(a.typing, "{why}");
        };
        let rows = || vec![table_row("lab", "web")];
        opens("loading", false, vec![], None);
        opens("empty", true, vec![], None);
        opens("listed", true, rows(), None);
        let unreadable = Some(failure(ApiFailure::Unreadable));
        opens("one object unreadable", true, rows(), unreadable);
    }

    // Three listed rows with the second selected, then the watch fails.
    fn failed_after_list(id: KindId, kind: ApiFailure) -> App {
        let mut a = connected(resources());
        a.resources.kind = id;
        let rows = ["a", "b", "c"].map(|name| table_row("lab", name)).to_vec();
        let watch = a.resources.id;
        apply_kind(&mut a, watch, KindUpdate::Listed(rows));
        a.selected = 1;
        apply_kind(&mut a, watch, KindUpdate::Failed(failure(kind)));
        a
    }

    fn open_views(a: &App) -> (bool, bool, bool) {
        (a.describe.is_some(), a.yaml.is_some(), a.detail)
    }

    #[test]
    fn row_keys_do_nothing_while_a_failure_stands_in_place_of_the_table() {
        let keys = [
            KeyCode::Char('d'),
            KeyCode::Char('y'),
            KeyCode::Enter,
            KeyCode::Char('j'),
            KeyCode::Down,
            KeyCode::Char('k'),
            KeyCode::Up,
            KeyCode::Char('g'),
            KeyCode::Char('G'),
        ];
        for kind in FAILURES {
            for id in [KindId::Deployment, KindId::StorageClass, KindId::Event] {
                for key in keys {
                    let mut a = failed_after_list(id, kind());
                    press(&mut a, key);
                    let why = format!("{:?} {id:?} {key:?}", kind());
                    assert_eq!(open_views(&a), (false, false, false), "{why}");
                    assert_eq!(a.selected, 1, "{why}");
                }
            }
            let mut a = failed_after_list(KindId::Deployment, kind());
            a.typing = true;
            press(&mut a, KeyCode::Down);
            assert_eq!(a.selected, 1, "{:?}: a prompt still open", kind());
            a.typing = false;
            let rows = ["0", "a", "b"].map(|name| table_row("lab", name)).to_vec();
            let watch = a.resources.id;
            apply_kind(&mut a, watch, KindUpdate::Listed(rows));
            assert_eq!(a.selected, 2, "{:?}: b is still selected", kind());
            press(&mut a, KeyCode::Char('d'));
            assert_eq!(open_views(&a), (true, false, false), "{:?}: back", kind());
        }
    }

    fn named_rows(names: &[&str]) -> KindUpdate<TableRow> {
        KindUpdate::Listed(names.iter().map(|n| table_row("lab", n)).collect())
    }

    fn list(a: &mut App, names: &[&str]) {
        let id = a.resources.id;
        apply_kind(a, id, named_rows(names));
    }

    fn fail_kind(a: &mut App) {
        let id = a.resources.id;
        apply_kind(a, id, KindUpdate::Failed(failure(ApiFailure::Unreachable)));
    }

    fn selected_row(a: &App) -> &str {
        &visible_rows(&a.resources)[a.selected].name
    }

    type Named = (&'static str, fn(&mut App));

    const RETRIES: [Named; 2] = [
        ("r", |a| press(a, KeyCode::Char('r'))),
        ("timer", |a| {
            let id = a.resources.id;
            retry_kind(a, id);
        }),
    ];

    // `b` of `a b c` is selected, the list failed, and it is asked for again.
    fn retried(id: KindId, retry: fn(&mut App)) -> App {
        let mut a = failed_after_list(id, ApiFailure::Unreachable);
        retry(&mut a);
        assert!(a.kind_request.take().is_some() && a.resources.rows.is_empty());
        a
    }

    #[test]
    fn a_retry_selects_the_same_row_again() {
        for (why, retry) in RETRIES {
            for id in [KindId::Deployment, KindId::Event] {
                let mut a = retried(id, retry);
                list(&mut a, &["0", "a", "b", "c"]);
                assert_eq!(selected_row(&a), "b", "{why} {id:?}");
            }

            let mut a = retried(KindId::Deployment, retry);
            apply_pods(&mut a, KindUpdate::Listed(vec![]));
            apply_nodes(&mut a, KindUpdate::Listed(vec![]));
            refresh_problems(&mut a, Timestamp::UNIX_EPOCH);
            list(&mut a, &["0", "a", "b", "c"]);
            assert_eq!(selected_row(&a), "b", "{why}: after other updates");

            let mut a = retried(KindId::Deployment, retry);
            fail_kind(&mut a);
            retry(&mut a);
            list(&mut a, &["0", "a", "b", "c"]);
            assert_eq!(selected_row(&a), "b", "{why}: the second retry");
        }
    }

    #[test]
    fn a_retry_starts_at_the_first_row_when_the_selected_one_is_gone() {
        for (why, retry) in RETRIES {
            let mut a = retried(KindId::Deployment, retry);
            list(&mut a, &["0", "a", "c"]);
            assert_eq!(selected_row(&a), "0", "{why}");
            list(&mut a, &["0", "a", "b", "c"]);
            assert_eq!(selected_row(&a), "0", "{why}: it came back too late");

            let mut a = retried(KindId::Event, retry);
            list(&mut a, &["0", "a", "c"]);
            assert_eq!(selected_row(&a), "c", "{why}: events open at the newest");

            let mut a = retried(KindId::Deployment, retry);
            list(&mut a, &[]);
            assert_eq!(a.selected, 0, "{why}: an empty list");
        }
    }

    #[test]
    fn a_retry_under_an_open_view_comes_back_to_its_row() {
        let open = || {
            let mut a = connected(resources());
            list(&mut a, &["a", "b", "c"]);
            a.selected = 1;
            press(&mut a, KeyCode::Char('d'));
            assert!(a.describe.is_some());
            a
        };
        let timer = RETRIES[1].1;
        let mut a = open();
        fail_kind(&mut a);
        timer(&mut a);
        list(&mut a, &["0", "a", "b", "c"]);
        press(&mut a, KeyCode::Esc);
        assert_eq!(selected_row(&a), "b");

        let mut a = open();
        fail_kind(&mut a);
        timer(&mut a);
        press(&mut a, KeyCode::Esc);
        list(&mut a, &["0", "a", "b", "c"]);
        assert_eq!(selected_row(&a), "b", "closed before the answer");

        let mut a = open();
        list(&mut a, &["a", "c"]);
        fail_kind(&mut a);
        timer(&mut a);
        list(&mut a, &["0", "a", "b", "c"]);
        press(&mut a, KeyCode::Esc);
        assert_eq!(selected_row(&a), "b", "it was gone before the failure");
    }

    #[test]
    fn what_the_user_does_while_a_retry_loads_forgets_the_row() {
        let do_it: [Named; 13] = [
            ("another kind and back", |a| {
                press(a, KeyCode::Right);
                press(a, KeyCode::Left);
            }),
            ("another group and back", |a| {
                shift(a, KeyCode::Right);
                shift(a, KeyCode::Left);
            }),
            ("another tab and back", |a| {
                press(a, KeyCode::Char('3'));
                press(a, KeyCode::Char('6'));
            }),
            ("a namespace", |a| {
                press(a, KeyCode::Char('n'));
                press(a, KeyCode::Enter);
            }),
            ("a filter", |a| {
                press(a, KeyCode::Char('/'));
                press(a, KeyCode::Char('b'));
                press(a, KeyCode::Backspace);
                press(a, KeyCode::Enter);
            }),
            ("an arrow in the filter prompt", |a| {
                press(a, KeyCode::Char('/'));
                press(a, KeyCode::Up);
                press(a, KeyCode::Enter);
            }),
            ("j", |a| press(a, KeyCode::Char('j'))),
            ("k", |a| press(a, KeyCode::Char('k'))),
            ("g", |a| press(a, KeyCode::Char('g'))),
            ("G", |a| press(a, KeyCode::Char('G'))),
            ("down", |a| press(a, KeyCode::Down)),
            ("up", |a| press(a, KeyCode::Up)),
            ("another context", |a| {
                reset_for_context(a, "other".into());
                *a = connected(std::mem::replace(a, app()));
                resume_view(a);
            }),
        ];
        for (retry_by, retry) in RETRIES {
            for (why, act) in do_it {
                let mut a = retried(KindId::Deployment, retry);
                act(&mut a);
                list(&mut a, &["0", "a", "b", "c"]);
                assert_eq!(selected_row(&a), "0", "{retry_by}: {why}");
            }
        }
    }

    #[test]
    fn esc_on_a_kept_filter_while_a_retry_loads_forgets_the_row() {
        for (why, retry) in RETRIES {
            let mut a = failed_after_list(KindId::Deployment, ApiFailure::Unreachable);
            (a.resources.row_filter, a.selected) = ("b".into(), 0);
            retry(&mut a);
            list(&mut a, &["0b", "a", "b"]);
            assert_eq!(selected_row(&a), "b", "{why}: the filter stays");

            fail_kind(&mut a);
            retry(&mut a);
            press(&mut a, KeyCode::Esc);
            list(&mut a, &["0b", "a", "b"]);
            assert_eq!(selected_row(&a), "0b", "{why}");
        }
    }

    #[test]
    fn a_filter_changed_on_a_failure_forgets_the_row() {
        let ways: [Named; 2] = [
            ("esc on a kept filter", |a| press(a, KeyCode::Esc)),
            ("text in an open prompt", |a| {
                a.typing = true;
                press(a, KeyCode::Backspace);
                press(a, KeyCode::Enter);
            }),
        ];
        for (retry_by, retry) in RETRIES {
            for (why, change) in ways {
                for (id, want) in [(KindId::Deployment, "0"), (KindId::Event, "c")] {
                    let mut a = failed_after_list(id, ApiFailure::Unreachable);
                    (a.resources.row_filter, a.selected) = ("b".into(), 0);
                    change(&mut a);
                    retry(&mut a);
                    list(&mut a, &["0", "a", "b", "c"]);
                    assert_eq!(selected_row(&a), want, "{retry_by}: {why} {id:?}");
                }
            }
        }
        let mut a = failed_after_list(KindId::Event, ApiFailure::Unreachable);
        a.resources.row_filter = "b".into();
        press(&mut a, KeyCode::Esc);
        list(&mut a, &["0", "a", "b", "c"]);
        assert_eq!(selected_row(&a), "c", "the same watch lists again");
    }

    #[test]
    fn a_late_list_of_resources_does_not_move_the_selection_of_another_tab() {
        let mut a = retried(KindId::Deployment, RETRIES[0].1);
        press(&mut a, KeyCode::Char('3'));
        a.pods = ["a", "b", "c"].map(|name| pod("lab", name)).into();
        a.selected = 2;
        list(&mut a, &["a", "b"]);
        assert_eq!((a.selected, a.lost_row.is_none()), (2, true));
    }

    #[test]
    fn keys_that_do_nothing_on_a_failure_do_not_forget_the_row() {
        let mut a = retried(KindId::Deployment, RETRIES[0].1);
        fail_kind(&mut a);
        for key in ['j', 'k', 'g', 'G'] {
            press(&mut a, KeyCode::Char(key));
        }
        press(&mut a, KeyCode::Char('r'));
        list(&mut a, &["0", "a", "b"]);
        assert_eq!(selected_row(&a), "b");
    }

    #[test]
    fn row_keys_work_after_one_unreadable_object() {
        for (id, key, open) in [
            (KindId::Deployment, KeyCode::Char('d'), (true, false, false)),
            (KindId::Deployment, KeyCode::Char('y'), (false, true, false)),
            (KindId::Deployment, KeyCode::Enter, (true, false, false)),
            (KindId::Event, KeyCode::Enter, (false, false, true)),
        ] {
            let mut a = failed_after_list(id, ApiFailure::Unreadable);
            press(&mut a, key);
            assert_eq!(open_views(&a), open, "{id:?} {key:?}");
        }
        for (key, at) in [
            (KeyCode::Char('j'), 2),
            (KeyCode::Down, 2),
            (KeyCode::Char('k'), 0),
            (KeyCode::Up, 0),
            (KeyCode::Char('g'), 0),
            (KeyCode::Char('G'), 2),
        ] {
            let mut a = failed_after_list(KindId::Deployment, ApiFailure::Unreadable);
            press(&mut a, key);
            assert_eq!(a.selected, at, "{key:?}");
        }
    }

    // The error of Resources outlives a change of tab.
    #[test]
    fn a_failed_kind_does_not_stop_the_arrows_in_the_filter_of_another_tab() {
        let mut a = failed_after_list(KindId::Deployment, ApiFailure::Denied);
        go_to(&mut a, Tab::Pods);
        a.pods = vec![pod("lab", "a"), pod("lab", "b")];
        press(&mut a, KeyCode::Char('/'));
        press(&mut a, KeyCode::Down);
        assert_eq!(a.selected, 1);
    }

    #[test]
    fn an_unreadable_object_keeps_the_table_and_r_asks_for_a_new_list_beside_the_watch() {
        let mut a = connected(resources());
        a.resources.id = 4;
        let rows = vec![table_row("lab", "a"), table_row("lab", "b")];
        apply_kind(&mut a, 4, KindUpdate::Listed(rows));
        let unreadable = || KindUpdate::Failed(failure(ApiFailure::Unreadable));
        assert!(!apply_kind(&mut a, 4, unreadable()), "no timer");
        assert!(!a.resources.retry_pending);
        press(&mut a, KeyCode::Char('r'));
        assert!(std::mem::take(&mut a.relist));
        assert!(a.kind_request.is_none() && a.resources.id == 4);
        apply_kind(&mut a, 4, KindUpdate::Applied(table_row("lab", "c")));
        assert!(matches!(kind_state(&a.resources), Some(KindLoaded::Ready(r)) if r.len() == 3));
        assert!(a.resources.error.is_some(), "a change does not end it");
        a.tab = Tab::Pods;
        press(&mut a, KeyCode::Char('r'));
        assert!(!a.relist, "another tab does not read this list");
        a.tab = Tab::Resources;
        apply_kind(&mut a, 4, KindUpdate::Listed(vec![]));
        press(&mut a, KeyCode::Char('r'));
        assert!(!a.relist, "cleared by the list");
        apply_kind(&mut a, 4, unreadable());
        press(&mut a, KeyCode::Right);
        assert!(a.resources.error.is_none(), "another kind starts clean");
    }

    #[test]
    fn a_healing_failure_asks_for_one_timer_and_a_new_request_frees_it() {
        let mut a = resources();
        a.resources.id = 1;
        let fail = |a: &mut App, kind| apply_kind(a, 1, KindUpdate::Failed(failure(kind)));
        assert!(!fail(&mut a, ApiFailure::Denied));
        assert!(!fail(&mut a, ApiFailure::NotFound));
        assert!(fail(&mut a, ApiFailure::LoginExpired));
        assert!(
            !fail(&mut a, ApiFailure::Unreachable),
            "one timer at a time"
        );
        assert!(!apply_kind(
            &mut a,
            9,
            KindUpdate::Failed(failure(ApiFailure::Unreachable))
        ));
        request_kind(&mut a);
        assert!(!a.resources.retry_pending);
        assert!(apply_kind(
            &mut a,
            2,
            KindUpdate::Failed(failure(ApiFailure::Other("x".into())))
        ));
    }

    #[test]
    fn a_list_queued_behind_the_failure_does_not_cancel_the_retry() {
        let mut a = resources();
        a.resources.id = 1;
        assert!(apply_kind(
            &mut a,
            1,
            KindUpdate::Failed(failure(ApiFailure::Unreachable))
        ));
        apply_kind(&mut a, 1, KindUpdate::Listed(vec![]));
        retry_kind(&mut a, 1);
        assert_eq!(a.kind_request.take().map(|r| r.id), Some(2));
        assert!(!a.resources.retry_pending);
    }

    #[test]
    fn the_timer_does_nothing_once_the_user_left_the_resources_tab() {
        let mut a = resources();
        a.resources.id = 3;
        a.resources.error = Some(failure(ApiFailure::Unreachable));
        a.resources.retry_pending = true;
        a.tab = Tab::Pods;
        retry_kind(&mut a, 3);
        assert!(a.kind_request.is_none() && a.resources.error.is_some());
    }

    #[test]
    fn the_timer_re_requests_only_the_current_request_that_still_fails() {
        let mut a = resources();
        a.resources.id = 3;
        retry_kind(&mut a, 3);
        assert!(a.kind_request.is_none(), "no timer was running");
        a.resources.error = Some(failure(ApiFailure::Unreachable));
        a.resources.retry_pending = true;
        retry_kind(&mut a, 2);
        assert!(a.kind_request.is_none(), "a stale timer");
        retry_kind(&mut a, 3);
        assert_eq!(a.kind_request.take().map(|r| r.id), Some(4));
    }

    fn subject_of(a: &App) -> Option<Subject> {
        a.describe_request.as_ref().map(|r| r.subject.clone())
    }

    #[test]
    fn d_and_enter_open_describe_and_y_opens_yaml_for_the_selected_row() {
        for key in [KeyCode::Char('d'), KeyCode::Enter] {
            let mut a = connected(resources());
            a.selected = 1;
            press(&mut a, key);
            let want = Subject::Kind {
                kind: KindId::Deployment,
                namespace: Some("lab".into()),
                name: "web".into(),
            };
            assert_eq!(subject_of(&a), Some(want));
            assert!(a.describe.is_some() && a.yaml.is_none());
            assert_eq!(
                a.describe.as_ref().map(|v| v.subject.command()),
                Some("kubectl describe deployment web -n lab".into())
            );
        }
        let mut a = connected(resources());
        a.selected = 2;
        press(&mut a, KeyCode::Char('y'));
        let view = a.yaml.as_ref().unwrap();
        assert_eq!(
            view.subject.yaml_command(),
            "kubectl get deployment web-2 -n shop -o yaml"
        );
        assert!(a.describe.is_none() && a.yaml_request.is_some());
    }

    #[test]
    fn d_and_y_on_every_other_namespaced_kind_name_kubectl_describe_and_get() {
        let kinds = [
            (KindId::Job, "job", "Job"),
            (KindId::CronJob, "cronjob", "CronJob"),
            (KindId::Ingress, "ingress", "Ingress"),
            (KindId::NetworkPolicy, "networkpolicy", "NetworkPolicy"),
            (KindId::ConfigMap, "configmap", "ConfigMap"),
            (KindId::Gateway, "gateway", "Gateway"),
            (KindId::HttpRoute, "httproute", "HTTPRoute"),
            (
                KindId::Hpa,
                "horizontalpodautoscaler",
                "HorizontalPodAutoscaler",
            ),
            (
                KindId::Pvc,
                "persistentvolumeclaim",
                "PersistentVolumeClaim",
            ),
        ];
        for (kind, noun, api) in kinds {
            let mut a = connected(resources());
            a.resources.kind = kind;
            a.selected = 1;
            press(&mut a, KeyCode::Char('d'));
            let subject = a.describe.as_ref().map(|v| v.subject.clone()).unwrap();
            assert_eq!(
                subject.command(),
                format!("kubectl describe {noun} web -n lab")
            );
            assert_eq!(
                subject.yaml_command(),
                format!("kubectl get {noun} web -n lab -o yaml")
            );
            assert_eq!(
                subject.event_selector(""),
                format!("involvedObject.kind={api},involvedObject.name=web")
            );
        }
    }

    #[test]
    fn a_cluster_wide_kind_has_yaml_only_and_ignores_the_namespace_pick() {
        for (kind, noun, title) in [
            (
                KindId::IngressClass,
                "ingressclass",
                "IngressClass · standard",
            ),
            (
                KindId::Pv,
                "persistentvolume",
                "PersistentVolume · standard",
            ),
            (
                KindId::StorageClass,
                "storageclass",
                "StorageClass · standard",
            ),
        ] {
            let mut a = connected(resources());
            a.scope = Some("shop".into());
            resources::select_kind(&mut a, kind);
            assert_eq!(a.kind_request.take().map(|r| r.namespace), Some(None));
            let id = a.resources.id;
            let row = TableRow {
                name: "standard".into(),
                suffix: " (default)",
                ..TableRow::default()
            };
            apply_kind(&mut a, id, KindUpdate::Listed(vec![row]));
            for key in [KeyCode::Char('d'), KeyCode::Char('n')] {
                press(&mut a, key);
                assert!(a.describe.is_none() && !a.detail && a.picker.is_none());
                assert!(a.yaml.is_none());
            }
            press(&mut a, KeyCode::Enter);
            assert!(
                a.yaml.is_some() && a.describe.is_none(),
                "no describe: YAML"
            );
            press(&mut a, KeyCode::Esc);
            press(&mut a, KeyCode::Char('y'));
            let subject = a.yaml.as_ref().map(|v| v.subject.clone()).unwrap();
            assert_eq!(subject.title(), title);
            assert_eq!(
                subject.yaml_command(),
                format!("kubectl get {noun} standard -o yaml")
            );
        }
    }

    #[test]
    fn a_gateway_class_is_described_without_a_namespace_whatever_is_picked() {
        let mut a = connected(resources());
        a.scope = Some("shop".into());
        resources::select_kind(&mut a, KindId::GatewayClass);
        assert_eq!(a.kind_request.take().map(|r| r.namespace), Some(None));
        let row = TableRow {
            name: "main".into(),
            ..TableRow::default()
        };
        let id = a.resources.id;
        apply_kind(&mut a, id, KindUpdate::Listed(vec![row]));
        press(&mut a, KeyCode::Char('n'));
        assert!(a.picker.is_none());
        for key in [KeyCode::Char('d'), KeyCode::Enter] {
            press(&mut a, key);
            let subject = a.describe.as_ref().map(|v| v.subject.clone()).unwrap();
            assert_eq!(subject.title(), "GatewayClass · main");
            assert_eq!(subject.command(), "kubectl describe gatewayclass main");
            assert_eq!(subject.event_namespace(), "default");
            press(&mut a, KeyCode::Esc);
        }
        press(&mut a, KeyCode::Char('y'));
        let subject = a.yaml.as_ref().map(|v| v.subject.clone()).unwrap();
        assert_eq!(
            subject.yaml_command(),
            "kubectl get gatewayclass main -o yaml"
        );
    }

    #[test]
    fn the_access_kinds_open_nothing_but_can_be_scoped() {
        for kind in [KindId::ServiceAccount, KindId::Role, KindId::RoleBinding] {
            let mut a = connected(resources());
            a.resources.kind = kind;
            for key in [KeyCode::Enter, KeyCode::Char('d'), KeyCode::Char('y')] {
                press(&mut a, key);
                assert!(a.describe.is_none() && a.yaml.is_none() && !a.detail);
            }
            press(&mut a, KeyCode::Char('n'));
            assert!(a.picker.is_some());
        }
    }

    #[test]
    fn the_cluster_wide_access_kinds_open_nothing_and_ignore_the_namespace_pick() {
        for kind in [KindId::ClusterRole, KindId::ClusterRoleBinding] {
            let mut a = connected(resources());
            a.scope = Some("shop".into());
            resources::select_kind(&mut a, kind);
            assert_eq!(a.kind_request.take().map(|r| r.namespace), Some(None));
            a.resources.rows = connected(resources()).resources.rows;
            a.selected = 0;
            for key in ['\n', 'd', 'y', 'n'] {
                let code = if key == '\n' {
                    KeyCode::Enter
                } else {
                    KeyCode::Char(key)
                };
                press(&mut a, code);
                assert!(a.describe.is_none() && a.yaml.is_none() && !a.detail);
                assert!(a.picker.is_none());
            }
        }
    }

    #[test]
    fn a_namespaced_row_without_a_namespace_opens_nothing() {
        let mut a = connected(resources());
        a.selected = 0;
        a.resources.rows[0].namespace = None;
        press(&mut a, KeyCode::Char('d'));
        press(&mut a, KeyCode::Char('y'));
        assert!(a.describe.is_none() && a.yaml.is_none());
    }

    #[test]
    fn the_events_of_a_row_are_found_by_kind_and_name_in_its_namespace() {
        let subject = Subject::Kind {
            kind: KindId::StatefulSet,
            namespace: Some("lab".into()),
            name: "db".into(),
        };
        assert_eq!(
            subject.event_selector(""),
            "involvedObject.kind=StatefulSet,involvedObject.name=db"
        );
        assert_eq!(subject.event_namespace(), "lab");
        assert_eq!(subject.title(), "StatefulSet · lab/db");
    }

    #[test]
    fn an_access_name_cannot_add_a_command_or_an_option_to_the_dollar_line() {
        for (kind, noun, namespace) in [
            (KindId::Role, "role", Some("lab")),
            (KindId::RoleBinding, "rolebinding", Some("lab")),
            (KindId::ClusterRole, "clusterrole", None),
            (KindId::ClusterRoleBinding, "clusterrolebinding", None),
        ] {
            let subject = |name: &str| Subject::Kind {
                kind,
                namespace: namespace.map(str::to_owned),
                name: name.into(),
            };
            let scope = namespace.map_or_else(String::new, |ns| format!(" -n {ns}"));
            for (name, word) in [
                ("pod-reader", "pod-reader"),
                ("system:node", "system:node"),
                ("a; echo b", "'a; echo b'"),
            ] {
                assert_eq!(
                    subject(name).yaml_command(),
                    format!("kubectl get {noun} {word}{scope} -o yaml")
                );
                assert_eq!(
                    subject(name).command(),
                    format!("kubectl describe {noun} {word}{scope}")
                );
            }
            assert_eq!(
                subject("--server=x").yaml_command(),
                format!("kubectl get {noun}{scope} -o yaml -- --server=x")
            );
            assert_eq!(
                subject("--server=x").command(),
                format!("kubectl describe {noun}{scope} -- --server=x")
            );
        }
    }

    #[test]
    fn a_row_without_a_name_opens_nothing_and_events_of_a_recreated_object_are_dropped() {
        let mut a = connected(resources());
        a.selected = 0;
        a.resources.rows[0].name.clear();
        press(&mut a, KeyCode::Char('d'));
        assert!(a.describe.is_none());

        let event = |reason: &str, uid: Option<&str>| -> Event {
            let mut e = Event {
                reason: Some(reason.into()),
                ..Event::default()
            };
            e.involved_object.uid = uid.map(Into::into);
            e
        };
        let events = [
            event("old", Some("u1")),
            event("mine", Some("u2")),
            event("nouid", None),
        ];
        let kept = |uid: Option<&str>| -> Vec<String> {
            let uid = uid.map(String::from);
            describe::own_events(&events, uid.as_ref())
                .into_iter()
                .filter_map(|e| e.reason)
                .collect()
        };
        assert_eq!(kept(Some("u2")), ["mine", "nouid"]);
        assert_eq!(kept(None), ["old", "mine", "nouid"]);
    }

    #[test]
    fn nothing_opens_from_an_empty_table() {
        let mut a = connected(resources());
        a.resources.rows.clear();
        for key in [KeyCode::Char('d'), KeyCode::Char('y'), KeyCode::Enter] {
            press(&mut a, key);
        }
        assert!(a.describe.is_none() && a.yaml.is_none());
    }

    #[test]
    fn esc_closes_the_view_and_the_same_row_stays_selected_under_a_filter() {
        let mut a = connected(resources());
        (a.resources.row_filter, a.selected) = ("web".into(), 1);
        press(&mut a, KeyCode::Char('d'));
        assert_eq!(
            subject_of(&a).map(|s| s.title()),
            Some("Deployment · shop/web-2".into())
        );
        press(&mut a, KeyCode::Esc);
        assert!(a.describe.is_none());
        assert_eq!((a.selected, a.resources.row_filter.as_str()), (1, "web"));
    }

    #[test]
    fn a_namespace_pick_on_the_pods_tab_asks_for_no_kind() {
        let mut a = app();
        a.tab = Tab::Pods;
        press(&mut a, KeyCode::Char('n'));
        press(&mut a, KeyCode::Enter);
        assert!(a.kind_request.is_none());
    }
}
