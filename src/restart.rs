use k8s_openapi::serde_json::Value;

use crate::ops::{Target, Workload};

const DEFAULT_SHARE: &str = "25%";

// --- START FEATURE: restart-text ---
// What a rollout restart will do to this object, for the dialog that asks; the error is why it
// would do nothing. `object` is the workload without its metadata.
pub fn consequence(target: &Target, object: &Value) -> Result<String, String> {
    let name = target.label();
    if paused(object) {
        return Err(format!(
            "The rollout of {name} is paused, so a restart would do nothing until it is resumed."
        ));
    }
    if on_delete(object) {
        return Ok(format!(
            "Nothing restarts by itself: {name} replaces a pod only after you delete it. \
             The new pod then uses the new template."
        ));
    }
    Ok(match target.kind {
        Workload::DaemonSet => daemonset(&name, object),
        _ if pods(object) <= 0 => no_pods(&name),
        Workload::Deployment => match deployment(&name, object) {
            (text, true) => and_no_more(&name, &text),
            (text, false) => text,
        },
        Workload::StatefulSet => statefulset(&name, object),
    })
}

// How a Deployment replaces its pods when its template changes.
pub fn replacing(name: &str, object: &Value) -> String {
    match pods(object) {
        ..=0 => no_pods(name),
        _ => deployment(name, object).0,
    }
}

fn no_pods(name: &str) -> String {
    format!("{name} has no pods now, so nothing is replaced.")
}

pub fn paused(object: &Value) -> bool {
    object.pointer("/spec/paused") == Some(&Value::Bool(true))
}

fn on_delete(object: &Value) -> bool {
    object.pointer("/spec/updateStrategy/type") == Some(&Value::from("OnDelete"))
}

pub fn on_nodes(object: &Value) -> i64 {
    number(object, "/status/desiredNumberScheduled", 0)
}

// How many pods a restart replaces by itself.
pub fn replaced(kind: Workload, object: &Value) -> i64 {
    match kind {
        _ if paused(object) || on_delete(object) => 0,
        Workload::Deployment => pods(object),
        Workload::StatefulSet => pods(object) - kept(object),
        Workload::DaemonSet => on_nodes(object),
    }
}

// How many pods a Deployment may have above its number while a rollout goes on.
pub fn surge(kind: Workload, object: &Value) -> i64 {
    let recreate = object.pointer("/spec/strategy/type") == Some(&Value::from("Recreate"));
    if kind != Workload::Deployment || recreate {
        return 0;
    }
    let share = Value::from(DEFAULT_SHARE);
    let limit = object.pointer("/spec/strategy/rollingUpdate/maxSurge");
    // Kubernetes rounds this one up.
    hundredths(limit.unwrap_or(&share), pods(object)).saturating_add(99) / 100
}

pub fn number(object: &Value, path: &str, unset: i64) -> i64 {
    let value = object.pointer(path).and_then(Value::as_i64);
    value.unwrap_or(unset)
}

// The number that is set, not how many run.
pub fn pods(object: &Value) -> i64 {
    number(object, "/spec/replicas", 1)
}

// A number of pods, or a share of `all` in hundredths of a pod, so the caller can round it.
fn hundredths(value: &Value, all: i64) -> i64 {
    let share = |text: &str| text.strip_suffix('%')?.parse::<i64>().ok();
    match value {
        Value::String(text) => share(text).unwrap_or(0).saturating_mul(all),
        _ => value.as_i64().unwrap_or(0).saturating_mul(100),
    }
}

// With whether the app stays up meanwhile.
fn deployment(name: &str, object: &Value) -> (String, bool) {
    let pods = pods(object);
    if object.pointer("/spec/strategy/type") == Some(&Value::from("Recreate")) {
        return (stops_first(name, pods), false);
    }
    let share = Value::from(DEFAULT_SHARE);
    let limit = |field: &str| {
        let value = object.pointer(&format!("/spec/strategy/rollingUpdate/{field}"));
        hundredths(value.unwrap_or(&share), pods)
    };
    // Rounded down, but one pod when nothing may be started beside the old ones either.
    let unavailable = match limit("maxUnavailable") / 100 {
        0 => i64::from(limit("maxSurge") == 0),
        n => n,
    };
    match pods {
        _ if unavailable >= pods => (may_stop_all(name, pods), false),
        1 => (one(name), true),
        _ => {
            let text = format!(
                "Kubernetes replaces the {pods} pods of {name} with new ones, a few at a time."
            );
            (text, true)
        }
    }
}

const ROLLING: &str = "/spec/updateStrategy/rollingUpdate";

// The pods that the partition of a StatefulSet leaves as they are.
fn kept(object: &Value) -> i64 {
    let partition = number(object, &format!("{ROLLING}/partition"), 0);
    // A count from the first pod, whatever `ordinals.start` is: measured on kind v1.37.0.
    partition.clamp(0, pods(object).max(0))
}

