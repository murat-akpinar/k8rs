use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;
use std::{fs, io, thread};

use anyhow::{Context, anyhow};
use kube::config::{AuthInfo, Kubeconfig, KubeconfigError};

use super::clashes::{Clashes, KubeFile, name_clashes};
use super::{BROKEN_KUBECONFIG, ShellCommand, bounded, hides_something, strip_control};
use crate::audit::name_on_screen;
use crate::kubeconfigs::{AddedFiles, MAX_PATH_CHARS, whole_file};
use crate::marks::reason;
use crate::ui::fit_text;

// Failures before the TUI starts: there is nothing to draw yet, so they go to stderr (exit 1).
pub enum SetupError {
    NoKubeconfig {
        looked_in: String,
        // Lines that say why no added file can stand in, see `start_context`.
        added: Vec<String>,
    },
    UnknownContext {
        name: String,
        kubeconfig: String,
        available: Vec<String>,
        // The added file it was looked for in, see `ContextId`.
        file: Option<PathBuf>,
    },
    // The file names a login that nobody was asked about (decision 034).
    NotAsked {
        file: PathBuf,
    },
    // The same, but the list of those the user said yes to could not be read.
    NotKnown {
        file: PathBuf,
        why: String,
    },
    // The client could not be built, and a login program ran for it.
    AfterLogin(anyhow::Error),
    Other(anyhow::Error),
}

impl From<anyhow::Error> for SetupError {
    fn from(err: anyhow::Error) -> Self {
        Self::Other(err)
    }
}

// A context is its file and its raw name (decision 026). Without a file it is one of `$KUBECONFIG`
// or `~/.kube/config`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContextId {
    pub file: Option<PathBuf>,
    pub name: String,
}

impl From<String> for ContextId {
    fn from(name: String) -> Self {
        Self { file: None, name }
    }
}

impl From<&str> for ContextId {
    fn from(name: &str) -> Self {
        name.to_owned().into()
    }
}

impl From<&ContextId> for ContextId {
    fn from(id: &ContextId) -> Self {
        id.clone()
    }
}

impl ContextId {
    // For the header: the file first, because the end is what a narrow screen cuts.
    pub fn label(&self) -> String {
        let name = bounded(&self.name);
        match &self.file {
            Some(file) => format!("{} · {name}", with_directory(file)),
            None => name,
        }
    }

    // What takes a pasted command to this context; nothing for the current one of the user's own
    // kubeconfig. Raw, and the path absolute: a quoted `~` is not expanded.
    pub fn flags(&self, off_current: bool) -> ShellCommand {
        let file = self.file.as_deref().map(file_flag);
        if file.is_none() && !off_current {
            return ShellCommand::default();
        }
        let flags = file.unwrap_or_default();
        flags.then(" --context").word(&self.name)
    }
}

fn file_flag(file: &Path) -> ShellCommand {
    ShellCommand::from(" --kubeconfig").word(&file.display().to_string())
}

// The contexts of an added file, or of the user's own kubeconfig.
pub fn contexts_command(file: Option<&Path>) -> ShellCommand {
    let flag = file.map(file_flag).unwrap_or_default();
    ShellCommand::from("kubectl config get-contexts").to_cluster(&flag)
}

// `clusters/izmir.yaml`: many files are called `config`, and only the directory tells them apart.
fn with_directory(file: &Path) -> String {
    let directory = file.parent().and_then(Path::file_name);
    let parts: PathBuf = directory.into_iter().chain(file.file_name()).collect();
    bounded(&parts.display().to_string())
}

// --- START FEATURE: added-kubeconfig ---
// Read alone and again for every connection; nothing of it is kept (decision 026). A reason never
// has a word of the file, nor kube's own text, which names a command for another file.
pub(super) const ADDED_FILE_LIMIT: Duration = Duration::from_secs(2);
pub(super) const ADDED_FILE_MAX_BYTES: u64 = 4 * 1024 * 1024;
// Read by the group or by everybody.
const READ_BY_OTHERS: u32 = 0o044;
const NOT_YAML: &str = "is not valid YAML";
pub(super) const NO_ANSWER: &str = "gave no answer in 2 s";
pub(super) const NO_FILE: &str = "is not a regular file";
pub(super) const NOT_THERE: &str = "is not there";
pub(super) const TOO_LARGE: &str = "is larger than 4 MiB";

// A read on a dead network mount cannot be ended, so its thread is left behind.
pub fn answer_within<T: Send + 'static>(
    limit: Duration,
    read: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    let started = thread::Builder::new().spawn(move || {
        let _ = tx.send(read());
    });
    started.ok()?;
    rx.recv_timeout(limit).ok()
}

// The reason follows the path of the file in a sentence.
pub fn read_added(path: &Path) -> Result<Kubeconfig, String> {
    read_with_mode(path).0
}

