use k8s_openapi::api::core::v1::Event;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;
use k8s_openapi::jiff::Timestamp;
use k8s_openapi::serde_json::{Value, from_value};
use kube::core::DynamicObject;

use super::workloads::{
    MAX_KEY_COLUMN, finish, head_with_note_keys, long_fact, long_row, neutral_text, selects_all,
    wrap_rule,
};
use super::{Describe, NONE, Row, Section, row, selector_text};
use crate::audit::{told_name, told_part, told_path};
use crate::k8s::{
    Condition, ConditionHealth, GatewayKind, MAX_ERROR_CHARS, MAX_LISTENERS, addresses, conditions,
    cut_text, fit_item, hostnames, items, listener_text, parameters, parents, target_text,
    target_weight, text_at,
};

fn condition_text(c: &Condition, width: usize) -> String {
    let neutral = neutral_text(&c.status, &c.why);
    let (mark, detail) = match c.health {
        // "Accepted  Accepted" says nothing twice.
        ConditionHealth::Good if c.reason == c.kind => ('✓', ""),
        ConditionHealth::Good => ('✓', c.reason.as_str()),
        ConditionHealth::Bad => ('×', c.why.as_str()),
        ConditionHealth::Unknown => ('◷', c.why.as_str()),
        ConditionHealth::Neutral => ('·', neutral.as_str()),
    };
    let stale = if c.stale {
        " (before the last change)"
    } else {
        ""
    };
    let detail = format!("{detail}{stale}");
    format!("{mark} {:<width$}  {}", c.kind, detail.trim_start())
        .trim_end()
        .to_owned()
}

fn condition_rows<'a>(all: impl Iterator<Item = &'a Condition> + Clone, indent: &str) -> Vec<Row> {
    let width = all.clone().map(|c| c.kind.chars().count()).max();
    let width = width.unwrap_or(0).min(MAX_KEY_COLUMN);
    all.map(|c| long_row(indent, &condition_text(c, width)))
        .collect()
}

fn section(title: &str, rows: Vec<Row>) -> Option<Section> {
    (!rows.is_empty()).then(|| (title.to_owned(), rows))
}

fn wrapped(text: &str) -> impl Iterator<Item = Row> {
    let lines = wrap_rule(text).into_iter();
    lines.map(|line| (String::new(), line))
}

fn conditions_of(obj: &DynamicObject) -> Option<Section> {
    let all = conditions(&obj.data, "/status/conditions", obj.metadata.generation);
    section("Conditions", condition_rows(all.iter(), "  "))
}

fn or_none(text: &str) -> &str {
    if text.is_empty() { NONE } else { text }
}

fn describe_class(obj: &DynamicObject) -> (Vec<Row>, Vec<Option<Section>>) {
    let data = &obj.data;
    let controller = text_at(data, "/spec/controllerName");
    let mut facts = vec![
        row("Controller", controller.unwrap_or(NONE)),
        row("Parameters", parameters(data).as_deref().unwrap_or(NONE)),
    ];
    let description = text_at(data, "/spec/description");
    facts.extend(description.map(|d| row("Description", d)));
    (facts, vec![conditions_of(obj)])
}

fn allowed_routes(listener: &Value) -> String {
    let from = text_at(listener, "/allowedRoutes/namespaces/from");
    match from.unwrap_or("Same") {
        "Same" => "routes from its own namespace".into(),
        "All" => "routes from every namespace".into(),
        "None" => "no routes".into(),
        _ => {
            let chosen = listener.pointer("/allowedRoutes/namespaces/selector");
            let chosen = chosen.and_then(|s| from_value::<LabelSelector>(s.clone()).ok());
            if chosen.as_ref().is_some_and(selects_all) {
                return "routes from every namespace".into();
            }
            let chosen = selector_text(&chosen.unwrap_or_default());
            format!("routes from namespaces {chosen}")
        }
    }
}

// The certificate's Secret is only named; it is never read.
fn listener_rows(
    listener: &Value,
    statuses: &[Value],
    generation: Option<i64>,
    namespace: &str,
) -> Vec<Row> {
    let host = text_at(listener, "/hostname").unwrap_or("any host");
    let mut text = format!(
        "{} · {host} · {}",
        listener_text(listener),
        allowed_routes(listener)
    );
    let secrets = items(listener, "/tls/certificateRefs").iter();
    let secrets = secrets.filter(|s| text_at(s, "/name").is_some());
    let secrets = secrets.map(|s| target_text(s, namespace, "Secret"));
    let secrets: Vec<String> = secrets.collect();
    if !secrets.is_empty() {
        text += &format!(" · certificate {}", secrets.join(", "));
    }
    let mine = |s: &&Value| s.get("name") == listener.get("name");
    let status = statuses.iter().take(MAX_LISTENERS).find(mine);
    let all = status.map(|s| conditions(s, "/conditions", generation));
    let all = all.unwrap_or_default();
    let told = [ConditionHealth::Bad, ConditionHealth::Neutral];
    let wrong = all.iter().filter(|c| told.contains(&c.health));
    wrapped(&cut_text(&text))
        .chain(condition_rows(wrong, "    "))
        .collect()
}

