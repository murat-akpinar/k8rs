use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::ffi::OsString;
use std::fmt::{self, Debug, Display, Formatter};
use std::os::unix::fs::FileTypeExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use k8s_openapi::api::core::v1::{Namespace, Node, Pod};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;
use k8s_openapi::jiff::Timestamp;
use k8s_openapi::serde::de::{DeserializeOwned, IgnoredAny};
use k8s_openapi::serde_json::Deserializer;
use kube::api::ListParams;
use kube::config::{
    AuthInfo, AuthProviderConfig, Cluster as ClusterEntry, Context as ContextEntry,
    KubeConfigOptions, Kubeconfig,
};
use kube::core::{NamespaceResourceScope, Selector, SelectorExt};
use kube::{Api, Client, Config, Resource};
use ratatui::buffer::CellWidth;
use ratatui::text::Span;
use tokio::task::JoinError;

use crate::certs::{KubeCert, kubeconfig_certs};
use crate::kubeconfigs::{
    Added, AddedFile, AddedFiles, NONE_LISTED, check_room, is_suspect, is_usable, told_file,
};
use crate::login::{self, Gate};
use crate::marks::{is_behind_broken_link, reason};
use crate::rules::{Severity, pod_findings};

mod access;
mod clashes;
mod command;
mod config_maps;
mod events;
mod failure;
mod found;
mod gateway;
mod hpas;
mod ingresses;
mod jobs;
mod kinds;
mod label_filter;
mod logs;
mod network_policies;
mod nodes;
mod pods;
mod reports;
mod services;
mod setup;
mod storage;
mod summary;
mod used_by;
mod watch;
mod workloads;
pub use access::{
    ClusterRoleBindingRow, ClusterRoleRow, RoleBindingRow, RoleRow, ServiceAccountRow,
};
pub use clashes::Clashes;
pub(crate) use clashes::path_end;
pub use command::{ShellCommand, filtered_command, named_command};
pub use config_maps::{ConfigMapKeys, ConfigMapRow, bytes_text};
pub use events::{
    CUT_MARK, EventListRow, event_time, slim_create_event, slim_event, slim_event_saying_cut,
    trim_event_rows, trim_events, trim_events_keeping,
};
pub use failure::Loaded as KindLoaded;
use failure::TriedIn;
pub use failure::{ApiFailure, Failure, classify, loaded_failure};
pub(crate) use gateway::{
    Condition, Health as ConditionHealth, MAX_LISTENERS, addresses, conditions, hostnames, items,
    listener_text, parameters, parents, target_text, target_weight, text_at,
};
pub use gateway::{GatewayKind, gateway_api, gateway_row};
pub use hpas::{HpaRow, metric_texts, slim_hpa};
pub use ingresses::{IngressClassRow, IngressRow};
pub use jobs::{CronJobRow, JobRow, slim_job};
pub use kinds::{
    KINDS, KindEntry, KindGroup, KindId, KindRow, Mark, TableRow, columns, has_describe, has_yaml,
    row_key, row_of, row_order,
};
pub use label_filter::{RowFilter, filtered_list};
#[cfg(test)]
pub use logs::pod_of;
pub use logs::{
    LOG_LINE_MAX, LOG_STREAMS_MAX, LogBuffer, LogSpec, LogTarget, Origin, RunState, Signal,
    cut_line, default_container, log_targets, stream_logs, tail_for,
};
pub use network_policies::{NetworkPolicyRow, selects_pod, slim_policy};
pub use nodes::{NodeRow, PRESSURES, Resources as NodeResources, cordoned, list_nodes, slim_node};
pub use pods::{
    ContainerRow, Health, MIRROR_ANNOTATION, NONE, PodRow, condition_true, first_port, init_reason,
    list_pods, slim,
};
pub use reports::{
    CERTIFICATES, CSRS, INGRESSES, PDBS, PVCS, ReportData, ReportList, ReportUpdate, SERVICES,
    certificate_api, slim_certificate, slim_csr, slim_ingress, slim_pdb, slim_pvc, slim_service,
};
pub use services::{ServicePods, ServiceRow, external_ip_text, matches_no_pod, service_pods};
use setup::Accepted;
pub(crate) use setup::tilde;
pub use setup::{ContextId, Logins, SetupError, contexts_command, typed_path};
pub(crate) use storage::raw_class;
pub use storage::{BETA_CLASS, PvRow, PvcRow, StorageClassRow};
pub use summary::{Fact, Summary, pods_mark, with_pods};
pub(crate) use summary::{fit_item, gauge_fact, plain};
pub use used_by::{Used, pods_using};
pub use watch::{KindUpdate, apply_update, apply_watched, by_key, watch_kind, watch_with_relist};
pub use workloads::{DaemonSetRow, DeploymentRow, StatefulSetRow};

pub const API_TIMEOUT: Duration = Duration::from_secs(10);
// Just above the 290 s the watcher asks the server to end a watch after.
const WATCH_READ_TIMEOUT: Duration = Duration::from_secs(295);
const SHELL_SILENCE: Duration = Duration::from_secs(75);
pub const PAGE_SIZE: u32 = 500;
pub(crate) const MAX_ERROR_CHARS: usize = 400;

pub struct Cluster {
    pub client: Client,
    pub watch_client: Client,
    pub shell_client: Client,
    pub context: ContextId,
    pub server: String,
    pub namespace: String,
    pub certs: Vec<KubeCert>,
    // Another kubeconfig file means something else by a name this context uses (decision 015).
    pub name_clash: bool,
    // Not the current-context of the kubeconfig when it was read, so a command has to name it.
    pub off_current: bool,
    // Of a user with a login program.
    pub login: Option<Arc<Gate>>,
    // The server refused its login, which kube may keep: only a new connection asks for another.
    pub refused: AtomicBool,
}

#[derive(Debug, PartialEq)]
enum PodGroup {
    Running,
    Pending,
    Failing,
    Completed,
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PodGroups {
    pub running: usize,
    pub pending: usize,
    pub failing: usize,
    pub completed: usize,
    pub unknown: usize,
}

impl PodGroups {
    fn add(&mut self, pods: &[Pod], now: Timestamp) {
        for pod in pods {
            *match group(pod, now) {
                PodGroup::Running => &mut self.running,
                PodGroup::Pending => &mut self.pending,
                PodGroup::Failing => &mut self.failing,
                PodGroup::Completed => &mut self.completed,
                PodGroup::Unknown => &mut self.unknown,
            } += 1;
        }
    }