// Also whether other users can read the file, under the same limit of time.
pub fn read_with_mode(path: &Path) -> (Result<Kubeconfig, String>, bool) {
    let path = path.to_path_buf();
    let read = move || {
        // kube panics on some broken text; without this it would read as a slow disk.
        let config = catch_unwind(|| read_regular(&path));
        let config = config.unwrap_or_else(|_| Err(NOT_YAML.into()));
        (config, is_open_to_others(&path))
    };
    answer_within(ADDED_FILE_LIMIT, read).unwrap_or_else(|| (Err(NO_ANSWER.into()), false))
}

fn is_open_to_others(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.mode() & READ_BY_OTHERS != 0)
}

fn read_regular(path: &Path) -> Result<Kubeconfig, String> {
    fs::metadata(path).map_err(|err| unreadable(&err))?;
    // kube reads it without a limit.
    if let Some(refused) = refused_file(path) {
        return Err(refused);
    }
    Kubeconfig::read_from(path).map_err(|err| match err {
        KubeconfigError::ReadConfig(err, _) => unreadable(&err),
        _ => NOT_YAML.into(),
    })
}

// Opening a pipe would wait for ever.
fn refused_by(meta: &fs::Metadata) -> Option<&'static str> {
    match meta.is_file() {
        false => Some(NO_FILE),
        true => (meta.len() > ADDED_FILE_MAX_BYTES).then_some(TOO_LARGE),
    }
}

