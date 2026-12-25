#![allow(clippy::disallowed_methods)]

use anyhow::Result;
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::jiff::Timestamp;
use k8s_openapi::serde_json::{Value, json};
use kube::api::{ApiResource, DynamicObject, Patch, PatchParams};
use kube::{Api, Client};

use crate::audit::{AuditEntry, AuditLog};
use crate::k8s::{API_TIMEOUT, ApiFailure, Failure, ShellCommand, bounded, named_command, within};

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

    fn resource(self) -> ApiResource {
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
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    RolloutRestart {
        kind: Workload,
        namespace: String,
        name: String,
        uid: String,
    },
}

impl Op {
    pub fn kubectl(&self) -> ShellCommand {
        let Self::RolloutRestart {
            kind,
            namespace,
            name,
            ..
        } = self;
        let flags = ShellCommand::default().namespace(Some(namespace));
        named_command(kind.restart_command(), &[name], flags)
    }
}

// What the API server says to the dry-run. In both messages the server's reason follows the
// sentence of docs/screens.md after a line break.
#[derive(Debug, PartialEq)]
pub struct Verdict {
    pub allowed: bool,
    pub message: String,
}

#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub ok: bool,
    pub message: String,
}

pub struct Ops {
    context: String,
    client: Client,
    audit: AuditLog,
}

const FIELD_MANAGER: &str = "k8rs";
const RESTARTED_AT: &str = "kubectl.kubernetes.io/restartedAt";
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

    pub async fn dry_run(&self, op: &Op) -> Result<Verdict> {
        tokio::task::block_in_place(|| self.audit.check())?;
        let verdict = verdict(op, self.send(op, true).await);
        self.record(op, &format!("dry-run: {}", verdict.message))?;
        Ok(verdict)
    }

    // The line before the call is what a full disk, a crash or Ctrl+C cannot take away (decision 016).
    pub async fn apply(&self, op: &Op) -> Result<Outcome> {
        self.record(op, "sending")?;
        let mut outcome = outcome(op, self.send(op, false).await);
        if let Err(err) = self.record(op, &outcome.message) {
            let reason = bounded(&format!("{err:#}"));
            outcome.message = format!(
                "{}\nThe audit log has no line for this result: {reason}",
                outcome.message
            );
        }
        Ok(outcome)
    }

    pub fn cancel(&self, op: &Op) -> Result<()> {
        self.record(op, "cancelled")
    }

    async fn send(&self, op: &Op, dry_run: bool) -> kube::Result<DynamicObject> {
        let Op::RolloutRestart {
            kind,
            namespace,
            name,
            uid,
        } = op;
        let api: Api<DynamicObject> =
            Api::namespaced_with(self.client.clone(), namespace, &kind.resource());
        let params = PatchParams {
            dry_run,
            field_manager: Some(FIELD_MANAGER.into()),
            ..PatchParams::default()
        };
        let patch = Patch::Strategic(restart_patch(uid, Timestamp::now()));
        // The client is the one of the watches, whose own limit is minutes long.
        within(API_TIMEOUT, api.patch(name, &params, &patch)).await
    }

    fn record(&self, op: &Op, outcome: &str) -> Result<()> {
        let Op::RolloutRestart {
            kind,
            namespace,
            name,
            ..
        } = op;
        let entry = AuditEntry {
            at: Timestamp::now(),
            context: self.context.clone(),
            namespace: Some(namespace.clone()),
            kind: kind.resource().kind,
            name: name.clone(),
            kubectl: op.kubectl().to_string(),
            outcome: outcome.replace('\n', " "),
        };
        // The disk may be slow; the other tasks of this thread go on meanwhile.
        tokio::task::block_in_place(|| self.audit.append(&entry))
    }
}

// The server refuses to change a uid, so an object made anew under the same name is left alone.
fn restart_patch(uid: &str, now: Timestamp) -> Value {
    json!({
        "metadata": { "uid": uid },
        "spec": { "template": { "metadata": { "annotations": { RESTARTED_AT: now.to_string() } } } },
    })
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
    let failure = Failure::from_error(&err.into());
    match failure.kind {
        ApiFailure::Denied if missing_right => {
            let Op::RolloutRestart {
                kind, namespace, ..
            } = op;
            let resource = kind.resource().plural;
            let text =
                format!("You may not do this: 403, patch {resource} in namespace {namespace}.");
            Refusal::NotAllowed(bounded(&text))
        }
        ApiFailure::LoginExpired => Refusal::Rejected(failure.text),
        _ if answered => Refusal::Rejected(failure.text),
        _ if failed => Refusal::Failed(failure.text),
        _ => Refusal::NoAnswer(failure.text),
    }
}

fn verdict(op: &Op, result: kube::Result<DynamicObject>) -> Verdict {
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

fn outcome(op: &Op, result: kube::Result<DynamicObject>) -> Outcome {
    let message = match result.map_err(|err| refusal(op, err)) {
        Ok(_) => {
            return Outcome {
                ok: true,
                message: "Done.".into(),
            };
        }
        Err(Refusal::NotAllowed(text)) => text,
        Err(Refusal::Rejected(reason)) => format!("Not done.\n{reason}"),
        Err(Refusal::Failed(reason) | Refusal::NoAnswer(reason)) => {
            format!("{NO_ANSWER}\n{reason}")
        }
    };
    Outcome { ok: false, message }
}
// --- END FEATURE: write-gate ---

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;
    use tokio::runtime::Runtime;

    fn op() -> Op {
        Op::RolloutRestart {
            kind: Workload::Deployment,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u-1".into(),
        }
    }

    // A local API server that gives every request the same answer; the receiver gets each request.
    fn stub(code: u16, body: &'static str) -> (String, Receiver<String>) {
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

    #[test]
    fn a_restart_is_tried_then_sent_and_leaves_a_line_before_and_after_the_call() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub(200, OBJECT);
        let path = scratch("done");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        assert!(runtime.block_on(ops.dry_run(&op())).unwrap().allowed);
        let tried = requests.recv().unwrap();
        assert!(tried.starts_with("PATCH /apis/apps/v1/namespaces/lab/deployments/web?"));
        assert!(tried.contains("dryRun=All"), "{tried}");
        assert!(runtime.block_on(ops.apply(&op())).unwrap().ok);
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
            let (url, requests) = stub(code, body);
            let path = scratch(&code.to_string());
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let outcome = runtime.block_on(ops.apply(&op())).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
            assert_eq!(requests.try_iter().count(), 1);
            assert_eq!(outcomes(&path), ["sending", &says.replace('\n', " ")]);
            clean(&path);
        }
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
