use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, stdout};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Command, Output};

use ratatui::crossterm::event::{
    DisableFocusChange, DisableMouseCapture, PopKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::style::Print;

// The terminal's keys as raw bytes; a read never waits. Opened anew, so the terminal of the shell
// k8rs was started from stays as it is: the setting belongs to this opening only.
pub fn keys() -> Result<File> {
    // std can only set it on a socket, but the call is the same for every file (FIONBIO).
    let tty = UnixStream::from(OwnedFd::from(File::open("/dev/tty")?));
    tty.set_nonblocking(true)?;
    Ok(File::from(OwnedFd::from(tty)))
}

// What a program that was cut off in the middle, such as vim or tmux, may have left on.
pub fn reset() -> Result<()> {
    // The cursor keys, the keypad and the colours, then xterm's way to report modified keys.
    const SOFT_RESET: &str = "\x1b[!p\x1b[>4m";
    execute!(
        stdout(),
        DisableMouseCapture,
        DisableFocusChange,
        PopKeyboardEnhancementFlags,
        Print(SOFT_RESET)
    )
}

// The settings of the terminal, such as echo and line editing, in the words of `stty`: std and
// crossterm have no way to read them. `None` when that program is missing.
pub fn mode() -> Option<String> {
    let read = stty("-g").ok().filter(|out| out.status.success())?;
    let mode = String::from_utf8(read.stdout).ok()?.trim().to_owned();
    (!mode.is_empty()).then_some(mode)
}

// A program that was cut off leaves its own, and crossterm would take them for those of the shell.
pub fn set_mode(mode: &str) -> Result<()> {
    let set = stty(mode)?;
    match set.status.success() {
        true => Ok(()),
        false => Err(Error::other("stty could not set the terminal")),
    }
}

fn stty(arg: &str) -> Result<Output> {
    let tty = File::open("/dev/tty")?;
    Command::new("stty").arg(arg).stdin(tty).output()
}

// Not through crossterm: after half a key sequence even its `poll` waits for the next key.
pub fn drop_keys() -> Result<()> {
    let mut keys = keys()?;
    let mut buffer = [0; 1024];
    loop {
        match keys.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) if err.kind() == ErrorKind::WouldBlock => return Ok(()),
            Err(err) => return Err(err),
        }
    }
}