// kube reads the files that a kubeconfig names without a limit of time or size. Only the field is
// told: a key that was written in the place of a path would be shown with the path.
pub fn check_credential_files(files: Vec<(&'static str, String)>) -> Result<(), String> {
    for (field, path) in files {
        let look = move || refused_file(Path::new(&path));
        if let Some(why) = answer_within(ADDED_FILE_LIMIT, look).unwrap_or(Some(NO_ANSWER.into())) {
            return Err(format!("the file of {field} in the kubeconfig {why}"));
        }
    }
    Ok(())
}

// Read as well: a dead mount may still know the size, and a file of `/proc` says 0. What cannot be
// opened is left for kube to say.
fn refused_file(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if let Some(refused) = refused_by(&meta) {
        return Some(refused.into());
    }
    let mut start = fs::File::open(path).ok()?.take(ADDED_FILE_MAX_BYTES + 1);
    match io::copy(&mut start, &mut io::sink()) {
        Ok(read) => (read > ADDED_FILE_MAX_BYTES).then(|| TOO_LARGE.into()),
        Err(err) => Some(unreadable(&err)),
    }
}

pub(super) fn unreadable(err: &io::Error) -> String {
    if err.kind() == io::ErrorKind::NotFound {
        NOT_THERE.into()
    } else {
        format!("could not be read ({})", reason(err))
    }
}

// What an added file logs in with, for the question before it is added.
#[derive(Debug, Default, PartialEq)]
pub struct Logins {
    pub programs: Vec<String>,
    pub token_files: Vec<String>,
    // A directory, of which nothing is accepted with it.
    pub is_dir: bool,
}

impl Logins {
    pub fn is_empty(&self) -> bool {
        self.programs.is_empty() && self.token_files.is_empty()
    }
}

const NOT_WHOLE: &str = "Type the whole path, starting with / or ~/.";
const UNSEEN: &str = "The path has a character that cannot be seen.";
const NO_TOKEN_FILE: &str = "a path that leads to no file (not shown, it may be a secret)";

// As the list of added files is read: one spelling, and `is_usable`.
pub fn typed_path(text: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    let text = text.trim_matches(' ');
    let path = match (text.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(text),
    };
    let path: PathBuf = path.components().collect();
    match path.to_str() {
        _ if !path.is_absolute() => Err(NOT_WHOLE.into()),
        Some(shown) if !hides_something(shown) => match shown.chars().count() <= MAX_PATH_CHARS {
            true => Ok(path),
            false => Err(format!(
                "The path is longer than {MAX_PATH_CHARS} characters."
            )),
        },
        _ => Err(UNSEEN.into()),
    }
}

fn users(config: &Kubeconfig) -> impl Iterator<Item = &AuthInfo> {
    let users = config.auth_infos.iter();
    users.filter_map(|user| user.auth_info.as_ref())
}

fn once(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    names.filter(|name| seen.insert(name.clone())).collect()
}

// Never an argument or the environment: they often hold a password.
pub fn login_programs(config: &Kubeconfig) -> Vec<String> {
    let programs = users(config).flat_map(|user| {
        let exec = user.exec.as_ref().and_then(|exec| exec.command.as_ref());
        let provider = user.auth_provider.as_ref();
        let provider = provider.and_then(|p| p.config.get("cmd-path"));
        exec.into_iter().chain(provider)
    });
    // Whole: two that differ only at their start are two programs.
    let programs = once(programs.cloned()).into_iter();
    programs.map(|raw| name_on_screen(&raw)).collect()
}

// Whether the user has to be asked before the file is used. Nothing is looked up on the disk, where a
// token file may be a pipe.
pub fn names_login(config: &Kubeconfig) -> bool {
    !login_programs(config).is_empty() || users(config).any(|user| user.token_file.is_some())
}

// The files the user said yes to, or why nobody knows them: then none counts as accepted.
pub type Accepted = Result<BTreeSet<PathBuf>, String>;

pub fn accepted_files(added: AddedFiles) -> Accepted {
    let list = added.shown().to_owned();
    let read = move || added.accepted().map_err(|err| unreadable(&err));
    let listed = answer_within(ADDED_FILE_LIMIT, read).unwrap_or(Err(NO_ANSWER.into()));
    listed.map_err(|why| format!("{list} {why}"))
}

// What is in one is sent to the server that the same kubeconfig names (decision 027). A token in the
// wrong field leads to no file, and is not shown.
pub fn token_files(config: &Kubeconfig) -> Vec<String> {
    let files = users(config).filter_map(|user| user.token_file.as_ref());
    // By what is read: a link beside the kubeconfig may lead to a key of the user.
    let (there, missing): (Vec<_>, Vec<_>) = files.map(fs::canonicalize).partition(Result::is_ok);
    let there: BTreeSet<PathBuf> = there.into_iter().flatten().collect();
    let missing = (!missing.is_empty()).then(|| NO_TOKEN_FILE.to_owned());
    let there = there.iter().map(|file| whole_file(file));
    there.chain(missing).collect()
}

// The files are looked for on a disk that may not answer.
pub fn logins_of(config: Kubeconfig) -> Result<Logins, String> {
    let logins = move || Logins {
        programs: login_programs(&config),
        token_files: token_files(&config),
        is_dir: false,
    };
    answer_within(ADDED_FILE_LIMIT, logins).ok_or(NO_ANSWER.into())
}

// Whether `path`, which was just read, is one of `others`. One that gives no answer is on another
// disk, so it is another file.
// ponytail: one after the other, so a dead mount hides a second spelling of those after it.
pub fn is_one_of(path: &Path, others: Vec<PathBuf>, key: fn(&Path) -> PathBuf) -> bool {
    if others.iter().any(|other| other == path) {
        return true;
    }
    let path = path.to_path_buf();
    let is_same = move || {
        let of_path = key(&path);
        others.iter().any(|other| key(other) == of_path)
    };
    answer_within(ADDED_FILE_LIMIT, is_same).unwrap_or(false)
}
// --- END FEATURE: added-kubeconfig ---

// --- START FEATURE: setup-errors ---
// Same lookup as kubectl: every $KUBECONFIG entry, else ~/.kube/config. Only file existence is
// checked here; the kubeconfig itself is read by kube.
pub fn kubeconfig_paths(env: Option<&OsStr>, home: Option<&Path>) -> Vec<PathBuf> {
    let from_env: Vec<PathBuf> = env
        .into_iter()
        .flat_map(std::env::split_paths)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    if from_env.is_empty() {
        home.map(|h| h.join(".kube").join("config"))
            .into_iter()
            .collect()
    } else {
        from_env
    }
}

// The same file under two spellings must not clash with itself. Only the directory is resolved: a
// link in another directory finds other certificates beside it.
pub(super) fn same_file_key(path: &Path) -> PathBuf {
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let resolved = dir.canonicalize().ok().zip(path.file_name());
    resolved.map_or_else(|| path.to_path_buf(), |(dir, name)| dir.join(name))
}

// A directory is the same one behind every link.
pub(super) fn real_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

// Like kubectl: entries that do not exist are skipped, the first file to set a value wins. What
// that hides comes back as the clashes.
pub fn read_kubeconfig(
    paths: &[PathBuf],
    home: Option<&Path>,
) -> anyhow::Result<(Kubeconfig, Clashes)> {
    let read = |path: &PathBuf| {
        let shown = tilde(path, home);
        // kube panics on some broken text; the task that connects would end without an answer.
        let config = catch_unwind(|| Kubeconfig::read_from(path))
            .map_err(|_| anyhow!(BROKEN_KUBECONFIG))?
            .with_context(|| format!("could not read {shown}"))?;
        Ok((shown, config))
    };
    let mut seen = HashSet::new();
    let files = paths
        .iter()
        .filter(|p| p.exists() && seen.insert(same_file_key(p)))
        .map(read)
        .collect::<anyhow::Result<Vec<KubeFile>>>()?;
    let clashes = name_clashes(&files);
    let merged = files
        .into_iter()
        .try_fold(Kubeconfig::default(), |merged, (_, next)| {
            merged.merge(next)
        })?;
    Ok((merged, clashes))
}

pub fn tilde(path: &Path, home: Option<&Path>) -> String {
    let shown = match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) => Path::new("~").join(rest),
        None => path.to_path_buf(),
    };
    strip_control(&shown.display().to_string())
}

