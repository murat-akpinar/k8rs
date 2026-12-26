#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;

use anyhow::Result;
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::jiff::Timestamp;
use k8s_openapi::serde_json::{Value, json};
use kube::api::{ApiResource, DynamicObject, Patch, PatchParams};
use kube::{Api, Client};

use crate::audit::{AuditEntry, AuditLog};
use crate::follow::rollout;
use crate::k8s::{API_TIMEOUT, ApiFailure, Failure, ShellCommand, bounded, named_command, within};
use crate::owner::ReplicaSets;
use crate::restart::{consequence, pods};
use crate::scale::{deletes_disks, disks_consequence, scale_consequence};
use crate::ui::fit_text;

// --- START FEATURE: write-gate ---
// The only file that may change the cluster (decision 014; clippy.toml bans the calls elsewhere).
// No call is made when the audit log cannot take a line, and none is ever sent twice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Workload {
    Deployment,
    StatefulSet,
    DaemonSet,
}

// The object a write changes, by the uid it had when it was chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub kind: Workload,
    pub namespace: String,
    pub name: String,
    pub uid: String,
}

impl Workload {
    // A DaemonSet runs one pod per node, so it has no number to set.
    pub fn can_scale(self) -> bool {
        self != Self::DaemonSet
    }

    pub fn kind(self) -> String {
        self.resource().kind
    }

    pub fn resource(self) -> ApiResource {
        match self {
            Self::Deployment => ApiResource::erase::<Deployment>(&()),
            Self::StatefulSet => ApiResource::erase::<StatefulSet>(&()),
            Self::DaemonSet => ApiResource::erase::<DaemonSet>(&()),
        }
    }

    fn restart_command(self) -> &'static str {
        match self {
            Self::Deployment => "kubectl rollout restart deployment",
            Self::StatefulSet => "kubectl rollout restart statefulset",
            Self::DaemonSet => "kubectl rollout restart daemonset",
        }
    }

    fn scale_command(self) -> &'static str {
        match self {
            Self::Deployment => "kubectl scale deployment",
            Self::StatefulSet => "kubectl scale statefulset",
            Self::DaemonSet => "kubectl scale daemonset",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    RolloutRestart {
        target: Target,
        // What the dialog said it will do; when that is no longer so, it is not sent.
        told: Option<String>,
    },
    // `from` is the number the user saw; another one by now is refused, at the dry-run and before the write.
    Scale {
        target: Target,
        from: i32,
        to: i32,
        // The user was told that disks are deleted, and typed the name.
        disks_go: bool,
    },
}

// An object's name for a sentence on the screen, never for a call: it is cleaned and cut.
pub fn object_label(namespace: &str, name: &str) -> String {
    fit_text(&bounded(&format!("{namespace}/{name}")), LABEL_MAX)
}

impl Target {
    pub fn label(&self) -> String {
        object_label(&self.namespace, &self.name)
    }
}

impl Op {
    // Nothing was told yet: the check brings the sentence.
    pub fn restart(target: Target) -> Self {
        let told = None;
        Self::RolloutRestart { target, told }
    }

    pub fn target(&self) -> &Target {
        match self {
            Self::RolloutRestart { target, .. } | Self::Scale { target, .. } => target,
        }
    }

    // For the keys and the title.
    pub fn verb(&self) -> &'static str {
        match self {
            Self::RolloutRestart { .. } => "restart",
            Self::Scale { .. } => "scale",
        }
    }

    // As in "the restart of lab/web".
    pub fn what(&self) -> String {
        match self {
            Self::RolloutRestart { .. } => "restart".into(),
            Self::Scale { to, .. } => format!("scaling to {to}"),
        }
    }

    // What a role has to name for the right to patch it.
    fn resource(&self) -> String {
        let resource = self.target().kind.resource().plural;
        match self {
            Self::RolloutRestart { .. } => resource,
            Self::Scale { .. } => format!("{resource}/scale"),
        }
    }

    pub fn kubectl(&self) -> ShellCommand {
        let target = self.target();
        let (command, flags) = match self {
            Self::RolloutRestart { .. } => (target.kind.restart_command(), ShellCommand::default()),
            Self::Scale { to, .. } => {
                let number = ShellCommand::default().word(&format!("--replicas={to}"));
                (target.kind.scale_command(), number)
            }
        };
        let flags = flags.namespace(Some(&target.namespace));
        named_command(command, &[&target.name], flags)
    }
}

// What the API server says to the dry-run. In both messages the server's reason follows the
// sentence of docs/screens.md after a line break.
#[derive(Debug, PartialEq)]
pub struct Verdict {
    pub allowed: bool,
    pub message: String,
}

// What a dialog shows before `Enter`: what the change will do, when that could be read, and whether
// it may go on.
#[derive(Debug, PartialEq)]
pub struct Checked {
    pub replica_sets: ReplicaSets,
    pub consequence: Option<String>,
    // Data goes with it, so `Enter` is not enough.
    pub needs_name: bool,
    pub verdict: Verdict,
}

struct Told {
    text: String,
    disks_go: bool,
}

#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub ok: bool,
    // What a restart made of the pod template, see `Rollout`.
    pub template: Option<u64>,
    pub message: String,
}

pub struct Ops {
    context: String,
    client: Client,
    audit: AuditLog,
}

