mod app;
mod theme;
mod ui;

use std::process::ExitCode;

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event};
use ratatui::crossterm::terminal::disable_raw_mode;

use crate::app::{App, handle_key};
use crate::theme::{Flavour, theme, truecolor};

const USAGE: &str = "\
k8rs - a read-only Kubernetes terminal UI

Usage: k8rs [OPTIONS]

Options:
      --theme <NAME>  latte, frappe, macchiato or mocha (default: mocha)
  -h, --help          Print help
  -V, --version       Print version";

#[derive(Debug, PartialEq)]
enum Command {
    Run(Flavour),
    Help,
    Version,
    Invalid(String),
}

fn parse(args: &[String]) -> Command {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] => Command::Run(Flavour::Mocha),
        ["-h" | "--help"] => Command::Help,
        ["-V" | "--version"] => Command::Version,
        ["--theme", name] => name.parse().map_or_else(
            |()| Command::Invalid(format!("unknown theme '{name}'")),
            Command::Run,
        ),
        ["--theme"] => Command::Invalid("--theme needs a name".into()),
        [arg, ..] => Command::Invalid(format!("unknown argument '{arg}'")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flavour = match parse(&args) {
        Command::Run(flavour) => flavour,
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
    let colorterm = std::env::var("COLORTERM").ok();
    let app = App::new(theme(flavour, truecolor(colorterm.as_deref())));
    // --- START FEATURE: terminal-lifecycle ---
    // try_init installs a panic hook that restores the terminal; restore() covers the normal
    // and error returns. try_init, not init: without a terminal (ssh without -t) init panics.
    let result = match ratatui::try_init() {
        Ok(mut terminal) => {
            let result = run(&mut terminal, app).map_err(|err| format!("terminal error: {err}"));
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
    };
    // --- END FEATURE: terminal-lifecycle ---
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("k8rs: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(terminal: &mut DefaultTerminal, mut app: App) -> std::io::Result<()> {
    while !app.quit {
        terminal.draw(|frame| ui::draw(frame, &app))?;
        #[cfg(debug_assertions)]
        if std::env::var_os("K8RS_TEST_PANIC").is_some() {
            panic!("K8RS_TEST_PANIC is set");
        }
        // Blocks until the next key or resize: no frame rate, no CPU use while idle.
        if let Event::Key(key) = event::read()? {
            handle_key(&mut app, key);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_run_theme_help_version_and_invalid() {
        assert_eq!(parse(&args(&[])), Command::Run(Flavour::Mocha));
        assert_eq!(
            parse(&args(&["--theme", "latte"])),
            Command::Run(Flavour::Latte)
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
            parse(&args(&["--nope"])),
            Command::Invalid("unknown argument '--nope'".into())
        );
    }
}