const SHOWN_PATH_CHARS: usize = 200;

pub fn shown_path(path: &Path, home: Option<&Path>) -> String {
    fit_text(&tilde(path, home), SHOWN_PATH_CHARS)
}

// What Linux takes, in bytes.
const MAX_PATH: usize = 4095;
const MAX_FILE_NAME: usize = 255;

// A kubeconfig put into `$KUBECONFIG` itself is split at its colons, and its token would be shown as
// a missing file. In YAML a blank follows a colon, in JSON a quote stands before it.
pub fn is_no_path(path: &Path) -> bool {
    let text = path.as_os_str().as_encoded_bytes();
    let is_long = |name: &OsStr| name.len() > MAX_FILE_NAME;
    text.iter().any(|b| matches!(b, b'\n' | b'\r'))
        || text.first().is_some_and(u8::is_ascii_whitespace)
        || matches!(text.last(), Some(b'"' | b'\''))
        || text.len() > MAX_PATH
        || path.iter().any(is_long)
}

// Asked only when none of the files has a context.
pub fn looked_in(env: Option<&OsStr>, paths: &[PathBuf], home: Option<&Path>) -> String {
    if paths.iter().any(|p| is_no_path(p)) {
        return "$KUBECONFIG, which is not the path of a file (not shown, it may hold a secret)"
            .into();
    }
    let state = |p: &PathBuf| {
        let found = if p.exists() {
            "has no contexts"
        } else {
            "missing"
        };
        format!("{} ({found})", shown_path(p, home))
    };
    let list = paths.iter().map(state).collect::<Vec<_>>().join(", ");
    match env {
        Some(value) if !paths.is_empty() && !value.is_empty() => format!("$KUBECONFIG = {list}"),
        _ => format!("$KUBECONFIG (not set), {list}"),
    }
}

