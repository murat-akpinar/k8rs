use std::collections::HashMap;
use std::time::Duration;

use k8s_openapi::api::apps::v1::ReplicaSet;
use k8s_openapi::api::core::v1::Pod;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use kube::api::{ApiResource, DynamicObject, ListParams};
use kube::{Api, Client};

use crate::k8s::{API_TIMEOUT, ApiFailure, Failure, PAGE_SIZE, within};
use crate::ops::{Target, Workload};
use crate::undo::{image_text, previous_version, revision};

pub const APPS: &str = "apps/v1";
pub const REPLICA_SET: &str = "ReplicaSet";
// The error of `read_owner` when nothing is left behind the pod.
pub const REPLICA_SET_GONE: &str = "its ReplicaSet was deleted";

// --- START FEATURE: pod-owner ---
// What restart, scale and edit on a pod act on. The names and uids are as the API sent them,
// because a write needs the exact ones; the screen strips them.
#[derive(Clone, Debug, PartialEq)]
pub enum Owner {
    None,
    Workload(Target),
    // Nothing k8rs restarts, scales or edits.
    Other { kind: String, name: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReplicaSetRef {
    pub namespace: String,
    pub name: String,
    pub uid: String,
}

// A pod names its ReplicaSet only; the Deployment behind that takes one more read.
#[derive(Debug, PartialEq)]
pub enum PodOwner {
    Known(Owner),
    Behind(ReplicaSetRef),
}

pub fn controller(meta: &ObjectMeta) -> Option<&OwnerReference> {
    let mut owners = meta.owner_references.iter().flatten();
    owners.find(|o| o.controller == Some(true))
}

// By API group too: OpenKruise has a StatefulSet and a DaemonSet of its own.
fn named(owner: &OwnerReference, namespace: &str) -> Owner {
    let kind = match (owner.api_version.as_str(), owner.kind.as_str()) {
        (APPS, "Deployment") => Workload::Deployment,
        (APPS, "StatefulSet") => Workload::StatefulSet,
        (APPS, "DaemonSet") => Workload::DaemonSet,
        _ => {
            return Owner::Other {
                kind: owner.kind.clone(),
                name: owner.name.clone(),
            };
        }
    };
    Owner::Workload(Target {
        kind,
        namespace: namespace.into(),
        name: owner.name.clone(),
        uid: owner.uid.clone(),
    })
}

pub fn owner_of(pod: &Pod) -> PodOwner {
    let namespace = pod.metadata.namespace.as_deref().unwrap_or_default();
    match controller(&pod.metadata) {
        None => PodOwner::Known(Owner::None),
        Some(o) if o.api_version == APPS && o.kind == REPLICA_SET => {
            PodOwner::Behind(ReplicaSetRef {
                namespace: namespace.into(),
                name: o.name.clone(),
                uid: o.uid.clone(),
            })
        }
        Some(o) => PodOwner::Known(named(o, namespace)),
    }
}

pub const REPLICA_SETS: &str = "replicasets";

pub fn not_allowed_or(err: kube::Error, verb: &str, resource: &str) -> String {
    let failure = Failure::from_error(&err.into());
    match failure.kind {
        ApiFailure::Denied => format!("you may not {verb} {resource} (403)"),
        _ => failure.text,
    }
}

// The error is the rest of "not known: ".
fn owner_behind(
    rs: &ReplicaSetRef,
    read: kube::Result<Option<ObjectMeta>>,
) -> Result<Owner, String> {
    let found = read.map_err(|err| not_allowed_or(err, "get", REPLICA_SETS))?;
    // One made anew under the same name is not the ReplicaSet this pod came from.
    let meta = found
        .filter(|meta| meta.uid.as_deref() == Some(&rs.uid))
        .ok_or(REPLICA_SET_GONE)?;
    Ok(controller(&meta).map_or_else(
        || Owner::Other {
            kind: REPLICA_SET.into(),
            name: rs.name.clone(),
        },
        |o| named(o, &rs.namespace),
    ))
}

// Only the metadata: the pod template can hold passwords, and nothing here needs it.
pub async fn read_owner(client: &Client, rs: &ReplicaSetRef) -> Result<Owner, String> {
    let api = Api::<ReplicaSet>::namespaced(client.clone(), &rs.namespace);
    let read = within(API_TIMEOUT, api.get_metadata_opt(&rs.name)).await;
    owner_behind(rs, read.map(|found| found.map(|o| o.metadata)))
}

// How the version of a pod's ReplicaSet stands among those of its Deployment.
#[derive(Clone, Debug, PartialEq)]
pub enum Standing {
    Newest {
        revision: i64,
        before: Option<Before>,
    },
    Older,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Before {
    pub revision: i64,
    // When its ReplicaSet could be read.
    pub image: Option<String>,
}

// All that tells one ReplicaSet from another: their annotations can be large and hold passwords.
#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub uid: String,
    pub name: String,
    pub owner: Option<String>,
    // 0 when it has no number.
    pub revision: i64,
}

impl Version {
    fn of(meta: ObjectMeta) -> Option<Self> {
        Some(Self {
            owner: controller(&meta).map(|o| o.uid.clone()),
            revision: revision(&meta).unwrap_or(0),
            uid: meta.uid?,
            name: meta.name?,
        })
    }
}

pub async fn read_versions(client: &Client, namespace: &str) -> kube::Result<Vec<Version>> {
    let mut all = Vec::new();
    let keep = |meta| all.extend(Version::of(meta));
    for_each_replica_set(client, namespace, API_TIMEOUT, keep).await?;
    Ok(all)
}

// With the version before it.
fn standing<'a>(rs: &ReplicaSetRef, all: &'a [Version]) -> Option<(Standing, Option<&'a Version>)> {
    let mine = all.iter().find(|v| v.uid == rs.uid)?;
    let mut siblings = all.iter().filter(|v| v.owner == mine.owner);
    if mine.revision == 0 || siblings.any(|v| v.revision > mine.revision) {
        return Some((Standing::Older, None));
    }
    let was = previous_version(mine.owner.as_deref()?, mine.revision, all);
    let newest = Standing::Newest {
        revision: mine.revision,
        before: was.map(|v| Before {
            revision: v.revision,
            image: None,
        }),
    };
    Some((newest, was))
}

// Whether a rollout undo would help the pod behind `rs`.
pub async fn read_standing(client: &Client, rs: &ReplicaSetRef) -> Result<Standing, String> {
    let all = read_versions(client, &rs.namespace).await;
    let all = all.map_err(|err| not_allowed_or(err, "list", REPLICA_SETS))?;
    let (mut standing, was) = standing(rs, &all).ok_or(REPLICA_SET_GONE)?;
    if let (
        Standing::Newest {
            before: Some(b), ..
        },
        Some(was),
    ) = (&mut standing, was)
    {
        // Only for the key's text, so it can do without.
        let read = read_version(client, &rs.namespace, was).await;
        b.image = read.ok().map(|rs| image_text(&rs));
    }
    Ok(standing)
}

// As JSON: see `undo.rs`.
pub async fn read_version(
    client: &Client,
    namespace: &str,
    version: &Version,
) -> kube::Result<DynamicObject> {
    let kind = ApiResource::erase::<ReplicaSet>(&());
    let api = Api::<DynamicObject>::namespaced_with(client.clone(), namespace, &kind);
    within(API_TIMEOUT, api.get(&version.name)).await
}

// Those of the namespace by uid, and whether the Deployment owns them; the error is why they could
// not be listed.
pub type ReplicaSets = Result<HashMap<String, bool>, String>;

fn owned_by<'a>(
    target: &Target,
    all: impl Iterator<Item = &'a ObjectMeta>,
) -> HashMap<String, bool> {
    let owns = |meta: &ObjectMeta| {
        let owner = controller(meta).map(|o| named(o, &target.namespace));
        owner.is_some_and(|owner| owner == Owner::Workload(target.clone()))
    };
    all.filter_map(|m| Some((m.uid.clone()?, owns(m))))
        .collect()
}

