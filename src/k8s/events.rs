use std::collections::HashSet;

use k8s_openapi::api::core::v1::Event;
use k8s_openapi::jiff::Timestamp;

use super::bounded;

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
        .map(|m| bounded(m.lines().next().unwrap_or_default()));
    event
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

// Keeps the newest EVENTS_MAX; the store stays in key order.
pub fn trim_events(events: &mut Vec<Event>) {
    let excess = events.len().saturating_sub(EVENTS_MAX);
    if excess == 0 {
        return;
    }
    let mut oldest_first: Vec<usize> = (0..events.len()).collect();
    oldest_first.sort_by_key(|&i| event_time(&events[i]));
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
    use k8s_openapi::serde_json::{from_value, json};

    fn event(name: &str, last: Option<&str>) -> Event {
        from_value(json!({"metadata": {"name": name}, "lastTimestamp": last})).unwrap()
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
