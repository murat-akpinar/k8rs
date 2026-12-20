use k8s_openapi::api::apps::v1::{DaemonSet, DaemonSetSpec, Deployment, StatefulSet};
use k8s_openapi::api::core::v1::{Event, PodTemplateSpec, Service};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use k8s_openapi::jiff::Timestamp;

use super::{
    Describe, NONE, ObjectMeta, Row, Section, bounded, event_rows, insert_after, mask_env,
    meta_section, pairs, resources_text, row, selector_text, trim_meta,
};
use crate::k8s::external_ip_text;
use crate::yaml::Shown;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;

fn count(n: Option<i32>) -> i32 {
    n.unwrap_or(0)
}

fn limit_text(limit: Option<&IntOrString>) -> String {
    match limit {
        Some(IntOrString::Int(n)) => n.to_string(),
        Some(IntOrString::String(s)) => s.clone(),
        None => "0".into(),
    }
}

fn title(kind: &str, meta: &ObjectMeta) -> String {
    let namespace = meta.namespace.as_deref().unwrap_or_default();
    let name = meta.name.as_deref().unwrap_or_default();
    bounded(&format!("{kind} · {namespace}/{name}"))
}

// Name, namespace, created and labels, then `facts` after them.
fn head(meta: &ObjectMeta, facts: Vec<Row>, now: Timestamp) -> Section {
    let (_, mut rows) = meta_section(meta, now);
    insert_after(&mut rows, &["Created", "Labels"], facts);
    (String::new(), rows)
}

// Images and sizes only: env values are never read here, and the stored object has them blanked.
fn template_section(template: &PodTemplateSpec) -> Section {
    let spec = template.spec.as_ref();
    let init = spec
        .and_then(|s| s.init_containers.as_deref())
        .unwrap_or_default();
    let main = spec.map_or(&[][..], |s| s.containers.as_slice());
    let init = init.iter().map(|c| ("Init", c));
    let main = main.iter().map(|c| ("Container", c));
    let mut rows = Vec::new();
    for (label, c) in init.chain(main) {
        let image = c.image.as_deref().unwrap_or(NONE);
        rows.push(row("", &format!("  {label}   {}   {image}", c.name)));
        rows.push(row(
            "",
            &format!("    {}", resources_text(c.resources.as_ref())),
        ));
    }
    ("Pod template".into(), rows)
}

// `(type, status, reason, message)`; a condition that is not "True" is the problem.
type Cond = (String, String, Option<String>, Option<String>);

fn cond(
    kind: Option<String>,
    status: Option<String>,
    reason: Option<String>,
    message: Option<String>,
) -> Cond {
    (
        kind.unwrap_or_default(),
        status.unwrap_or_default(),
        reason,
        message,
    )
}

fn conditions_section(conditions: Vec<Cond>) -> Option<Section> {
    let width = conditions.iter().map(|c| c.0.chars().count()).max()?;
    let rows = conditions
        .iter()
        .map(|(kind, status, reason, message)| {
            let ok = status == "True";
            let detail = match (ok, message.as_deref().filter(|m| !m.is_empty())) {
                (false, Some(m)) => m,
                _ => reason.as_deref().unwrap_or_default(),
            };
            let mark = if ok { '✓' } else { '×' };
            let pad = " ".repeat(width - kind.chars().count());
            row("", format!("  {mark} {kind}{pad}  {detail}").trim_end())
        })
        .collect();
    Some(("Conditions".into(), rows))
}

fn selector(selector: &LabelSelector) -> Row {
    row("Selector", &selector_text(selector))
}

fn finish(
    kind: &str,
    meta: &ObjectMeta,
    sections: Vec<Option<Section>>,
    events: &[Event],
    now: Timestamp,
) -> Describe {
    Describe {
        title: title(kind, meta),
        sections: sections.into_iter().flatten().collect(),
        events: event_rows(events, now),
    }
}

// What a describe view keeps of a workload: env values blanked before the object is held at
// all (security.md), the last-applied annotation dropped, annotations bounded (the template's too).
pub fn whole<K: Shown>(obj: &K) -> K {
    let mut obj = obj.clone();
    obj.pod_spec_mut().into_iter().for_each(mask_env);
    trim_meta(obj.meta_mut());
    obj.template_meta_mut().into_iter().for_each(trim_meta);
    obj
}

// --- START FEATURE: describe-workloads ---
// Facts of a workload object and its pod template, in plain words. The template's env is not
// read; the object is also masked where the watch delivers it (`whole`).
pub fn describe_deployment(obj: &Deployment, events: &[Event], now: Timestamp) -> Describe {
    let spec = &obj.spec;
    let status = obj.status.clone().unwrap_or_default();
    let rolling = spec
        .strategy
        .as_ref()
        .and_then(|s| s.rolling_update.as_ref());
    let kind = spec.strategy.as_ref().and_then(|s| s.type_.as_deref());
    let strategy = match kind.unwrap_or("RollingUpdate") {
        "RollingUpdate" => format!(
            "RollingUpdate · at most {} unavailable, {} extra",
            limit_text(rolling.and_then(|r| r.max_unavailable.as_ref())),
            limit_text(rolling.and_then(|r| r.max_surge.as_ref()))
        ),
        other => other.to_owned(),
    };
    let replicas = format!(
        "{} wanted · {} updated · {} ready · {} available",
        spec.replicas.unwrap_or(1),
        count(status.updated_replicas),
        count(status.ready_replicas),
        count(status.available_replicas)
    );
    let facts = vec![
        selector(&spec.selector),
        row("Replicas", &replicas),
        row("Strategy", &strategy),
    ];
    let conditions = status.conditions.into_iter().flatten();
    let conditions = conditions.map(|c| cond(c.type_, c.status, c.reason, c.message));
    let sections = vec![
        Some(head(&obj.metadata, facts, now)),
        Some(template_section(&spec.template)),
        conditions_section(conditions.collect()),
    ];
    finish("Deployment", &obj.metadata, sections, events, now)
}