    pub fn total(&self) -> usize {
        self.running + self.pending + self.failing + self.completed + self.unknown
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Counts {
    pub nodes_ready: usize,
    pub nodes_total: usize,
    pub pods: PodGroups,
}

pub struct Overview {
    pub context: String,
    pub server: String,
    pub k8s_version: String,
    pub counts: Counts,
    pub namespaces: Result<Vec<String>, ApiFailure>,
    pub created: Option<Timestamp>,
    pub certs: Vec<KubeCert>,
}

pub fn scoped_api<K>(client: &Client, namespace: Option<&str>) -> Api<K>
where
    K: Resource<Scope = NamespaceResourceScope>,
    K::DynamicType: Default,
{
    match namespace {
        Some(ns) => Api::namespaced(client.clone(), ns),
        None => Api::all(client.clone()),
    }
}

pub fn pod_scope(namespace: Option<&str>) -> String {
    namespace.map_or_else(|| "all namespaces".into(), |ns| format!("namespace {ns}"))
}

// Not control characters, but they reorder the text around them, break the line in some viewers or
// are not seen at all, so a name could pass for another one.
fn misleads(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

// Drawn as nothing, or not at all, though they have a cell.
fn is_blank(c: char) -> bool {
    matches!(
        c,
        '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{2d7f}' | '\u{3164}' | '\u{ffa0}' | '\u{13430}'
            ..='\u{1343f}' | '\u{13441}' | '\u{13442}' | '\u{1d159}'
    )
}

// Can be in a text without being noticed. More than `strip_control` drops: a letter without a cell
// of its own, such as an accent or a joiner, is spelling on the screen.
pub fn unseen(c: char) -> bool {
    // Nearly every character of a name, and measuring its cell is slow.
    if c == ' ' || c.is_ascii_graphic() {
        return false;
    }
    let no_cell = || c.encode_utf8(&mut [0; 4]).cell_width() == 0;
    (c.is_whitespace() && c != ' ') || is_blank(c) || no_cell()
}

// Something in it is taken out on the screen or not noticed there, such as a space at an end.
pub fn hides_something(text: &str) -> bool {
    strip_control(text) != text || text.trim_matches(' ') != text || text.contains(unseen)
}

// The name on the screen could be read as the name of another object.
pub fn is_ambiguous(name: &str) -> bool {
    hides_something(name) || bounded(name) != name
}

// The rest is for characters ratatui and terminals disagree on, which would leave old cells on
// screen: the emoji style U+FE0F and skin tones go, and a half-width voicing mark becomes the
// combining one, or the full-width one where there is no letter to combine with.
pub fn strip_control(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let dropped = |c: char| c.is_control() || misleads(c) || matches!(c, '\u{1f3fb}'..='\u{1f3ff}');
    for c in s.chars().filter(|&c| !dropped(c)) {
        let follows = out.ends_with(|p: char| !p.is_whitespace());
        // Spelling in Persian or Hindi, or part of an emoji; unseen anywhere else.
        let joins = |p: char| !p.is_ascii() && (c == JOINER || p < '\u{2000}');
        if matches!(c, JOINER | NON_JOINER) && !out.ends_with(joins) {
            continue;
        }
        out.push(match c {
            '\u{ff9e}' if follows => '\u{3099}',
            '\u{ff9f}' if follows => '\u{309a}',
            '\u{ff9e}' => '\u{309b}',
            '\u{ff9f}' => '\u{309c}',
            _ => c,
        });
    }
    if out.contains(JOINER) || out.contains(MISMEASURED) {
        redraw_emoji(&out)
    } else {
        out
    }
}

const JOINER: char = '\u{200d}';
const NON_JOINER: char = '\u{200c}';

// Alone, the first nine are 1 cell in ratatui and 2 in terminals, the others 2 and 1.
const MISMEASURED: [char; 19] = [
    '☝', '⛹', '✌', '✍', '🏋', '🏌', '🕴', '🕵', '🖐', '🛙', '🟚', '🪋', '🪌', '🪍', '🫌', '🫝', '🫫', '🫹', '🫺',
];

// A joiner stays in an emoji that ratatui and terminals both give 2 cells, and between letters,
// where it is spelling. Any other one goes, and its parts are drawn side by side, a mismeasured
// one as `□`.
fn redraw_emoji(text: &str) -> String {
    let is_letter = |c: char| c < '\u{2000}' || c == JOINER;
    let span = Span::raw(text);
    let mut out = String::with_capacity(text.len());
    let mut parts = span
        .styled_graphemes(span.style)
        .map(|g| g.symbol)
        .peekable();
    // What a part left when the joiner at its end went: the next part can now be one with it, and
    // a second cleaning would judge the two as one. So its joiners go too, here.
    let mut open_end: Option<String> = None;
    while let Some(part) = parts.next() {
        let grown = open_end.take().is_some_and(|end| grows(&end, part));
        let first = part.chars().next().map_or("", |c| &part[..c.len_utf8()]);
        let mismeasured = first.starts_with(MISMEASURED);
        let one_emoji = part.cell_width() == 2
            && !part.ends_with(JOINER)
            && if mismeasured {
                first.cell_width() == 1 && part.contains(JOINER)
            } else {
                first.cell_width() == 2
            };
        let spelling = part.chars().all(is_letter)
            && parts.peek().is_none_or(|next| next.starts_with(is_letter));
        if (one_emoji || spelling) && !grown {
            out.push_str(part);
        } else {
            let shown = part.chars().filter(|&c| c != JOINER);
            let shown: String = shown
                .map(|c| if MISMEASURED.contains(&c) { '□' } else { c })
                .collect();
            out.push_str(&shown);
            open_end = part.ends_with(JOINER).then_some(shown);
        }
    }
    out
}

// The text takes the part into its last letter: Hangul parts, or a sign that stands before one.
fn grows(text: &str, part: &str) -> bool {
    let letters = |text: &str| {
        let span = Span::raw(text);
        span.styled_graphemes(span.style).count()
    };
    letters(&format!("{text}{part}")) == letters(text)
}

// Build-time failures arrive as kube::Error::Auth, request-time ones as kube::Error::Service.
fn is_auth(err: &anyhow::Error) -> bool {
    err.chain().any(|e| e.is::<kube::client::AuthError>())
}

// The parser's own text can quote a value of the object, for example an env value.
const NOT_UNDERSTOOD: &str = "the answer was not understood";

const BROKEN_KUBECONFIG: &str =
    "the kubeconfig is not valid YAML; check it with `kubectl config view`";

const STEP_FAILED: &str = "k8rs failed during this step";

// --- START FEATURE: safe-error-text ---
// kube errors can carry an exec plugin's whole stdout (tokens) or a raw proxy/HTML body;
// auth failures get a fixed sentence, everything else is stripped and bounded.
pub fn error_text(err: &anyhow::Error) -> String {
    if is_auth(err) {
        return "authentication with the kubeconfig's credentials failed".into();
    }
    // Its text repeats the one of the panic, which can quote a login or an object.
    if err.chain().any(|e| e.is::<JoinError>()) {
        return STEP_FAILED.into();
    }
    if is_kubeconfig_parse(err) {
        return BROKEN_KUBECONFIG.into();
    }
    if is_answer_parse(err) {
        return NOT_UNDERSTOOD.into();
    }
    if let Some(text) = err.chain().find_map(broken_credential) {
        return text;
    }
    let mut causes = err.chain().filter_map(|e| e.downcast_ref());
    if let Some(text) = causes.find_map(unsupported_proxy) {
        return text;
    }
    bounded_message(Some(&format!("{err:#}")))
}

const UNSUPPORTED_PROXY: &str = "k8rs does not support the configured proxy";
const PROXY_SCHEMES: [&str; 4] = ["http", "https", "socks5", "socks5h"];

// kube's own text prints the whole proxy address, password included. An unescaped `/` or `?` in
// the password ends the address early; what is left of it is then not shown at all. The parser
// drops what follows a `#`, so `connect` looks for that one in the text itself (`has_fragment`).
fn unsupported_proxy(err: &kube::Error) -> Option<String> {
    use kube::Error::{ProxyProtocolDisabled, ProxyProtocolUnsupported};
    let (ProxyProtocolDisabled { proxy_url, .. } | ProxyProtocolUnsupported { proxy_url }) = err
    else {
        return None;
    };
    let host = proxy_url.host().unwrap_or_default();
    let port = proxy_url.port_u16().map(|p| format!(":{p}"));
    let host_port = format!("{host}{}", port.unwrap_or_default());
    let authority = proxy_url.authority().map_or("", |a| a.as_str());
    let rest = proxy_url.path_and_query().map_or("", |p| p.as_str());
    let cut_early = rest.contains('@') || rest.contains("%40") || !authority.ends_with(&host_port);
    // Any other scheme may be the user name of an address written without one.
    let scheme = proxy_url.scheme_str().filter(|s| PROXY_SCHEMES.contains(s));
    let address = match scheme {
        _ if cut_early => String::new(),
        Some(scheme) => format!(" {scheme}://{host_port}"),
        None => format!(" {host_port}"),
    };
    Some(bounded(&format!("{UNSUPPORTED_PROXY}{address}")))
}

// Every place kube may take the proxy address from.
fn proxy_addresses(kubeconfig: &Kubeconfig) -> impl Iterator<Item = String> {
    let clusters = kubeconfig.clusters.iter();
    clusters
        .filter_map(|c| c.cluster.as_ref()?.proxy_url.clone())
        .chain(
            ["HTTPS_PROXY", "https_proxy"]
                .iter()
                .filter_map(|v| std::env::var(v).ok()),
        )
}

fn has_fragment(mut addresses: impl Iterator<Item = String>) -> bool {
    addresses.any(|a| a.contains('#'))
}

fn is_answer_parse(err: &anyhow::Error) -> bool {
    err.chain().any(|e| {
        matches!(
            e.downcast_ref::<kube::Error>(),
            Some(kube::Error::SerdeError(_))
        )
    })
}

// The parser's message quotes the source lines around the error, which can hold a token.
fn is_kubeconfig_parse(err: &anyhow::Error) -> bool {
    err.chain().any(|e| {
        matches!(
            e.downcast_ref::<kube::config::KubeconfigError>(),
            Some(kube::config::KubeconfigError::Parse(_))
        )
    })
}

// kube's own text repeats what stands in the file or the field: a line of a private key, or a key
// that was written where a path belongs. So neither the text nor the path is shown.
fn broken_credential(err: &(dyn Error + 'static)) -> Option<String> {
    use kube::client::RustlsTlsError::InvalidIdentityPem;
    use kube::config::KubeconfigError::{
        LoadCertificateAuthority, LoadClientCertificate, LoadClientKey, ParseCertificates,
    };
    if let Some(InvalidIdentityPem(_)) = err.downcast_ref() {
        return Some("the client certificate or the client key is not valid PEM text".into());
    }
    let (field, cause): (_, &dyn Error) = match err.downcast_ref()? {
        ParseCertificates(_) => {
            return Some(
                "the certificate-authority in the kubeconfig is not valid PEM text".into(),
            );
        }
        LoadCertificateAuthority(cause) => ("certificate-authority", cause),
        LoadClientCertificate(cause) => ("client-certificate", cause),
        LoadClientKey(cause) => ("client-key", cause),
        _ => return None,
    };
    Some(match cause.source() {
        None => format!("the kubeconfig has no {field}"),
        Some(cause) => match cause.downcast_ref() {
            Some(io) => format!(
                "the file of {field} in the kubeconfig could not be read ({})",
                reason(io)
            ),
            None => format!("{field}-data in the kubeconfig is not valid base64"),
        },
    })
}

// Cleaned again after the cut, which can leave half of a joined emoji; so does every other cut.
pub(crate) fn bounded(text: &str) -> String {
    let kept: String = strip_control(text).chars().take(MAX_ERROR_CHARS).collect();
    strip_control(&kept)
}

// `bounded` for text that is only read: a cut ends in `…`, so it never reads as the whole. Not for
// a name that a key or a command is made of.
pub(crate) fn cut_text(text: &str) -> String {
    crate::ui::fit_text(&strip_control(text), MAX_ERROR_CHARS)
}
// --- END FEATURE: safe-error-text ---

// --- START FEATURE: hide-in-message ---
// A message repeats an address, the command that could not run or the options of a mount; each can
// hold a token or password (security.md). Run it on the raw text, before any cut; what has no
// visible end is hidden to the end. One forward pass: it can be huge.
struct Opening {
    start: &'static str,
    // None: Go quotes the text, so its closing quote ends it.
    end: Option<&'static str>,
    is_command: bool,
}

const fn opening(start: &'static str, end: Option<&'static str>, is_command: bool) -> Opening {
    Opening {
        start,
        end,
        is_command,
    }
}

// In no message, so the text is hidden to the end.
const NO_END: &str = "\0";

const OPENINGS: [Opening; 18] = [
    // The kubelet quotes the container's name, so the ends hold its first quote.
    opening("HTTP lifecycle hook (", Some(") for Container \""), false),
    // A redirect address Go could not parse: written twice, both times without a scheme.
    opening("Location header ", None, false),
    opening("parse ", None, false),
    opening("Exec lifecycle hook ([", Some("]) for Container \""), true),
    opening("command '", Some("' exited with "), true),
    opening("command ", None, true),
    opening("command timed out: ", None, true),
    opening("exec: ", None, true),
    // gVisor's text.
    opening("error finding executable ", None, true),
    // crun's text; runc writes the one above.
    opening("executable file `", Some("` not found"), true),
    // The mount options of a volume, from mount-utils and ceph-csi. Both mask only the secrets they
    // know of, not a password in the volume's own options.
    opening("Mounting arguments: ", Some("\nOutput: "), true),
    // An IPv6 address has a `]` too, so only what ceph-csi writes after the arguments ends them.
    opening("rbd args: [", Some("], rbd error output: "), true),
    opening("rbd-nbd args: [", Some("], rbd error output: "), true),
    opening("cryptsetup args: [", Some("]: "), true),
    opening("args: [", Some("] stderr: "), true),
    // hcsshim v0.8, on Windows: the command and the whole environment as JSON. An event is cut, so
    // the last `}` may be one inside a value.
    opening("extra info: {", Some(NO_END), true),
    // Go repeats what a badly written password looked like.
    opening("invalid port ", None, true),
    opening("invalid URL escape ", None, true),
];

// Before the value that the API server refuses, after the path of its field.
const REFUSED: [&str; 3] = [
    "Invalid value: ",
    "Unsupported value: ",
    "Duplicate value: ",
];
const REFUSED_WORDS: usize = 2;
// In the path of a field that is hidden everywhere else.
const HIDDEN_FIELDS: [&str; 6] = [
    ".value:",
    "command",
    "args",
    "httpHeaders",
    "annotations",
    ".path:",
];

// A refused field is repeated as a whole, with whatever it holds: a pod template has the values of
// its variables.
fn hide_refused(text: &str, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = refused_start(rest) {
        let (before, value) = rest.split_at(start);
        out.push_str(before);
        let mut words = before.trim_end().rsplit(char::is_whitespace);
        let field = words.nth(REFUSED_WORDS).unwrap_or_default();
        let shown = match refused_end(value, HIDDEN_FIELDS.iter().any(|f| field.contains(f))) {
            Some(end) => {
                out.push_str(with);
                end
            }
            None => 0,
        };
        rest = &value[shown..];
    }
    out + rest
}

fn refused_start(text: &str) -> Option<usize> {
    let ends = text.match_indices(" value: ");
    let mut ends = ends.map(|(i, end)| i + end.len());
    ends.find(|&end| REFUSED.iter().any(|lead| text[..end].ends_with(lead)))
}

// Where a value that has to be hidden ends; nothing when it may be read.
fn refused_end(value: &str, is_hidden: bool) -> Option<usize> {
    let word = value.split([':', ' ']).next().unwrap_or_default();
    if value.starts_with(['{', '[']) {
        let mut json = Deserializer::from_str(value).into_iter::<IgnoredAny>();
        let whole = matches!(json.next(), Some(Ok(_)));
        return Some(if whole {
            json.byte_offset()
        } else {
            value.len()
        });
    }
    match value.strip_prefix('"') {
        Some(body) if is_hidden => {
            Some(closing_quote(body, 0).map_or(value.len(), |end| end + "\"\"".len()))
        }
        Some(_) => None,
        // Go's own form, or a message that was quoted again.
        None => word.contains(['{', '[', '\\']).then_some(value.len()),
    }
}

pub(crate) fn hide_in_message(text: &str, with: &str) -> String {
    let text = hide_refused(text, with);
    let text = text.as_str();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((start, end, is_command)) = next_span(rest) {
        let span = &rest[start..end];
        out.push_str(&rest[..start]);
        if is_command {
            out.push_str(with);
        } else {
            push_address(&mut out, span, with);
        }
        rest = &rest[end..];
        if let Some(path) = repeated_path(rest).filter(|_| is_command) {
            out.push_str(&rest[..path]);
            out.push_str(with);
            rest = rest[path..].strip_prefix(span).unwrap_or_default();
        }
    }
    out + rest
}

// Go names a missing path twice: `exec: "/x y": stat /x y: no such file or directory`. The second
// is not quoted, so only the first tells where it ends; when they differ, the rest is hidden.
fn repeated_path(after: &str) -> Option<usize> {
    let quote = after.trim_start_matches('\\');
    let path = quote.strip_prefix("\": stat ")?;
    Some(after.len() - path.len())
}

// An API message as every screen but the YAML view shows it.
pub(crate) fn message_text(message: Option<&str>) -> String {
    hide_in_message(message.unwrap_or_default(), "…")
}

pub(crate) fn bounded_message(message: Option<&str>) -> String {
    cut_text(&message_text(message))
}

fn push_address(out: &mut String, address: &str, with: &str) {
    let (before, after) = address.split_at(authority_start(address));
    out.push_str(before);
    let at = password_end(after).or_else(|| is_cut(address).then_some(after.len()));
    if at.is_some() {
        out.push_str(with);
    }
    let (password, host) = after.split_at(at.unwrap_or(0));
    // An `@` after a `?`: either may be part of the password, so the host is not shown either.
    if query_start(password).is_some() {
        return;
    }
    let query = query_start(host);
    out.push_str(&host[..query.unwrap_or(host.len())]);
    out.push_str(query.map_or("", |_| with));
}

// Where the user or host starts.
fn authority_start(address: &str) -> usize {
    match address.split_once("://") {
        Some((scheme, _)) if !scheme.contains(['/', '?', '%']) => scheme.len() + "://".len(),
        _ if address.starts_with('/') => address.len() - address.trim_start_matches('/').len(),
        _ => 0,
    }
}

// What stands before the path, and what follows its last `:` unless that is inside an IPv6 address.
fn host_and_port(authority: &str) -> (&str, Option<&str>) {
    let host = authority.split(['/', '?', '#']).next().unwrap_or_default();
    let port = host.rsplit_once(':').map(|(_, port)| port);
    (host, port.filter(|_| !host.ends_with(']')))
}

fn is_number(port: &str) -> bool {
    !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
}

// Where the `@` after a user and password is. An unescaped `/`, `?` or `#` in the password ends the
// host early, and an address inside the path has its own password. What follows a port may be the
// rest of a password too, but a query often holds an `@`: there only the query is hidden.
fn password_end(authority: &str) -> Option<usize> {
    let at = authority.rfind('@')?;
    let (host, port) = host_and_port(authority);
    let in_path = || query_start(&authority[..at]).is_none();
    let hides = host.contains('@')
        || port.is_some_and(|p| !is_number(p) || in_path())
        || authority.contains("://");
    hides.then_some(at)
}

// Whether an address ends inside its password: nothing follows a port that is none.
fn is_cut(address: &str) -> bool {
    let start = authority_start(address);
    if !address[..start].ends_with("://") {
        return false;
    }
    let text =
        address[start..].trim_end_matches([':', ',', '.', ';', ')', '\'', '"', '`', '}', '>']);
    let (host, port) = host_and_port(text);
    host == text && port.is_some_and(|p| !is_number(p))
}

// Without quotes an address ends at a space; one in its password is told by the `@` in the next word.
fn unquoted_end(body: &str) -> Option<usize> {
    let end = body.find(char::is_whitespace)?;
    let next = end + body[end..].len() - body[end..].trim_start().len();
    let word = body[next..].split(char::is_whitespace).next()?;
    let goes_on = is_cut(&body[..end]) && word.contains('@');
    Some(if goes_on { next + word.len() } else { end })
}

// The quotes around an address without an opening may hold more than it, a command for example. A query is hidden to the quote.
fn quoted_end(quoted: &str) -> usize {
    let start = authority_start(quoted);
    let at = start + password_end(&quoted[start..]).unwrap_or(0);
    let space = quoted[at..].find(char::is_whitespace).map(|i| at + i);
    let ends_early = space.filter(|&i| query_start(&quoted[..i]).is_none());
    ends_early.unwrap_or(quoted.len())
}

// Go writes the `?` of a path it could not parse as `%3F`.
fn query_start(address: &str) -> Option<usize> {
    let marks = [("?", 1), ("%3F", 3), ("%3f", 3)];
    let ends = marks.map(|(mark, len)| address.find(mark).map(|i| i + len));
    ends.into_iter().flatten().min()
}

// Where the next address or command starts and ends, and whether it is a command.
fn next_span(text: &str) -> Option<(usize, usize, bool)> {
    let mut starts = text.match_indices([
        ':', 'i', 'I', 'h', 'H', 'l', 'L', 'p', 'P', 'e', 'E', 'c', 'C', 'm', 'M', 'a', 'A', 'r',
        'R',
    ]);
    let (start, mark) = starts.find_map(|(i, _)| {
        if text[i..].starts_with("://") {
            return Some((scheme_start(&text[..i]), None));
        }
        let (len, mark) = span_start(&text[i..])?;
        Some((i + len, Some(mark)))
    })?;
    let body = &text[start..];
    let is_command = mark.is_some_and(|m| m.is_command);
    let len = if let Some(end) = mark.and_then(|m| m.end) {
        span_end(body, end, is_command)
    } else if let Some(before) = text[..start].strip_suffix('"') {
        let quoted = &body[..closing_quote(body, backslashes(before)).unwrap_or(body.len())];
        Some(if mark.is_some() {
            quoted.len()
        } else {
            quoted_end(quoted)
        })
    } else {
        unquoted_end(body)
    };
    let end = start + len.unwrap_or(body.len());
    Some((start, end, is_command))
}

// The text is written unescaped and can hold `end` itself, so the last one counts. An address without
// a query hides nothing and a command may follow it, so there the first one does. A message can be
// quoted again as a whole: a `"` in `end` may have backslashes, as many every time.
fn span_end(body: &str, end: &str, is_command: bool) -> Option<usize> {
    let unquoted = end.trim_end_matches('"');
    let mut ends = body.match_indices(unquoted).filter_map(|(i, _)| {
        let after = &body[i + unquoted.len()..];
        let depth = after.len() - after.trim_start_matches('\\').len();
        let ends_here = unquoted == end || after[depth..].starts_with('"');
        ends_here.then_some((i, depth))
    });
    let (first, depth) = ends.next()?;
    if !is_command && query_start(&body[..first]).is_none() {
        return Some(first);
    }
    let same = ends.filter(|(_, d)| unquoted == end || *d == depth);
    Some(same.last().map_or(first, |(i, _)| i))
}

fn scheme_start(before: &str) -> usize {
    let scheme = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
    before.trim_end_matches(scheme).len()
}

// How far into `text` the address or command after an opening starts.
fn span_start(text: &str) -> Option<(usize, &'static Opening)> {
    let after = |start: &str| {
        let head = text.get(..start.len())?;
        head.eq_ignore_ascii_case(start)
            .then(|| &text[start.len()..])
    };
    OPENINGS.iter().find_map(|mark| {
        let body = after(mark.start)?;
        let body = match mark.end {
            Some(_) => body,
            None => body.trim_start_matches('\\').strip_prefix('"')?,
        };
        Some((text.len() - body.len(), mark))
    })
}

fn backslashes(text: &str) -> usize {
    text.len() - text.trim_end_matches('\\').len()
}

// `depth` is how many backslashes the opening quote has. Go doubles a backslash and escapes a `"`,
// at every level of quoting, so the count before a `"` tells whether it closes the text.
fn closing_quote(body: &str, depth: usize) -> Option<usize> {
    let mut quotes = body
        .match_indices('"')
        .map(|(i, _)| (i, backslashes(&body[..i])));
    let closes = |n: usize| n < depth || n % (2 * (depth + 1)) == depth;
    quotes
        .find(|(_, n)| closes(*n))
        .map(|(i, n)| i - n.min(depth))
}
// --- END FEATURE: hide-in-message ---

fn resolve_context(flag: Option<&str>, current: Option<String>) -> Result<String> {
    flag.map(str::to_owned)
        .or(current)
        .ok_or_else(|| anyhow!("the kubeconfig has no current-context; pass --context <name>"))
}

// kubectl takes `--context ''` for none: the command in the audit log would go to another cluster.
fn has_name(context: &str) -> Result<()> {
    ensure!(
        !context.is_empty(),
        "this context has no name, so kubectl cannot be pointed at it; give it one in the kubeconfig"
    );
    Ok(())
}

// kubectl without `--context` would go to another cluster, or to none.
fn is_off_current(kubeconfig: &Kubeconfig, context: &str) -> bool {
    kubeconfig.current_context.as_deref() != Some(context)
}

// --- START FEATURE: context-names ---
// Names only: nothing of a user, cluster or credential entry is ever read for display.
// The names are raw: the one picked is the one `connect` matches, so it cannot be a cleaned copy.
// Whoever draws one passes it through `bounded` first. Sorted, as `kubectl config get-contexts`
// prints them.
pub fn context_names(config: &Kubeconfig) -> Vec<String> {
    let mut names: Vec<String> = config.contexts.iter().map(|c| c.name.clone()).collect();
    names.sort();
    names
}

pub fn list_contexts() -> Result<(Vec<String>, Clashes), SetupError> {
    read_config().map(|read| (context_names(&read.kubeconfig), read.clashes))
}

// What an added file says when it is asked for the picker: its names, or why there are none.
#[derive(Debug, PartialEq)]
pub struct AddedContexts {
    pub path: PathBuf,
    pub names: Result<Vec<String>, String>,
    // Other users of this computer can read the file, by its mode.
    pub open_to_others: bool,
    // As in `AddedFile`.
    pub listed: Option<PathBuf>,
    pub found_too: bool,
    pub is_dir: bool,
}

// What the file that is to be added logs in with, or why it cannot be added; also for a directory,
// which logs in with nothing. Reads files, so off the
// event loop.
pub fn look_into(path: &Path, added: &AddedFiles) -> Result<Logins, String> {
    let own = OwnFiles::from_env();
    look_beside(path, added, &own.paths(), own.home.as_deref())
}

// The same for a file that k8rs found: what the user has to be asked before it is used.
pub fn look_found(path: &Path) -> Result<Logins, String> {
    let told = |reason: String| format!("{} {reason}.", told_file(path));
    let config = setup::read_added(path).map_err(told)?;
    if config.contexts.is_empty() {
        return Err(told(NO_CONTEXTS.into()));
    }
    setup::logins_of(config).map_err(told)
}

fn look_beside(
    path: &Path,
    added: &AddedFiles,
    own: &[PathBuf],
    home: Option<&Path>,
) -> Result<Logins, String> {
    let told = |reason: String| format!("{} {reason}.", told_file(path));
    if let found::Target::Dir(files) = found::look_at(path).map_err(told)? {
        check_new_dir(path, added, home)?;
        found::check_dir(path, files.map_err(told)?, list_added)?;
        return Ok(Logins {
            is_dir: true,
            ..Logins::default()
        });
    }
    let config = setup::read_added(path).map_err(told)?;
    let listed = added.paths()?;
    let others = own
        .iter()
        .cloned()
        .chain(listed.iter().filter(|file| is_usable(file)).cloned());
    if setup::is_one_of(path, others.collect(), setup::same_file_key) {
        return Err("k8rs reads this file already.".into());
    }
    check_room(listed.len())?;
    if config.contexts.is_empty() {
        return Err(told(NO_CONTEXTS.into()));
    }
    setup::logins_of(config).map_err(told)
}

// Nothing in it is accepted with it: each file is asked about before its first connection.
fn check_new_dir(path: &Path, added: &AddedFiles, home: Option<&Path>) -> Result<(), String> {
    let listed = added.paths()?;
    let others = listed.iter().filter(|line| is_usable(line)).cloned();
    let others = others.chain(found::kube_dir(home)).collect();
    if setup::is_one_of(path, others, setup::real_path) {
        return Err("k8rs looks there already.".into());
    }
    check_room(listed.len())
}

const NO_CONTEXTS: &str = "has no contexts";

// The contexts of the added files and of those found beside them, and what is wrong with the list.
// Reads files, so off the event loop.
pub fn list_all(added: Added) -> (Vec<AddedContexts>, Option<String>) {
    list_beside(&OwnFiles::from_env(), added)
}

fn list_beside(own: &OwnFiles, added: Added) -> (Vec<AddedContexts>, Option<String>) {
    let (added, dirs) = found::with_found(added, &own.paths(), own.home.as_deref());
    let listed = found::with_empty_dirs(list_added(&added.files), dirs);
    (listed, added.problem)
}

fn list_added(files: &[AddedFile]) -> Vec<AddedContexts> {
    list_files(files, setup::read_with_mode)
}

const READ_AT_ONCE: usize = 50;

fn list_files(
    files: &[AddedFile],
    read: impl Fn(&Path) -> (Result<Kubeconfig, String>, bool) + Sync,
) -> Vec<AddedContexts> {
    let names = |config: Kubeconfig| {
        let names = context_names(&config);
        let is_empty = names.is_empty();
        (!is_empty).then_some(names).ok_or(NO_CONTEXTS.into())
    };
    let look = |file: &AddedFile| {
        if file.is_found() && !found::may_have_contexts(&file.path) {
            return Ok(None);
        }
        let (config, open_to_others) = read(&file.path);
        let is_shown = !file.is_found() || found::is_kubeconfig(&file.path, &config);
        Ok(is_shown.then(|| (config.and_then(names), open_to_others)))
    };
    // In parts: each file may take 4 MiB, and more once it is parsed.
    let looked = files.chunks(READ_AT_ONCE);
    let looked = looked.flat_map(|part| part.iter().zip(read_each(part, look)));
    let listed = looked.filter_map(|(file, (path, looked))| {
        let (names, open_to_others) = looked.unwrap_or_else(|why| Some((Err(why), false)))?;
        Some(AddedContexts {
            path,
            names,
            open_to_others,
            listed: file.listed.clone(),
            found_too: file.found_too,
            is_dir: file.is_dir,
        })
    });
    listed.collect()
}

// What `read` gives for each file, or why there is nothing.
fn read_each<T: Send>(
    files: &[AddedFile],
    read: impl Fn(&AddedFile) -> Result<T, String> + Sync,
) -> Vec<(PathBuf, Result<T, String>)> {
    let answer = |file: &AddedFile| match &file.problem {
        Some(problem) => Err(problem.clone()),
        None => read(file),
    };
    let answer = &answer;
    // Side by side: the wait is that of the slowest file, not of all together.
    thread::scope(|scope| {
        let start = |file| thread::Builder::new().spawn_scoped(scope, move || answer(file));
        let started: Vec<_> = files.iter().map(start).collect();
        let answers = started.into_iter().zip(files).map(|(thread, file)| {
            let answer = thread.ok().and_then(|thread| thread.join().ok());
            let answer = answer.unwrap_or_else(|| Err("could not be read".into()));
            (file.path.clone(), answer)
        });
        answers.collect()
    })
}

struct ReadConfig {
    kubeconfig: Kubeconfig,
    clashes: Clashes,
    paths: Vec<PathBuf>,
    home: Option<PathBuf>,
}

// The user's own kubeconfig: where it is looked for.
struct OwnFiles {
    env: Option<OsString>,
    home: Option<PathBuf>,
}

impl OwnFiles {
    fn from_env() -> Self {
        Self {
            env: std::env::var_os("KUBECONFIG"),
            home: std::env::home_dir(),
        }
    }

    fn paths(&self) -> Vec<PathBuf> {
        setup::kubeconfig_paths(self.env.as_deref(), self.home.as_deref())
    }

    fn missing(&self, added: Vec<String>) -> SetupError {
        let home = self.home.as_deref();
        let looked_in = setup::looked_in(self.env.as_deref(), &self.paths(), home);
        SetupError::NoKubeconfig { looked_in, added }
    }
}

fn read_config() -> Result<ReadConfig, SetupError> {
    read_own(&OwnFiles::from_env())
}

fn read_own(own: &OwnFiles) -> Result<ReadConfig, SetupError> {
    let paths = own.paths();
    if !paths.iter().any(|p| p.exists()) {
        return Err(own.missing(Vec::new()));
    }
    let home = own.home.clone();
    let (kubeconfig, clashes) = setup::read_kubeconfig(&paths, home.as_deref())?;
    Ok(ReadConfig {
        kubeconfig,
        clashes,
        paths,
        home,
    })
}

// The context to start with; `None` is the current one of the user's own kubeconfig, which `connect`
// finds. An added file starts only without an own context (decision 026).
pub async fn start_context(
    flag: Option<&str>,
    added: &AddedFiles,
) -> Result<Option<ContextId>, SetupError> {
    if let Some(name) = flag {
        return Ok(Some(name.into()));
    }
    first_context(&OwnFiles::from_env(), &added.read()).await
}

// A pipe (`KUBECONFIG=<(…)`) can be read only once. One that cannot be reached is not a missing one:
// another cluster would open without a word. Nor is a kubeconfig in the variable itself.
fn is_for_connect(path: &Path) -> bool {
    match path.metadata() {
        Ok(meta) => meta.file_type().is_fifo(),
        Err(_) => {
            path.try_exists().is_err() || is_behind_broken_link(path) || setup::is_no_path(path)
        }
    }
}

async fn first_context(own: &OwnFiles, added: &Added) -> Result<Option<ContextId>, SetupError> {
    if *added == Added::default() || own.paths().iter().any(|p| is_for_connect(p)) {
        return Ok(None);
    }
    match read_own(own) {
        Ok(read) if !read.kubeconfig.contexts.is_empty() => return Ok(None),
        Ok(_) | Err(SetupError::NoKubeconfig { .. }) => {}
        Err(err) => return Err(err),
    }
    let mut refused = Vec::new();
    let start = |file: &AddedFile| match file.is_dir {
        // Nobody was asked about a file in its place.
        true => Err(setup::NO_FILE.into()),
        false => start_name(&setup::read_added(&file.path)?),
    };
    for (path, name) in read_each(&added.files, start) {
        let reason = match name {
            Ok(name) => {
                let file = Some(path.clone());
                let id = ContextId { file, name };
                match check_client(&id).await {
                    Ok(()) => return Ok(Some(id)),
                    Err(err) => err.message(),
                }
            }
            Err(reason) => reason,
        };
        refused.push((path, reason));
    }
    Err(own.missing(told_added(&refused, added.problem.as_deref())))
}

// Whether a client can be made from it. No login program runs: that of the chosen file does, once, in
// `connect`.
async fn check_client(id: &ContextId) -> Result<(), SetupError> {
    // Its file comes from the list.
    let accepted = Ok(id.file.iter().cloned().collect());
    let mut target = read_target(Some(id), &accepted).await?;
    // The rest of a login is checked: one that kube cannot use starts no program.
    let user = &mut target.config.auth_info;
    user.exec = user.exec.take().filter(|exec| exec.command.is_none());
    let runs = |p: &AuthProviderConfig| p.name == "gcp" && p.config.contains_key("cmd-path");
    if user.auth_provider.as_ref().is_some_and(runs) {
        user.auth_provider = None;
        // Read only without a provider, so nobody looked at it.
        user.token_file = None;
    }
    build_cluster(target)?;
    Ok(())
}

// The reason follows the path of the file, as those of `read_added` do.
fn start_name(config: &Kubeconfig) -> Result<String, String> {
    if config.contexts.is_empty() {
        return Err(NO_CONTEXTS.into());
    }
    let current = config.current_context.as_ref();
    let name = current.filter(|name| !name.is_empty());
    let name = name.ok_or("has no current-context")?;
    let is_there = config.contexts.iter().any(|c| c.name == *name);
    let missing = "has a current-context that is not in it";
    is_there.then(|| name.clone()).ok_or(missing.into())
}

// The lines of the message about the added files, which all are of no use here.
fn told_added(refused: &[(PathBuf, String)], problem: Option<&str>) -> Vec<String> {
    let is_suspect = is_suspect(refused.iter().map(|(path, _)| path));
    let mut files: Vec<String> = refused
        .iter()
        .map(|(path, reason)| match is_suspect {
            true => "a line of the list (not shown, it may hold a secret)".to_owned(),
            false => format!("{} ({reason})", told_file(path)),
        })
        .collect();
    files.dedup();
    let unread = problem.and_then(|text| text.strip_suffix(NONE_LISTED));
    files.extend(unread.map(str::to_owned));
    let files = format!("Added files: {}", files.join(", "));
    let cut = problem.filter(|_| unread.is_none()).map(str::to_owned);
    [files].into_iter().chain(cut).collect()
}

// No merge, so no name in it can clash with one of another file.
fn read_added_config(file: PathBuf) -> Result<ReadConfig> {
    let home = std::env::home_dir();
    let kubeconfig = setup::read_added(&file)
        .map_err(|reason| anyhow!("{} {reason}", setup::tilde(&file, home.as_deref())))?;
    Ok(ReadConfig {
        kubeconfig,
        clashes: Clashes::new(),
        paths: vec![file],
        home,
    })
}
// --- END FEATURE: context-names ---

// --- START FEATURE: kube-connect ---
// Resolved like kubectl: $KUBECONFIG (merged) or ~/.kube/config, then --context or current-context.
// A context of an added file is looked for in that file alone (decision 026).
pub(crate) fn watch_config(config: &Config) -> Config {
    let mut config = config.clone();
    config.read_timeout = Some(WATCH_READ_TIMEOUT);
    // The watcher has its own backoff; this one would hide a 429, 503 or 504 for minutes. Writes
    // use this client too (`Ops`), and a write is never sent twice.
    config.default_retry = false;
    config
}

// A shell is never quiet for longer than kube's ping, every 60 s: the server answers it. Keys that go
// into a dead connection must not count, or it would hold the terminal for as long as somebody types.
pub(crate) fn shell_config(config: &Config, silence: Duration) -> Config {
    let mut config = watch_config(config);
    config.read_timeout = Some(silence);
    config.reset_reader_on_write = false;
    config
}

// A context as the kubeconfig describes it, before any login.
struct Target {
    config: Config,
    context: ContextId,
    server: String,
    name_clash: bool,
    off_current: bool,
}

fn unknown_context(read: &ReadConfig, name: String, file: Option<PathBuf>) -> SetupError {
    // A missing one of `$KUBECONFIG` may be a piece of a kubeconfig, see `is_no_path`.
    let is_shown = |p: &&PathBuf| file.is_some() || p.exists();
    let paths = read.paths.iter().filter(is_shown);
    let shown = paths.map(|p| setup::shown_path(p, read.home.as_deref()));
    let names = context_names(&read.kubeconfig);
    SetupError::UnknownContext {
        name,
        kubeconfig: shown.collect::<Vec<_>>().join(":"),
        available: names,
        file,
    }
}

async fn accepted_for(context: Option<&ContextId>, added: &AddedFiles) -> Accepted {
    if context.is_none_or(|c| c.file.is_none()) {
        return Ok(BTreeSet::new());
    }
    let added = added.clone();
    let accepted = tokio::task::spawn_blocking(|| setup::accepted_files(added));
    let failed = |_| Err("the list of added files could not be read".into());
    accepted.await.unwrap_or_else(failed)
}

// Asks nothing of the disk that the file names before the user said yes to it: a login program runs
// and a token is sent to the server of the same file (decision 034).
async fn read_accepted(file: PathBuf, accepted: &Accepted) -> Result<ReadConfig, SetupError> {
    let path = file.clone();
    // Waits for the disk, so not on a thread that other tasks need.
    let read = tokio::task::spawn_blocking(|| read_added_config(path))
        .await
        .context("could not read the kubeconfig")??;
    if !setup::names_login(&read.kubeconfig) {
        return Ok(read);
    }
    match accepted {
        Ok(files) if files.contains(&file) => Ok(read),
        Ok(_) => Err(SetupError::NotAsked { file }),
        Err(why) => Err(SetupError::NotKnown {
            file,
            why: why.clone(),
        }),
    }
}

async fn read_target(
    context: Option<&ContextId>,
    accepted: &Accepted,
) -> Result<Target, SetupError> {
    let file = context.and_then(|c| c.file.clone());
    let read = match file.clone() {
        Some(file) => read_accepted(file, accepted).await?,
        None => read_config()?,
    };
    let name = context.map(|c| c.name.as_str());
    let context = resolve_context(name, read.kubeconfig.current_context.clone())?;
    if !read.kubeconfig.contexts.iter().any(|c| c.name == context) {
        return Err(unknown_context(&read, context, file));
    }
    let ReadConfig {
        kubeconfig,
        clashes,
        ..
    } = read;
    has_name(&context)?;
    let options = KubeConfigOptions {
        context: Some(context.clone()),
        ..KubeConfigOptions::default()
    };
    let server = display_server(server_of(&kubeconfig, &context).unwrap_or_default())
        .ok_or_else(|| anyhow!(MISWRITTEN_SERVER))?;
    let proxy_has_fragment = has_fragment(proxy_addresses(&kubeconfig));
    let off_current = is_off_current(&kubeconfig, &context);
    let files = credential_files(&kubeconfig, &context);
    // Waits for the disk, as above.
    tokio::task::spawn_blocking(|| setup::check_credential_files(files))
        .await
        .context("could not read the files of the kubeconfig")?
        .map_err(|reason| anyhow!(reason))?;
    let config = Config::from_custom_kubeconfig(kubeconfig, &options)
        .await
        .with_context(|| format!("could not load context '{}'", bounded(&context)))?;
    if config.proxy_url.is_some() && proxy_has_fragment {
        return Err(anyhow!(UNSUPPORTED_PROXY).into());
    }
    Ok(Target {
        config,
        name_clash: clashes.contains_key(&context),
        off_current,
        context: ContextId {
            file,
            name: context,
        },
        server,
    })
}

#[derive(Debug)]
struct ClientPanic;

impl Error for ClientPanic {}

impl Display for ClientPanic {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str("could not build the API client; the token of this user may have a line break or another character that a token cannot have")
    }
}

// kube panics on a token that cannot stand in a header, from the kubeconfig or a login program.
fn build_cluster(target: Target) -> Result<Cluster> {
    catch_unwind(AssertUnwindSafe(|| build_clients(target)))
        .unwrap_or_else(|_| Err(ClientPanic.into()))
}

// Runs the login program, if there is one. TLS comes from the kubeconfig untouched; the timeouts
// bound every request on this client.
fn build_clients(target: Target) -> Result<Cluster> {
    let mut config = target.config;
    // A watch idles longer than API_TIMEOUT, so it gets its own read timeout.
    config.connect_timeout = Some(API_TIMEOUT);
    config.read_timeout = Some(API_TIMEOUT);
    config.write_timeout = Some(API_TIMEOUT);
    config.reset_reader_on_write = true;
    let watch_config = watch_config(&config);
    let shell_config = shell_config(&config, SHELL_SILENCE);
    let namespace = strip_control(&config.default_namespace);
    let certs = kubeconfig_certs(&config);
    let client = |config| Client::try_from(config).context("could not build the API client");
    Ok(Cluster {
        client: client(config)?,
        watch_client: client(watch_config)?,
        shell_client: client(shell_config)?,
        name_clash: target.name_clash,
        off_current: target.off_current,
        context: target.context,
        server: target.server,
        namespace,
        certs,
        login: None,
        refused: AtomicBool::new(false),
    })
}

// Before the TUI opens: a login program may ask its questions in the terminal.
pub async fn connect(
    context: Option<&ContextId>,
    added: &AddedFiles,
) -> Result<Cluster, SetupError> {
    let accepted = accepted_for(context, added).await;
    let mut target = read_target(context, &accepted).await?;
    let gate = login::with_terminal(&mut target.config.auth_info)?;
    let mut cluster = build_cluster(target)?;
    if let Some(gate) = &gate {
        gate.end_terminal()?;
    }
    cluster.login = gate.map(Arc::new);
    Ok(cluster)
}

// While the TUI is open. `waits` is called when there is a login program to wait for; kube blocks
// on it, so that happens on a thread of its own. Dropping this ends the program.
pub async fn reconnect(
    context: &ContextId,
    added: &AddedFiles,
    waits: impl FnOnce(),
) -> Result<Cluster, SetupError> {
    let accepted = accepted_for(Some(context), added).await;
    let mut target = read_target(Some(context), &accepted).await?;
    let gate = login::without_terminal(&mut target.config.auth_info)?;
    if gate.is_some() {
        waits();
    }
    let built = tokio::task::spawn_blocking(move || build_cluster(target)).await;
    let built = built.context("could not build the API client").flatten();
    let mut cluster = built.map_err(|err| match gate {
        Some(_) => SetupError::AfterLogin(err),
        None => SetupError::Other(err),
    })?;
    cluster.login = gate.map(Arc::new);
    Ok(cluster)
}
// --- END FEATURE: kube-connect ---

// As written, not `Config::cluster_url`: the parser drops what follows a `#`, which may be the
// rest of a password.
fn server_of<'a>(kubeconfig: &'a Kubeconfig, context: &str) -> Option<&'a str> {
    let context = context_of(kubeconfig, context)?;
    cluster_of(kubeconfig, context)?.server.as_deref()
}

fn context_of<'a>(kubeconfig: &'a Kubeconfig, name: &str) -> Option<&'a ContextEntry> {
    let mut contexts = kubeconfig.contexts.iter();
    contexts.find(|c| c.name == name)?.context.as_ref()
}