// The dialog of a write waits for this one, and can do without it.
const LIST_LIMIT: Duration = Duration::from_secs(2);

// Page by page, the metadata only.
async fn for_each_replica_set(
    client: &Client,
    namespace: &str,
    limit: Duration,
    mut keep: impl FnMut(ObjectMeta),
) -> kube::Result<()> {
    let api = Api::<ReplicaSet>::namespaced(client.clone(), namespace);
    let read = async {
        let mut params = ListParams::default().limit(PAGE_SIZE);
        loop {
            let page = api.list_metadata(&params).await?;
            page.items.into_iter().for_each(|rs| keep(rs.metadata));
            match page.metadata.continue_.filter(|t| !t.is_empty()) {
                Some(token) => params = params.continue_token(&token),
                None => return Ok(()),
            }
        }
    };
    within(limit, read).await
}

// The ones it adopted are among them. Only the uids are kept.
pub async fn owned_replica_sets(client: &Client, target: &Target) -> ReplicaSets {
    let mut owned = HashMap::new();
    if target.kind == Workload::Deployment {
        let keep = |meta| owned.extend(owned_by(target, std::iter::once(&meta)));
        let read = for_each_replica_set(client, &target.namespace, LIST_LIMIT, keep).await;
        read.map_err(|err| not_allowed_or(err, "list", REPLICA_SETS))?;
    }
    Ok(owned)
}
// --- END FEATURE: pod-owner ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo::REVISION;
    use k8s_openapi::serde_json::{self, json};

    fn owned(api: &str, kind: &str, name: &str) -> ObjectMeta {
        serde_json::from_value(json!({
            "name": "p", "namespace": "lab", "uid": "u-rs",
            "ownerReferences": [
                {"apiVersion": "v1", "kind": "ConfigMap", "name": "c", "uid": "u-c"},
                {"apiVersion": api, "kind": kind, "name": name, "uid": "u-1", "controller": true},
            ]
        }))
        .unwrap()
    }

    fn pod(metadata: ObjectMeta) -> Pod {
        Pod {
            metadata,
            ..Pod::default()
        }
    }

    fn workload(kind: Workload, name: &str) -> Owner {
        Owner::Workload(Target {
            kind,
            namespace: "lab".into(),
            name: name.into(),
            uid: "u-1".into(),
        })
    }

    fn other(kind: &str, name: &str) -> Owner {
        Owner::Other {
            kind: kind.into(),
            name: name.into(),
        }
    }

    fn rs() -> ReplicaSetRef {
        ReplicaSetRef {
            namespace: "lab".into(),
            name: "web-1".into(),
            uid: "u-rs".into(),
        }
    }

    #[test]
    fn a_pod_of_the_newest_version_with_one_before_it_can_go_back() {
        let set = |uid: &str, owner: &str, revision: Option<&str>| {
            let mut meta = owned("apps/v1", "Deployment", "web");
            meta.uid = Some(uid.into());
            meta.owner_references.as_mut().unwrap()[1].uid = owner.into();
            let revision = revision.map(|n| (REVISION.to_owned(), n.to_owned()));
            meta.annotations = Some(revision.into_iter().collect());
            Version::of(meta).unwrap()
        };
        let of = |all: &[Version]| standing(&rs(), all).map(|(standing, _)| standing);
        let newest = |before: Option<i64>| {
            let before = before.map(|revision| Before {
                revision,
                image: None,
            });
            let revision = 10;
            Some(Standing::Newest { revision, before })
        };
        let mine = |revision| set("u-rs", "u-1", Some(revision));
        let old = || set("u-old", "u-1", Some("9"));
        assert_eq!(of(&[old(), mine("10")]), newest(Some(9)), "by number");
        assert_eq!(of(&[old(), mine("8")]), Some(Standing::Older));
        assert_eq!(of(&[mine("10")]), newest(None));
        let other = set("u-old", "u-2", Some("9"));
        assert_eq!(of(&[other, mine("10")]), newest(None), "of another owner");
        let unnumbered = set("u-rs", "u-1", None);
        assert_eq!(of(&[unnumbered]), Some(Standing::Older));
        assert_eq!(of(&[old()]), None, "its ReplicaSet is gone");
    }

    #[test]
    fn a_pod_names_its_statefulset_or_daemonset_itself() {
        let of = |kind, name| owner_of(&pod(owned("apps/v1", kind, name)));
        assert_eq!(
            of("StatefulSet", "db"),
            PodOwner::Known(workload(Workload::StatefulSet, "db"))
        );
        assert_eq!(
            of("DaemonSet", "agent"),
            PodOwner::Known(workload(Workload::DaemonSet, "agent"))
        );
    }

    #[test]
    fn a_deployment_owns_the_replicasets_that_name_its_uid() {
        let rs = |uid: &str, api, kind| ObjectMeta {
            uid: Some(uid.into()),
            ..owned(api, kind, "web")
        };
        let all = [
            rs("u-adopted", "apps/v1", "Deployment"),
            rs("u-rollout", "argoproj.io/v1alpha1", "Rollout"),
            ObjectMeta {
                uid: Some("u-alone".into()),
                ..ObjectMeta::default()
            },
        ];
        let of = |uid: &str| {
            let target = Target {
                kind: Workload::Deployment,
                namespace: "lab".into(),
                name: "web".into(),
                uid: uid.into(),
            };
            owned_by(&target, all.iter())
        };
        let is = |adopted| {
            let all = [
                ("u-adopted", adopted),
                ("u-rollout", false),
                ("u-alone", false),
            ];
            HashMap::from(all.map(|(uid, owned)| (uid.to_owned(), owned)))
        };
        assert_eq!(of("u-1"), is(true));
        assert_eq!(of("u-before"), is(false), "made again under the same name");
    }

    #[test]
    fn a_pod_of_a_replicaset_needs_one_more_read() {
        let behind = PodOwner::Behind(ReplicaSetRef {
            uid: "u-1".into(),
            ..rs()
        });
        assert_eq!(
            owner_of(&pod(owned("apps/v1", "ReplicaSet", "web-1"))),
            behind
        );
    }

    #[test]
    fn an_owner_of_another_kind_or_api_group_is_only_named() {
        for (api, kind) in [
            ("batch/v1", "Job"),
            ("v1", "Node"),
            ("apps.kruise.io/v1alpha1", "StatefulSet"),
            ("apps.kruise.io/v1alpha1", "DaemonSet"),
            ("example.com/v1", "ReplicaSet"),
        ] {
            assert_eq!(
                owner_of(&pod(owned(api, kind, "x"))),
                PodOwner::Known(other(kind, "x")),
                "{api} {kind}"
            );
        }
    }

    #[test]
    fn an_owner_that_is_not_the_controller_does_not_count() {
        let mut meta = owned("apps/v1", "StatefulSet", "db");
        meta.owner_references.as_mut().unwrap()[1].controller = Some(false);
        assert_eq!(owner_of(&pod(meta)), PodOwner::Known(Owner::None));
        assert_eq!(
            owner_of(&pod(ObjectMeta::default())),
            PodOwner::Known(Owner::None)
        );
    }

    #[test]
    fn behind_a_replicaset_is_its_deployment_or_the_replicaset_itself() {
        let read = |meta| owner_behind(&rs(), Ok(Some(meta)));
        assert_eq!(
            read(owned("apps/v1", "Deployment", "web")),
            Ok(workload(Workload::Deployment, "web"))
        );
        assert_eq!(
            read(owned("argoproj.io/v1alpha1", "Rollout", "web")),
            Ok(other("Rollout", "web"))
        );
        let mut alone = owned("apps/v1", "Deployment", "web");
        alone.owner_references = None;
        assert_eq!(read(alone), Ok(other("ReplicaSet", "web-1")));
    }

    #[test]
    fn a_replicaset_that_is_gone_or_was_made_anew_is_not_the_owner() {
        let gone = Err("its ReplicaSet was deleted".to_owned());
        assert_eq!(owner_behind(&rs(), Ok(None)), gone);
        let mut anew = owned("apps/v1", "Deployment", "web");
        anew.uid = Some("u-new".into());
        assert_eq!(owner_behind(&rs(), Ok(Some(anew))), gone);
    }

    #[test]
    fn a_refused_or_failed_read_says_why() {
        let api = |code, message: &str| {
            let status = kube::core::Status::failure(message, "R").with_code(code);
            owner_behind(&rs(), Err(kube::Error::Api(Box::new(status))))
        };
        assert_eq!(
            api(403, "replicasets.apps is forbidden"),
            Err("you may not get replicasets (403)".into())
        );
        assert_eq!(api(500, "boom\x1b[2J"), Err("boom[2J".into()));
        let late = std::io::Error::from(std::io::ErrorKind::TimedOut);
        assert_eq!(
            owner_behind(&rs(), Err(kube::Error::Service(Box::new(late)))),
            Err("timed out".into())
        );
    }
}