pub fn describe_statefulset(obj: &StatefulSet, events: &[Event], now: Timestamp) -> Describe {
    let spec = &obj.spec;
    let status = obj.status.clone().unwrap_or_default();
    let replicas = format!(
        "{} wanted · {} current · {} updated · {} ready",
        spec.replicas.unwrap_or(1),
        count(status.current_replicas),
        count(status.updated_replicas),
        count(status.ready_replicas)
    );
    let update = spec
        .update_strategy
        .as_ref()
        .and_then(|s| s.type_.as_deref());
    let mut facts = vec![
        selector(&spec.selector),
        row("Replicas", &replicas),
        row("Strategy", update.unwrap_or("RollingUpdate")),
    ];
    if let Some(service) = spec.service_name.as_deref().filter(|s| !s.is_empty()) {
        facts.push(row("Service", service));
    }
    let conditions = status.conditions.into_iter().flatten();
    let conditions = conditions.map(|c| cond(c.type_, c.status, c.reason, c.message));
    let sections = vec![
        Some(head(&obj.metadata, facts, now)),
        Some(template_section(&spec.template)),
        conditions_section(conditions.collect()),
    ];
    finish("StatefulSet", &obj.metadata, sections, events, now)
}

fn daemonset_strategy(spec: &DaemonSetSpec) -> String {
    let strategy = spec.update_strategy.as_ref();
    let rolling = strategy.and_then(|s| s.rolling_update.as_ref());
    match strategy
        .and_then(|s| s.type_.as_deref())
        .unwrap_or("RollingUpdate")
    {
        "RollingUpdate" => format!(
            "RollingUpdate · at most {} unavailable",
            limit_text(rolling.and_then(|r| r.max_unavailable.as_ref()))
        ),
        other => other.to_owned(),
    }
}

pub fn describe_daemonset(obj: &DaemonSet, events: &[Event], now: Timestamp) -> Describe {
    let spec = &obj.spec;
    let status = obj.status.clone().unwrap_or_default();
    let nodes = format!(
        "{} wanted · {} running · {} ready · {} updated · {} available",
        status.desired_number_scheduled,
        status.current_number_scheduled,
        status.number_ready,
        count(status.updated_number_scheduled),
        count(status.number_available)
    );
    let how = daemonset_strategy(spec);
    let node_selector = spec
        .template
        .spec
        .as_ref()
        .and_then(|p| p.node_selector.as_ref());
    let on = node_selector.map_or_else(|| NONE.to_owned(), pairs);
    let mut facts = vec![
        selector(&spec.selector),
        row("Nodes", &nodes),
        row("Node selector", &on),
        row("Strategy", &how),
    ];
    if status.number_misscheduled > 0 {
        let text = format!(
            "{} on nodes that should not run it",
            status.number_misscheduled
        );
        facts.insert(2, row("Misscheduled", &text));
    }
    let conditions = status.conditions.into_iter().flatten();
    let conditions = conditions.map(|c| cond(c.type_, c.status, c.reason, c.message));
    let sections = vec![
        Some(head(&obj.metadata, facts, now)),
        Some(template_section(&spec.template)),
        conditions_section(conditions.collect()),
    ];
    finish("DaemonSet", &obj.metadata, sections, events, now)
}

fn port_line(p: &k8s_openapi::api::core::v1::ServicePort) -> String {
    let target = match &p.target_port {
        Some(IntOrString::Int(n)) => n.to_string(),
        Some(IntOrString::String(s)) => s.clone(),
        None => p.port.to_string(),
    };
    let protocol = p.protocol.as_deref().unwrap_or("TCP");
    let node = p.node_port.filter(|&n| n > 0);
    let node = node.map_or_else(String::new, |n| format!("   node port {n}"));
    let name = p.name.as_deref().unwrap_or("-");
    format!("  {name}   {}/{protocol} → {target}{node}", p.port)
}

pub fn describe_service(obj: &Service, events: &[Event], now: Timestamp) -> Describe {
    let spec = obj.spec.clone().unwrap_or_default();
    let kind = spec.type_.clone().unwrap_or_else(|| "ClusterIP".into());
    let chosen = match &spec.selector {
        Some(map) if !map.is_empty() => pairs(map),
        _ => NONE.to_owned(),
    };
    let ips = match spec.cluster_ips.as_deref() {
        Some(all) if all.len() > 1 => all.join(", "),
        _ => spec.cluster_ip.clone().unwrap_or_else(|| NONE.into()),
    };
    let facts = vec![
        row("Type", &kind),
        row("Selector", &chosen),
        row("Cluster IP", &ips),
        row("External IP", &external_ip_text(obj)),
        row(
            "Affinity",
            spec.session_affinity.as_deref().unwrap_or("None"),
        ),
    ];
    let lines: Vec<Row> = spec
        .ports
        .iter()
        .flatten()
        .map(|p| row("", &port_line(p)))
        .collect();
    let ports = (!lines.is_empty()).then(|| ("Ports".to_owned(), lines));
    let sections = vec![Some(head(&obj.metadata, facts, now)), ports];
    finish("Service", &obj.metadata, sections, events, now)
}
// --- END FEATURE: describe-workloads ---
