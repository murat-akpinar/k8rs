use std::cmp::Ordering;
use std::fmt::Debug;
use std::pin::pin;

use futures::StreamExt;
use k8s_openapi::serde::de::DeserializeOwned;
use kube::runtime::WatchStreamExt;
use kube::runtime::watcher::{self, Event};
use kube::{Api, Resource};
use tokio::sync::mpsc::Sender;
use tokio::task::JoinHandle;

use super::Failure;

// Rows, not API objects: a LIST is converted object by object so the whole cluster is never
// held at once. `Failed` carries only the sanitised `Failure`, never the error itself.
pub enum KindUpdate<R> {
    Listed(Vec<R>),
    Applied(R),
    Deleted(R),
    Failed(Failure),
}

// --- START FEATURE: watch-kind ---
// LIST once, then stream changes; the watcher re-lists on 410 Gone and backs off on errors.
// Read-only: only list and watch verbs. managedFields is dropped, it is large and never shown.
// A 403 stops this watcher (no retry loop); the failure is reported once.
pub fn watch_kind<K, R: Send + 'static>(
    api: Api<K>,
    to_row: fn(&K) -> R,
    tx: Sender<KindUpdate<R>>,
) -> JoinHandle<()>
where
    K: Resource + Clone + DeserializeOwned + Debug + Send + 'static,
{
    tokio::spawn(async move {
        let events = watcher::watcher(api, watcher::Config::default()).default_backoff();
        let mut events = pin!(events);
        let mut listing = Vec::new();
        while let Some(event) = events.next().await {
            let Some((update, stop)) = step(event, &mut listing, to_row) else {
                continue;
            };
            if tx.send(update).await.is_err() || stop {
                return;
            }
        }
    })
}

// What one watcher event sends on, and whether the watcher stops after it. A failure that
// cannot fix itself (403, 404) stops it; the rest are retried with backoff.
fn step<K: Resource, R>(
    event: Result<Event<K>, watcher::Error>,
    listing: &mut Vec<R>,
    to_row: fn(&K) -> R,
) -> Option<(KindUpdate<R>, bool)> {
    let event = match event {
        Ok(event) => event.modify(|obj| obj.meta_mut().managed_fields = None),
        Err(err) => {
            let failure = Failure::from_error(&err.into());
            let stop = !failure.kind.retries_on_its_own();
            return Some((KindUpdate::Failed(failure), stop));
        }
    };
    let update = match event {
        Event::Init => {
            listing.clear();
            return None;
        }
        Event::InitApply(obj) => {
            listing.push(to_row(&obj));
            return None;
        }
        Event::InitDone => KindUpdate::Listed(std::mem::take(listing)),
        Event::Apply(obj) => KindUpdate::Applied(to_row(&obj)),
        Event::Delete(obj) => KindUpdate::Deleted(to_row(&obj)),
    };
    Some((update, false))
}
// --- END FEATURE: watch-kind ---

// Keeps `rows` sorted by `cmp`. Returns the failure, if the update was one.
pub fn apply_update<R>(
    rows: &mut Vec<R>,
    update: KindUpdate<R>,
    cmp: impl Fn(&R, &R) -> Ordering,
) -> Option<Failure> {
    match update {
        KindUpdate::Listed(mut listed) => {
            listed.sort_by(&cmp);
            *rows = listed;
        }
        KindUpdate::Applied(row) => match rows.binary_search_by(|r| cmp(r, &row)) {
            Ok(at) => rows[at] = row,
            Err(at) => rows.insert(at, row),
        },
        KindUpdate::Deleted(row) => {
            if let Ok(at) = rows.binary_search_by(|r| cmp(r, &row)) {
                rows.remove(at);
            }
        }
        KindUpdate::Failed(failure) => return Some(failure),
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::ApiFailure;

    fn apply(rows: &mut Vec<String>, update: KindUpdate<String>) -> Option<Failure> {
        apply_update(rows, update, |a, b| a.cmp(b))
    }

    fn row(s: &str) -> String {
        s.to_string()
    }

    #[test]
    fn listed_sorts_applied_inserts_or_replaces_deleted_removes_failed_reports() {
        let mut rows = vec![row("stale")];
        apply(&mut rows, KindUpdate::Listed(vec![row("b"), row("a")]));
        assert_eq!(rows, ["a", "b"]);
        apply(&mut rows, KindUpdate::Applied(row("ab")));
        apply(&mut rows, KindUpdate::Applied(row("a")));
        assert_eq!(rows, ["a", "ab", "b"]);
        apply(&mut rows, KindUpdate::Deleted(row("ab")));
        apply(&mut rows, KindUpdate::Deleted(row("missing")));
        assert_eq!(rows, ["a", "b"]);
        let failure = Failure {
            kind: ApiFailure::Denied,
            text: row("forbidden"),
        };
        let failed = apply(&mut rows, KindUpdate::Failed(failure.clone()));
        assert_eq!((failed, rows.len()), (Some(failure), 2));
    }
}
