use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::Context;
use kube::config::Kubeconfig;

use super::clashes::{Clashes, KubeFile, name_clashes};
use super::{ShellCommand, bounded, strip_control};

// Failures before the TUI starts: there is nothing to draw yet, so they go to stderr (exit 1).
pub enum SetupError {
    NoKubeconfig {
        looked_in: String,
    },
    UnknownContext {
        name: String,
        kubeconfig: String,
        available: Vec<String>,
    },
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
fn same_file_key(path: &Path) -> PathBuf {
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let resolved = dir.canonicalize().ok().zip(path.file_name());
    resolved.map_or_else(|| path.to_path_buf(), |(dir, name)| dir.join(name))
}

// Like kubectl: entries that do not exist are skipped, the first file to set a value wins. What
// that hides comes back as the clashes.
pub fn read_kubeconfig(
    paths: &[PathBuf],
    home: Option<&Path>,
) -> anyhow::Result<(Kubeconfig, Clashes)> {
    let read = |path: &PathBuf| {
        let shown = tilde(path, home);
        let config =
            Kubeconfig::read_from(path).with_context(|| format!("could not read {shown}"))?;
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

pub fn looked_in(env: Option<&OsStr>, paths: &[PathBuf], home: Option<&Path>) -> String {
    let state = |p: &PathBuf| {
        let found = if p.exists() { "found" } else { "missing" };
        format!("{} ({found})", tilde(p, home))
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
            Self::NoKubeconfig { looked_in } => format!(
                "no kubeconfig found\n\n  Looked in: {looked_in}\n  \
                 k8rs needs a kubeconfig to know which cluster to read.\n\n  \
                 For the local test cluster:  kind create cluster --name k8rs\n  \
                 Check yourself:              kubectl config current-context"
            ),
            Self::UnknownContext {
                name,
                kubeconfig,
                available,
            } => {
                let contexts = if available.is_empty() {
                    "none".to_owned()
                } else {
                    available.join(", ")
                };
                format!(
                    "context \"{}\" is not in {kubeconfig}\n\n  Contexts there: {contexts}\n  \
                     Check yourself:  kubectl config get-contexts",
                    bounded(name)
                )
            }
            Self::Other(err) => super::error_text(err),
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

    #[test]
    fn messages_name_what_is_missing_and_how_to_check() {
        let none = SetupError::NoKubeconfig {
            looked_in: "$KUBECONFIG (not set), ~/.kube/config (missing)".into(),
        };
        let text = none.message();
        assert!(text.starts_with("no kubeconfig found\n\n  Looked in: $KUBECONFIG (not set)"));
        assert!(text.contains("kubectl config current-context"));
        let unknown = SetupError::UnknownContext {
            name: "pr\x1bod".into(),
            kubeconfig: "~/.kube/config".into(),
            available: vec!["kind-k8rs".into()],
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
}
