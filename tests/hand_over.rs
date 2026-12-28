// The trigger (`K8RS_TEST_HAND_OVER`) exists in debug builds only.
#![cfg(debug_assertions)]

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(5);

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
        let home = env!("CARGO_TARGET_TMPDIR");
        let run = format!(
            "stty rows 36 cols 120; exec '{}'",
            env!("CARGO_BIN_EXE_k8rs")
        );
        let mut child = Command::new("script")
            .args(["-qfec", &run, "/dev/null"])
            .env("K8RS_TEST_HAND_OVER", scratch)
            .envs(env.iter().copied())
            .env("KUBECONFIG", "tests/fixtures/kubeconfig/minimal.yaml")
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home)
            .env("XDG_STATE_HOME", home)
            .env("TERM", "xterm-256color")
            .env("SHELL", "/bin/sh")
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
        let end = Instant::now() + LIMIT;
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
