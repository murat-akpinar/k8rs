use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use k8s_openapi::api::core::v1::{Namespace, Node, Pod};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
use k8s_openapi::jiff::Timestamp;
use kube::api::ListParams;
use kube::config::{KubeConfigOptions, Kubeconfig};
use kube::{Api, Client, Config};

use crate::certs::{KubeCert, kubeconfig_certs};

const API_TIMEOUT: Duration = Duration::from_secs(10);
const UNKNOWN_PHASE: &str = "Unknown";
const PAGE_SIZE: u32 = 500;
const MAX_ERROR_CHARS: usize = 400;

pub struct Cluster {
    pub client: Client,
    pub context: String,
    pub server: String,
    pub certs: Vec<KubeCert>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Counts {
    pub nodes_ready: usize,
    pub nodes_total: usize,
    pub pods_by_phase: BTreeMap<String, usize>,
}

pub struct Overview {
    pub context: String,
    pub server: String,
    pub k8s_version: String,
    pub counts: Counts,
    pub created: Option<Time>,
    pub certs: Vec<KubeCert>,
}

pub fn strip_control(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

// Build-time failures arrive as kube::Error::Auth, request-time ones as kube::Error::Service.
fn is_auth(err: &anyhow::Error) -> bool {
    err.chain().any(|e| e.is::<kube::client::AuthError>())
}

// --- START FEATURE: safe-error-text ---
// kube errors can carry an exec plugin's whole stdout (tokens) or a raw proxy/HTML body;
// auth failures get a fixed sentence, everything else is stripped and bounded.
pub fn error_text(err: &anyhow::Error) -> String {
    if is_auth(err) {
        return "authentication with the kubeconfig's credentials failed".into();
    }
    strip_control(&format!("{err:#}"))
        .chars()
        .take(MAX_ERROR_CHARS)
        .collect()
}
// --- END FEATURE: safe-error-text ---

fn resolve_context(flag: Option<&str>, current: Option<String>) -> Result<String> {
    flag.map(str::to_owned)
        .or(current)
        .ok_or_else(|| anyhow!("the kubeconfig has no current-context; pass --context <name>"))
}

// --- START FEATURE: kube-connect ---
// Resolved like kubectl: $KUBECONFIG (merged) or ~/.kube/config, then --context or current-context.
// TLS comes from the kubeconfig untouched; the timeouts bound every request on this client.
pub async fn connect(context: Option<&str>) -> Result<Cluster> {
    let kubeconfig = Kubeconfig::read().context("could not read the kubeconfig")?;
    let context = resolve_context(context, kubeconfig.current_context.clone())?;
    let options = KubeConfigOptions {
        context: Some(context.clone()),
        ..KubeConfigOptions::default()
    };
    let mut config = Config::from_custom_kubeconfig(kubeconfig, &options)
        .await
        .with_context(|| format!("could not load context '{}'", strip_control(&context)))?;
    // TODO: watches (Live updates) idle longer than API_TIMEOUT; give them their own client.
    config.connect_timeout = Some(API_TIMEOUT);
    config.read_timeout = Some(API_TIMEOUT);
    config.write_timeout = Some(API_TIMEOUT);
    config.reset_reader_on_write = true;
    let server = config
        .cluster_url
        .to_string()
        .trim_end_matches('/')
        .to_owned();
    let certs = kubeconfig_certs(&config, Timestamp::now());
    let client = Client::try_from(config).context("could not build the API client")?;
    Ok(Cluster {
        client,
        context,
        server,
        certs,
    })
}
// --- END FEATURE: kube-connect ---

// Pages, so only one page of pods is held while counting.
async fn pod_phases(pods: &Api<Pod>) -> Result<BTreeMap<String, usize>> {
    let mut phases = BTreeMap::new();
    let mut params = ListParams::default().limit(PAGE_SIZE);
    loop {
        let page = pods.list(&params).await?;
        add_phases(&mut phases, &page.items);
        match page.metadata.continue_.filter(|t| !t.is_empty()) {
            Some(token) => params = params.continue_token(&token),
            None => return Ok(phases),
        }
    }
}

pub async fn fetch_overview(cluster: &Cluster) -> Result<Overview> {
    let client = &cluster.client;
    let all = ListParams::default();
    let nodes = Api::<Node>::all(client.clone());
    let pods = Api::<Pod>::all(client.clone());
    let namespaces = Api::<Namespace>::all(client.clone());
    let (version, nodes, pods_by_phase, kube_system) = tokio::try_join!(
        async { client.apiserver_version().await.context("get /version") },
        async { nodes.list(&all).await.context("list nodes") },
        async {
            pod_phases(&pods)
                .await
                .context("list pods in all namespaces")
        },
        async {
            namespaces
                .get("kube-system")
                .await
                .context("get namespace kube-system")
        },
    )?;
    Ok(Overview {
        context: strip_control(&cluster.context),
        server: strip_control(&cluster.server),
        k8s_version: strip_control(&version.git_version),
        counts: Counts {
            pods_by_phase,
            ..summarise(&nodes.items, &[])
        },
        created: kube_system.metadata.creation_timestamp,
        certs: cluster.certs.clone(),
    })
}

fn is_ready(node: &Node) -> bool {
    let conditions = node.status.as_ref().and_then(|s| s.conditions.as_deref());
    conditions
        .unwrap_or_default()
        .iter()
        .any(|c| c.type_ == "Ready" && c.status == "True")
}

fn phase(pod: &Pod) -> String {
    let phase = pod.status.as_ref().and_then(|s| s.phase.as_deref());
    strip_control(phase.unwrap_or(UNKNOWN_PHASE))
}

fn add_phases(phases: &mut BTreeMap<String, usize>, pods: &[Pod]) {
    for phase in pods.iter().map(phase) {
        *phases.entry(phase).or_insert(0) += 1;
    }
}

pub fn summarise(nodes: &[Node], pods: &[Pod]) -> Counts {
    let mut pods_by_phase = BTreeMap::new();
    add_phases(&mut pods_by_phase, pods);
    Counts {
        nodes_ready: nodes.iter().filter(|n| is_ready(n)).count(),
        nodes_total: nodes.len(),
        pods_by_phase,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::api::core::v1::{NodeCondition, NodeStatus, PodStatus};

    fn node(ready: Option<&str>) -> Node {
        let conditions = ready.map(|status| {
            vec![NodeCondition {
                type_: "Ready".into(),
                status: status.into(),
                ..NodeCondition::default()
            }]
        });
        Node {
            status: Some(NodeStatus {
                conditions,
                ..NodeStatus::default()
            }),
            ..Node::default()
        }
    }

    fn pod(phase: Option<&str>) -> Pod {
        Pod {
            status: Some(PodStatus {
                phase: phase.map(Into::into),
                ..PodStatus::default()
            }),
            ..Pod::default()
        }
    }

    fn phases(list: &[(&str, usize)]) -> BTreeMap<String, usize> {
        list.iter().map(|&(p, n)| (p.to_owned(), n)).collect()
    }

    #[test]
    fn summarises_a_healthy_cluster() {
        let counts = summarise(
            &[node(Some("True"))],
            &[pod(Some("Running")), pod(Some("Running"))],
        );
        assert_eq!(
            counts,
            Counts {
                nodes_ready: 1,
                nodes_total: 1,
                pods_by_phase: phases(&[("Running", 2)]),
            }
        );
    }

    #[test]
    fn summarises_a_broken_cluster() {
        let nodes = [
            node(Some("True")),
            node(Some("False")),
            node(Some("Unknown")),
            node(None),
            Node::default(),
        ];
        let pods = [
            pod(Some("Running")),
            pod(Some("Pending")),
            pod(Some("Failed")),
            pod(Some("Succeeded")),
            pod(None),
            Pod::default(),
            pod(Some("Pend\x1b[2Jing")),
        ];
        let counts = summarise(&nodes, &pods);
        assert_eq!(counts.nodes_ready, 1);
        assert_eq!(counts.nodes_total, 5);
        assert_eq!(
            counts.pods_by_phase,
            phases(&[
                ("Failed", 1),
                ("Pending", 1),
                ("Pend[2Jing", 1),
                ("Running", 1),
                ("Succeeded", 1),
                ("Unknown", 2),
            ])
        );
    }

    #[test]
    fn empty_cluster_has_zero_counts() {
        assert_eq!(summarise(&[], &[]), Counts::default());
    }

    #[test]
    fn context_flag_wins_then_current_context_then_error() {
        let current = || Some("kind-k8rs".to_owned());
        assert_eq!(resolve_context(Some("prod"), current()).unwrap(), "prod");
        assert_eq!(resolve_context(None, current()).unwrap(), "kind-k8rs");
        assert!(resolve_context(None, None).is_err());
    }

    #[test]
    fn error_text_is_stripped_bounded_and_hides_auth_details() {
        let raw = anyhow!("<html>\x1b[2J{}</html>", "x".repeat(1000)).context("list pods");
        let text = error_text(&raw);
        assert!(text.starts_with("list pods: <html>[2Jxxx"));
        assert_eq!(text.chars().count(), MAX_ERROR_CHARS);
        let auth = || kube::client::AuthError::AuthExecStart(std::io::Error::other("token=secret"));
        for err in [
            kube::Error::Auth(auth()),
            kube::Error::Service(Box::new(auth())),
        ] {
            let text = error_text(&anyhow::Error::new(err).context("get /version"));
            assert!(!text.contains("secret"), "{text}");
        }
    }

    #[test]
    fn strip_control_drops_escape_and_newline() {
        assert_eq!(strip_control("a\x1b[31mb\nc\td"), "a[31mbcd");
    }
}
