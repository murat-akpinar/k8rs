use std::collections::HashSet;

use k8s_openapi::api::core::v1::Event;
use k8s_openapi::jiff::Timestamp;

use super::kinds::{KindRow, Mark, TableRow};
use super::summary::{self, Summary};
use super::{MAX_ERROR_CHARS, bounded, cut_text, message_text, strip_control};

pub const EVENTS_MAX: usize = 1000;

// The rules read only the first line of the message, so that is all that is kept: an event
// can be as large as etcd allows, and up to EVENTS_MAX of them are held.
// ponytail: the LIST still holds every Warning event (slimmed) before the cap; page it if a cluster has tens of thousands.
pub fn slim_event(event: &Event) -> Event {
    let mut event = event.clone();
    (
        event.metadata.annotations,
        event.metadata.labels,
        event.related,
    ) = (None, None, None);
    event.message = event
        .message
        .as_deref()
        .map(|m| cut_text(message_text(Some(m)).lines().next().unwrap_or_default()));
    event
}

// A policy engine names its policy and why only in later lines.
pub fn slim_create_event(event: &Event) -> Event {
    let whole = message_text(event.message.as_deref());
    let parts = whole.lines().map(str::trim).filter(|l| !l.is_empty());
    let mut slim = slim_event(event);
    slim.message = Some(cut_text(&parts.collect::<Vec<_>>().join(" ")));
    slim
}

// On a line of its own: the rules read the first line of the same events and must not see it.
pub const CUT_MARK: &str = "\n…";

// For describe, which says when more of a message followed than `slim_event` keeps.
pub fn slim_event_saying_cut(event: &Event) -> Event {
    let mut slim = slim_event(event);
    let whole = message_text(event.message.as_deref());
    let mut lines = whole.lines();
    let first = strip_control(lines.next().unwrap_or_default());
    let is_cut = first.chars().count() > MAX_ERROR_CHARS || lines.any(|l| !l.trim().is_empty());
    if let Some(message) = slim.message.as_mut().filter(|_| is_cut) {
        message.push_str(CUT_MARK);
    }
    slim
}

// The moment an event last happened; the fields are filled differently by old and new emitters.
pub fn event_time(e: &Event) -> Option<Timestamp> {
    let series = e
        .series
        .as_ref()
        .and_then(|s| s.last_observed_time.as_ref().map(|t| t.0));
    series
        .or(e.last_timestamp.as_ref().map(|t| t.0))
        .or(e.event_time.as_ref().map(|t| t.0))
        .or(e.first_timestamp.as_ref().map(|t| t.0))
        .or(e.metadata.creation_timestamp.as_ref().map(|t| t.0))
}

// --- START FEATURE: event-list-row ---
// One row of the Events kind. Every API string passes `bounded` or `cut_text`; the popup's whole message
// passes `whole_message`, which keeps line breaks and cuts at EVENT_MESSAGE_MAX bytes.
#[derive(Debug, PartialEq)]
pub struct EventListRow {
    namespace: String,
    name: String,
    pub kind: String,
    pub reason: String,
    pub object: String,
    pub message: String,
    pub whole: String,
    count: i32,
    from: String,
    pub seen: Option<Timestamp>,
    pub last: Option<Timestamp>,
}

pub const EVENT_MESSAGE_MAX: usize = 4096;

fn whole_message(text: &str) -> String {
    let start = |t: &str, max: usize| {
        let end = (0..=t.len().min(max))
            .rev()
            .find(|&i| t.is_char_boundary(i))
            .unwrap_or(0);
        let lines: Vec<String> = t[..end].lines().map(strip_control).collect();
        (lines.join("\n"), end < t.len())
    };
    // The first cut keeps a huge message from being copied whole.
    let (whole, cut) = start(text, EVENT_MESSAGE_MAX * 2);
    let (mut whole, cut_again) = start(&whole, EVENT_MESSAGE_MAX);
    if cut || cut_again {
        whole.push('…');
    }
    whole
}