const LABEL_MAX: usize = 60;
const FIELD_MANAGER: &str = "k8rs";
const RESTARTED_AT: &str = "kubectl.kubernetes.io/restartedAt";
const CONFLICT: u16 = 409;
const DISKS_GO_NOW: &str = "Kubernetes would now delete the disks of the pods that stop; that was not so when you were asked. Close this and choose the number again.";
const NO_ANSWER: &str = "No answer. It may have been done; check the list before you try again.";

impl Ops {
    // `client` must not repeat a request by itself, as `Cluster.client` does; `watch_client` does not.
    pub fn new(context: String, client: Client, audit: AuditLog) -> Self {
        Self {
            context,
            client,
            audit,
        }
    }

    // The dry-run, after a read that says what the change will do or why it would be pointless.
    pub async fn check(&self, op: &Op) -> Result<Checked> {
        let (told, verdict) = match self.consequence(op).await {
            Ok(told) => (Some(told), self.dry_run(op).await?),
            Err(message) => {
                self.record(op, &format!("refused: {message}"))?;
                let allowed = false;
                (None, Verdict { allowed, message })
            }
        };
        Ok(Checked {
            replica_sets: Ok(HashMap::new()),
            needs_name: told.as_ref().is_some_and(|told| told.disks_go),
            consequence: told.map(|told| told.text),
            verdict,
        })
    }

    async fn consequence(&self, op: &Op) -> Result<Told, String> {
        let target = op.target();
        let object = read(&self.client, target).await?;
        match op {
            Op::RolloutRestart { .. } => consequence(target, &object.data).map(|text| Told {
                text,
                disks_go: false,
            }),
            Op::Scale { from, to, .. } => match pods(&object.data) {
                now if now == i64::from(*from) => {
                    let mut text = scale_consequence(&bounded(&target.name), *from, *to);
                    let disks_go = deletes_disks(&object.data, *from, *to);
                    if disks_go {
                        text = format!("{text} {}", disks_consequence(*from, *to));
                    }
                    Ok(Told { text, disks_go })
                }
                now => Err(format!(
                    "{} has {now} pods set now, not {from}. \
                     Close this and choose the number again.",
                    target.label()
                )),
            },
        }
    }

    pub async fn dry_run(&self, op: &Op) -> Result<Verdict> {
        tokio::task::block_in_place(|| self.audit.check())?;
        let verdict = verdict(op, self.send(op, true).await.map(drop));
        self.record(op, &format!("dry-run: {}", verdict.message))?;
        Ok(verdict)
    }

    // The line before the call is what a full disk, a crash or Ctrl+C cannot take away (decision 016).
    pub async fn apply(&self, op: &Op) -> Result<Outcome> {
        self.record(op, "sending")?;
        // The dialog may have been open for long: what refuses the check refuses the write too.
        let changed = match self.consequence(op).await {
            Ok(now) => untold(op, &now),
            Err(why) => Some(why),
        };
        let (mut outcome, line) = match changed {
            Some(message) => {
                let line = format!("refused: {message}");
                let refused = Outcome {
                    ok: false,
                    template: None,
                    message,
                };
                (refused, line)
            }
            None => {
                let outcome = outcome(op, self.send(op, false).await);
                let line = outcome.message.clone();
                (outcome, line)
            }
        };
        if let Err(err) = self.record(op, &line) {
            let reason = bounded(&format!("{err:#}"));
            outcome.message = format!(
                "{}\nThe audit log has no line for this result: {reason}",
                outcome.message
            );
        }
        Ok(outcome)
    }

    pub fn refuse(&self, op: &Op) -> Result<()> {
        self.record(op, "refused: writes are off in this context now")
    }

    pub fn cancel(&self, op: &Op) -> Result<()> {
        self.record(op, "cancelled")
    }

    async fn send(&self, op: &Op, dry_run: bool) -> kube::Result<Option<u64>> {
        let target = op.target();
        let params = PatchParams {
            dry_run,
            field_manager: Some(FIELD_MANAGER.into()),
            ..PatchParams::default()
        };
        // The client is the one of the watches, whose own limit is minutes long.
        let call = api(&self.client, target);
        match op {
            Op::RolloutRestart { .. } => {
                let patch = Patch::Strategic(restart_patch(&target.uid, Timestamp::now()));
                let call = call.patch(&target.name, &params, &patch);
                let made = within(API_TIMEOUT, call).await?;
                Ok(Some(rollout(target.kind, &made).template))
            }
            Op::Scale { to, .. } => {
                let patch = Patch::Merge(scale_patch(&target.uid, *to));
                let call = call.patch_scale(&target.name, &params, &patch);
                within(API_TIMEOUT, call).await.map(|_| None)
            }
        }
    }

    fn record(&self, op: &Op, outcome: &str) -> Result<()> {
        let target = op.target();
        let entry = AuditEntry {
            at: Timestamp::now(),
            context: self.context.clone(),
            namespace: Some(target.namespace.clone()),
            kind: target.kind.kind(),
            name: target.name.clone(),
            kubectl: op.kubectl().to_string(),
            outcome: outcome.replace('\n', " "),
        };
        // The disk may be slow; the other tasks of this thread go on meanwhile.
        tokio::task::block_in_place(|| self.audit.append(&entry))
    }
}

