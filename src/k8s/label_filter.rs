use std::collections::BTreeMap;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, LabelSelectorRequirement};
use kube::core::{Expression, Selector, SelectorExt};

use super::services::MAX_SELECTOR_LABELS;
use super::{ShellCommand, bounded, filtered_command};

fn name_matches(name: &str, query: &str) -> bool {
    name.to_lowercase().contains(&query.to_lowercase())
}

// --- START FEATURE: label-filter ---
// The `/` text of a list: with a `=` it means what `kubectl -l` means by it, else a part of the name.
// `App.selected` counts the rows it takes, and a write acts on the selected one.
#[derive(Debug, PartialEq)]
pub enum RowFilter {
    Name(String),
    Labels(Selector),
    Unfinished,
}

impl RowFilter {
    pub fn of(text: &str) -> Self {
        if !text.contains('=') {
            return Self::Name(text.to_owned());
        }
        let text = text.trim();
        let parts = text.strip_suffix(',').unwrap_or(text).split(',');
        let labels: Option<Selector> = parts.map(expression).collect();
        labels.map_or(Self::Unfinished, Self::Labels)
    }

    pub fn takes(&self, name: &str, labels: &BTreeMap<String, String>) -> bool {
        match self {
            Self::Name(query) => name_matches(name, query),
            Self::Labels(selector) => selector.matches(labels),
            Self::Unfinished => false,
        }
    }
}

// No label has other characters. kubectl refuses such a `!=`, which would take every row here.
fn plain(text: &str, also: &str) -> bool {
    let fits = |c: char| c.is_ascii_alphanumeric() || also.contains(c);
    text.chars().all(fits)
}

fn expression(part: &str) -> Option<Expression> {
    let (key, value) = part.split_once('=')?;
    let not = key.strip_suffix('!');
    let key = not.unwrap_or(key).trim().to_owned();
    let value = match not {
        Some(_) => value,
        None => value.strip_prefix('=').unwrap_or(value),
    };
    let value = value.trim().to_owned();
    match not {
        _ if key.is_empty() => None,
        None => Some(Expression::Equal(key, value)),
        Some(_) if plain(&key, "-_./") && plain(&value, "-_.") => {
            Some(Expression::NotEqual(key, value))
        }
        Some(_) => None,
    }
}

pub fn filtered_list(base: ShellCommand, text: &str) -> ShellCommand {
    match RowFilter::of(text) {
        RowFilter::Labels(selector) => base.then(" -l").word(&selector.to_string()),
        RowFilter::Name(_) | RowFilter::Unfinished => filtered_command(base, text),
    }
}

// The selector as a list of pods can use it: cleaned and cut like the labels of a row, which it is
// compared with. None when it is empty (it would take every pod), too big, or has an unknown operator.
pub(super) fn usable_selector(selector: &LabelSelector) -> Option<Selector> {
    let rules = selector.match_expressions.as_deref().unwrap_or_default();
    let values = |r: &LabelSelectorRequirement| r.values.as_ref().map_or(1, |v| v.len().max(1));
    let labels = selector.match_labels.as_ref().map_or(0, BTreeMap::len);
    let size = labels + rules.iter().map(values).sum::<usize>();
    if !(1..=MAX_SELECTOR_LABELS).contains(&size) {
        return None;
    }
    let cleaned = |r: &LabelSelectorRequirement| LabelSelectorRequirement {
        key: bounded(&r.key),
        operator: r.operator.clone(),
        values: (r.values.as_ref()).map(|all| all.iter().map(|v| bounded(v)).collect()),
    };
    let cleaned = LabelSelector {
        match_labels: Some(bounded_labels(selector.match_labels.as_ref())),
        match_expressions: Some(rules.iter().map(cleaned).collect()),
    };
    Selector::try_from(cleaned).ok()
}

