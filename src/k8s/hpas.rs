use k8s_openapi::api::autoscaling::v2::{
    CrossVersionObjectReference, HorizontalPodAutoscaler, HorizontalPodAutoscalerCondition,
    HorizontalPodAutoscalerSpec, HorizontalPodAutoscalerStatus, MetricSpec, MetricStatus,
    MetricTarget, MetricValueStatus,
};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::jiff::Timestamp;

use super::kinds::{KindRow, Mark};
use super::summary::{self, Summary};
use super::workloads::{Identity, identity};
use super::{MAX_ERROR_CHARS, bounded_message, cut_text};
use crate::rules::hpa_findings;

const UNKNOWN: &str = "<unknown>";
const MAX_SHOWN: usize = 2;

// kubectl prints a quantity that a present status or target lacks as Go's nil.
fn quantity_text(quantity: Option<&Quantity>) -> String {
    quantity.map_or_else(|| "<nil>".into(), |q| cut_text(&q.0))
}

// How a metric text writes the name of a resource: the API checks it only in a container metric.
type Tell = fn(&str) -> String;

// The metric texts follow kubectl v1.37.0 `formatHPAMetrics` (printers.go:2543).
fn resource_text(
    name: String,
    target: &MetricTarget,
    current: Option<&MetricValueStatus>,
) -> String {
    let (seen, wanted) = match &target.average_value {
        Some(average) => (
            current.map(|c| quantity_text(c.average_value.as_ref())),
            quantity_text(Some(average)),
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
    let seen = seen.unwrap_or_else(|| UNKNOWN.into());
    format!("{name}: {seen}/{wanted}")
}

fn pods_text(target: &MetricTarget, current: Option<&MetricValueStatus>) -> String {
    let seen = current.map_or_else(
        || UNKNOWN.into(),
        |c| quantity_text(c.average_value.as_ref()),
    );
    format!("{seen}/{}", quantity_text(target.average_value.as_ref()))
}

// Object and External: a missing average is unknown, a missing value is nil, as in kubectl.
fn value_text(target: &MetricTarget, current: Option<&MetricValueStatus>) -> String {
    let (seen, wanted, suffix) = match &target.average_value {
        Some(average) => {
            let seen = current.and_then(|c| c.average_value.as_ref());
            (
                seen.map(|q| quantity_text(Some(q))),
                Some(average),
                " (avg)",
            )
        }
        None => {
            let seen = current.map(|c| quantity_text(c.value.as_ref()));
            (seen, target.value.as_ref(), "")
        }
    };
    let seen = seen.unwrap_or_else(|| UNKNOWN.into());
    format!("{seen}/{}{suffix}", quantity_text(wanted))
}

fn metric_text(spec: &MetricSpec, status: Option<&MetricStatus>, tell: Tell) -> String {
    if let Some(r) = &spec.resource {
        let current = status.and_then(|s| s.resource.as_ref()).map(|s| &s.current);
        resource_text(tell(&r.name), &r.target, current)
    } else if let Some(r) = &spec.container_resource {
        let current = status.and_then(|s| s.container_resource.as_ref());
        resource_text(tell(&r.name), &r.target, current.map(|s| &s.current))
    } else if let Some(p) = &spec.pods {
        let current = status.and_then(|s| s.pods.as_ref()).map(|s| &s.current);
        pods_text(&p.target, current)
    } else if let Some(o) = &spec.object {
        let current = status.and_then(|s| s.object.as_ref()).map(|s| &s.current);
        value_text(&o.target, current)
    } else if let Some(e) = &spec.external {
        let current = status.and_then(|s| s.external.as_ref()).map(|s| &s.current);
        value_text(&e.target, current)
    } else {
        "<unknown type>".into()
    }
}

// Every metric, in spec order; the table cell shows the first `MAX_SHOWN`, describe all of them.
pub fn metric_texts(hpa: &HorizontalPodAutoscaler, tell: Tell) -> Vec<String> {
    let specs = hpa.spec.metrics.as_deref().unwrap_or_default();
    let statuses = hpa
        .status
        .as_ref()
        .and_then(|s| s.current_metrics.as_deref())
        .unwrap_or_default();
    let texts = specs.iter().enumerate();
    texts
        .map(|(i, spec)| metric_text(spec, statuses.get(i), tell))
        .collect()
}

pub fn targets_text(hpa: &HorizontalPodAutoscaler, tell: Tell) -> String {
    let all = metric_texts(hpa, tell);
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
    let mut all = conditions.unwrap_or_default().iter();
    match all.any(|c| c.type_ == "ScalingActive" && c.status == "True") {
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
            reference: cut_text(&format!("{}/{}", target.kind, target.name)),
            targets: targets_text(obj, cut_text),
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

// The Problems rule reads the identity and the conditions, a scale the target and the range; the
// metrics stay behind. The target is only cut, not cleaned: it is compared, never shown, and a name
// without its hidden characters is the name of another object.
pub fn slim_hpa(hpa: &HorizontalPodAutoscaler) -> HorizontalPodAutoscaler {
    let meta = &hpa.metadata;
    let of = &hpa.spec.scale_target_ref;
    let conditions = hpa.status.as_ref().and_then(|s| s.conditions.clone());
    let raw = |text: &str| text.chars().take(MAX_ERROR_CHARS).collect::<String>();
    let cut = |c: HorizontalPodAutoscalerCondition| HorizontalPodAutoscalerCondition {
        message: c.message.as_deref().map(|m| bounded_message(Some(m))),
        reason: c.reason.as_deref().map(cut_text),
        ..c
    };
    HorizontalPodAutoscaler {
        metadata: ObjectMeta {
            name: meta.name.clone(),
            namespace: meta.namespace.clone(),
            ..ObjectMeta::default()
        },
        spec: HorizontalPodAutoscalerSpec {
            scale_target_ref: CrossVersionObjectReference {
                api_version: of.api_version.as_deref().map(raw),
                kind: raw(&of.kind),
                name: raw(&of.name),
            },
            min_replicas: hpa.spec.min_replicas,
            max_replicas: hpa.spec.max_replicas,
            ..HorizontalPodAutoscalerSpec::default()
        },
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
            "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "d"}, "maxReplicas": 3,
                "metrics": [{"type": "Resource"}]},
            "status": {"conditions": [{"type": "ScalingActive", "status": "False",
                "reason": "R".repeat(100_000), "message": "m".repeat(100_000)}]}}),
        );
        let slim = slim_hpa(&h);
        assert_eq!(slim.metadata.name.as_deref(), Some("h"));
        assert!(slim.metadata.labels.is_none() && slim.spec.metrics.is_none());
        let spec = (slim.spec.min_replicas, slim.spec.max_replicas);
        assert_eq!(spec, (None, 3), "what a scale warns of");
        assert_eq!(slim.spec.scale_target_ref.name, "d");
        let mut long = h.clone();
        let of = &mut long.spec.scale_target_ref;
        (of.kind, of.name) = ("k".repeat(100_000), "n".repeat(100_000));
        of.api_version = Some("v".repeat(100_000));
        let of = slim_hpa(&long).spec.scale_target_ref;
        let api = of.api_version.unwrap();
        assert!([of.kind, of.name, api].iter().all(|text| text.len() < 1000));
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
            targets_text(&obj, cut_text),
            "cpu: 80%/50%, memory: 100Mi/200Mi + 1 more..."
        );
        let row = row_of::<HpaRow>(&obj);
        assert_eq!(row.cells[0], "Deployment/web");
        assert_eq!(row.cells[4], "3");
    }

    #[test]
    fn no_metrics_unset_min_and_an_unknown_type_read_like_kubectl() {
        let bare = hpa(
            json!({"metadata": {"name": "h"}, "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "w"}, "maxReplicas": 3}}),
        );
        let row = row_of::<HpaRow>(&bare);
        assert_eq!(
            (row.cells[1].as_str(), row.cells[2].as_str()),
            ("<none>", "<unset>")
        );
        assert_eq!(
            metric_text(&from_value(json!({"type": "New"})).unwrap(), None, cut_text),
            "<unknown type>"
        );
        let auto = hpa(
            json!({"metadata": {"name": "h"}, "spec": {"scaleTargetRef": {"kind": "Deployment", "name": "w"}, "maxReplicas": 3,
            "metrics": [{"type": "Resource", "resource": {"name": "cpu", "target": {"type": "Utilization"}}}]}}),
        );
        assert_eq!(targets_text(&auto, cut_text), "cpu: <unknown>/<auto>");
    }

    // The text kubectl v1.37.4 printed for the pairs on kind-k8rs (2026-12-25).
    fn assert_metric(kind: &str, target: serde_json::Value, rows: [(serde_json::Value, &str); 4]) {
        let key = kind.to_lowercase();
        let object = json!({"apiVersion": "v1", "kind": "Service", "name": "s"});
        let source = |field: &str, value: &serde_json::Value| {
            json!({"type": kind, &key: {"name": "cpu", "metric": {"name": "q"},
                "describedObject": object, field: value}})
        };
        let spec = from_value(source("target", &target)).unwrap();
        for (current, want) in rows {
            let status = (!current.is_null())
                .then(|| from_value::<MetricStatus>(source("current", &current)).unwrap());
            assert_eq!(
                metric_text(&spec, status.as_ref(), cut_text),
                want,
                "{kind} {current}"
            );
        }
    }

    #[test]
    fn a_pods_metric_reads_like_kubectl() {
        let target = json!({"type": "AverageValue", "averageValue": "100m"});
        let rows = [
            (json!(null), "<unknown>/100m"),
            (json!({"averageValue": "50m"}), "50m/100m"),
            (json!({"value": "1500"}), "<nil>/100m"),
            (json!({"averageValue": "50m", "value": "1500"}), "50m/100m"),
        ];
        assert_metric("Pods", target, rows);
    }

    fn assert_value_or_average(kind: &str) {
        let average = json!({"type": "AverageValue", "averageValue": "100m"});
        let both = json!({"averageValue": "50m", "value": "1500"});
        let rows = [
            (json!(null), "<unknown>/100m (avg)"),
            (json!({"averageValue": "50m"}), "50m/100m (avg)"),
            (json!({"value": "1500"}), "<unknown>/100m (avg)"),
            (both.clone(), "50m/100m (avg)"),
        ];
        assert_metric(kind, average, rows);
        let rows = [
            (json!(null), "<unknown>/2k"),
            (json!({"averageValue": "50m"}), "<nil>/2k"),
            (json!({"value": "1500"}), "1500/2k"),
            (both, "1500/2k"),
        ];
        assert_metric(kind, json!({"type": "Value", "value": "2k"}), rows);
    }

    #[test]
    fn an_object_metric_reads_like_kubectl() {
        assert_value_or_average("Object");
    }

    #[test]
    fn an_external_metric_reads_like_kubectl() {
        assert_value_or_average("External");
    }

    #[test]
    fn a_resource_metric_with_an_average_target_reads_like_kubectl() {
        let target = json!({"type": "AverageValue", "averageValue": "100m"});
        let rows = [
            (json!(null), "cpu: <unknown>/100m"),
            (json!({"averageValue": "50m"}), "cpu: 50m/100m"),
            (json!({"averageUtilization": 5}), "cpu: <nil>/100m"),
            (
                json!({"averageValue": "50m", "averageUtilization": 5}),
                "cpu: 50m/100m",
            ),
        ];
        assert_metric("Resource", target, rows);
    }

    #[test]
    fn hostile_quantities_reach_the_target_text_stripped_and_cut() {
        let long = format!("\x1b[2J{}", "9".repeat(10_000));
        let most = 2 * crate::k8s::MAX_ERROR_CHARS + "/ (avg)".len();
        for (kind, field) in [
            ("pods", "averageValue"),
            ("object", "value"),
            ("external", "averageValue"),
        ] {
            let object = json!({"kind": "Service", "name": "s"});
            let source = |side: &str| {
                json!({"type": "T", kind: {"metric": {"name": "q"}, "describedObject": object,
                    side: {"type": "T", field: long}}})
            };
            let status = from_value(source("current")).unwrap();
            let text = metric_text(
                &from_value(source("target")).unwrap(),
                Some(&status),
                cut_text,
            );
            assert!(text.starts_with("[2J9") && text.contains("/[2J9"), "{kind}");
            assert!(
                !text.contains('\x1b') && text.chars().count() <= most,
                "{kind}"
            );
        }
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
