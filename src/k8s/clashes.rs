use std::collections::BTreeMap;

use k8s_openapi::serde::Serialize;
use k8s_openapi::serde_json::to_value;
use kube::config::{Kubeconfig, NamedContext};

use super::bounded;

// A kubeconfig file: its path as the screen shows it, and what it holds.
pub type KubeFile = (String, Kubeconfig);
// The warnings of every context that clashes, by the context's raw name.
pub type Clashes = BTreeMap<String, Vec<String>>;

// A longer path would lose its end, the file name, on a line of the picker.
const PATH_MAX: usize = 60;

// --- START FEATURE: name-clashes ---
// The first file wins for every name, so a context can reach a cluster its own file did not mean;
// writes are off there (decision 015). A warning names entries and files, never their content.
pub fn name_clashes(files: &[KubeFile]) -> Clashes {
    let names = files
        .iter()
        .flat_map(|(_, config)| config.contexts.iter().map(|c| &c.name));
    names
        .map(|name| (name.clone(), warnings(files, name)))
        .filter(|(_, warnings)| !warnings.is_empty())
        .collect()
}

fn warnings(files: &[KubeFile], context: &str) -> Vec<String> {
    let found = entries(files, |c| &c.contexts, |c| &c.name, context);
    let Some(&(home, used)) = found.first() else {
        return Vec::new();
    };
    let means_another =
        |&&(file, own): &&(usize, _)| !same(own, used) || !taken(files, file, own).is_empty();
    let path = |file: usize| path_end(&files[file].0);
    let other = found.iter().skip(1).find(means_another).map(|&(file, _)| {
        format!(
            "Context \"{}\" is in {first} and {}. The one in {first} is used.",
            bounded(context),
            path(file),
            first = path(home),
        )
    });
    let moved = taken(files, home, used).into_iter().map(|(what, from)| {
        format!(
            "This context is from {}, but its {what} is taken from {}. kubectl does the same.",
            path(home),
            path(from),
        )
    });
    other.into_iter().chain(moved).collect()
}

pub fn path_end(path: &str) -> String {
    let len = path.chars().count();
    if len <= PATH_MAX {
        return bounded(path);
    }
    let end: String = path.chars().skip(len + 1 - PATH_MAX).collect();
    format!("…{}", bounded(&end))
}

// The cluster and user that a context of `file` gets from another file, against what its own says.
fn taken(files: &[KubeFile], file: usize, context: &NamedContext) -> Vec<(String, usize)> {
    let Some(refs) = &context.context else {
        return Vec::new();
    };
    let clusters = entries(files, |c| &c.clusters, |c| &c.name, &refs.cluster);
    let user = refs.user.as_deref().unwrap_or_default();
    let users = entries(files, |c| &c.auth_infos, |u| &u.name, user);
    let named = |what: &str, name: &str| format!("{what} \"{}\"", bounded(name));
    let cluster = replaced_by(&clusters, file).map(|from| (named("cluster", &refs.cluster), from));
    let user = replaced_by(&users, file).map(|from| (named("user", user), from));
    cluster.into_iter().chain(user).collect()
}

// Every file that has an entry of this name, in the order of the merge.
fn entries<'a, T>(
    files: &'a [KubeFile],
    list: fn(&Kubeconfig) -> &Vec<T>,
    name: fn(&T) -> &String,
    wanted: &str,
) -> Vec<(usize, &'a T)> {
    let of = |config| list(config).iter().find(|x| name(x) == wanted);
    let numbered = files.iter().enumerate();
    numbered
        .filter_map(|(i, (_, config))| Some((i, of(config)?)))
        .collect()
}

// A file without an entry of its own may mean any of the others, so they must all agree.
fn replaced_by<T: Serialize>(found: &[(usize, &T)], file: usize) -> Option<usize> {
    let &(winner, used) = found.first()?;
    let own = found.iter().find(|(i, _)| *i == file);
    let agrees = own.map_or_else(
        || found.iter().all(|(_, x)| same(*x, used)),
        |(_, own)| same(*own, used),
    );
    (!agrees).then_some(winner)
}

