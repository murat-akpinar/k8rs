use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const OWN: &str = "current-context: gone\ncontexts:\n- name: a\n  context: {cluster: k, user: u}\n";

struct Scratch(PathBuf);

impl Scratch {
    // Added files: one that is not there and one whose context `fixture` starts.
    fn new(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("start-{name}"));
        let added = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kubeconfig");
        fs::create_dir_all(dir.join("k8rs")).unwrap();
        let list = format!("/nonexistent/a.yaml\n{}/minimal.yaml\n", added.display());
        fs::write(dir.join("k8rs/kubeconfigs"), list).unwrap();
        fs::write(dir.join("own.yaml"), OWN).unwrap();
        Self(dir)
    }

    // What k8rs says when it ends. Without a controlling terminal the TUI cannot start.
    fn said(&self, script: &str) -> String {
        let out = Command::new("setsid")
            .args(["--wait", "sh", "-c", script])
            .env("K8RS", env!("CARGO_BIN_EXE_k8rs"))
            .env("HOME", &self.0)
            .env("XDG_CONFIG_HOME", &self.0)
            .env("XDG_STATE_HOME", &self.0)
            .current_dir(&self.0)
            .output()
            .expect("setsid runs");
        assert_eq!(out.status.code(), Some(1));
        String::from_utf8(out.stderr).unwrap()
    }
}

#[test]
fn an_added_file_starts_without_an_own_kubeconfig() {
    let dir = Scratch::new("added");
    let said = dir.said("KUBECONFIG=/nonexistent/c \"$K8RS\" </dev/null");
    assert!(said.contains("terminal"), "{said}");
    fs::write(dir.0.join("k8rs/kubeconfigs"), "").unwrap();
    let said = dir.said("KUBECONFIG=/nonexistent/c \"$K8RS\" </dev/null");
    let expected = "k8rs: no kubeconfig found\n\n  Looked in: $KUBECONFIG = /nonexistent/c (missing)\n  \
                    k8rs needs a kubeconfig to know which cluster to read.\n\n  \
                    For the local test cluster:  kind create cluster --name k8rs\n  \
                    Check yourself:              kubectl config current-context\n";
    assert_eq!(said, expected);
}

#[test]
fn a_context_of_an_added_file_is_not_found_by_the_flag() {
    let dir = Scratch::new("flag");
    let said = dir.said("KUBECONFIG=own.yaml \"$K8RS\" --context fixture </dev/null");
    let expected = "k8rs: context \"fixture\" is not in own.yaml\n\n  Contexts there: a\n";
    assert!(said.starts_with(expected), "{said}");
    let said = dir.said("KUBECONFIG=/nonexistent/c \"$K8RS\" --context fixture </dev/null");
    assert!(said.starts_with("k8rs: no kubeconfig found\n"), "{said}");
    assert!(!said.contains("Added files"), "{said}");
}

// Such a kubeconfig (`KUBECONFIG=<(…)`) can be read only once.
#[test]
fn an_own_kubeconfig_from_a_pipe_is_left_for_the_connection() {
    let dir = Scratch::new("pipe");
    let said = dir.said("cat own.yaml | KUBECONFIG=/dev/stdin \"$K8RS\"");
    let expected = "k8rs: context \"gone\" is not in /dev/stdin\n\n  Contexts there: a\n";
    assert!(said.starts_with(expected), "{said}");
}
