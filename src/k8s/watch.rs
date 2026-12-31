use std::cmp::Ordering;
use std::fmt::Debug;
use std::pin::pin;
use std::time::{Duration, Instant};

use futures::future::{Fuse, FusedFuture};
use futures::stream::BoxStream;
use futures::{FutureExt, StreamExt};
use k8s_openapi::serde::de::DeserializeOwned;
use kube::runtime::WatchStreamExt;
use kube::runtime::watcher::{self, DefaultBackoff, Event};
use kube::{Api, Resource};
use tokio::sync::mpsc::Sender;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::{ApiFailure, Failure};

const GONE: u16 = 410;
// Longer than the first waits before a reconnect, shorter than any sane idle limit of a proxy.
const QUICK_BREAK: Duration = Duration::from_secs(10);
// Until it ends, another `r` does nothing.
const RELIST_TIMEOUT: Duration = Duration::from_secs(60);
// kube's own text is a debug dump, and a parse error can quote a value of the object.
const UNREADABLE_TEXT: &str = "one object was not understood";

// Converted rows (or slimmed objects): a LIST is converted object by object so the whole
// cluster is never held at once in its full form. `Failed` carries only the sanitised `Failure`, never the error itself.
pub enum KindUpdate<R> {
    Listed(Vec<R>),
    Applied(R),
    Deleted(R),
    Failed(Failure),
}

impl<R> KindUpdate<R> {
    pub fn failure(&self) -> Option<&Failure> {
        match self {
            Self::Failed(failure) => Some(failure),
            _ => None,
        }
    }

    pub fn map<T>(&self, f: impl Fn(&R) -> T) -> KindUpdate<T> {
        match self {
            Self::Listed(rows) => KindUpdate::Listed(rows.iter().map(f).collect()),
            Self::Applied(row) => KindUpdate::Applied(f(row)),
            Self::Deleted(row) => KindUpdate::Deleted(f(row)),
            Self::Failed(failure) => KindUpdate::Failed(failure.clone()),
        }
    }
}

// --- START FEATURE: watch-kind ---
// LIST once, then stream changes; the watcher re-lists on 410 Gone and backs off on errors.
// Read-only: only list and watch verbs. managedFields is dropped, it is large and never shown.
// A 403 stops this watcher (no retry loop); the failure is reported once.
pub fn watch_kind<K, R: Send + 'static>(
    api: Api<K>,
    config: watcher::Config,
    to_row: impl Fn(&K) -> R + Send + Sync + 'static,
    tx: Sender<KindUpdate<R>>,
) -> JoinHandle<()>
where
    K: Resource + Clone + DeserializeOwned + Debug + Send + 'static,
{
    watch_with_relist(api, config, to_row, tx, watch::channel(()).1)
}

// `again` asks for a new LIST; it is ignored unless an object could not be read since the last one.
pub fn watch_with_relist<K, R: Send + 'static>(
    api: Api<K>,
    config: watcher::Config,
    to_row: impl Fn(&K) -> R + Send + Sync + 'static,
    tx: Sender<KindUpdate<R>>,
    mut again: watch::Receiver<()>,
) -> JoinHandle<()>
where
    K: Resource + Clone + DeserializeOwned + Debug + Send + 'static,
{
    tokio::spawn(async move {
        // Outlives each watcher: a new one starts its own backoff from zero.
        let mut restarts = DefaultBackoff::default();
        let mut past = Past::default();
        let open = || {
            let events = watcher::watcher(api.clone(), config.clone());
            events.default_backoff().boxed()
        };
        loop {
            let after = watch_once(&open, &to_row, &tx, &mut past, &mut again).await;
            if after != After::Restart {
                return;
            }
            let Some(wait) = next_wait(&mut restarts, past.held()) else {
                return;
            };
            tokio::time::sleep(wait).await;
            if tx.is_closed() {
                return;
            }
        }
    })
}

