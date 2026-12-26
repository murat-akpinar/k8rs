use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;

use crate::ops::{Target, object_label};

pub const SCALE_MAX: i32 = 100;
const MAX_DIGITS: usize = 3;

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
        _ if to == 0 => format!("every {name} pod stops"),
        -1 => "one pod is stopped".into(),
        stopped => format!("{} pods are stopped", stopped.unsigned_abs()),
    };
    format!("{from} → {to}: {text}.")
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
}