fn statefulset(name: &str, object: &Value) -> String {
    let pods = pods(object);
    let kept = kept(object);
    let replaced = pods - kept;
    let limit = object.pointer(&format!("{ROLLING}/maxUnavailable"));
    let at_once = limit.map_or(1, |value| hundredths(value, pods) / 100);
    let order = |one_by_one: &str| match at_once.min(replaced) {
        ..=1 => one_by_one.to_owned(),
        n => format!(", up to {n} at a time, the last ones first"),
    };
    match (kept, replaced) {
        (_, 0) => {
            format!("Its partition keeps every pod of {name} as it is, so nothing is replaced.")
        }
        // Unlike a Deployment it never starts the new pod beside the old one.
        (0, 1) => stops_first(name, pods),
        (0, _) if at_once >= pods => may_stop_all(name, pods),
        (0, _) => {
            let order = order(" one after the other, the last one first");
            and_no_more(
                name,
                &format!("Kubernetes replaces the {pods} pods of {name}{order}."),
            )
        }
        _ => {
            let order = order(", the last one first");
            format!(
                "Kubernetes replaces {replaced} of the {pods} pods of {name}{order}. \
                 Its partition keeps the others as they are."
            )
        }
    }
}

fn daemonset(name: &str, object: &Value) -> String {
    let nodes = on_nodes(object);
    let limit = object.pointer("/spec/updateStrategy/rollingUpdate/maxUnavailable");
    // Rounded up: more than all but one node is all of them.
    let all = limit.is_some_and(|value| hundredths(value, nodes) > (nodes - 1) * 100);
    // One is the default, and a part is rounded up to it.
    let one = limit.is_none_or(|value| (1..=100).contains(&hundredths(value, nodes)));
    let pace = match () {
        () if all && nodes > 1 => "maybe on all of them at once",
        () if one => "one node at a time",
        () => "a few nodes at a time",
    };
    and_no_more(
        name,
        &format!("Kubernetes replaces the pod of {name} on every node, {pace}."),
    )
}

fn stops_first(name: &str, pods: i64) -> String {
    let what = match pods {
        1 => format!("the pod of {name} first and then starts a new one"),
        _ => format!("all {pods} pods of {name} first and then starts new ones"),
    };
    format!("Kubernetes stops {what}. In between the app is down.")
}

fn may_stop_all(name: &str, pods: i64) -> String {
    let what = match pods {
        1 => format!("the pod of {name} before the new one is ready"),
        _ => format!("all {pods} pods of {name} before the new ones are ready"),
    };
    format!("Kubernetes may stop {what}. In between the app can be down.")
}

fn one(name: &str) -> String {
    format!("Kubernetes replaces the pod of {name} with a new one.")
}

