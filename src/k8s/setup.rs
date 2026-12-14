use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::strip_control;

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
                    strip_control(name)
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
}