#[derive(Default)]
struct Past {
    // The last break of an open stream, also of an earlier watch.
    broke: Option<Instant>,
    // When this watch had its first whole list.
    listed: Option<Instant>,
}

impl Past {
    fn held(&self) -> Duration {
        self.listed.map_or(Duration::ZERO, |at| at.elapsed())
    }
}

// One that held for a while was a recovery, so the waits of the outage before it are over. One that
// lists and is refused at once is not.
fn next_wait(restarts: &mut DefaultBackoff, lasted: Duration) -> Option<Duration> {
    if lasted > QUICK_BREAK {
        *restarts = DefaultBackoff::default();
    }
    restarts.next()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum After {
    Continue,
    // The watcher would resume without a word, so only a new LIST can clear the failure.
    Restart,
    Stop,
}

type Events<K> = BoxStream<'static, Result<Event<K>, watcher::Error>>;

async fn watch_once<K: Resource, R>(
    open: impl Fn() -> Events<K>,
    to_row: impl Fn(&K) -> R,
    tx: &Sender<KindUpdate<R>>,
    past: &mut Past,
    again: &mut watch::Receiver<()>,
) -> After {
    past.listed = None;
    let mut events = open();
    let mut listing = Vec::new();
    let mut unread = false;
    let mut fresh = pin!(Fuse::terminated());
    loop {
        let next = tokio::select! {
            // Nobody waits for it any more, so no request is sent for it.
            () = tx.closed() => return After::Stop,
            event = events.next() => event,
            listed = &mut fresh => {
                let Some((stream, rows)) = listed else { continue };
                (events, listing, unread) = (stream, Vec::new(), false);
                if tx.send(KindUpdate::Listed(rows)).await.is_err() {
                    return After::Stop;
                }
                continue;
            }
            Ok(()) = again.changed() => {
                if unread && fresh.is_terminated() {
                    fresh.set(relist(open(), &to_row, RELIST_TIMEOUT).fuse());
                }
                continue;
            }
        };
        let Some(event) = next else {
            return After::Stop;
        };
        // The watcher reconnects where it was, so one break alone is not worth a word.
        if is_break(&event) && !breaks_again(&mut past.broke, Instant::now()) {
            continue;
        }
        let Some((update, after)) = step(event, &mut listing, &to_row) else {
            continue;
        };
        if matches!(update, KindUpdate::Listed(_)) {
            past.listed.get_or_insert_with(Instant::now);
        }
        unread = unread_after(unread, &update);
        if !unread {
            fresh.set(Fuse::terminated());
        }
        match tx.send(update).await {
            Ok(()) if after == After::Continue => {}
            Ok(()) => return after,
            Err(_) => return After::Stop,
        }
    }
}

// True from an object that could not be read until the next whole list.
fn unread_after<R>(unread: bool, update: &KindUpdate<R>) -> bool {
    match update {
        KindUpdate::Listed(_) => false,
        KindUpdate::Failed(f) => unread || f.kind == ApiFailure::Unreadable,
        KindUpdate::Applied(_) | KindUpdate::Deleted(_) => unread,
    }
}

// Runs beside the old watch and replaces it only once the whole list is here: one object that
// cannot be read fails every LIST, and the old watch still delivers the changes of the others.
async fn relist<K: Resource, R>(
    mut events: Events<K>,
    to_row: impl Fn(&K) -> R,
    limit: Duration,
) -> Option<(Events<K>, Vec<R>)> {
    let mut listing = Vec::new();
    let end = tokio::time::Instant::now() + limit;
    while let Ok(Some(event)) = tokio::time::timeout_at(end, events.next()).await {
        match step(event, &mut listing, &to_row) {
            None => {}
            Some((KindUpdate::Listed(rows), _)) => return Some((events, rows)),
            Some(_) => return None,
        }
    }
    None
}

fn is_break<K>(event: &Result<Event<K>, watcher::Error>) -> bool {
    use kube::Error::ReadEvents;
    matches!(event, Err(watcher::Error::WatchFailed(ReadEvents(_))))
}

// Records this break; true when the one before it was just now, so reconnecting does not help.
fn breaks_again(last: &mut Option<Instant>, now: Instant) -> bool {
    last.replace(now)
        .is_some_and(|before| now.duration_since(before) < QUICK_BREAK)
}

// What one watcher event sends on, and what the watcher does after it.
fn step<K: Resource, R>(
    event: Result<Event<K>, watcher::Error>,
    listing: &mut Vec<R>,
    to_row: impl Fn(&K) -> R,
) -> Option<(KindUpdate<R>, After)> {
    let event = match event {
        Ok(event) => event.modify(|obj| obj.meta_mut().managed_fields = None),
        Err(err) => {
            let goes_on = goes_on_after(&err);
            let in_stream = goes_on && matches!(err, watcher::Error::WatchFailed(_));
            let mut failure = Failure::from_error(&err.into());
            if in_stream && matches!(failure.kind, ApiFailure::Other(_)) {
                failure = Failure {
                    kind: ApiFailure::Unreadable,
                    text: UNREADABLE_TEXT.into(),
                };
            }
            let after = match failure.kind.retries_on_its_own() {
                false => After::Stop,
                true if goes_on => After::Continue,
                true => After::Restart,
            };
            return Some((KindUpdate::Failed(failure), after));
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
    Some((update, After::Continue))
}

// kube-runtime starts over with a LIST after the first two and keeps an open stream after the third
// (one object it could not read); after the rest it only resumes. It starts over after a LIST that
// failed too, but with the shortest wait each time: the `Init` before every LIST resets its backoff.
fn goes_on_after(err: &watcher::Error) -> bool {
    match err {
        watcher::Error::NoResourceVersion => true,
        watcher::Error::WatchError(status) => status.code == GONE,
        watcher::Error::WatchFailed(kube::Error::SerdeError(_) | kube::Error::Api(_)) => true,
        _ => false,
    }
}
// --- END FEATURE: watch-kind ---

// The order of a store of whole objects.
pub fn by_key<K: Resource>(a: &K, b: &K) -> Ordering {
    let (a, b) = (a.meta(), b.meta());
    (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name))
}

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

// `apply_update` for a store that shows its failure. Only a new LIST clears `error`: a change
// to one object does not bring back another that could not be read.
pub fn apply_watched<R>(
    rows: &mut Vec<R>,
    error: &mut Option<Failure>,
    update: KindUpdate<R>,
    cmp: impl Fn(&R, &R) -> Ordering,
) {
    let listed = matches!(update, KindUpdate::Listed(_));
    let failure = apply_update(rows, update, cmp);
    if failure.is_some() || listed {
        *error = failure;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::{ApiFailure, watch_config};
    use kube::{Client, Config};
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    fn apply(rows: &mut Vec<String>, update: KindUpdate<String>) -> Option<Failure> {
        apply_update(rows, update, |a, b| a.cmp(b))
    }

    fn row(s: &str) -> String {
        s.to_string()
    }

    use k8s_openapi::api::core::v1::Pod;
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ManagedFieldsEntry, ObjectMeta};

    fn pod(name: &str) -> Pod {
        Pod {
            metadata: ObjectMeta {
                name: Some(name.into()),
                managed_fields: Some(vec![ManagedFieldsEntry::default()]),
                ..ObjectMeta::default()
            },
            ..Pod::default()
        }
    }

    fn name_and_stripped(p: &Pod) -> (String, bool) {
        (
            p.metadata.name.clone().unwrap_or_default(),
            p.metadata.managed_fields.is_none(),
        )
    }

    fn denied() -> watcher::Error {
        let status = kube::core::Status::failure("forbidden", "Forbidden").with_code(403);
        watcher::Error::InitialListFailed(kube::Error::Api(Box::new(status)))
    }

    #[test]
    fn a_list_collects_rows_until_init_done_and_a_relist_starts_clean() {
        let mut listing = vec![("stale".to_string(), false)];
        let mut send = |event| step(Ok(event), &mut listing, name_and_stripped);
        assert!(send(Event::Init).is_none());
        assert!(send(Event::InitApply(pod("a"))).is_none());
        assert!(send(Event::InitApply(pod("b"))).is_none());
        let Some((KindUpdate::Listed(rows), After::Continue)) = send(Event::InitDone) else {
            panic!("InitDone must send the list and keep watching");
        };
        assert_eq!(rows, [("a".into(), true), ("b".into(), true)]);
        assert!(listing.is_empty());
    }

    #[test]
    fn changes_become_rows_without_managed_fields() {
        let mut listing = Vec::new();
        let applied = step(Ok(Event::Apply(pod("a"))), &mut listing, name_and_stripped);
        assert!(
            matches!(applied, Some((KindUpdate::Applied(r), After::Continue)) if r == ("a".into(), true))
        );
        let deleted = step(Ok(Event::Delete(pod("b"))), &mut listing, name_and_stripped);
        assert!(
            matches!(deleted, Some((KindUpdate::Deleted(r), After::Continue)) if r == ("b".into(), true))
        );
    }

    #[test]
    fn a_denied_watch_stops_but_other_errors_keep_retrying() {
        let mut listing = Vec::new();
        let stopped = step::<Pod, _>(Err(denied()), &mut listing, name_and_stripped);
        assert!(matches!(
            stopped,
            Some((KindUpdate::Failed(f), After::Stop)) if f.kind == ApiFailure::Denied
        ));
        let retried = step::<Pod, _>(
            Err(watcher::Error::NoResourceVersion),
            &mut listing,
            name_and_stripped,
        );
        assert!(matches!(
            retried,
            Some((KindUpdate::Failed(_), After::Continue))
        ));
    }

    #[test]
    fn a_failure_the_watcher_would_resume_from_in_silence_restarts_it() {
        let status = |code| Box::new(kube::core::Status::failure("x", "x").with_code(code));
        let after = |err| {
            step::<Pod, _>(Err(err), &mut Vec::new(), name_and_stripped).map(|(_, after)| after)
        };
        let refused = watcher::Error::WatchStartFailed(kube::Error::Api(status(500)));
        assert_eq!(after(refused), Some(After::Restart));
        let denied = watcher::Error::WatchStartFailed(kube::Error::Api(status(403)));
        assert_eq!(after(denied), Some(After::Stop));
        let in_stream = watcher::Error::WatchError(status(500));
        assert_eq!(after(in_stream), Some(After::Restart));
        let gone = watcher::Error::WatchError(status(410));
        assert_eq!(after(gone), Some(After::Continue));
        let unreadable = watcher::Error::WatchFailed(kube::Error::LinesCodecMaxLineLengthExceeded);
        assert_eq!(after(unreadable), Some(After::Restart));
    }

    #[test]
    fn an_unreadable_object_gets_a_fixed_text_but_a_refusal_in_the_stream_keeps_its_own() {
        let failed = |err| match step::<Pod, _>(Err(err), &mut Vec::new(), name_and_stripped) {
            Some((KindUpdate::Failed(f), after)) => (f.kind, f.text, after),
            _ => panic!("an error is a failure"),
        };
        let status = |code| Box::new(kube::core::Status::failure("s3cret", "x").with_code(code));
        let in_stream = |err| failed(watcher::Error::WatchFailed(err));
        let parse = k8s_openapi::serde::de::Error::custom("s3cret");
        let expected = (
            ApiFailure::Unreadable,
            UNREADABLE_TEXT.to_owned(),
            After::Continue,
        );
        assert_eq!(in_stream(kube::Error::SerdeError(parse)), expected);
        assert_eq!(in_stream(kube::Error::Api(status(0))), expected);
        let denied = in_stream(kube::Error::Api(status(403)));
        assert_eq!((denied.0, denied.2), (ApiFailure::Denied, After::Stop));
        let list = failed(watcher::Error::InitialListFailed(kube::Error::Api(status(
            500,
        ))));
        assert_eq!(list.0, ApiFailure::Other("s3cret".into()));
    }

    #[test]
    fn map_converts_every_row_and_keeps_a_failure() {
        let upper = |s: &String| s.to_uppercase();
        let mut rows = Vec::new();
        apply_update(
            &mut rows,
            KindUpdate::Listed(vec![row("b")]).map(upper),
            |a, b| a.cmp(b),
        );
        assert_eq!(rows, ["B"]);
        let failure = Failure {
            kind: ApiFailure::Denied,
            text: row("forbidden"),
        };
        let failed = KindUpdate::Failed(failure.clone()).map(upper);
        assert!(matches!(failed, KindUpdate::Failed(f) if f == failure));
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

    // What the stub answers to one watch request; every request after the script is held open.
    #[derive(Clone, Copy)]
    enum Watch {
        Break,
        Refuse,
        Busy,
        Unreadable,
        // The same, and one more change three seconds later.
        UnreadableThenLate,
    }

    const LATE: &str = concat!(
        r#"{"type":"ADDED","object":{"metadata":{"name":"c","resourceVersion":"3"}}}"#,
        "\n"
    );

    // A pod no typed client can read, then a good one on the same stream.
    const UNREADABLE: &str = concat!(
        r#"{"type":"ADDED","object":{"metadata":{"name":5}}}"#,
        "\n",
        r#"{"type":"ADDED","object":{"metadata":{"name":"b","resourceVersion":"2"}}}"#,
        "\n"
    );

    const LIST: &str = r#"{"apiVersion":"v1","kind":"PodList","metadata":{"resourceVersion":"1"},"items":[{"metadata":{"name":"a","resourceVersion":"1"}}]}"#;
    const REFUSED: &str =
        r#"{"kind":"Status","status":"Failure","message":"down","reason":"x","code":500}"#;

    fn answer_json(stream: &mut TcpStream, code: u16, body: &str) {
        let len = body.len();
        let _ = write!(
            stream,
            "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\n\
             content-length: {len}\r\nconnection: close\r\n\r\n{body}"
        );
    }

    const BAD_LIST: &str = r#"{"apiVersion":"v1","kind":"PodList","metadata":{"resourceVersion":"1"},"items":[{"metadata":{"name":"a","resourceVersion":"1"}},{"metadata":{"name":5}}]}"#;

    // `script` gives the answer to the nth watch request; `None` holds it open and silent.
    fn serve(
        listener: &TcpListener,
        script: impl Fn(usize) -> Option<Watch>,
        list: impl Fn(usize) -> &'static str,
        seen: &AtomicUsize,
    ) {
        let (mut held, mut watches) = (Vec::new(), 0);
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let head: Vec<String> = lines
                .map_while(Result::ok)
                .take_while(|l| !l.is_empty())
                .collect();
            if !head.first().is_some_and(|l| l.contains("watch=true")) {
                let nth = seen.fetch_add(1, SeqCst);
                answer_json(&mut stream, 200, list(nth));
                continue;
            }
            let reply = script(watches);
            watches += 1;
            if let Some(Watch::Refuse | Watch::Busy) = reply {
                let busy = matches!(reply, Some(Watch::Busy));
                answer_json(&mut stream, if busy { 503 } else { 500 }, REFUSED);
                continue;
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n"
            );
            match reply {
                Some(Watch::Unreadable) => {
                    let _ = write!(stream, "{:x}\r\n{UNREADABLE}\r\n", UNREADABLE.len());
                    held.push(stream);
                }
                Some(Watch::UnreadableThenLate) => {
                    let _ = write!(stream, "{:x}\r\n{UNREADABLE}\r\n", UNREADABLE.len());
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(3));
                        let _ = write!(stream, "{:x}\r\n{LATE}\r\n", LATE.len());
                        std::thread::sleep(Duration::from_secs(30));
                    });
                }
                Some(_) => drop(write!(stream, "not a chunk\r\n")),
                None => held.push(stream),
            }
        }
    }

    // The updates one watcher sends in `secs` seconds, and the LISTs the server was asked for.
    fn watch_stub(
        script: impl Fn(usize) -> Option<Watch> + Send + 'static,
        secs: u64,
    ) -> (Vec<&'static str>, usize) {
        watch_lists(script, |_| LIST, &[], secs)
    }

    // The same, with the answer to the nth LIST and the seconds after which `r` is pressed.
    fn watch_lists(
        script: impl Fn(usize) -> Option<Watch> + Send + 'static,
        list: impl Fn(usize) -> &'static str + Send + 'static,
        presses: &[u64],
        secs: u64,
    ) -> (Vec<&'static str>, usize) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let lists = Arc::new(AtomicUsize::new(0));
        let seen = lists.clone();
        std::thread::spawn(move || serve(&listener, script, list, &seen));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let updates = runtime.block_on(async {
            let config = watch_config(&Config::new(url.parse().unwrap()));
            let client = Client::try_from(config).unwrap();
            let (tx, mut rx) = tokio::sync::mpsc::channel(100);
            let api = Api::<Pod>::all(client);
            let (again, asked) = watch::channel(());
            let config = watcher::Config::default();
            let task = watch_with_relist(api, config, name_and_stripped, tx, asked);
            let start = tokio::time::Instant::now();
            for &at in presses {
                tokio::time::sleep_until(start + Duration::from_secs(at)).await;
                again.send_replace(());
            }
            tokio::time::sleep_until(start + Duration::from_secs(secs)).await;
            task.abort();
            let mut updates = Vec::new();
            while let Ok(update) = rx.try_recv() {
                updates.push(match update {
                    KindUpdate::Listed(_) => "listed",
                    KindUpdate::Failed(f) if f.kind == ApiFailure::Unreadable => "unreadable",
                    KindUpdate::Failed(_) => "failed",
                    _ => "changed",
                });
            }
            updates
        });
        (updates, lists.load(SeqCst))
    }

    #[test]
    fn a_dropped_watch_that_reconnects_reports_nothing_and_lists_nothing() {
        let (updates, lists) = watch_stub(|n| (n == 0).then_some(Watch::Break), 4);
        assert_eq!((updates, lists), (vec!["listed"], 1));
    }

    #[test]
    fn a_refused_reconnect_is_reported_and_one_new_list_clears_it_in_a_quiet_cluster() {
        let script = |n| [Watch::Break, Watch::Refuse].get(n).copied();
        let (updates, lists) = watch_stub(script, 6);
        assert_eq!((updates, lists), (vec!["listed", "failed", "listed"], 2));
    }

    #[test]
    fn a_break_counts_as_a_failure_only_soon_after_another() {
        let (mut last, start) = (None, Instant::now());
        let mut at = |secs| breaks_again(&mut last, start + Duration::from_secs(secs));
        assert_eq!(
            [at(0), at(60), at(62), at(120)],
            [false, false, true, false]
        );
    }

    #[test]
    fn a_watch_that_breaks_again_at_once_is_reported() {
        let (updates, lists) = watch_stub(|_| Some(Watch::Break), 4);
        assert_eq!(updates[..2], ["listed", "failed"]);
        assert!((2..=3).contains(&lists), "{lists} lists, {updates:?}");
    }

    #[test]
    fn a_reconnect_answered_503_is_reported_without_silent_retries() {
        let script = |n| [Watch::Break, Watch::Busy].get(n).copied();
        let (updates, lists) = watch_stub(script, 6);
        assert_eq!((updates, lists), (vec!["listed", "failed", "listed"], 2));
    }

    #[test]
    fn an_unreadable_object_is_reported_and_the_open_stream_goes_on() {
        let (updates, lists) = watch_stub(|n| (n == 0).then_some(Watch::Unreadable), 4);
        assert_eq!(
            (updates, lists),
            (vec!["listed", "unreadable", "changed"], 1)
        );
    }

    #[test]
    fn a_new_list_replaces_the_watch_that_could_not_read_an_object() {
        let script = |n| (n == 0).then_some(Watch::Unreadable);
        let (updates, lists) = watch_lists(script, |_| LIST, &[2, 3], 4);
        let expected = vec!["listed", "unreadable", "changed", "listed"];
        assert_eq!((updates, lists), (expected, 2), "the second press is late");
    }

    #[test]
    fn a_new_list_that_fails_is_dropped_and_the_old_watch_goes_on() {
        let script = |n| (n == 0).then_some(Watch::UnreadableThenLate);
        let list = |n| if n == 0 { LIST } else { BAD_LIST };
        let (updates, lists) = watch_lists(script, list, &[1], 5);
        let expected = vec!["listed", "unreadable", "changed", "changed"];
        assert_eq!((updates, lists), (expected, 2));
    }

    #[test]
    fn a_new_list_that_never_answers_is_given_up_and_r_works_again() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listed = runtime.block_on(async {
            let silent = futures::stream::pending::<Result<Event<Pod>, _>>().boxed();
            relist(silent, name_and_stripped, Duration::from_millis(50)).await
        });
        assert!(listed.is_none());
    }

    #[test]
    fn a_healthy_watch_ignores_the_wish_for_a_new_list() {
        let (updates, lists) = watch_lists(|_| None, |_| LIST, &[1], 2);
        assert_eq!((updates, lists), (vec!["listed"], 1));
    }

    #[test]
    fn a_list_that_always_fails_is_asked_for_less_and_less_often() {
        // After 0, 1, 3 and 6 s, each wait up to twice as long.
        let (updates, lists) = watch_lists(|_| None, |_| BAD_LIST, &[], 9);
        assert!((3..=4).contains(&lists), "{lists} lists, {updates:?}");
    }

    #[test]
    fn a_watch_that_held_for_a_while_waits_shortly_again() {
        let mut restarts = DefaultBackoff::default();
        let mut wait = |lasted| next_wait(&mut restarts, Duration::from_secs(lasted)).unwrap();
        let waits: Vec<_> = (0..6).map(|_| wait(1)).collect();
        assert!(waits[5] > Duration::from_secs(15), "{waits:?}");
        let held = wait(40);
        assert!(held < Duration::from_secs(2), "{held:?}");
    }

    // A connection that is only given up after a while is no recovery.
    #[test]
    fn only_a_watch_that_had_its_list_has_held() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let held_after = |list: Vec<Event<Pod>>| {
            let given = std::cell::Cell::new(Some(list));
            let open = || {
                let first = futures::stream::iter(given.take().unwrap()).map(Ok);
                let failed = futures::stream::once(async {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    let late = std::io::Error::from(std::io::ErrorKind::TimedOut);
                    let late = kube::Error::Service(Box::new(late));
                    Err(watcher::Error::InitialListFailed(late))
                });
                first.chain(failed).boxed()
            };
            runtime.block_on(async {
                let (tx, _rx) = tokio::sync::mpsc::channel(10);
                let (_again, mut asked) = watch::channel(());
                let mut past = Past {
                    listed: Some(Instant::now()),
                    ..Past::default()
                };
                let after = watch_once(open, name_and_stripped, &tx, &mut past, &mut asked).await;
                assert_eq!(after, After::Restart);
                past.held()
            })
        };
        assert_eq!(held_after(vec![Event::Init]), Duration::ZERO);
        assert!(held_after(vec![Event::Init, Event::InitDone]) > Duration::ZERO);
    }

    #[test]
    fn a_watch_that_is_always_refused_does_not_list_in_a_tight_loop() {
        let (updates, lists) = watch_stub(|_| Some(Watch::Refuse), 4);
        assert!((2..=3).contains(&lists), "{lists} lists, {updates:?}");
    }
}
