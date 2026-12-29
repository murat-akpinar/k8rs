use std::fs::OpenOptions;
use std::process::{Command, Stdio};

// A write to /dev/full fails like one to a terminal that is gone.
fn exit_code_with_unwritable_stderr(args: &[&str]) -> Option<i32> {
    let full = OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full");
    let home = env!("CARGO_TARGET_TMPDIR");
    // setsid: without a controlling terminal the TUI cannot start, wherever the test runs.
    Command::new("setsid")
        .args(["--wait", env!("CARGO_BIN_EXE_k8rs")])
        .args(args)
        .env("KUBECONFIG", "tests/fixtures/kubeconfig/minimal.yaml")
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_STATE_HOME", home)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(full)
        .status()
        .expect("setsid runs")
        .code()
}

#[test]
fn an_error_that_cannot_be_printed_still_exits_with_1() {
    let code = exit_code_with_unwritable_stderr(&["--context", "missing"]);
    assert_eq!(code, Some(1));
}

#[test]
fn a_missing_terminal_with_an_unwritable_stderr_still_exits_with_1() {
    let code = exit_code_with_unwritable_stderr(&[]);
    assert_eq!(code, Some(1));
}

#[test]
fn a_wrong_argument_with_an_unwritable_stderr_still_exits_with_2() {
    let code = exit_code_with_unwritable_stderr(&["--no-such-flag"]);
    assert_eq!(code, Some(2));
}

#[test]
fn help_and_version_that_cannot_be_written_say_why_and_exit_with_1() {
    for arg in ["--help", "--version"] {
        let full = OpenOptions::new().write(true).open("/dev/full");
        let out = Command::new(env!("CARGO_BIN_EXE_k8rs"))
            .arg(arg)
            .stdout(full.expect("/dev/full"))
            .output()
            .expect("k8rs runs");
        let told = String::from_utf8_lossy(&out.stderr);
        assert!(told.contains("No space left on device"), "{told:?}");
        assert!(!told.contains("panicked"), "{told:?}");
        assert_eq!(out.status.code(), Some(1));
    }
}
