use super::confirm::apply_wait;
use super::logs::selected_pod;
use super::{App, pod_object};
use crate::k8s::bounded;
use crate::owner::{Owner, PodOwner, ReplicaSetRef, owner_of};

// The ReplicaSet of the pod whose popup is open, or that a write key waits for, and what the read of it said.
pub struct OwnerRead {
    pub id: u64,
    pub replica_set: ReplicaSetRef,
    pub owner: Option<Result<Owner, String>>,
}

pub struct OwnerRequest {
    pub id: u64,
    pub replica_set: ReplicaSetRef,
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
    if app.owner.as_ref().map(|o| &o.replica_set) == wanted.as_ref() {
        return;
    }
    app.owner_request = wanted.clone().map(|replica_set| {
        app.owner_ids += 1;
        OwnerRequest {
            id: app.owner_ids,
            replica_set,
        }
    });
    app.owner = wanted.map(|replica_set| OwnerRead {
        id: app.owner_ids,
        replica_set,
        owner: None,
    });
}

pub fn apply_owner(app: &mut App, id: u64, owner: Result<Owner, String>) {
    if let Some(read) = app.owner.as_mut().filter(|o| o.id == id) {
        read.owner = Some(owner.clone());
        let read = read.replica_set.clone();
        apply_wait(app, &read, owner);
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
        Some(Ok(Owner::Workload(t))) => format!("{} {}/{}", t.kind.kind(), t.namespace, t.name),
        // No namespace: whether a custom resource has one cannot be told from the pod.
        Some(Ok(Owner::Other { kind, name })) => format!("{kind} {name}"),
    };
    bounded(&text)
}