fn describe_gateway(obj: &DynamicObject) -> (Vec<Row>, Vec<Option<Section>>) {
    let data = &obj.data;
    let class = text_at(data, "/spec/gatewayClassName");
    let facts = vec![
        row("Class", &told_name(class.unwrap_or(NONE))),
        long_fact("Address", or_none(&addresses(data).join(", "))),
    ];
    let statuses = items(data, "/status/listeners");
    let listeners = items(data, "/spec/listeners").iter().take(MAX_LISTENERS);
    let namespace = obj.metadata.namespace.as_deref().unwrap_or_default();
    let listeners = listeners
        .flat_map(|l| listener_rows(l, statuses, obj.metadata.generation, namespace))
        .collect();
    (
        facts,
        vec![section("Listeners", listeners), conditions_of(obj)],
    )
}

fn parent_rows(obj: &DynamicObject) -> Vec<Row> {
    let mut rows = Vec::new();
    for parent in parents(obj) {
        rows.push(row("", &format!("  {}{}", parent.name, parent.part)));
        if parent.conditions.is_empty() {
            rows.push(row("", "    ◷ no answer yet"));
        }
        rows.extend(condition_rows(parent.conditions.iter(), "    "));
    }
    if rows.is_empty() {
        rows.push(row("", &format!("  {NONE}")));
    }
    rows
}

// Only the names of the headers and query parameters: a value can be a token (security.md).
fn match_text(rule_match: &Value) -> String {
    let method = text_at(rule_match, "/method").map(|m| format!("{m} "));
    let path = told_path(text_at(rule_match, "/path/value").unwrap_or("/"));
    let path = match text_at(rule_match, "/path/type").unwrap_or("PathPrefix") {
        "Exact" => format!("exactly {path}"),
        "RegularExpression" => format!("matching {path}"),
        _ => format!("{path} and below"),
    };
    let named = |key: &str, word: &str| {
        let names: Vec<String> = items(rule_match, key)
            .iter()
            .filter_map(|p| text_at(p, "/name").map(told_part))
            .collect();
        if names.is_empty() {
            String::new()
        } else {
            format!(" · {word} {}", names.join(", "))
        }
    };
    let headers = named("/headers", "header");
    let query = named("/queryParams", "query");
    format!("{}{path}{headers}{query}", method.unwrap_or_default())
}

fn targets_text(rule: &Value, namespace: &str) -> String {
    let targets = items(rule, "/backendRefs");
    let text = |target: &Value| {
        let name = target_text(target, namespace, "Service");
        let weight = target_weight(target);
        if targets.len() > 1 || weight == 0 {
            format!("{name} (weight {weight})")
        } else {
            name
        }
    };
    let all: Vec<String> = targets.iter().map(text).collect();
    let filters = items(rule, "/filters").iter();
    let filters: Vec<&str> = filters.filter_map(|f| text_at(f, "/type")).collect();
    let to = if all.is_empty() {
        "no target".into()
    } else {
        all.join(", ")
    };
    let filters = match filters.as_slice() {
        [] => String::new(),
        some => format!(" · {}", some.join(", ")),
    };
    cut_text(&(to + &filters))
}

fn rule_rows(rule: &Value, namespace: &str) -> Vec<Row> {
    let to = targets_text(rule, namespace);
    let matches = items(rule, "/matches");
    let everything = [Value::Null];
    let matches = if matches.is_empty() {
        &everything
    } else {
        matches
    };
    let line = |m: &Value| {
        wrapped(&format!(
            "{} → {to}",
            fit_item(&match_text(m), MAX_ERROR_CHARS)
        ))
        .collect::<Vec<Row>>()
    };
    matches.iter().flat_map(line).collect()
}

fn describe_route(obj: &DynamicObject) -> (Vec<Row>, Vec<Option<Section>>) {
    let hosts: Vec<String> = hostnames(&obj.data).collect();
    let hosts = hosts.join(", ");
    let facts = vec![long_fact(
        "Hostnames",
        if hosts.is_empty() { "any" } else { &hosts },
    )];
    let namespace = obj.metadata.namespace.as_deref().unwrap_or_default();
    let rules = items(&obj.data, "/spec/rules").iter();
    let rules = rules.flat_map(|r| rule_rows(r, namespace)).collect();
    (
        facts,
        vec![
            section("Attached to", parent_rows(obj)),
            section("Rules", rules),
        ],
    )
}

// --- START FEATURE: describe-gateway-api ---
pub fn describe_gateway_api(
    kind: GatewayKind,
    obj: &DynamicObject,
    events: &[Event],
    now: Timestamp,
) -> Describe {
    let (facts, sections) = match kind {
        GatewayKind::Class => describe_class(obj),
        GatewayKind::Gateway => describe_gateway(obj),
        GatewayKind::Route => describe_route(obj),
    };
    let first = Some(head_with_note_keys(&obj.metadata, facts, now));
    let sections = [first].into_iter().chain(sections).collect();
    finish(kind.api_kind(), &obj.metadata, sections, events, now)
}
// --- END FEATURE: describe-gateway-api ---

#[cfg(test)]
mod tests;