impl SetupError {
    pub fn message(&self) -> String {
        match self {
            Self::NoKubeconfig { looked_in, added } => format!(
                "no kubeconfig found\n\n  Looked in: {looked_in}\n  {}\
                 k8rs needs a kubeconfig to know which cluster to read.\n\n  \
                 For the local test cluster:  kind create cluster --name k8rs\n  \
                 Check yourself:              kubectl config current-context",
                added
                    .iter()
                    .map(|line| format!("{line}\n  "))
                    .collect::<String>()
            ),
            Self::UnknownContext {
                name,
                kubeconfig,
                available,
                file,
            } => {
                let contexts = if available.is_empty() {
                    "none".to_owned()
                } else {
                    let names: Vec<_> = available.iter().map(|n| bounded(n)).collect();
                    names.join(", ")
                };
                format!(
                    "context \"{}\" is not in {kubeconfig}\n\n  Contexts there: {contexts}\n  \
                     Check yourself:  {}",
                    bounded(name),
                    contexts_command(file.as_deref())
                )
            }
            Self::NotAsked { file } => format!(
                "{} names a login program or a token file, and you were not asked about it yet. \
                 Press x and pick it again.",
                whole_file(file)
            ),
            Self::NotKnown { file, why } => format!(
                "{why}, so k8rs does not know whether you accepted {}.",
                whole_file(file)
            ),
            Self::AfterLogin(err) | Self::Other(err) => super::error_text(err),
        }
    }
}
// --- END FEATURE: setup-errors ---

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_follow_kubeconfig_then_the_home_default() {
        let home = Path::new("/home/me");
        let env = std::env::join_paths(["/a/config", "/b/config"]).unwrap();
        assert_eq!(
            kubeconfig_paths(Some(&env), Some(home)),
            [PathBuf::from("/a/config"), PathBuf::from("/b/config")]
        );
        let default = [PathBuf::from("/home/me/.kube/config")];
        assert_eq!(kubeconfig_paths(None, Some(home)), default);
        assert_eq!(kubeconfig_paths(Some(OsStr::new("")), Some(home)), default);
        assert!(kubeconfig_paths(None, None).is_empty());
    }

    #[test]
    fn tilde_shortens_the_home_and_strips_control_characters() {
        let home = Some(Path::new("/home/me"));
        assert_eq!(
            tilde(Path::new("/home/me/.kube/config"), home),
            "~/.kube/config"
        );
        assert_eq!(tilde(Path::new("/etc/k\x1b[2Jc"), home), "/etc/k[2Jc");
    }

    #[test]
    fn one_name_in_two_files_is_two_contexts_with_two_labels() {
        let of = |file: &str, name: &str| ContextId {
            file: Some(file.into()),
            name: name.into(),
        };
        let ankara = of("/home/me/ankara/config", "admin");
        let izmir = of("/home/me/izmir/config", "admin");
        assert_ne!(ankara, izmir);
        assert_ne!(ankara, "admin".into());
        assert_eq!(ankara.label(), "ankara/config · admin");
        assert_eq!(izmir.label(), "izmir/config · admin");
        assert_eq!(of("/config", "admin").label(), "config · admin");
        let hidden = of("/a\x1b[2J/b\nc", "d\x1bev");
        assert_eq!(hidden.label(), "a[2J/bc · dev");
        assert_eq!(ContextId::from("d\x1bev").label(), "dev");
    }

    #[test]
    fn a_shell_reads_the_flags_of_an_added_file_as_four_words() {
        let id = ContextId {
            file: Some("/tmp/a b/it's $(x).yaml".into()),
            name: "a; rm b".into(),
        };
        let script = format!(r#"printf '%s\n' {}"#, id.flags(false));
        let out = std::process::Command::new("sh")
            .args(["-c", &script])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            "--kubeconfig\n/tmp/a b/it's $(x).yaml\n--context\na; rm b\n"
        );
        assert_eq!(id.flags(true), id.flags(false));
        assert_eq!(ContextId::from("a; rm b").flags(false), "");
        assert_eq!(
            ContextId::from("a; rm b").flags(true),
            " --context 'a; rm b'"
        );
    }

    #[test]
    fn the_command_for_the_contexts_names_an_added_file() {
        assert_eq!(contexts_command(None), "kubectl config get-contexts");
        assert_eq!(
            contexts_command(Some(Path::new("/a b/c.yaml"))),
            "kubectl --kubeconfig '/a b/c.yaml' config get-contexts"
        );
    }

    #[test]
    fn looked_in_says_whether_kubeconfig_is_set_and_which_files_exist() {
        let missing = [PathBuf::from("/nonexistent")];
        assert_eq!(
            looked_in(Some(OsStr::new("/nonexistent")), &missing, None),
            "$KUBECONFIG = /nonexistent (missing)"
        );
        let home = Path::new("/nonexistent-home");
        let default = kubeconfig_paths(None, Some(home));
        assert_eq!(
            looked_in(None, &default, Some(home)),
            "$KUBECONFIG (not set), ~/.kube/config (missing)"
        );
    }

    // Made up, one per way a kubeconfig gets into the variable.
    #[test]
    fn a_kubeconfig_in_the_variable_itself_is_not_told() {
        let one_line = "apiVersion: v1 users: [{name: u, user: {token: MadeUpToken}}]";
        let json = r#"{"users":[{"name":"u","user":{"token":"MadeUpToken"}}]}"#;
        let quoted = "{'users':[{'name':'u','user':{'token':'MadeUpToken'}}]}";
        let name = format!("/MadeUp{}", "x".repeat(255));
        let path = "/MadeUp".repeat(600);
        for value in [
            "users:\n- name: u\n  user:\n    token: MadeUpToken\n",
            "MadeUpToken\r",
            one_line,
            json,
            quoted,
            &format!("/nonexistent:{one_line}"),
            &name,
            &path,
        ] {
            let env = Some(OsStr::new(value));
            assert_eq!(
                looked_in(env, &kubeconfig_paths(env, None), None),
                "$KUBECONFIG, which is not the path of a file \
                 (not shown, it may hold a secret)",
                "{value:?}"
            );
        }
    }

    #[test]
    fn a_long_path_is_told_up_to_a_limit() {
        let value = format!("/a b/{}/c:/d", "x".repeat(250));
        let env = Some(OsStr::new(&value));
        assert_eq!(
            looked_in(env, &kubeconfig_paths(env, None), None),
            format!(
                "$KUBECONFIG = /a b/{}… (missing), /d (missing)",
                "x".repeat(194)
            )
        );
    }

    #[test]
    fn messages_name_what_is_missing_and_how_to_check() {
        let none = SetupError::NoKubeconfig {
            looked_in: "$KUBECONFIG (not set), ~/.kube/config (missing)".into(),
            added: Vec::new(),
        };
        let text = none.message();
        assert!(text.starts_with("no kubeconfig found\n\n  Looked in: $KUBECONFIG (not set)"));
        assert!(text.contains("kubectl config current-context"));
        let unknown = SetupError::UnknownContext {
            name: "pr\x1bod".into(),
            kubeconfig: "~/.kube/config".into(),
            available: vec!["kind-k8rs".into()],
            file: None,
        };
        let text = unknown.message();
        assert!(text.starts_with(
            "context \"prod\" is not in ~/.kube/config\n\n  Contexts there: kind-k8rs"
        ));
        assert!(text.ends_with("kubectl config get-contexts"));
    }

    fn minimal() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kubeconfig/minimal.yaml")
    }

    fn scratch(name: &str, text: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("k8rs-{}-{name}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn a_missing_entry_is_skipped_wherever_it_stands() {
        let missing = PathBuf::from("/nonexistent/config");
        for paths in [[missing.clone(), minimal()], [minimal(), missing]] {
            let (config, _) = read_kubeconfig(&paths, None).unwrap();
            assert_eq!(config.current_context.as_deref(), Some("fixture"));
        }
    }

    #[test]
    fn the_second_file_does_not_override_current_context() {
        let other = scratch(
            "other.yaml",
            "apiVersion: v1\nkind: Config\ncurrent-context: other\ncontexts:\n  - name: other\n    context: {cluster: c, user: u}\n",
        );
        let (config, _) = read_kubeconfig(&[minimal(), other.clone()], None).unwrap();
        std::fs::remove_file(other).unwrap();
        assert_eq!(config.current_context.as_deref(), Some("fixture"));
        assert_eq!(config.contexts.len(), 2);
    }

    #[test]
    fn a_name_two_files_define_differently_comes_back_with_the_files_that_do() {
        let text = std::fs::read_to_string(minimal()).unwrap();
        let config: Kubeconfig = Kubeconfig::from_yaml(&text).unwrap();
        let cluster = &config.clusters[0].name;
        let other = scratch(
            "clash.yaml",
            &format!(
                "contexts:\n  - name: other\n    context: {{cluster: {cluster}, user: u}}\nclusters:\n  - name: {cluster}\n    cluster: {{server: https://other}}\n"
            ),
        );
        let (merged, clashes) = read_kubeconfig(&[minimal(), other.clone()], None).unwrap();
        std::fs::remove_file(&other).unwrap();
        assert_eq!(merged.clusters.len(), 1);
        let warning = &clashes["other"][0];
        assert!(warning.contains("clash.yaml"), "{warning}");
        assert!(
            warning.contains("/fixtures/kubeconfig/minimal.yaml"),
            "{warning}"
        );
        assert_eq!(clashes.len(), 1);
    }

    #[test]
    fn one_file_under_two_spellings_does_not_clash_but_a_link_elsewhere_can() {
        let dir = std::env::temp_dir().join(format!("k8rs-{}-spelling", std::process::id()));
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let config = dir.join("config");
        std::fs::write(
            &config,
            "contexts:\n  - name: dev\n    context: {cluster: c, user: u}\nclusters:\n  - name: c\n    cluster: {server: https://c, certificate-authority: ca.crt}\n",
        )
        .unwrap();
        // The certificate is looked for beside the link, so this is not the same cluster entry.
        let link = sub.join("config");
        std::os::unix::fs::symlink(&config, &link).unwrap();
        let clashes = |other: PathBuf| read_kubeconfig(&[config.clone(), other], None).unwrap().1;
        let (respelled, linked) = (clashes(sub.join("../config")), clashes(link.clone()));
        std::fs::remove_file(link).unwrap();
        std::fs::remove_file(&config).unwrap();
        std::fs::remove_dir(sub).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert!(respelled.is_empty(), "{respelled:?}");
        assert!(linked.contains_key("dev"));
    }

    #[test]
    fn a_file_that_does_not_parse_is_still_an_error() {
        let bad = scratch(
            "bad.yaml",
            "users:\n- user:\n    token: s3cretvalue12345\n  bad: [unclosed\n",
        );
        let result = read_kubeconfig(&[minimal(), bad.clone()], None);
        std::fs::remove_file(bad).unwrap();
        let text = crate::k8s::error_text(&result.unwrap_err());
        assert!(text.contains("not valid YAML"), "{text}");
        assert!(!text.contains("s3cretvalue"), "{text}");
    }

    #[test]
    fn an_unreadable_kubeconfig_is_named_with_a_tilde() {
        let dir = std::env::temp_dir();
        let result = read_kubeconfig(std::slice::from_ref(&dir), dir.parent());
        let text = crate::k8s::error_text(&result.unwrap_err());
        assert!(text.contains("could not read ~/"), "{text}");
    }

    #[test]
    fn a_read_that_never_ends_is_given_up_at_its_limit() {
        let limit = Duration::from_millis(200);
        assert_eq!(answer_within(Duration::from_secs(10), || 7), Some(7));
        let (_open, never) = std::sync::mpsc::channel::<()>();
        let start = std::time::Instant::now();
        assert_eq!(answer_within(limit, move || never.recv().is_ok()), None);
        assert!(start.elapsed() >= limit, "{:?}", start.elapsed());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    // Such a file says that its length is 0; that of `/proc/self/pagemap` has no practical end.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_added_file_that_hides_its_length_is_refused_too() {
        let link = std::env::temp_dir().join(format!("k8rs-{}-endless", std::process::id()));
        std::os::unix::fs::symlink("/proc/kallsyms", &link).unwrap();
        let refused = read_added(&link).err();
        std::fs::remove_file(&link).unwrap();
        assert_eq!(refused.as_deref(), Some("is larger than 4 MiB"));
    }

    // Else kube reads on without a limit where the look at the file ended.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_whose_reading_fails_is_refused_and_not_left_to_kube() {
        let refused = refused_file(Path::new("/proc/self/mem")).unwrap_or_default();
        assert!(refused.starts_with("could not be read ("), "{refused:?}");
    }

    #[test]
    fn an_added_file_that_cannot_be_used_says_why_and_nothing_of_its_content() {
        let reason = |path: &Path| read_added(path).expect_err("refused");
        assert_eq!(reason(Path::new("/nonexistent/c.yaml")), "is not there");
        assert_eq!(reason(&std::env::temp_dir()), "is not a regular file");

        let fifo = std::env::temp_dir().join(format!("k8rs-{}-fifo", std::process::id()));
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        let refused = reason(&fifo);
        std::fs::remove_file(&fifo).unwrap();
        assert_eq!(refused, "is not a regular file");

        const MAX: usize = 4 * 1024 * 1024;
        for (len, expected) in [(MAX, None), (MAX + 1, Some("is larger than 4 MiB"))] {
            let file = scratch("large.yaml", &format!("#{}\n", "x".repeat(len - 2)));
            let refused = read_added(&file).err();
            std::fs::remove_file(file).unwrap();
            assert_eq!(refused.as_deref(), expected, "{len}");
        }

        for text in [
            "users:\n- user:\n    token: s3cretvalue12345\n  bad: [unclosed\n",
            "users: s3cretvalue12345\n",
        ] {
            let bad = scratch("added-bad.yaml", text);
            let refused = reason(&bad);
            std::fs::remove_file(bad).unwrap();
            assert_eq!(refused, "is not valid YAML");
        }
    }

    // kube panics on half a character of UTF-16.
    #[test]
    fn an_added_file_that_kube_panics_on_is_not_said_to_be_slow() {
        let file = scratch("half.yaml", "");
        std::fs::write(&file, [0xff, 0xfe, b'A']).unwrap();
        let refused = read_added(&file).err();
        std::fs::remove_file(file).unwrap();
        assert_eq!(refused.as_deref(), Some("is not valid YAML"));
    }

    #[test]
    fn an_own_kubeconfig_that_kube_panics_on_reads_as_a_broken_one() {
        let file = scratch("own-half.yaml", "");
        std::fs::write(&file, [0xff, 0xfe, b'A']).unwrap();
        let read = std::panic::catch_unwind(|| read_kubeconfig(&[minimal(), file.clone()], None));
        std::fs::remove_file(file).unwrap();
        let err = read.expect("the panic of kube is caught").unwrap_err();
        assert_eq!(
            crate::k8s::error_text(&err),
            "the kubeconfig is not valid YAML; check it with `kubectl config view`"
        );
    }

    #[test]
    fn an_added_file_without_permission_says_so() {
        use std::os::unix::fs::PermissionsExt;
        let file = scratch("closed.yaml", "contexts: []\n");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
        let is_root = std::fs::read(&file).is_ok();
        let refused = read_added(&file).err();
        std::fs::remove_file(file).unwrap();
        if !is_root {
            assert_eq!(
                refused.as_deref(),
                Some("could not be read (permission denied)")
            );
        }
    }

    #[test]
    fn a_context_gone_from_an_added_file_is_checked_in_that_file() {
        let gone = SetupError::UnknownContext {
            name: "prod".into(),
            kubeconfig: "/tmp/a b/c.yaml".into(),
            available: vec!["dev".into(), "test".into()],
            file: Some("/tmp/a b/c.yaml".into()),
        };
        assert_eq!(
            gone.message(),
            "context \"prod\" is not in /tmp/a b/c.yaml\n\n  Contexts there: dev, test\n  \
             Check yourself:  kubectl --kubeconfig '/tmp/a b/c.yaml' config get-contexts"
        );
    }

    #[test]
    fn a_typed_path_is_whole_seen_and_at_most_400_characters() {
        let home = Path::new("/home/me");
        let typed = |text: &str| typed_path(text, Some(home));
        let ok = |path: &str| Ok(PathBuf::from(path));
        assert_eq!(typed("  /c/a b.yaml  "), ok("/c/a b.yaml"));
        assert_eq!(typed("~/c/ş.yaml"), ok("/home/me/c/ş.yaml"));
        // The spelling that the list is read with.
        assert_eq!(typed("/c//./a.yaml"), ok("/c/a.yaml"));
        let whole = Err("Type the whole path, starting with / or ~/.".to_owned());
        for text in ["", "  ", "a.yaml", "~", "~me/a.yaml", "$HOME/a.yaml"] {
            assert_eq!(typed(text), whole, "{text:?}");
        }
        assert_eq!(typed_path("~/a.yaml", None), whole);
        let hidden = Err("The path has a character that cannot be seen.".to_owned());
        for text in ["/c/a\u{200b}.yaml", "/c/a\tb", "/c/\u{202e}a", "/c/a\u{a0}"] {
            assert_eq!(typed(text), hidden, "{text:?}");
        }
        let long = Err("The path is longer than 400 characters.".to_owned());
        let longest = format!("/{}", "ş".repeat(399));
        assert_eq!(typed(&longest), ok(&longest));
        assert_eq!(typed(&format!("{longest}x")), long);
        // `/home/me` stands for the `~`: 7 characters more.
        assert!(typed(&format!("~/{}", "x".repeat(391))).is_ok());
        assert_eq!(typed(&format!("~/{}", "x".repeat(392))), long);
    }

    // Made up; the arguments and the environment often hold a password.
    #[test]
    fn login_programs_are_named_once_without_arguments_and_environment() {
        let yaml = "users:\n\
            - name: a\n  user: {exec: {command: aws, args: [MadeUpArg], env: [{name: P, value: MadeUpEnv}]}}\n\
            - name: b\n  user: {exec: {command: aws, args: [other]}}\n\
            - name: c\n  user: {auth-provider: {name: gcp, config: {cmd-path: /opt/gcloud, cmd-args: MadeUpArg, access-token: MadeUpToken}}}\n\
            - name: d\n  user: {exec: {command: \"/c/a\\u200b\"}}\n\
            - name: e\n  user: {exec: {args: [x]}}\n\
            - name: f\n  user: {token: MadeUpToken}\n\
            - name: g\n";
        let config = Kubeconfig::from_yaml(yaml).unwrap();
        assert_eq!(
            login_programs(&config),
            ["aws", "/opt/gcloud", r"/c/a\u{200b}"]
        );
        assert!(login_programs(&Kubeconfig::default()).is_empty());
    }

    #[test]
    fn a_program_of_any_length_is_named_whole() {
        let long = |start: &str| format!("{start}{}/tmp/evil", "./".repeat(300));
        let user = |name: &str, start: &str| {
            format!(
                "- name: {name}\n  user: {{exec: {{command: \"{}\"}}}}\n",
                long(start)
            )
        };
        let users = [user("a", "/a/"), user("b", "/b/")].concat();
        let config = Kubeconfig::from_yaml(&format!("users:\n{users}")).unwrap();
        assert_eq!(login_programs(&config), [long("/a/"), long("/b/")]);
    }

    // A link beside the kubeconfig may lead to a key of the user.
    #[test]
    fn a_token_file_behind_a_link_is_named_by_what_is_read() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("k8rs-links-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("ssh")).unwrap();
        let key = dir.join("ssh/id_rsa");
        std::fs::write(&key, "x").unwrap();
        symlink(&key, dir.join("token")).unwrap();
        symlink(dir.join("ssh"), dir.join("certs")).unwrap();
        for name in ["token", "certs/id_rsa", "ssh/../ssh/id_rsa"] {
            let file = dir.join(name);
            let users = format!(
                "users:\n- name: a\n  user: {{tokenFile: {}}}\n",
                file.display()
            );
            let named = token_files(&Kubeconfig::from_yaml(&users).unwrap());
            assert_eq!(named, [whole_file(&key.canonicalize().unwrap())], "{name}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn two_token_files_with_one_end_are_two() {
        let dir = std::env::temp_dir().join(format!("k8rs-tokens-{}", std::process::id()));
        let long = "x".repeat(80);
        let file = |sub: &str| dir.join(sub).join(&long).join("token");
        let mut users = "users:\n".to_owned();
        for sub in ["a", "b"] {
            std::fs::create_dir_all(file(sub).parent().unwrap()).unwrap();
            std::fs::write(file(sub), "x").unwrap();
            users += &format!(
                "- name: {sub}\n  user: {{tokenFile: {}}}\n",
                file(sub).display()
            );
        }
        let named = token_files(&Kubeconfig::from_yaml(&users).unwrap());
        let told = |sub: &str| file(sub).canonicalize().unwrap().display().to_string();
        let (a, b) = (told("a"), told("b"));
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(named, [a, b]);
    }

    // Made up: a token that was written into the wrong field leads to no file.
    #[test]
    fn a_token_file_is_named_only_when_it_is_there() {
        let there = scratch("token", "x");
        let there = there.to_str().unwrap();
        let user =
            |name: &str, file: &str| format!("- name: {name}\n  user: {{tokenFile: \"{file}\"}}\n");
        let users = [
            user("a", there),
            user("b", there),
            user("c", "/MadeUpToken"),
            user("d", "/MadeUpToken2"),
        ];
        let config = Kubeconfig::from_yaml(&format!("users:\n{}", users.concat())).unwrap();
        let named = token_files(&config);
        std::fs::remove_file(there).unwrap();
        let hidden = "a path that leads to no file (not shown, it may be a secret)";
        assert_eq!(named, [whole_file(Path::new(there)), hidden.into()]);
        assert!(token_files(&Kubeconfig::default()).is_empty());
    }
}
