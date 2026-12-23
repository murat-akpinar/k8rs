use k8s_openapi::api::autoscaling::v2::{
    HorizontalPodAutoscaler, HorizontalPodAutoscalerCondition, HorizontalPodAutoscalerSpec,
    HorizontalPodAutoscalerStatus, MetricSpec, MetricStatus, MetricTarget, MetricValueStatus,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::jiff::Timestamp;

use super::bounded;
use super::kinds::{KindRow, Mark};
use super::summary::{self, Summary};
use super::workloads::{Identity, identity};
use crate::rules::hpa_findings;

const UNKNOWN: &str = "<unknown>";
const MAX_SHOWN: usize = 2;

// One metric as kubectl v1.37.0 `formatHPAMetrics` (printers.go:2543) prints it: `name: current/target`.
fn resource_text(name: &str, target: &MetricTarget, current: Option<&MetricValueStatus>) -> String {
    let (seen, wanted) = match &target.average_value {
        Some(average) => (
            current
                .and_then(|c| c.average_value.as_ref())
                .map(|q| q.0.clone()),
            average.0.clone(),
        ),
        None => (
            current
                .and_then(|c| c.average_utilization)
                .map(|u| format!("{u}%")),
            target
                .average_utilization
                .map_or_else(|| "<auto>".into(), |u| format!("{u}%")),
        ),
    };
    format!(
        "{}: {}/{}",
        bounded(name),
        seen.map_or_else(|| UNKNOWN.into(), |s| bounded(&s)),
        bounded(&wanted)
    )
}

fn metric_text(spec: &MetricSpec, status: Option<&MetricStatus>) -> String {
    let resource = spec.resource.as_ref().map(|r| {
        let current = status.and_then(|s| s.resource.as_ref()).map(|s| &s.current);
        resource_text(&r.name, &r.target, current)
    });
    let container = spec.container_resource.as_ref().map(|r| {
        let current = status
            .and_then(|s| s.container_resource.as_ref())
            .map(|s| &s.current);
        resource_text(&r.name, &r.target, current)
    });
    // TODO: Pods, Object and External metrics print `<unknown type>` until a box adds them.
    resource
        .or(container)
        .unwrap_or_else(|| "<unknown type>".into())
}

// Every metric, in spec order; the table cell shows the first `MAX_SHOWN`, describe all of them.
pub fn metric_texts(hpa: &HorizontalPodAutoscaler) -> Vec<String> {
    let specs = hpa.spec.metrics.as_deref().unwrap_or_default();
    let statuses = hpa
        .status
        .as_ref()
        .and_then(|s| s.current_metrics.as_deref())
        .unwrap_or_default();
    let texts = specs.iter().enumerate();
    texts
        .map(|(i, spec)| metric_text(spec, statuses.get(i)))
        .collect()
}

pub fn targets_text(hpa: &HorizontalPodAutoscaler) -> String {
    let all = metric_texts(hpa);
    match all.len() {
        0 => "<none>".into(),
        n if n <= MAX_SHOWN => all.join(", "),
        n => format!(
            "{} + {} more...",
            all[..MAX_SHOWN].join(", "),
            n - MAX_SHOWN
        ),
    }
}

// The Problems rule decides what is stuck, so the mark never disagrees with that tab.
fn scaling_mark(hpa: &HorizontalPodAutoscaler) -> Mark {
    let conditions = hpa.status.as_ref().and_then(|s| s.conditions.as_deref());
    let has = |kind: &str, status: &str| {
        let mut all = conditions.unwrap_or_default().iter();
        all.any(|c| c.type_ == kind && c.status == status)
    };
    match has("ScalingActive", "True") && !has("AbleToScale", "False") {
        _ if !hpa_findings(hpa).is_empty() => Mark::Warn,
        true => Mark::Ok,
        false => Mark::None,
    }
}

// --- START FEATURE: hpa-row ---
#[derive(Debug, PartialEq)]
pub struct HpaRow {
    id: Identity,
    pub reference: String,
    pub targets: String,
    pub min_pods: String,
    pub max_pods: i32,
    pub replicas: i32,
    mark: Mark,
}

impl KindRow for HpaRow {
    type Obj = HorizontalPodAutoscaler;
    const COLUMNS: &'static [&'static str] = &[
        "NAMESPACE",
        "NAME",
        "REFERENCE",
        "TARGETS",
        "MINPODS",
        "MAXPODS",
        "REPLICAS",
        "AGE",
    ];

    fn from_obj(obj: &HorizontalPodAutoscaler) -> Self {
        let spec = &obj.spec;
        let target = &spec.scale_target_ref;
        Self {
            id: identity(&obj.metadata),
            reference: format!("{}/{}", bounded(&target.kind), bounded(&target.name)),
            targets: targets_text(obj),
            min_pods: spec
                .min_replicas
                .map_or_else(|| "<unset>".into(), |n| n.to_string()),
            max_pods: spec.max_replicas,
            replicas: obj
                .status
                .as_ref()
                .map_or(0, |s| s.current_replicas.unwrap_or(0)),
            mark: scaling_mark(obj),
        }
    }
    fn name(&self) -> &str {
        &self.id.name
    }
    fn namespace(&self) -> Option<&str> {
        Some(&self.id.namespace)
    }
    fn created(&self) -> Option<Timestamp> {
        self.id.created
    }
    fn cells(&self) -> Vec<String> {
        vec![
            self.reference.clone(),
            self.targets.clone(),
            self.min_pods.clone(),
            self.max_pods.to_string(),
            self.replicas.to_string(),
        ]
    }
    fn mark(&self) -> Mark {
        self.mark
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::hpa(obj, self)
    }
}
// --- END FEATURE: hpa-row ---

