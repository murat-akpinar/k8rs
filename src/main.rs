mod app;
mod certs;
mod k8s;
mod theme;
mod ui;

use std::process::ExitCode;

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event};
use ratatui::crossterm::terminal::disable_raw_mode;

use crate::app::{App, handle_key};
use crate::k8s::{
    NodeRow, Overview, PodRow, connect, error_text, fetch_overview, list_nodes, list_pods,
};
use crate::theme::{Flavour, theme, truecolor};

const USAGE: &str = "\
k8rs - a read-only Kubernetes terminal UI

Usage: k8rs [OPTIONS]

Options:
      --context <NAME>  kubeconfig context to use (default: current-context)
      --theme <NAME>    latte, frappe, macchiato or mocha (default: mocha)
  -h, --help            Print help
  -V, --version         Print version";

#[derive(Debug, PartialEq)]
struct Options {
    flavour: Flavour,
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
        flavour: Flavour::Mocha,
        context: None,
    };
    let mut args = args.iter().map(String::as_str).peekable();
    while let Some(arg) = args.next() {
        match (arg, args.next_if(|value| !value.starts_with('-'))) {
            ("-h" | "--help", _) => return Command::Help,
            ("-V" | "--version", _) => return Command::Version,
            ("--theme", Some(name)) => match name.parse() {
                Ok(flavour) => options.flavour = flavour,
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

type Loaded = (Overview, Vec<NodeRow>, Vec<PodRow>);

// All pods are loaded once; the namespace picker scopes them in memory until Live updates.
fn load(context: Option<&str>) -> anyhow::Result<Loaded> {
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let cluster = connect(context).await?;
        tokio::try_join!(
            fetch_overview(&cluster),
            list_nodes(&cluster.client),
            list_pods(&cluster.client, None)
        )
    })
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
    // TODO: Error states box: show these failures on screen instead of exiting.
    let (overview, nodes, pods) = match load(options.context.as_deref()) {
        Ok(loaded) => loaded,
        Err(err) => {
            eprintln!("k8rs: {}", error_text(&err));
            return ExitCode::FAILURE;
        }
    };
    let colorterm = std::env::var("COLORTERM").ok();
    let mut app = App::new(theme(options.flavour, truecolor(colorterm.as_deref())));
    app.overview = Some(overview);
    app.nodes = nodes;
    app.pods = pods;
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

    fn run(flavour: Flavour, context: Option<&str>) -> Command {
        Command::Run(Options {
            flavour,
            context: context.map(str::to_owned),
        })
    }

    #[test]
    fn parses_run_theme_context_help_version_and_invalid() {
        assert_eq!(parse(&args(&[])), run(Flavour::Mocha, None));
        assert_eq!(
            parse(&args(&["--theme", "latte"])),
            run(Flavour::Latte, None)
        );
        assert_eq!(
            parse(&args(&["--context", "kind-k8rs", "--theme", "frappe"])),
            run(Flavour::Frappe, Some("kind-k8rs"))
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
