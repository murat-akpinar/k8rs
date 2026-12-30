use std::hash::{DefaultHasher, Hash, Hasher};

use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::serde_json::{Value, json};
use kube::api::DynamicObject;

use crate::audit::told_name;
use crate::follow::HASH_LABEL;
use crate::k8s::{bounded, cut_text};
use crate::ops::Target;
use crate::owner::Version;
use crate::restart::{number, paused, replacing};

// --- START FEATURE: undo-text ---
// Which version a rollout undo goes back to, and what the dialog says of it. The templates stay JSON:
// a field this k8s-openapi does not know would be lost on the way through its types.
#[derive(Clone, Debug, PartialEq)]
pub struct GoBack {
    pub revision: i64,
    // The name of its ReplicaSet, which its pods carry: an adopted one gives them no hash, and one that
    // is made again has another uid.
    pub replica_set: String,
    pub text: String,
    // The changed ones first.
    pub images: Vec<Image>,
    // Tells one template, change cause and set of current images from another; they can hold
    // passwords.
    pub content: u64,
}

// The pod the key was pressed on, with the uid of its ReplicaSet.
#[derive(Clone, Debug, PartialEq)]
pub struct FailingPod {
    pub name: String,
    pub replica_set: String,
}

// Of one container; it can be in only one of the two versions.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub container: String,
    pub old: Option<String>,
    pub new: Option<String>,
    // Of the raw names: `old` and `new` are cut and can read the same.
    pub changed: bool,
}

pub const REVISION: &str = "deployment.kubernetes.io/revision";
const CHANGE_CAUSE: &str = "kubernetes.io/change-cause";

pub fn revision(meta: &ObjectMeta) -> Option<i64> {
    meta.annotations.as_ref()?.get(REVISION)?.parse().ok()
}

fn change_cause(object: &DynamicObject) -> Option<String> {
    let annotations = object.metadata.annotations.as_ref()?;
    annotations.get(CHANGE_CAUSE).cloned()
}

// The owned version with the highest number below `now`.
pub fn previous_version<'a>(owner: &str, now: i64, all: &'a [Version]) -> Option<&'a Version> {
    all.iter()
        .filter(|v| v.owner.as_deref() == Some(owner) && v.revision < now && v.revision > 0)
        .max_by_key(|v| v.revision)
}

// Without the label that the Deployment controller adds to each version; kubectl takes it out too.
fn previous_template(rs: &DynamicObject) -> Value {
    let template = rs.data.pointer("/spec/template");
    let mut template = template.cloned().unwrap_or_default();
    let labels = template.pointer_mut("/metadata/labels");
    if let Some(labels) = labels.and_then(Value::as_object_mut) {
        labels.remove(HASH_LABEL);
    }
    template
}

// Why nothing can go back now, before the versions are read.
pub fn ready(name: &str, deploy: &DynamicObject) -> Result<(), String> {
    if paused(&deploy.data) {
        return Err(format!(
            "The rollout of {name} is paused, so going back would do nothing until it is resumed."
        ));
    }
    // Its revision is still the one from before that change.
    let read = number(&deploy.data, "/status/observedGeneration", 0);
    match read < deploy.metadata.generation.unwrap_or(0) {
        true => Err(not_read_yet(name)),
        false => Ok(()),
    }
}

pub fn not_read_yet(name: &str) -> String {
    format!(
        "Kubernetes has not finished reading the last change of {name} yet. \
         Close this and try again in a moment."
    )
}

// The version to go back to; `failing` is refused when it is not of the current one any more.
pub fn choose<'a>(
    target: &Target,
    deploy: &DynamicObject,
    all: &'a [Version],
    failing: Option<&FailingPod>,
) -> Result<&'a Version, String> {
    let name = target.label();
    let now = revision(&deploy.metadata).unwrap_or(0);
    let current = |uid: &str| all.iter().any(|v| v.uid == uid && v.revision == now);
    if let Some(pod) = failing.filter(|pod| !current(&pod.replica_set)) {
        return Err(not_newest(&pod.name, &name));
    }
    previous_version(&target.uid, now, all).ok_or_else(|| no_previous(&name))
}