// Why the user has to be asked again: they accepted something else than what would happen now.
fn untold(op: &Op, now: &Told) -> Option<String> {
    match op {
        Op::RolloutRestart { target, told } if told.as_ref() != Some(&now.text) => Some(format!(
            "A restart of {} would now do something else than it says above, so it was not sent. \
             Close this and choose restart again.",
            target.label()
        )),
        Op::Scale {
            disks_go: false, ..
        } if now.disks_go => Some(DISKS_GO_NOW.to_owned()),
        _ => None,
    }
}

// The server refuses to change a uid, so an object made anew under the same name is left alone.
fn restart_patch(uid: &str, now: Timestamp) -> Value {
    json!({
        "metadata": { "uid": uid },
        "spec": { "template": { "metadata": { "annotations": { RESTARTED_AT: now.to_string() } } } },
    })
}

// Only the scale subresource, so the right to `kubectl scale` is enough. A uid in it is checked too.
fn scale_patch(uid: &str, to: i32) -> Value {
    json!({ "metadata": { "uid": uid }, "spec": { "replicas": to } })
}

pub fn api(client: &Client, target: &Target) -> Api<DynamicObject> {
    let resource = target.kind.resource();
    Api::namespaced_with(client.clone(), &target.namespace, &resource)
}

// The object, if it is still the one that was chosen.
async fn read(client: &Client, target: &Target) -> Result<DynamicObject, String> {
    let read = within(API_TIMEOUT, api(client, target).get(&target.name)).await;
    let object = read.map_err(|err| unread(target, err))?;
    if object.metadata.uid.as_deref() != Some(&target.uid) {
        return Err(made_anew(target));
    }
    Ok(object)
}

// The number a scale starts from.
pub async fn current_pods(client: &Client, target: &Target) -> Result<i32, String> {
    let object = read(client, target).await?;
    Ok(i32::try_from(pods(&object.data)).unwrap_or(i32::MAX))
}

fn made_anew(target: &Target) -> String {
    let name = target.label();
    format!("{name} was deleted and made again since you chose it. Close this and choose it again.")
}

fn may_not(verb: &str, resource: &str, namespace: &str) -> String {
    bounded(&format!(
        "You may not do this: 403, {verb} {resource} in namespace {namespace}."
    ))
}

fn unread(target: &Target, err: kube::Error) -> String {
    let (name, failure) = (target.label(), Failure::from_error(&err.into()));
    match failure.kind {
        ApiFailure::Denied => may_not("get", &target.kind.resource().plural, &target.namespace),
        ApiFailure::NotFound => format!("{name} no longer exists."),
        _ => format!(
            "{name} could not be read, so nothing was changed.\n{}",
            failure.text
        ),
    }
}

// The server only says "field is immutable" of a uid that is no longer the object's, and for its
// scale "Precondition failed", with no cause to go by.
fn names_the_uid(err: &kube::Error) -> bool {
    let kube::Error::Api(status) = err else {
        return false;
    };
    if status.code == CONFLICT && status.message.contains("UID in precondition") {
        return true;
    }
    let mut causes = status.details.iter().flat_map(|d| &d.causes);
    causes.any(|c| c.field == "metadata.uid")
}

enum Refusal {
    NotAllowed(String),
    Rejected(String),
    // The server answered, but may have failed after it made the change.
    Failed(String),
    NoAnswer(String),
}

// A webhook refuses with a 403 too, and then the permission is not what is missing.
fn refusal(op: &Op, err: kube::Error) -> Refusal {
    const REFUSED: std::ops::Range<u16> = 400..500;
    let answered = matches!(&err, kube::Error::Api(status) if REFUSED.contains(&status.code));
    let failed = matches!(&err, kube::Error::Api(status) if status.code >= REFUSED.end);
    let missing_right = matches!(&err, kube::Error::Api(status) if status.message.contains("cannot patch resource"));
    if names_the_uid(&err) {
        return Refusal::Rejected(made_anew(op.target()));
    }
    let failure = Failure::from_error(&err.into());
    match failure.kind {
        ApiFailure::Denied if missing_right => {
            Refusal::NotAllowed(may_not("patch", &op.resource(), &op.target().namespace))
        }
        ApiFailure::LoginExpired => Refusal::Rejected(failure.text),
        _ if answered => Refusal::Rejected(failure.text),
        _ if failed => Refusal::Failed(failure.text),
        _ => Refusal::NoAnswer(failure.text),
    }
}

fn verdict(op: &Op, result: kube::Result<()>) -> Verdict {
    let message = match result.map_err(|err| refusal(op, err)) {
        Ok(_) => {
            return Verdict {
                allowed: true,
                message: "Dry-run passed: Kubernetes would accept this.".into(),
            };
        }
        Err(Refusal::NotAllowed(text)) => text,
        Err(Refusal::Rejected(reason) | Refusal::Failed(reason)) => {
            format!("Dry-run rejected, so nothing was changed.\n{reason}")
        }
        Err(Refusal::NoAnswer(reason)) => {
            format!("Kubernetes did not answer the dry-run, so nothing was changed.\n{reason}")
        }
    };
    Verdict {
        allowed: false,
        message,
    }
}