fn and_no_more(name: &str, text: &str) -> String {
    format!("{text} Nothing else about {name} changes.")
}
// --- END FEATURE: restart-text ---

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::serde_json::json;

    fn target(kind: Workload) -> Target {
        Target {
            kind,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u".into(),
        }
    }

    fn says(kind: Workload, spec: Value) -> Result<String, String> {
        consequence(&target(kind), &json!({ "spec": spec }))
    }

    fn ok(text: &str) -> Result<String, String> {
        Ok(text.into())
    }

    #[test]
    fn a_deployment_says_how_its_pods_are_replaced() {
        let of = |spec| says(Workload::Deployment, spec);
        assert_eq!(
            of(json!({"replicas": 2, "strategy": {"type": "RollingUpdate"}})),
            ok(
                "Kubernetes replaces the 2 pods of lab/web with new ones, a few at a time. \
                Nothing else about lab/web changes."
            )
        );
        let one = ok("Kubernetes replaces the pod of lab/web with a new one. \
            Nothing else about lab/web changes.");
        assert_eq!(of(json!({"replicas": 1})), one);
        assert_eq!(of(json!({})), one, "an unset number means one");
        let recreate = |n| of(json!({"replicas": n, "strategy": {"type": "Recreate"}}));
        assert_eq!(
            recreate(3),
            ok(
                "Kubernetes stops all 3 pods of lab/web first and then starts new ones. \
                In between the app is down."
            )
        );
        assert_eq!(
            recreate(1),
            ok(
                "Kubernetes stops the pod of lab/web first and then starts a new one. \
                In between the app is down."
            )
        );
        let none = ok("lab/web has no pods now, so nothing is replaced.");
        assert_eq!(recreate(0), none);
        assert_eq!(of(json!({"replicas": 0})), none);
    }

    #[test]
    fn a_paused_deployment_is_refused() {
        let why = "The rollout of lab/web is paused, so a restart would do nothing until it is \
            resumed.";
        assert_eq!(
            says(Workload::Deployment, json!({"paused": true, "replicas": 2})),
            Err(why.into())
        );
        assert!(says(Workload::Deployment, json!({"paused": false})).is_ok());
    }

    #[test]
    fn a_statefulset_counts_only_the_pods_its_partition_lets_go() {
        let of = |n, start, partition| {
            let spec = json!({"replicas": n, "ordinals": {"start": start}, "updateStrategy":
                {"type": "RollingUpdate", "rollingUpdate": {"partition": partition}}});
            says(Workload::StatefulSet, spec)
        };
        assert_eq!(
            of(3, 0, 0),
            ok(
                "Kubernetes replaces the 3 pods of lab/web one after the other, the last one \
                first. Nothing else about lab/web changes."
            )
        );
        let some = ok(
            "Kubernetes replaces 1 of the 3 pods of lab/web, the last one first. \
            Its partition keeps the others as they are.",
        );
        assert_eq!(of(3, 0, 2), some);
        assert_eq!(of(3, 5, 2), some, "a partition is a count, not an ordinal");
        let kept = ok("Its partition keeps every pod of lab/web as it is, so nothing is replaced.");
        assert_eq!(of(3, 0, 3), kept);
        assert_eq!(of(3, 0, 9), kept);
        assert_eq!(of(3, 5, 7), kept);
    }

    #[test]
    fn a_daemonset_and_an_on_delete_strategy_have_their_own_words() {
        assert_eq!(
            says(Workload::DaemonSet, json!({})),
            ok(
                "Kubernetes replaces the pod of lab/web on every node, one node at a time. \
                Nothing else about lab/web changes."
            )
        );
        for kind in [Workload::DaemonSet, Workload::StatefulSet] {
            let text = "Nothing restarts by itself: lab/web replaces a pod only after you delete \
                it. The new pod then uses the new template.";
            assert_eq!(
                says(kind, json!({"updateStrategy": {"type": "OnDelete"}})),
                ok(text)
            );
        }
    }

    #[test]
    fn a_strategy_that_stops_many_pods_at_once_says_so() {
        let rolling = |n: i32, most: Value| {
            json!({"replicas": n, "strategy":
            {"type": "RollingUpdate", "rollingUpdate": {"maxUnavailable": most}}})
        };
        let of = |spec| says(Workload::Deployment, spec).unwrap();
        for most in [json!("100%"), json!(3), json!(9)] {
            assert_eq!(
                of(rolling(3, most)),
                "Kubernetes may stop all 3 pods of lab/web before the new ones are ready. \
                In between the app can be down."
            );
        }
        assert_eq!(
            of(rolling(1, json!(1))),
            "Kubernetes may stop the pod of lab/web before the new one is ready. \
            In between the app can be down."
        );
        let no_surge = json!({"replicas": 1, "strategy": {"rollingUpdate":
            {"maxSurge": 0, "maxUnavailable": "25%"}}});
        assert!(of(no_surge).starts_with("Kubernetes may stop the pod"));
        // Rounded down, as Kubernetes does: 99% of 2 is one pod.
        for most in [json!("99%"), json!(0), json!("?")] {
            assert!(of(rolling(2, most)).contains("a few at a time"));
        }
        let db = |n: i32, partition: i32, most: Value| {
            let update = json!({"partition": partition, "maxUnavailable": most});
            let spec = json!({"replicas": n, "updateStrategy": {"rollingUpdate": update}});
            says(Workload::StatefulSet, spec).unwrap()
        };
        assert_eq!(
            db(5, 0, json!(3)),
            "Kubernetes replaces the 5 pods of lab/web, up to 3 at a time, the last ones first. \
            Nothing else about lab/web changes."
        );
        assert_eq!(
            db(5, 3, json!("60%")),
            "Kubernetes replaces 2 of the 5 pods of lab/web, up to 2 at a time, the last ones \
            first. Its partition keeps the others as they are."
        );
        assert!(db(5, 0, json!("10%")).contains("one after the other"));
        assert_eq!(
            db(3, 0, json!("100%")),
            "Kubernetes may stop all 3 pods of lab/web before the new ones are ready. \
            In between the app can be down."
        );
        assert_eq!(
            db(1, 0, Value::Null),
            "Kubernetes stops the pod of lab/web first and then starts a new one. \
            In between the app is down."
        );
        let target = target(Workload::DaemonSet);
        let on = |nodes: i32, most: Value| {
            let object = json!({"status": {"desiredNumberScheduled": nodes},
                "spec": {"updateStrategy": {"rollingUpdate": {"maxUnavailable": most}}}});
            consequence(&target, &object).unwrap()
        };
        assert_eq!(
            on(3, json!("100%")),
            "Kubernetes replaces the pod of lab/web on every node, maybe on all of them at once. \
            Nothing else about lab/web changes."
        );
        for (nodes, most, says) in [
            (3, json!(1), "one node at a time"),
            (3, json!("10%"), "one node at a time"),
            (30, json!("10%"), "a few nodes at a time"),
            (5, json!(2), "a few nodes at a time"),
        ] {
            let told = on(nodes, most.clone());
            assert!(told.contains(says), "{nodes} {most}: {told}");
        }
    }

    #[test]
    fn a_long_name_is_cut() {
        let target = Target {
            kind: Workload::Deployment,
            namespace: "n".repeat(63),
            name: "w".repeat(253),
            uid: "u".into(),
        };
        let text = consequence(&target, &json!({})).unwrap();
        assert!(text.contains('…') && text.len() < 300, "{text}");
    }
}