fn cluster_of<'a>(kubeconfig: &'a Kubeconfig, context: &ContextEntry) -> Option<&'a ClusterEntry> {
    let mut clusters = kubeconfig.clusters.iter();
    let cluster = clusters.find(|c| c.name == context.cluster)?;
    cluster.cluster.as_ref()
}

// The field and the path of each file that kube reads for this context. It reads none whose content
// stands in the kubeconfig too, nor a token file beside another login.
fn credential_files(kubeconfig: &Kubeconfig, context: &str) -> Vec<(&'static str, String)> {
    let Some(context) = context_of(kubeconfig, context) else {
        return Vec::new();
    };
    let cluster = cluster_of(kubeconfig, context);
    let ca = cluster.filter(|c| c.certificate_authority_data.is_none());
    let mut users = kubeconfig.auth_infos.iter();
    let user = users.find(|u| Some(&u.name) == context.user.as_ref());
    let user = user.and_then(|u| u.auth_info.as_ref());
    let cert = user.filter(|u| u.client_certificate_data.is_none());
    let key = user.filter(|u| u.client_key_data.is_none());
    let has_password = |u: &AuthInfo| u.username.is_some() && u.password.is_some();
    let token = user.filter(|u| u.token.is_none() && !has_password(u) && u.auth_provider.is_none());
    let files = [
        (
            "certificate-authority",
            ca.and_then(|c| c.certificate_authority.as_ref()),
        ),
        (
            "client-certificate",
            cert.and_then(|u| u.client_certificate.as_ref()),
        ),
        ("client-key", key.and_then(|u| u.client_key.as_ref())),
        ("tokenFile", token.and_then(|u| u.token_file.as_ref())),
    ];
    let named = files.into_iter();
    named
        .filter_map(|(field, path)| Some((field, path?.clone())))
        .collect()
}

const MISWRITTEN_SERVER: &str = "the server address in the kubeconfig may contain a badly written password; write / ? # @ in it as %2F %3F %23 %40";

// A URL may carry `user:password@`; only scheme, host, port and path are ever shown. An unescaped
// `/`, `?` or `#` in the password ends the host early, and an `@` further on is the sign of it:
// what stands before it may then be the user and password. The same for another scheme, which may
// be the user name. `None` for these: `connect` must not send credentials to such a host, whose
// errors would also name it.
fn display_server(url: &str) -> Option<String> {
    let (scheme, rest) = url
        .split_once("://")
        .map_or((None, url), |(scheme, rest)| (Some(scheme), rest));
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host_start = rest[..host_end].rfind('@').map_or(0, |at| at + 1);
    let address = &rest[host_start..];
    let known = |s: &str| ["http", "https"].iter().any(|k| s.eq_ignore_ascii_case(k));
    if address.contains('@') || address.contains("%40") || !scheme.is_none_or(known) {
        return None;
    }
    let shown = address.split(['?', '#']).next().unwrap_or_default();
    let scheme = scheme.map_or(String::new(), |s| format!("{s}://"));
    Some(strip_control(
        format!("{scheme}{shown}").trim_end_matches('/'),
    ))
}

// Pages, so only one page is held at a time however large the cluster.
async fn for_each_page<K>(api: &Api<K>, mut each: impl FnMut(&[K])) -> Result<()>
where
    K: Clone + DeserializeOwned + Debug,
{
    let mut params = ListParams::default().limit(PAGE_SIZE);
    loop {
        let page = api.list(&params).await?;
        each(&page.items);
        match page.metadata.continue_.filter(|t| !t.is_empty()) {
            Some(token) => params = params.continue_token(&token),
            None => return Ok(()),
        }
    }
}

// Feeds a count and the namespace picker, so a denied list shows its reason there instead
// of stopping k8rs.
async fn namespace_names(namespaces: &Api<Namespace>) -> Result<Vec<String>, ApiFailure> {
    let mut names = Vec::new();
    for_each_page(namespaces, |page| {
        let page = page.iter().filter_map(|n| n.metadata.name.as_deref());
        names.extend(page.map(bounded));
    })
    .await
    .map_err(|e| Failure::from_error(&e).kind)?;
    names.sort();
    Ok(names)
}

// A denied read only leaves the date unknown; the Cluster block says "unknown".
async fn created_at(namespaces: &Api<Namespace>) -> Result<Option<Timestamp>> {
    match namespaces.get("kube-system").await {
        Ok(ns) => Ok(ns.metadata.creation_timestamp.map(|t| t.0)),
        Err(err) if failure::classify(&err) == ApiFailure::Denied => Ok(None),
        Err(err) => Err(err).context("get namespace kube-system"),
    }
}

async fn git_version(client: &Client) -> Result<String> {
    let version = client.apiserver_version().await.context("get /version")?;
    Ok(cut_text(&version.git_version))
}

// Ends a call that has no answer after `limit`, whatever the client's own limits are.
pub async fn within<T>(
    limit: Duration,
    call: impl Future<Output = kube::Result<T>>,
) -> kube::Result<T> {
    tokio::time::timeout(limit, call).await.unwrap_or_else(|_| {
        let late = std::io::Error::from(std::io::ErrorKind::TimedOut);
        Err(kube::Error::Service(Box::new(late)))
    })
}

// `None` keeps the last known version: a failing API server already shows on the watches.
// The limit covers the whole read; the client's own timeouts bound only its steps.
pub async fn read_version_again(client: &Client, limit: Duration) -> Option<String> {
    let read = tokio::time::timeout(limit, git_version(client)).await;
    read.ok()?.ok().filter(|v| !v.is_empty())
}

// `None` keeps the last known names, as for the version.
pub async fn read_namespaces_again(client: &Client, limit: Duration) -> Option<Vec<String>> {
    let namespaces = Api::<Namespace>::all(client.clone());
    let read = tokio::time::timeout(limit, namespace_names(&namespaces)).await;
    read.ok()?.ok()
}

// `load` fills in the counts, from the lists the rows come from.
async fn fetch_overview(cluster: &Cluster) -> Result<Overview> {
    let client = &cluster.client;
    let namespaces = Api::<Namespace>::all(client.clone());
    let (namespace_names, fetched) = tokio::join!(namespace_names(&namespaces), async {
        tokio::try_join!(git_version(client), created_at(&namespaces),)
    });
    let (k8s_version, created) = fetched?;
    Ok(Overview {
        context: cluster.context.label(),
        server: strip_control(&cluster.server),
        k8s_version,
        counts: Counts::default(),
        namespaces: namespace_names,
        created,
        certs: cluster.certs.clone(),
    })
}

