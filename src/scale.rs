use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::serde_json::Value;

use crate::ops::{Target, object_label};
use crate::ui::fit_text;

pub const SCALE_MAX: i32 = 100;
const MAX_DIGITS: usize = 3;
// Keeps the sentence and the one about the disks at two rows of a dialog.
const NAME_MAX: usize = 28;

// --- START FEATURE: scale-text ---
// The number of pods as it was typed, and what a scale will do, in words. A text that is not a
// number of the range is refused whole, never made into one.
pub fn wanted_pods(typed: &str) -> Option<i32> {
    let plain = typed.len() <= MAX_DIGITS && typed.bytes().all(|b| b.is_ascii_digit());
    let pods = typed.parse().ok().filter(|_| plain)?;
    (0..=SCALE_MAX).contains(&pods).then_some(pods)
}

pub fn scale_consequence(name: &str, from: i32, to: i32) -> String {
    let more = if from == 0 { "" } else { "more " };
    let text = match to.saturating_sub(from) {
        0 => "nothing changes".into(),
        1 => format!("one {more}pod is started"),
        started if started > 0 => format!("{started} {more}pods are started"),
        _ if to == 0 => format!("every {} pod stops", fit_text(name, NAME_MAX)),
        -1 => "one pod is stopped".into(),
        stopped => format!("{} pods are stopped", stopped.unsigned_abs()),
    };
    format!("{from} → {to}: {text}.")
}

// Whether Kubernetes also deletes the claims of the pods that a scale stops. Only a StatefulSet has
// these fields.
pub fn deletes_disks(object: &Value, from: i32, to: i32) -> bool {
    let policy = "/spec/persistentVolumeClaimRetentionPolicy/whenScaled";
    let templates = object.pointer("/spec/volumeClaimTemplates");
    to < from
        && object.pointer(policy).and_then(Value::as_str) == Some("Delete")
        && templates
            .and_then(Value::as_array)
            .is_some_and(|t| !t.is_empty())
}

// What `deletes_disks` means for the user, after the sentence of the scale.
pub fn disks_consequence(from: i32, to: i32) -> &'static str {
    if to > 0 && from - to == 1 {
        "Its disks (PersistentVolumeClaims) are deleted too, with the data on them."
    } else {
        "Their disks (PersistentVolumeClaims) are deleted too, with the data on them."
    }
}

// An HPA does nothing while its object has no pods, unless it may go down to 0 itself.
pub fn hpa_warning(
    hpas: &[HorizontalPodAutoscaler],
    target: &Target,
    to: Option<i32>,
) -> Option<String> {
    let hpa = hpas.iter().find(|hpa| looks_after(hpa, target))?;
    let name = hpa.metadata.name.as_deref().unwrap_or_default();
    let sets = format!(
        "The HPA {} also sets this number",
        object_label(&target.namespace, name)
    );
    let least = hpa.spec.min_replicas.unwrap_or(1);
    if to == Some(0) && least != 0 {
        return Some(format!("{sets}, but does nothing while it is 0."));
    }
    let most = hpa.spec.max_replicas;
    Some(format!(
        "{sets} ({least} to {most}) and may change it back."
    ))
}

