// The trigger (`K8RS_TEST_HAND_OVER`) exists in debug builds only.
#![cfg(debug_assertions)]

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(5);
// For a login program that sleeps: kube runs it up to nine times before the load ends.
const SLOW_LOGIN: Duration = Duration::from_secs(20);
// Longer than a run of a login program and the first waits of a watch that is refused.
const SETTLED: Duration = Duration::from_millis(1200);

// k8rs in a terminal of its own, 120×36, made by `script`.
struct Screen {
    child: Child,
    keys: ChildStdin,
    bytes: Receiver<Vec<u8>>,
    seen: String,
}

impl Screen {
    fn start(scratch: &str) -> Self {
        Self::start_with(scratch, &[])
    }

    fn start_with(scratch: &str, env: &[(&str, &str)]) -> Self {
        Self::open(&[&[("K8RS_TEST_HAND_OVER", scratch)], env].concat())
    }

    fn open(env: &[(&str, &str)]) -> Self {
        Self::run(&format!("exec '{}'", env!("CARGO_BIN_EXE_k8rs")), env)
    }

    fn run(program: &str, env: &[(&str, &str)]) -> Self {
        let home = env!("CARGO_TARGET_TMPDIR");
        let run = format!("stty rows 36 cols 120; {program}");
        let mut child = Command::new("script")
            .args(["-qfec", &run, "/dev/null"])
            .env("KUBECONFIG", "tests/fixtures/kubeconfig/minimal.yaml")
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home)
            .env("XDG_STATE_HOME", home)
            .env("TERM", "xterm-256color")
            .env("SHELL", "/bin/sh")
            .envs(env.iter().copied())
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("script runs");
        let keys = child.stdin.take().expect("stdin");
        let mut out = child.stdout.take().expect("stdout");
        let (tx, bytes) = channel();
        thread::spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(n @ 1..) = out.read(&mut buffer) {
                if tx.send(buffer[..n].to_vec()).is_err() {
                    return;
                }
            }
        });
        Screen {
            child,
            keys,
            bytes,
            seen: String::new(),
        }
    }

    // What was printed up to and with `text`; the rest stays for the next call.
    fn until(&mut self, text: &str) -> String {
        self.until_within(LIMIT, text)
    }

    fn until_within(&mut self, limit: Duration, text: &str) -> String {
        let end = Instant::now() + limit;
        loop {
            if let Some(at) = self.seen.find(text) {
                let rest = self.seen.split_off(at + text.len());
                return std::mem::replace(&mut self.seen, rest);
            }
            let left = end.saturating_duration_since(Instant::now());
            match self.bytes.recv_timeout(left) {
                Ok(more) => self.seen.push_str(&String::from_utf8_lossy(&more)),
                Err(_) => panic!("no {text:?} in {:?}", self.seen),
            }
        }
    }

    fn press(&mut self, keys: &str) {
        self.keys.write_all(keys.as_bytes()).expect("keys");
        self.keys.flush().expect("keys");
    }

    fn exit_code(&mut self) -> Option<i32> {
        let end = Instant::now() + LIMIT;
        while Instant::now() < end {
            if let Some(status) = self.child.try_wait().expect("wait") {
                return status.code();
            }
            thread::sleep(Duration::from_millis(20));
        }
        None
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn a_program_that_takes_the_terminal_gets_every_key_and_k8rs_comes_back_at_the_new_size() {
    let mut screen = Screen::start(
        r#"stty rows 30 cols 100; echo RE''ADY; sleep 0.5; read -r line; echo "GOT[$line]"; echo DO''NE"#,
    );
    let before = screen.until("READY");
    for off in ["\x1b[?2004l", "\x1b[?1049l", "\x1b[?25h"] {
        assert!(before.contains(off), "no {off:?} before the hand-over");
    }
    // The program is not reading yet, so a reader of k8rs that still runs takes the line.
    screen.press("hello\n");
    let typed = screen.until("DONE");
    assert!(typed.contains("GOT[hello]"), "{typed:?}");

    let back = screen.until("q quit");
    for on in ["\x1b[?1049h", "\x1b[?2004h", "\x1b[2J"] {
        assert!(back.contains(on), "no {on:?} on the way back: {back:?}");
    }
    assert!(back.contains("\x1b[30;"), "not drawn to row 30: {back:?}");
    assert!(
        !back.contains("\x1b[36;"),
        "drawn at the old size: {back:?}"
    );

    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

#[test]
fn the_whole_screen_is_drawn_again_when_the_size_did_not_change() {
    let mut screen = Screen::start("echo DO''NE");
    screen.until("DONE");
    let back = screen.until("q quit");
    assert!(back.contains("Overview"), "{back:?}");
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

#[test]
fn keys_typed_before_the_hand_over_do_nothing_after_it() {
    let mut screen = Screen::start("sleep 0.3; echo DO''NE");
    screen.press("jjjjjjjjq");
    screen.until("DONE");
    screen.until("q quit");
    thread::sleep(Duration::from_millis(300));
    let left = screen.child.try_wait().expect("wait");
    assert!(left.is_none(), "the old q was applied: {left:?}");
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

// After half a key sequence crossterm waits in a read that no signal ends.
#[test]
fn half_a_key_sequence_delays_the_hand_over_and_does_not_end_k8rs() {
    let mut screen = Screen::start("echo DO''NE");
    screen.press("\x1b[");
    thread::sleep(Duration::from_millis(1500));
    let left = screen.child.try_wait().expect("wait");
    assert!(left.is_none(), "k8rs ended: {left:?}");
    for _ in 0..10 {
        screen.press("z");
        thread::sleep(Duration::from_millis(100));
    }
    screen.until("DONE");
    screen.until("q quit");
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

// Which of the two readers gets the keys is a race, so many screens try it at once.
#[test]
fn keys_typed_after_a_hand_over_that_did_not_happen_are_kept() {
    let tries: Vec<_> = (0..24)
        .map(|_| {
            thread::spawn(|| {
                let once = [("K8RS_TEST_HAND_OVER_ONCE", "1")];
                let mut screen = Screen::start_with("echo DO''NE", &once);
                screen.until("q quit");
                screen.press("\x1b[");
                thread::sleep(Duration::from_millis(1500));
                screen.press("zjjjjjjjjjq");
                screen.exit_code()
            })
        })
        .collect();
    let codes: Vec<_> = tries
        .into_iter()
        .map(|one| one.join().expect("a try"))
        .collect();
    let lost = codes.iter().filter(|code| **code != Some(0)).count();
    assert_eq!(lost, 0, "the q was lost in {lost} of {} tries", codes.len());
}

#[test]
fn keys_the_other_program_did_not_read_do_nothing_in_k8rs() {
    let mut screen = Screen::start("echo RE''ADY; sleep 0.5; echo DO''NE");
    screen.until("READY");
    screen.press("jjq");
    screen.until("DONE");
    screen.until("q quit");
    thread::sleep(Duration::from_millis(300));
    let left = screen.child.try_wait().expect("wait");
    assert!(left.is_none(), "the unread q was applied: {left:?}");
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

#[test]
fn a_panic_in_a_background_thread_leaves_the_terminal_alone_and_is_told_at_the_end() {
    let panics = [("K8RS_TEST_THREAD_PANIC", "1")];
    let mut screen = Screen::start_with("echo DO''NE", &panics);
    let until = screen.until("DONE");
    assert_eq!(until.matches("\x1b[?1049l").count(), 1, "{until:?}");
    assert!(!until.contains("panicked"), "{until:?}");
    screen.until("q quit");
    screen.press("q");
    screen.until("\x1b[?1049l");
    let told = screen.until("K8RS_TEST_THREAD_PANIC is set");
    assert!(told.contains("panicked"), "{told:?}");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

// All that k8rs says after it gave the terminal back, when `q` ends it.
fn told_on_leaving(env: &[(&str, &str)]) -> String {
    let k8rs = format!("'{}'; echo EX''IT $?", env!("CARGO_BIN_EXE_k8rs"));
    let env = [&[("K8RS_TEST_HAND_OVER", "echo DO''NE")], env].concat();
    let mut screen = Screen::run(&k8rs, &env);
    screen.until("DONE");
    screen.until("q quit");
    screen.press("q");
    screen.until("\x1b[?1049l");
    screen.until("EXIT 0")
}

#[test]
fn a_panic_while_k8rs_ends_is_told_once_and_after_the_ones_before_it() {
    let panics = [
        ("K8RS_TEST_THREAD_PANIC", "early"),
        ("K8RS_TEST_LATE_PANIC", "late"),
    ];
    let told = told_on_leaving(&panics);
    let count = |text| told.matches(text).count();
    assert_eq!(count("K8RS_TEST_LATE_PANIC is set: late"), 1, "{told:?}");
    assert_eq!(count("K8RS_TEST_THREAD_PANIC is set: early"), 1, "{told:?}");
    assert!(told.find("early") < told.find("late"), "{told:?}");
}

#[test]
fn a_panic_is_told_in_one_line_without_control_characters_and_not_whole() {
    let text = format!("a\x1b]0;b\x07\nc{}", "x".repeat(1000));
    for name in ["K8RS_TEST_THREAD_PANIC", "K8RS_TEST_LATE_PANIC"] {
        let told = told_on_leaving(&[(name, &text)]);
        let says = format!(": {name} is set: a]0;b cxxx");
        // The codes that give the terminal back have no line of their own.
        let from = told.find("k8rs: panicked at src/main.rs:");
        let line = from.and_then(|at| told[at..].lines().next());
        let line = line.unwrap_or_else(|| panic!("no panic in {told:?}"));
        assert!(line.contains(&says), "{line:?}");
        assert_eq!(line.chars().count(), "k8rs: ".len() + 400, "{line:?}");
    }
}

#[test]
fn a_panic_is_told_without_the_password_of_an_address_in_it() {
    let text = "Get \"https://admin:hunter2@example.com/x\"\nfailed";
    let told = told_on_leaving(&[("K8RS_TEST_THREAD_PANIC", text)]);
    assert!(!told.contains("hunter2"), "{told:?}");
    assert!(told.contains("example.com/x\" failed"), "{told:?}");
}

// All that k8rs says after it gave the terminal back, when its main thread panics.
fn told_on_a_panic(env: &[(&str, &str)]) -> String {
    let k8rs = format!("'{}'; echo EX''IT $?", env!("CARGO_BIN_EXE_k8rs"));
    let mut screen = Screen::run(&k8rs, env);
    // The panic's own way back, after the one of a hand-over.
    if env.iter().any(|(name, _)| *name == "K8RS_TEST_HAND_OVER") {
        screen.until("DONE");
    }
    screen.until("\x1b[?1049l");
    let told = screen.until("EXIT ");
    let code = screen.until("\n");
    assert_eq!(code.trim(), "101", "{told:?}");
    told
}

const DIRTY: &str = "a\x1b]0;b\x07\nGet \"https://admin:hunter2@example.com/x\" end";
const CLEAN: &str = " is set: a]0;b Get \"https://…@example.com/x\" end";

#[test]
fn a_panic_of_the_main_thread_is_told_in_one_clean_line() {
    let told = told_on_a_panic(&[("K8RS_TEST_PANIC", DIRTY), ("RUST_BACKTRACE", "0")]);
    assert!(!told.contains("hunter2"), "{told:?}");
    assert!(
        !told.contains("\x1b]0;") && !told.contains('\x07'),
        "{told:?}"
    );
    let says = format!("K8RS_TEST_PANIC{CLEAN}");
    assert_eq!(told.matches(&says).count(), 1, "{told:?}");
    assert!(told.contains("RUST_BACKTRACE=1"), "{told:?}");
    assert!(!told.contains("stack backtrace") && !told.contains("k8rs::main"));
}

#[test]
fn a_panic_of_the_main_thread_still_has_the_backtrace_that_was_asked_for() {
    let told = told_on_a_panic(&[("K8RS_TEST_PANIC", DIRTY), ("RUST_BACKTRACE", "1")]);
    assert!(told.contains("k8rs::main"), "{told:?}");
    assert!(!told.contains("hunter2"), "{told:?}");
}

#[test]
fn a_panic_of_the_main_thread_does_not_lose_the_ones_before_it() {
    let told = told_on_a_panic(&[
        ("K8RS_TEST_HAND_OVER", "echo DO''NE"),
        ("K8RS_TEST_THREAD_PANIC", "early"),
        ("K8RS_TEST_PANIC", "main"),
    ]);
    let count = |text| told.matches(text).count();
    assert_eq!(count("K8RS_TEST_THREAD_PANIC is set: early"), 1, "{told:?}");
    assert_eq!(count("K8RS_TEST_PANIC is set: main"), 1, "{told:?}");
    assert!(
        told.find("is set: early") < told.find("is set: main"),
        "{told:?}"
    );
}

#[test]
fn a_panic_while_a_panic_is_cleaned_does_not_abort_k8rs() {
    let broken = ("K8RS_TEST_CLEAN_PANIC", "1");
    let main = told_on_a_panic(&[broken, ("K8RS_TEST_PANIC", "hunter2")]);
    let thread = told_on_leaving(&[broken, ("K8RS_TEST_THREAD_PANIC", "hunter2")]);
    for told in [main, thread] {
        assert!(told.contains("panicked at src/main.rs:"), "{told:?}");
        assert!(told.contains("its text is not shown"), "{told:?}");
        assert!(!told.contains("hunter2"), "{told:?}");
    }
}

#[test]
fn many_panics_are_told_up_to_ten_and_the_rest_is_counted() {
    let told = told_on_leaving(&[
        ("K8RS_TEST_THREAD_PANIC", "again"),
        ("K8RS_TEST_THREAD_PANICS", "12"),
    ]);
    assert_eq!(told.matches("is set: again").count(), 10, "{told:?}");
    assert!(told.contains("k8rs: 2 more panics"), "{told:?}");
}

#[test]
fn a_full_backtrace_has_the_addresses_of_the_frames() {
    let told = told_on_a_panic(&[("K8RS_TEST_PANIC", "x"), ("RUST_BACKTRACE", "full")]);
    let frame = told.lines().find(|line| line.contains("::panic_for_test"));
    let frame = frame.unwrap_or_else(|| panic!("no panic_for_test in {told:?}"));
    assert!(frame.contains(" 0x"), "{frame:?}");
}

#[test]
fn a_panic_before_the_screen_is_told_at_once_and_clean() {
    let login = Login::new("start", "sleep 8", TOKEN);
    let mut screen = login.open(&[("K8RS_TEST_START_PANIC", DIRTY)]);
    let says = format!("K8RS_TEST_START_PANIC{CLEAN}");
    screen.until(&says);
    assert!(!screen.seen.contains("\x1b[?1049h"), "{:?}", screen.seen);
}

#[test]
fn a_panic_of_another_thread_before_the_screen_has_the_backtrace_too() {
    let login = Login::new("trace", "sleep 8", TOKEN);
    let env = [("K8RS_TEST_START_PANIC", "x"), ("RUST_BACKTRACE", "1")];
    let mut screen = login.open(&env);
    screen.until("K8RS_TEST_START_PANIC is set: x");
    screen.until("k8rs::start");
}

// Such as the YAML parser, with a line of the object that is edited.
#[test]
fn a_panic_of_a_library_says_only_its_place() {
    let told = told_on_leaving(&[("K8RS_TEST_LIBRARY_PANIC", "password: made-up")]);
    assert!(told.contains("result.rs:"), "{told:?}");
    assert!(!told.contains("made-up"), "{told:?}");
}

#[test]
fn a_panic_of_the_login_helper_says_only_its_place_and_leaves_stdout_to_kube() {
    let out = Command::new(env!("CARGO_BIN_EXE_k8rs"))
        .args(["--login-program", "/made-up", "true"])
        .env("K8RS_TEST_LOGIN_PANIC", r#"{"status":{"token":"made-up"}}"#)
        .output()
        .expect("k8rs runs");
    let told = String::from_utf8_lossy(&out.stderr);
    assert!(told.contains("k8rs: panicked at src/main.rs:"), "{told:?}");
    assert!(!told.contains("made-up"), "{told:?}");
    assert_eq!(out.stdout, b"");
    assert_eq!(out.status.code(), Some(101));
}

// Two contexts whose user is a login program. It notes for each run whether fd 0 and 2 are a
// terminal, then does what `then` says; a run without a word on stdout gives no login.
struct Login {
    dir: std::path::PathBuf,
}

const TOKEN: &str = r#"echo '{"apiVersion":"client.authentication.k8s.io/v1","kind":"ExecCredential","status":{"token":"made-up"}}'"#;
// Asked for again before every request.
const OLD_TOKEN: &str = r#"echo '{"apiVersion":"client.authentication.k8s.io/v1","kind":"ExecCredential","status":{"token":"made-up","expirationTimestamp":"2020-01-01T00:00:00Z"}}'"#;

// kube keeps this one for good.
const LONG_TOKEN: &str = r#"echo '{"apiVersion":"client.authentication.k8s.io/v1","kind":"ExecCredential","status":{"token":"made-up","expirationTimestamp":"2099-01-01T00:00:00Z"}}'"#;
const NEW_LOGIN: &str = "made-up-new";

const REFUSED: &[u8] =
    b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

const BUSY: &[u8] =
    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
// Of a proxy: kube takes the code from the body when there is one.
const REFUSED_WITHOUT_CODE: &[u8] = b"HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: 20\r\nConnection: close\r\n\r\n{\"message\":\"log in\"}";
// The connection ends without a word, as when the server is gone.
const GONE: &[u8] = b"";

// An API server that takes no login, so each load ends at once.
fn refusing_server() -> String {
    let server = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = server.local_addr().expect("its address");
    thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(REFUSED);
        }
    });
    format!("http://{address}")
}

impl Login {
    fn new(name: &str, first: &str, second: &str) -> Self {
        Self::on(&refusing_server(), name, first, second)
    }

    fn on(server: &str, name: &str, first: &str, second: &str) -> Self {
        let own = format!("login-{name}-{}", std::process::id());
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(own);
        std::fs::create_dir(&dir).expect("a directory of its own");
        let user = |context: &str, then: &str| {
            let runs = dir.join(context);
            let program = dir.join(format!("{context}.sh"));
            let note = "at() { [ -t \"$1\" ] && echo yes || echo no; }";
            let text = format!(
                "{note}\necho \"$(at 0) $(at 2)\" >> '{}'\n{then}\n",
                runs.display()
            );
            std::fs::write(&program, text).expect("the program");
            format!(
                "  - name: {context}\n    user:\n      exec:\n        apiVersion: client.authentication.k8s.io/v1\n        interactiveMode: IfAvailable\n        command: sh\n        args: ['{}']\n",
                program.display()
            )
        };
        let context = |name: &str| {
            format!("  - name: {name}\n    context: {{cluster: none, user: {name}}}\n")
        };
        let config = format!(
            "apiVersion: v1\nkind: Config\ncurrent-context: first\nclusters:\n  - name: none\n    cluster: {{server: '{}'}}\ncontexts:\n{}{}users:\n{}{}",
            server,
            context("first"),
            context("second"),
            user("first", first),
            user("second", second),
        );
        std::fs::write(dir.join("config"), config).expect("the kubeconfig");
        Login { dir }
    }

    fn open(&self, env: &[(&str, &str)]) -> Screen {
        let config = self.dir.join("config");
        let run = self.dir.to_str().expect("utf-8");
        let own = [
            ("KUBECONFIG", config.to_str().expect("utf-8")),
            ("XDG_RUNTIME_DIR", run),
        ];
        Screen::open(&[&own, env].concat())
    }

    // What the program of `context` does from now on.
    fn change(&self, context: &str, old: &str, new: &str) {
        let program = self.dir.join(format!("{context}.sh"));
        let text = std::fs::read_to_string(&program).expect("the program");
        assert!(text.contains(old), "{text}");
        std::fs::write(&program, text.replace(old, new)).expect("the program");
    }

    fn runs(&self, context: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.dir.join(context)).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    // A load ends at its first refusal, while kube may still run the program for another request.
    fn settled_runs(&self, context: &str) -> usize {
        let end = Instant::now() + LIMIT;
        let mut runs = self.runs(context).len();
        while Instant::now() < end {
            thread::sleep(SETTLED);
            let now = self.runs(context).len();
            if now == runs {
                return runs;
            }
            runs = now;
        }
        panic!("the program is run again and again: {runs}");
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        let list = "k8rs/kubeconfigs";
        for file in ["first", "second", "first.sh", "second.sh", "config", list] {
            let _ = std::fs::remove_file(self.dir.join(file));
        }
        let _ = std::fs::remove_dir(self.dir.join("k8rs"));
        let _ = std::fs::remove_dir(&self.dir);
    }
}

fn switch(screen: &mut Screen) {
    screen.press("x");
    screen.until("second");
    screen.press("j\r");
}

#[test]
fn a_login_program_has_the_terminal_at_start_and_never_after_it() {
    let login = Login::new("terminal", TOKEN, TOKEN);
    let mut screen = login.open(&[]);
    screen.until("credentials");
    let first = login.runs("first");
    assert!(
        !first.is_empty() && first.iter().all(|run| run == "yes yes"),
        "{first:?}"
    );
    switch(&mut screen);
    screen.until("credentials");
    let second = login.runs("second");
    assert!(
        !second.is_empty() && second.iter().all(|run| run == "no no"),
        "{second:?}"
    );
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
    let left: Vec<_> = std::fs::read_dir(&login.dir).unwrap().collect();
    assert_eq!(left.len(), 5, "a file is left behind: {left:?}");
}

// The list of added files is read again for each connection.
#[test]
fn a_login_program_runs_only_while_its_file_is_on_the_list() {
    let login = Login::new("listed", TOKEN, TOKEN);
    let dir = login.dir.join("k8rs");
    std::fs::create_dir(&dir).expect("a directory for the list");
    let list = dir.join("kubeconfigs");
    let line = format!("{}\n", login.dir.join("config").display());
    std::fs::write(&list, &line).expect("the list");
    let mut screen = login.open(&[
        ("KUBECONFIG", "/nonexistent/config"),
        ("XDG_CONFIG_HOME", login.dir.to_str().expect("utf-8")),
    ]);
    screen.until("credentials");
    assert!(login.settled_runs("first") > 0, "an accepted file runs it");
    let runs = login.runs("first").len();
    std::fs::write(&list, "").expect("the list");
    screen.press("r");
    // As much of the sentence as stands on one line of the screen.
    screen.until("names a login program or a");
    screen.until("Press r to try again");
    // Only the header is drawn again.
    screen.press("r");
    screen.until("loading");
    screen.until("× error");
    assert_eq!(login.settled_runs("first"), runs);
    std::fs::write(&list, &line).expect("the list");
    screen.press("r");
    screen.until("credentials");
    assert!(login.runs("first").len() > runs, "accepted again");
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

// kube panics on half a character of UTF-16.
const HALF_A_CHARACTER: [u8; 3] = [0xff, 0xfe, b'A'];
const BROKEN: &str = "the kubeconfig is not valid YAML; check it with `kubectl config view`";

#[test]
fn a_kubeconfig_that_kube_panics_on_ends_the_start_with_the_reason() {
    let login = Login::new("half-start", TOKEN, TOKEN);
    std::fs::write(login.dir.join("config"), HALF_A_CHARACTER).expect("the kubeconfig");
    let mut screen = login.open(&[]);
    screen.until(&format!("k8rs: {BROKEN}"));
    assert_eq!(screen.exit_code(), Some(1));
}

#[test]
fn a_kubeconfig_that_kube_panics_on_ends_a_connection_with_the_reason() {
    let login = Login::new("half-switch", TOKEN, TOKEN);
    let mut screen = login.open(&[]);
    screen.until("credentials");
    screen.press("x");
    screen.until("second");
    std::fs::write(login.dir.join("config"), HALF_A_CHARACTER).expect("the kubeconfig");
    screen.press("j\r");
    screen.until("not valid YAML");
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

// The user of `context` becomes `user`, without a login program.
fn give_broken_user(login: &Login, context: &str, user: &str) {
    let file = login.dir.join("config");
    let text = std::fs::read_to_string(&file).expect("the kubeconfig");
    let named = format!("user: {context}}}");
    assert!(text.contains(&named), "{text}");
    let text = text.replace(&named, "user: broken}");
    let broken = format!("  - name: broken\n    user: {user}\n");
    std::fs::write(&file, text + &broken).expect("the kubeconfig");
}

// kube panics on this token.
fn break_token(login: &Login, context: &str) {
    give_broken_user(login, context, r#"{token: "made-up-bad\n"}"#);
}

// As much of the sentence as stands on one line of the screen.
const BAD_TOKEN: &str = "could not build the API client; the token of this";

#[test]
fn a_token_that_kube_panics_on_ends_the_start_with_the_reason() {
    let login = Login::new("token-start", TOKEN, TOKEN);
    break_token(&login, "first");
    let mut screen = login.open(&[]);
    let told = screen.until(BAD_TOKEN);
    assert!(told.ends_with(&format!("k8rs: {BAD_TOKEN}")), "{told:?}");
    assert!(
        !told.contains("made-up-bad") && !told.contains("valid header"),
        "{told:?}"
    );
    assert_eq!(screen.exit_code(), Some(1));
}

#[test]
fn a_token_that_kube_panics_on_ends_a_connection_with_the_reason() {
    let login = Login::new("token-switch", TOKEN, TOKEN);
    break_token(&login, "second");
    let mut screen = login.open(&[]);
    screen.until("credentials");
    switch(&mut screen);
    let told = screen.until(BAD_TOKEN);
    assert!(
        !told.contains("made-up-bad") && !told.contains("valid header"),
        "{told:?}"
    );
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

// Each try may open a browser.
#[test]
fn a_login_program_with_a_token_that_kube_panics_on_is_not_run_again_by_itself() {
    let token = TOKEN
        .replace("echo", "printf %s")
        .replace("made-up", "made-up-bad\\n");
    let login = Login::new("token-program", TOKEN, &token);
    let mut screen = login.open(&[]);
    screen.until("credentials");
    switch(&mut screen);
    let told = screen.until(BAD_TOKEN);
    assert!(!told.contains("made-up-bad"), "{told:?}");
    screen.until("Press r to try again");
    assert_eq!(login.runs("second"), ["no no"]);
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
    let left: Vec<_> = std::fs::read_dir(&login.dir).unwrap().collect();
    assert_eq!(left.len(), 5, "a file is left behind: {left:?}");
}

// As much of each sentence as stands on one line of the screen.
const BAD_CERTIFICATE: &str = "the client certificate or the client key is not";
const NOT_BUILT: &str = "could not build the API client:";

// Each try may open a browser. `told` is the reason on the screen.
fn is_not_run_again(login: &Login, told: &str) {
    let mut screen = login.open(&[]);
    screen.until("credentials");
    switch(&mut screen);
    let seen = screen.until(told) + &screen.until("to try again");
    assert!(seen.ends_with("Press r to try again"), "{seen:?}");
    assert!(!seen.contains("made-up"), "{seen:?}");
    let runs = login.runs("second");
    assert!(!runs.is_empty(), "the program did not run");
    screen.press("r");
    screen.until("to try again");
    assert_eq!(login.runs("second").len(), 2 * runs.len(), "r runs it once");
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

#[test]
fn a_login_program_with_a_broken_certificate_is_not_run_again_by_itself() {
    let certificate = r#""clientCertificateData":"made-up","clientKeyData":"-----BEGIN PRIVATE KEY----- made-up""#;
    let answer = TOKEN.replace(r#""token":"made-up""#, certificate);
    let login = Login::new("certificate-program", TOKEN, &answer);
    is_not_run_again(&login, BAD_CERTIFICATE);
}

#[test]
fn a_login_program_beside_a_name_that_cannot_be_sent_is_not_run_again_by_itself() {
    let login = Login::new("as-program", TOKEN, TOKEN);
    let file = login.dir.join("config");
    let text = std::fs::read_to_string(&file).expect("the kubeconfig");
    let user = "- name: second\n    user:\n";
    assert!(text.contains(user), "{text}");
    let text = text.replace(user, &format!("{user}      as: \"made-up\\n\"\n"));
    std::fs::write(&file, text).expect("the kubeconfig");
    is_not_run_again(&login, NOT_BUILT);
}

#[test]
fn a_broken_certificate_without_a_login_program_is_tried_again_by_itself() {
    let login = Login::new("certificate-file", TOKEN, TOKEN);
    // "-----BEGIN PRIVATE KEY----- made-up" in base64.
    let user = r#"{client-certificate-data: '', client-key-data: LS0tLS1CRUdJTiBQUklWQVRFIEtFWS0tLS0tIG1hZGUtdXA=}"#;
    give_broken_user(&login, "second", user);
    let mut screen = login.open(&[]);
    screen.until("credentials");
    switch(&mut screen);
    screen.until(BAD_CERTIFICATE);
    screen.until("Retrying every 30 s");
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

// The server refuses a login that is over at once, so every request runs the program.
#[test]
fn a_login_program_whose_login_is_refused_is_not_run_again_by_itself() {
    let login = Login::new("refused", OLD_TOKEN, OLD_TOKEN);
    let mut screen = login.open(&[]);
    for context in ["first", "second"] {
        screen.until("credentials");
        let end = screen.until("quit");
        assert!(end.contains("Press r to try again"), "{context}: {end:?}");
        let runs = login.settled_runs(context);
        screen.press("r");
        screen.until("program…");
        screen.until("to try again");
        assert!(login.runs(context).len() > runs, "{context}: r runs it");
        if context == "first" {
            switch(&mut screen);
        }
    }
}

// Resources and Analysis read lists of their own, each with its own tries.
#[test]
fn a_tab_opened_over_a_refused_login_does_not_run_the_program() {
    let login = Login::new("refused-tab", OLD_TOKEN, TOKEN);
    let mut screen = login.open(&[]);
    screen.until("to try again");
    for tab in ["6", "5"] {
        let runs = login.settled_runs("first");
        screen.press(tab);
        thread::sleep(SETTLED);
        assert_eq!(login.runs("first").len(), runs, "tab {tab}");
    }
}

#[test]
fn a_tab_opened_before_a_login_is_refused_does_not_run_the_program_after_it() {
    for tab in ["6", "5"] {
        let slow = format!("sleep 0.2; {OLD_TOKEN}");
        let login = Login::new(&format!("early-tab-{tab}"), &slow, TOKEN);
        let mut screen = login.open(&[]);
        screen.until("loading");
        screen.press(tab);
        screen.until_within(SLOW_LOGIN, "to try again");
        // A read that was on its way still ends its run.
        thread::sleep(SETTLED);
        let runs = login.runs("first").len();
        thread::sleep(2 * SETTLED);
        assert_eq!(login.runs("first").len(), runs, "tab {tab}");
    }
}

// Every watch would ask again, and each time run the program, whose login is over at once.
fn ends_in_the_notice_and_waits_for_r(name: &str, keys: &[&str]) {
    let refuses = Arc::new(AtomicBool::new(false));
    let server = small_cluster_until(refuses.clone());
    let login = Login::on(&server, &format!("begins-{name}"), OLD_TOKEN, TOKEN);
    let mut screen = login.open(&[]);
    screen.until("connected");
    for key in keys {
        screen.press(key);
        thread::sleep(SETTLED);
    }
    refuses.store(true, Relaxed);
    screen.until("Login needed.");
    let runs = login.settled_runs("first");
    refuses.store(false, Relaxed);
    thread::sleep(SETTLED);
    assert_eq!(login.runs("first").len(), runs, "nothing asks before r");
    screen.press("r");
    screen.until("● connected");
    assert!(login.runs("first").len() > runs, "r runs it");
}

#[test]
fn a_server_that_begins_to_refuse_ends_the_watches_of_overview() {
    ends_in_the_notice_and_waits_for_r("overview", &[]);
}

// Its watches stay open, so only what the drain asks can close the gate of the login program.
#[test]
fn a_drain_that_is_refused_while_it_waits_does_not_run_the_program_again_and_again() {
    let refuses = Arc::new(AtomicBool::new(false));
    let server = draining_cluster(refuses.clone());
    let login = Login::on(&server, "drain", OLD_TOKEN, TOKEN);
    let mut screen = login.open(&[]);
    screen.until("connected");
    screen.press("2");
    screen.until("drain");
    screen.press("i");
    screen.until("Dry-run passed");
    screen.press("worker-2\r");
    screen.until("stopping");
    refuses.store(true, Relaxed);
    // It asks after 1 s, and then after 2, 4 and 8 s more.
    thread::sleep(Duration::from_secs(2));
    let runs = login.runs("first").len();
    thread::sleep(Duration::from_millis(5500));
    assert_eq!(
        login.runs("first").len(),
        runs,
        "each poll runs the program"
    );
}

// The files that let the login program run.
fn open_gates(login: &Login) -> Vec<std::path::PathBuf> {
    let all = std::fs::read_dir(&login.dir).expect("the directory");
    let gates = all.flatten().map(|entry| entry.path().join("open"));
    gates.filter(|file| file.exists()).collect()
}

// Both read the object before the check that opens the gate for other writes.
#[test]
fn scale_and_edit_let_the_program_run_again() {
    for key in ["s", "m"] {
        let login = Login::on(&small_cluster(), &format!("key-{key}"), OLD_TOKEN, TOKEN);
        let mut screen = login.open(&[("KUBE_EDITOR", ""), ("EDITOR", "true")]);
        screen.until("connected");
        screen.press("6");
        screen.until("All 2 pods");
        let runs = login.settled_runs("first");
        for file in open_gates(&login) {
            std::fs::remove_file(file).expect("a closed gate");
        }
        screen.press(key);
        assert!(login.settled_runs("first") > runs, "{key} runs nothing");
    }
}

// Its login is over at once, so kube runs the program for every new try of a watch.
fn stops_after_a_few_runs(name: &str, answer: &'static [u8]) {
    // Four waits of a watch, the last of up to 13 s.
    const TRIES: Duration = Duration::from_secs(40);
    let fails = Arc::new(AtomicBool::new(false));
    let server = small_cluster_that_answers(fails.clone(), answer);
    let login = Login::on(&server, &format!("fails-{name}"), OLD_TOKEN, TOKEN);
    let mut screen = login.open(&[]);
    screen.until("connected");
    fails.store(true, Relaxed);
    screen.until("reconnecting");
    screen.until_within(TRIES, "Login needed.");
    let runs = login.settled_runs("first");
    fails.store(false, Relaxed);
    thread::sleep(2 * SETTLED);
    assert_eq!(login.runs("first").len(), runs, "nothing asks before r");
    screen.press("r");
    screen.until("● connected");
    assert!(login.runs("first").len() > runs, "r runs it");
}

#[test]
fn a_server_that_is_busy_ends_the_runs_of_a_login_that_is_over_at_once() {
    stops_after_a_few_runs("busy", BUSY);
}

#[test]
fn a_refusal_without_a_code_ends_the_runs_of_a_login_that_is_over_at_once() {
    stops_after_a_few_runs("no-code", REFUSED_WITHOUT_CODE);
}

#[test]
fn a_server_that_is_gone_ends_the_runs_of_a_login_that_is_over_at_once() {
    stops_after_a_few_runs("gone", GONE);
}

// kube keeps its login, so nothing runs and k8rs comes back without a key.
#[test]
fn a_login_that_is_still_good_waits_for_a_server_that_is_gone() {
    let fails = Arc::new(AtomicBool::new(false));
    let server = small_cluster_that_answers(fails.clone(), GONE);
    let login = Login::on(&server, "good-gone", LONG_TOKEN, TOKEN);
    let mut screen = login.open(&[]);
    screen.until("connected");
    let runs = login.settled_runs("first");
    fails.store(true, Relaxed);
    screen.until("reconnecting");
    // Longer than five tries.
    thread::sleep(Duration::from_secs(28));
    fails.store(false, Relaxed);
    let told = screen.until_within(Duration::from_secs(40), "● connected");
    assert!(!told.contains("Login needed."), "{told:?}");
    assert_eq!(login.runs("first").len(), runs);
}

#[test]
fn a_server_that_begins_to_refuse_ends_the_list_of_resources() {
    ends_in_the_notice_and_waits_for_r("list", &["6"]);
}

#[test]
fn a_server_that_begins_to_refuse_ends_the_lists_of_the_reports() {
    ends_in_the_notice_and_waits_for_r("reports", &["5"]);
}

#[test]
fn a_server_that_begins_to_refuse_ends_an_open_describe_view() {
    ends_in_the_notice_and_waits_for_r("describe", &["6", "d"]);
}

#[test]
fn a_server_that_begins_to_refuse_ends_an_open_yaml_view() {
    ends_in_the_notice_and_waits_for_r("yaml", &["6", "y"]);
}

#[test]
fn a_server_that_begins_to_refuse_a_token_is_asked_again_without_a_key() {
    let refuses = Arc::new(AtomicBool::new(false));
    let server = small_cluster_until(refuses.clone());
    let login = Login::on(&server, "begins-token", TOKEN, TOKEN);
    give_broken_user(&login, "first", "{token: made-up}");
    let mut screen = login.open(&[]);
    screen.until("connected");
    refuses.store(true, Relaxed);
    screen.until("× login expired");
    refuses.store(false, Relaxed);
    screen.until("● connected");
    assert!(login.runs("first").is_empty(), "it has no program");
}

#[test]
fn a_refused_token_without_a_login_program_is_tried_again_by_itself() {
    let login = Login::new("refused-token", TOKEN, TOKEN);
    give_broken_user(&login, "second", "{token: made-up}");
    let mut screen = login.open(&[]);
    screen.until("credentials");
    switch(&mut screen);
    screen.until("credentials");
    screen.until("Retrying every 30 s");
}

#[test]
fn r_after_a_refused_login_asks_the_program_for_a_new_one() {
    for (name, token) in [("long", LONG_TOKEN), ("endless", TOKEN)] {
        let server = small_cluster_until(Arc::new(AtomicBool::new(true)));
        let login = Login::on(&server, &format!("renew-{name}"), token, TOKEN);
        let mut screen = login.open(&[]);
        screen.until("loading");
        screen.press("6");
        screen.until("to try again");
        login.change("first", "made-up", NEW_LOGIN);
        screen.press("r");
        let told = screen.until("● connected");
        assert!(!told.contains("Login needed."), "{told:?}");
    }
}

#[test]
fn r_after_a_login_that_is_refused_later_asks_the_program_for_a_new_one() {
    let refuses = Arc::new(AtomicBool::new(false));
    let server = small_cluster_until(refuses.clone());
    let login = Login::on(&server, "renew-later", LONG_TOKEN, TOKEN);
    let mut screen = login.open(&[]);
    screen.until("connected");
    screen.press("6");
    screen.until("All 2 pods");
    refuses.store(true, Relaxed);
    screen.until("Login needed.");
    let runs = login.settled_runs("first");
    login.change("first", "echo '{", "exit 1; echo '{");
    screen.press("r");
    screen.until("gave no login");
    assert_eq!(
        login.runs("first").len(),
        runs + 1,
        "one run without a login"
    );
    login.change("first", "exit 1; ", "");
    login.change("first", "made-up", NEW_LOGIN);
    screen.press("r");
    screen.until("● connected");
}

#[test]
fn r_after_a_refused_token_reads_the_kubeconfig_again() {
    let server = small_cluster_until(Arc::new(AtomicBool::new(true)));
    let login = Login::on(&server, "renew-token", TOKEN, TOKEN);
    give_broken_user(&login, "first", "{token: made-up-old}");
    let mut screen = login.open(&[]);
    screen.until("Retrying every 30 s");
    let file = login.dir.join("config");
    let text = std::fs::read_to_string(&file).expect("the kubeconfig");
    std::fs::write(&file, text.replace("made-up-old", NEW_LOGIN)).expect("the kubeconfig");
    screen.press("r");
    screen.until("● connected");
}

#[test]
fn r_after_a_token_that_is_refused_later_reads_the_kubeconfig_again() {
    let refuses = Arc::new(AtomicBool::new(false));
    let server = small_cluster_until(refuses.clone());
    let login = Login::on(&server, "renew-token-later", TOKEN, TOKEN);
    give_broken_user(&login, "first", "{token: made-up-old}");
    let mut screen = login.open(&[]);
    screen.until("● connected");
    refuses.store(true, Relaxed);
    screen.until("then press r.");
    let file = login.dir.join("config");
    let text = std::fs::read_to_string(&file).expect("the kubeconfig");
    std::fs::write(&file, text.replace("made-up-old", NEW_LOGIN)).expect("the kubeconfig");
    screen.press("r");
    screen.until("● connected");
    assert!(login.runs("first").is_empty(), "it has no program");
}

#[test]
fn a_login_that_is_asked_for_again_does_not_get_the_terminal() {
    let login = Login::new("again", OLD_TOKEN, TOKEN);
    let mut screen = login.open(&[]);
    screen.until("credentials");
    let runs = login.runs("first");
    let before = runs.iter().take_while(|run| *run == "yes yes").count();
    assert!(before > 0 && before < runs.len(), "{runs:?}");
    assert!(runs[before..].iter().all(|run| run == "no no"), "{runs:?}");
}

#[test]
fn a_login_program_that_waits_leaves_the_screen_usable_and_ends_in_what_to_do() {
    let login = Login::new("waits", TOKEN, "sleep 100");
    let mut screen = login.open(&[("K8RS_TEST_LOGIN_LIMIT", "3")]);
    screen.until("credentials");
    switch(&mut screen);
    screen.until("program…");
    screen.press("?");
    screen.until("help");
    screen.press("?");
    screen.until("needed.");
    assert_eq!(login.runs("second"), ["no no"], "one try, then the answer");
    screen.press("r");
    screen.until("program…");
}

// Ctrl+C in an editor reaches the helper between kube and the program, which is in the group of k8rs.
#[test]
fn an_interrupt_for_the_editor_does_not_end_a_login() {
    let then = format!("kill -INT $PPID; kill -QUIT $PPID; sleep 0.3; {TOKEN}");
    let login = Login::new("interrupt", TOKEN, &then);
    let mut screen = login.open(&[]);
    screen.until("credentials");
    switch(&mut screen);
    screen.until_within(SLOW_LOGIN, "credentials");
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

// kube builds three clients and asks for a login up to three times for each.
#[test]
fn a_context_that_was_left_does_not_go_on_with_its_login() {
    let login = Login::new("left", TOKEN, &format!("sleep 1; {TOKEN}"));
    let mut screen = login.open(&[]);
    screen.until("credentials");
    switch(&mut screen);
    screen.until("program…");
    screen.press("x");
    screen.until("second");
    screen.press("k\r");
    screen.until("credentials");
    let runs = login.runs("second").len();
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(login.runs("second").len(), runs, "{runs} runs, then more");
}

#[test]
fn leaving_does_not_wait_for_a_login_program_and_ends_it() {
    let alive = r#"while sleep 0.1; do echo on >> "$0.alive"; done"#;
    let login = Login::new("leaves", TOKEN, alive);
    let mut screen = login.open(&[]);
    screen.until("credentials");
    switch(&mut screen);
    screen.until("program…");
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
    let file = login.dir.join("second.sh.alive");
    thread::sleep(Duration::from_millis(500));
    let size = || std::fs::metadata(&file).map_or(0, |m| m.len());
    let before = size();
    thread::sleep(Duration::from_millis(500));
    assert_eq!(size(), before, "the program goes on without k8rs");
    let _ = std::fs::remove_file(&file);
}

// What was sent is taken as it is; it may come after its head.
fn sent_body(stream: &mut std::net::TcpStream, mut request: String) -> String {
    while !request.ends_with('}') {
        let mut more = [0; 8192];
        let read = stream.read(&mut more).unwrap_or(0);
        request += &String::from_utf8_lossy(&more[..read]);
    }
    let (_, sent) = request.split_once("\r\n\r\n").expect("a body");
    sent.to_owned()
}

// A silent watch, which ends when its stream is dropped.
fn hold(stream: std::net::TcpStream, until: Arc<AtomicBool>) {
    thread::spawn(move || {
        while !until.load(Relaxed) {
            thread::sleep(Duration::from_millis(20));
        }
        drop(stream);
    });
}

fn small_cluster() -> String {
    small_cluster_until(Arc::default())
}

const WEB: &str = r#"{"apiVersion":"apps/v1","kind":"Deployment","metadata":{"name":"web","namespace":"lab","uid":"u-web","resourceVersion":"7"},"spec":{"replicas":2,"selector":{"matchLabels":{"app":"web"}},"template":{"metadata":{"labels":{"app":"web"}},"spec":{"containers":[{"name":"c","image":"busybox","env":[{"name":"A","value":"made-up-value"}]}]}}},"status":{"readyReplicas":2}}"#;
const VERSION: &str = r#"{"major":"1","minor":"37","gitVersion":"v1.37.0","gitCommit":"","gitTreeState":"","buildDate":"","goVersion":"","compiler":"","platform":""}"#;

// An API server with one Deployment, lab/web, which has a value k8rs hides. A watch stays silent.
// While `refuses` is set, the watches end and every request without `NEW_LOGIN` gets a 401.
fn small_cluster_until(refuses: Arc<AtomicBool>) -> String {
    small_cluster_that_answers(refuses, REFUSED)
}

// The same, with another answer than the 401.
fn small_cluster_that_answers(refuses: Arc<AtomicBool>, refusal: &'static [u8]) -> String {
    let list = |items: &str| {
        format!(
            r#"{{"apiVersion":"v1","kind":"List","metadata":{{"resourceVersion":"1"}},"items":[{items}]}}"#
        )
    };
    let (none, all) = (list(""), list(WEB));
    let server = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = server.local_addr().expect("its address");
    let body_of = move |path: &str| match path {
        "/version" => VERSION.to_owned(),
        "/apis/apps/v1/deployments" => all.clone(),
        "/apis/apps/v1/namespaces/lab/deployments/web" => WEB.to_owned(),
        "/api/v1/namespaces/kube-system" => {
            r#"{"apiVersion":"v1","kind":"Namespace","metadata":{"name":"kube-system"}}"#.to_owned()
        }
        _ => none.clone(),
    };
    thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            let mut request = [0; 8192];
            let read = stream.read(&mut request).unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..read]).into_owned();
            let target = request.split(' ').nth(1).unwrap_or_default();
            let (path, query) = target.split_once('?').unwrap_or((target, ""));
            let is_new = request.contains(NEW_LOGIN);
            if refuses.load(Relaxed) && !is_new {
                let _ = stream.write_all(refusal);
                continue;
            }
            if query.contains("watch=true") {
                let until = if is_new {
                    Arc::default()
                } else {
                    refuses.clone()
                };
                hold(stream, until);
                continue;
            }
            let mut body = body_of(path);
            if request.starts_with("PUT") {
                body = sent_body(&mut stream, request);
            }
            answer(&mut stream, &body);
        }
    });
    format!("http://{address}")
}

// An API server with one node and one pod on it, which stays although its eviction is accepted.
// While `refuses` is set, every request but a watch gets a 401; the watches stay silent.
fn draining_cluster(refuses: Arc<AtomicBool>) -> String {
    const NODE: &str = r#"{"apiVersion":"v1","kind":"Node","metadata":{"name":"worker-2","uid":"u-n"},"spec":{},"status":{"conditions":[{"type":"Ready","status":"True"}]}}"#;
    const POD: &str = r#"{"apiVersion":"v1","kind":"Pod","metadata":{"namespace":"lab","name":"web-1","uid":"u-p","ownerReferences":[{"apiVersion":"apps/v1","kind":"StatefulSet","name":"web","uid":"u-w","controller":true}]},"spec":{"nodeName":"worker-2","containers":[]},"status":{"phase":"Running"}}"#;
    let list = |items: &str| {
        format!(
            r#"{{"apiVersion":"v1","kind":"List","metadata":{{"resourceVersion":"1"}},"items":[{items}]}}"#
        )
    };
    let server = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = server.local_addr().expect("its address");
    thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            let mut request = [0; 8192];
            let read = stream.read(&mut request).unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..read]).into_owned();
            let target = request.split(' ').nth(1).unwrap_or_default();
            let (path, query) = target.split_once('?').unwrap_or((target, ""));
            if query.contains("watch=true") {
                hold(stream, Arc::default());
                continue;
            }
            if refuses.load(Relaxed) {
                let _ = stream.write_all(REFUSED);
                continue;
            }
            let body = match path {
                "/version" => VERSION.to_owned(),
                "/api/v1/nodes" => list(NODE),
                "/api/v1/nodes/worker-2" => NODE.to_owned(),
                "/api/v1/pods" => list(POD),
                "/api/v1/namespaces/lab/pods/web-1" => POD.to_owned(),
                "/api/v1/namespaces/lab/pods/web-1/eviction" => {
                    r#"{"kind":"Status","apiVersion":"v1","status":"Success","code":201}"#
                        .to_owned()
                }
                "/api/v1/namespaces/kube-system" => {
                    r#"{"apiVersion":"v1","kind":"Namespace","metadata":{"name":"kube-system"}}"#
                        .to_owned()
                }
                _ => list(""),
            };
            if !request.starts_with("GET") {
                sent_body(&mut stream, request);
            }
            answer(&mut stream, &body);
        }
    });
    format!("http://{address}")
}

fn answer(stream: &mut std::net::TcpStream, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

// k8rs on the small cluster, with a scratch `EDITOR` that does what `script` says; `$1` is the file.
struct Editing {
    dir: std::path::PathBuf,
}

impl Editing {
    fn new(name: &str, script: &str) -> Self {
        let own = format!("edit-{name}-{}", std::process::id());
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(own);
        std::fs::create_dir(&dir).expect("a directory of its own");
        let config = format!(
            "apiVersion: v1\nkind: Config\ncurrent-context: small\nclusters:\n  - name: small\n    cluster: {{server: '{}'}}\ncontexts:\n  - name: small\n    context: {{cluster: small, user: none}}\nusers:\n  - name: none\n    user: {{}}\n",
            small_cluster()
        );
        std::fs::write(dir.join("config"), config).expect("the kubeconfig");
        std::fs::write(dir.join("editor.sh"), script).expect("the editor");
        Editing { dir }
    }

    // Opens k8rs, goes to the Deployment and presses `m`; the shell runs `after` when k8rs is over.
    fn open(&self, after: &str) -> Screen {
        let config = self.dir.join("config");
        let editor = format!("sh {}", self.dir.join("editor.sh").display());
        let k8rs = env!("CARGO_BIN_EXE_k8rs");
        let program = match after {
            "" => format!("exec '{k8rs}'"),
            after => format!("'{k8rs}'; {after}"),
        };
        let mut screen = Screen::run(
            &program,
            &[
                ("KUBECONFIG", config.to_str().expect("utf-8")),
                ("XDG_RUNTIME_DIR", self.dir.to_str().expect("utf-8")),
                ("KUBE_EDITOR", ""),
                ("EDITOR", &editor),
            ],
        );
        screen.until("connected");
        screen.press("6");
        screen.until("All 2 pods");
        screen.press("m");
        screen
    }

    fn left(&self) -> Vec<String> {
        let all = std::fs::read_dir(&self.dir).expect("the directory");
        let names = all.flatten().map(|f| f.file_name());
        let names = names.map(|n| n.to_string_lossy().into_owned());
        names.filter(|n| n.starts_with("k8rs-")).collect()
    }
}

impl Drop for Editing {
    fn drop(&mut self) {
        for file in ["config", "editor.sh"] {
            let _ = std::fs::remove_file(self.dir.join(file));
        }
        let _ = std::fs::remove_dir(&self.dir);
    }
}

#[test]
fn m_opens_the_object_in_the_editor_and_nothing_of_it_is_left() {
    let script = r#"stat -c 'MO''DE %a %n' "$1"; grep made-up-value "$1"; touch "$1~"; sed -i 's/replicas: 2/replicas: 3/' "$1"; echo DO''NE"#;
    let editing = Editing::new("changes", script);
    let mut screen = editing.open("");
    let shown = screen.until("DONE");
    assert!(shown.contains("MODE 600 "), "{shown:?}");
    assert!(shown.contains("/deployment-web.yaml"), "{shown:?}");
    assert!(shown.contains("made-up-value"), "{shown:?}");
    let changes = screen.until("⏎ apply");
    assert!(changes.contains("<hidden · v reveals>") || !changes.contains("value:"));
    assert!(!changes.contains("made-up-value"), "{changes:?}");
    assert_eq!(editing.left().len(), 1, "the text may be wanted again");
    screen.press("\x1b");
    screen.until("filter");
    assert_eq!(editing.left(), [""; 0]);
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

#[test]
fn a_text_that_cannot_be_used_is_opened_again_and_goes_with_k8rs() {
    let script =
        r#"if grep '^my text: \[' "$1"; then echo AG''AIN; else echo 'my text: [' >> "$1"; fi"#;
    let editing = Editing::new("again", script);
    let mut screen = editing.open("");
    screen.until("not valid YAML");
    screen.until("m edit again");
    screen.press("m");
    screen.until("AGAIN");
    screen.until("not valid YAML");
    assert_eq!(editing.left().len(), 1);
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
    assert_eq!(editing.left(), [""; 0]);
}

#[test]
fn an_editor_that_changes_nothing_is_said_to_have_changed_nothing() {
    let editing = Editing::new("nothing", "true");
    let mut screen = editing.open("");
    screen.until("changes,");
    assert_eq!(editing.left(), [""; 0]);
}

#[test]
fn ctrl_c_in_the_editor_ends_the_editor_and_not_k8rs() {
    let editing = Editing::new("interrupt", "echo RE''ADY; sleep 20");
    let mut screen = editing.open("");
    screen.until("READY");
    screen.press("\x03");
    screen.until("ended");
    screen.until("q quit");
    assert_eq!(editing.left(), [""; 0]);
    let left = screen.child.try_wait().expect("wait");
    assert!(left.is_none(), "k8rs ended too: {left:?}");
    screen.press("q");
    assert_eq!(screen.exit_code(), Some(0), "q did not quit");
}

#[test]
fn an_interrupt_from_outside_still_ends_k8rs() {
    let k8rs = format!("'{}'; echo EX''IT $?", env!("CARGO_BIN_EXE_k8rs"));
    let mut screen = Screen::run(
        &k8rs,
        &[("K8RS_TEST_HAND_OVER", "kill -INT $PPID; sleep 5")],
    );
    screen.until("EXIT 130");
}

fn is_usable(stty: &str) -> bool {
    let words: Vec<&str> = stty.split_whitespace().collect();
    ["icanon", "echo", "isig"].iter().all(|w| words.contains(w))
}

#[test]
fn an_editor_that_leaves_the_terminal_raw_does_not_leave_the_shell_so() {
    let editing = Editing::new("raw", "stty raw -echo");
    let mut screen = editing.open("stty -a; echo DO''NE");
    screen.until("changes,");
    screen.until("q quit");
    screen.press("q");
    let shell = screen.until("DONE");
    assert!(is_usable(&shell), "{shell:?}");
}

#[test]
fn a_stop_ends_what_a_wrapper_started_but_nothing_that_left_the_terminal() {
    let script = r#"d=${0%/*}; setsid sleep 6 & echo $! > "$d/k8rs-apart"; sh -c 'echo $$ > "$0/k8rs-inner"; kill -TERM $1; sleep 20; :' "$d" $PPID; :"#;
    let editing = Editing::new("wrapper", script);
    let mut screen = editing.open("echo EX''IT $?");
    screen.until("EXIT 0");
    let alive = |name: &str| {
        let file = editing.dir.join(name);
        let pid = std::fs::read_to_string(&file).expect("the pid");
        let _ = std::fs::remove_file(&file);
        std::path::Path::new("/proc").join(pid.trim()).exists()
    };
    assert!(!alive("k8rs-inner"), "it goes on without k8rs");
    assert!(alive("k8rs-apart"), "such as a window of the editor");
    assert_eq!(editing.left(), [""; 0]);
}

#[test]
fn a_stop_ends_the_editor_and_leaves_a_usable_shell_and_no_file() {
    let script = r#"stty raw -echo; echo $$ > "${0%/*}/k8rs-pid"; kill -TERM $PPID; exec sleep 20"#;
    let editing = Editing::new("stop", script);
    let mut screen = editing.open("echo EX''IT $?; stty -a; echo DO''NE");
    screen.until("EXIT 0");
    let shell = screen.until("DONE");
    assert!(is_usable(&shell), "{shell:?}");
    assert_eq!(editing.left(), ["k8rs-pid"]);
    let file = editing.dir.join("k8rs-pid");
    let pid = std::fs::read_to_string(&file).expect("the pid");
    let _ = std::fs::remove_file(&file);
    let alive = std::path::Path::new("/proc").join(pid.trim()).exists();
    assert!(!alive, "the editor goes on without k8rs");
}
