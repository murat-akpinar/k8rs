use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::{CommandExt, parent_id};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use k8s_openapi::jiff::Timestamp;
use k8s_openapi::serde_json::Value;
use kube::config::{AuthInfo, ExecConfig, ExecInteractiveMode};
use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};

use crate::theme::{create_user_dir, user_dir};

// The first argument of k8rs when it stands between kube and a login program; never typed.
pub const HELPER: &str = "--login-program";
// How long a login program may take while the TUI is open.
const LIMIT: Duration = Duration::from_secs(60);
const LIMIT_FOR_TEST: &str = "K8RS_TEST_LOGIN_LIMIT";
const POLL: Duration = Duration::from_millis(50);
// A login is a few KiB; anything past this is not one.
const MAX_LOGIN_BYTES: u64 = 1024 * 1024;
const EXEC_INFO: &str = "KUBERNETES_EXEC_INFO";
const PRIVATE: u32 = 0o700;

// --- START FEATURE: login-program ---
// kube runs the program of an `exec:` user itself, also to renew a token inside a request, with no
// limit and with k8rs's terminal. So kube is given k8rs as the program, which starts the real one
// by the rules of its `Gate` (decision 020). No token may reach a file or an argument.

const OPEN: &str = "open";
const TERMINAL: &str = "terminal";
// One byte for each run without the terminal.
const RUNS: &str = "runs";
// About 25 s of a watch that fails.
const MAX_IN_VAIN: u8 = 5;
// Longer than a try that gets no answer (`WATCH_READ_TIMEOUT`), its run and the wait before it.
const IN_A_ROW: Duration = Duration::from_secs(600);
// Shorter than any wait between two tries.
const TOGETHER: Duration = Duration::from_millis(500);
// The limit of a call: one that began with the counted one has failed by then.
const SAME_TRY: Duration = Duration::from_secs(10);

// A private directory per connection; what is in it is what the helper may do. Without it nothing
// runs, and what runs is ended.
pub struct Gate(PathBuf);

impl Gate {
    fn new(terminal: bool) -> Result<Self> {
        let gate = Self(gate_dir()?);
        gate.open()
            .with_context(|| format!("could not write to {}", gate.0.display()))?;
        if terminal {
            let file = gate.0.join(TERMINAL);
            File::create(&file).with_context(|| format!("could not create {}", file.display()))?;
        }
        Ok(gate)
    }

    // Lets the program run again. A logout removes `$XDG_RUNTIME_DIR` with everything in it, so the
    // directory may have to be made anew.
    pub fn open(&self) -> std::io::Result<()> {
        if !self.0.exists() {
            DirBuilder::new().mode(PRIVATE).create(&self.0)?;
        }
        let runs = self.0.join(RUNS);
        OpenOptions::new().append(true).create(true).open(runs)?;
        File::create(self.0.join(OPEN)).map(|_| ())
    }

    fn runs(&self) -> u64 {
        std::fs::metadata(self.0.join(RUNS)).map_or(0, |file| file.len())
    }

    // After a run that gave no login, so the watches do not each open a browser. The helper has
    // mostly done it already.
    pub fn close(&self) {
        close(&self.0);
    }