// The Problems rule reads the identity and the conditions; the spec and the metrics stay behind.
pub fn slim_hpa(hpa: &HorizontalPodAutoscaler) -> HorizontalPodAutoscaler {
    let meta = &hpa.metadata;
    let conditions = hpa.status.as_ref().and_then(|s| s.conditions.clone());
    let cut = |c: HorizontalPodAutoscalerCondition| HorizontalPodAutoscalerCondition {
        message: c.message.as_deref().map(bounded),
        reason: c.reason.as_deref().map(bounded),
        ..c
    };
    HorizontalPodAutoscaler {
        metadata: ObjectMeta {
            name: meta.name.clone(),
            namespace: meta.namespace.clone(),
            ..ObjectMeta::default()
        },
        spec: HorizontalPodAutoscalerSpec::default(),
        status: Some(HorizontalPodAutoscalerStatus {
            conditions: conditions.map(|c| c.into_iter().map(cut).collect()),
            ..HorizontalPodAutoscalerStatus::default()
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::kinds::{row_of, table_row};
    use k8s_openapi::serde_json::{self, from_value, json};

    fn hpa(value: serde_json::Value) -> HorizontalPodAutoscaler {
        from_value(value).unwrap()
    }

    #[test]
    fn slim_hpa_keeps_identity_and_bounds_the_condition_text() {
        let h = hpa(
            json!({"metadata": {"name": "h", "namespace": "n", "labels": {"a": "b"}},
            "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "d"}, "maxReplicas": 3},
            "status": {"conditions": [{"type": "ScalingActive", "status": "False",
                "reason": "R".repeat(100_000), "message": "m".repeat(100_000)}]}}),
        );
        let slim = slim_hpa(&h);
        assert_eq!(slim.metadata.name.as_deref(), Some("h"));
        assert!(slim.metadata.labels.is_none() && slim.spec.max_replicas == 0);
        let c = &slim.status.unwrap().conditions.unwrap()[0];
        assert!(c.reason.as_deref().unwrap().len() < 1000);
        assert!(c.message.as_deref().unwrap().len() < 1000);
    }

    #[test]
    fn the_captured_hpa_equals_the_kubectl_line() {
        let base = format!("{}/tests/fixtures/hpas/web", env!("CARGO_MANIFEST_DIR"));
        let obj: HorizontalPodAutoscaler =
            serde_json::from_str(&std::fs::read_to_string(format!("{base}.json")).unwrap())
                .unwrap();
        let line = std::fs::read_to_string(format!("{base}.txt")).unwrap();
        let words: Vec<_> = line.split_whitespace().collect();
        let row = table_row(&HpaRow::from_obj(&obj));
        // kubectl prints `cpu: <unknown>/50%` as three words.
        assert_eq!(row.cells.join(" "), words[1..words.len() - 1].join(" "));
        assert_eq!(row.cells[1], "cpu: <unknown>/50%");
    }

    #[test]
    fn targets_with_a_current_value_a_second_metric_and_a_third_that_is_counted() {
        let obj = hpa(json!({
            "metadata": {"name": "h", "namespace": "lab"},
            "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "web"}, "maxReplicas": 5,
                "metrics": [
                    {"type": "Resource", "resource": {"name": "cpu", "target": {"type": "Utilization", "averageUtilization": 50}}},
                    {"type": "Resource", "resource": {"name": "memory", "target": {"type": "AverageValue", "averageValue": "200Mi"}}},
                    {"type": "Pods", "pods": {"metric": {"name": "q"}, "target": {"type": "AverageValue", "averageValue": "1"}}}]},
            "status": {"desiredReplicas": 2, "currentReplicas": 3, "currentMetrics": [
                {"type": "Resource", "resource": {"name": "cpu", "current": {"averageUtilization": 80}}},
                {"type": "Resource", "resource": {"name": "memory", "current": {"averageValue": "100Mi"}}}]}
        }));
        assert_eq!(
            targets_text(&obj),
            "cpu: 80%/50%, memory: 100Mi/200Mi + 1 more..."
        );
        let row = row_of::<HpaRow>(&obj);
        assert_eq!(row.cells[0], "Deployment/web");
        assert_eq!(row.cells[4], "3");
    }

    #[test]
    fn no_metrics_unset_min_and_a_pods_metric_read_like_kubectl() {
        let bare = hpa(
            json!({"metadata": {"name": "h"}, "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "w"}, "maxReplicas": 3}}),
        );
        let row = row_of::<HpaRow>(&bare);
        assert_eq!(
            (row.cells[1].as_str(), row.cells[2].as_str()),
            ("<none>", "<unset>")
        );
        let pods = hpa(
            json!({"metadata": {"name": "h"}, "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "w"}, "maxReplicas": 3,
            "metrics": [{"type": "Pods", "pods": {"metric": {"name": "q"}, "target": {"type": "AverageValue", "averageValue": "1"}}}]}}),
        );
        assert_eq!(targets_text(&pods), "<unknown type>");
        let auto = hpa(
            json!({"metadata": {"name": "h"}, "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "w"}, "maxReplicas": 3,
            "metrics": [{"type": "Resource", "resource": {"name": "cpu", "target": {"type": "Utilization"}}}]}}),
        );
        assert_eq!(targets_text(&auto), "cpu: <unknown>/<auto>");
    }

    #[test]
    fn hostile_hpa_text_reaches_the_row_stripped_and_cut() {
        let mut h = HorizontalPodAutoscaler::default();
        h.metadata.name = Some("h\x1b[2J".into());
        let spec = &mut h.spec;
        spec.scale_target_ref.kind = "D\x07".into();
        spec.scale_target_ref.name = "n".repeat(10_000);
        let row = row_of::<HpaRow>(&h);
        assert_eq!(row.name, "h[2J");
        assert!(row.cells[0].starts_with("D/n") && row.cells[0].chars().count() <= 450);
    }
}