impl KindRow for EventListRow {
    type Obj = Event;
    const COLUMNS: &'static [&'static str] = &[
        "NAMESPACE",
        "LAST SEEN",
        "TYPE",
        "REASON",
        "OBJECT",
        "MESSAGE",
    ];

    fn from_obj(e: &Event) -> Self {
        let text = |s: Option<&str>| bounded(s.unwrap_or_default());
        let involved = &e.involved_object;
        let object = cut_text(&format!(
            "{}/{}",
            involved.kind.as_deref().unwrap_or_default().to_lowercase(),
            involved.name.as_deref().unwrap_or_default()
        ));
        let message = message_text(e.message.as_deref());
        Self {
            namespace: text(e.metadata.namespace.as_deref()),
            name: text(e.metadata.name.as_deref()),
            kind: cut_text(e.type_.as_deref().unwrap_or_default()),
            reason: cut_text(e.reason.as_deref().unwrap_or_default()),
            object,
            message: cut_text(message.lines().next().unwrap_or_default()),
            whole: whole_message(&message),
            count: e
                .series
                .as_ref()
                .and_then(|s| s.count)
                .or(e.count)
                .unwrap_or(1),
            from: cut_text(
                e.reporting_component
                    .as_deref()
                    .filter(|c| !c.is_empty())
                    .or(e.source.as_ref().and_then(|s| s.component.as_deref()))
                    .unwrap_or_default(),
            ),
            seen: event_time(e),
            last: e.last_timestamp.as_ref().map(|t| t.0),
        }
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn namespace(&self) -> Option<&str> {
        Some(&self.namespace)
    }
    fn created(&self) -> Option<Timestamp> {
        None
    }
    fn cells(&self) -> Vec<String> {
        let seen = if self.seen.is_some() { "" } else { "<unknown>" };
        vec![
            seen.into(),
            self.kind.clone(),
            self.reason.clone(),
            self.object.clone(),
            self.message.clone(),
        ]
    }
    fn ages(&self) -> Vec<(&'static str, Timestamp)> {
        self.seen.map(|t| ("LAST SEEN", t)).into_iter().collect()
    }
    // kubectl sorts by `lastTimestamp` alone: events without one come first.
    fn sort(&self) -> Option<Timestamp> {
        self.last
    }
    fn detail(&self) -> Option<String> {
        let (count, from) = (self.count, &self.from);
        Some(format!(
            "Count      {count}\nFrom       {from}\n\n{}",
            self.whole
        ))
    }
    fn mark(&self) -> Mark {
        if self.kind == "Warning" {
            Mark::Warn
        } else {
            Mark::None
        }
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::event(obj, self, self.count, &self.from)
    }
}
// --- END FEATURE: event-list-row ---

// Keeps the newest EVENTS_MAX rows (by the time they were last seen); the order stays.
pub fn trim_event_rows(rows: &mut Vec<TableRow>) {
    let excess = rows.len().saturating_sub(EVENTS_MAX);
    if excess == 0 {
        return;
    }
    let seen = |r: &TableRow| r.ages.first().map(|(_, t)| *t);
    let mut oldest_first: Vec<usize> = (0..rows.len()).collect();
    oldest_first.sort_by_key(|&i| seen(&rows[i]));
    let drop: HashSet<usize> = oldest_first.into_iter().take(excess).collect();
    let mut at = 0;
    rows.retain(|_| {
        at += 1;
        !drop.contains(&(at - 1))
    });
}

// Keeps the newest EVENTS_MAX; the store stays in key order.
pub fn trim_events(events: &mut Vec<Event>) {
    trim_events_keeping(events, |_| false);
}