fn looks_after(hpa: &HorizontalPodAutoscaler, target: &Target) -> bool {
    let of = &hpa.spec.scale_target_ref;
    let api = of.api_version.as_deref().unwrap_or_default();
    hpa.metadata.namespace.as_deref() == Some(&target.namespace)
        && api.split('/').next() == Some("apps")
        && (of.kind.as_str(), &of.name) == (target.kind.kind().as_str(), &target.name)
}
// --- END FEATURE: scale-text ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::Workload;
    use k8s_openapi::serde_json::{from_value, json};

    #[test]
    fn only_a_plain_number_from_0_to_100_is_taken() {
        for (typed, pods) in [
            ("0", Some(0)),
            ("3", Some(3)),
            ("003", Some(3)),
            ("100", Some(100)),
            ("101", None),
            ("250", None),
            ("", None),
            ("+5", None),
            ("-1", None),
            ("1 ", None),
            ("1.5", None),
            ("1k", None),
            ("s10", None),
            ("٣", None),
            ("0000", None),
            ("99999999999999999999", None),
        ] {
            assert_eq!(wanted_pods(typed), pods, "{typed:?}");
        }
    }

    #[test]
    fn the_consequence_counts_the_pods_that_start_or_stop() {
        for (from, to, says) in [
            (2, 3, "2 → 3: one more pod is started."),
            (2, 5, "2 → 5: 3 more pods are started."),
            (0, 1, "0 → 1: one pod is started."),
            (0, 4, "0 → 4: 4 pods are started."),
            (3, 1, "3 → 1: 2 pods are stopped."),
            (3, 2, "3 → 2: one pod is stopped."),
            (250, 100, "250 → 100: 150 pods are stopped."),
            (2, 0, "2 → 0: every web pod stops."),
            (1, 0, "1 → 0: every web pod stops."),
            (2, 2, "2 → 2: nothing changes."),
        ] {
            assert_eq!(scale_consequence("web", from, to), says);
        }
    }

    #[test]
    fn disks_go_only_when_the_number_goes_down_and_the_policy_says_delete() {
        let sts = |policy: Value, templates: Value| {
            json!({"spec": {"persistentVolumeClaimRetentionPolicy": policy,
                "volumeClaimTemplates": templates}})
        };
        let data = json!([{"metadata": {"name": "data"}}]);
        let delete = json!({"whenScaled": "Delete", "whenDeleted": "Retain"});
        let deleting = sts(delete.clone(), data.clone());
        for (from, to, goes) in [(3, 1, true), (3, 0, true), (1, 3, false), (2, 2, false)] {
            assert_eq!(deletes_disks(&deleting, from, to), goes, "{from} → {to}");
        }
        let kept = json!({"whenScaled": "Retain", "whenDeleted": "Delete"});
        for object in [
            sts(kept, data.clone()),
            sts(Value::Null, data),
            sts(delete.clone(), json!([])),
            sts(delete, Value::Null),
            json!({"spec": {"replicas": 3}}),
        ] {
            assert!(!deletes_disks(&object, 3, 1), "{object}");
        }
    }

    #[test]
    fn the_sentence_about_the_disks_fits_one_pod_and_many() {
        let many = "Their disks (PersistentVolumeClaims) are deleted too, with the data on them.";
        let one = "Its disks (PersistentVolumeClaims) are deleted too, with the data on them.";
        for (from, to, says) in [(3, 1, many), (3, 2, one), (1, 0, many), (3, 0, many)] {
            assert_eq!(disks_consequence(from, to), says, "{from} → {to}");
        }
    }

    fn hpa(namespace: &str, api: &str, kind: &str, name: &str) -> HorizontalPodAutoscaler {
        from_value(json!({"metadata": {"name": "auto", "namespace": namespace},
            "spec": {"scaleTargetRef": {"apiVersion": api, "kind": kind, "name": name},
                "minReplicas": 2, "maxReplicas": 10}}))
        .unwrap()
    }

    fn web() -> Target {
        Target {
            kind: Workload::Deployment,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u".into(),
        }
    }

    #[test]
    fn an_hpa_of_exactly_this_object_is_named_with_its_range() {
        let says = "The HPA lab/auto also sets this number (2 to 10) and may change it back.";
        let own = hpa("lab", "apps/v1", "Deployment", "web");
        for to in [Some(3), None] {
            let warning = hpa_warning(std::slice::from_ref(&own), &web(), to);
            assert_eq!(warning.as_deref(), Some(says));
        }
        let at_zero = "The HPA lab/auto also sets this number, but does nothing while it is 0.";
        let warning = hpa_warning(std::slice::from_ref(&own), &web(), Some(0));
        assert_eq!(warning.as_deref(), Some(at_zero));
        let mut to_zero = own.clone();
        to_zero.spec.min_replicas = Some(0);
        let warning = hpa_warning(&[to_zero], &web(), Some(0)).unwrap();
        assert!(
            warning.ends_with("(0 to 10) and may change it back."),
            "{warning}"
        );
        let mut unset = own;
        unset.spec.min_replicas = None;
        let warning = hpa_warning(&[unset], &web(), None).unwrap();
        assert!(warning.contains("(1 to 10)"), "{warning}");
        for other in [
            hpa("demo", "apps/v1", "Deployment", "web"),
            hpa("lab", "apps/v1", "StatefulSet", "web"),
            hpa("lab", "apps/v1", "Deployment", "web-2"),
            hpa("lab", "apps.kruise.io/v1", "Deployment", "web"),
        ] {
            assert_eq!(hpa_warning(&[other], &web(), None), None);
        }
    }

    #[test]
    fn an_hpa_of_a_hidden_name_is_not_taken_for_the_hpa_of_another_object() {
        let warns = |api: &str, kind: &str, name: &str| {
            let kept = crate::k8s::slim_hpa(&hpa("lab", api, kind, name));
            hpa_warning(&[kept], &web(), None).is_some()
        };
        assert!(warns("apps/v1", "Deployment", "web"));
        for (api, kind, name) in [
            ("apps/v1", "Deployment", "web\u{200b}"),
            ("apps/v1", "Deployment", "\u{7}web"),
            ("apps/v1", "Deployment\u{200b}", "web"),
            ("apps\u{200b}/v1", "Deployment", "web"),
        ] {
            assert!(!warns(api, kind, name), "{api:?} {kind:?} {name:?}");
        }
    }
}