// The change it makes to the Deployment is the second of the two; it can hold passwords.
pub fn go_back(target: &Target, deploy: &DynamicObject, rs: &DynamicObject) -> (GoBack, Value) {
    let name = target.label();
    let (template, cause) = (previous_template(rs), change_cause(rs));
    let revision = revision(&rs.metadata).unwrap_or(0);
    let now = deploy.data.pointer("/spec/template");
    let mut hasher = DefaultHasher::new();
    let current = containers(now.unwrap_or(&Value::Null));
    (template.to_string(), &cause, current).hash(&mut hasher);
    let to = GoBack {
        revision,
        replica_set: rs.metadata.name.clone().unwrap_or_default(),
        text: format!(
            "{name} goes back to its previous version, revision {revision}. {}",
            replacing(&name, &deploy.data)
        ),
        images: images(now.unwrap_or(&Value::Null), &template),
        content: hasher.finish(),
    };
    (to, patch(deploy, template, cause))
}

pub fn no_previous(name: &str) -> String {
    format!("{name} has no previous version to go back to.")
}

pub fn not_newest(pod: &str, name: &str) -> String {
    let pod = bounded(pod);
    format!("{pod} is not of the newest version of {name}, so going back would not help it.")
}

// For the key of a popup.
pub fn image_text(rs: &DynamicObject) -> String {
    let template = rs.data.pointer("/spec/template");
    let all = containers(template.unwrap_or(&Value::Null));
    let images: Vec<String> = all.iter().map(|(_, image)| told_name(image)).collect();
    cut_text(&images.join(", "))
}

// `$patch` because a merge would keep the containers and labels that only the newer version has. The
// `resourceVersion` makes the server refuse it when anybody changed the Deployment since it was read.
fn patch(deploy: &DynamicObject, mut template: Value, cause: Option<String>) -> Value {
    template["$patch"] = "replace".into();
    let meta = &deploy.metadata;
    let mut patch = json!({
        "metadata": { "uid": meta.uid, "resourceVersion": meta.resource_version },
        "spec": { "template": template },
    });
    // `rollout history` shows it for the version; without one there, the newer one's has to go.
    if change_cause(deploy) != cause {
        patch["metadata"]["annotations"] = json!({ CHANGE_CAUSE: cause });
    }
    patch
}

fn containers(template: &Value) -> Vec<(&str, &str)> {
    let lists = ["containers", "initContainers"];
    let all = lists.map(|list| template.pointer(&format!("/spec/{list}")));
    let all = all.into_iter().flatten().filter_map(Value::as_array);
    all.flatten()
        .filter_map(|c| Some((c["name"].as_str()?, c["image"].as_str().unwrap_or_default())))
        .collect()
}

