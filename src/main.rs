use std::process::ExitCode;

const USAGE: &str = "\
k8rs - a read-only Kubernetes terminal UI

Usage: k8rs [OPTIONS]

Options:
  -h, --help     Print help
  -V, --version  Print version";

#[derive(Debug, PartialEq)]
enum Command {
    Help,
    Version,
    Unknown(String),
}

fn parse(args: &[String]) -> Command {
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help") => Command::Help,
        Some("-V" | "--version") => Command::Version,
        Some(other) => Command::Unknown(other.to_owned()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse(&args) {
        Command::Help => println!("{USAGE}"),
        Command::Version => println!("k8rs {}", env!("CARGO_PKG_VERSION")),
        Command::Unknown(arg) => {
            eprintln!("k8rs: unknown argument '{arg}'\n\n{USAGE}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_help_version_and_unknown() {
        assert_eq!(parse(&args(&[])), Command::Help);
        assert_eq!(parse(&args(&["--help"])), Command::Help);
        assert_eq!(parse(&args(&["-V"])), Command::Version);
        assert_eq!(parse(&args(&["--nope"])), Command::Unknown("--nope".into()));
    }
}
