mod app;
mod certs;
mod k8s;
mod rules;
mod theme;
mod ui;

use std::cell::RefCell;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use k8s_openapi::api::core::v1::{Event as CoreEvent, Node, Pod};
use k8s_openapi::jiff::Timestamp;
use kube::Api;
use kube::runtime::watcher;
use tokio::runtime::Runtime;
use tokio::sync::mpsc as async_mpsc;
use tokio::task::JoinHandle;

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event};
use ratatui::crossterm::terminal::disable_raw_mode;

use crate::app::{
    App, LogEvent, LogRequest, RETRY_SECONDS, apply_events, apply_load_failure, apply_loaded,
    apply_log, apply_nodes, apply_pods, handle_key, refresh_problems, wake_in, wants_retry,
};
use crate::k8s::{
    Cluster, Failure, KindUpdate, Loaded, LogBuffer, Signal, connect, load, pod_api, slim,
    slim_event, slim_node, stream_logs, strip_control, watch_kind,
};
use crate::rules::PROBE_EVENTS;
use crate::theme::{Flavour, read_saved, saved_theme_path, theme, truecolor, write_saved};

const USAGE: &str = "\
k8rs - a read-only Kubernetes terminal UI

Usage: k8rs [OPTIONS]

Options:
      --context <NAME>  kubeconfig context to use (default: current-context)
      --theme <NAME>    latte, frappe, macchiato or mocha; remembered for next time
                        (default: mocha)
  -h, --help            Print help
  -V, --version         Print version";

#[derive(Debug, PartialEq)]
struct Options {
    flavour: Option<Flavour>,
    context: Option<String>,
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
            ("--theme" | "--context", None) => {
                return Command::Invalid(format!("{arg} needs a name"));
            }
            _ => return Command::Invalid(format!("unknown argument '{arg}'")),
        }
    }
    Command::Run(options)
}

const RETRY_EVERY: Duration = Duration::from_secs(RETRY_SECONDS);
// Updates a watcher may queue before the event loop catches up.
const WATCH_BUFFER: usize = 64;

enum Msg {
    Terminal(Event),
    Nodes(Box<KindUpdate<Node>>),
    Pods(Box<KindUpdate<Pod>>),
    Events(Box<KindUpdate<CoreEvent>>),
    Loaded(Box<Result<Loaded, Failure>>),
    LogSignal(u64, Signal),
    LogEnd(u64, Box<Result<(), Failure>>),
    Retry,
}

struct Session {
    runtime: Runtime,
    cluster: Arc<Cluster>,
    tx: mpsc::Sender<Msg>,
    log_task: RefCell<Option<LogTask>>,
}

// The one running log read: aborting it drops the connection.
struct LogTask {
    id: u64,
    handle: JoinHandle<()>,
    sink: Arc<Mutex<LogBuffer>>,
}

// The load runs off the event loop, so a dead API server shows its screen at once.
fn begin_load(session: &Session) {
    let (cluster, tx) = (session.cluster.clone(), session.tx.clone());
    session.runtime.spawn(async move {
        let result = load(&cluster)
            .await
            .map_err(|err| Failure::from_error(&err));
        // A closed channel means the UI has already exited.
        let _ = tx.send(Msg::Loaded(Box::new(result)));
    });
}

fn begin_log(session: &Session, request: LogRequest) {
    stop_log(session);
    let LogRequest { id, spec } = request;
    let client = if spec.follow {
        session.cluster.watch_client.clone()
    } else {
        session.cluster.client.clone()
    };
    let sink = Arc::new(Mutex::new(LogBuffer::default()));
    let (task_sink, tx) = (sink.clone(), session.tx.clone());
    let handle = session.runtime.spawn(async move {
        let notify = |signal| {
            // A closed channel means the UI has already exited.
            let _ = tx.send(Msg::LogSignal(id, signal));
        };
        let result = stream_logs(&client, &spec, &task_sink, notify)
            .await
            .map_err(|err| Failure::from_error(&err));
        let _ = tx.send(Msg::LogEnd(id, Box::new(result)));
    });
    *session.log_task.borrow_mut() = Some(LogTask { id, handle, sink });
}

