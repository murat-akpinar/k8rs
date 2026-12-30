use k8s_openapi::api::core::v1::Node;

use crate::drain::rank;
use crate::k8s::{Mark, Summary, cut_text, plain};

// --- START FEATURE: version-report ---
// https://kubernetes.io/releases/version-skew-policy/#kubelet, read 2026-12-25: a kubelet is never
// newer than the API server and up to 3 minor versions older, or up to 2 when it is below 1.25.
const KUBELET_MAX_SKEW: u32 = 3;
const OLD_KUBELET_MAX_SKEW: u32 = 2;
const OLD_KUBELET_BELOW: (u32, u32) = (1, 25);
const NOT_KNOWN: &str = "–";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Skew {
    Same,
    Older(u32),
    Newer(u32),
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VersionRow {
    // As the API sent it.
    pub node: String,
    pub kubelet: String,
    pub skew: Skew,
    pub supported: bool,
}

fn number(text: &str) -> Option<u32> {
    let digits = text.bytes().all(|b| b.is_ascii_digit());
    text.parse().ok().filter(|_| digits)
}

// The major and minor version of `v1.37.0` or `v1.37.0-eks-1a2b3c`.
fn minor_version(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.strip_prefix('v')?.splitn(3, '.');
    let (major, minor) = (number(parts.next()?)?, number(parts.next()?)?);
    parts.next().map(|_| (major, minor))
}

// In minor versions. Across major versions there is no such distance.
pub fn kubelet_skew(apiserver: &str, kubelet: &str) -> Skew {
    match (minor_version(apiserver), minor_version(kubelet)) {
        (Some((a, api)), Some((k, node))) if a == k => match api.cmp(&node) {
            std::cmp::Ordering::Equal => Skew::Same,
            std::cmp::Ordering::Greater => Skew::Older(api - node),
            std::cmp::Ordering::Less => Skew::Newer(node - api),
        },
        _ => Skew::Unknown,
    }
}

fn max_skew(kubelet: &str) -> u32 {
    match minor_version(kubelet) {
        Some(version) if version < OLD_KUBELET_BELOW => OLD_KUBELET_MAX_SKEW,
        _ => KUBELET_MAX_SKEW,
    }
}

// As the API sent it; empty when the node does not say.
pub fn kubelet_version(node: &Node) -> &str {
    let info = node.status.as_ref().and_then(|s| s.node_info.as_ref());
    info.map(|i| i.kubelet_version.as_str()).unwrap_or_default()
}

fn row(apiserver: &str, node: &Node) -> VersionRow {
    let kubelet = kubelet_version(node);
    let skew = kubelet_skew(apiserver, kubelet);
    VersionRow {
        node: node.metadata.name.clone().unwrap_or_default(),
        kubelet: cut_text(kubelet),
        skew,
        supported: match skew {
            Skew::Same => true,
            Skew::Older(n) => n <= max_skew(kubelet),
            Skew::Newer(_) | Skew::Unknown => false,
        },
    }
}

pub fn version_rows(apiserver: &str, nodes: &[Node]) -> Vec<VersionRow> {
    let mut rows: Vec<VersionRow> = nodes.iter().map(|n| row(apiserver, n)).collect();
    rows.sort_by(|a, b| {
        let key = |r: &VersionRow| rank(r.mark(false));
        key(a).cmp(&key(b)).then_with(|| a.node.cmp(&b.node))
    });
    rows
}

pub fn or_unknown(version: &str) -> &str {
    if version.is_empty() {
        NOT_KNOWN
    } else {
        version
    }
}

impl VersionRow {
    // `stale`: the nodes stopped updating, so no version is called fine or wrong.
    pub fn mark(&self, stale: bool) -> Mark {
        match self.skew {
            _ if stale => Mark::None,
            Skew::Unknown => Mark::None,
            _ if self.supported => Mark::Ok,
            _ => Mark::Error,
        }
    }

    fn sentence(&self, apiserver: &str, stale: bool) -> String {
        let not = if self.supported { "" } else { "not " };
        match self.skew {
            _ if stale => "Cannot tell: the nodes are out of date.".into(),
            Skew::Same if self.kubelet == apiserver => "Same version as the API server.".into(),
            Skew::Same => "Same minor version as the API server, which is supported.".into(),
            Skew::Older(n) => {
                let versions = if n == 1 { "version" } else { "versions" };
                format!("{n} minor {versions} older than the API server, which is {not}supported.")
            }
            Skew::Newer(_) => "Newer than the API server, which is not supported.".into(),
            Skew::Unknown => "Cannot compare these versions.".into(),
        }
    }

    // The cells of the table after the node's name.
    pub fn cells(&self, apiserver: &str, stale: bool) -> Vec<String> {
        let compared = match self.skew {
            Skew::Same if self.kubelet == apiserver => "same".into(),
            Skew::Same => "same minor".into(),
            Skew::Older(n) => format!("{n} older"),
            Skew::Newer(n) => format!("{n} newer"),
            Skew::Unknown => NOT_KNOWN.into(),
        };
        let supported = match self.mark(stale) {
            Mark::Ok => "yes",
            Mark::Error => "no",
            _ => NOT_KNOWN,
        };
        let kubelet = or_unknown(&self.kubelet).to_owned();
        vec![kubelet, compared, supported.into()]
    }

    pub fn summary(&self, apiserver: &str, stale: bool) -> Summary {
        let max = max_skew(&self.kubelet);
        let which = if max == KUBELET_MAX_SKEW {
            "a kubelet"
        } else {
            "a kubelet below 1.25"
        };
        let rule = format!(
            "{which} may be up to {max} minor versions older than the API server, never newer"
        );
        let facts = [
            ("API server", or_unknown(apiserver).to_owned()),
            ("Kubelet", or_unknown(&self.kubelet).to_owned()),
            ("Rule", rule),
        ];
        plain(&self.sentence(apiserver, stale), &facts)
    }
}
// --- END FEATURE: version-report ---

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::jiff::Timestamp;
    use k8s_openapi::serde_json::{from_value, json};

    const API: &str = "v1.37.0";

    fn node(name: &str, kubelet: &str) -> Node {
        from_value(json!({"metadata": {"name": name}, "status": {"nodeInfo": {
            "kubeletVersion": kubelet, "architecture": "", "bootID": "", "kernelVersion": "",
            "containerRuntimeVersion": "", "kubeProxyVersion": "", "machineID": "",
            "operatingSystem": "", "osImage": "", "systemUUID": ""}}}))
        .unwrap()
    }

    fn one(apiserver: &str, kubelet: &str) -> VersionRow {
        version_rows(apiserver, &[node("n", kubelet)]).remove(0)
    }

    fn sentence(row: &VersionRow, stale: bool) -> String {
        row.summary(API, stale).sentence.text(Timestamp::UNIX_EPOCH)
    }

    #[test]
    fn a_kubelet_is_compared_by_its_minor_version() {
        for (api, kubelet, skew) in [
            (API, "v1.37.0", Skew::Same),
            (API, "v1.37.4", Skew::Same),
            (API, "v1.37.0-eks-1a2b3c", Skew::Same),
            ("v1.37.1-gke.100", "v1.36.9+k3s1", Skew::Older(1)),
            (API, "v1.33.0", Skew::Older(4)),
            (API, "v1.39.0", Skew::Newer(2)),
        ] {
            assert_eq!(kubelet_skew(api, kubelet), skew, "{api} {kubelet}");
        }
    }

    #[test]
    fn versions_that_cannot_be_read_or_have_another_major_are_unknown() {
        for text in [
            "",
            "v",
            "1.37.0",
            "v1.37",
            "v1.+37.0",
            "v1.x.0",
            "v1.99999999999.0",
            "v2.37.0",
            "garbage",
        ] {
            assert_eq!(kubelet_skew(API, text), Skew::Unknown, "{text}");
            assert_eq!(kubelet_skew(text, API), Skew::Unknown, "{text}");
        }
        let row = version_rows(API, &[Node::default()]).remove(0);
        assert!(!row.supported && row.mark(false) == Mark::None);
        assert_eq!(row.cells(API, false), ["–", "–", "–"]);
    }

    #[test]
    fn supported_ends_at_three_minors_older_and_two_for_a_kubelet_below_1_25() {
        for (api, kubelet, supported) in [
            (API, "v1.37.0", true),
            (API, "v1.34.0", true),
            (API, "v1.33.0", false),
            (API, "v1.38.0", false),
            ("v1.28.0", "v1.25.0", true),
            ("v1.27.0", "v1.24.0", false),
            ("v1.26.0", "v1.24.0", true),
        ] {
            assert_eq!(one(api, kubelet).supported, supported, "{api} {kubelet}");
        }
        let rule = one("v1.27.0", "v1.24.0").summary("v1.27.0", false).facts[2]
            .value
            .text(Timestamp::UNIX_EPOCH);
        assert!(rule.starts_with("a kubelet below 1.25 may be up to 2 minor"));
    }

    #[test]
    fn each_row_says_how_the_kubelet_compares() {
        for (kubelet, mark, cells, text) in [
            (
                "v1.37.0",
                Mark::Ok,
                ["same", "yes"],
                "Same version as the API server.",
            ),
            (
                "v1.37.4",
                Mark::Ok,
                ["same minor", "yes"],
                "Same minor version as the API server, which is supported.",
            ),
            (
                "v1.36.0",
                Mark::Ok,
                ["1 older", "yes"],
                "1 minor version older than the API server, which is supported.",
            ),
            (
                "v1.33.0",
                Mark::Error,
                ["4 older", "no"],
                "4 minor versions older than the API server, which is not supported.",
            ),
            (
                "v1.38.0",
                Mark::Error,
                ["1 newer", "no"],
                "Newer than the API server, which is not supported.",
            ),
            (
                "odd",
                Mark::None,
                ["–", "–"],
                "Cannot compare these versions.",
            ),
        ] {
            let row = one(API, kubelet);
            assert_eq!(row.mark(false), mark, "{kubelet}");
            assert_eq!(row.cells(API, false)[1..], cells, "{kubelet}");
            assert_eq!(sentence(&row, false), text);
            assert_eq!(row.mark(true), Mark::None);
            assert_eq!(row.cells(API, true)[2], "–");
            assert_eq!(
                sentence(&row, true),
                "Cannot tell: the nodes are out of date."
            );
        }
    }

    #[test]
    fn a_cut_version_ends_in_a_mark() {
        let node = json!({"metadata": {"name": "n"},
            "status": {"nodeInfo": {"kubeletVersion": "v".repeat(401)}}});
        let row = version_rows("v1.37.0", &[from_value(node).unwrap()]).remove(0);
        let kubelet = &row.summary("v1.37.0", false).facts[1].value;
        let want = format!("{}…", "v".repeat(399));
        assert_eq!(kubelet.text(k8s_openapi::jiff::Timestamp::UNIX_EPOCH), want);
    }

    #[test]
    fn unsupported_nodes_come_first_then_by_name() {
        let nodes = [
            node("d", "?"),
            node("c", "v1.37.0"),
            node("a", "v1.36.0"),
            node("z", "v1.38.0"),
        ];
        let rows = version_rows(API, &nodes);
        let names: Vec<&str> = rows.iter().map(|r| r.node.as_str()).collect();
        assert_eq!(names, ["z", "a", "c", "d"]);
    }

    #[test]
    fn a_kubelet_version_is_stripped_and_cut() {
        let row = one(API, &format!("v1.37.0-\u{1b}[2J{}", "x".repeat(100_000)));
        assert!(row.kubelet.len() < 5000 && !row.kubelet.contains('\u{1b}'));
        assert_eq!(row.skew, Skew::Same);
    }
}