fn images(now: &Value, was: &Value) -> Vec<Image> {
    let (now, was) = (containers(now), containers(was));
    let raw = |all: &[(&str, &str)], name: &str| {
        let found = all.iter().find(|(n, _)| *n == name);
        found.map(|(_, image)| image.to_string())
    };
    let back = was.iter().filter(|(n, _)| raw(&now, n).is_none());
    let names = now.iter().chain(back).map(|(name, _)| *name);
    let mut images: Vec<Image> = names
        .map(|name| {
            let (old, new) = (raw(&now, name), raw(&was, name));
            Image {
                container: bounded(name),
                changed: old != new,
                old: old.as_deref().map(told_name),
                new: new.as_deref().map(told_name),
            }
        })
        .collect();
    images.sort_by_key(|i| !i.changed);
    images
}
// --- END FEATURE: undo-text ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::Workload;
    use k8s_openapi::serde_json::{from_value, json};

    fn template(hash: Option<&str>, containers: Value) -> Value {
        let mut labels = json!({"app": "web"});
        if let Some(hash) = hash {
            labels["pod-template-hash"] = hash.into();
        }
        json!({"metadata": {"labels": labels}, "spec": {"containers": containers}})
    }

    fn one(image: &str) -> Value {
        json!([{"name": "web", "image": image}])
    }

    fn deploy(revision: &str, containers: Value) -> DynamicObject {
        from_value(json!({
            "metadata": {"name": "web", "namespace": "lab", "uid": "u-web", "generation": 4,
                "resourceVersion": "77",
                "annotations": {"deployment.kubernetes.io/revision": revision, "mine": "new",
                    "kubernetes.io/change-cause": "second"}},
            "spec": {"replicas": 2, "template": template(None, containers)},
            "status": {"observedGeneration": 4},
        }))
        .unwrap()
    }

    fn rs(revision: Option<&str>, owner: &str, containers: Value) -> DynamicObject {
        let mut rs = json!({
            "metadata": {"name": "web-1", "namespace": "lab", "uid": format!("u-{revision:?}"),
                "annotations": {"mine": "old", "kubernetes.io/change-cause": "first"},
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "Deployment", "name": "web",
                    "uid": owner, "controller": true}]},
            "spec": {"template": template(Some("5f"), containers)},
        });
        if let Some(revision) = revision {
            rs["metadata"]["annotations"]["deployment.kubernetes.io/revision"] = revision.into();
        }
        from_value(rs).unwrap()
    }

    fn target() -> Target {
        Target {
            kind: Workload::Deployment,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u-web".into(),
        }
    }

    fn version(revision: i64, owner: &str) -> Version {
        Version {
            uid: format!("rs-{revision}"),
            name: format!("web-{revision}"),
            owner: Some(owner.into()),
            revision,
        }
    }

    #[test]
    fn the_previous_version_is_the_highest_owned_revision_below_the_current_one() {
        let now = deploy("10", one("d"));
        let all = [2, 9, 10, 11, 3, 0].map(|n| version(n, "u-web"));
        let was = choose(&target(), &now, &all, None).unwrap();
        assert_eq!(was.revision, 9);
        let none = Err("lab/web has no previous version to go back to.".to_owned());
        let others = [version(9, "u-other"), version(10, "u-web")];
        assert_eq!(choose(&target(), &now, &others, None), none);
        assert_eq!(choose(&target(), &now, &[], None), none);
        assert_eq!(choose(&target(), &now, &[version(0, "u-web")], None), none);
    }

    #[test]
    fn a_pod_that_is_not_of_the_current_version_any_more_does_not_go_back() {
        let all = [version(2, "u-web"), version(3, "u-web")];
        let of = |replica_set: &str| FailingPod {
            name: "web-1-x".into(),
            replica_set: replica_set.into(),
        };
        let now = deploy("3", one("a"));
        assert!(choose(&target(), &now, &all, Some(&of("rs-3"))).is_ok());
        let why = "web-1-x is not of the newest version of lab/web, so going back would not \
                   help it.";
        for gone in ["rs-2", "rs-9"] {
            let said = choose(&target(), &now, &all, Some(&of(gone)));
            assert_eq!(said.unwrap_err(), why);
        }
    }

    #[test]
    fn the_template_goes_back_whole_without_the_hash_label() {
        let containers = json!([{"name": "web", "image": "a", "fieldOfTomorrow": {"x": 1}}]);
        let was = previous_template(&rs(Some("1"), "u-web", containers.clone()));
        assert_eq!(was, template(None, containers));
    }

    #[test]
    fn a_template_or_a_cause_that_changed_is_another_version() {
        let now = deploy("2", one("b"));
        let of = |rs: &DynamicObject| go_back(&target(), &now, rs).0;
        let was = rs(Some("1"), "u-web", one("a"));
        let mut other = was.clone();
        other.metadata.resource_version = Some("9".into());
        assert_eq!(of(&other), of(&was));
        other.data["spec"]["template"]["spec"]["serviceAccountName"] = "admin".into();
        assert_ne!(of(&other), of(&was));
        let mut other = was.clone();
        other.metadata.annotations = None;
        assert_ne!(of(&other), of(&was));
    }

    #[test]
    fn the_dialog_says_the_revision_what_kubernetes_does_and_the_image() {
        let was = rs(Some("1"), "u-web", one("busybox:1.36.1"));
        let now = deploy("2", one("busybox:doesnotexist"));
        let (to, _) = go_back(&target(), &now, &was);
        assert_eq!(to.revision, 1);
        assert_eq!(
            to.text,
            "lab/web goes back to its previous version, revision 1. Kubernetes replaces the 2 \
             pods of lab/web with new ones, a few at a time."
        );
        let image = |container: &str, old: Option<&str>, new: Option<&str>| Image {
            container: container.into(),
            old: old.map(Into::into),
            new: new.map(Into::into),
            changed: old != new,
        };
        let change = image("web", Some("busybox:doesnotexist"), Some("busybox:1.36.1"));
        assert_eq!(to.images, [change]);
        let mut now = deploy(
            "2",
            json!([{"name": "log", "image": "l:1"}, {"name": "gone", "image": "g"},
                {"name": "web", "image": "b\u{1b}[2J"}]),
        );
        now.data["spec"]["strategy"] = json!({"type": "Recreate"});
        let mut was = rs(
            Some("1"),
            "u-web",
            json!([{"name": "log", "image": "l:1"}, {"name": "web", "image": "a"}]),
        );
        was.data["spec"]["template"]["spec"]["initContainers"] =
            json!([{"name": "init", "image": "i"}]);
        let (to, _) = go_back(&target(), &now, &was);
        assert_eq!(image_text(&was), "l:1, a, i");
        assert!(
            to.text.ends_with("In between the app is down."),
            "{}",
            to.text
        );
        assert_eq!(
            to.images,
            [
                image("gone", Some("g"), None),
                image("web", Some(r"b\u{1b}[2J"), Some("a")),
                image("init", None, Some("i")),
                image("log", Some("l:1"), Some("l:1")),
            ]
        );
    }

    #[test]
    fn an_image_that_differs_only_in_what_it_hides_is_not_the_same_in_both() {
        let (now, was) = (deploy("2", one("a:1\u{200b}")), one("a:1"));
        let (to, _) = go_back(&target(), &now, &rs(Some("1"), "u-web", was));
        assert_eq!(to.images[0].old.as_deref(), Some(r"a:1\u{200b}"));
        assert_eq!(to.images[0].new.as_deref(), Some("a:1"));
    }

    #[test]
    fn what_cannot_go_back_is_refused_with_a_sentence() {
        let why = |now: &DynamicObject| ready("lab/web", now).unwrap_err();
        let now = deploy("2", one("b"));
        assert_eq!(ready("lab/web", &now), Ok(()));
        let mut paused = now.clone();
        paused.data["spec"]["paused"] = true.into();
        assert_eq!(
            why(&paused),
            "The rollout of lab/web is paused, so going back would do nothing until it is resumed."
        );
        let unread = "Kubernetes has not finished reading the last change of lab/web yet. \
                      Close this and try again in a moment.";
        let mut late = now.clone();
        late.data["status"]["observedGeneration"] = 3.into();
        assert_eq!(why(&late), unread);
        late.data["status"] = json!({});
        assert_eq!(why(&late), unread);
    }

    #[test]
    fn the_patch_replaces_the_whole_template_and_only_the_change_cause_of_the_annotations() {
        let now = deploy("2", one("b"));
        let mut was = rs(Some("1"), "u-web", one("a"));
        let (_, patch) = go_back(&target(), &now, &was);
        assert_eq!(
            patch,
            json!({
                "metadata": {"uid": "u-web", "resourceVersion": "77",
                    "annotations": {"kubernetes.io/change-cause": "first"}},
                "spec": {"template": {"$patch": "replace", "metadata": {"labels": {"app": "web"}},
                    "spec": {"containers": [{"name": "web", "image": "a"}]}}},
            })
        );
        was.metadata
            .annotations
            .as_mut()
            .unwrap()
            .remove("kubernetes.io/change-cause");
        let (_, patch) = go_back(&target(), &now, &was);
        assert_eq!(
            patch["metadata"]["annotations"],
            json!({"kubernetes.io/change-cause": null}),
            "the cause of the version that is left does not stay"
        );
    }
}