    // Before the TUI opens.
    pub fn end_terminal(&self) -> Result<()> {
        let file = self.0.join(TERMINAL);
        std::fs::remove_file(&file).with_context(|| format!("could not remove {}", file.display()))
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        for file in [OPEN, TERMINAL, RUNS] {
            let _ = std::fs::remove_file(self.0.join(file));
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}

// Failures in a row that each came after a run of the program. kube keeps a login that is good for
// more than a minute, so then every new try runs it again: its logins are over at once, or came too
// late. With one that kube keeps this ends nothing, however long the server is away.
#[derive(Default)]
pub struct InVain {
    runs: u64,
    failed: u8,
    counted: Option<Instant>,
}

impl InVain {
    // Counts a failure that is not about the login; true when the program has run often enough.
    pub fn is_enough(&mut self, gate: &Gate, now: Instant) -> bool {
        let runs = gate.runs();
        let ran = runs > std::mem::replace(&mut self.runs, runs);
        let since = self.counted.map(|at| now.duration_since(at));
        let within = |limit| since.is_some_and(|since| since < limit);
        // Calls that go on together: the first failure has seen the runs of the others.
        if within(if ran { TOGETHER } else { SAME_TRY }) {
            return false;
        }
        self.failed = match (ran, within(IN_A_ROW)) {
            (true, true) => self.failed + 1,
            (true, false) => 1,
            (false, _) => 0,
        };
        if ran {
            self.counted = Some(now);
        }
        let enough = self.failed >= MAX_IN_VAIN;
        if enough {
            self.failed = 0;
        }
        enough
    }

    // Also after a new login or context.
    pub fn went_well(&mut self) {
        self.failed = 0;
    }
}

fn close(gate: &Path) {
    let _ = std::fs::remove_file(gate.join(OPEN));
}

// A new directory that only this user can enter; one that is already there is an error. The name says
// whose it is, for one that is left behind after SIGKILL.
pub fn private_dir(base: PathBuf, lead: &str) -> Result<PathBuf> {
    let now = Timestamp::now().as_nanosecond();
    let dir = base.join(format!("{lead}-{}-{now}", std::process::id()));
    let made = DirBuilder::new().mode(PRIVATE).create(&dir);
    made.with_context(|| format!("could not create {}", dir.display()))?;
    Ok(dir)
}

// `$XDG_RUNTIME_DIR`, when it is one.
pub fn runtime_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    dir.filter(|dir| dir.is_absolute())
}

// Never in the shared temporary directory: another user could put the files there.
fn gate_dir() -> Result<PathBuf> {
    let create = |base| private_dir(base, "k8rs-login");
    if let Some(Ok(dir)) = runtime_dir().map(create) {
        return Ok(dir);
    }
    let (xdg, home) = (std::env::var("XDG_STATE_HOME"), std::env::var("HOME"));
    let own = user_dir(xdg.ok().as_deref(), home.ok().as_deref(), ".local/state")
        .context("the login program needs a private directory; set HOME")?;
    create_user_dir(&own).with_context(|| format!("could not create {}", own.display()))?;
    create(own)
}

// kube looks for the others first and then runs no program.
fn program_of(auth: &mut AuthInfo) -> Option<&mut ExecConfig> {
    let other = auth.auth_provider.is_some()
        || auth.token.is_some()
        || auth.token_file.is_some()
        || (auth.username.is_some() && auth.password.is_some());
    auth.exec
        .as_mut()
        .filter(|exec| !other && exec.command.is_some())
}

// Kept by kube for every renewal. Linux finds the running program there also when an update has
// replaced or removed its file.
fn own_program() -> Result<String> {
    const RUNNING: &str = "/proc/self/exe";
    if Path::new(RUNNING).exists() {
        return Ok(RUNNING.into());
    }
    let path = std::env::current_exe().context("could not find the k8rs program")?;
    Ok(path.display().to_string())
}

fn put_between(exec: &mut ExecConfig, gate: &Gate) -> Result<()> {
    let program = exec.command.replace(own_program()?);
    let given = exec.args.take().unwrap_or_default();
    let own = [HELPER.to_owned(), gate.0.display().to_string()];
    exec.args = Some(own.into_iter().chain(program).chain(given).collect());
    Ok(())
}

// At start; `None` when the user has no login program. The terminal is taken back with
// `end_terminal`.
pub fn with_terminal(auth: &mut AuthInfo) -> Result<Option<Gate>> {
    let Some(exec) = program_of(auth) else {
        return Ok(None);
    };
    let gate = Gate::new(true)?;
    put_between(exec, &gate)?;
    Ok(Some(gate))
}

// While the TUI is open.
pub fn without_terminal(auth: &mut AuthInfo) -> Result<Option<Gate>> {
    let Some(exec) = program_of(auth) else {
        return Ok(None);
    };
    exec.interactive_mode = Some(ExecInteractiveMode::Never);
    let gate = Gate::new(false)?;
    put_between(exec, &gate)?;
    Ok(Some(gate))
}

fn limit() -> Duration {
    let set = std::env::var(LIMIT_FOR_TEST)
        .ok()
        .filter(|_| cfg!(debug_assertions));
    set.and_then(|text| text.parse().ok())
        .map_or(LIMIT, Duration::from_secs)
}

// What k8rs does as `HELPER`; `args` are the directory of the `Gate`, the program and its arguments.
pub fn run_helper(args: &[String]) -> ExitCode {
    let [gate, program, args @ ..] = args else {
        return ExitCode::FAILURE;
    };
    let gate = Path::new(gate);
    let mut command = Command::new(program);
    command.args(args);
    if gate.join(TERMINAL).exists() {
        // Comes back only when the program could not start; kube sees the exit code.
        let _ = command.exec();
        return ExitCode::FAILURE;
    }
    if !gate.join(OPEN).exists() {
        return ExitCode::FAILURE;
    }
    // Without the file only the count is missing.
    if let Ok(mut runs) = OpenOptions::new().append(true).open(gate.join(RUNS)) {
        let _ = runs.write_all(b".");
    }
    if let Ok(info) = std::env::var(EXEC_INFO) {
        command.env(EXEC_INFO, not_interactive(&info));
    }
    let login = stop_signals().and_then(|stop| {
        let parent = parent_id();
        let wanted = || gate.exists() && parent_id() == parent && !stop.load(Ordering::Relaxed);
        run_alone(command, limit(), wanted).filter(|out| is_login(out))
    });
    match login {
        Some(login) if std::io::stdout().write_all(&login).is_ok() => ExitCode::SUCCESS,
        _ => {
            close(gate);
            ExitCode::FAILURE
        }
    }
}

// Whether kube finds a token or a certificate in it. A program may end well and print an error.
fn is_login(out: &[u8]) -> bool {
    let read = serde_saphyr::from_slice::<Value>(out);
    let status = read.as_ref().ok().and_then(|v| v.get("status"));
    let has = |name| {
        let text = status.and_then(|s| s.get(name)).and_then(Value::as_str);
        text.is_some_and(|text| !text.is_empty())
    };
    has("token") || has("clientCertificateData")
}

// Set by a signal that would end the helper and leave the program running: a closed terminal sends
// one to the helper, but not to the program's own process group.
fn stop_signals() -> Option<Arc<AtomicBool>> {
    let stop = Arc::new(AtomicBool::new(false));
    // Only for the editor k8rs has given the terminal to, so caught and forgotten.
    let not_ours = Arc::new(AtomicBool::new(false));
    for sig in [SIGINT, SIGQUIT] {
        signal_hook::flag::register(sig, not_ours.clone()).ok()?;
    }
    [SIGHUP, SIGTERM]
        .into_iter()
        .try_for_each(|sig| signal_hook::flag::register(sig, stop.clone()).map(|_| ()))
        .ok()?;
    Some(stop)
}

// kube fixed this text at start, when there was a terminal.
fn not_interactive(info: &str) -> String {
    info.replace(r#""interactive":true"#, r#""interactive":false"#)
}

// What the program printed, or `None` when it failed, took too long or is not `wanted` any more. In a process
// group of its own it is stopped when it reads the terminal another way, so it takes no key.
// Its output is read here, not by kube: a program it started may hold the pipe open.
fn run_alone(mut command: Command, limit: Duration, wanted: impl Fn() -> bool) -> Option<Vec<u8>> {
    let end = Instant::now() + limit;
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let out = child.stdout.take()?;
    let (tx, printed) = mpsc::channel();
    thread::spawn(move || {
        let mut login = Vec::new();
        let read = out.take(MAX_LOGIN_BYTES).read_to_end(&mut login);
        let _ = tx.send(read.map(|_| login));
    });
    if !ends_well(&mut child, || Instant::now() < end && wanted()) {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    let left = end.saturating_duration_since(Instant::now());
    printed.recv_timeout(left).ok()?.ok()
}

fn ends_well(child: &mut Child, goes_on: impl Fn() -> bool) -> bool {
    while goes_on() {
        match child.try_wait() {
            Ok(None) => thread::sleep(POLL),
            Ok(Some(status)) => return status.success(),
            Err(_) => return false,
        }
    }
    false
}
// --- END FEATURE: login-program ---

#[cfg(test)]
pub mod tests {
    use super::*;

    // An open one, and the file that is there while it is open.
    pub fn open_gate() -> (Arc<Gate>, PathBuf) {
        let gate = Gate::new(false).unwrap();
        let file = gate.0.join(OPEN);
        (Arc::new(gate), file)
    }

    fn exec_user() -> AuthInfo {
        let exec = ExecConfig {
            command: Some("aws".into()),
            args: Some(vec!["eks".into(), "get-token".into()]),
            ..serde_exec()
        };
        AuthInfo {
            exec: Some(exec),
            ..AuthInfo::default()
        }
    }

    fn serde_exec() -> ExecConfig {
        k8s_openapi::serde_json::from_str("{}").unwrap()
    }

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    fn there(args: &[String], file: &str) -> bool {
        Path::new(&args[1]).join(file).exists()
    }

    #[test]
    fn k8rs_stands_between_kube_and_the_program() {
        let mut auth = exec_user();
        let gate = without_terminal(&mut auth).unwrap().unwrap();
        let exec = auth.exec.unwrap();
        assert_eq!(exec.interactive_mode, Some(ExecInteractiveMode::Never));
        assert_ne!(exec.command.as_deref(), Some("aws"));
        let args = exec.args.unwrap();
        assert_eq!(args[0], "--login-program");
        assert_eq!(args[2..], ["aws", "eks", "get-token"]);
        assert!(there(&args, "open") && !there(&args, "terminal"));
        drop(gate);
        assert!(!Path::new(&args[1]).exists());
    }

    #[test]
    fn a_user_whose_program_kube_does_not_run_is_left_alone() {
        let mut token = AuthInfo {
            token_file: Some("/made-up".into()),
            ..exec_user()
        };
        assert!(without_terminal(&mut token).unwrap().is_none());
        assert_eq!(token.exec.unwrap().command.as_deref(), Some("aws"));
        assert!(with_terminal(&mut AuthInfo::default()).unwrap().is_none());
    }

    #[test]
    fn the_terminal_is_given_only_until_it_is_taken_back() {
        let mut auth = exec_user();
        let gate = with_terminal(&mut auth).unwrap().unwrap();
        let args = auth.exec.unwrap().args.unwrap();
        assert!(there(&args, "terminal"));
        gate.end_terminal().unwrap();
        assert!(!there(&args, "terminal") && there(&args, "open"));
        assert!(gate.end_terminal().is_err(), "a failure is told");
    }

    #[test]
    fn a_failed_run_closes_the_gate_until_it_is_opened() {
        let gate = Gate::new(false).unwrap();
        let ran = gate.0.join("ran");
        let run = |script: String| {
            let args = [
                gate.0.display().to_string(),
                "sh".into(),
                "-c".into(),
                script,
            ];
            run_helper(&args)
        };
        let _ = run("exit 1".into());
        assert!(!gate.0.join("open").exists());
        let _ = run(format!("touch '{}'; exit 1", ran.display()));
        assert!(!ran.exists(), "ran behind a closed gate");
        gate.open().unwrap();
        let _ = run(format!("touch '{}'; exit 1", ran.display()));
        assert!(ran.exists());
        std::fs::remove_file(ran).unwrap();
    }

    // As the helper does.
    pub fn note_run(open: &Path) {
        let runs = open.with_file_name(RUNS);
        let mut file = OpenOptions::new().append(true).open(runs).unwrap();
        file.write_all(b".").unwrap();
    }

    // Whether each failure, `ran` or not and at that millisecond, is the one that is enough.
    fn enough(failures: &[(bool, u64)]) -> Vec<bool> {
        let (gate, open) = open_gate();
        let (start, mut in_vain) = (Instant::now(), InVain::default());
        let mut fail = |&(ran, at): &(bool, u64)| {
            if ran {
                note_run(&open);
            }
            in_vain.is_enough(&gate, start + Duration::from_millis(at))
        };
        failures.iter().map(&mut fail).collect()
    }

    #[test]
    fn the_program_has_run_enough_after_five_failures_that_each_ran_it() {
        let every = |step: u64, n: u64| (1..=n).map(|i| (true, i * step)).collect::<Vec<_>>();
        let fifth = [false, false, false, false, true];
        assert_eq!(enough(&every(1000, 5)), fifth);
        let twice = enough(&every(1000, 10));
        assert_eq!(twice[5..], fifth, "counts anew");
        // A server that takes the connection and never answers, and the longest wait after it.
        assert_eq!(enough(&every(360_000, 5)), fifth);
        assert_eq!(enough(&every(601_000, 9)), [false; 9], "not in a row");
    }

    #[test]
    fn a_login_that_kube_keeps_is_never_enough() {
        let renewed_at = |i: u64| i.is_multiple_of(4);
        let failures: Vec<_> = (1..40).map(|i| (renewed_at(i), i * 30_000)).collect();
        assert!(!enough(&failures).contains(&true));
    }

    // Two connections of a forward ask together: the first failure sees the runs of both.
    #[test]
    fn failures_at_the_same_time_count_once() {
        let pair = |i: u64| [(true, i * 2000), (false, i * 2000 + 5)];
        let pairs: Vec<_> = (1..=5).flat_map(pair).collect();
        let told = enough(&pairs);
        assert_eq!(told.iter().position(|e| *e), Some(8), "{told:?}");
        let at_once: Vec<_> = (1..=8).map(|i| (true, i * 10)).collect();
        assert_eq!(enough(&at_once), [false; 8]);
    }

    #[test]
    fn the_helper_counts_its_runs_and_nothing_is_left_of_the_gate() {
        let gate = Gate::new(false).unwrap();
        let dir = gate.0.display().to_string();
        let run = || {
            let _ = run_helper(&[dir.clone(), "true".into()]);
        };
        run();
        assert_eq!(gate.runs(), 1);
        run();
        assert_eq!(gate.runs(), 1, "the gate is closed");
        gate.open().unwrap();
        run();
        assert_eq!(gate.runs(), 2, "an opening forgets none");
        drop(gate);
        assert!(!Path::new(&dir).exists());
    }

    #[test]
    fn output_that_is_no_login_closes_the_gate_too() {
        let gate = Gate::new(false).unwrap();
        let run = |text: &str| {
            let _ = gate.open();
            let dir = gate.0.display().to_string();
            let _ = run_helper(&[dir, "echo".into(), text.into()]);
            gate.0.join("open").exists()
        };
        assert!(!run(""));
        assert!(!run("not logged in"));
        assert!(!run(r#"{"kind":"ExecCredential","status":{}}"#));
        assert!(!run(r#"{"kind":"ExecCredential","status":{"token":""}}"#));
        assert!(run(r#"{"status":{"token":"made-up"}}"#));
        assert!(run(
            r#"{"status":{"clientCertificateData":"made-up","clientKeyData":"made-up"}}"#
        ));
        assert!(run("status:\n  token: made-up"), "YAML, as kube takes it");
    }

    #[test]
    fn a_directory_that_was_removed_is_made_again() {
        let gate = Gate::new(false).unwrap();
        std::fs::remove_dir_all(&gate.0).unwrap();
        let _ = gate.open();
        assert!(gate.0.join("open").exists());
    }

    #[test]
    fn the_output_counts_only_when_the_program_ends_well_and_in_time() {
        let long = Duration::from_secs(5);
        let run_alone = |command, limit| run_alone(command, limit, || true);
        assert_eq!(run_alone(sh("echo made-up"), long).unwrap(), b"made-up\n");
        assert_eq!(run_alone(sh("echo made-up; exit 1"), long), None);
        assert_eq!(run_alone(Command::new("/no/such/program"), long), None);
        let began = Instant::now();
        let short = Duration::from_millis(200);
        assert_eq!(run_alone(sh("sleep 20 & sleep 20"), short), None);
        assert_eq!(run_alone(sh("sleep 20 &"), short), None);
        assert!(began.elapsed() < long, "{:?}", began.elapsed());
    }

    #[test]
    fn a_program_that_is_not_wanted_any_more_is_ended_at_once() {
        let began = Instant::now();
        let long = Duration::from_secs(5);
        assert_eq!(run_alone(sh("sleep 20"), long, || false), None);
        assert!(began.elapsed() < long);
    }

    #[test]
    fn a_program_without_the_terminal_is_not_told_that_it_has_it() {
        assert_eq!(
            not_interactive(r#"{"spec":{"interactive":true}}"#),
            r#"{"spec":{"interactive":false}}"#
        );
    }
}