fn stop_log(session: &Session) {
    if let Some(task) = session.log_task.borrow_mut().take() {
        task.handle.abort();
    }
}

// The read goes on only for the log view that asked for it.
fn sync_log(app: &App, session: &Session) {
    let wanted = app.log.as_ref().map(|v| v.id);
    if session.log_task.borrow().as_ref().map(|t| t.id) != wanted {
        stop_log(session);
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

// A plain thread: one sleep per failure, never a poll loop.
fn retry_later(tx: mpsc::Sender<Msg>) {
    thread::spawn(move || {
        thread::sleep(RETRY_EVERY);
        let _ = tx.send(Msg::Retry);
    });
}

fn on_loaded(app: &mut App, session: &Session, result: Result<Loaded, Failure>) {
    match result {
        Ok(loaded) => {
            let namespace = loaded.fallback.as_ref().map(|f| f.namespace.clone());
            apply_loaded(app, loaded);
            start_watchers(session, namespace.as_deref());
        }
        Err(failure) => {
            if apply_load_failure(app, failure) {
                retry_later(session.tx.clone());
            }
        }
    }
}

// The watcher's LIST arrives first as `Listed`, then every change; each update is forwarded
// into the one channel the event loop blocks on. Pods follow the load's fallback namespace.
fn start_watchers(session: &Session, pod_namespace: Option<&str>) {
    let runtime = &session.runtime;
    let _guard = runtime.enter();
    let client = session.cluster.watch_client.clone();
    let (node_tx, node_rx) = async_mpsc::channel(WATCH_BUFFER);
    let (pod_tx, pod_rx) = async_mpsc::channel(WATCH_BUFFER);
    let (event_tx, event_rx) = async_mpsc::channel(WATCH_BUFFER);
    let all = watcher::Config::default();
    watch_kind(
        Api::<Node>::all(client.clone()),
        all.clone(),
        slim_node,
        node_tx,
    );
    let pods = pod_api(&client, pod_namespace);
    watch_kind(pods, all.clone(), slim, pod_tx);
    let probes = Api::<CoreEvent>::all(client.clone());
    let probe_events = all.fields(PROBE_EVENTS);
    watch_kind(probes, probe_events, slim_event, event_tx);
    let tx = &session.tx;
    forward(runtime, node_rx, tx.clone(), |u| Msg::Nodes(Box::new(u)));
    forward(runtime, pod_rx, tx.clone(), |u| Msg::Pods(Box::new(u)));
    forward(runtime, event_rx, tx.clone(), |u| Msg::Events(Box::new(u)));
}

fn forward<K: Send + 'static>(
    runtime: &Runtime,
    mut rx: async_mpsc::Receiver<KindUpdate<K>>,
    tx: mpsc::Sender<Msg>,
    wrap: fn(KindUpdate<K>) -> Msg,
) {
    runtime.spawn(async move {
        while let Some(update) = rx.recv().await {
            if tx.send(wrap(update)).is_err() {
                return;
            }
        }
    });
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = match parse(&args) {
        Command::Run(options) => options,
        Command::Help => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Command::Version => {
            println!("k8rs {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Command::Invalid(msg) => {
            eprintln!("k8rs: {msg}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match start(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("k8rs: {err}");
            ExitCode::FAILURE
        }
    }
}

// A theme given on the command line is saved for the next start; without one the saved theme is used.
fn choose_flavour(chosen: Option<Flavour>, path: Option<&Path>) -> Flavour {
    match (chosen, path) {
        (Some(flavour), Some(path)) => {
            if let Err(err) = write_saved(path, flavour) {
                eprintln!(
                    "k8rs: could not save the theme to {}: {err}",
                    path.display()
                );
            }
            flavour
        }
        (Some(flavour), None) => flavour,
        (None, path) => path.and_then(read_saved).unwrap_or(Flavour::Mocha),
    }
}

fn start(options: Options) -> Result<(), String> {
    let runtime =
        Runtime::new().map_err(|err| format!("could not start the async runtime: {err}"))?;
    let cluster = runtime
        .block_on(connect(options.context.as_deref()))
        .map_err(|err| err.message())?;
    let colorterm = std::env::var("COLORTERM").ok();
    let saved = saved_theme_path(
        std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    );
    let flavour = choose_flavour(options.flavour, saved.as_deref());
    let theme = theme(flavour, truecolor(colorterm.as_deref()));
    let app = App::new(
        theme,
        strip_control(&cluster.context),
        cluster.server.clone(),
    );
    let (tx, rx) = mpsc::channel();
    let session = Session {
        runtime,
        cluster: Arc::new(cluster),
        tx,
        log_task: RefCell::new(None),
    };
    run_in_terminal(app, session, rx)
}

// --- START FEATURE: terminal-lifecycle ---
// try_init installs a panic hook that restores the terminal; restore() covers the normal
// and error returns. try_init, not init: without a terminal (ssh without -t) init panics.
fn run_in_terminal(app: App, session: Session, rx: mpsc::Receiver<Msg>) -> Result<(), String> {
    match ratatui::try_init() {
        Ok(mut terminal) => {
            begin_load(&session);
            let result = run(&mut terminal, app, &session, &rx)
                .map_err(|err| format!("terminal error: {err}"));
            ratatui::restore();
            result
        }
        Err(err) => {
            // Raw mode is on if only the alternate screen failed; otherwise this does nothing.
            if let Err(reset) = disable_raw_mode() {
                eprintln!("k8rs: could not reset the terminal: {reset}");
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

/// Applies one message; true when the Problems list must be recomputed.
fn apply_msg(app: &mut App, session: &Session, msg: Msg) -> bool {
    match msg {
        Msg::Terminal(Event::Key(key)) => handle_key(app, key),
        Msg::Terminal(_) => {}
        Msg::Nodes(update) => {
            apply_nodes(app, *update);
            return true;
        }
        Msg::Pods(update) => {
            apply_pods(app, *update);
            return true;
        }
        Msg::Events(update) => {
            apply_events(app, *update);
            return true;
        }
        Msg::Loaded(result) => on_loaded(app, session, *result),
        Msg::LogSignal(id, Signal::Open) => apply_log(app, id, LogEvent::Open),
        Msg::LogSignal(id, Signal::Lines) => {
            apply_log(app, id, LogEvent::Lines(drain_log(session, id)));
        }
        Msg::LogEnd(id, result) => {
            apply_log(app, id, LogEvent::Lines(drain_log(session, id)));
            apply_log(app, id, LogEvent::End(*result));
        }
        Msg::Retry if wants_retry(app, true) => begin_load(session),
        Msg::Retry => {}
    }
    false
}

fn run(
    terminal: &mut DefaultTerminal,
    mut app: App,
    session: &Session,
    rx: &mpsc::Receiver<Msg>,
) -> std::io::Result<()> {
    let tx = session.tx.clone();
    thread::spawn(move || {
        while let Ok(event) = event::read() {
            if tx.send(Msg::Terminal(event)).is_err() {
                return;
            }
        }
    });
    while !app.quit {
        app.now = Timestamp::now();
        app.height = terminal.size()?.height;
        terminal.draw(|frame| ui::draw(frame, &app))?;
        #[cfg(debug_assertions)]
        if std::env::var_os("K8RS_TEST_PANIC").is_some() {
            panic!("K8RS_TEST_PANIC is set");
        }
        // Blocks until a key, a resize or a cluster change, or until the next finding is due:
        // no frame rate, no CPU use while idle. Whatever is queued is applied before the next draw.
        let wake = wake_in(&app, Timestamp::now());
        let first = match wait(rx, wake) {
            Wait::Closed => break,
            Wait::Woke => None,
            Wait::Msg(msg) => Some(msg),
        };
        let mut problems_stale = first.is_none();
        for msg in first.into_iter().chain(rx.try_iter()) {
            problems_stale |= apply_msg(&mut app, session, msg);
        }
        if problems_stale {
            refresh_problems(&mut app, Timestamp::now());
        }
        if wants_retry(&mut app, false) {
            begin_load(session);
        }
        if let Some(request) = app.log_request.take() {
            begin_log(session, request);
        }
        sync_log(&app, session);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn run(flavour: Option<Flavour>, context: Option<&str>) -> Command {
        Command::Run(Options {
            flavour,
            context: context.map(str::to_owned),
        })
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
}