// Kubeconfig entries have no `PartialEq`. What cannot be compared counts as different.
fn same<T: Serialize>(a: &T, b: &T) -> bool {
    matches!((to_value(a), to_value(b)), (Ok(a), Ok(b)) if a == b)
}
// --- END FEATURE: name-clashes ---

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::serde_json::{Value, from_value, json};

    fn file(path: &str, config: Value) -> KubeFile {
        (path.to_owned(), from_value(config).unwrap())
    }

    // One context, one cluster and one user, like a file kubeadm writes.
    fn one(path: &str, context: &str, server: &str, token: &str) -> KubeFile {
        let entry = json!({
            "contexts": [{"name": context, "context": {"cluster": "kubernetes", "user": "admin"}}],
            "clusters": [{"name": "kubernetes", "cluster": {"server": server}}],
            "users": [{"name": "admin", "user": {"token": token}}],
        });
        file(path, entry)
    }

    fn only(context: &str, warnings: &[&str]) -> Clashes {
        let warnings = warnings.iter().map(|w| (*w).to_owned()).collect();
        Clashes::from([(context.to_owned(), warnings)])
    }

    const CLUSTER: &str = "This context is from b, but its cluster \"kubernetes\" is taken from a. kubectl does the same.";
    const USER: &str =
        "This context is from b, but its user \"admin\" is taken from a. kubectl does the same.";

    #[test]
    fn a_cluster_name_with_other_content_marks_the_context_of_the_later_file_only() {
        let files = [
            one("a", "prod", "https://a", "t"),
            one("b", "dev", "https://b", "t"),
        ];
        assert_eq!(name_clashes(&files), only("dev", &[CLUSTER]));
    }

    #[test]
    fn a_user_name_with_other_content_is_named_without_its_token() {
        let files = [
            one("a", "prod", "https://a", "s3cret-one"),
            one("b", "dev", "https://a", "s3cret-two"),
        ];
        assert_eq!(name_clashes(&files), only("dev", &[USER]));
    }

    #[test]
    fn cluster_and_user_each_get_a_warning() {
        let files = [
            one("a", "prod", "https://a", "t"),
            one("b", "dev", "https://b", "u"),
        ];
        assert_eq!(name_clashes(&files), only("dev", &[CLUSTER, USER]));
    }

    #[test]
    fn a_context_name_with_other_content_is_a_clash() {
        let context = |namespace: &str| json!({"contexts": [{"name": "dev", "context": {"cluster": "c", "user": "u", "namespace": namespace}}]});
        let files = [file("a", context("one")), file("b", context("two"))];
        let text = "Context \"dev\" is in a and b. The one in a is used.";
        assert_eq!(name_clashes(&files), only("dev", &[text]));
    }

    // Two kubeadm files: the context reads the same in both, the cluster behind it does not.
    #[test]
    fn the_same_context_over_two_clusters_is_a_clash() {
        let files = [
            one("a", "admin@kubernetes", "https://a", "t"),
            one("b", "admin@kubernetes", "https://b", "t"),
        ];
        let text = "Context \"admin@kubernetes\" is in a and b. The one in a is used.";
        assert_eq!(name_clashes(&files), only("admin@kubernetes", &[text]));
    }

    #[test]
    fn the_same_content_no_shared_name_and_one_file_are_no_clash() {
        let a = || one("a", "prod", "https://a", "t");
        assert!(name_clashes(&[a(), one("b", "prod", "https://a", "t")]).is_empty());
        assert!(name_clashes(&[a(), a()]).is_empty());
        assert!(name_clashes(&[a()]).is_empty());
        assert!(name_clashes(&[]).is_empty());
        let other = json!({
            "contexts": [{"name": "dev", "context": {"cluster": "c", "user": "u"}}],
            "clusters": [{"name": "c", "cluster": {"server": "https://c"}}],
            "users": [{"name": "u", "user": {"token": "u"}}],
        });
        assert!(name_clashes(&[a(), file("b", other)]).is_empty());
    }

    #[test]
    fn a_file_of_contexts_only_clashes_when_the_other_files_disagree() {
        let contexts = || {
            file(
                "b",
                json!({"contexts": [{"name": "dev", "context": {"cluster": "kubernetes", "user": "admin"}}]}),
            )
        };
        let a = || one("a", "prod", "https://a", "t");
        assert!(name_clashes(&[a(), contexts()]).is_empty());
        let third = one("c", "test", "https://c", "t");
        let clashes = name_clashes(&[a(), contexts(), third]);
        assert_eq!(clashes["dev"], [CLUSTER]);
        assert!(clashes.contains_key("test") && !clashes.contains_key("prod"));
    }

    #[test]
    fn a_context_without_content_and_one_without_a_user_are_read() {
        let bare = json!({"contexts": [{"name": "empty"}, {"name": "dev", "context": {"cluster": "kubernetes"}}]});
        let files = [one("a", "prod", "https://a", "t"), file("b", bare)];
        assert!(name_clashes(&files).is_empty());
    }

    #[test]
    fn a_long_path_keeps_its_file_name() {
        let deep = |name: &str| format!("/{}/{name}", "deep/".repeat(30));
        assert_eq!(path_end("~/.kube/config"), "~/.kube/config");
        let shown = path_end(&deep("b.yaml"));
        assert!(
            shown.starts_with('…') && shown.ends_with("/b.yaml"),
            "{shown}"
        );
        assert_eq!(shown.chars().count(), PATH_MAX);
    }

    #[test]
    fn control_characters_of_a_name_stay_out_of_the_warning_but_the_key_is_raw() {
        let files = [
            one("a", "d\x1bev", "https://a", "t"),
            one("b", "d\x1bev", "https://b", "t"),
        ];
        let text = "Context \"dev\" is in a and b. The one in a is used.";
        assert_eq!(name_clashes(&files), only("d\x1bev", &[text]));
    }
}