// The events `first` names go last, however old they are.
pub fn trim_events_keeping(events: &mut Vec<Event>, first: impl Fn(&Event) -> bool) {
    let excess = events.len().saturating_sub(EVENTS_MAX);
    if excess == 0 {
        return;
    }
    let mut oldest_first: Vec<usize> = (0..events.len()).collect();
    oldest_first.sort_by_key(|&i| (first(&events[i]), event_time(&events[i])));
    let drop: HashSet<usize> = oldest_first.into_iter().take(excess).collect();
    let mut at = 0;
    events.retain(|_| {
        at += 1;
        !drop.contains(&(at - 1))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::serde_json::{from_str, from_value, json};

    fn event(name: &str, last: Option<&str>) -> Event {
        from_value(json!({"metadata": {"name": name}, "lastTimestamp": last})).unwrap()
    }

    #[test]
    fn a_refusal_of_several_lines_keeps_the_policy_and_hides_what_it_quotes() {
        let refused = |message: &str| {
            let e: Event = from_value(json!({"metadata": {}, "message": message})).unwrap();
            slim_create_event(&e).message.unwrap()
        };
        let policy = "Error creating: admission webhook \"validate.kyverno.svc-fail\" denied the request: \n\n\
                      policy Pod/lab/web for resource violation: \n\nrequire-labels:\n  check-team: 'label team is required'\n";
        let kept = refused(policy);
        assert!(
            kept.ends_with(
                "denied the request: policy Pod/lab/web for resource violation: require-labels: \
             check-team: 'label team is required'"
            ),
            "{kept}"
        );
        let secret = refused("denied:\nhttps://me:hunter2@hooks.test/x?token=abc");
        assert!(
            !secret.contains("hunter2") && !secret.contains("abc"),
            "{secret}"
        );
        assert!(refused(&"line\n".repeat(5000)).chars().count() <= MAX_ERROR_CHARS + 1);
    }

    use crate::k8s::kinds::{row_of, row_order};

    fn fixture() -> Vec<Event> {
        let text = include_str!("../../tests/fixtures/events/lab-all.json");
        let list: k8s_openapi::serde_json::Value = from_str(text).unwrap();
        from_value(list["items"].clone()).unwrap()
    }

    // `kubectl get events --sort-by=.lastTimestamp`: events without one first (checked on
    // kind-k8rs: no `<nil>` follows a timestamp), then ascending; the order among the first is open.
    #[test]
    fn rows_order_like_kubectl_by_last_timestamp_with_none_first() {
        let events = fixture();
        let mut rows: Vec<TableRow> = events.iter().map(row_of::<EventListRow>).collect();
        rows.sort_by(row_order);
        let stamps: Vec<Option<Timestamp>> = rows.iter().map(|r| r.sort).collect();
        let nones = stamps.iter().take_while(|s| s.is_none()).count();
        assert!(
            nones > 0 && nones < stamps.len(),
            "the fixture has both kinds"
        );
        assert!(stamps[nones..].iter().all(Option::is_some));
        assert!(stamps.windows(2).all(|w| w[0] <= w[1]));
        let mut expected: Vec<_> = events
            .iter()
            .filter_map(|e| e.last_timestamp.clone())
            .collect();
        expected.sort_by_key(|t| t.0);
        let got: Vec<_> = stamps[nones..].iter().flatten().copied().collect();
        assert_eq!(got, expected.iter().map(|t| t.0).collect::<Vec<_>>());
    }

    #[test]
    fn a_row_reads_object_type_and_the_time_it_was_last_seen() {
        let e: Event = from_value(json!({
            "metadata": {"name": "crash.1", "namespace": "lab"},
            "type": "Warning", "reason": "BackOff", "count": 19,
            "involvedObject": {"kind": "Pod", "name": "crash"},
            "source": {"component": "kubelet"},
            "message": "Back-off\nrestarting",
            "lastTimestamp": "2026-12-20T10:05:31Z"
        }))
        .unwrap();
        let row = row_of::<EventListRow>(&e);
        assert_eq!(row.namespace.as_deref(), Some("lab"));
        assert_eq!(
            row.cells,
            ["", "Warning", "BackOff", "pod/crash", "Back-off"]
        );
        assert_eq!(
            row.ages,
            [("LAST SEEN", "2026-12-20T10:05:31Z".parse().unwrap())]
        );
        assert_eq!(
            row.detail.as_deref(),
            Some("Count      19\nFrom       kubelet\n\nBack-off\nrestarting")
        );
    }

    #[test]
    fn the_whole_message_is_stripped_and_cut_at_the_bound() {
        let long = format!("a\u{1b}[31m{}", "é".repeat(EVENT_MESSAGE_MAX));
        let e: Event = from_value(json!({"metadata": {"name": "e"}, "message": long})).unwrap();
        let row = EventListRow::from_obj(&e);
        assert!(!row.whole.contains('\u{1b}'));
        assert!(row.whole.len() <= EVENT_MESSAGE_MAX + '…'.len_utf8());
        assert!(row.whole.ends_with('…'));
        assert!(row.message.chars().count() <= crate::k8s::MAX_ERROR_CHARS);
        assert_eq!(row.cells()[0], "<unknown>", "no time at all");
    }

    #[test]
    fn a_whole_message_cut_inside_a_joined_emoji_keeps_no_half_of_it() {
        let kept = format!("first\n{}", "a".repeat(EVENT_MESSAGE_MAX - 13));
        let shown = whole_message(&format!("{kept}🕵\u{200d}♂"));
        assert_eq!(shown, format!("{kept}□…"));
    }

    #[test]
    fn a_whole_message_that_shrinks_when_cleaned_still_says_it_was_cut() {
        let shown = whole_message(&"🕵🏽".repeat(EVENT_MESSAGE_MAX));
        assert!(shown.ends_with("□…"));
    }

    #[test]
    fn trim_drops_the_oldest_and_keeps_the_order() {
        let mut events: Vec<Event> = (0..EVENTS_MAX + 2)
            .map(|i| event(&format!("e{i:04}"), Some("2026-12-14T10:00:00Z")))
            .collect();
        events[5] = event("e0005", Some("2026-12-14T09:00:00Z"));
        events[9] = event("e0009", None);
        trim_events(&mut events);
        assert_eq!(events.len(), EVENTS_MAX);
        let names: Vec<_> = events
            .iter()
            .filter_map(|e| e.metadata.name.as_deref())
            .collect();
        assert!(!names.contains(&"e0005") && !names.contains(&"e0009"));
        assert!(names.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn slim_keeps_one_bounded_line_and_drops_annotations() {
        let big = format!("first\nsecond {}", "x".repeat(100_000));
        let e: Event = from_value(json!({
            "metadata": {"name": "e", "annotations": {"a": big}, "labels": {"l": "v"}},
            "message": big, "related": {"kind": "Pod"}
        }))
        .unwrap();
        let s = slim_event(&e);
        assert_eq!(s.message.as_deref(), Some("first"));
        assert!(
            s.metadata.annotations.is_none() && s.metadata.labels.is_none() && s.related.is_none()
        );
        let long =
            from_value(json!({"metadata": {"name": "e"}, "message": "y".repeat(5000)})).unwrap();
        assert!(slim_event(&long).message.unwrap().chars().count() < 500);
    }

    #[test]
    fn no_row_popup_or_store_keeps_the_query_of_an_address() {
        let path = "p".repeat(crate::k8s::MAX_ERROR_CHARS - 30);
        for path in ["health", &path] {
            let get = format!("Get \"http://10.0.0.1:81/{path}?");
            let e: Event = from_value(json!({
                "metadata": {"name": "e"}, "message": format!("{get}token=dummy\": eof\nmore")
            }))
            .unwrap();
            let row = row_of::<EventListRow>(&e);
            let detail = row.detail.clone().unwrap();
            assert!(
                detail.ends_with(&format!("{get}…\": eof\nmore")),
                "{detail}"
            );
            let slim = slim_event(&e).message.unwrap();
            assert!(slim.starts_with(&format!("{get}…")), "{slim}");
            assert!(!format!("{row:?}{slim}").contains("token"));
        }
    }

    #[test]
    fn time_prefers_the_series_then_last_then_creation() {
        let series = from_value(json!({
            "metadata": {"name": "e"}, "lastTimestamp": "2026-12-14T10:00:00Z",
            "series": {"count": 2, "lastObservedTime": "2026-12-14T11:00:00.000000Z"}
        }))
        .unwrap();
        assert_eq!(
            event_time(&series),
            Some("2026-12-14T11:00:00Z".parse().unwrap())
        );
        assert_eq!(
            event_time(&event("e", Some("2026-12-14T10:00:00Z"))),
            Some("2026-12-14T10:00:00Z".parse().unwrap())
        );
        assert_eq!(event_time(&event("e", None)), None);
    }
}