// The cluster-wide pod list was refused: the pods shown are those of `namespace` only.
#[derive(Clone, Debug, PartialEq)]
pub struct Fallback {
    pub namespace: String,
    pub reason: String,
}

pub struct Loaded {
    pub overview: Overview,
    pub nodes: Vec<NodeRow>,
    pub pods: Vec<PodRow>,
    pub fallback: Option<Fallback>,
    // Only a 403: any other failure of the node list ends the load.
    pub nodes_denied: Option<Failure>,
}

// --- START FEATURE: pods-fallback ---
// A denied cluster-wide list keeps the tool usable: for pods the kubeconfig context's namespace is
// shown instead, nodes are left out, and the screen says why. Any other failure is returned.
fn denied(err: anyhow::Error) -> Result<Failure> {
    let failure = Failure::from_error(&err);
    match failure.kind {
        ApiFailure::Denied => Ok(failure),
        _ => Err(err),
    }
}

async fn pods_or_fallback(
    cluster: &Cluster,
    now: Timestamp,
) -> Result<(Vec<PodRow>, PodGroups, Option<Fallback>)> {
    let reason = match list_pods(&cluster.client, None, now).await {
        Ok((pods, groups)) => return Ok((pods, groups, None)),
        Err(err) => denied(err)?.text,
    };
    let namespace = cluster.namespace.clone();
    let (pods, groups) = list_pods(&cluster.client, Some(&namespace), now)
        .await
        .with_context(|| TriedIn(namespace.clone()))?;
    Ok((pods, groups, Some(Fallback { namespace, reason })))
}

async fn nodes_or_denied(
    client: &Client,
    now: Timestamp,
) -> Result<(Vec<NodeRow>, Counts, Option<Failure>)> {
    match list_nodes(client, now).await {
        Ok((nodes, counts)) => Ok((nodes, counts, None)),
        Err(err) => Ok((Vec::new(), Counts::default(), Some(denied(err)?))),
    }
}
// --- END FEATURE: pods-fallback ---

pub async fn load(cluster: &Cluster) -> Result<Loaded> {
    let now = Timestamp::now();
    let ((pods, groups, fallback), (nodes, node_counts, nodes_denied), overview) = tokio::try_join!(
        pods_or_fallback(cluster, now),
        nodes_or_denied(&cluster.client, now),
        fetch_overview(cluster),
    )?;
    let counts = Counts {
        pods: groups,
        ..node_counts
    };
    Ok(Loaded {
        overview: Overview { counts, ..overview },
        nodes,
        pods,
        fallback,
        nodes_denied,
    })
}

pub fn is_ready(node: &Node) -> bool {
    let conditions = node.status.as_ref().and_then(|s| s.conditions.as_deref());
    conditions
        .unwrap_or_default()
        .iter()
        .any(|c| c.type_ == "Ready" && c.status == "True")
}

// --- START FEATURE: pod-groups ---
// Kubernetes reports CrashLoopBackOff pods as Running; an Error finding of the rules makes them Failing.
fn group(pod: &Pod, now: Timestamp) -> PodGroup {
    let Some(status) = pod.status.as_ref() else {
        return PodGroup::Unknown;
    };
    let failing = pod_findings(pod, now)
        .iter()
        .any(|f| f.severity == Severity::Error);
    match status.phase.as_deref() {
        Some("Failed") => PodGroup::Failing,
        Some("Running" | "Pending") if failing => PodGroup::Failing,
        Some("Running") => PodGroup::Running,
        Some("Pending") => PodGroup::Pending,
        Some("Succeeded") => PodGroup::Completed,
        _ => PodGroup::Unknown,
    }
}
// --- END FEATURE: pod-groups ---

pub fn summarise(nodes: &[Node], pods: &[Pod], now: Timestamp) -> Counts {
    let mut groups = PodGroups::default();
    groups.add(pods, now);
    Counts {
        nodes_ready: nodes.iter().filter(|n| is_ready(n)).count(),
        nodes_total: nodes.len(),
        pods: groups,
    }
}