fn outcome(op: &Op, result: kube::Result<Option<u64>>) -> Outcome {
    let message = match result.map_err(|err| refusal(op, err)) {
        Ok(template) => {
            return Outcome {
                ok: true,
                template,
                message: "Done.".into(),
            };
        }
        Err(Refusal::NotAllowed(text)) => text,
        Err(Refusal::Rejected(reason)) => format!("Not done.\n{reason}"),
        Err(Refusal::Failed(reason) | Refusal::NoAnswer(reason)) => {
            format!("{NO_ANSWER}\n{reason}")
        }
    };
    Outcome {
        ok: false,
        template: None,
        message,
    }
}
// --- END FEATURE: write-gate ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owner::owned_replica_sets;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;
    use tokio::runtime::Runtime;

    const TOLD: &str = "Kubernetes replaces the 2 pods of lab/web with new ones, a few at a time. \
                        Nothing else about lab/web changes.";

    // As it is after the check of `WEB`.
    fn op() -> Op {
        Op::RolloutRestart {
            target: Target {
                kind: Workload::Deployment,
                namespace: "lab".into(),
                name: "web".into(),
                uid: "u-1".into(),
            },
            told: Some(TOLD.into()),
        }
    }

    // A local API server that gives every request the same answer; the receiver gets each request.
    fn stub(code: u16, body: &'static str) -> (String, Receiver<String>) {
        stub_with(move |_| (code, body))
    }

    // The answer is chosen by the first line of the request.
    fn stub_with(
        mut answer: impl FnMut(&str) -> (u16, &'static str) + Send + 'static,
    ) -> (String, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let head: Vec<String> = (&mut reader)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|l| !l.is_empty())
                    .collect();
                let length = head.iter().find_map(|l| {
                    l.to_lowercase()
                        .strip_prefix("content-length: ")?
                        .parse()
                        .ok()
                });
                let mut sent = vec![0; length.unwrap_or(0)];
                reader.read_exact(&mut sent).unwrap();
                let sent = String::from_utf8(sent).unwrap();
                tx.send(format!("{}\n{sent}", head[0])).unwrap();
                let (code, body) = answer(&head[0]);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (url, rx)
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("k8rs-ops-{name}-{}", std::process::id()));
        let _ = std::fs::remove_file(dir.join("audit.log"));
        dir.join("audit.log")
    }

    fn clean(path: &std::path::Path) {
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
    }

    fn ops(runtime: &Runtime, url: &str, audit: AuditLog) -> Ops {
        let _guard = runtime.enter();
        let config = crate::k8s::watch_config(&kube::Config::new(url.parse().unwrap()));
        Ops::new("kind-k8rs".into(), Client::try_from(config).unwrap(), audit)
    }

    fn outcomes(path: &std::path::Path) -> Vec<String> {
        let text = std::fs::read_to_string(path).unwrap();
        text.lines()
            .map(|l| l.rsplit('\t').next().unwrap().to_owned())
            .collect()
    }

    const OBJECT: &str =
        r#"{"apiVersion":"apps/v1","kind":"Deployment","metadata":{"name":"web"}}"#;

    const WEB: &str = r#"{"metadata":{"name":"web","uid":"u-1"},"spec":{"replicas":2}}"#;
    const PAUSED: &str = r#"{"metadata":{"name":"web","uid":"u-1"},"spec":{"paused":true}}"#;

    #[test]
    fn a_restart_is_tried_then_sent_and_leaves_a_line_before_and_after_the_call() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub(200, WEB);
        let path = scratch("done");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        assert!(runtime.block_on(ops.dry_run(&op())).unwrap().allowed);
        let tried = requests.recv().unwrap();
        assert!(tried.starts_with("PATCH /apis/apps/v1/namespaces/lab/deployments/web?"));
        assert!(tried.contains("dryRun=All"), "{tried}");
        assert!(runtime.block_on(ops.apply(&op())).unwrap().ok);
        assert!(requests.recv().unwrap().starts_with("GET "));
        let sent = requests.recv().unwrap();
        assert!(!sent.contains("dryRun"), "{sent}");
        assert!(sent.contains(r#""uid":"u-1""#) && sent.contains(RESTARTED_AT));
        ops.cancel(&op()).unwrap();
        assert_eq!(
            outcomes(&path),
            [
                "dry-run: Dry-run passed: Kubernetes would accept this.",
                "sending",
                "Done.",
                "cancelled"
            ]
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(
            "\tkind-k8rs\tlab\tDeployment\tweb\tkubectl rollout restart deployment web -n lab\t"
        ));
        clean(&path);
    }

    #[test]
    fn a_restart_brings_back_the_template_it_made_and_a_scale_none() {
        const AFTER: &str = r#"{"apiVersion":"apps/v1","kind":"Deployment","metadata":{"name":"web",
            "uid":"u-1"},"spec":{"replicas":2,"template":{"metadata":{"annotations":{"a":"b"}}}}}"#;
        let runtime = Runtime::new().unwrap();
        let (url, _requests) = stub_with(|request| match request.contains("/web?") {
            true if request.starts_with("PATCH ") => (200, AFTER),
            _ => (200, WEB),
        });
        let path = scratch("template");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let after = k8s_openapi::serde_json::from_str(AFTER).unwrap();
        let made = rollout(Workload::Deployment, &after).template;
        let outcome = runtime.block_on(ops.apply(&op())).unwrap();
        assert_eq!(outcome.template, Some(made));
        let outcome = runtime.block_on(ops.apply(&scale(2, 3))).unwrap();
        assert_eq!((outcome.ok, outcome.template), (true, None));
        clean(&path);
    }

    #[test]
    fn nothing_is_sent_when_the_audit_log_cannot_take_a_line() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub(200, OBJECT);
        let blocked = PathBuf::from("/dev/null/k8rs/audit.log");
        for (path, says) in [(Some(blocked), "/dev/null/k8rs/audit.log"), (None, "HOME")] {
            let ops = ops(&runtime, &url, AuditLog::new(path));
            for err in [
                runtime.block_on(ops.dry_run(&op())).unwrap_err(),
                runtime.block_on(ops.apply(&op())).unwrap_err(),
                ops.cancel(&op()).unwrap_err(),
            ] {
                assert!(format!("{err:#}").contains(says), "{err:#}");
            }
        }
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn a_refused_write_is_recorded_and_never_sent_again() {
        let runtime = Runtime::new().unwrap();
        // A gateway's own answer has no `code`, or one that is not an HTTP status.
        for (code, body, says) in [
            (
                429,
                r#"{"message":"slow down","code":429}"#,
                "Not done.\nslow down",
            ),
            (
                503,
                r#"{"message":"slow down","code":503}"#,
                "No answer. It may have been done; check the list before you try again.\nslow down",
            ),
            (
                504,
                r#"{"message":"timed out"}"#,
                "No answer. It may have been done; check the list before you try again.\ntimed out",
            ),
            (
                502,
                r#"{"message":"timed out","code":4}"#,
                "No answer. It may have been done; check the list before you try again.\ntimed out",
            ),
        ] {
            let (url, requests) = stub_with(move |request| match request.starts_with("GET ") {
                true => (200, WEB),
                false => (code, body),
            });
            let path = scratch(&code.to_string());
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let outcome = runtime.block_on(ops.apply(&op())).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
            let sent = requests.try_iter().filter(|r| r.starts_with("PATCH "));
            assert_eq!(sent.count(), 1);
            assert_eq!(outcomes(&path), ["sending", &says.replace('\n', " ")]);
            clean(&path);
        }
    }

    #[test]
    fn the_replicasets_of_a_deployment_are_read_page_by_page() {
        const FIRST: &str = r#"{"apiVersion":"meta.k8s.io/v1","kind":"PartialObjectMetadataList",
            "metadata":{"continue":"next"},"items":[{"metadata":{"uid":"u-a","ownerReferences":[
            {"apiVersion":"apps/v1","kind":"Deployment","name":"web","uid":"u-1","controller":true}
            ]}},{"metadata":{"uid":"u-other"}}]}"#;
        const LAST: &str = r#"{"apiVersion":"meta.k8s.io/v1","kind":"PartialObjectMetadataList",
            "metadata":{},"items":[{"metadata":{"uid":"u-b","ownerReferences":[
            {"apiVersion":"apps/v1","kind":"Deployment","name":"web","uid":"u-1","controller":true}
            ]}}]}"#;
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub_with(|request| match request.contains("continue=next") {
            true => (200, LAST),
            false => (200, FIRST),
        });
        let client = ops(&runtime, &url, AuditLog::new(None)).client;
        let read = runtime.block_on(owned_replica_sets(&client, op().target()));
        assert_eq!(
            read,
            Ok(HashMap::from([
                ("u-a".into(), true),
                ("u-other".into(), false),
                ("u-b".into(), true),
            ]))
        );
        let first = requests.recv().unwrap();
        assert!(first.starts_with("GET /apis/apps/v1/namespaces/lab/replicasets?"));
        assert!(first.contains("limit="), "{first}");
    }

    #[test]
    fn replicasets_that_may_not_be_listed_are_not_called_none() {
        let runtime = Runtime::new().unwrap();
        let (url, _requests) = stub(403, r#"{"message":"forbidden","code":403}"#);
        let client = ops(&runtime, &url, AuditLog::new(None)).client;
        let read = runtime.block_on(owned_replica_sets(&client, op().target()));
        assert_eq!(read, Err("you may not list replicasets (403)".into()));
    }

    #[test]
    fn a_slow_list_of_replicasets_does_not_hold_up_the_dialog() {
        let runtime = Runtime::new().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = ops(&runtime, &url, AuditLog::new(None)).client;
        let target = op().target().clone();
        let read = async {
            tokio::time::timeout(Duration::from_secs(3), owned_replica_sets(&client, &target)).await
        };
        let read = runtime.block_on(read).expect("an end within 3 s");
        assert_eq!(read, Err("timed out".into()));
    }

    fn api_error(code: u16, message: &str) -> kube::Error {
        let status = kube::core::Status::failure(message, "Reason").with_code(code);
        kube::Error::Api(Box::new(status))
    }

    #[test]
    fn the_message_tells_a_missing_right_a_refusal_and_no_answer_apart() {
        let says = |err: fn() -> kube::Error| {
            let (v, o) = (verdict(&op(), Err(err())), outcome(&op(), Err(err())));
            assert!(!v.allowed && !o.ok);
            (v.message, o.message)
        };
        let denied = "You may not do this: 403, patch deployments in namespace lab.";
        assert_eq!(
            says(|| api_error(
                403,
                r#"deployments.apps "web" is forbidden: User "u" cannot patch resource "deployments""#
            )),
            (denied.into(), denied.into())
        );
        let (tried, sent) = says(|| api_error(403, "admission webhook \"x\" denied\x1b it"));
        assert_eq!(
            tried,
            "Dry-run rejected, so nothing was changed.\nadmission webhook \"x\" denied it"
        );
        assert_eq!(sent, "Not done.\nadmission webhook \"x\" denied it");
        let timed_out = || {
            let err = std::io::Error::from(std::io::ErrorKind::TimedOut);
            kube::Error::Service(Box::new(err))
        };
        let (tried, sent) = says(timed_out);
        assert!(tried.starts_with("Kubernetes did not answer the dry-run"));
        assert_eq!(sent, format!("{NO_ANSWER}\ntimed out"));
        let (tried, sent) = says(|| api_error(500, "failed calling webhook \"x\""));
        assert_eq!(
            tried,
            "Dry-run rejected, so nothing was changed.\nfailed calling webhook \"x\""
        );
        assert_eq!(sent, format!("{NO_ANSWER}\nfailed calling webhook \"x\""));
    }

    #[test]
    fn an_object_made_anew_under_the_same_name_is_not_called_an_immutable_field() {
        let refused = || {
            let body = json!({"status": "Failure", "code": 422, "reason": "Invalid",
                "message": "metadata.uid: Invalid value: \"u-1\": field is immutable",
                "details": {"causes": [{"field": "metadata.uid"}]}});
            kube::Error::Api(Box::new(k8s_openapi::serde_json::from_value(body).unwrap()))
        };
        let anew = "lab/web was deleted and made again since you chose it. \
                    Close this and choose it again.";
        assert_eq!(
            verdict(&op(), Err(refused())).message,
            format!("Dry-run rejected, so nothing was changed.\n{anew}")
        );
        assert_eq!(
            outcome(&op(), Err(refused())).message,
            format!("Not done.\n{anew}")
        );
    }

    #[test]
    fn a_check_ends_with_the_read_when_a_restart_makes_no_sense() {
        let runtime = Runtime::new().unwrap();
        let anew = r#"{"metadata":{"name":"web","uid":"u-2"},"spec":{}}"#;
        let failed = |code| match code {
            404 => r#"{"message":"not found","code":404}"#,
            403 => r#"{"message":"forbidden","code":403}"#,
            _ => r#"{"message":"boom","code":500}"#,
        };
        for (code, body, says) in [
            (200, WEB, "Dry-run passed"),
            (200, PAUSED, "The rollout of lab/web is paused"),
            (200, anew, "lab/web was deleted and made again"),
            (404, failed(404), "lab/web no longer exists."),
            (
                403,
                failed(403),
                "You may not do this: 403, get deployments in namespace lab.",
            ),
            (
                500,
                failed(500),
                "lab/web could not be read, so nothing was changed.\nboom",
            ),
        ] {
            let passes = body == WEB;
            let (url, requests) = stub(code, body);
            let path = scratch("check");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let checked = runtime.block_on(ops.check(&op())).unwrap();
            assert!(checked.verdict.message.starts_with(says), "{checked:?}");
            assert_eq!(checked.verdict.allowed, passes);
            assert_eq!(checked.consequence.is_some(), passes);
            let requests: Vec<String> = requests.try_iter().collect();
            assert_eq!(requests.len(), if passes { 2 } else { 1 }, "{says}");
            assert!(requests[0].starts_with("GET /apis/apps/v1/namespaces/lab/deployments/web"));
            let start = if passes { "dry-run: " } else { "refused: " };
            let lines = outcomes(&path);
            assert!(lines.len() == 1 && lines[0].starts_with(start), "{lines:?}");
            clean(&path);
        }
    }

    #[test]
    fn a_call_without_an_answer_ends_at_its_limit() {
        let runtime = Runtime::new().unwrap();
        let limit = Duration::from_millis(20);
        let result = runtime.block_on(async { within(limit, std::future::pending()).await });
        let outcome = outcome(&op(), result);
        assert!(!outcome.ok && outcome.message.starts_with(NO_ANSWER));
        let quick = std::future::ready(Ok(1));
        assert_eq!(
            runtime
                .block_on(async { within(limit, quick).await })
                .unwrap(),
            1
        );
    }

    #[test]
    fn a_daemonset_cannot_be_scaled() {
        assert!(Workload::Deployment.can_scale() && Workload::StatefulSet.can_scale());
        assert!(!Workload::DaemonSet.can_scale());
    }

    fn scale(from: i32, to: i32) -> Op {
        let target = op().target().clone();
        Op::Scale {
            target,
            from,
            to,
            disks_go: false,
        }
    }

    const DB: &str = r#"{"metadata":{"name":"db","uid":"u-1"},"spec":{"replicas":3,
        "persistentVolumeClaimRetentionPolicy":{"whenScaled":"Delete"},
        "volumeClaimTemplates":[{"metadata":{"name":"data"}}]}}"#;

    fn scale_db(to: i32, disks_go: bool) -> Op {
        let target = Target {
            kind: Workload::StatefulSet,
            name: "db".into(),
            ..op().target().clone()
        };
        let from = 3;
        Op::Scale {
            target,
            from,
            to,
            disks_go,
        }
    }

    #[test]
    fn a_scale_that_deletes_disks_says_so_and_needs_the_name() {
        let runtime = Runtime::new().unwrap();
        for (to, says, needs_name) in [
            (
                1,
                "3 → 1: 2 pods are stopped. Their disks (PersistentVolumeClaims) are deleted \
                 too, with the data on them.",
                true,
            ),
            (4, "3 → 4: one more pod is started.", false),
        ] {
            let (url, _requests) = stub(200, DB);
            let path = scratch(&format!("disks-{to}"));
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let checked = runtime.block_on(ops.check(&scale_db(to, false))).unwrap();
            assert_eq!(checked.consequence.as_deref(), Some(says));
            assert_eq!(checked.needs_name, needs_name);
            assert!(checked.verdict.allowed);
            clean(&path);
        }
    }

    #[test]
    fn disks_that_would_go_since_the_dialog_was_accepted_stop_the_scale() {
        let runtime = Runtime::new().unwrap();
        let says = "Kubernetes would now delete the disks of the pods that stop; that was not \
                    so when you were asked. Close this and choose the number again.";
        for (told, message) in [(false, says), (true, "Done.")] {
            let (url, requests) = stub(200, DB);
            let path = scratch(&format!("disks-late-{told}"));
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let outcome = runtime.block_on(ops.apply(&scale_db(1, told))).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (told, message));
            let sent = requests
                .try_iter()
                .filter(|r| r.starts_with("PATCH "))
                .count();
            assert_eq!(sent, usize::from(told));
            clean(&path);
        }
    }

    #[test]
    fn a_scale_is_one_patch_of_the_scale_subresource_with_the_uid_and_the_number() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub(
            200,
            r#"{"metadata":{"name":"web","uid":"u-1"},"spec":{"replicas":2}}"#,
        );
        let path = scratch("scale");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        assert!(runtime.block_on(ops.dry_run(&scale(2, 3))).unwrap().allowed);
        assert!(runtime.block_on(ops.apply(&scale(2, 3))).unwrap().ok);
        let sent: Vec<String> = requests.try_iter().collect();
        let read = |r: &String| r.starts_with("GET /apis/apps/v1/namespaces/lab/deployments/web");
        let (_, sent): (Vec<String>, Vec<String>) = sent.into_iter().partition(read);
        assert_eq!(sent.len(), 2);
        for (request, dry) in sent.iter().zip([true, false]) {
            let start = "PATCH /apis/apps/v1/namespaces/lab/deployments/web/scale?";
            assert!(request.starts_with(start), "{request}");
            assert_eq!(request.contains("dryRun=All"), dry);
            let body = request.split_once('\n').unwrap().1;
            let body: Value = k8s_openapi::serde_json::from_str(body).unwrap();
            let wanted = json!({"metadata": {"uid": "u-1"}, "spec": {"replicas": 3}});
            assert_eq!(body, wanted);
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let command = "\tkubectl scale deployment web --replicas=3 -n lab\t";
        assert_eq!(text.matches(command).count(), 3, "{text}");
        clean(&path);
    }

    #[test]
    fn a_number_that_changed_since_it_was_read_is_refused_without_a_dry_run() {
        let runtime = Runtime::new().unwrap();
        let web = r#"{"metadata":{"name":"web","uid":"u-1"},"spec":{"replicas":2}}"#;
        for (from, says) in [
            (2, "Dry-run passed"),
            (
                5,
                "lab/web has 2 pods set now, not 5. Close this and choose the number again.",
            ),
        ] {
            let (url, requests) = stub(200, web);
            let path = scratch("moved");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let checked = runtime.block_on(ops.check(&scale(from, 0))).unwrap();
            assert!(checked.verdict.message.starts_with(says), "{checked:?}");
            let passes = from == 2;
            assert_eq!(checked.verdict.allowed, passes);
            let consequence = passes.then_some("2 → 0: every web pod stops.");
            assert_eq!(checked.consequence.as_deref(), consequence);
            assert_eq!(requests.try_iter().count(), if passes { 2 } else { 1 });
            clean(&path);
        }
    }

    #[test]
    fn a_number_that_changed_under_the_accepted_dialog_is_not_sent() {
        let runtime = Runtime::new().unwrap();
        let web = r#"{"metadata":{"name":"web","uid":"u-1"},"spec":{"replicas":8}}"#;
        let (url, requests) = stub(200, web);
        let path = scratch("late");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let outcome = runtime.block_on(ops.apply(&scale(2, 3))).unwrap();
        let says = "lab/web has 8 pods set now, not 2. Close this and choose the number again.";
        assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
        assert!(requests.try_iter().all(|r| r.starts_with("GET ")));
        // `sending` first: leaving k8rs during the read must not lose the try.
        let refused = format!("refused: {says}");
        assert_eq!(outcomes(&path), ["sending", refused.as_str()]);
        clean(&path);
    }

    #[test]
    fn a_rollout_paused_under_the_accepted_dialog_is_not_restarted() {
        let runtime = Runtime::new().unwrap();
        let mut reads = 0;
        let (url, requests) = stub_with(move |request| {
            reads += usize::from(request.starts_with("GET "));
            match reads {
                0 | 1 => (200, WEB),
                _ => (200, PAUSED),
            }
        });
        let path = scratch("paused-late");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        assert!(runtime.block_on(ops.check(&op())).unwrap().verdict.allowed);
        assert_eq!(requests.try_iter().count(), 2);
        let outcome = runtime.block_on(ops.apply(&op())).unwrap();
        let says = "The rollout of lab/web is paused, so a restart would do nothing until it is \
                    resumed.";
        assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
        assert!(requests.try_iter().all(|r| r.starts_with("GET ")));
        let lines = outcomes(&path);
        assert_eq!(
            lines[1..],
            ["sending".to_owned(), format!("refused: {says}")]
        );
        clean(&path);
    }

    #[test]
    fn a_restart_that_would_do_something_else_than_was_said_is_not_sent() {
        let runtime = Runtime::new().unwrap();
        const RECREATE: &str = r#"{"metadata":{"name":"web","uid":"u-1"},
            "spec":{"replicas":2,"strategy":{"type":"Recreate"}}}"#;
        const MORE: &str = r#"{"metadata":{"name":"web","uid":"u-1"},"spec":{"replicas":3}}"#;
        const ALL: &str = r#"{"metadata":{"name":"web","uid":"u-1"},"spec":{"replicas":2,
            "strategy":{"rollingUpdate":{"maxUnavailable":"100%"}}}}"#;
        let says = "A restart of lab/web would now do something else than it says above, so it \
                    was not sent. Close this and choose restart again.";
        for (later, ok, message) in [
            (RECREATE, false, says),
            (MORE, false, says),
            (ALL, false, says),
            (WEB, true, "Done."),
        ] {
            let mut reads = 0;
            let (url, requests) = stub_with(move |request| {
                reads += usize::from(request.starts_with("GET "));
                (200, if reads < 2 { WEB } else { later })
            });
            let path = scratch("said");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let checked = runtime.block_on(ops.check(&op())).unwrap();
            assert_eq!(checked.consequence.as_deref(), Some(TOLD));
            assert_eq!(requests.try_iter().count(), 2);
            let outcome = runtime.block_on(ops.apply(&op())).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (ok, message));
            let sent = requests.try_iter().filter(|r| r.starts_with("PATCH "));
            assert_eq!(sent.count(), usize::from(ok));
            let line = if ok {
                "Done.".into()
            } else {
                format!("refused: {says}")
            };
            assert_eq!(outcomes(&path)[1..], ["sending".to_owned(), line]);
            clean(&path);
        }
    }

    #[test]
    fn a_restart_whose_sentence_was_never_shown_is_not_sent() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub(200, WEB);
        let path = scratch("unsaid");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let unsaid = Op::restart(op().target().clone());
        assert!(!runtime.block_on(ops.apply(&unsaid)).unwrap().ok);
        assert!(requests.try_iter().all(|r| r.starts_with("GET ")));
        clean(&path);
    }

    #[test]
    fn a_refused_scale_names_the_scale_right_and_an_object_made_anew() {
        let denied = r#"deployments.apps "web" is forbidden: User "u" cannot patch resource "deployments/scale" in API group "apps""#;
        assert_eq!(
            verdict(&scale(2, 3), Err(api_error(403, denied))).message,
            "You may not do this: 403, patch deployments/scale in namespace lab."
        );
        // The answer of a v1.37.0 server.
        let anew = r#"Operation cannot be fulfilled on deployments/scale.apps "web": Precondition failed: UID in precondition: u-1, UID in object meta: u-2"#;
        assert_eq!(
            outcome(&scale(2, 3), Err(api_error(409, anew))).message,
            "Not done.\nlab/web was deleted and made again since you chose it. \
             Close this and choose it again."
        );
    }

    #[test]
    fn the_current_number_is_read_from_the_object_that_was_chosen() {
        let runtime = Runtime::new().unwrap();
        for (body, says) in [
            (
                r#"{"metadata":{"name":"web","uid":"u-1"},"spec":{"replicas":250}}"#,
                Ok(250),
            ),
            (
                r#"{"metadata":{"name":"web","uid":"u-1"},"spec":{}}"#,
                Ok(1),
            ),
            (
                r#"{"metadata":{"name":"web","uid":"u-2"},"spec":{"replicas":2}}"#,
                Err("lab/web was deleted and made again since you chose it. \
                     Close this and choose it again."),
            ),
        ] {
            let (url, requests) = stub(200, body);
            let config = kube::Config::new(url.parse().unwrap());
            let read = runtime.block_on(async {
                let client = Client::try_from(config).unwrap();
                current_pods(&client, op().target()).await
            });
            assert_eq!(read, says.map_err(str::to_owned));
            let request = requests.recv().unwrap();
            assert!(request.starts_with("GET /apis/apps/v1/namespaces/lab/deployments/web"));
            assert!(!request.contains("/scale"), "{request}");
        }
    }

    #[test]
    fn an_operation_is_named_for_the_status_line() {
        assert_eq!(op().what(), "restart");
        assert_eq!(scale(2, 3).what(), "scaling to 3");
    }

    #[test]
    fn every_workload_has_its_own_command_and_resource() {
        for (kind, plural) in [
            (Workload::Deployment, "deployments"),
            (Workload::StatefulSet, "statefulsets"),
            (Workload::DaemonSet, "daemonsets"),
        ] {
            assert_eq!(kind.resource().plural, plural);
            assert_eq!(format!("{}s", kind.restart_command()), {
                format!("kubectl rollout restart {plural}")
            });
        }
    }
}
