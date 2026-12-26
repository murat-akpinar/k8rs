use super::confirm::apply_wait;
use super::guard::offers_writes;
use super::logs::selected_pod;
use super::{App, Tab, pod_object};
use crate::k8s::bounded;
use crate::owner::{Owner, PodOwner, ReplicaSetRef, Standing, owner_of};

// The ReplicaSet of the pod whose popup is open, or that a write key waits for, and what the read of it said.
pub struct OwnerRead {
    pub id: u64,
    pub replica_set: ReplicaSetRef,
    pub owner: Option<Result<Owner, String>>,
    // Only where `u` works: it takes a list of the ReplicaSets.
    pub wants_standing: bool,
    pub standing: Option<Result<Standing, String>>,
}

pub struct OwnerRequest {
    pub id: u64,
    pub replica_set: ReplicaSetRef,
    pub wants_standing: bool,
}

fn wanted(app: &App) -> Option<ReplicaSetRef> {
    if let Some(wait) = &app.owner_wait {
        return Some(wait.replica_set.clone());
    }
    let (namespace, name) = selected_pod(app).filter(|_| app.detail)?;
    match owner_of(pod_object(app, &namespace, &name)?) {
        PodOwner::Behind(replica_set) => Some(replica_set),
        PodOwner::Known(_) => None,
    }
}

// Once per batch of updates: one read for each ReplicaSet a popup shows, none without a popup. A
// failed read is not repeated; opening the popup again asks again.
pub fn refresh_owner(app: &mut App) {
    let wanted = wanted(app);
    let wants_standing = app.tab == Tab::Problems && offers_writes(app);
    let same = |o: &OwnerRead, rs: &ReplicaSetRef| {
        o.replica_set == *rs && o.wants_standing == wants_standing
    };
    match (&app.owner, &wanted) {
        (None, None) => return,
        (Some(owner), Some(rs)) if same(owner, rs) => return,
        _ => {}
    }
    app.owner_request = wanted.clone().map(|replica_set| {
        app.owner_ids += 1;
        OwnerRequest {
            id: app.owner_ids,
            replica_set,
            wants_standing,
        }
    });
    app.owner = wanted.map(|replica_set| OwnerRead {
        id: app.owner_ids,
        replica_set,
        owner: None,
        wants_standing,
        standing: None,
    });
}

pub fn apply_standing(app: &mut App, id: u64, standing: Result<Standing, String>) {
    if let Some(read) = app.owner.as_mut().filter(|o| o.id == id) {
        read.standing = Some(standing);
        let read = read.replica_set.clone();
        apply_wait(app, &read);
    }
}

pub fn apply_owner(app: &mut App, id: u64, owner: Result<Owner, String>) {
    if let Some(read) = app.owner.as_mut().filter(|o| o.id == id) {
        read.owner = Some(owner);
        let read = read.replica_set.clone();
        apply_wait(app, &read);
    }
}

// The number of the pod's version, once it is known to be the newest.
fn version_text(app: &App, namespace: &str, name: &str) -> Option<String> {
    let PodOwner::Behind(rs) = owner_of(pod_object(app, namespace, name)?) else {
        return None;
    };
    let read = app.owner.as_ref().filter(|o| o.replica_set == rs)?;
    match read.standing.as_ref()? {
        Ok(Standing::Newest { revision, .. }) => {
            Some(format!(" · revision {revision}, the newest"))
        }
        _ => None,
    }
}

// What the read of this ReplicaSet said, or `None` while it is not there.
pub(super) fn read_of(app: &App, rs: &ReplicaSetRef) -> Option<Result<Owner, String>> {
    let read = app.owner.as_ref().filter(|o| o.replica_set == *rs)?;
    read.owner.clone()
}

// `None` while the pod or its ReplicaSet is still being read.
fn owner_now(app: &App, namespace: &str, name: &str) -> Option<Result<Owner, String>> {
    let Some(pod) = pod_object(app, namespace, name) else {
        let failure = app.pods_error.as_ref()?;
        return Some(Err(failure.text.clone()));
    };
    match owner_of(pod) {
        PodOwner::Known(owner) => Some(Ok(owner)),
        PodOwner::Behind(rs) => read_of(app, &rs),
    }
}

// The Owner line of a pod's popup.
pub fn owner_text(app: &App, namespace: &str, name: &str) -> String {
    let text = match owner_now(app, namespace, name) {
        None => "◌ reading…".into(),
        Some(Err(why)) => format!("not known: {why}"),
        Some(Ok(Owner::None)) => "none · nothing starts it again".into(),
        Some(Ok(Owner::Workload(t))) => {
            let version = version_text(app, namespace, name).unwrap_or_default();
            format!("{} {}/{}{version}", t.kind.kind(), t.namespace, t.name)
        }
        // No namespace: whether a custom resource has one cannot be told from the pod.
        Some(Ok(Owner::Other { kind, name })) => format!("{kind} {name}"),
    };
    bounded(&text)
}