// An empty selector matches everything; one with an unknown operator matches nothing.
pub fn labels_match(selector: &LabelSelector, labels: &BTreeMap<String, String>) -> bool {
    Selector::try_from(selector.clone()).is_ok_and(|s| s.matches(labels))
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn context_names_are_names_only_sorted_like_kubectl_and_unsafe_ones_stay_raw() {
        let yaml = "apiVersion: v1\nkind: Config\ncurrent-context: b\n\
            clusters:\n- name: c\n  cluster: {server: 'https://127.0.0.1:1'}\n\
            users:\n- name: u\n  user: {}\n\
            contexts:\n- name: b\n  context: {cluster: c, user: u}\n\
            - name: \"a\\e[2Jx\"\n  context: {cluster: c, user: u}\n";
        let config = Kubeconfig::from_yaml(yaml).unwrap();
        assert_eq!(context_names(&config), ["a\x1b[2Jx", "b"]);
        assert!(context_names(&Kubeconfig::default()).is_empty());
    }

    use super::*;
    use crate::kubeconfigs;
    use k8s_openapi::api::core::v1::{
        ContainerState, ContainerStateWaiting, ContainerStatus, NodeCondition, NodeStatus,
        PodStatus,
    };
    use kube::config::Kubeconfig;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{Sender, channel};

    #[test]
    fn pod_scope_names_the_namespace_or_all_of_them() {
        assert_eq!(pod_scope(None), "all namespaces");
        assert_eq!(pod_scope(Some("lab")), "namespace lab");
    }

    #[test]
    fn malformed_kubeconfig_error_never_quotes_the_file() {
        let yaml = "users:\n- user:\n    token: s3cretvalue12345\n  bad: [unclosed\n";
        let err = Kubeconfig::from_yaml(yaml).expect_err("must not parse");
        let text = error_text(&anyhow::Error::new(err).context("could not read the kubeconfig"));
        assert!(!text.contains("s3cretvalue12345"), "{text}");
        assert!(text.contains("not valid YAML"));
    }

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

    fn waiting(reason: &str) -> Option<Vec<ContainerStatus>> {
        Some(vec![ContainerStatus {
            state: Some(ContainerState {
                waiting: Some(ContainerStateWaiting {
                    reason: Some(reason.into()),
                    ..ContainerStateWaiting::default()
                }),
                ..ContainerState::default()
            }),
            ..ContainerStatus::default()
        }])
    }

    fn pod_waiting(phase: &str, reason: &str, init: bool) -> Pod {
        let mut pod = pod(Some(phase));
        let status = pod.status.as_mut().unwrap();
        if init {
            status.init_container_statuses = waiting(reason);
        } else {
            status.container_statuses = waiting(reason);
        }
        pod
    }

    #[test]
    fn summarises_a_healthy_cluster() {
        let counts = summarise(
            &[node(Some("True"))],
            &[pod(Some("Running")), pod(Some("Running"))],
            Timestamp::UNIX_EPOCH,
        );
        assert_eq!(
            counts,
            Counts {
                nodes_ready: 1,
                nodes_total: 1,
                pods: PodGroups {
                    running: 2,
                    ..PodGroups::default()
                },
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
            pod_waiting("Running", "CrashLoopBackOff", false),
            pod_waiting("Pending", "ImagePullBackOff", false),
            pod_waiting("Pending", "CreateContainerConfigError", true),
            pod_waiting("Pending", "ContainerCreating", false),
            pod_waiting("Pending", "PodInitializing", true),
        ];
        let counts = summarise(&nodes, &pods, Timestamp::UNIX_EPOCH);
        assert_eq!(counts.nodes_ready, 1);
        assert_eq!(counts.nodes_total, 5);
        let expected = PodGroups {
            running: 1,
            pending: 3,
            failing: 4,
            completed: 1,
            unknown: 3,
        };
        assert_eq!(counts.pods, expected);
        assert_eq!(counts.pods.total(), pods.len());
    }

    #[test]
    fn empty_cluster_has_zero_counts() {
        assert_eq!(
            summarise(&[], &[], Timestamp::UNIX_EPOCH),
            Counts::default()
        );
    }

    #[test]
    fn context_flag_wins_then_current_context_then_error() {
        let current = || Some("kind-k8rs".to_owned());
        assert_eq!(resolve_context(Some("prod"), current()).unwrap(), "prod");
        assert_eq!(resolve_context(None, current()).unwrap(), "kind-k8rs");
        assert!(resolve_context(None, None).is_err());
    }

    #[test]
    fn a_context_without_a_name_is_refused_because_no_command_can_name_it() {
        assert!(has_name("dev").is_ok());
        let refused = has_name("").expect_err("kubectl takes an empty --context for none");
        assert_eq!(
            refused.to_string(),
            "this context has no name, so kubectl cannot be pointed at it; give it one in the kubeconfig"
        );
    }

    // A kubeconfig in a directory of its own.
    struct AddedFile(PathBuf);

    impl AddedFile {
        fn new(directory: &str, text: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("k8rs-{}-{directory}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("config");
            std::fs::write(&file, text).unwrap();
            Self(file)
        }

        fn target(&self, name: &str) -> Result<Target, SetupError> {
            let context = ContextId {
                file: Some(self.0.clone()),
                name: name.into(),
            };
            target_of(Some(&context))
        }
    }

    impl Drop for AddedFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    fn target_of(context: Option<&ContextId>) -> Result<Target, SetupError> {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let accepted = Ok(context.and_then(|c| c.file.clone()).into_iter().collect());
        runtime.block_on(read_target(context, &accepted))
    }

    // `cluster` is what the cluster entry has beside its server.
    fn admin_config(server: &str, cluster: &str) -> String {
        format!(
            "current-context: admin\ncontexts:\n- name: admin\n  context: {{cluster: k, user: u}}\n\
             clusters:\n- name: k\n  cluster: {{server: '{server}'{cluster}}}\n\
             users:\n- name: u\n  user: {{}}\n"
        )
    }

    fn found(target: Result<Target, SetupError>) -> Target {
        target.unwrap_or_else(|err| panic!("{}", err.message()))
    }

    #[test]
    fn an_unknown_context_names_only_the_files_that_were_read() {
        let file = AddedFile::new("beside-text", &admin_config("https://a:6443", ""));
        let read = ReadConfig {
            kubeconfig: Kubeconfig::default(),
            clashes: Clashes::new(),
            paths: vec![file.0.clone(), " MadeUpToken".into(), file.0.clone()],
            home: file.0.parent().map(Into::into),
        };
        let text = unknown_context(&read, "prod".into(), None).message();
        let name = file.0.file_name().unwrap().to_str().unwrap();
        let expected = format!("context \"prod\" is not in ~/{name}:~/{name}\n");
        assert!(text.starts_with(&expected), "{text}");
    }

    #[test]
    fn an_added_file_that_goes_after_the_read_is_still_named() {
        let read = ReadConfig {
            kubeconfig: Kubeconfig::default(),
            clashes: Clashes::new(),
            paths: vec!["/nonexistent/c.yaml".into()],
            home: None,
        };
        let file = Some("/nonexistent/c.yaml".into());
        let text = unknown_context(&read, "prod".into(), file).message();
        let expected = "context \"prod\" is not in /nonexistent/c.yaml\n";
        assert!(text.starts_with(expected), "{text}");
    }

    #[test]
    fn two_added_files_with_the_same_names_lead_to_two_servers() {
        let ankara = AddedFile::new("ankara", &admin_config("https://ankara:6443", ""));
        let izmir = AddedFile::new("izmir", &admin_config("https://izmir:6443", ""));
        for (file, server) in [
            (&ankara, "https://ankara:6443"),
            (&izmir, "https://izmir:6443"),
        ] {
            let target = found(file.target("admin"));
            assert_eq!(target.server, server);
            assert_eq!(target.config.cluster_url.to_string(), format!("{server}/"));
            assert!(!target.name_clash);
            assert_eq!(target.context.file.as_ref(), Some(&file.0));
            assert_eq!(target.context.name, "admin");
        }
    }

    fn line(path: impl Into<PathBuf>) -> kubeconfigs::AddedFile {
        let path = path.into();
        kubeconfigs::AddedFile {
            listed: Some(path.clone()),
            path,
            problem: None,
            found_too: false,
            is_dir: false,
        }
    }

    #[test]
    fn the_picker_gets_the_names_of_each_added_file_or_why_it_has_none() {
        let two = "contexts:\n- name: b\n  context: {cluster: k, user: u}\n- name: a\n  context: {cluster: k, user: u}\n";
        let good = AddedFile::new("listed", two);
        let broken = AddedFile::new("listed-broken", "users: s3cretvalue12345\n");
        let empty = AddedFile::new("listed-empty", "contexts: []\n");
        let unusable = kubeconfigs::AddedFile {
            problem: Some("is not a path that k8rs can use".into()),
            ..line("a.yaml")
        };
        let files = [
            line(&broken.0),
            line("/nonexistent/c.yaml"),
            unusable,
            line(&empty.0),
            line(&good.0),
        ];
        let listed = list_added(&files);
        let paths: Vec<_> = listed.iter().map(|l| l.path.clone()).collect();
        assert_eq!(paths, files.each_ref().map(|f| f.path.clone()));
        let names: Vec<_> = listed.into_iter().map(|l| l.names).collect();
        let why = |text: &str| Err(text.to_owned());
        let expected = [
            why("is not valid YAML"),
            why("is not there"),
            why("is not a path that k8rs can use"),
            why("has no contexts"),
            Ok(vec!["a".to_owned(), "b".to_owned()]),
        ];
        assert_eq!(names, expected);
    }

    #[test]
    fn an_added_file_that_others_can_read_is_told_by_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let good = AddedFile::new("mode", &admin_config("https://a:6443", ""));
        let broken = AddedFile::new("mode-broken", "users: s3cretvalue12345\n");
        let link = good.0.with_file_name("link.yaml");
        std::os::unix::fs::symlink(&good.0, &link).unwrap();
        let is_open = |file: &Path, mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(file, mode).unwrap();
            list_added(&[line(file)])[0].open_to_others
        };
        for (mode, expected) in [
            (0o644, true),
            (0o640, true),
            (0o604, true),
            (0o600, false),
            (0o400, false),
            (0o611, false),
        ] {
            assert_eq!(is_open(&good.0, mode), expected, "{mode:o}");
            assert_eq!(is_open(&broken.0, mode), expected, "broken, {mode:o}");
        }
        assert!(is_open(&link, 0o644), "a link has the mode of its target");
        let others = [
            line("/nonexistent/c.yaml"),
            line(good.0.parent().unwrap()),
            kubeconfigs::AddedFile {
                problem: Some("is not a path that k8rs can use".into()),
                ..line(&good.0)
            },
        ];
        for file in list_added(&others) {
            assert!(!file.open_to_others, "{:?}", file.names);
        }
    }

    fn own(paths: &[&Path]) -> OwnFiles {
        OwnFiles {
            env: Some(std::env::join_paths(paths).unwrap()),
            home: None,
        }
    }

    fn choose(own: &OwnFiles, added: &Added) -> Result<Option<ContextId>, SetupError> {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(first_context(own, added))
    }

    fn started(own: OwnFiles, files: Vec<kubeconfigs::AddedFile>) -> Option<ContextId> {
        let added = Added {
            files,
            problem: None,
        };
        choose(&own, &added).unwrap_or_else(|err| panic!("{}", err.message()))
    }

    const NO_FILE: &str = "/nonexistent/k8rs";

    #[test]
    fn the_own_kubeconfig_starts_when_it_has_a_context() {
        let text = admin_config("https://a:6443", "");
        let file = AddedFile::new("start-added", &text);
        let mine = AddedFile::new("start-own", &text);
        assert_eq!(started(own(&[&mine.0]), vec![line(&file.0)]), None);
        // `connect` says that it names no context to start with.
        let mine = AddedFile::new(
            "start-own-no-current",
            &text.replace("current-context", "x"),
        );
        assert_eq!(started(own(&[&mine.0]), vec![line(&file.0)]), None);
        let broken = AddedFile::new("start-own-broken", "users: s3cretvalue12345\n");
        let added = Added {
            files: vec![line(&file.0)],
            problem: None,
        };
        let refused = choose(&own(&[&broken.0]), &added).err();
        let text = refused.expect("a broken one is not none").message();
        assert!(text.contains("not valid YAML"), "{text}");
    }

    #[test]
    fn without_an_own_context_the_first_added_file_that_can_be_used_starts() {
        let text = admin_config("https://a:6443", "");
        let broken = AddedFile::new("start-1", "users: s3cretvalue12345\n");
        let gone = AddedFile::new("start-2", &text.replace("- name: admin", "- name: dev"));
        let good = AddedFile::new("start-3", &text);
        let last = AddedFile::new("start-4", &text);
        let empty = AddedFile::new("start-own-empty", "contexts: []\ncurrent-context: ''\n");
        for mine in [Path::new(NO_FILE), &empty.0] {
            let files = [&broken, &gone, &good, &last].map(|f| line(&f.0));
            let expected = ContextId {
                file: Some(good.0.clone()),
                name: "admin".into(),
            };
            assert_eq!(started(own(&[mine]), files.into()), Some(expected));
        }
    }

    #[test]
    fn a_null_device_is_an_own_kubeconfig_without_contexts() {
        let good = AddedFile::new("start-null", &admin_config("https://a:6443", ""));
        let started = started(own(&[Path::new("/dev/null")]), vec![line(&good.0)]);
        assert_eq!(started.and_then(|id| id.file), Some(good.0.clone()));
    }

    // Another cluster would open without a word.
    #[test]
    fn an_own_kubeconfig_that_cannot_be_reached_is_not_replaced() {
        let text = admin_config("https://a:6443", "");
        let good = AddedFile::new("start-reach", &text);
        // A file in the place of a directory: an error also for root. A drive that is not mounted.
        let link = good.0.with_file_name("link");
        std::os::unix::fs::symlink("/nonexistent/usb", &link).unwrap();
        for mine in [good.0.join("config"), link.clone(), link.join("config")] {
            let started = started(own(&[&mine]), vec![line(&good.0)]);
            assert_eq!(started, None, "{}", mine.display());
        }
    }

    // `connect` says that it is not the path of a file.
    #[test]
    fn a_kubeconfig_in_the_variable_itself_is_not_replaced() {
        let good = AddedFile::new("start-inline", &admin_config("https://a:6443", ""));
        let own = OwnFiles {
            env: Some("users:\n- name: u\n  user:\n    token: MadeUpToken\n".into()),
            home: None,
        };
        assert_eq!(started(own, vec![line(&good.0)]), None);
    }

    #[test]
    fn an_added_file_that_no_client_can_be_made_from_does_not_stop_the_next() {
        let text = admin_config("https://a:6443", "");
        let good = AddedFile::new("start-usable", &text);
        let ran = good.0.with_file_name("ran");
        let user = |entry: &str| text.replace("user: {}", &format!("user: {{{entry}}}"));
        let cert = "client-certificate: /nonexistent/c, client-key: /nonexistent/k";
        let bad = [
            text.replace("- name: k\n", "- name: other\n"),
            user(cert),
            user("auth-provider: {name: azure, config: {}}"),
            user("exec: {apiVersion: client.authentication.k8s.io/v1, interactiveMode: Never}"),
            user(&format!(
                "{cert}, exec: {{apiVersion: client.authentication.k8s.io/v1, command: touch, \
                 args: ['{}'], interactiveMode: Never}}",
                ran.display()
            )),
        ];
        for text in bad {
            assert!(text.contains("name: admin"), "{text}");
            let bad = AddedFile::new("start-unusable", &text);
            let files = || vec![line(&bad.0), line(&good.0)];
            let id = started(own(&[Path::new(NO_FILE)]), files());
            assert_eq!(id.and_then(|id| id.file), Some(good.0.clone()), "{text}");
            let added = Added {
                files: vec![line(&bad.0)],
                problem: None,
            };
            let told = refused(Path::new(NO_FILE), &added);
            let named = format!("Added files: {} (could not ", bad.0.display());
            let others = ["(the file of ", "(authentication with "];
            let others = others.map(|why| format!("Added files: {} {why}", bad.0.display()));
            let is_named = told.contains(&named) || others.iter().any(|o| told.contains(o));
            assert!(is_named, "{told}");
        }
        assert!(!ran.exists(), "a login program ran for a choice");
    }

    fn refused(mine: &Path, added: &Added) -> String {
        choose(&own(&[mine]), added)
            .expect_err("nothing to start with")
            .message()
    }

    #[test]
    fn when_no_added_file_can_be_used_each_is_named_with_its_reason() {
        let text = admin_config("https://a:6443", "");
        let file = |name: &str, text: &str| AddedFile::new(name, text);
        let made = [
            (
                file("why-1", "users: s3cretvalue12345\n"),
                "is not valid YAML",
            ),
            (file("why-2", "contexts: []\n"), "has no contexts"),
            (
                file(
                    "why-3",
                    &text.replace("current-context: admin", "current-context: ''"),
                ),
                "has no current-context",
            ),
            (
                file("why-4", &text.replace("- name: admin", "- name: dev")),
                "has a current-context that is not in it",
            ),
        ];
        let mut files = vec![line("/nonexistent/c.yaml")];
        files.extend(made.iter().map(|(f, _)| line(&f.0)));
        files.push(kubeconfigs::AddedFile {
            problem: Some("is not a path that k8rs can use".into()),
            ..line("/c/a\x1b[2J.yaml")
        });
        let added = Added {
            files,
            problem: None,
        };
        let told = refused(Path::new(NO_FILE), &added);
        let mut why = vec!["/nonexistent/c.yaml (is not there)".to_owned()];
        why.extend(
            made.iter()
                .map(|(f, why)| format!("{} ({why})", f.0.display())),
        );
        why.push(r"/c/a\u{1b}[2J.yaml (is not a path that k8rs can use)".into());
        let expected = format!(
            "no kubeconfig found\n\n  Looked in: $KUBECONFIG = {NO_FILE} (missing)\n  \
             Added files: {}\n  k8rs needs a kubeconfig to know which cluster to read.\n",
            why.join(", ")
        );
        assert!(told.starts_with(&expected), "{told}\n---\n{expected}");
    }

    #[test]
    fn an_own_kubeconfig_without_contexts_is_not_told_as_found() {
        let empty = AddedFile::new("start-own-none", "contexts: []\n");
        let added = Added {
            files: vec![line("/nonexistent/c.yaml")],
            problem: None,
        };
        let told = refused(&empty.0, &added);
        let looked = format!("$KUBECONFIG = {} (has no contexts)\n", empty.0.display());
        assert!(told.contains(&looked), "{told}");
    }

    // A key was pasted into the list: also its lines that start with `/` are not told.
    #[test]
    fn a_line_of_the_list_that_may_be_a_secret_is_not_told() {
        let added = Added {
            files: ["/MadeUpKeyLine", "MadeUpKeyLine"].map(line).into(),
            problem: None,
        };
        let told = refused(Path::new(NO_FILE), &added);
        let expected = "\n  Added files: a line of the list (not shown, it may hold a secret)\n";
        assert!(told.contains(expected), "{told}");
        assert!(!told.contains("MadeUp"), "{told}");
    }

    #[test]
    fn a_list_that_cannot_be_read_or_is_too_long_has_its_own_words() {
        let list = "~/.config/k8rs/kubeconfigs";
        let why = "could not be read (permission denied)";
        let closed = Added {
            files: Vec::new(),
            problem: Some(format!("{list} {why}, so no added file is listed.")),
        };
        let told = refused(Path::new(NO_FILE), &closed);
        assert!(
            told.contains(&format!("\n  Added files: {list} {why}\n")),
            "{told}"
        );
        let long = Added {
            files: vec![line("/nonexistent/c.yaml")],
            problem: Some(format!("Only the first 50 files of {list} are read.")),
        };
        let told = refused(Path::new(NO_FILE), &long);
        let expected = format!(
            "\n  Added files: /nonexistent/c.yaml (is not there)\n  \
             Only the first 50 files of {list} are read.\n"
        );
        assert!(told.contains(&expected), "{told}");
    }

    #[test]
    fn files_that_never_answer_take_no_longer_than_one_of_them() {
        let limit = Duration::from_millis(300);
        let files: Vec<_> = (0..10).map(|i| line(format!("/c/{i}.yaml"))).collect();
        let read = |_: &Path| {
            let (_open, never) = std::sync::mpsc::channel::<()>();
            let answer = setup::answer_within(limit, move || never.recv().is_ok());
            assert_eq!(answer, None);
            (Err("gave no answer in 2 s".to_owned()), false)
        };
        let start = std::time::Instant::now();
        let listed = list_files(&files, read);
        assert!(start.elapsed() < limit * 5, "{:?}", start.elapsed());
        assert_eq!(listed.len(), 10);
        assert!(listed.iter().all(|l| l.names.is_err()));
    }

    // A panic in the thread would leave the picker waiting for ever.
    #[test]
    fn a_file_whose_read_panics_is_a_row_with_a_reason() {
        let read = |_: &Path| -> (Result<Kubeconfig, String>, bool) { panic!("made up") };
        let listed = list_files(&[line("/c/a.yaml")], read);
        let names: Vec<_> = listed.into_iter().map(|l| l.names).collect();
        assert_eq!(names, [Err("could not be read".to_owned())]);
    }

    #[test]
    fn an_added_file_is_read_again_for_every_connection() {
        let file = AddedFile::new("reread", &admin_config("https://old:6443", ""));
        assert_eq!(found(file.target("admin")).server, "https://old:6443");
        std::fs::write(&file.0, admin_config("https://new:6443", "")).unwrap();
        assert_eq!(found(file.target("admin")).server, "https://new:6443");
    }

    #[test]
    fn a_certificate_of_an_added_file_is_looked_for_beside_it() {
        let text = admin_config("https://a:6443", ", certificate-authority: ca.pem");
        let file = AddedFile::new("beside", &text);
        std::fs::copy("tests/fixtures/cert.pem", file.0.with_file_name("ca.pem")).unwrap();
        let target = found(file.target("admin"));
        assert_eq!(kubeconfig_certs(&target.config).len(), 1);
    }

    // Runs itself again with a `$KUBECONFIG` of its own, which cannot be set inside a process.
    #[test]
    fn the_own_kubeconfig_gives_nothing_to_a_context_of_an_added_file() {
        const OWN: &str = "K8RS_TEST_OWN_KUBECONFIG";
        if std::env::var_os(OWN).is_none() {
            let cert =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cert.pem");
            let ca = format!(", certificate-authority: '{}'", cert.display());
            let own = AddedFile::new("own", &admin_config("https://own:6443", &ca));
            let test = "k8s::tests::the_own_kubeconfig_gives_nothing_to_a_context_of_an_added_file";
            let ran = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test])
                .env("KUBECONFIG", &own.0)
                .env(OWN, "1")
                .output()
                .unwrap();
            let out = String::from_utf8_lossy(&ran.stdout);
            assert!(ran.status.success() && out.contains("1 passed"), "{out}");
            return;
        }
        for own in [None, Some(ContextId::from("admin"))] {
            let own = found(target_of(own.as_ref()));
            assert_eq!(own.server, "https://own:6443");
            assert_eq!(own.context, "admin".into());
            assert_eq!(kubeconfig_certs(&own.config).len(), 1);
        }
        let file = AddedFile::new("alone", &admin_config("https://added:6443", ""));
        let added = found(file.target("admin"));
        assert_eq!(added.server, "https://added:6443");
        assert!(kubeconfig_certs(&added.config).is_empty());
    }

    #[test]
    fn a_context_that_an_added_file_does_not_have_or_name_is_refused() {
        let text = |file: &AddedFile, name| file.target(name).err().unwrap().message();
        let file = AddedFile::new("a b", &admin_config("https://a:6443", ""));
        let path = file.0.display().to_string();
        let gone = text(&file, "prod");
        assert!(gone.contains("\n\n  Contexts there: admin\n"), "{gone}");
        let check = format!("kubectl --kubeconfig '{path}' config get-contexts");
        assert!(gone.ends_with(&check), "{gone}");
        let unnamed = AddedFile::new(
            "unnamed",
            "contexts:\n- name: ''\n  context: {cluster: k, user: u}\n",
        );
        let refused = text(&unnamed, "");
        assert!(refused.starts_with("this context has no name"), "{refused}");
    }

    #[test]
    fn an_added_file_that_cannot_be_used_is_named_with_the_reason() {
        let file = AddedFile::new("bad", "users:\n- user: {token: s3cretvalue\n");
        let text = file.target("admin").err().unwrap().message();
        assert!(text.ends_with("/config is not valid YAML"), "{text}");
        assert!(
            !text.contains("s3cretvalue") && !text.contains("kubectl"),
            "{text}"
        );
    }

    // What stands before a blank line is a header to the parser, and its error repeats it.
    #[test]
    fn a_broken_certificate_authority_is_told_without_a_line_of_the_key_in_it() {
        let text = admin_config("https://a:6443", ", certificate-authority: ca.pem");
        let file = AddedFile::new("broken-ca", &text);
        let ca = "-----BEGIN PRIVATE KEY-----\nMadeUpKeyLine\n\nrest\n-----END PRIVATE KEY-----\n";
        std::fs::write(file.0.with_file_name("ca.pem"), ca).unwrap();
        let text = file.target("admin").err().unwrap().message();
        assert_eq!(
            text,
            "the certificate-authority in the kubeconfig is not valid PEM text"
        );
    }

    // The parser takes a key on one line for the name of a section, and its error repeats it as
    // numbers.
    #[test]
    fn a_broken_client_key_is_told_without_the_key() {
        let config = admin_config("https://a:6443", "").replace(
            "user: {}",
            "user: {client-certificate: cert.pem, client-key: key.pem}",
        );
        let file = AddedFile::new("broken-key", &config);
        let beside = |name| file.0.with_file_name(name);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _guard = runtime.enter();
        let open = "-----BEGIN PRIVATE KEY----- MadeUpKeyLine\n";
        let whole = "-----BEGIN PRIVATE KEY----- MadeUpKeyLine -----END PRIVATE KEY-----\n";
        for (cert, key) in [("", open), (whole, "")] {
            std::fs::write(beside("cert.pem"), cert).unwrap();
            std::fs::write(beside("key.pem"), key).unwrap();
            let err = build_cluster(found(file.target("admin"))).err().unwrap();
            let expected = "the client certificate or the client key is not valid PEM text";
            let failure = Failure::from_error(&err);
            assert_eq!(failure.text, expected);
            assert_eq!(failure.kind, ApiFailure::Other(expected.into()));
        }
    }

    // A key written in the field for a path: the error of the read repeats the path.
    #[test]
    fn a_key_in_the_place_of_a_path_is_not_told() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _guard = runtime.enter();
        let told = |cluster: &str, user: &str| {
            let config = admin_config("https://a:6443", cluster)
                .replace("user: {}", &format!("user: {{{user}}}"));
            let file = AddedFile::new("key-as-path", &config);
            let built = file.target("admin").and_then(|t| Ok(build_cluster(t)?));
            let SetupError::Other(err) = built.err().unwrap() else {
                panic!("another error");
            };
            let failure = Failure::from_error(&err);
            assert_eq!(failure.kind, ApiFailure::Other(failure.text.clone()));
            failure.text
        };
        let expected = |field: &str| {
            format!(
                "the file of {field} in the kubeconfig could not be read (no such file or directory)"
            )
        };
        let ca = told(", certificate-authority: TWFkZVVwS2V5", "");
        assert_eq!(ca, expected("certificate-authority"));
        let cert = told("", "client-certificate: TWFkZVVwS2V5, client-key: k");
        assert_eq!(cert, expected("client-certificate"));
        let key =
            r#"client-certificate-data: "", client-key: "-----BEGIN PRIVATE KEY-----\nMadeUp""#;
        assert_eq!(told("", key), expected("client-key"));

        // The parser's text has a character of the key.
        let data = "client-certificate-data: '', client-key-data: 'TWFkZR=='";
        assert_eq!(
            told("", data),
            "client-key-data in the kubeconfig is not valid base64"
        );
        let missing = "client-certificate-data: ''";
        assert_eq!(told("", missing), "the kubeconfig has no client-key");
    }

    fn make_fifo(path: &Path) {
        let made = std::process::Command::new("mkfifo").arg(path).status();
        assert!(made.unwrap().success());
    }

    // What the cluster and the user name in each of the fields, all as a file `f` beside the config.
    const FILE_FIELDS: [(&str, &str, &str); 4] = [
        ("certificate-authority", ", certificate-authority: f", ""),
        (
            "client-certificate",
            "",
            "client-certificate: f, client-key-data: ''",
        ),
        (
            "client-key",
            "",
            "client-certificate-data: '', client-key: f",
        ),
        ("tokenFile", "", "tokenFile: f"),
    ];

    fn config_with(cluster: &str, user: &str) -> String {
        admin_config("https://a:6443", cluster).replace("user: {}", &format!("user: {{{user}}}"))
    }

    // Why no client can be made; empty when one can. None after 3 s.
    fn told_in_time(file: &AddedFile) -> Option<String> {
        let context = ContextId {
            file: Some(file.0.clone()),
            name: "admin".into(),
        };
        setup::answer_within(Duration::from_secs(3), move || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let built = runtime.block_on(async {
                let accepted = Ok(context.file.iter().cloned().collect());
                let target = read_target(Some(&context), &accepted).await?;
                Ok::<_, SetupError>(build_cluster(target)?)
            });
            built.err().map(|err| err.message()).unwrap_or_default()
        })
    }

    #[test]
    fn a_pipe_in_the_place_of_a_credential_file_does_not_hold_up_a_connection() {
        for (field, cluster, user) in FILE_FIELDS {
            let file = AddedFile::new(&format!("pipe-{field}"), &config_with(cluster, user));
            make_fifo(&file.0.with_file_name("f"));
            let expected = format!("the file of {field} in the kubeconfig is not a regular file");
            assert_eq!(told_in_time(&file), Some(expected), "{field}");
        }
    }

    #[test]
    fn a_credential_file_of_more_than_4_mib_is_refused() {
        const MAX: u64 = 4 * 1024 * 1024;
        for (field, cluster, user) in FILE_FIELDS {
            let file = AddedFile::new(&format!("large-{field}"), &config_with(cluster, user));
            let large = std::fs::File::create(file.0.with_file_name("f")).unwrap();
            let expected = format!("the file of {field} in the kubeconfig is larger than 4 MiB");
            large.set_len(MAX + 1).unwrap();
            assert_eq!(told_in_time(&file), Some(expected.clone()), "{field}");
            large.set_len(MAX).unwrap();
            assert_ne!(told_in_time(&file), Some(expected), "{field}");
        }
    }

    // kube does not read a file whose content stands in the kubeconfig too.
    #[test]
    fn a_pipe_that_the_chosen_context_does_not_use_changes_nothing() {
        let other = config_with("", "")
            + "- name: other\n  user: {client-certificate: f, client-key: f, tokenFile: f}\n";
        let clusters = "clusters:\n- name: other\n  cluster: {server: 'https://b', certificate-authority: f}\n";
        let other = other.replace("clusters:\n", clusters).replace(
            "contexts:\n",
            "contexts:\n- name: other\n  context: {cluster: other, user: other}\n",
        );
        let beside = [
            config_with("", "token: MadeUpToken, tokenFile: f"),
            config_with("", "username: a, password: MadeUp, tokenFile: f"),
            config_with(
                "",
                "auth-provider: {name: oidc, config: {id-token: MadeUp}}, tokenFile: f",
            ),
        ];
        for (n, text) in [other].into_iter().chain(beside).enumerate() {
            let file = AddedFile::new(&format!("pipe-unused-{n}"), &text);
            make_fifo(&file.0.with_file_name("f"));
            assert_eq!(told_in_time(&file).as_deref(), Some(""), "{text}");
        }
    }

    #[test]
    fn a_token_file_beside_a_login_program_does_not_hold_up_the_start() {
        let user = "auth-provider: {name: gcp, config: {cmd-path: /nonexistent/p}}, tokenFile: f";
        let file = AddedFile::new("start-provider", &config_with("", user));
        make_fifo(&file.0.with_file_name("f"));
        let files = vec![line(&file.0)];
        let start = || started(own(&[Path::new(NO_FILE)]), files);
        let id = setup::answer_within(Duration::from_secs(3), start);
        let id = id.expect("an answer within 3 s");
        assert_eq!(id.and_then(|id| id.file), Some(file.0.clone()));
    }

    #[test]
    fn a_pipe_in_the_first_added_file_does_not_hold_up_the_start() {
        let bad = config_with("", "client-certificate: f, client-key: f");
        let bad = AddedFile::new("start-pipe", &bad);
        make_fifo(&bad.0.with_file_name("f"));
        let good = AddedFile::new("start-after-pipe", &admin_config("https://a:6443", ""));
        let files = vec![line(&bad.0), line(&good.0)];
        let start = || started(own(&[Path::new(NO_FILE)]), files);
        let id = setup::answer_within(Duration::from_secs(3), start);
        let id = id.expect("an answer within 3 s");
        assert_eq!(id.and_then(|id| id.file), Some(good.0.clone()));
    }

    #[test]
    fn a_context_is_off_current_unless_the_kubeconfig_starts_with_it() {
        let config = |current: &str| {
            let yaml = format!("apiVersion: v1\nkind: Config\n{current}contexts: []\n");
            Kubeconfig::from_yaml(&yaml).unwrap()
        };
        assert!(!is_off_current(&config("current-context: dev\n"), "dev"));
        assert!(is_off_current(&config("current-context: dev\n"), "prod"));
        assert!(is_off_current(
            &config("current-context: dev\n"),
            "de\u{200b}v"
        ));
        assert!(is_off_current(&config("current-context: ''\n"), "dev"));
        assert!(is_off_current(&config(""), "dev"));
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
    fn a_task_that_panicked_is_told_without_the_text_of_the_panic() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let task = runtime.spawn(async { panic!("token hunter2") });
        let joined: Result<()> = runtime
            .block_on(task)
            .context("could not read the kubeconfig");
        let failure = Failure::from_error(&joined.unwrap_err());
        assert_eq!(failure.text, "k8rs failed during this step");
        assert_eq!(failure.kind, ApiFailure::Other(failure.text.clone()));
    }

    #[test]
    fn an_unsupported_proxy_is_named_without_its_user_and_password() {
        let build = |proxy: &str| {
            let mut config = Config::new("https://127.0.0.1:1".parse().unwrap());
            config.proxy_url = Some(proxy.parse().unwrap());
            Client::try_from(config).err().expect("no proxy support")
        };
        let sentence = "k8rs does not support the configured proxy";
        for (proxy, shown) in [
            ("http://u:s3cret@proxy:1", " http://proxy:1"),
            ("https://u:s3cret@proxy:1/x", " https://proxy:1"),
            ("socks5://u:s3cret@proxy:1", " socks5://proxy:1"),
            ("ftp://u:s3cret@proxy:1", " proxy:1"),
            ("ftp://u:s3cret@[::1]:1", " [::1]:1"),
            ("u:s3cret@proxy:1", " proxy:1"),
            ("http://proxy?t=s3cret", " http://proxy"),
            ("u://s3cret@proxy:1", " proxy:1"),
            // An unescaped `/` or `?` in the password ends the address early.
            ("http://u:s3cret/x@proxy:1", ""),
            ("ftp://u:12?s3cret@proxy:1", ""),
            ("http://u:12/x%40proxy:1", ""),
        ] {
            let expected = format!("{sentence}{shown}");
            let kind = failure::classify(&build(proxy));
            assert_eq!(kind, ApiFailure::Other(expected.clone()), "{proxy}");
            let err = anyhow::Error::new(build(proxy)).context("could not build the API client");
            assert_eq!(error_text(&err), expected, "{proxy}");
            assert_eq!(Failure::from_error(&err).text, expected, "{proxy}");
        }
    }

    #[test]
    fn a_fragment_in_any_proxy_address_is_found() {
        let of = |proxy: &str| {
            let yaml = format!(
                "clusters:\n- name: a\n  cluster: {{server: 'https://a'}}\n\
                 - name: b\n  cluster: {{server: 'https://b', proxy-url: '{proxy}'}}\n"
            );
            let kubeconfig = Kubeconfig::from_yaml(&yaml).unwrap();
            let addresses: Vec<_> = proxy_addresses(&kubeconfig).collect();
            assert_eq!(addresses[0], proxy);
            has_fragment([addresses[0].clone()].into_iter())
        };
        assert!(!of("http://u:12@proxy:1"));
        for cut in [
            "http://u:12#cret@proxy:1",
            "http://u:p@ss#word@proxy:1",
            "http://tok#en@p:1",
        ] {
            assert!(of(cut), "{cut}");
        }
    }

    #[test]
    fn display_server_hides_userinfo_and_control_characters() {
        let show = |url| display_server(url).unwrap();
        assert_eq!(show("https://127.0.0.1:34263/"), "https://127.0.0.1:34263");
        assert_eq!(show("https://user:pa@ss@host:6443/"), "https://host:6443");
        assert_eq!(
            show("https://u:p@host:6443/k8s/x"),
            "https://host:6443/k8s/x"
        );
        assert_eq!(show("host\x1b[2J:6443"), "host[2J:6443");
    }

    #[test]
    fn display_server_refuses_an_address_a_password_may_have_cut() {
        for address in [
            "https://u:s3/cret@host:6443",
            "https://u:s3?cret@host:6443",
            "https://u:12#cret@host:6443",
            "https://u:p@ss/word@host:6443",
            "https://u:12/cret%40host:6443",
            "https://u:s3cret%40host:6443",
            "u:s3/cret@host:6443",
            "https:/u:s3cret@host:6443",
            "u://s3cret@host:6443",
            "https://host/a@b",
        ] {
            assert_eq!(display_server(address), None, "{address}");
        }
    }

    #[test]
    fn display_server_drops_the_query_and_the_fragment_and_keeps_the_path() {
        for (address, shown) in [
            ("https://host/?token=x", "https://host"),
            ("https://host?token=x", "https://host"),
            ("https://host/k8s/x?token=x#y", "https://host/k8s/x"),
            ("https://host:6443#x", "https://host:6443"),
            ("https://u:p@[::1]:6443/", "https://[::1]:6443"),
            ("HTTPS://host:6443", "HTTPS://host:6443"),
        ] {
            assert_eq!(display_server(address).as_deref(), Some(shown));
        }
    }

    // The parsed address has lost what follows a `#`, and with it the sign to hide the rest.
    #[test]
    fn the_server_of_a_context_is_read_as_the_kubeconfig_has_it() {
        let kubeconfig = Kubeconfig::from_yaml(
            "clusters:\n- name: a\n  cluster: {server: 'https://a'}\n\
             - name: b\n  cluster: {server: 'https://u:12#cret@host'}\n\
             contexts:\n- name: x\n  context: {cluster: b}\n\
             - name: gone\n  context: {cluster: c}\n",
        )
        .unwrap();
        assert_eq!(server_of(&kubeconfig, "x"), Some("https://u:12#cret@host"));
        assert_eq!(server_of(&kubeconfig, "gone"), None);
        assert_eq!(server_of(&kubeconfig, "none"), None);
    }

    #[test]
    fn only_a_403_falls_back_to_the_namespace() {
        let status = |code| {
            let status = kube::core::Status::failure("pods is forbidden", "R").with_code(code);
            anyhow!(kube::Error::Api(Box::new(status))).context("list pods")
        };
        assert_eq!(denied(status(403)).unwrap().text, "pods is forbidden");
        assert!(denied(status(401)).is_err());
        assert!(denied(anyhow!("boom")).is_err());
    }

    // Answers one request per connection; the pods of `lab` come in two pages.
    fn answer(path: &str, denied: &[&str]) -> (u16, String) {
        let pod = |name: &str, phase: &str| {
            format!(r#"{{"metadata":{{"name":"{name}"}},"status":{{"phase":"{phase}"}}}}"#)
        };
        let list = |items: &str, next: &str| {
            format!(r#"{{"metadata":{{"continue":"{next}"}},"items":[{items}]}}"#)
        };
        let bare = path.split('?').next().unwrap_or_default();
        if denied.contains(&bare) {
            let denied = r#"{"kind":"Status","status":"Failure","message":"no","reason":"Forbidden","code":403}"#;
            return (403, denied.into());
        }
        let body = match bare {
            "/version" => r#"{"major":"1","minor":"37","gitVersion":"v1.37.0","gitCommit":"",
                "gitTreeState":"","buildDate":"","goVersion":"","compiler":"","platform":""}"#
                .into(),
            "/api/v1/nodes" => list(
                r#"{"metadata":{"name":"n"},"status":{"conditions":[{"type":"Ready","status":"True"}]}}"#,
                "",
            ),
            "/api/v1/pods" => list(&pod("all", "Running"), ""),
            "/api/v1/namespaces/lab/pods" if path.contains("continue=") => {
                list(&pod("a", "Pending"), "")
            }
            "/api/v1/namespaces/lab/pods" => list(&pod("b", "Running"), "next"),
            "/api/v1/namespaces" => list(
                r#"{"metadata":{"name":"shop"}},{"metadata":{"name":"lab"}}"#,
                "",
            ),
            _ => r#"{"metadata":{"name":"kube-system"}}"#.into(),
        };
        (200, body)
    }

    fn serve(listener: &TcpListener, denied: &[&str], paths: &Sender<String>) {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let head: Vec<String> = lines
                .map_while(Result::ok)
                .take_while(|l| !l.is_empty())
                .collect();
            let Some(path) = head.first().and_then(|l| l.split(' ').nth(1)) else {
                continue;
            };
            let (code, body) = answer(path, denied);
            paths.send(path.to_owned()).unwrap();
            let len = body.len();
            let _ = write!(
                stream,
                "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\n\
                 content-length: {len}\r\nconnection: close\r\n\r\n{body}"
            );
        }
    }

    // Loads from a local stub API server; the second value is every pod and node LIST it was sent.
    fn load_from_stub(denied: &'static [&'static str]) -> (Loaded, Vec<String>) {
        let (loaded, lists) = try_load_from_stub(denied);
        (loaded.unwrap(), lists)
    }

    pub(crate) fn try_load_from_stub(
        denied: &'static [&'static str],
    ) -> (Result<Loaded>, Vec<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = channel();
        std::thread::spawn(move || serve(&listener, denied, &tx));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let loaded = runtime.block_on(async {
            let client = Client::try_from(Config::new(url.parse().unwrap())).unwrap();
            let cluster = Cluster {
                watch_client: client.clone(),
                shell_client: client.clone(),
                client,
                context: "stub".into(),
                server: url,
                namespace: "lab".into(),
                certs: Vec::new(),
                name_clash: false,
                off_current: false,
                login: None,
                refused: AtomicBool::new(false),
            };
            load(&cluster).await
        });
        let is_counted = |p: &String| p.contains("/pods") || p.contains("/nodes");
        let mut lists: Vec<String> = rx.try_iter().filter(is_counted).collect();
        lists.sort();
        (loaded, lists)
    }

    #[test]
    fn a_load_lists_pods_and_nodes_once_for_the_rows_and_the_counts() {
        let (loaded, lists) = load_from_stub(&[]);
        assert_eq!(lists.len(), 2, "{lists:?}");
        assert_eq!((loaded.nodes.len(), loaded.pods.len()), (1, 1));
        let counts = &loaded.overview.counts;
        assert_eq!((counts.nodes_ready, counts.nodes_total), (1, 1));
        assert_eq!((counts.pods.running, counts.pods.total()), (1, 1));
        assert_eq!(loaded.fallback, None);
    }

    // What a second read of /version gives when the server sends `reply`, or never answers.
    fn version_from(reply: Option<&'static str>, limit: Duration) -> Option<String> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let sent = lines.map_while(Result::ok).take_while(|l| !l.is_empty());
            assert!(sent.count() > 0);
            match reply {
                Some(text) => write!(stream, "{text}").unwrap(),
                None => std::thread::sleep(Duration::from_secs(60)),
            }
        });
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let client = Client::try_from(Config::new(url.parse().unwrap())).unwrap();
            read_version_again(&client, limit).await
        })
    }

    #[test]
    fn a_second_version_read_gives_nothing_when_it_fails_or_takes_too_long() {
        const OK: &str = "HTTP/1.1 200 X\r\nconnection: close\r\n\r\n{\"major\":\"1\",\
            \"minor\":\"38\",\"gitVersion\":\"v1.38.0\\u001b\",\"gitCommit\":\"\",\
            \"gitTreeState\":\"\",\"buildDate\":\"\",\"goVersion\":\"\",\"compiler\":\"\",\
            \"platform\":\"\"}";
        const DENIED: &str = "HTTP/1.1 403 X\r\nconnection: close\r\n\r\n{}";
        let read = |reply| version_from(reply, Duration::from_secs(20));
        assert_eq!(read(Some(OK)).as_deref(), Some("v1.38.0"));
        assert_eq!(read(Some(DENIED)), None);
        let started = std::time::Instant::now();
        assert_eq!(version_from(None, Duration::from_millis(200)), None);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_second_namespace_read_gives_the_names_or_nothing() {
        let read = |denied: &'static [&'static str]| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let (tx, _rx) = channel();
            std::thread::spawn(move || serve(&listener, denied, &tx));
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async {
                let client = Client::try_from(Config::new(url.parse().unwrap())).unwrap();
                read_namespaces_again(&client, Duration::from_secs(20)).await
            })
        };
        assert_eq!(read(&[]), Some(vec!["lab".into(), "shop".into()]));
        assert_eq!(read(&["/api/v1/namespaces"]), None);
    }

    #[test]
    fn a_denied_pod_list_takes_the_rows_and_the_counts_from_every_page_of_the_namespace() {
        let (loaded, lists) = load_from_stub(&["/api/v1/pods"]);
        let lab = lists.iter().filter(|p| p.contains("/namespaces/lab/pods"));
        assert_eq!((lab.count(), lists.len()), (2, 4), "{lists:?}");
        let names: Vec<&str> = loaded.pods.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
        let pods = loaded.overview.counts.pods;
        assert_eq!((pods.running, pods.pending, pods.total()), (1, 1, 2));
        assert_eq!(loaded.overview.counts.nodes_total, 1);
        assert_eq!(loaded.fallback.unwrap().namespace, "lab");
    }

    #[test]
    fn a_user_of_one_namespace_gets_its_pods_and_no_nodes() {
        let denied = &["/api/v1/nodes", "/api/v1/pods", "/api/v1/namespaces"];
        let (loaded, _) = load_from_stub(denied);
        assert_eq!((loaded.nodes.len(), loaded.pods.len()), (0, 2));
        assert_eq!(loaded.fallback.unwrap().namespace, "lab");
        assert_eq!(loaded.nodes_denied.unwrap().kind, ApiFailure::Denied);
        assert_eq!(loaded.overview.namespaces, Err(ApiFailure::Denied));
    }

    #[test]
    fn pods_denied_in_the_namespace_too_name_the_one_that_was_tried() {
        let failure = |denied| {
            let err = try_load_from_stub(denied).0.err().unwrap();
            Failure::from_error(&err)
        };
        let both = failure(&["/api/v1/pods", "/api/v1/namespaces/lab/pods"]);
        assert_eq!(both.kind, ApiFailure::DeniedIn("lab".into()));
        assert_eq!(both.text, "no");
        assert!(!both.kind.retries_on_its_own());
        assert_eq!(failure(&["/version"]).kind, ApiFailure::Denied);
    }

    #[test]
    fn hide_in_message_hides_only_what_follows_the_question_mark_of_an_address() {
        let hook = "HTTP lifecycle hook (/x?…) for Container \"c\" in Pod \"p\" failed - error: ";
        for (raw, shown) in [
            (
                r#"Get "http://a:81/h?t=S": dial tcp"#,
                r#"Get "http://a:81/h?…": dial tcp"#,
            ),
            (
                r#"Get "http://a/h": is it up? no"#,
                r#"Get "http://a/h": is it up? no"#,
            ),
            ("what? no address", "what? no address"),
            ("see http://a/h?t=S now", "see http://a/h?… now"),
            (
                r#"Get "http://a/?t=S": then "https://b/?u=S?v=S" x"#,
                r#"Get "http://a/?…": then "https://b/?…" x"#,
            ),
            (
                r#"Get "http://a/?t=S S) \"S": eof"#,
                r#"Get "http://a/?…": eof"#,
            ),
            (
                r#"m: "Get \"http://a/?t=S\": eof""#,
                r#"m: "Get \"http://a/?…\": eof""#,
            ),
            (r#"Get "http://a/?t=S S"#, r#"Get "http://a/?…"#),
            (&hook.replace('…', "t=S)S"), hook),
            ("HTTP lifecycle hook (/x?t=S S", "HTTP lifecycle hook (/x?…"),
            (&hook.replace('…', "t=a) for Container S"), hook),
            ("HTTPS://a/x?t=S failed", "HTTPS://a/x?… failed"),
            (
                r#"Get "http://a/x%25z%3Ft=S": eof"#,
                r#"Get "http://a/x%25z%3F…": eof"#,
            ),
            (
                r#"failed to parse Location header "/l%zz?t=S": parse "/l%zz?t=S": bad"#,
                r#"failed to parse Location header "/l%zz?…": parse "/l%zz?…": bad"#,
            ),
            ("", ""),
        ] {
            assert_eq!(hide_in_message(raw, "…"), shown);
            assert_eq!(hide_in_message(shown, "…"), shown, "run twice");
        }
    }

    #[test]
    fn hide_in_message_hides_the_command_the_kubelet_repeats() {
        for (raw, shown) in [
            (
                r#"Exec lifecycle hook ([sh -c exit 3 # S]) for Container "c" in Pod "p" failed - error: command 'sh -c 'exit' 3 # S' exited with 3: , message: """#,
                r#"Exec lifecycle hook ([…]) for Container "c" in Pod "p" failed - error: command '…' exited with 3: , message: """#,
            ),
            (
                r#"init: exec: "prog --password=S": executable file not found in $PATH"#,
                r#"init: exec: "…": executable file not found in $PATH"#,
            ),
            (
                r#"exec: "/a b=S": stat /a b=S: no such file or directory"#,
                r#"exec: "…": stat …: no such file or directory"#,
            ),
            (
                r#"exec: "/a \"q\" S": stat /a "q" S: no such file or directory"#,
                r#"exec: "…": stat …"#,
            ),
            (
                r#"caused "exec: \"/a S\": stat /a S: no such file""#,
                r#"caused "exec: \"…\": stat …: no such file""#,
            ),
            (
                r#"failed: command timed out: "sh -c # '\"S" timed out after 1s"#,
                r#"failed: command timed out: "…" timed out after 1s"#,
            ),
            (
                r#"error: command "sh -c S" timed out"#,
                r#"error: command "…" timed out"#,
            ),
            (
                "crun: executable file `a S` not found in $PATH",
                "crun: executable file `…` not found in $PATH",
            ),
            (
                r#"exec: "curl http://a/?t=S": x; Get "http://a/?t=S": eof"#,
                r#"exec: "…": x; Get "http://a/?…": eof"#,
            ),
            (
                "command 'sh -c echo 'a' exited with 1: S' exited with 3: ",
                "command '…' exited with 3: ",
            ),
            (
                "Exec lifecycle hook ([a]) for Container S]) for Container \"c\"",
                "Exec lifecycle hook ([…]) for Container \"c\"",
            ),
            (
                "executable file `a` not found S` not found in $PATH",
                "executable file `…` not found in $PATH",
            ),
            (
                r#"exec: "a\\": x; exec: "b S": y"#,
                r#"exec: "…": x; exec: "…": y"#,
            ),
            (
                r#"exec: "/a \"b S\\": stat /a "b S\: no such file"#,
                r#"exec: "…": stat …"#,
            ),
            (
                r#"m: "exec: \"a \\\"q\\\" S\\\\\": x; exec: \"b S\": y""#,
                r#"m: "exec: \"…\": x; exec: \"…\": y""#,
            ),
            (
                r#"error finding executable "a S" in PATH [/bin]: no such file"#,
                r#"error finding executable "…" in PATH [/bin]: no such file"#,
            ),
            (r#"Command "a S" timed out"#, r#"Command "…" timed out"#),
            ("Exec lifecycle hook ([a S", "Exec lifecycle hook ([…"),
            (
                r#"HTTP lifecycle hook (/a) for Container "x", Exec lifecycle hook ([S]) for Container "y""#,
                r#"HTTP lifecycle hook (/a) for Container "x", Exec lifecycle hook ([…]) for Container "y""#,
            ),
            (
                r#"Exec lifecycle hook ([x ]) for Container S]) for Container "c" in Pod "p" failed - error: command 'x ]) for Container S' exited with 3: "#,
                r#"Exec lifecycle hook ([…]) for Container "c" in Pod "p" failed - error: command '…' exited with 3: "#,
            ),
            (
                r#"HTTP lifecycle hook (/x?t=a) for Container S) for Container "c" in Pod "p" failed - error: Get "http://1.2.3.4/x?t=a) for Container S": eof"#,
                r#"HTTP lifecycle hook (/x?…) for Container "c" in Pod "p" failed - error: Get "http://1.2.3.4/x?…": eof"#,
            ),
            (
                r#"HTTP lifecycle hook (/x?t=a) for Container "c" in Pod "p" failed - error: Get "http://a/l?u=x) for Container S": eof"#,
                r#"HTTP lifecycle hook (/x?…) for Container "c" in Pod "p" failed - error: Get "http://a/l?…": eof"#,
            ),
            (
                r#"HTTP lifecycle hook (/a) for Container b?t=S) for Container "c" in Pod "p""#,
                r#"HTTP lifecycle hook (/a) for Container b?…) for Container "c" in Pod "p""#,
            ),
            (
                r#"["a" with E: "HTTP lifecycle hook (/h) for Container \"a\" failed", "b" with E: "Exec lifecycle hook ([S]) for Container \"b\" failed"]"#,
                r#"["a" with E: "HTTP lifecycle hook (/h) for Container \"a\" failed", "b" with E: "Exec lifecycle hook ([…]) for Container \"b\" failed"]"#,
            ),
            (
                r#"["a" with E: "HTTP lifecycle hook (/h) for Container \"a\" failed", "b" with E: "exec: \"p S\": executable file not found"]"#,
                r#"["a" with E: "HTTP lifecycle hook (/h) for Container \"a\" failed", "b" with E: "exec: \"…\": executable file not found"]"#,
            ),
            (
                r#"with E: "HTTP lifecycle hook (/x?t=a) for Container S) for Container \"a\" failed - error: Get \"http://a/x?t=a) for Container S\": eof""#,
                r#"with E: "HTTP lifecycle hook (/x?…) for Container \"a\" failed - error: Get \"http://a/x?…\": eof""#,
            ),
            ("error: command 'a' S", "error: command '…"),
            (r#"exec: "a S"#, r#"exec: "…"#),
        ] {
            assert_eq!(hide_in_message(raw, "…"), shown);
            assert_eq!(hide_in_message(shown, "…"), shown, "run twice");
        }
    }

    // As mount-utils, csi-driver-nfs and ceph-csi write them; they mask only what they know.
    #[test]
    fn hide_in_message_hides_the_mount_options_a_storage_driver_repeats() {
        for (raw, shown) in [
            (
                "mount failed: exit status 32\nMounting command: mount\nMounting arguments: -t cifs -o password=S,<masked> //a/b /c\nOutput: mount error(13): Permission denied",
                "mount failed: exit status 32\nMounting command: mount\nMounting arguments: …\nOutput: mount error(13): Permission denied",
            ),
            (
                "mount failed to start: x\nMounting command: mount\nMounting arguments: -t nfs -o a=S b:/ /c",
                "mount failed to start: x\nMounting command: mount\nMounting arguments: …",
            ),
            (
                "an error (exit status 1) occurred while running ceph-fuse args: [/m -m [::1]:6789 --keyfile=***stripped*** -o secret=S] stderr: mount failed",
                "an error (exit status 1) occurred while running ceph-fuse args: […] stderr: mount failed",
            ),
            (
                "an error (exit status 32) and stderror (bad) occurred while running mount args: [-o a=S]",
                "an error (exit status 32) and stderror (bad) occurred while running mount args: […",
            ),
            (
                "running ceph-fuse args: [/m -m [::1]:6789 -o secret=S",
                "running ceph-fuse args: […",
            ),
            (
                "running ceph-fuse args: [/m -o a=S] stderr: ceph-fuse[12]: mount failed",
                "running ceph-fuse args: […] stderr: ceph-fuse[12]: mount failed",
            ),
            (
                "running rbd args: [map -m [::1]:6789 -o a=S], rbd error output: rbd[1]: no such image",
                "running rbd args: […], rbd error output: rbd[1]: no such image",
            ),
            (
                "running rbd-nbd args: [map --a=S], rbd error output: timed out",
                "running rbd-nbd args: […], rbd error output: timed out",
            ),
            (
                "error running cryptsetup args: [open /dev/a S]: exit status 1; stderr: no key",
                "error running cryptsetup args: […]: exit status 1; stderr: no key",
            ),
        ] {
            assert_eq!(hide_in_message(raw, "…"), shown);
            assert_eq!(hide_in_message(shown, "…"), shown, "run twice");
        }
    }

    #[test]
    fn hide_in_message_hides_the_user_and_password_of_an_address() {
        for (raw, shown) in [
            (
                "mount https://admin:made-up@nas.example/share failed",
                "mount https://…@nas.example/share failed",
            ),
            (
                r#"Get "https://admin:made-up@nas.example:8443/x?t=made-up": eof"#,
                r#"Get "https://…@nas.example:8443/x?…": eof"#,
            ),
            (
                r#"m: "Get \"https://made-up@nas.example/x\": eof""#,
                r#"m: "Get \"https://…@nas.example/x\": eof""#,
            ),
            (
                r#"dial "amqp://admin:made-up@mq.example:5672/": refused"#,
                r#"dial "amqp://…@mq.example:5672/": refused"#,
            ),
            (
                r#"parse "postgres+tls://admin:made-up@db.example:x/": invalid port ":x" after host"#,
                r#"parse "postgres+tls://…@db.example:x/": invalid port "…" after host"#,
            ),
            // Go repeats what it took for the port or an escape.
            (
                r#"parse "https://a:made-up/x@nas.example": invalid port ":made-up" after host"#,
                r#"parse "https://…@nas.example": invalid port "…" after host"#,
            ),
            (
                r#"parse "https://a:p%ma@nas.example": invalid URL escape "%ma""#,
                r#"parse "https://…@nas.example": invalid URL escape "…""#,
            ),
            (
                r#"parse "admin:made-up@nas.example": first path segment in URL cannot contain colon"#,
                r#"parse "…@nas.example": first path segment in URL cannot contain colon"#,
            ),
            // A password with a character that should have been escaped.
            ("https://a:made/up@nas.example/x", "https://…@nas.example/x"),
            ("https://a:made#up@nas.example/x", "https://…@nas.example/x"),
            ("https://a:made@up@nas.example/x", "https://…@nas.example/x"),
            (
                "https://a:made@u/p@nas.example/x",
                "https://…@nas.example/x",
            ),
            ("https://a:made?up@nas.example/x end", "https://… end"),
            // One that looks like a port.
            (
                "https://a:12/made-up@nas.example/x",
                "https://…@nas.example/x",
            ),
            (
                "https://a:12#made-up@nas.example/x",
                "https://…@nas.example/x",
            ),
            (
                "https://a:/made-up@nas.example/x",
                "https://…@nas.example/x",
            ),
            ("https://a:?made-up@nas.example/x end", "https://… end"),
            ("https://a:12?made-up@nas.example/x", "https://a:12?…"),
            // One with a space, and one that its sender cut.
            (
                "at https://a:made up@nas.example/x no",
                "at https://…@nas.example/x no",
            ),
            (
                r#"Get "https://a:made up@nas.example/x": no"#,
                r#"Get "https://…@nas.example/x": no"#,
            ),
            (
                "clone failed: https://admin:made-up",
                "clone failed: https://…",
            ),
            // A command in the same quotes.
            (
                r#"failed "containerd://4f2a: exec: \"sh made-up\": not found""#,
                r#"failed "containerd://4f2a: exec: \"…\": not found""#,
            ),
            ("https://a:made-up@nas.example/x?m=a@b end", "https://… end"),
            (
                "https://proxy.example/https://a:made-up@nas.example/x",
                "https://…@nas.example/x",
            ),
        ] {
            assert_eq!(hide_in_message(raw, "…"), shown);
            assert_eq!(hide_in_message(shown, "…"), shown, "run twice");
        }
    }

    #[test]
    fn hide_in_message_leaves_an_at_sign_that_ends_no_password() {
        for (raw, shown) in [
            (
                "https://npm.example/@scope/pkg said no",
                "https://npm.example/@scope/pkg said no",
            ),
            (
                "http://10.0.0.1:81/h?mail=a@b no",
                "http://10.0.0.1:81/h?… no",
            ),
            ("http://[::1]/h?mail=a@b no", "http://[::1]/h?… no"),
            (
                "containerd://4f2a and nginx@sha256:12",
                "containerd://4f2a and nginx@sha256:12",
            ),
            (":// a@b", ":// a@b"),
            ("http://a:81: refused, a@b", "http://a:81: refused, a@b"),
            ("(http://a.example:81), a@b", "(http://a.example:81), a@b"),
            ("http://[fd00::1]: refused", "http://[fd00::1]: refused"),
            (
                "`http://a:81` {http://a:81} <http://a:81>",
                "`http://a:81` {http://a:81} <http://a:81>",
            ),
            (
                r#"parse "/l%zz y?t=made-up": bad"#,
                r#"parse "/l%zz y?…": bad"#,
            ),
            (
                r#"parse "http://a:x/b": bad"#,
                r#"parse "http://a:x/b": bad"#,
            ),
            (
                "https://id.example#jane@corp.example",
                "https://id.example#jane@corp.example",
            ),
        ] {
            assert_eq!(hide_in_message(raw, "…"), shown);
        }
    }

    // As hcsshim v0.8 writes it for a container that did not start on Windows.
    #[test]
    fn hide_in_message_hides_the_command_and_environment_windows_repeats() {
        for (raw, shown) in [
            (
                r#"container c encountered an error during CreateProcess: failure in a Windows system call: Unspecified error (0x80004005) extra info: {"CommandArgs":["cmd.exe","made-up"],"Environment":{"A":"made-up}"},"ConsoleSize":[0,0]} module=libcontainerd"#,
                "container c encountered an error during CreateProcess: failure in a Windows system call: Unspecified error (0x80004005) extra info: {…",
            ),
            (
                "CreateProcess c: failed\n(extra info: {\"CommandLine\":\"made-up\",\"Environment\":{}})",
                "CreateProcess c: failed\n(extra info: {…",
            ),
            (
                r#"failed extra info: {"CommandLine":"echo ${A}","Environment":{"A":"made-up"#,
                "failed extra info: {…",
            ),
        ] {
            assert_eq!(hide_in_message(raw, "…"), shown);
            assert_eq!(hide_in_message(shown, "…"), shown, "run twice");
        }
    }

    #[test]
    fn hide_in_message_leaves_a_message_without_a_command_or_a_query() {
        for text in [
            r#"failed to start exec "391c9c4c": OCI runtime exec failed"#,
            "back-off 5m0s restarting failed container=c pod=exec-args_lab(9891845c)",
            "the command was refused: exec: format error",
            "stat /etc/x: no such file or directory",
        ] {
            assert_eq!(hide_in_message(text, "…"), text);
        }
    }

    // Two sizes are compared because a fixed limit fails on a busy machine. 16 times the items take
    // about 16 times as long when linear and 256 when quadratic. The limit is 4 times from both: on
    // a busy machine each size can have its fastest run on another kind of core, 2.6 times slower.
    // The sizes take turns, so a busy moment slows both, and a noisy result gets more rounds.
    // The small one runs 16 times, so both are interrupted as often when the cores are shared.
    pub(crate) fn assert_linear<T>(build: impl Fn(usize) -> T, run: impl Fn(&T)) {
        const GROWTH: u32 = 16;
        let time = |object, times| {
            let start = std::time::Instant::now();
            (0..times).for_each(|_| run(object));
            start.elapsed() / times
        };
        let objects = (build(625), build(10_000));
        assert_linear_times(|| (time(&objects.0, GROWTH), time(&objects.1, 1)));
    }

    fn assert_linear_times(mut round: impl FnMut() -> (Duration, Duration)) {
        let (mut small, mut large) = round();
        for n in 2..=10 {
            let times = round();
            small = small.min(times.0);
            large = large.min(times.1);
            if n >= 3 && large < small * 64 {
                return;
            }
        }
        panic!("{small:?} grew to {large:?}");
    }

    // Linear, 2.3 µs an item on the fast core and 6.1 µs on the slow one.
    #[test]
    fn assert_linear_accepts_a_large_run_that_only_had_a_slow_core() {
        assert_linear_times(|| (Duration::from_micros(1_462), Duration::from_micros(60_965)));
    }

    // 256 times, but the small run only had the slow core.
    #[test]
    #[should_panic(expected = "grew to")]
    fn assert_linear_refuses_quadratic_time() {
        assert_linear_times(|| (Duration::from_micros(2_600), Duration::from_micros(256_000)));
    }

    #[test]
    fn hide_in_message_hides_a_value_the_api_server_refuses() {
        let web = r#"Deployment.apps "web" is invalid: "#;
        for (raw, shown) in [
            (
                r#"[spec.selector: Invalid value: {"matchLabels":{"app":"}: x"}}: field is immutable, spec.a: Required value]"#,
                "[spec.selector: Invalid value: …: field is immutable, spec.a: Required value]",
            ),
            (
                r#"spec.template: Invalid value: {"env":[{"name":"A","value":"made-up"}]}: field is immutable"#,
                "spec.template: Invalid value: …: field is immutable",
            ),
            (
                r#"spec.a: Unsupported value: ["made-up"]: supported values: "x""#,
                r#"spec.a: Unsupported value: …: supported values: "x""#,
            ),
            // Go's own form, of an older server; it has no end that can be told.
            (
                r#"spec.template: Invalid value: core.PodTemplateSpec{Env:"made-up"}: field is immutable"#,
                "spec.template: Invalid value: …",
            ),
            (
                r#"spec.template: Invalid value: {\"env\":\"made-up\"}: field is immutable"#,
                "spec.template: Invalid value: …",
            ),
            (
                r#"spec.containers[0].env[1].value: Invalid value: "made \"up": must be x"#,
                "spec.containers[0].env[1].value: Invalid value: …: must be x",
            ),
            (
                r#"[spec.containers[0].command[2]: Invalid value: "made-up": no, spec.containers[0].args: Duplicate value: "made-up"]"#,
                "[spec.containers[0].command[2]: Invalid value: …: no, spec.containers[0].args: Duplicate value: …]",
            ),
            (
                r#"spec.c[0].livenessProbe.httpGet.httpHeaders[0].value: Invalid value: "made-up"#,
                "spec.c[0].livenessProbe.httpGet.httpHeaders[0].value: Invalid value: …",
            ),
            // What helps and hides nothing.
            (
                r#"spec.p[0].containerPort: Invalid value: 99999: must be between 1 and 65535, inclusive"#,
                "spec.p[0].containerPort: Invalid value: 99999: must be between 1 and 65535, inclusive",
            ),
            (
                r#"spec.restartPolicy: Unsupported value: "Alwys": supported values: "Always""#,
                r#"spec.restartPolicy: Unsupported value: "Alwys": supported values: "Always""#,
            ),
        ] {
            let (raw, shown) = (format!("{web}{raw}"), format!("{web}{shown}"));
            assert_eq!(hide_in_message(&raw, "…"), shown);
            assert_eq!(hide_in_message(&shown, "…"), shown, "run twice");
        }
    }

    #[test]
    fn hide_in_message_reads_a_huge_message_with_refused_values_once() {
        for part in [
            "a: Invalid value: {\"a\":1}: ",
            "args: Invalid value: \"",
            "a: Invalid value: \"a\\\\",
        ] {
            assert_linear(|n| part.repeat(n), |text| drop(hide_in_message(text, "…")));
        }
    }

    #[test]
    fn hide_in_message_reads_a_huge_message_once() {
        let stat = "exec: \"…\": stat …: ";
        let hook = "HTTP lifecycle hook (/a) for Container \"x\", ";
        for part in [
            "http:// ",
            "h",
            "\"http://a\" \\",
            "exec: ",
            stat,
            hook,
            "mounting ",
            "a://b ",
            "://",
            "a:b@",
        ] {
            let build = |size| part.repeat(size * 25 / part.len());
            assert_linear(build, |text| assert_eq!(&hide_in_message(text, "…"), text));
        }
    }

    #[test]
    fn strip_control_drops_escape_and_newline() {
        assert_eq!(strip_control("a\x1b[31mb\nc\td"), "a[31mbcd");
    }

    #[test]
    fn strip_control_leaves_no_emoji_ratatui_draws_off_by_a_cell() {
        assert_eq!(strip_control("⚠\u{fe0f} 1\u{fe0f}\u{20e3}"), "⚠ 1\u{20e3}");
        assert_eq!(strip_control("❤\u{fe0f}\u{200d}🔥"), "❤🔥");
        assert_eq!(strip_control("🤷\u{200d}♂\u{fe0f}"), "🤷♂");
        assert_eq!(strip_control("🏳\u{fe0f}\u{200d}⚧\u{fe0f}x"), "🏳⚧x");
        let family = "👨\u{200d}👩\u{200d}👧";
        assert_eq!(strip_control(family), family);
    }

    // Cells as tmux 3.8a and kitty draw them.
    #[test]
    fn strip_control_leaves_text_as_wide_as_terminals_draw_it() {
        for (raw, drawn, cells) in [
            ("ｶ\u{ff9e}", "ｶ\u{3099}", 1),
            ("ﾊ\u{ff9f}", "ﾊ\u{309a}", 1),
            ("\u{ff9e}x", "\u{309b}x", 3),
            ("( \u{ff9f}Д\u{ff9f})", "( \u{309c}Д\u{309a})", 6),
            ("❤\u{200d}🔥", "❤🔥", 3),
            ("🤷\u{200d}♂", "🤷♂", 3),
            ("🏳\u{200d}⚧", "🏳⚧", 2),
            ("👁\u{200d}🗨", "👁🗨", 2),
            ("👩\u{200d}❤\u{200d}💋\u{200d}👨", "👩❤💋👨", 7),
            ("❤\u{fe0f}\u{200d}♂\u{fe0f}", "❤♂", 2),
            ("🅰\u{200d}🔥", "🅰🔥", 3),
            ("a\u{200d}❤\u{fe0f}b", "a❤b", 3),
            ("🔥\u{200d}a", "🔥a", 3),
            ("🕵\u{fe0f}\u{200d}♂\u{fe0f}", "🕵\u{200d}♂", 2),
            ("✌\u{fe0f} 🕵x", "□ □x", 4),
            ("☝⛹✌✍🏋🏌🕴🕵🖐", "□□□□□□□□□", 9),
            ("🛙🟚🪋🪌🪍🫌🫝🫫🫹🫺", "□□□□□□□□□□", 10),
            ("🫹🏽\u{200d}♂", "□♂", 2),
            ("✌🏽x", "□x", 2),
            ("⛹🏽\u{200d}♂", "⛹\u{200d}♂", 2),
            ("🕵\u{200d}🔥", "□🔥", 3),
            ("❤\u{200d}🕵🏽", "❤□", 2),
            ("👍🏽", "👍", 2),
            ("👆🏻👆🏼👆🏽👆🏾👆🏿", "👆👆👆👆👆", 10),
            ("👩🏽\u{200d}💻", "👩\u{200d}💻", 2),
            ("🫱🏻\u{200d}🫲🏿", "🫱\u{200d}🫲", 2),
        ] {
            let shown = strip_control(raw);
            assert_eq!(shown, drawn);
            assert_eq!(strip_control(&shown), drawn);
            let span = Span::raw(&shown);
            let wide = span.styled_graphemes(span.style);
            assert_eq!(wide.map(|g| g.symbol.cell_width()).sum::<u16>(), cells);
        }
    }

    #[test]
    fn a_cut_inside_a_joined_emoji_leaves_no_half_of_it() {
        let detective = "🕵\u{200d}♂";
        for chars in [1, 2] {
            let text = format!("{}{detective}", "a".repeat(MAX_ERROR_CHARS - chars));
            let kept = "a".repeat(MAX_ERROR_CHARS - chars);
            assert_eq!(bounded(&text), format!("{kept}□"));
            let shown = crate::ui::fit_text(&format!("ab{detective}cd"), 3 + chars);
            assert_eq!(shown, "ab□…");
        }
        let kept = "a".repeat(LOG_LINE_MAX - 7);
        assert_eq!(cut_line(&format!("{kept}{detective}")), format!("{kept}□…"));
    }

    #[test]
    fn strip_control_keeps_joiners_between_letters() {
        let text = "न\u{94d}\u{200d}त\u{94d}\u{200d}र";
        assert_eq!(strip_control(text), text);
    }

    #[test]
    fn cleaning_twice_gives_the_same_as_cleaning_once() {
        for (raw, shown) in [
            ("가\u{200d}\u{11a8}\u{200d}a", "가\u{11a8}a"),
            (
                "가\u{200d}\u{11a8}\u{200d}\u{11a8}\u{200d}a",
                "가\u{11a8}\u{11a8}a",
            ),
            ("\u{600}\u{200d}👩\u{200d}💻", "\u{600}👩💻"),
            ("가\u{200d}👩\u{200d}💻", "가👩\u{200d}💻"),
            ("가\u{200d}é\u{200d}b", "가é\u{200d}b"),
            ("👨\u{200d}👩\u{200d}👧", "👨\u{200d}👩\u{200d}👧"),
            ("🕵\u{fe0f}\u{200d}♂\u{fe0f}", "🕵\u{200d}♂"),
            ("न\u{94d}\u{200d}त", "न\u{94d}\u{200d}त"),
            ("می\u{200c}خواهم", "می\u{200c}خواهم"),
            ("web\u{202e}gnp\u{200f}", "webgnp"),
            ("a\x1b[31mb\x1b[0m", "a[31mb[0m"),
            ("web-7d4b9c", "web-7d4b9c"),
            ("", ""),
        ] {
            let once = strip_control(raw);
            assert_eq!(strip_control(&once), once, "twice: {raw:?}");
            assert_eq!(bounded(raw), cut_text(raw), "cut or not: {raw:?}");
            assert_eq!(once, shown, "{raw:?}");
        }
    }

    // Every text of up to four of these, which join, break up or grow the part before them.
    #[test]
    fn cleaning_twice_gives_the_same_for_every_short_text() {
        let letters = [
            "a",
            "é",
            "가",
            "\u{11a8}",
            "\u{600}",
            "🇩",
            "👩",
            "💻",
            "🕵",
            "\u{200d}",
            "\u{200c}",
            "\u{301}",
            "\u{13430}",
        ];
        let longer = |texts: &[String]| -> Vec<String> {
            let more = |t: &String| letters.map(|c| format!("{t}{c}"));
            texts.iter().flat_map(more).collect()
        };
        let mut texts = vec![String::new()];
        for _ in 0..4 {
            texts = longer(&texts);
            let cleaned = texts.iter().map(|t| (t, strip_control(t)));
            let changed: Vec<_> = cleaned
                .filter(|(_, once)| &strip_control(once) != once)
                .collect();
            assert!(changed.is_empty(), "{}: {:?}", changed.len(), changed[0]);
        }
    }

    #[test]
    fn cleaning_parts_that_grow_together_takes_time_in_line_with_their_number() {
        let build = |n| format!("가{}a", "\u{200d}\u{11a8}".repeat(n));
        assert_linear(build, |text| drop(strip_control(text)));
    }

    #[test]
    fn strip_control_drops_what_reorders_breaks_or_hides_in_text() {
        assert_eq!(strip_control("web\u{202e}gnp"), "webgnp");
        assert_eq!(strip_control("web\u{2028}api"), "webapi");
        for c in [
            '\u{ad}',
            '\u{61c}',
            '\u{180e}',
            '\u{200b}',
            '\u{200e}',
            '\u{200f}',
            '\u{2029}',
            '\u{202a}',
            '\u{2060}',
            '\u{2066}',
            '\u{2069}',
            '\u{206f}',
            '\u{feff}',
            '\u{fff9}',
            '\u{e0001}',
            '\u{e007f}',
            '\u{34f}',
            '\u{fe00}',
            '\u{fe0e}',
            '\u{e0100}',
            '\u{e01ef}',
            '\u{200c}',
            '\u{200d}',
        ] {
            assert_eq!(strip_control(&format!("a{c}b")), "ab", "{c:?}");
        }
        assert_eq!(strip_control("a\u{200c}b \u{200c}c"), "ab c");
        let persian = "می\u{200c}خواهم";
        assert_eq!(strip_control(persian), persian);
        assert_eq!(strip_control("a – b… ─ é"), "a – b… ─ é");
    }

    // Default_Ignorable_Code_Point of Unicode 17, without the joiners and the Hangul fillers.
    #[test]
    fn strip_control_drops_what_unicode_says_is_not_seen() {
        let unseen = [
            '\u{ad}'..='\u{ad}',
            '\u{34f}'..='\u{34f}',
            '\u{61c}'..='\u{61c}',
            '\u{17b4}'..='\u{17b5}',
            '\u{180b}'..='\u{180f}',
            '\u{200b}'..='\u{200b}',
            '\u{200e}'..='\u{200f}',
            '\u{202a}'..='\u{202e}',
            '\u{2060}'..='\u{206f}',
            '\u{fe00}'..='\u{fe0f}',
            '\u{feff}'..='\u{feff}',
            '\u{fff0}'..='\u{fff8}',
            '\u{1bca0}'..='\u{1bca3}',
            '\u{1d173}'..='\u{1d17a}',
            '\u{e0000}'..='\u{e0fff}',
        ];
        let kept: Vec<char> = unseen
            .into_iter()
            .flatten()
            .filter(|c| strip_control(&format!("good{c}")) != "good")
            .collect();
        assert!(kept.is_empty(), "{} kept: {:?}", kept.len(), kept.first());
    }

    #[test]
    fn labels_match_reads_every_operator_as_kubernetes_does() {
        use k8s_openapi::serde_json::{Value, from_value, json};
        let labels = [("app", "web"), ("tier", "front")]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into();
        let rule = |key: &str, op: &str, values: Value| json!({"matchExpressions": [{"key": key, "operator": op, "values": values}]});
        let none = || Value::Null;
        for (selector, want) in [
            (json!({}), true),
            (json!({"matchLabels": {"app": "web"}}), true),
            (
                json!({"matchLabels": {"app": "web", "tier": "back"}}),
                false,
            ),
            (json!({"matchLabels": {"missing": "x"}}), false),
            (rule("app", "In", json!(["api", "web"])), true),
            (rule("app", "In", json!(["api"])), false),
            (rule("missing", "In", json!(["x"])), false),
            (rule("app", "NotIn", json!(["api"])), true),
            (rule("app", "NotIn", json!(["api", "web"])), false),
            (rule("missing", "NotIn", json!(["x"])), true),
            (rule("app", "Exists", none()), true),
            (rule("missing", "Exists", none()), false),
            (rule("app", "DoesNotExist", none()), false),
            (rule("missing", "DoesNotExist", none()), true),
            (rule("app", "Near", json!(["web"])), false),
            (
                json!({"matchLabels": {"app": "web"},
                    "matchExpressions": [{"key": "tier", "operator": "DoesNotExist"}]}),
                false,
            ),
        ] {
            let text = selector.to_string();
            let selector: LabelSelector = from_value(selector).unwrap();
            assert_eq!(labels_match(&selector, &labels), want, "{text}");
        }
    }

    struct Adding(PathBuf);

    impl Adding {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("k8rs-add-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("k8rs")).unwrap();
            Self(dir)
        }

        fn file(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, text).unwrap();
            path
        }

        fn look(&self, path: &Path, own: &[PathBuf]) -> Result<Logins, String> {
            let home = Some(self.0.as_path());
            look_beside(path, &AddedFiles::new(self.0.to_str(), None), own, home)
        }

        fn list(&self, lines: &str) {
            self.file("k8rs/kubeconfigs", lines);
        }
    }

    impl Drop for Adding {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const ONE_CONTEXT: &str = "contexts:\n- name: dev\n  context: {cluster: c, user: u}\n";

    #[test]
    fn a_file_to_add_is_refused_with_its_reason() {
        let dir = Adding::new("refused");
        let path = |name: &str| dir.0.join(name);
        let made = std::process::Command::new("mkfifo").arg(path("f")).status();
        assert!(made.unwrap().success());
        dir.file("none.yaml", "apiVersion: v1\n");
        for (name, why) in [
            ("missing.yaml", "is not there"),
            ("f", "is not a regular file"),
            ("none.yaml", "has no contexts"),
        ] {
            let path = path(name);
            let told = format!("{} {why}.", kubeconfigs::told_file(&path));
            assert_eq!(dir.look(&path, &[]), Err(told));
        }
    }

    fn a_directory() -> Result<Logins, String> {
        Ok(Logins {
            is_dir: true,
            ..Logins::default()
        })
    }

    #[test]
    fn a_directory_with_a_kubeconfig_is_taken_and_asks_nothing_yet() {
        let dir = Adding::new("dir");
        let poc = dir.0.join("poc");
        std::fs::create_dir(&poc).unwrap();
        let told = |path: &Path, why: &str| {
            let told = kubeconfigs::told_file(path);
            Err(format!("{told} {why}."))
        };
        dir.file("poc/notes", "nothing");
        let none = "has no kubeconfig in it";
        assert_eq!(dir.look(&poc, &[]), told(&poc, none));
        // One that is broken, or that cannot be seen, is no kubeconfig that works.
        let broken = dir.file("poc/broken", "clusters: [\ncontexts: s3cretvalue12345\n");
        assert_eq!(dir.look(&poc, &[]), told(&broken, "is not valid YAML"));
        let login = "users:\n- name: u\n  user: {exec: {command: aws}}\n";
        dir.file("poc/eks", &format!("{ONE_CONTEXT}{login}"));
        assert_eq!(dir.look(&poc, &[]), a_directory());
    }

    #[test]
    fn a_directory_where_k8rs_looks_already_is_refused_under_every_spelling() {
        let dir = Adding::new("dir-again");
        for name in ["poc", ".kube"] {
            std::fs::create_dir(dir.0.join(name)).unwrap();
            dir.file(&format!("{name}/one"), ONE_CONTEXT);
            let link = dir.0.join(format!("{name}-link"));
            std::os::unix::fs::symlink(dir.0.join(name), link).unwrap();
        }
        let poc = dir.0.join("poc");
        assert_eq!(dir.look(&poc, &[]), a_directory());
        dir.list(&format!("{}\n", poc.display()));
        let again = Err("k8rs looks there already.".to_owned());
        for path in ["poc", "poc-link", ".kube", ".kube-link", "poc/../.kube"] {
            assert_eq!(dir.look(&dir.0.join(path), &[]), again, "{path}");
        }
        // A file in it can still be added by itself, which is the yes to it.
        assert_eq!(dir.look(&poc.join("one"), &[]), Ok(Logins::default()));
    }

    // Opening a pipe waits for its other end.
    #[test]
    fn a_link_to_a_pipe_in_a_directory_is_not_opened() {
        let dir = Adding::new("dir-pipe");
        let poc = dir.0.join("poc");
        std::fs::create_dir(&poc).unwrap();
        dir.file("poc/one", ONE_CONTEXT);
        let pipe = dir.0.join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        std::os::unix::fs::symlink(&pipe, poc.join("link")).unwrap();
        let start = std::time::Instant::now();
        assert!(dir.look(&poc, &[]).is_ok());
        assert!(start.elapsed() < Duration::from_secs(2), "it was opened");
    }

    #[test]
    fn a_kubeconfig_in_the_place_of_an_added_directory_runs_nothing() {
        let dir = Adding::new("dir-to-file");
        for user in programs(&dir) {
            let id = asked_about(&dir, &user);
            let file = id.file.clone().unwrap();
            dir.list(&format!("{}/\n", file.display()));
            for told in told_by_both(&dir, &id) {
                let told = told.expect("in time");
                assert!(told.contains("you were not asked about it yet"), "{told}");
            }
            assert!(!dir.0.join("ran").exists());
        }
    }

    #[test]
    fn a_full_list_takes_no_directory() {
        let dir = Adding::new("dir-full");
        let poc = dir.0.join("poc");
        std::fs::create_dir(&poc).unwrap();
        dir.file("poc/one", ONE_CONTEXT);
        let lines: String = (0..50).map(|i| format!("/nonexistent/{i}\n")).collect();
        dir.list(&lines);
        let full = Err("50 files are the most k8rs remembers.".to_owned());
        assert_eq!(dir.look(&poc, &[]), full);
    }

    #[test]
    fn a_file_that_k8rs_reads_already_is_refused_under_every_spelling() {
        let dir = Adding::new("again");
        let (a, own) = (
            dir.file("a.yaml", ONE_CONTEXT),
            dir.file("own", ONE_CONTEXT),
        );
        std::fs::create_dir(dir.0.join("sub")).unwrap();
        std::os::unix::fs::symlink(&dir.0, dir.0.join("link")).unwrap();
        dir.list(&format!("/nonexistent/x.yaml\n{}\n", a.display()));
        let again = Err("k8rs reads this file already.".to_owned());
        for path in ["a.yaml", "sub/../a.yaml", "link/a.yaml", "own", "link/own"] {
            let looked = dir.look(&dir.0.join(path), std::slice::from_ref(&own));
            assert_eq!(looked, again, "{path}");
        }
        assert_eq!(dir.look(&own, &[]), Ok(Logins::default()));
    }

    // The picker says that such a line is of no use, so nothing is read through it.
    #[test]
    fn a_line_that_is_no_path_does_not_stand_for_a_file() {
        let dir = Adding::new("relative");
        let a = dir.file("a.yaml", ONE_CONTEXT);
        // From the directory of the test to the file.
        let up = "../".repeat(std::env::current_dir().unwrap().components().count());
        let relative = format!("{up}{}", a.strip_prefix("/").unwrap().display());
        assert!(Path::new(&relative).exists());
        dir.list(&format!("{relative}\n"));
        assert_eq!(dir.look(&a, &[]), Ok(Logins::default()));
    }

    #[test]
    fn a_full_list_or_one_that_cannot_be_read_takes_no_file() {
        let dir = Adding::new("full");
        let a = dir.file("a.yaml", ONE_CONTEXT);
        let lines = |n: usize| {
            (0..n)
                .map(|i| format!("/nonexistent/{i}\n"))
                .collect::<String>()
        };
        dir.list(&lines(49));
        assert_eq!(dir.look(&a, &[]), Ok(Logins::default()));
        for n in [50, 51] {
            dir.list(&lines(n));
            let full = Err("50 files are the most k8rs remembers.".to_owned());
            assert_eq!(dir.look(&a, &[]), full);
        }
        std::fs::write(dir.0.join("k8rs/kubeconfigs"), b"\xff").unwrap();
        let text = dir.look(&a, &[]).unwrap_err();
        assert!(
            text.contains("/k8rs/kubeconfigs could not be read ("),
            "{text}"
        );
        assert!(text.ends_with("), so the file was not added."), "{text}");
    }

    #[test]
    fn a_file_to_add_tells_what_logs_in_with_it() {
        let dir = Adding::new("logins");
        let token = dir.file("token", "x");
        let users = "users:\n- name: a\n  user: {exec: {command: ./bin/get}}\n- name: b\n  user: {tokenFile: token}\n";
        let path = dir.file("a.yaml", &format!("{ONE_CONTEXT}{users}"));
        let logins = dir.look(&path, &[]).unwrap();
        // kube makes both paths whole.
        assert_eq!(
            logins.programs,
            [dir.0.join("./bin/get").display().to_string()]
        );
        assert_eq!(logins.token_files, [kubeconfigs::told_file(&token)]);
    }

    // One context whose user is `user`, in `a.yaml` of the directory.
    fn asked_about(dir: &Adding, user: &str) -> ContextId {
        ContextId {
            file: Some(dir.file("a.yaml", &config_with("", user))),
            name: "admin".into(),
        }
    }

    // Programs that leave a file `ran`; kube runs the second one itself.
    fn programs(dir: &Adding) -> [String; 2] {
        let ran = dir.0.join("ran").display().to_string();
        [
            format!(
                "exec: {{apiVersion: client.authentication.k8s.io/v1, command: touch, args: ['{ran}']}}"
            ),
            format!("auth-provider: {{name: gcp, config: {{cmd-path: touch, cmd-args: '{ran}'}}}}"),
        ]
    }

    // What `connect` and then `reconnect` say; empty when they connect. None after 3 s each.
    fn told_by_both(dir: &Adding, id: &ContextId) -> [Option<String>; 2] {
        let added = AddedFiles::new(dir.0.to_str(), None);
        [true, false].map(|is_start| {
            let (id, added) = (id.clone(), added.clone());
            setup::answer_within(Duration::from_secs(3), move || {
                let runtime = tokio::runtime::Runtime::new().unwrap();
                let made = runtime.block_on(async {
                    match is_start {
                        true => connect(Some(&id), &added).await,
                        false => reconnect(&id, &added, || {}).await,
                    }
                });
                made.err().map(|err| err.message()).unwrap_or_default()
            })
        })
    }

    fn not_asked(id: &ContextId) -> [Option<String>; 2] {
        let file = id.file.as_ref().unwrap().display();
        let text = format!(
            "{file} names a login program or a token file, and you were not asked about it yet. Press x and pick it again."
        );
        [Some(text.clone()), Some(text)]
    }

    #[test]
    fn a_program_of_a_file_that_nobody_accepted_does_not_run() {
        let dir = Adding::new("not-asked");
        for user in programs(&dir) {
            let id = asked_about(&dir, &user);
            for list in ["", "/nonexistent/a.yaml\n"] {
                dir.list(list);
                assert_eq!(told_by_both(&dir, &id), not_asked(&id), "{user}");
                assert!(!dir.0.join("ran").exists(), "it ran: {user}");
            }
        }
    }

    // Also of a user that the chosen context does not have: the question is about the file.
    #[test]
    fn a_program_that_is_written_into_the_file_later_does_not_run() {
        let dir = Adding::new("not-asked-later");
        let id = asked_about(&dir, "token: MadeUp");
        let connects = [Some(String::new()), Some(String::new())];
        assert_eq!(told_by_both(&dir, &id), connects);
        for user in programs(&dir) {
            asked_about(&dir, &user);
            assert_eq!(told_by_both(&dir, &id), not_asked(&id), "{user}");
            let other = format!("{}- name: other\n  user: {{{user}}}\n", config_with("", ""));
            dir.file("a.yaml", &other);
            assert_eq!(told_by_both(&dir, &id), not_asked(&id), "{other}");
            assert!(!dir.0.join("ran").exists(), "it ran: {user}");
        }
    }

    #[test]
    fn a_token_file_that_nobody_accepted_is_not_opened() {
        let dir = Adding::new("not-asked-token");
        let id = asked_about(&dir, "tokenFile: f");
        make_fifo(&dir.0.join("f"));
        assert_eq!(told_by_both(&dir, &id), not_asked(&id));
    }

    #[test]
    fn a_program_of_an_accepted_file_runs() {
        let dir = Adding::new("accepted");
        let id = asked_about(&dir, &programs(&dir)[1]);
        let ran = dir.0.join("ran");
        dir.list(&format!("{}\n", id.file.as_ref().unwrap().display()));
        // kube takes the empty output for a token.
        let connects = [Some(String::new()), Some(String::new())];
        assert_eq!(told_by_both(&dir, &id), connects);
        assert!(ran.exists(), "it did not run");
        std::fs::remove_file(&ran).unwrap();
    }

    // Nobody knows then whether the user said yes, and `x` would show no added file.
    #[test]
    fn a_list_that_cannot_be_read_is_told_and_no_program_runs() {
        let dir = Adding::new("accepted-unread");
        let file = dir.0.join("a.yaml").display().to_string();
        let list = dir.0.join("k8rs/kubeconfigs");
        let told = |why: &str| {
            let text = format!(
                "{} {why}, so k8rs does not know whether you accepted {file}.",
                list.display()
            );
            [Some(text.clone()), Some(text)]
        };
        for user in programs(&dir) {
            let id = asked_about(&dir, &user);
            std::fs::write(&list, [file.as_bytes(), b"\n\xff\n"].concat()).unwrap();
            let said = told_by_both(&dir, &id);
            assert_eq!(
                said,
                told("could not be read (stream did not contain valid UTF-8)")
            );
            std::fs::remove_file(&list).unwrap();
            make_fifo(&list);
            assert_eq!(
                told_by_both(&dir, &id),
                told("could not be read (not a regular file)")
            );
            std::fs::remove_file(&list).unwrap();
        }
        assert!(!dir.0.join("ran").exists());
        // A file without a login needs no yes.
        let plain = asked_about(&dir, "token: MadeUp");
        std::fs::write(&list, b"\xff").unwrap();
        let connects = [Some(String::new()), Some(String::new())];
        assert_eq!(told_by_both(&dir, &plain), connects);
    }
}