pub(super) fn bounded_labels(
    labels: Option<&BTreeMap<String, String>>,
) -> BTreeMap<String, String> {
    let all = labels.into_iter().flatten();
    all.map(|(k, v)| (bounded(k), bounded(v))).collect()
}
// --- END FEATURE: label-filter ---

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_matches_the_name_only_ignoring_case() {
        assert!(name_matches("web-7d4", "Web"));
        assert!(!name_matches("web-7d4", "lab"));
        assert!(name_matches("web-7d4", ""));
    }

    fn labels(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        let owned = |(k, v): &(&str, &str)| ((*k).to_owned(), (*v).to_owned());
        pairs.iter().map(owned).collect()
    }

    // The names `kubectl get … -l <text>` gave on kind-k8rs (v1.37.0) on 2026-12-29 for `api`,
    // `web` of the namespace demo and the node, each in its own list. Nothing where it refused.
    fn taken(text: &str) -> Vec<&'static str> {
        let filter = RowFilter::of(text);
        let rows = [
            ("api", labels(&[])),
            (
                "web",
                labels(&[("app", "web"), ("pod-template-hash", "55f4595f4b")]),
            ),
            (
                "node",
                labels(&[
                    ("kubernetes.io/os", "linux"),
                    ("node-role.kubernetes.io/control-plane", ""),
                ]),
            ),
        ];
        let took = rows.iter().filter(|(name, l)| filter.takes(name, l));
        took.map(|(name, _)| *name).collect()
    }

    #[test]
    fn a_label_text_takes_the_rows_kubectl_gives_for_it() {
        for (text, want) in [
            ("app=web", &["web"][..]),
            ("app==web", &["web"]),
            ("app!=web", &["api", "node"]),
            ("app=WEB", &[]),
            ("APP=web", &[]),
            ("app=we", &[]),
            ("app=", &[]),
            ("app!=", &["api", "web", "node"]),
            ("node-role.kubernetes.io/control-plane=", &["node"]),
            ("node-role.kubernetes.io/control-plane!=", &["api", "web"]),
            ("kubernetes.io/os=linux", &["node"]),
            ("nokey=", &[]),
            ("nokey!=x", &["api", "web", "node"]),
            (" app = web ", &["web"]),
            ("app=web , app!=api", &["web"]),
            ("app=web,pod-template-hash=55f4595f4b", &["web"]),
            ("app=web,pod-template-hash=x", &[]),
            ("app=web,app=api", &[]),
            ("app!=web,app!=api", &["api", "node"]),
        ] {
            assert_eq!(taken(text), want, "{text}");
        }
    }

    #[test]
    fn a_text_kubectl_refuses_takes_no_row() {
        for text in [
            "=web",
            "!=web",
            "=",
            ",app=web",
            "app=web,,app=web",
            "app=a=b",
            "app!=a=b",
            "app===web",
            "app!==web",
            "app=!web",
            "app=a; rm b",
            "app!=a; rm b",
            "!app!=web",
            "app! =web",
            "app= =web",
            "a b!=c",
            "app!=(web)",
            "app!=wéb",
            "app!=a/b",
        ] {
            assert_eq!(taken(text), [""; 0], "{text}");
        }
    }

    #[test]
    fn a_comma_at_the_end_is_ignored_and_a_label_without_a_value_is_unfinished() {
        assert_eq!(taken("app=web,"), ["web"]);
        assert_eq!(taken("app=web , "), ["web"]);
        for text in ["=web", "app=web,tier", "app=web,,"] {
            assert_eq!(RowFilter::of(text), RowFilter::Unfinished, "{text}");
        }
    }

    #[test]
    fn a_text_without_an_equals_sign_is_still_a_part_of_the_name() {
        assert_eq!(taken(""), ["api", "web", "node"]);
        assert_eq!(taken("WE"), ["web"]);
        assert_eq!(taken("a,b"), [""; 0]);
    }

    #[test]
    fn the_command_has_l_for_labels_and_grep_for_a_name() {
        let list = |text| filtered_list("kubectl get pods -A".into(), text);
        for (text, end) in [
            ("", ""),
            ("web", " | grep -i web"),
            ("app=web", " -l app=web"),
            ("app==web", " -l app=web"),
            ("a!=b", " -l 'a!=b'"),
            (" app = web , tier=db,", " -l 'app=web,tier=db'"),
            ("app=a; rm b", " -l 'app=a; rm b'"),
            ("app=$(id)", " -l 'app=$(id)'"),
            ("=web", " | grep -i '=web'"),
        ] {
            assert_eq!(list(text), format!("kubectl get pods -A{end}"), "{text}");
        }
    }
}
