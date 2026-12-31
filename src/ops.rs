#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use anyhow::Result;
use futures::future::BoxFuture;
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::certificates::v1::{
    CertificateSigningRequest, CertificateSigningRequestCondition,
};
use k8s_openapi::api::core::v1::{Node, Pod};
use k8s_openapi::api::policy::v1::PodDisruptionBudget;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::jiff::Timestamp;
use k8s_openapi::serde::de::DeserializeOwned;
use k8s_openapi::serde_json::{Value, from_value, json, to_value};
use kube::api::{
    ApiResource, AttachParams, AttachedProcess, DeleteParams, DynamicObject, EvictParams,
    ListParams, Patch, PatchParams, PostParams, Preconditions, Resource,
};
use kube::core::Request;
use kube::{Api, Client};
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::approve::{Approval, approval};
use crate::audit::{AuditEntry, AuditLog, escape_hidden, name_on_screen, told_name};
use crate::changes::{Changes, first_pod, settings, told};
use crate::cronjob::{JobRun, creating, job_body, running_now, suspending};
use crate::delete;
use crate::drain::{NodeDrain, PodRef, Room, room_for, would_be_lost};
use crate::evict::{Halt, Plan, unless_quit};
use crate::follow::rollout;
use crate::forward::{Forward, Trouble, Tunnel};
use crate::k8s::{
    API_TIMEOUT, ApiFailure, ContextId, Failure, PAGE_SIZE, ShellCommand, bounded, classify,
    cordoned, cut_text, named_command, slim, slim_pdb, within,
};
use crate::login::{Gate, InVain};
use crate::owner::{
    Owner, PodOwner, REPLICA_SET, REPLICA_SET_GONE, REPLICA_SETS, ReplicaSets, not_allowed_or,
    owner_of, read_owner, read_version, read_versions,
};
use crate::restart::{consequence, pods};
use crate::scale::{deletes_disks, disks_consequence, scale_consequence};
use crate::shell::{End, Shell};
use crate::ui::{fit_start, fit_text};
use crate::undo::{FailingPod, GoBack, choose, go_back, not_read_yet, ready, revision};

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

    fn edit_command(self) -> &'static str {
        match self {
            Self::Deployment => "kubectl edit deployment",
            Self::StatefulSet => "kubectl edit statefulset",
            Self::DaemonSet => "kubectl edit daemonset",
        }
    }
}

// An object that holds values k8rs hides, so its Debug prints nothing of it.
#[derive(Clone, PartialEq)]
pub struct Edited(pub Arc<Value>);

impl std::fmt::Debug for Edited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Edited")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    RolloutRestart {
        target: Target,
        // What the dialog said it will do; when that is no longer so, it is not sent.
        told: Option<String>,
    },
    RolloutUndo {
        target: Target,
        // In Problems; it has to be of the newest version, or going back is no help to it.
        pod: Option<FailingPod>,
        // What the dialog said; nothing before the check, and nothing else is ever sent.
        to: Option<GoBack>,
    },
    // `from` is the number the user saw; another one by now is refused, at the dry-run and before the write.
    Scale {
        target: Target,
        from: i32,
        to: i32,
        // The user was told that disks are deleted, and typed the name.
        disks_go: bool,
    },
    // The whole object as the user left it, and as it was opened: it is sent only while nothing but
    // the status is another one.
    Replace {
        target: Target,
        from: Edited,
        object: Edited,
    },
    DeletePod {
        namespace: String,
        name: String,
        uid: String,
        // The user was told that nothing starts it again.
        gone: bool,
    },
    Cordon {
        node: String,
        uid: String,
        // `false` opens it again.
        cordon: bool,
    },
    // The row the user saw decides which of the two it is.
    Suspend {
        namespace: String,
        name: String,
        uid: String,
        // `false` resumes it.
        suspend: bool,
        // What the dialog said, as for a restart: the schedule may be another one by now.
        told: Option<String>,
    },
    // Creates one Job from the CronJob's template.
    RunNow {
        namespace: String,
        name: String,
        uid: String,
        // Known once it was read; the Job keeps that name from then on.
        run: Option<Box<JobRun>>,
    },
    // Never sent as one call: `evict::drain` closes the node, then evicts pod by pod.
    Drain {
        node: String,
        uid: String,
    },
    // Never sent as one call: `open_shell` connects, and the shell gets the terminal.
    Exec {
        namespace: String,
        pod: String,
        uid: String,
        container: String,
        // Each word as it is; no shell reads it on the way.
        command: Vec<String>,
    },
    // Never sent as one call: `open_forward` listens, and every connection is one of its own.
    PortForward {
        namespace: String,
        pod: String,
        uid: String,
        // The pod's port and the one on this computer; 0 until it was typed.
        remote: u16,
        local: u16,
    },
    // What the request asks for never changes under one uid.
    ApproveCsr {
        name: String,
        uid: String,
        // Known once it was read; every audit line from then on says it.
        approval: Option<Box<Approval>>,
    },
    // One pod of a drain of `node`.
    Evict {
        node: String,
        pod: PodRef,
    },
}

// An object's name for a sentence on the screen, never for a call: it is cleaned and cut.
pub fn object_label(namespace: &str, name: &str) -> String {
    fit_text(&bounded(&format!("{namespace}/{name}")), LABEL_MAX)
}

// What a write changes, whatever its kind.
pub struct ObjectRef<'a> {
    resource: ApiResource,
    // A node has none.
    pub namespace: Option<&'a str>,
    pub name: &'a str,
    uid: &'a str,
}

// Such names differ at the end, so a long one keeps it.
pub fn job_label(namespace: &str, name: &str) -> String {
    fit_start(&bounded(&format!("{namespace}/{name}")), LABEL_MAX)
}

fn jobs() -> ApiResource {
    ApiResource::erase::<Job>(&())
}

impl<'a> ObjectRef<'a> {
    fn of<K: Resource<DynamicType = ()>>(
        namespace: Option<&'a str>,
        name: &'a str,
        uid: &'a str,
    ) -> Self {
        Self {
            resource: ApiResource::erase::<K>(&()),
            namespace,
            name,
            uid,
        }
    }

    pub fn kind(&self) -> &str {
        &self.resource.kind
    }

    pub fn has_uid(&self, uid: &str) -> bool {
        self.uid == uid
    }

    pub fn label(&self) -> String {
        match self.namespace {
            Some(namespace) => object_label(namespace, self.name),
            None => node_label(self.name),
        }
    }
}

pub fn node_label(name: &str) -> String {
    fit_text(&told_name(name), LABEL_MAX)
}

impl Target {
    pub fn object(&self) -> ObjectRef<'_> {
        ObjectRef {
            resource: self.kind.resource(),
            namespace: Some(&self.namespace),
            name: &self.name,
            uid: &self.uid,
        }
    }

    pub fn label(&self) -> String {
        self.object().label()
    }
}

impl Op {
    // Nothing was told yet: the check brings the sentence.
    pub fn restart(target: Target) -> Self {
        let told = None;
        Self::RolloutRestart { target, told }
    }

    // The workload whose pods it replaces or counts.
    pub fn workload(&self) -> Option<&Target> {
        match self {
            Self::RolloutRestart { target, .. }
            | Self::RolloutUndo { target, .. }
            | Self::Scale { target, .. } => Some(target),
            _ => None,
        }
    }

    fn edited(&self) -> Option<&Target> {
        match self {
            Self::Replace { target, .. } => Some(target),
            _ => None,
        }
    }

    pub fn object(&self) -> ObjectRef<'_> {
        match self {
            Self::RolloutRestart { target, .. }
            | Self::RolloutUndo { target, .. }
            | Self::Replace { target, .. }
            | Self::Scale { target, .. } => target.object(),
            Self::DeletePod {
                namespace,
                name,
                uid,
                ..
            }
            | Self::Exec {
                namespace,
                pod: name,
                uid,
                ..
            }
            | Self::PortForward {
                namespace,
                pod: name,
                uid,
                ..
            } => ObjectRef::of::<Pod>(Some(namespace), name, uid),
            Self::Evict { pod, .. } => {
                ObjectRef::of::<Pod>(Some(&pod.namespace), &pod.name, &pod.uid)
            }
            Self::Cordon { node, uid, .. } | Self::Drain { node, uid } => {
                ObjectRef::of::<Node>(None, node, uid)
            }
            Self::Suspend {
                namespace,
                name,
                uid,
                ..
            }
            | Self::RunNow {
                namespace,
                name,
                uid,
                ..
            } => ObjectRef::of::<CronJob>(Some(namespace), name, uid),
            Self::ApproveCsr { name, uid, .. } => {
                ObjectRef::of::<CertificateSigningRequest>(None, name, uid)
            }
        }
    }

    // For the keys and the title.
    pub fn verb(&self) -> &'static str {
        match self {
            Self::RolloutRestart { .. } => "restart",
            Self::RolloutUndo { .. } => "go back",
            Self::Scale { .. } => "scale",
            Self::Replace { .. } => "edit",
            Self::DeletePod { .. } => "delete",
            Self::Cordon { cordon: true, .. } => "cordon",
            Self::Cordon { cordon: false, .. } => "uncordon",
            Self::Suspend { suspend: true, .. } => "suspend",
            Self::Suspend { suspend: false, .. } => "resume",
            Self::RunNow { .. } => "run now",
            Self::Drain { .. } => "drain",
            Self::Evict { .. } => "evict",
            Self::Exec { .. } => "open",
            Self::PortForward { .. } => "forward",
            Self::ApproveCsr { .. } => "approve",
        }
    }

    // What its audit lines say besides the name of the object.
    fn about(&self) -> Option<String> {
        match self {
            Self::ApproveCsr { approval, .. } => approval.as_ref().map(|a| a.about()),
            Self::RunNow { run, .. } => run.as_ref().map(|run| format!("Job {:?}", run.name)),
            _ => None,
        }
    }

    // As in "the restart of lab/web".
    pub fn what(&self) -> String {
        match self {
            Self::RolloutRestart { .. } => "restart".into(),
            Self::RolloutUndo { .. } => "rollback".into(),
            Self::Scale { to, .. } => format!("scaling to {to}"),
            Self::DeletePod { .. } => "deletion".into(),
            Self::Replace { .. }
            | Self::Cordon { .. }
            | Self::Drain { .. }
            | Self::PortForward { .. } => self.verb().into(),
            Self::Suspend { suspend: true, .. } => "suspension".into(),
            Self::Suspend { suspend: false, .. } => "resumption".into(),
            Self::RunNow { .. } => "manual run".into(),
            Self::Evict { .. } => "eviction".into(),
            Self::Exec { .. } => "shell".into(),
            Self::ApproveCsr { .. } => "approval".into(),
        }
    }

    // The Job of a manual run, once it has a name.
    fn job(&self) -> Option<String> {
        match self {
            Self::RunNow {
                namespace,
                run: Some(run),
                ..
            } => Some(job_label(namespace, &run.name)),
            _ => None,
        }
    }

    pub fn created_job(&self) -> Option<String> {
        self.job().map(|job| format!("Created the Job {job}."))
    }

    // Said without an answer, also after k8rs or the context was left, so it names no key or view.
    pub fn maybe_created_job(&self) -> Option<String> {
        let then = "may have been created; look for it before you try again";
        self.job().map(|job| format!("The Job {job} {then}"))
    }

    // For the status line, once the API server took it.
    pub fn accepted(&self) -> String {
        if let Some(created) = self.created_job() {
            return format!("{created} :jobs shows it.");
        }
        let name = self.object().label();
        match self {
            Self::RolloutUndo { to: Some(to), .. } => {
                format!("{name} goes back to revision {}", to.revision)
            }
            Self::DeletePod { .. } => format!("{name} is being deleted"),
            Self::ApproveCsr { .. } => format!("{name} was approved"),
            Self::Cordon { cordon: true, .. } => format!("{name} is closed to new pods"),
            Self::Cordon { cordon: false, .. } => format!("{name} takes new pods again"),
            Self::Suspend { suspend: true, .. } => format!("{name} is suspended."),
            Self::Suspend { suspend: false, .. } => format!("{name} starts Jobs again."),
            Self::PortForward { remote, local, .. } => {
                format!("127.0.0.1:{local} now leads to port {remote} of {name}")
            }
            _ => format!("{name}: {} accepted", self.what()),
        }
    }

    // What a role has to name for the right to it.
    fn right(&self) -> &'static str {
        match self {
            Self::DeletePod { .. } => "delete",
            Self::Evict { .. }
            | Self::Exec { .. }
            | Self::PortForward { .. }
            | Self::RunNow { .. } => "create",
            Self::Replace { .. } => "update",
            _ => "patch",
        }
    }

    fn resource(&self) -> String {
        let resource = self.object().resource.plural;
        match self {
            Self::Scale { .. } => format!("{resource}/scale"),
            Self::Evict { .. } => format!("{resource}/eviction"),
            Self::Exec { .. } => format!("{resource}/exec"),
            Self::PortForward { .. } => format!("{resource}/portforward"),
            Self::ApproveCsr { .. } => format!("{resource}/approval"),
            Self::RunNow { .. } => jobs().plural,
            _ => resource,
        }
    }

    pub fn kubectl(&self) -> ShellCommand {
        let object = self.object();
        // kubectl has no command for one eviction, so its line names the drain it belongs to.
        let (name, namespace) = match self {
            Self::Evict { node, .. } => (node.as_str(), None),
            // Before the `--`, so it is with the flags.
            Self::Exec { pod, .. } => (pod.as_str(), None),
            _ => (object.name, object.namespace),
        };
        let (command, flags) = match self {
            Self::RolloutRestart { target, .. } => {
                (target.kind.restart_command(), ShellCommand::default())
            }
            Self::RolloutUndo { to, .. } => (
                "kubectl rollout undo deployment",
                revision_flag(to.as_ref()),
            ),
            Self::Scale { target, to, .. } => {
                let number = ShellCommand::default().word(&format!("--replicas={to}"));
                (target.kind.scale_command(), number)
            }
            Self::Replace { target, .. } => (target.kind.edit_command(), ShellCommand::default()),
            Self::DeletePod { .. } => ("kubectl delete pod", ShellCommand::default()),
            Self::ApproveCsr { .. } => ("kubectl certificate approve", ShellCommand::default()),
            Self::Cordon { cordon: true, .. } => ("kubectl cordon", ShellCommand::default()),
            Self::Cordon { cordon: false, .. } => ("kubectl uncordon", ShellCommand::default()),
            Self::Drain { .. } | Self::Evict { .. } => {
                ("kubectl drain", " --ignore-daemonsets".into())
            }
            Self::Suspend { suspend, .. } => return suspend_command(&object, *suspend),
            Self::RunNow { run, .. } => {
                let job: Vec<&str> = run.iter().map(|run| run.name.as_str()).collect();
                let flags = ShellCommand::default().word(&format!("--from=cronjob/{name}"));
                return named_command("kubectl create job", &job, flags.namespace(namespace));
            }
            Self::Exec {
                container, command, ..
            } => {
                let flags = ShellCommand::default().namespace(object.namespace);
                let flags = flags.then(" -c").word(container).then(" --");
                let flags = command.iter().fold(flags, |all, word| all.word(word));
                ("kubectl exec -it", flags)
            }
            Self::PortForward { remote, local, .. } => {
                return forward_command(&object, *remote, *local);
            }
        };
        named_command(command, &[name], flags.namespace(namespace))
    }
}

// None before the check has said which version it is.
fn revision_flag(to: Option<&GoBack>) -> ShellCommand {
    let flags = ShellCommand::default();
    match to {
        Some(to) => flags.word(&format!("--to-revision={}", to.revision)),
        None => flags,
    }
}

fn suspend_command(cronjob: &ObjectRef, suspend: bool) -> ShellCommand {
    let patch = json!({ "spec": { "suspend": suspend } }).to_string();
    let flags = ShellCommand::default().namespace(cronjob.namespace);
    let flags = flags.then(" -p").word(&patch);
    named_command("kubectl patch cronjob", &[cronjob.name], flags)
}

// Without the ports while they are not both typed.
fn forward_command(pod: &ObjectRef, remote: u16, local: u16) -> ShellCommand {
    let ports = (remote != 0 && local != 0).then(|| format!("{local}:{remote}"));
    let name = format!("pod/{}", pod.name);
    let words: Vec<String> = std::iter::once(name).chain(ports).collect();
    let flags = ShellCommand::default().namespace(pod.namespace);
    named_command("kubectl port-forward", &words, flags)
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
    // What stands behind the pod that would be deleted.
    pub owner: Option<Owner>,
    // The version a rollout undo goes back to.
    pub undo: Option<Box<GoBack>>,
    // It cannot be undone, so `Enter` is not enough.
    pub needs_name: bool,
    // What a drain would do, also when it is refused.
    pub plan: Option<Box<Plan>>,
    // Whose certificate an approval would sign.
    pub approval: Option<Box<Approval>>,
    // The Job that a run now would create.
    pub run: Option<Box<JobRun>>,
    // What an edit changes, once Kubernetes would take it.
    pub changes: Option<Changes>,
    pub verdict: Verdict,
}

#[derive(Default)]
struct Told {
    text: String,
    needs_name: bool,
    owner: Option<Owner>,
    // With the change that does it.
    undo: Option<(GoBack, Value)>,
    // What an edit, an approval or a run now sends.
    body: Option<Value>,
    approval: Option<Approval>,
    run: Option<JobRun>,
}

impl Told {
    fn of(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }

    fn patch(&self) -> Option<&Value> {
        let undo = self.undo.as_ref().map(|(_, patch)| patch);
        undo.or(self.body.as_ref())
    }

    fn undo(&self) -> Option<&GoBack> {
        self.undo.as_ref().map(|(to, _)| to)
    }
}

#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub ok: bool,
    // What a restart or an undo made of the pod template, see `Rollout`.
    pub template: Option<u64>,
    pub message: String,
}

impl Outcome {
    pub fn done() -> Self {
        Self {
            ok: true,
            template: None,
            message: DONE.into(),
        }
    }

    pub fn refused(message: String) -> Self {
        Self {
            ok: false,
            template: None,
            message,
        }
    }
}

pub struct Ops {
    context: ContextId,
    // See `Cluster.off_current`.
    off_current: bool,
    client: Client,
    shells: Client,
    // Of a user with a login program; the session keeps it.
    login: Weak<Gate>,
    in_vain: Mutex<InVain>,
    audit: AuditLog,
}

// Why an object is not known to be the one that was chosen, as a sentence for the user.
enum Astray {
    // Or another one has its name now.
    Gone(String),
    Unread(String),
}

// A read that has to be awaited before the connection it came with is used.
type StillIt<'a> = BoxFuture<'a, Result<(), Astray>>;

// So the user does not wait twice for a silent cluster; an open forward has to know, and may wait.
const LATE_READ: Duration = Duration::from_secs(2);
const LABEL_MAX: usize = 60;
const SHELL_BUFFER: usize = 64 * 1024;
const FIELD_MANAGER: &str = "k8rs";
const RESTARTED_AT: &str = "kubectl.kubernetes.io/restartedAt";
const CONFLICT: u16 = 409;
const TOO_MANY: u16 = 429;
const BUDGETS: &str = "poddisruptionbudgets";
const NO_CALL: &str = "it is not sent as one call";
const DONE: &str = "Done.";
const NOT_DONE: &str = "Not done.";
// How the first line of a message ends when a read or a dry-run failed.
pub const NOTHING: &str = "Nothing was changed.";
const UNCHANGED: &str = "nothing was changed.";
const CLOSED_ALREADY: &str = "The node is closed already. Each eviction gets its own dry-run.";
const DISKS_GO_NOW: &str = "Kubernetes would now delete the disks of the pods that stop; that was not so when you were asked. Close this and choose the number again.";
const DISKS_BY_EDIT: &str = "This would also delete the disks of the pods that stop, so nothing was changed.\nSet the number of pods with s (scale): it asks for the name first.";
const NO_VERSION: &str = "Kubernetes gave no version of it, so it cannot be edited safely.";
const NO_CHANGE: &str = "Kubernetes would change nothing, so nothing was sent.";
const GONE_ON: &str = "Going back would now do something else than it says above, so it was not sent. Close this and choose it again.";
const NO_ANSWER: &str = "No answer. It may have been done; check the list before you try again.";

// What `work` gave, or nothing when `stop` came first.
pub async fn unless<T>(stop: impl Future<Output = ()>, work: impl Future<Output = T>) -> Option<T> {
    tokio::pin!(stop);
    let done = tokio::select! {
        biased;
        () = &mut stop => return None,
        done = work => done,
    };
    // It may have come after it was asked in the poll that ended the work: ask once more.
    tokio::select! {
        biased;
        () = &mut stop => None,
        () = std::future::ready(()) => Some(done),
    }
}

impl Ops {
    // `client` must not repeat a request by itself, as `Cluster.client` does; `watch_client` does not.
    pub fn new(context: ContextId, client: Client, audit: AuditLog) -> Self {
        Self {
            context,
            off_current: false,
            shells: client.clone(),
            client,
            login: Weak::new(),
            in_vain: Mutex::default(),
            audit,
        }
    }

    pub fn context(&self) -> &ContextId {
        &self.context
    }

    pub fn with_off_current(self, off_current: bool) -> Self {
        Self {
            off_current,
            ..self
        }
    }

    // `client` has to notice a connection that went silent, as `Cluster.shell_client` does.
    pub fn with_shells(self, client: Client) -> Self {
        Self {
            shells: client,
            ..self
        }
    }

    pub fn with_login(self, login: Option<&Arc<Gate>>) -> Self {
        Self {
            login: login.map(Arc::downgrade).unwrap_or_default(),
            ..self
        }
    }

    // Of every call that can tell a refused login: then the next poll of a drain or connection of a
    // forward does not run the login program again; only a key opens the gate. Not of the connection
    // to a pod: its 401 may be one of the kubelet, and a forward reads the pod after it. It takes
    // the answer and not the call: futures around the calls made a drain overflow the stack.
    fn heard<T>(&self, answer: kube::Result<T>) -> kube::Result<T> {
        let Some(gate) = self.login.upgrade() else {
            return answer;
        };
        match &answer {
            Ok(_) => self.in_vain().went_well(),
            Err(err) => tokio::task::block_in_place(|| {
                if self.ends_login(err, &gate) {
                    gate.close();
                }
            }),
        }
        answer
    }

    fn ends_login(&self, err: &kube::Error, gate: &Gate) -> bool {
        // The server took the login and said no, for example to a changed object.
        let is_answer = matches!(err, kube::Error::Api(s) if (400..500).contains(&s.code));
        match classify(err) {
            ApiFailure::LoginExpired | ApiFailure::LoginNeeded => true,
            _ => !is_answer && self.in_vain().is_enough(gate, Instant::now()),
        }
    }

    fn in_vain(&self) -> MutexGuard<'_, InVain> {
        self.in_vain.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // Of the open object, as JSON: a typed one would lose the fields this k8rs does not know.
    pub async fn current_object(&self, target: &Target) -> Result<DynamicObject, String> {
        let chosen = target.object();
        self.read(api(&self.client, &chosen), &chosen).await
    }

    // The number a scale starts from.
    pub async fn current_pods(&self, target: &Target) -> Result<i32, String> {
        let object = self.current_object(target).await?;
        Ok(i32::try_from(pods(&object.data)).unwrap_or(i32::MAX))
    }

    async fn read<K>(&self, api: Api<K>, chosen: &ObjectRef<'_>) -> Result<K, String>
    where
        K: Resource + Clone + DeserializeOwned + std::fmt::Debug,
    {
        let read = within(API_TIMEOUT, api.get(chosen.name)).await;
        chosen_one(self.heard(read), chosen)
    }

    // The dry-run, after a read that says what the change will do or why it would be pointless.
    pub async fn check(&self, op: &Op) -> Result<Checked> {
        match op {
            Op::Drain { .. } => return self.check_drain(op).await,
            Op::Replace { .. } => return self.check_edit(op).await,
            _ => {}
        }
        let (told, verdict) = match self.consequence(op).await {
            Ok(told) => {
                // A stop that came with the answer of the read is seen before the dry-run goes out.
                tokio::task::yield_now().await;
                let op = as_told(op, &told);
                let verdict = self.try_out(&op, told.patch()).await?;
                (Some(told), verdict)
            }
            Err(message) => {
                self.record(op, &format!("refused: {message}"))?;
                let allowed = false;
                (None, Verdict { allowed, message })
            }
        };
        Ok(Checked {
            replica_sets: Ok(HashMap::new()),
            needs_name: told.as_ref().is_some_and(|told| told.needs_name),
            owner: told.as_ref().and_then(|told| told.owner.clone()),
            undo: told.as_ref().and_then(Told::undo).cloned().map(Box::new),
            approval: told.as_ref().and_then(|t| t.approval.clone()).map(Box::new),
            run: told.as_ref().and_then(|t| t.run.clone()).map(Box::new),
            consequence: told.map(|told| told.text),
            plan: None,
            changes: None,
            verdict,
        })
    }

    // What it changes is known only from the answer to the dry-run: the server fills in the rest.
    async fn check_edit(&self, op: &Op) -> Result<Checked> {
        let now = self.start_of_edit(op).await;
        // Without its line nothing is sent, so nothing is tried either.
        tokio::task::block_in_place(|| self.audit.check())?;
        let refused = |message| ("refused", message);
        let tried = match now.map_err(refused) {
            Ok((now, body)) => match self.heard(self.replace(op, Some(&body), true).await) {
                Ok(made) => compare(op, &now, &made).map_err(refused),
                Err(err) => Err(("dry-run", verdict(op, Err(err)).message)),
            },
            Err(why) => Err(why),
        };
        let (changes, told, verdict, lead) = match tried {
            Ok((changes, told)) => (Some(changes), told, verdict(op, Ok(())), "dry-run"),
            Err((lead, message)) => {
                let allowed = false;
                (None, None, Verdict { allowed, message }, lead)
            }
        };
        self.record(op, &format!("{lead}: {}", verdict.message))?;
        Ok(Checked {
            replica_sets: Ok(HashMap::new()),
            consequence: told,
            owner: None,
            undo: None,
            needs_name: false,
            plan: None,
            approval: None,
            run: None,
            changes,
            verdict,
        })
    }

    // The object, while it is still as the user was given it, and what to send in its place. The
    // status changes all the time, most of all while something is broken, so only the settings count.
    async fn start_of_edit(&self, op: &Op) -> Result<(Value, Value), String> {
        let chosen = op.object();
        let now: DynamicObject = self.read(api(&self.client, &chosen), &chosen).await?;
        let version = now.metadata.resource_version.clone().unwrap_or_default();
        let now = to_value(&now).map_err(|err| err.to_string())?;
        let Op::Replace { from, object, .. } = op else {
            return Err("not an edit".into());
        };
        if settings(&now) != settings(&from.0) {
            return Err(changed_meanwhile(&chosen));
        }
        // Without it the server would overwrite whatever is there.
        if version.is_empty() {
            return Err(NO_VERSION.into());
        }
        let mut body = Value::clone(&object.0);
        body["metadata"]["uid"] = chosen.uid.into();
        body["metadata"]["resourceVersion"] = version.into();
        Ok((now, body))
    }

    // `Api::replace` cannot ask for the strict check, and without it the server drops a field it does
    // not know, such as a misspelled one, and says nothing.
    async fn replace(
        &self,
        op: &Op,
        body: Option<&Value>,
        dry_run: bool,
    ) -> kube::Result<DynamicObject> {
        let Some((target, body)) = op.edited().zip(body) else {
            return Err(kube::Error::Service("not an edit".into()));
        };
        let params = PostParams {
            dry_run,
            field_manager: Some(FIELD_MANAGER.into()),
        };
        let path = DynamicObject::url_path(&target.kind.resource(), Some(&target.namespace));
        let body = body.to_string().into_bytes();
        let request = Request::new(path).replace(&target.name, &params, body);
        let mut request = request.map_err(kube::Error::BuildRequest)?;
        let strict = format!("{}&fieldValidation=Strict", request.uri());
        *request.uri_mut() = strict
            .parse()
            .map_err(|_| kube::Error::Service("not an address".into()))?;
        within(API_TIMEOUT, self.client.request(request)).await
    }

    // Of a drain only the cordon is tried here; each eviction is, right before it is sent.
    async fn check_drain(&self, op: &Op) -> Result<Checked> {
        let plan = self.plan(op).await;
        let refusal = match &plan {
            Ok(plan) => plan.refusal(),
            Err(why) => Some(why.clone()),
        };
        let plan = plan.ok();
        let verdict = match refusal {
            Some(message) => {
                self.record(op, &format!("refused: {message}"))?;
                let allowed = false;
                Verdict { allowed, message }
            }
            None if plan.as_ref().is_some_and(|plan| plan.closed) => {
                self.record(op, &format!("dry-run: {CLOSED_ALREADY}"))?;
                Verdict {
                    allowed: true,
                    message: CLOSED_ALREADY.into(),
                }
            }
            None => self.dry_run(op).await?,
        };
        Ok(Checked {
            replica_sets: Ok(HashMap::new()),
            consequence: plan.as_ref().map(Plan::consequence),
            owner: None,
            undo: None,
            needs_name: true,
            plan: plan.map(Box::new),
            approval: None,
            run: None,
            changes: None,
            verdict,
        })
    }

    async fn consequence(&self, op: &Op) -> Result<Told, String> {
        let chosen = op.object();
        let data = async || {
            let object: DynamicObject = self.read(api(&self.client, &chosen), &chosen).await?;
            Ok::<Value, String>(object.data)
        };
        match op {
            Op::DeletePod { namespace, .. } => self.deletion(namespace, &chosen).await,
            Op::Cordon { cordon, .. } => {
                let node = self
                    .read(Api::<Node>::all(self.client.clone()), &chosen)
                    .await?;
                cordoning(&chosen.label(), *cordon, cordoned(&node))
            }
            Op::Suspend { suspend, .. } => {
                let cronjob = self.cronjob(&chosen).await?;
                suspending(&chosen.label(), *suspend, &cronjob.data).map(Told::of)
            }
            Op::RunNow { namespace, run, .. } => {
                let cronjob = self.cronjob(&chosen).await?;
                starting(namespace, &chosen, run.as_deref(), &cronjob)
            }
            Op::Drain { .. } => self.draining(op).await,
            Op::Evict { pod, .. } => {
                let pods = Api::<Pod>::namespaced(self.client.clone(), &pod.namespace);
                evicting(&self.read(pods, &chosen).await?)
            }
            Op::ApproveCsr { .. } => {
                let requests = Api::<CertificateSigningRequest>::all(self.client.clone());
                approving(&self.read(requests, &chosen).await?)
            }
            Op::Exec { namespace, .. } | Op::PortForward { namespace, .. } => {
                let pods = Api::<Pod>::namespaced(self.client.clone(), namespace);
                self.read(pods, &chosen).await?;
                Ok(Told::default())
            }
            Op::RolloutRestart { target, .. } => consequence(target, &data().await?).map(Told::of),
            Op::RolloutUndo { target, pod, .. } => self.going_back(target, pod.as_ref()).await,
            Op::Replace { .. } => {
                let (_, body) = self.start_of_edit(op).await?;
                Ok(Told {
                    body: Some(body),
                    ..Told::default()
                })
            }
            Op::Scale {
                target, from, to, ..
            } => scaling(target, (*from, *to), &data().await?),
        }
    }

    // One that is being deleted starts no Jobs any more.
    async fn cronjob(&self, chosen: &ObjectRef<'_>) -> Result<DynamicObject, String> {
        let cronjob: DynamicObject = self.read(api(&self.client, chosen), chosen).await?;
        match cronjob.metadata.deletion_timestamp {
            Some(_) => Err(format!("{} is already being deleted.", chosen.label())),
            None => Ok(cronjob),
        }
    }

    async fn deletion(&self, namespace: &str, chosen: &ObjectRef<'_>) -> Result<Told, String> {
        let pods = Api::<Pod>::namespaced(self.client.clone(), namespace);
        let pod = self.read(pods, chosen).await?;
        let owner = match owner_of(&pod) {
            PodOwner::Known(owner) => owner,
            PodOwner::Behind(rs) => match read_owner(&self.client, &rs).await {
                Ok(owner) => owner,
                Err(why) if why == REPLICA_SET_GONE => Owner::None,
                // Without the right to read it, it is still what starts the new pod.
                Err(_) => Owner::Other {
                    kind: REPLICA_SET.into(),
                    name: rs.name,
                },
            },
        };
        Ok(Told {
            text: delete::consequence(&pod, &owner)?,
            needs_name: true,
            owner: Some(owner),
            ..Told::default()
        })
    }

    async fn going_back(&self, target: &Target, pod: Option<&FailingPod>) -> Result<Told, String> {
        let (chosen, name) = (target.object(), target.label());
        let deploy: DynamicObject = self.read(api(&self.client, &chosen), &chosen).await?;
        ready(&name, &deploy)?;
        let all = read_versions(&self.client, &target.namespace).await;
        let all = self
            .heard(all)
            .map_err(|err| unlisted(&chosen, "list", err))?;
        let version = choose(target, &deploy, &all, pod)?;
        let rs = read_version(&self.client, &target.namespace, version).await;
        let rs = self
            .heard(rs)
            .map_err(|err| unlisted(&chosen, "get", err))?;
        // Renumbered or made anew since the list.
        if rs.metadata.uid.as_ref() != Some(&version.uid)
            || revision(&rs.metadata) != Some(version.revision)
        {
            return Err(not_read_yet(&name));
        }
        let undo = go_back(target, &deploy, &rs);
        Ok(Told {
            text: undo.0.text.clone(),
            undo: Some(undo),
            ..Told::default()
        })
    }

    pub async fn dry_run(&self, op: &Op) -> Result<Verdict> {
        self.try_out(op, None).await
    }

    async fn try_out(&self, op: &Op, undo: Option<&Value>) -> Result<Verdict> {
        tokio::task::block_in_place(|| self.audit.check())?;
        let verdict = verdict(op, self.heard(self.send(op, undo, true).await).map(drop));
        self.record(op, &format!("dry-run: {}", verdict.message))?;
        Ok(verdict)
    }

    // The line before the call is what a full disk, a crash or Ctrl+C cannot take away (decision 016).
    pub async fn apply(&self, op: &Op) -> Result<Outcome> {
        let sent = self.apply_unless(op, std::future::pending()).await?;
        Ok(sent.unwrap_or_else(|| Outcome::refused(NOTHING.into())))
    }

    // Nothing when `stop` came before the call was sent; from then on its answer is waited for.
    pub async fn apply_unless(
        &self,
        op: &Op,
        stop: impl Future<Output = ()>,
    ) -> Result<Option<Outcome>> {
        self.record(op, "sending")?;
        // The dialog may have been open for long: what refuses the check refuses the write too.
        let now = unless(stop, self.consequence(op)).await;
        let Some(now) = now else {
            self.cancel(op)?;
            return Ok(None);
        };
        let changed = match &now {
            Ok(now) => untold(op, now),
            Err(why) => Some(why.clone()),
        };
        let undo = now.as_ref().ok().and_then(Told::patch);
        let (mut outcome, line) = match changed {
            Some(message) => {
                let line = format!("refused: {message}");
                (Outcome::refused(message), line)
            }
            None => {
                let outcome = outcome(op, self.heard(self.send(op, undo, false).await));
                let line = outcome.message.clone();
                (outcome, line)
            }
        };
        if let Err(err) = self.record(op, &line) {
            outcome.message = format!("{}\n{}", outcome.message, no_line(&err));
        }
        Ok(Some(outcome))
    }

    // The line for its end is written by the `Shell`. An exec starts a program, so the pod is read
    // before it too.
    // One that is read while k8rs is being left is given back unchecked: it is only ended then, never
    // given the terminal.
    pub async fn open_shell(
        self: &Arc<Self>,
        op: &Op,
        halt: &watch::Receiver<Halt>,
    ) -> Result<Result<Shell, Outcome>> {
        self.record(op, "sending")?;
        let opened = match self.consequence(op).await {
            Err(why) => Err(self.not_opened(op, Outcome::refused(why), "refused: ")),
            Ok(_) => match self.start_shell(op).await {
                Ok((process, still_it)) => {
                    let shell = Shell::new(self.clone(), op.clone(), process);
                    match unless_quit(halt, still_it).await {
                        None | Some(Ok(())) => Ok(shell),
                        Some(Err(Astray::Gone(why) | Astray::Unread(why))) => {
                            let over = shell.give_up(&End::Refused(why)).await;
                            Err(Outcome::refused(over.text))
                        }
                    }
                }
                Err(err) => Err(self.not_opened(op, outcome(op, Err(err)), "")),
            },
        };
        Ok(opened)
    }

    fn not_opened(&self, op: &Op, mut outcome: Outcome, lead: &str) -> Outcome {
        if let Err(err) = self.record(op, &format!("{lead}{}", outcome.message)) {
            outcome.message = format!("{}\n{}", outcome.message, no_line(&err));
        }
        outcome
    }

    // The line for its end is written by the `Forward`. The port is taken first, so one that is in
    // use costs no call, and the pod is reached once, so a missing right is said before it opens.
    // Nothing goes through that connection, so the pod is read only after it.
    // Nothing when k8rs was left first.
    pub async fn open_forward(
        self: &Arc<Self>,
        op: &Op,
        halt: &watch::Receiver<Halt>,
    ) -> Result<Option<Result<Forward, Outcome>>> {
        self.record(op, "sending")?;
        let opening = async {
            let refused = |why| (Outcome::refused(why), "refused: ");
            let listener = listen(op).await.map_err(refused)?;
            match self.port_forward(op, LATE_READ).await {
                Ok(Ok(_)) => Ok(listener),
                Ok(Err(err)) => Err((outcome(op, Err(err)), "")),
                Err(Astray::Gone(why) | Astray::Unread(why)) => Err(refused(why)),
            }
        };
        let Some(opened) = unless_quit(halt, opening).await else {
            self.cancel(op)?;
            return Ok(None);
        };
        Ok(Some(match opened {
            Ok(listener) => Ok(Forward::new(self.clone(), op.clone(), listener)),
            Err((outcome, lead)) => Err(self.not_opened(op, outcome, lead)),
        }))
    }

    // The one way to a pod. A connection goes by the pod's name, so it comes with the read of the
    // uid: nothing goes through before that says it is the pod that was chosen.
    async fn connect<'a, T>(
        &'a self,
        op: &'a Op,
        call: impl Future<Output = kube::Result<T>>,
    ) -> kube::Result<(T, StillIt<'a>)> {
        let made = within(API_TIMEOUT, call).await?;
        Ok((
            made,
            Box::pin(async { self.still_it(op, API_TIMEOUT).await.map(drop) }),
        ))
    }

    // A connection is cut once nothing came for as long as a watch may be quiet: that also ends one
    // to a cluster that is no longer reached. The pod is read also when there is no connection: that
    // it is gone says more than the error. `late` is what that read has at least.
    async fn port_forward(&self, op: &Op, late: Duration) -> Result<kube::Result<Tunnel>, Astray> {
        let Op::PortForward {
            namespace,
            pod,
            remote,
            ..
        } = op
        else {
            return Ok(Err(kube::Error::Service("not a forward".into())));
        };
        let pods = Api::<Pod>::namespaced(self.client.clone(), namespace);
        let began = Instant::now();
        match self.connect(op, pods.portforward(pod, &[*remote])).await {
            Ok((made, still_it)) => {
                let tunnel = Tunnel::new(made);
                still_it.await?;
                Ok(Ok(tunnel))
            }
            Err(err) => {
                let left = API_TIMEOUT.saturating_sub(began.elapsed());
                self.still_it(op, left.max(late)).await?;
                Ok(Err(err))
            }
        }
    }

    // For one connection of a forward that is open.
    pub async fn tunnel(&self, op: &Op) -> Result<Tunnel, Trouble> {
        let failed = |why: &str| {
            let name = op.object().label();
            Trouble::Failed(format!(
                "A connection to {name} failed: {}",
                without_lead(why)
            ))
        };
        match self.port_forward(op, API_TIMEOUT).await {
            Ok(made) => made.map_err(|err| failed(&outcome(op, Err(err)).message)),
            Err(Astray::Gone(_)) => Err(Trouble::PodGone),
            Err(Astray::Unread(why)) => Err(failed(&why)),
        }
    }

    async fn start_shell<'a>(&'a self, op: &'a Op) -> kube::Result<(AttachedProcess, StillIt<'a>)> {
        let Op::Exec {
            namespace,
            pod,
            container,
            command,
            ..
        } = op
        else {
            return Err(kube::Error::Service("not a shell".into()));
        };
        let params = AttachParams::interactive_tty()
            .container(container)
            .max_stdin_buf_size(SHELL_BUFFER)
            .max_stdout_buf_size(SHELL_BUFFER);
        let pods = Api::<Pod>::namespaced(self.shells.clone(), namespace);
        self.connect(op, pods.exec(pod, command.clone(), &params))
            .await
    }

    async fn draining(&self, op: &Op) -> Result<Told, String> {
        let plan = self.plan(op).await?;
        plan.refusal().map_or(Ok(()), Err)?;
        Ok(Told {
            text: plan.consequence(),
            needs_name: true,
            ..Told::default()
        })
    }

    // What a drain would do to the node as it is now.
    pub async fn plan(&self, op: &Op) -> Result<Plan, String> {
        let chosen = op.object();
        let node = Api::<Node>::all(self.client.clone());
        let pods = Api::<Pod>::all(self.client.clone());
        let budgets = Api::<PodDisruptionBudget>::all(self.client.clone());
        let here = ListParams::default().fields(&format!("spec.nodeName={}", chosen.name));
        let (node, pods, budgets) = tokio::join!(
            self.read(node, &chosen),
            list(pods, here, slim, API_TIMEOUT),
            list(budgets, ListParams::default(), slim_pdb, API_TIMEOUT),
        );
        let (pods, budgets) = (self.heard(pods), self.heard(budgets));
        let node = node?;
        let pods = pods.map_err(|err| unlisted(&chosen, "list", err))?;
        let (mut budgets, unread) = match budgets {
            Ok(budgets) => (budgets, None),
            Err(err) => (Vec::new(), Some(not_allowed_or(err, "list", BUDGETS))),
        };
        budgets.sort_by(|a, b| a.metadata.namespace.cmp(&b.metadata.namespace));
        Ok(Plan {
            closed: cordoned(&node),
            drain: NodeDrain::of(&node, &pods, &budgets, false),
            unread,
        })
    }

    // Whether the budget of the pod that `op` evicts has room for it; also `Free` once it is gone.
    pub async fn room(&self, op: &Op) -> Result<Room, RoomUnread> {
        let object = op.object();
        let namespace = object.namespace.unwrap_or_default();
        let pods = Api::<Pod>::namespaced(self.client.clone(), namespace);
        let budgets = Api::<PodDisruptionBudget>::namespaced(self.client.clone(), namespace);
        let (pod, budgets) = tokio::join!(
            within(API_TIMEOUT, pods.get_opt(object.name)),
            list(budgets, ListParams::default(), slim_pdb, API_TIMEOUT),
        );
        let (pod, budgets) = (self.heard(pod), self.heard(budgets));
        let pod = pod.map_err(|err| RoomUnread::of(err, |err| unread(&object, err)))?;
        let budgets = budgets
            .map_err(|err| RoomUnread::of(err, |err| not_allowed_or(err, "list", BUDGETS)))?;
        let same = |p: &Pod| p.metadata.uid.as_deref() == Some(object.uid);
        let pod = pod.filter(same);
        Ok(pod.map_or(Room::Free, |pod| room_for(&pod, &budgets)))
    }

    // Whether the object went, or another one has its name now.
    pub async fn is_gone(&self, op: &Op) -> Result<bool, String> {
        self.still_there(op).await.map(|there| there.is_none())
    }

    pub async fn still_there(&self, op: &Op) -> Result<Option<ObjectMeta>, String> {
        match self.still_it(op, API_TIMEOUT).await {
            Ok(meta) => Ok(Some(meta)),
            Err(Astray::Gone(_)) => Ok(None),
            Err(Astray::Unread(why)) => Err(why),
        }
    }

    async fn still_it(&self, op: &Op, limit: Duration) -> Result<ObjectMeta, Astray> {
        let object = op.object();
        let read = api(&self.client, &object);
        let read = within(limit, read.get_metadata_opt(object.name)).await;
        match self
            .heard(read)
            .map_err(|err| Astray::Unread(unread(&object, err)))?
        {
            None => Err(Astray::Gone(gone(&object))),
            Some(now) if now.metadata.uid.as_deref() != Some(object.uid) => {
                Err(Astray::Gone(made_anew(&object)))
            }
            Some(now) => Ok(now.metadata),
        }
    }

    // Whether the object is gone or on its way out; also when that cannot be read.
    pub async fn is_leaving(&self, op: &Op) -> bool {
        let object = op.object();
        let read = api(&self.client, &object);
        let read = within(API_TIMEOUT, read.get_metadata_opt(object.name)).await;
        let stays = |meta: &ObjectMeta| {
            meta.uid.as_deref() == Some(object.uid) && meta.deletion_timestamp.is_none()
        };
        !matches!(self.heard(read), Ok(Some(now)) if stays(&now.metadata))
    }

    // How a drain, or a shell, ended.
    pub fn ended(&self, op: &Op, how: &str) -> Result<()> {
        self.record(op, how)
    }

    pub fn refuse(&self, op: &Op) -> Result<()> {
        self.record(op, "refused: writes are off in this context now")
    }

    pub fn cancel(&self, op: &Op) -> Result<()> {
        self.record(op, "cancelled")
    }

    // Each call has its own limit: the client is the one of the watches, whose limit is minutes long.
    async fn send(
        &self,
        op: &Op,
        // What the read before it made, for an undo, an edit, an approval and a run now.
        found: Option<&Value>,
        dry_run: bool,
    ) -> kube::Result<Option<u64>> {
        let params = PatchParams {
            dry_run,
            field_manager: Some(FIELD_MANAGER.into()),
            ..PatchParams::default()
        };
        let api = api(&self.client, &op.object());
        match op {
            Op::RolloutRestart { target, .. } => patch_restart(&api, target, &params).await,
            Op::RolloutUndo { target, .. } => {
                patch_undo(&api, target, found.cloned(), &params).await
            }
            Op::Scale { target, to, .. } => patch_replicas(&api, target, *to, &params).await,
            Op::Replace { .. } => self.replace(op, found, dry_run).await.map(|_| None),
            Op::DeletePod { name, uid, .. } => {
                let params = delete_params(uid, dry_run);
                let made = within(API_TIMEOUT, api.delete(name, &params)).await;
                made.map(|_| None)
            }
            // Only ever tried: what is sent of a drain is a `Cordon` and the evictions.
            Op::Drain { node, uid } => {
                let tried = PatchParams {
                    dry_run: true,
                    ..params
                };
                merge_patch(&api, node, cordon_patch(uid, true), &tried).await
            }
            Op::Evict { pod, .. } => self.evict(pod, dry_run).await.map(|()| None),
            Op::ApproveCsr { name, .. } => patch_approval(&self.client, name, found, &params).await,
            Op::Exec { .. } | Op::PortForward { .. } => Err(kube::Error::Service(NO_CALL.into())),
            Op::Suspend {
                name, uid, suspend, ..
            } => merge_patch(&api, name, suspend_patch(uid, *suspend), &params).await,
            Op::RunNow { namespace, .. } => {
                create_job(&self.client, namespace, found, dry_run).await
            }
            Op::Cordon { node, uid, cordon } => {
                merge_patch(&api, node, cordon_patch(uid, *cordon), &params).await
            }
        }
    }

    async fn evict(&self, pod: &PodRef, dry_run: bool) -> kube::Result<()> {
        let pods = Api::<Pod>::namespaced(self.client.clone(), &pod.namespace);
        let params = evict_params(&pod.uid, dry_run);
        let call = pods.evict(&pod.name, &params);
        within(API_TIMEOUT, call).await.map(|_| ())
    }

    // The flags stand before the verb and a column is cut at its end, so a long name is shortened
    // here: what was done must stay. The column of the context has the name itself.
    pub fn told_command(&self, op: &Op) -> String {
        let told = escape_hidden(&self.context.name);
        let short = cut_text(&told);
        let name = match short == told {
            true => self.context.name.clone(),
            false => short,
        };
        let file = self.context.file.clone();
        let flags = ContextId { file, name }.flags(self.off_current);
        escape_hidden(op.kubectl().to_cluster(&flags).as_ref())
    }

    fn record(&self, op: &Op, outcome: &str) -> Result<()> {
        let object = op.object();
        // Doubled, so that a name with a backslash cannot pass for an escaped one.
        let name = |raw: &str| escape_hidden(&raw.replace('\\', r"\\"));
        let entry = AuditEntry {
            at: Timestamp::now(),
            context: name(&self.context.name),
            namespace: object.namespace.map(name),
            kind: object.kind().into(),
            name: name(object.name),
            kubectl: self.told_command(op),
            about: op.about(),
            outcome: outcome.replace('\n', " "),
        };
        // The disk may be slow; the other tasks of this thread go on meanwhile.
        tokio::task::block_in_place(|| self.audit.append(&entry))
    }
}

type Compared = (Changes, Option<String>);

// What the edit changes and what that does, or why it does not go on.
fn compare(op: &Op, now: &Value, made: &DynamicObject) -> Result<Compared, String> {
    let Some(target) = op.edited() else {
        return Err("not an edit".into());
    };
    let failed = |err: String| format!("The changes cannot be shown, so {UNCHANGED}\n{err}");
    let made = to_value(made).map_err(|err| failed(err.to_string()))?;
    if loses_disks(now, &made) {
        return Err(DISKS_BY_EDIT.into());
    }
    let changes = Changes::of(target.kind, now, &made).map_err(|err| failed(err.to_string()))?;
    let changes = changes.ok_or(NO_CHANGE)?;
    Ok((changes, told(target, now, &made)))
}

// Whether pods stop for good, and their disks go with them.
fn loses_disks(old: &Value, new: &Value) -> bool {
    let count = |object| i32::try_from(pods(object)).unwrap_or(i32::MAX);
    let last = |object| first_pod(object).saturating_add(pods(object));
    let stops = pods(old) > 0 && (first_pod(new) > first_pod(old) || last(new) < last(old));
    // Only whether there are fewer counts for it; a pod that moved away is one less.
    let (from, to) = (count(old), if stops { 0 } else { count(old) });
    deletes_disks(new, from, to)
}

fn scaling(target: &Target, (from, to): (i32, i32), object: &Value) -> Result<Told, String> {
    let now = pods(object);
    if now != i64::from(from) {
        return Err(format!(
            "{} has {now} {} set now, not {from}. Close this and choose the number again.",
            target.label(),
            if now == 1 { "pod" } else { "pods" }
        ));
    }
    let mut text = scale_consequence(&bounded(&target.name), from, to);
    let needs_name = deletes_disks(object, from, to);
    if needs_name {
        text = format!("{text} {}", disks_consequence(from, to));
    }
    Ok(Told {
        text,
        needs_name,
        ..Told::default()
    })
}

// Asked again for every pod, because a drain can take long.
fn evicting(pod: &Pod) -> Result<Told, String> {
    if would_be_lost(pod) {
        return Err("nothing would start it again now.".into());
    }
    Ok(Told::default())
}

// Beside the conditions it has, and only while it is as it was read: a refusal of someone else in
// between is not overwritten.
fn approving(csr: &CertificateSigningRequest) -> Result<Told, String> {
    let (text, seen) = approval(csr)?;
    let status = csr.status.as_ref();
    let mut conditions = status
        .and_then(|s| s.conditions.clone())
        .unwrap_or_default();
    conditions.push(CertificateSigningRequestCondition {
        type_: "Approved".into(),
        status: "True".into(),
        reason: Some("K8rsApprove".into()),
        message: Some("This CSR was approved by k8rs.".into()),
        ..CertificateSigningRequestCondition::default()
    });
    let meta = &csr.metadata;
    Ok(Told {
        text,
        needs_name: true,
        approval: Some(seen),
        body: Some(json!({
            "metadata": { "uid": meta.uid, "resourceVersion": meta.resource_version },
            "status": { "conditions": conditions },
        })),
        ..Told::default()
    })
}

fn cordoning(node: &str, cordon: bool, closed: bool) -> Result<Told, String> {
    let text = match (cordon, closed) {
        (true, true) => return Err(format!("{node} is already closed to new pods.")),
        (false, false) => return Err(format!("{node} already takes new pods.")),
        (true, false) => format!(
            "No new pods are placed on {node}. The pods that run there stay. \
             Kubernetes calls this cordon."
        ),
        (false, true) => format!(
            "{node} takes new pods again. Pods that left it do not come back by themselves. \
             Kubernetes calls this uncordon."
        ),
    };
    Ok(Told::of(text))
}

// The name is made once: a Job that was asked for keeps it.
fn starting(
    namespace: &str,
    chosen: &ObjectRef<'_>,
    asked: Option<&JobRun>,
    cronjob: &DynamicObject,
) -> Result<Told, String> {
    let mut run = running_now(cronjob, Timestamp::now());
    if let Some(asked) = asked {
        run.name.clone_from(&asked.name);
    }
    let job = job_label(namespace, &run.name);
    Ok(Told {
        text: creating(&chosen.label(), &job, cronjob),
        body: Some(job_body(cronjob, &run.name)?),
        run: Some(run),
        ..Told::default()
    })
}

// The version, the approval and the Job are known only after the read.
fn as_told(op: &Op, told: &Told) -> Op {
    let mut op = op.clone();
    match &mut op {
        Op::RolloutUndo { to, .. } => *to = told.undo().cloned(),
        Op::ApproveCsr { approval, .. } => *approval = told.approval.clone().map(Box::new),
        Op::RunNow { run, .. } => *run = told.run.clone().map(Box::new),
        _ => {}
    }
    op
}

// Why the user has to be asked again: they accepted something else than what would happen now.
fn untold(op: &Op, now: &Told) -> Option<String> {
    match op {
        Op::RolloutRestart { target, told } if told.as_ref() != Some(&now.text) => Some(format!(
            "A restart of {} would now do something else than it says above, so it was not sent. \
             Close this and choose restart again.",
            target.label()
        )),
        Op::Suspend { told, .. } if told.as_ref() != Some(&now.text) => Some(format!(
            "{} would now do something else than it says above, so it was not sent. \
             Close this and press z again.",
            op.object().label()
        )),
        Op::RunNow { run, .. } if generation(run.as_deref()) != generation(now.run.as_ref()) => {
            Some(format!(
                "{} was changed since you were asked, so nothing was started. \
                 Close this and press h again.",
                op.object().label()
            ))
        }
        Op::RolloutUndo { to, .. } if to.as_ref() != now.undo() => Some(GONE_ON.to_owned()),
        Op::Scale {
            disks_go: false, ..
        } if now.needs_name => Some(DISKS_GO_NOW.to_owned()),
        Op::DeletePod { gone: false, .. } if now.owner == Some(Owner::None) => Some(format!(
            "Nothing would start {} again now; that was not so when you were asked. \
             Close this and choose delete again.",
            op.object().label()
        )),
        _ => None,
    }
}

// Nothing when no Job was told of, which is never the same as one that was.
fn generation(run: Option<&JobRun>) -> Option<Option<i64>> {
    run.map(|run| run.generation)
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

fn cordon_patch(uid: &str, cordon: bool) -> Value {
    json!({ "metadata": { "uid": uid }, "spec": { "unschedulable": cordon } })
}

fn suspend_patch(uid: &str, suspend: bool) -> Value {
    json!({ "metadata": { "uid": uid }, "spec": { "suspend": suspend } })
}

// No grace period, so a pod keeps its own and its preStop hook runs.
fn delete_params(uid: &str, dry_run: bool) -> DeleteParams {
    DeleteParams {
        dry_run,
        preconditions: Some(Preconditions {
            uid: Some(uid.to_owned()),
            resource_version: None,
        }),
        ..DeleteParams::default()
    }
}

fn evict_params(uid: &str, dry_run: bool) -> EvictParams {
    EvictParams {
        delete_options: Some(delete_params(uid, false)),
        post_options: PostParams {
            dry_run,
            ..PostParams::default()
        },
    }
}

async fn patch_restart(
    api: &Api<DynamicObject>,
    target: &Target,
    params: &PatchParams,
) -> kube::Result<Option<u64>> {
    let patch = Patch::Strategic(restart_patch(&target.uid, Timestamp::now()));
    let made = within(API_TIMEOUT, api.patch(&target.name, params, &patch)).await?;
    Ok(Some(rollout(target.kind, &made).template))
}

async fn patch_replicas(
    api: &Api<DynamicObject>,
    target: &Target,
    to: i32,
    params: &PatchParams,
) -> kube::Result<Option<u64>> {
    let patch = Patch::Merge(scale_patch(&target.uid, to));
    let made = api.patch_scale(&target.name, params, &patch);
    within(API_TIMEOUT, made).await.map(|_| None)
}

async fn patch_undo(
    api: &Api<DynamicObject>,
    target: &Target,
    patch: Option<Value>,
    params: &PatchParams,
) -> kube::Result<Option<u64>> {
    // Only a check gives one; without it nothing is changed.
    let nothing = || json!({ "metadata": { "uid": target.uid } });
    let mut patch = patch.unwrap_or_else(nothing);
    // The status changes often while a rollout goes on, and a try overwrites nothing.
    let meta = patch["metadata"].as_object_mut();
    if let Some(meta) = meta.filter(|_| params.dry_run) {
        meta.remove("resourceVersion");
    }
    let patch = Patch::Strategic(patch);
    let made = within(API_TIMEOUT, api.patch(&target.name, params, &patch)).await?;
    Ok(Some(rollout(target.kind, &made).template))
}

async fn merge_patch(
    api: &Api<DynamicObject>,
    name: &str,
    patch: Value,
    params: &PatchParams,
) -> kube::Result<Option<u64>> {
    let patch = Patch::Merge(patch);
    within(API_TIMEOUT, api.patch(name, params, &patch)).await?;
    Ok(None)
}

async fn patch_approval(
    client: &Client,
    name: &str,
    patch: Option<&Value>,
    params: &PatchParams,
) -> kube::Result<Option<u64>> {
    // Only a read gives one.
    let Some(patch) = patch else {
        return Err(kube::Error::Service("nothing was read to approve".into()));
    };
    let requests = Api::<CertificateSigningRequest>::all(client.clone());
    let patch = Patch::Merge(patch);
    within(API_TIMEOUT, requests.patch_approval(name, params, &patch)).await?;
    Ok(None)
}

async fn create_job(
    client: &Client,
    namespace: &str,
    job: Option<&Value>,
    dry_run: bool,
) -> kube::Result<Option<u64>> {
    // Only a read gives one.
    let Some(job) = job else {
        return Err(kube::Error::Service("no CronJob was read".into()));
    };
    let job: DynamicObject = from_value(job.clone()).map_err(kube::Error::SerdeError)?;
    let params = PostParams {
        dry_run,
        field_manager: Some(FIELD_MANAGER.into()),
    };
    let api = Api::<DynamicObject>::namespaced_with(client.clone(), namespace, &jobs());
    within(API_TIMEOUT, api.create(&params, &job)).await?;
    Ok(None)
}

pub fn api(client: &Client, object: &ObjectRef) -> Api<DynamicObject> {
    match object.namespace {
        Some(namespace) => Api::namespaced_with(client.clone(), namespace, &object.resource),
        None => Api::all_with(client.clone(), &object.resource),
    }
}

// The object, if it is still the one that was chosen.
fn chosen_one<K: Resource>(read: kube::Result<K>, chosen: &ObjectRef<'_>) -> Result<K, String> {
    let object = read.map_err(|err| unread(chosen, err))?;
    if object.meta().uid.as_deref() != Some(chosen.uid) {
        return Err(made_anew(chosen));
    }
    Ok(object)
}

// Page by page without the bulk; the limit covers all of them.
async fn list<K>(
    api: Api<K>,
    params: ListParams,
    keep: fn(&K) -> K,
    limit: Duration,
) -> kube::Result<Vec<K>>
where
    K: Clone + DeserializeOwned + std::fmt::Debug,
{
    let read = async {
        let mut params = params.limit(PAGE_SIZE);
        let mut all = Vec::new();
        loop {
            let page = api.list(&params).await?;
            all.extend(page.items.iter().map(keep));
            match page.metadata.continue_.filter(|token| !token.is_empty()) {
                Some(token) => params = params.continue_token(&token),
                None => return Ok(all),
            }
        }
    };
    within(limit, read).await
}

fn made_anew(object: &ObjectRef) -> String {
    let name = object.label();
    format!("{name} was deleted and made again since you chose it. Close this and choose it again.")
}

fn changed_meanwhile(object: &ObjectRef) -> String {
    let name = object.label();
    format!("Someone else changed {name} while you were editing, so {UNCHANGED}")
}

fn gone(object: &ObjectRef) -> String {
    format!("{} no longer exists.", object.label())
}

fn may_not(verb: &str, resource: &str, namespace: Option<&str>) -> String {
    let place = namespace.map_or_else(String::new, |ns| format!(" in namespace {ns}"));
    bounded(&format!(
        "You may not do this: 403, {verb} {resource}{place}."
    ))
}

fn unread(object: &ObjectRef, err: kube::Error) -> String {
    let (name, failure) = (object.label(), Failure::from_error(&err.into()));
    match failure.kind {
        ApiFailure::Denied => may_not("get", &object.resource.plural, object.namespace),
        ApiFailure::NotFound => gone(object),
        _ => format!("{name} could not be read, so {UNCHANGED}\n{}", failure.text),
    }
}

fn unlisted(of: &ObjectRef, verb: &str, err: kube::Error) -> String {
    let resource = if of.namespace.is_some() {
        REPLICA_SETS
    } else {
        "pods"
    };
    let failure = Failure::from_error(&err.into());
    match failure.kind {
        ApiFailure::Denied => may_not(verb, resource, of.namespace),
        _ => format!(
            "The {resource} of {} could not be read, so {UNCHANGED}\n{}",
            of.label(),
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
    let says = |text| status.message.contains(text);
    if status.code == CONFLICT
        && (says("UID in precondition") || says("the UID in the precondition"))
    {
        return true;
    }
    let mut causes = status.details.iter().flat_map(|d| &d.causes);
    causes.any(|c| c.field == "metadata.uid")
}

// Whether the text of an edit is of no use any more: it stands on a version that is gone.
pub fn is_outdated(op: &Op, message: &str) -> bool {
    let object = op.object();
    let texts = [
        changed_meanwhile(&object),
        made_anew(&object),
        gone(&object),
    ];
    texts.iter().any(|text| message.contains(text))
}

// The reason alone, for a sentence that already says that it was not done.
pub fn without_lead(message: &str) -> &str {
    match message.split_once('\n') {
        Some((lead, why)) if lead == NOT_DONE || lead.ends_with(UNCHANGED) => why,
        _ => message,
    }
}

// The dialog names the object already: `Deployment.apps "web" is invalid: spec.replicas: …`.
fn without_object(text: &str) -> &str {
    let leads = [" is invalid: ", " strict decoding error: "];
    let mut rests = leads.iter().filter_map(|lead| text.split_once(lead));
    rests.next().map_or(text, |(_, rest)| rest)
}

// What the server says behind the name of a budget that holds a pod (`eviction.go`, v1.37.0).
// Asked at every space of a text without a limit, so no step may search all of `rest`.
fn holds_a_pod(rest: &str) -> bool {
    let counts = || {
        let (needed, rest) = rest.strip_prefix(" needs ")?.split_once(' ')?;
        needed.parse::<i32>().ok()?;
        let now = rest.strip_prefix("healthy pods and has ")?;
        Some(now.strip_suffix(" currently")?.parse::<i32>().is_ok())
    };
    let closed = || {
        let why = rest.strip_prefix(" does not allow evicting pods currently")?;
        // The server allows no space in a reason.
        let reason = why.strip_prefix(" (").and_then(|why| why.split_once(' '));
        let reason = reason.is_some_and(|(reason, _)| reason.ends_with("):"));
        Some(why.is_empty() || reason || why.starts_with(" because it failed sync: "))
    };
    rest == " is still being processed by the server."
        || counts().unwrap_or(false)
        || closed().unwrap_or(false)
}

// The name and the reason behind it are free text, and both can read like the sentence itself.
// None when it can be read in two ways: no name is better than a wrong one.
fn budget_in(sentence: &str) -> Option<&str> {
    let named = sentence.strip_prefix("The disruption budget ")?;
    let spaces = named.match_indices(' ').map(|(at, _)| named.split_at(at));
    let mut names = spaces.filter(|(_, rest)| holds_a_pod(rest));
    let (name, _) = names.next()?;
    names.next().is_none().then_some(name)
}

// Why it is not known whether a budget has room.
pub struct RoomUnread {
    pub why: String,
    // Reading it again does not help.
    pub is_final: bool,
    // By a 403.
    pub is_denied: bool,
}

impl RoomUnread {
    fn of(err: kube::Error, tell: impl FnOnce(kube::Error) -> String) -> Self {
        let kind = classify(&err);
        Self {
            is_denied: kind == ApiFailure::Denied,
            is_final: kind == ApiFailure::LoginExpired || !kind.retries_on_its_own(),
            why: tell(err),
        }
    }
}

const HELD: &str = "the budget ";
const NO_ROOM: &str = " allows no eviction now.";

// Whether the refusal of an eviction is the one that `held_by` tells.
pub fn is_held(message: &str) -> bool {
    let mut lines = message.lines();
    lines.any(|line| line.starts_with(HELD) && line.ends_with(NO_ROOM))
}

// The server names the budget only in a cause. The budgets it forbids with a 403 are in its message.
fn held_by(op: &Op, err: &kube::Error) -> Option<String> {
    let (Op::Evict { pod, .. }, kube::Error::Api(status)) = (op, err) else {
        return None;
    };
    let mut causes = status.details.iter().flat_map(|d| &d.causes);
    let cause = causes.find(|c| status.code == TOO_MANY && c.reason == "DisruptionBudget")?;
    let name = name_on_screen(budget_in(&cause.message)?);
    let budget = object_label(&pod.namespace, &name);
    Some(format!("{HELD}{budget}{NO_ROOM}"))
}

// Another Job has the name that was made for this one.
fn taken(op: &Op, err: &kube::Error) -> Option<String> {
    let Op::RunNow { namespace, run, .. } = op else {
        return None;
    };
    let exists = matches!(err, kube::Error::Api(status) if status.reason == "AlreadyExists");
    let job = run.as_ref().filter(|_| exists)?;
    Some(format!(
        "There is already a Job {}. Close this and press h again.",
        job_label(namespace, &job.name)
    ))
}

enum Refusal {
    NotAllowed(String),
    Rejected(String),
    // The server answered, but may have failed after it made the change.
    Failed(String),
    NoAnswer(String),
}

// Loopback only. Nothing else of this computer may offer the way into the pod.
async fn listen(op: &Op) -> Result<TcpListener, String> {
    let Op::PortForward { local, .. } = op else {
        return Err("not a forward".into());
    };
    let opened = TcpListener::bind((Ipv4Addr::LOCALHOST, *local)).await;
    opened.map_err(|err| match err.kind() {
        ErrorKind::AddrInUse => {
            format!("Port {local} is already in use on this computer. Type another one.")
        }
        ErrorKind::PermissionDenied => {
            format!("Your user may not open port {local} on this computer. Type one from 1024 up.")
        }
        _ => format!("{NOT_DONE}\n{err}"),
    })
}

// A user with only `get` passes the first check of the server. Its second one, for `create`, gives
// only what RBAC says: nothing, or the roles it could not read.
fn names_no_right(err: &kube::Error) -> bool {
    let kube::Error::Api(status) = err else {
        return false;
    };
    let why = status.message.split_once("\" is forbidden:");
    status.code == 403
        && why.is_some_and(|(_, why)| why.trim().is_empty() || why.starts_with(" RBAC: "))
}

// Which verb a WebSocket needs depends on the server's version.
fn no_connection(op: &Op, err: kube::Error) -> Refusal {
    let lacks = |verb: &&str| matches!(&err, kube::Error::Api(status) if status.message.contains(&format!("cannot {verb} resource")));
    let verb = [op.right(), "get"].into_iter().find(lacks);
    let verb = verb.or_else(|| names_no_right(&err).then(|| op.right()));
    match verb {
        Some(verb) => Refusal::NotAllowed(format!(
            "Not allowed: your user needs {verb} on {}.",
            op.resource()
        )),
        None => {
            use kube::Error::{Api, UpgradeConnection};
            use kube::client::UpgradeConnectionError::ProtocolSwitch;
            // Any other status may come from a gateway that had passed the exec on.
            let answered = match &err {
                Api(status) => matches!(status.code, 400..=500),
                err => matches!(err, UpgradeConnection(ProtocolSwitch(_))),
            };
            let text = Failure::from_error(&err.into()).text;
            // The node may still start a shell after we stopped waiting; a forward is only here.
            if answered || matches!(op, Op::PortForward { .. }) {
                Refusal::Rejected(text)
            } else {
                Refusal::NoAnswer(text)
            }
        }
    }
}

// A webhook refuses with a 403 too, and then the permission is not what is missing.
fn refusal(op: &Op, err: kube::Error) -> Refusal {
    if matches!(op, Op::Exec { .. } | Op::PortForward { .. }) {
        return no_connection(op, err);
    }
    const REFUSED: std::ops::Range<u16> = 400..500;
    let answered = matches!(&err, kube::Error::Api(status) if REFUSED.contains(&status.code));
    let failed = matches!(&err, kube::Error::Api(status) if status.code >= REFUSED.end);
    let missing_right = matches!(&err, kube::Error::Api(status) if status.message.contains(&format!("cannot {} resource", op.right())));
    if names_the_uid(&err) {
        return Refusal::Rejected(made_anew(&op.object()));
    }
    let conflict = matches!(&err, kube::Error::Api(status) if status.code == CONFLICT);
    if conflict && matches!(op, Op::RolloutUndo { .. } | Op::ApproveCsr { .. }) {
        return Refusal::Rejected(format!(
            "{} changed at the same moment. Close this and try again.",
            op.object().label()
        ));
    }
    if conflict && op.edited().is_some() {
        return Refusal::NotAllowed(changed_meanwhile(&op.object()));
    }
    if let Some(clash) = taken(op, &err) {
        return Refusal::NotAllowed(clash);
    }
    if let Some(budget) = held_by(op, &err) {
        return Refusal::Rejected(budget);
    }
    let mut failure = Failure::from_error(&err.into());
    if op.edited().is_some() {
        failure.text = without_object(&failure.text).to_owned();
    }
    match failure.kind {
        ApiFailure::Denied if missing_right => {
            Refusal::NotAllowed(may_not(op.right(), &op.resource(), op.object().namespace))
        }
        ApiFailure::LoginExpired | ApiFailure::LoginNeeded | ApiFailure::LoginRefused => {
            Refusal::Rejected(failure.text)
        }
        _ if answered => Refusal::Rejected(failure.text),
        _ if failed => Refusal::Failed(failure.text),
        _ => Refusal::NoAnswer(failure.text),
    }
}

const NO_LINE: &str = "The audit log has no line for this result: ";

pub fn no_line(err: &anyhow::Error) -> String {
    format!("{NO_LINE}{}", bounded(&format!("{err:#}")))
}

impl Outcome {
    // The line that says that the audit log took none for the result.
    pub fn unlogged(&self) -> Option<String> {
        let line = self.message.lines().find(|line| line.starts_with(NO_LINE));
        line.map(str::to_owned)
    }

    // The message without that line, which is its last one.
    pub fn reason(&self) -> &str {
        let end = self.message.find(NO_LINE).unwrap_or(self.message.len());
        self.message[..end].trim_end()
    }
}

fn verdict(op: &Op, result: kube::Result<()>) -> Verdict {
    let message = match result.map_err(|err| refusal(op, err)) {
        Ok(_) => {
            return Verdict {
                allowed: true,
                message: match op {
                    Op::Drain { .. } => "Dry-run passed: Kubernetes would close the node.".into(),
                    _ => "Dry-run passed: Kubernetes would accept this.".into(),
                },
            };
        }
        Err(Refusal::NotAllowed(text)) => text,
        Err(Refusal::Rejected(reason) | Refusal::Failed(reason)) => {
            format!("Dry-run rejected, so {UNCHANGED}\n{reason}")
        }
        Err(Refusal::NoAnswer(reason)) => {
            format!("Kubernetes did not answer the dry-run, so {UNCHANGED}\n{reason}")
        }
    };
    Verdict {
        allowed: false,
        message,
    }
}

// No list shows a shell, and the one of the CronJobs no Job that was started by hand.
fn no_answer(op: &Op) -> String {
    if let Some(job) = op.maybe_created_job() {
        return format!("No answer. {job}.");
    }
    match op {
        Op::Exec { container, .. } => format!(
            "No answer. It may have been done; then a sh is left in the container {}: \
             it runs no command and ends with the container.",
            bounded(container)
        ),
        _ => NO_ANSWER.into(),
    }
}

fn outcome(op: &Op, result: kube::Result<Option<u64>>) -> Outcome {
    let message = match result.map_err(|err| refusal(op, err)) {
        Ok(template) => {
            return Outcome {
                template,
                ..Outcome::done()
            };
        }
        Err(Refusal::NotAllowed(text)) => text,
        Err(Refusal::Rejected(reason)) => format!("{NOT_DONE}\n{reason}"),
        Err(Refusal::Failed(reason) | Refusal::NoAnswer(reason)) => {
            format!("{}\n{reason}", no_answer(op))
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
pub mod tests {
    use super::*;
    use crate::describe::{
        Describe, describe_deployment, describe_gateway_api, describe_hpa, describe_ingress,
        describe_pod, describe_pvc,
    };
    use crate::owner::owned_replica_sets;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::mpsc::{Receiver, channel};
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
    pub fn stub_with(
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

    pub fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("k8rs-ops-{name}-{}", std::process::id()));
        let _ = std::fs::remove_file(dir.join("audit.log"));
        dir.join("audit.log")
    }

    pub fn clean(path: &std::path::Path) {
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
    }

    pub fn ops(runtime: &Runtime, url: &str, audit: AuditLog) -> Ops {
        let _guard = runtime.enter();
        let config = crate::k8s::watch_config(&kube::Config::new(url.parse().unwrap()));
        Ops::new("kind-k8rs".into(), Client::try_from(config).unwrap(), audit)
    }

    pub fn outcomes(path: &std::path::Path) -> Vec<String> {
        let text = std::fs::read_to_string(path).unwrap();
        text.lines()
            .map(|l| l.rsplit('\t').next().unwrap().to_owned())
            .collect()
    }

    const OBJECT: &str =
        r#"{"apiVersion":"apps/v1","kind":"Deployment","metadata":{"name":"web"}}"#;

    const WEB: &str = r#"{"metadata":{"name":"web","uid":"u-1"},"spec":{"replicas":2}}"#;
    const PAUSED: &str = r#"{"metadata":{"name":"web","uid":"u-1"},"spec":{"paused":true}}"#;

    // The deployment the edits of these tests start from.
    const EDITED: &str = r#"{"apiVersion":"apps/v1","kind":"Deployment","metadata":{"name":"web","namespace":"lab","uid":"u-1","resourceVersion":"7"},"spec":{"replicas":2,"selector":{},"template":{"spec":{"containers":[{"name":"c","image":"a"}]}}},"status":{"replicas":2}}"#;
    const EDITED_TO_3: &str = r#"{"apiVersion":"apps/v1","kind":"Deployment","metadata":{"name":"web","namespace":"lab","uid":"u-1","resourceVersion":"8"},"spec":{"replicas":3,"selector":{},"template":{"spec":{"containers":[{"name":"c","image":"a"}]}}},"status":{"replicas":2}}"#;

    fn edit_of(object: &str) -> Op {
        let object: Value = k8s_openapi::serde_json::from_str(object).unwrap();
        Op::Replace {
            target: op().workload().unwrap().clone(),
            from: Edited(Arc::new(k8s_openapi::serde_json::from_str(EDITED).unwrap())),
            object: Edited(Arc::new(object)),
        }
    }

    // The answer to the reads, then the one to the writes.
    fn edit_stub(
        now: (u16, &'static str),
        made: (u16, &'static str),
    ) -> (String, Receiver<String>) {
        stub_with(move |head| if head.starts_with("GET") { now } else { made })
    }

    #[test]
    fn an_edit_is_tried_strictly_shown_and_then_sent_with_the_version_it_started_from() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = edit_stub((200, EDITED), (200, EDITED_TO_3));
        let path = scratch("edit");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        // A version in the text is not the one that counts.
        let edit = edit_of(&EDITED_TO_3.replace("\"u-1\"", "\"u-9\""));
        let checked = runtime.block_on(ops.check(&edit)).unwrap();
        assert!(checked.verdict.allowed, "{:?}", checked.verdict);
        assert_eq!(
            checked.consequence.as_deref(),
            Some("2 → 3: one more pod is started.")
        );
        let changes = checked.changes.unwrap();
        assert_eq!(changes.count(false, crate::changes::Sign::Added), 1);
        assert!(requests.recv().unwrap().starts_with("GET "));
        let tried = requests.recv().unwrap();
        assert!(tried.starts_with("PUT /apis/apps/v1/namespaces/lab/deployments/web?"));
        for part in [
            "dryRun=All",
            "fieldManager=k8rs",
            "fieldValidation=Strict",
            r#""resourceVersion":"7""#,
            r#""uid":"u-1""#,
            r#""replicas":3"#,
        ] {
            assert!(tried.contains(part), "no {part} in {tried}");
        }
        assert!(runtime.block_on(ops.apply(&edit)).unwrap().ok);
        assert!(requests.recv().unwrap().starts_with("GET "));
        let sent = requests.recv().unwrap();
        assert!(!sent.contains("dryRun"), "{sent}");
        assert!(sent.contains(r#""resourceVersion":"7""#), "{sent}");
        let lines = outcomes(&path);
        let accepted = "dry-run: Dry-run passed: Kubernetes would accept this.";
        assert_eq!(lines, [accepted, "sending", "Done."]);
        let log = std::fs::read_to_string(&path).unwrap();
        assert!(log.contains("kubectl edit deployment web -n lab"), "{log}");
        clean(&path);
    }

    const ELSE: &str =
        "Someone else changed lab/web while you were editing, so nothing was changed.";

    #[test]
    fn an_object_that_someone_else_changed_is_not_replaced() {
        const NEWER: &str = r#"{"metadata":{"name":"web","uid":"u-1","resourceVersion":"8"}}"#;
        const CONFLICT: &str = r#"{"kind":"Status","apiVersion":"v1","status":"Failure","reason":"Conflict","message":"Operation cannot be fulfilled on deployments.apps \"web\": the object has been modified; please apply your changes to the latest version and try again","code":409}"#;
        let runtime = Runtime::new().unwrap();
        // Seen by the read, and between the read and the call.
        for (now, writes) in [((200, NEWER), 0), ((200, EDITED), 1)] {
            let (url, requests) = edit_stub(now, (409, CONFLICT));
            let path = scratch(&format!("edit-conflict-{writes}"));
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let edit = edit_of(EDITED_TO_3);
            let verdict = runtime.block_on(ops.check(&edit)).unwrap().verdict;
            assert_eq!((verdict.allowed, verdict.message.as_str()), (false, ELSE));
            assert!(is_outdated(&edit, &verdict.message));
            let outcome = runtime.block_on(ops.apply(&edit)).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (false, ELSE));
            let puts = requests.try_iter().filter(|r| r.starts_with("PUT")).count();
            assert_eq!(puts, writes * 2);
            clean(&path);
        }
    }

    #[test]
    fn an_edit_that_is_refused_says_why_without_the_values() {
        const INVALID: &str = r#"{"kind":"Status","apiVersion":"v1","status":"Failure","reason":"Invalid","message":"Deployment.apps \"web\" is invalid: spec.template.spec: Invalid value: {\"env\":\"made-up\"}: no","code":422}"#;
        const UNKNOWN: &str = r#"{"kind":"Status","apiVersion":"v1","status":"Failure","reason":"BadRequest","message":"Deployment in version \"v1\" cannot be handled as a Deployment: strict decoding error: unknown field \"spec.replicaz\"","code":400}"#;
        const FORBIDDEN: &str = r#"{"kind":"Status","apiVersion":"v1","status":"Failure","reason":"Forbidden","message":"deployments.apps \"web\" is forbidden: User \"u\" cannot update resource \"deployments\" in API group \"apps\" in the namespace \"lab\"","code":403}"#;
        let runtime = Runtime::new().unwrap();
        for (made, want) in [
            (
                (422, INVALID),
                "Dry-run rejected, so nothing was changed.\nspec.template.spec: Invalid value: …: no",
            ),
            (
                (403, FORBIDDEN),
                "You may not do this: 403, update deployments in namespace lab.",
            ),
            (
                (400, UNKNOWN),
                "Dry-run rejected, so nothing was changed.\nunknown field \"spec.replicaz\"",
            ),
            (
                (200, EDITED),
                "Kubernetes would change nothing, so nothing was sent.",
            ),
        ] {
            let (url, _requests) = edit_stub((200, EDITED), made);
            let path = scratch("edit-refused");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let edit = edit_of(EDITED_TO_3);
            let checked = runtime.block_on(ops.check(&edit)).unwrap();
            assert!(!checked.verdict.allowed && checked.changes.is_none());
            assert_eq!(checked.verdict.message, want);
            assert!(!is_outdated(&edit, want));
            assert!(!format!("{edit:?}").contains("replicas"), "{edit:?}");
            clean(&path);
        }
    }

    #[test]
    fn a_new_status_does_not_stop_an_edit() {
        const LATER: &str = r#"{"apiVersion":"apps/v1","kind":"Deployment","metadata":{"name":"web","namespace":"lab","uid":"u-1","resourceVersion":"9"},"spec":{"replicas":2,"selector":{},"template":{"spec":{"containers":[{"name":"c","image":"a"}]}}},"status":{"replicas":1}}"#;
        let runtime = Runtime::new().unwrap();
        let (url, requests) = edit_stub((200, LATER), (200, EDITED_TO_3));
        let path = scratch("edit-status");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let edit = edit_of(EDITED_TO_3);
        let verdict = runtime.block_on(ops.check(&edit)).unwrap().verdict;
        assert!(verdict.allowed, "{verdict:?}");
        assert!(runtime.block_on(ops.apply(&edit)).unwrap().ok);
        let puts: Vec<String> = requests
            .try_iter()
            .filter(|r| r.starts_with("PUT"))
            .collect();
        assert_eq!(puts.len(), 2);
        // Still the version that was read, so a change in between is refused.
        assert!(puts.iter().all(|r| r.contains(r#""resourceVersion":"9""#)));
        clean(&path);
    }

    #[test]
    fn an_edit_that_moves_the_first_pod_deletes_disks_too() {
        const FROM_0: &str = r#"{"apiVersion":"apps/v1","kind":"StatefulSet","metadata":{"name":"web","uid":"u-1","resourceVersion":"7"},"spec":{"replicas":2,"persistentVolumeClaimRetentionPolicy":{"whenScaled":"Delete"},"selector":{},"serviceName":"s","template":{},"volumeClaimTemplates":[{"metadata":{"name":"d"}}]}}"#;
        let with = |start: i64, replicas: i64| {
            let mut object: Value = k8s_openapi::serde_json::from_str(FROM_0).unwrap();
            object["spec"]["ordinals"] = json!({ "start": start });
            object["spec"]["replicas"] = replicas.into();
            object
        };
        assert!(loses_disks(&with(0, 2), &with(1, 2)));
        assert!(loses_disks(&with(0, 2), &with(0, 1)));
        assert!(loses_disks(&with(3, 2), &with(0, 4)));
        assert!(!loses_disks(&with(1, 2), &with(0, 3)));
        assert!(!loses_disks(&with(0, 0), &with(5, 2)));
    }

    #[test]
    fn an_edit_that_would_delete_disks_is_left_to_scale() {
        const DB: &str = r#"{"apiVersion":"apps/v1","kind":"StatefulSet","metadata":{"name":"web","uid":"u-1","resourceVersion":"7"},"spec":{"replicas":2,"persistentVolumeClaimRetentionPolicy":{"whenScaled":"Delete"},"selector":{},"serviceName":"s","template":{},"volumeClaimTemplates":[{"metadata":{"name":"d"}}]}}"#;
        const DB_ONE: &str = r#"{"apiVersion":"apps/v1","kind":"StatefulSet","metadata":{"name":"web","uid":"u-1","resourceVersion":"7"},"spec":{"replicas":1,"persistentVolumeClaimRetentionPolicy":{"whenScaled":"Delete"},"selector":{},"serviceName":"s","template":{},"volumeClaimTemplates":[{"metadata":{"name":"d"}}]}}"#;
        let runtime = Runtime::new().unwrap();
        let (url, _requests) = edit_stub((200, DB), (200, DB_ONE));
        let path = scratch("edit-disks");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let mut edit = edit_of(DB_ONE);
        if let Op::Replace { target, from, .. } = &mut edit {
            target.kind = Workload::StatefulSet;
            *from = Edited(Arc::new(k8s_openapi::serde_json::from_str(DB).unwrap()));
        }
        let checked = runtime.block_on(ops.check(&edit)).unwrap();
        assert_eq!(
            checked.verdict.message,
            "This would also delete the disks of the pods that stop, so nothing was changed.\n\
             Set the number of pods with s (scale): it asks for the name first."
        );
        assert!(!checked.verdict.allowed);
        assert!(outcomes(&path)[0].starts_with("refused: "));
        clean(&path);
    }

    #[test]
    fn an_edit_is_not_tried_without_an_audit_log() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = edit_stub((200, EDITED), (200, EDITED_TO_3));
        let ops = ops(&runtime, &url, AuditLog::new(None));
        assert!(runtime.block_on(ops.check(&edit_of(EDITED_TO_3))).is_err());
        assert!(runtime.block_on(ops.apply(&edit_of(EDITED_TO_3))).is_err());
        assert!(requests.try_iter().all(|r| r.starts_with("GET")));
    }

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
    fn the_audit_line_of_an_added_file_has_the_flags_that_reach_it() {
        let runtime = Runtime::new().unwrap();
        let (url, _requests) = stub(200, WEB);
        let path = scratch("added-file");
        let mut ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        for (name, column, flag) in [
            ("a; b", "a; b", "'a; b'"),
            ("de\u{200b}v", r"de\u{200b}v", r"'de\u{200b}v'"),
        ] {
            ops.context = ContextId {
                file: Some("/srv/izmir.yaml".into()),
                name: name.into(),
            };
            ops.cancel(&op()).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            let want = format!(
                "\t{column}\tlab\tDeployment\tweb\tkubectl --kubeconfig /srv/izmir.yaml \
                 --context {flag} rollout restart deployment web -n lab\t"
            );
            assert!(text.contains(&want), "{text}");
        }
        clean(&path);
    }

    #[test]
    fn the_audit_line_names_a_context_that_is_not_the_current_one() {
        let runtime = Runtime::new().unwrap();
        let (url, _requests) = stub(200, WEB);
        let path = scratch("off-current");
        let mut ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        ops.context = "a; b".into();
        for (off_current, flags) in [(true, " --context 'a; b'"), (false, "")] {
            ops = ops.with_off_current(off_current);
            ops.cancel(&op()).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            let want = format!(
                "\ta; b\tlab\tDeployment\tweb\tkubectl{flags} rollout restart deployment web -n lab\t"
            );
            assert!(text.lines().last().unwrap().contains(&want), "{text}");
        }
        clean(&path);
    }

    #[test]
    fn a_long_context_name_leaves_the_write_in_the_audit_line() {
        let runtime = Runtime::new().unwrap();
        let (url, _requests) = stub(200, WEB);
        let path = scratch("long-context");
        let mut ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        for name in [
            "c".repeat(5000),
            format!("{}prod", "\u{200b}".repeat(520)),
            "'".repeat(5000),
        ] {
            ops.context = ContextId {
                file: Some("/srv/izmir.yaml".into()),
                name,
            };
            ops.cancel(&op()).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            let line = text.lines().last().unwrap();
            let command = line.split('\t').nth(5).unwrap();
            assert!(
                command.starts_with("kubectl --kubeconfig /srv/izmir.yaml --context "),
                "{command}"
            );
            assert!(
                command.ends_with("…' rollout restart deployment web -n lab"),
                "{command}"
            );
        }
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

    const CURRENT: &str = r#"{"apiVersion":"apps/v1","kind":"Deployment","metadata":{"name":"web",
        "namespace":"lab","uid":"u-1","resourceVersion":"7","generation":2,
        "annotations":{"deployment.kubernetes.io/revision":"2"}},
        "spec":{"replicas":2,"selector":{"matchLabels":{"app":"web"}},
        "template":{"spec":{"containers":[{"name":"c","image":"b:no"}]}}},
        "status":{"observedGeneration":2}}"#;
    const VERSIONS: &str = r#"{"apiVersion":"apps/v1","kind":"PartialObjectMetadataList","metadata":{},
        "items":[{"metadata":{"name":"web-1","namespace":"lab","uid":"u-rs",
        "annotations":{"deployment.kubernetes.io/revision":"1"},"ownerReferences":[
        {"apiVersion":"apps/v1","kind":"Deployment","name":"web","uid":"u-1","controller":true}]}}]}"#;
    const VERSION: &str = r#"{"metadata":{"name":"web-1","namespace":"lab","uid":"u-rs",
        "annotations":{"deployment.kubernetes.io/revision":"1"}},
        "spec":{"template":{"metadata":{"labels":{"app":"web","pod-template-hash":"5f"}},
        "spec":{"containers":[{"name":"c","image":"b:1"}]}}}}"#;

    fn exec() -> Op {
        Op::Exec {
            namespace: "lab".into(),
            pod: "web-1".into(),
            uid: "u-1".into(),
            container: "c".into(),
            command: vec!["sh".into()],
        }
    }

    // What `open_shell` said, the audit lines and the requests.
    fn refused_shell(
        name: &str,
        code: u16,
        body: &'static str,
    ) -> (String, Vec<String>, Vec<String>) {
        const POD: &str = r#"{"metadata":{"name":"web-1","uid":"u-1"}}"#;
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub_with(move |request| match request.contains("/exec?") {
            true => (code, body),
            false if code == 0 => (200, body),
            false => (200, POD),
        });
        let path = scratch(name);
        let ops = Arc::new(ops(&runtime, &url, AuditLog::new(Some(path.clone()))));
        let Err(outcome) = runtime
            .block_on(ops.open_shell(&exec(), &watch::channel(Halt::Go).1))
            .unwrap()
        else {
            panic!("a shell opened");
        };
        assert!(!outcome.ok);
        let lines = outcomes(&path);
        clean(&path);
        (outcome.message, lines, requests.try_iter().collect())
    }

    #[test]
    fn a_shell_asks_for_the_pod_and_its_exec_only_and_names_the_missing_right() {
        const NO: &str = r#"{"kind":"Status","apiVersion":"v1","status":"Failure","reason":"Forbidden",
            "message":"pods \"web-1\" is forbidden: User \"u\" cannot VERB resource \"pods/exec\" in API group \"\" in the namespace \"lab\"","code":403}"#;
        for verb in ["create", "get"] {
            let body = Box::leak(NO.replace("VERB", verb).into_boxed_str());
            let (said, lines, requests) = refused_shell(&format!("shell-{verb}"), 403, body);
            let text = format!("Not allowed: your user needs {verb} on pods/exec.");
            assert_eq!(said, text);
            assert_eq!(lines, ["sending", &text]);
            assert_eq!(requests.len(), 2, "{requests:?}");
            assert!(requests[0].starts_with("GET /api/v1/namespaces/lab/pods/web-1 "));
            let asked = &requests[1];
            assert!(asked.contains("/pods/web-1/exec?"), "{asked}");
            for part in ["container=c", "command=sh", "tty=true", "stdin=true"] {
                assert!(asked.contains(part), "no {part}: {asked}");
            }
        }
    }

    // The server lets a user with only `get` in, then asks for `create` itself and gives no reason,
    // or only the bindings that RBAC could not read.
    #[test]
    fn a_refusal_that_names_no_right_is_the_missing_create() {
        const NO: &str = r#"{"kind":"Status","apiVersion":"v1","status":"Failure","reason":"Forbidden",
            "message":"pods \"web-1\" is forbidden: WHY","code":403}"#;
        const POD: &str = r#"{"metadata":{"name":"web-1","uid":"u-1"}}"#;
        let body =
            |why: &str| -> &'static str { Box::leak(NO.replace("WHY", why).into_boxed_str()) };
        for (nr, why) in [
            "",
            "RBAC: role.rbac.authorization.k8s.io \\\"x\\\" not found",
        ]
        .into_iter()
        .enumerate()
        {
            let (said, lines, _) = refused_shell(&format!("shell-why-{nr}"), 403, body(why));
            let text = "Not allowed: your user needs create on pods/exec.";
            assert_eq!(said, text);
            assert_eq!(lines, ["sending", text]);
            let (said, lines, _) =
                refused_forward(&format!("forward-why-{nr}"), (403, body(why)), (200, POD));
            let text = "Not allowed: your user needs create on pods/portforward.";
            assert_eq!(said, text);
            assert_eq!(lines, ["sending", text]);
        }
        // A policy refuses with a 403 too.
        let (said, ..) = refused_shell("shell-policy", 403, body("no shells here"));
        assert_eq!(
            said,
            "Not done.\npods \"web-1\" is forbidden: no shells here"
        );
    }

    #[test]
    fn a_shell_does_not_open_in_a_pod_made_anew_and_a_failure_is_no_change() {
        let other = r#"{"metadata":{"name":"web-1","uid":"u-2"}}"#;
        let (said, lines, requests) = refused_shell("shell-anew", 0, other);
        assert!(
            said.starts_with("lab/web-1 was deleted and made again"),
            "{said}"
        );
        assert_eq!(lines, ["sending".to_owned(), format!("refused: {said}")]);
        assert_eq!(requests.len(), 1);
        let broken = r#"{"kind":"Status","status":"Failure","message":"no node","code":500}"#;
        let (said, ..) = refused_shell("shell-500", 500, broken);
        assert_eq!(said, "Not done.\nno node");
    }

    // A load balancer says it after it passed the exec on.
    #[test]
    fn a_shell_may_have_started_when_only_a_gateway_answered() {
        const GATEWAY: &str = r#"{"message":"timed out"}"#;
        for (code, body) in [(502, "bad"), (503, "reset"), (504, "late"), (504, GATEWAY)] {
            let (said, lines, _) =
                refused_shell(&format!("shell-{code}-{}", body.len()), code, body);
            let says = "No answer. It may have been done; then a sh is left in the container c: \
                it runs no command and ends with the container.\n";
            assert!(said.starts_with(says), "{code}: {said}");
            assert_eq!(lines, ["sending", &said.replace('\n', " ")]);
        }
        // The exec was taken, but a proxy lost the headers of the answer.
        let (said, ..) = refused_shell("shell-101", 101, "");
        assert!(said.starts_with("No answer. "), "{said}");
        let (said, ..) = refused_shell("shell-404", 404, "no such pod");
        assert!(said.starts_with("Not done.\n"), "{said}");
    }

    #[test]
    fn a_shell_that_got_no_answer_may_have_started() {
        let late =
            kube::Error::Service(Box::new(std::io::Error::from(std::io::ErrorKind::TimedOut)));
        let said = outcome(&exec(), Err(late)).message;
        assert!(
            said.starts_with("No answer. It may have been done;"),
            "{said}"
        );
    }

    #[test]
    fn a_shell_that_got_no_answer_names_the_container_it_may_be_left_in() {
        let late =
            || kube::Error::Service(Box::new(std::io::Error::from(std::io::ErrorKind::TimedOut)));
        let mut op = exec();
        if let Op::Exec { container, .. } = &mut op {
            *container = "side\u{1b}\ncar".into();
        }
        assert_eq!(
            outcome(&op, Err(late())).message,
            "No answer. It may have been done; then a sh is left in the container sidecar: \
             it runs no command and ends with the container.\ntimed out"
        );
    }

    fn forward() -> Op {
        Op::PortForward {
            namespace: "lab".into(),
            pod: "web-1".into(),
            uid: "u-1".into(),
            remote: 80,
            local: crate::forward::tests::free_port(),
        }
    }

    // What `open_forward` said, the audit lines and the requests; `pod` answers the read.
    fn refused_forward(
        name: &str,
        connection: (u16, &'static str),
        pod: (u16, &'static str),
    ) -> (String, Vec<String>, Vec<String>) {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub_with(move |request| match request.contains("/portforward?") {
            true => connection,
            false => pod,
        });
        let path = scratch(name);
        let ops = Arc::new(ops(&runtime, &url, AuditLog::new(Some(path.clone()))));
        let op = forward();
        let opened = runtime.block_on(ops.open_forward(&op, &watch::channel(Halt::Go).1));
        let Some(Err(outcome)) = opened.unwrap() else {
            panic!("it opened");
        };
        let lines = outcomes(&path);
        clean(&path);
        (outcome.message, lines, requests.try_iter().collect())
    }

    const NO_LOGIN: (u16, &str) = (
        401,
        r#"{"kind":"Status","status":"Failure","reason":"Unauthorized","message":"Unauthorized","code":401}"#,
    );

    // As a cluster in which every object is there, except that `refused` gets `answer`.
    fn answer_but(
        refused: &str,
        answer: (u16, &'static str),
        request: &str,
    ) -> (u16, &'static str) {
        match request {
            _ if request.contains(refused) => answer,
            _ if request.contains("/nodes/") => {
                (200, r#"{"metadata":{"name":"worker-2","uid":"u-n"}}"#)
            }
            _ if request.contains("/pods/web-1") => THE_POD,
            _ if request.contains("/pods?") || request.contains("/poddisruptionbudgets?") => {
                (200, r#"{"metadata":{},"items":[]}"#)
            }
            _ => versions(request),
        }
    }

    // Whether the login program may still run after `ask`.
    fn stays_open(
        refused: &'static str,
        answer: (u16, &'static str),
        ask: impl AsyncFnOnce(&Ops),
    ) -> bool {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub_with(move |request| answer_but(refused, answer, request));
        let (gate, open) = crate::login::tests::open_gate();
        let name: String = refused
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let path = scratch(&format!("gate-{name}-{}", answer.0));
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone()))).with_login(Some(&gate));
        runtime.block_on(ask(&ops));
        // A read alone writes no line.
        if path.exists() {
            clean(&path);
        }
        let asked: Vec<_> = requests.try_iter().collect();
        assert!(
            asked.iter().any(|r| r.contains(refused)),
            "{refused}: {asked:?}"
        );
        open.exists()
    }

    #[test]
    fn a_refused_login_closes_the_gate_wherever_it_is_met() {
        let restart = || Op::restart(op().workload().unwrap().clone());
        let check = async |ops: &Ops, op: Op| drop(ops.check(&op).await);
        for refused in ["GET ", "PATCH "] {
            let open = stays_open(refused, NO_LOGIN, async |ops| check(ops, restart()).await);
            assert!(!open, "restart, {refused}");
        }
        let number = async |ops: &Ops| drop(ops.current_pods(op().workload().unwrap()).await);
        assert!(!stays_open("GET ", NO_LOGIN, number), "number of a scale");
        for refused in ["/replicasets?", "/replicasets/web-1"] {
            let open = stays_open(refused, NO_LOGIN, async |ops| check(ops, undo(None)).await);
            assert!(!open, "undo, {refused}");
        }
        for refused in ["/nodes/", "/pods?", "/poddisruptionbudgets?"] {
            let open = stays_open(refused, NO_LOGIN, async |ops| {
                drop(ops.plan(&drain()).await)
            });
            assert!(!open, "drain, {refused}");
        }
        let read = "GET /api/v1/namespaces/lab/pods/web-1 ";
        for (name, open) in [
            (
                "gone",
                stays_open(read, NO_LOGIN, async |ops| {
                    drop(ops.is_gone(&forward()).await)
                }),
            ),
            (
                "leaving",
                stays_open(read, NO_LOGIN, async |ops| {
                    assert!(ops.is_leaving(&exec()).await)
                }),
            ),
            (
                "tunnel",
                stays_open(read, NO_LOGIN, async |ops| {
                    drop(ops.tunnel(&forward()).await)
                }),
            ),
        ] {
            assert!(!open, "{name}");
        }
    }

    #[test]
    fn a_write_and_the_try_of_an_edit_that_are_refused_for_the_login_close_the_gate() {
        let runtime = Runtime::new().unwrap();
        let (gate, open) = crate::login::tests::open_gate();
        for (edit, says) in [(true, "PUT "), (false, "PATCH ")] {
            gate.open().unwrap();
            let (url, requests) = edit_stub((200, EDITED), NO_LOGIN);
            let path = scratch("login-write");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let ops = ops.with_login(Some(&gate));
            if edit {
                let checked = runtime.block_on(ops.check(&edit_of(EDITED_TO_3))).unwrap();
                assert!(!checked.verdict.allowed);
            } else {
                assert!(!runtime.block_on(ops.apply(&op())).unwrap().ok);
            }
            assert!(requests.try_iter().any(|r| r.starts_with(says)));
            assert!(!open.exists(), "{says}");
            clean(&path);
        }
    }

    // Polls of a drain that each run the program, or not, with these answers.
    fn gate_after_polls(name: &str, runs: bool, answers: &[(u16, &'static str)]) -> bool {
        let runtime = Runtime::new().unwrap();
        let (given, nth) = (answers.to_vec(), std::sync::atomic::AtomicUsize::new(0));
        let (url, _requests) = stub_with(move |request| {
            let read = request.contains("/pods/web-1");
            let nth = if read {
                nth.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            } else {
                0
            };
            answer_but("/pods/web-1", given[nth], request)
        });
        let (gate, open) = crate::login::tests::open_gate();
        let ops = ops(&runtime, &url, AuditLog::new(Some(scratch(name))));
        let ops = ops.with_login(Some(&gate));
        for _ in answers {
            assert!(open.exists(), "too early");
            if runs {
                crate::login::tests::note_run(&open);
            }
            drop(runtime.block_on(ops.is_gone(&forward())));
            std::thread::sleep(Duration::from_millis(600));
        }
        open.exists()
    }

    #[test]
    fn calls_that_fail_and_run_the_program_each_time_close_the_gate() {
        assert!(!gate_after_polls("in-vain", true, &[NO_NODE; 5]));
        assert!(gate_after_polls("no-run", false, &[NO_NODE; 5]));
    }

    #[test]
    fn a_call_that_goes_well_or_is_refused_with_an_answer_is_not_in_vain() {
        const CHANGED: (u16, &str) = (
            409,
            r#"{"kind":"Status","status":"Failure","reason":"Conflict","message":"changed","code":409}"#,
        );
        let mut one_well = [NO_NODE; 6];
        one_well[2] = THE_POD;
        assert!(gate_after_polls("one-well", true, &one_well));
        assert!(gate_after_polls("answered", true, &[CHANGED; 5]));
    }

    #[test]
    fn the_gate_stays_open_when_the_login_was_not_refused() {
        const NO_RIGHT: (u16, &str) = (
            403,
            r#"{"kind":"Status","status":"Failure","reason":"Forbidden","message":"no","code":403}"#,
        );
        let gone = async |ops: &Ops| drop(ops.is_gone(&forward()).await);
        for answer in [NO_RIGHT, NO_NODE, NO_POD, THE_POD] {
            assert!(stays_open("/pods/web-1", answer, gone), "{answer:?}");
        }
        // The kubelet may refuse the API server, which took the login.
        let tunnel = async |ops: &Ops| drop(ops.tunnel(&forward()).await);
        assert!(stays_open("/portforward?", NO_LOGIN, tunnel));
    }

    const NO_NODE: (u16, &str) = (
        500,
        r#"{"kind":"Status","status":"Failure","message":"no node","code":500}"#,
    );
    const NO_POD: (u16, &str) = (
        404,
        r#"{"kind":"Status","status":"Failure","reason":"NotFound","message":"pods \"web-1\" not found","code":404}"#,
    );
    const THE_POD: (u16, &str) = (200, r#"{"metadata":{"name":"web-1","uid":"u-1"}}"#);

    #[test]
    fn a_forward_that_does_not_open_says_first_what_is_wrong_with_the_pod() {
        const NO_GET: (u16, &str) = (
            403,
            r#"{"kind":"Status","status":"Failure","reason":"Forbidden","message":"pods \"web-1\" is forbidden: User \"u\" cannot get resource \"pods\"","code":403}"#,
        );
        let gone = "lab/web-1 no longer exists.";
        let denied = "You may not do this: 403, get pods in namespace lab.";
        for (name, connection, pod, says, lead) in [
            ("forward-gone", NO_POD, NO_POD, gone, "refused: "),
            ("forward-get", NO_NODE, NO_GET, denied, "refused: "),
            ("forward-500", NO_NODE, THE_POD, "Not done.\nno node", ""),
        ] {
            let (said, lines, _) = refused_forward(name, connection, pod);
            assert_eq!(said, says);
            let line = format!("{lead}{}", says.replace('\n', " "));
            assert_eq!(lines, ["sending", &line]);
        }
    }

    // A quit that came with the answer of a read before it would be seen only after the connection.
    #[test]
    fn a_forward_reads_its_pod_only_after_the_connection() {
        let (_, _, requests) = refused_forward("forward-order", NO_NODE, THE_POD);
        let asked: Vec<_> = requests
            .iter()
            .map(|request| request.contains("/portforward?"))
            .collect();
        assert_eq!(asked, [true, false], "{requests:?}");
    }

    #[test]
    fn a_forward_to_a_cluster_that_is_silent_is_given_up_soon_after_the_connection() {
        let runtime = Runtime::new().unwrap();
        // It takes what comes and never answers.
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", silent.local_addr().unwrap());
        let ops = ops(&runtime, &url, AuditLog::new(None));
        let op = forward();
        let began = Instant::now();
        let made = runtime.block_on(ops.port_forward(&op, LATE_READ));
        let Err(Astray::Unread(why)) = made else {
            panic!("the pod was read");
        };
        assert!(why.starts_with("lab/web-1 could not be read"), "{why}");
        let took = began.elapsed();
        assert!(took < Duration::from_secs(14), "it took {took:?}");
    }

    #[test]
    fn an_open_forward_learns_that_its_pod_is_gone_also_from_a_slow_cluster() {
        let runtime = Runtime::new().unwrap();
        // One after the other: the read is answered 3 s after the connection was given up.
        let (url, _requests) = stub_with(|request| {
            if request.contains("/portforward?") {
                std::thread::sleep(API_TIMEOUT + Duration::from_secs(3));
            }
            NO_POD
        });
        let ops = ops(&runtime, &url, AuditLog::new(None));
        let made = runtime.block_on(ops.tunnel(&forward()));
        assert_eq!(made.err(), Some(Trouble::PodGone));
    }

    // clippy.toml cannot ban two of the calls in the one file that may make the others.
    #[test]
    fn every_connection_to_a_pod_goes_through_connect() {
        let source = include_str!("ops.rs");
        let (code, _) = source.split_once("#[cfg(test)]").unwrap();
        for call in ["exec", "portforward"] {
            let named = |lead: &str| code.matches(&format!("{lead}{call}(")).count();
            let made = (named("."), named("::"), named("self.connect(op, pods."));
            assert_eq!(made, (1, 0, 1), "{call}");
        }
    }

    #[test]
    fn a_shell_shows_the_kubectl_command_with_the_flags_before_the_dashes() {
        let shown = exec().kubectl().to_string();
        assert_eq!(shown, "kubectl exec -it web-1 -n lab -c c -- sh");
    }

    fn undo(to: Option<GoBack>) -> Op {
        let target = op().workload().unwrap().clone();
        let pod = None;
        Op::RolloutUndo { target, pod, to }
    }

    fn versions(request: &str) -> (u16, &'static str) {
        match request.contains("/replicasets?") {
            true => (200, VERSIONS),
            _ if request.contains("/replicasets/web-1") => (200, VERSION),
            false => (200, CURRENT),
        }
    }

    #[test]
    fn an_undo_sends_the_version_that_the_check_told_of() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub_with(versions);
        let path = scratch("undo");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let checked = runtime.block_on(ops.check(&undo(None))).unwrap();
        assert!(checked.verdict.allowed, "{checked:?}");
        let text = checked.consequence.unwrap();
        assert!(text.starts_with("lab/web goes back to its previous version, revision 1. "));
        assert_eq!(checked.undo.as_ref().unwrap().replica_set, "web-1");
        let outcome = runtime
            .block_on(ops.apply(&undo(checked.undo.map(|to| *to))))
            .unwrap();
        assert!(outcome.ok, "{outcome:?}");
        let sent: Vec<String> = requests.try_iter().collect();
        assert_eq!(sent.len(), 8, "{sent:?}");
        assert!(sent[1].starts_with("GET /apis/apps/v1/namespaces/lab/replicasets?"));
        for (at, tried) in [(3, true), (7, false)] {
            let patch = &sent[at];
            assert!(patch.starts_with("PATCH /apis/apps/v1/namespaces/lab/deployments/web?"));
            assert_eq!(patch.contains("dryRun=All"), tried, "{patch}");
            assert_eq!(
                patch.contains(r#""resourceVersion":"7""#),
                !tried,
                "{patch}"
            );
            for part in [
                r#""$patch":"replace""#,
                r#""image":"b:1""#,
                r#""uid":"u-1""#,
            ] {
                assert!(patch.contains(part), "{part}: {patch}");
            }
            assert!(!patch.contains("pod-template-hash"), "{patch}");
        }
        assert_eq!(outcomes(&path).len(), 3);
        let log = std::fs::read_to_string(&path).unwrap();
        let command = "\tkubectl rollout undo deployment web --to-revision=1 -n lab\t";
        assert_eq!(log.matches(command).count(), 3, "{log}");
        clean(&path);
    }

    #[test]
    fn an_undo_brings_back_the_template_it_made() {
        const AFTER: &str = r#"{"apiVersion":"apps/v1","kind":"Deployment","metadata":{"name":"web",
            "uid":"u-1"},"spec":{"replicas":2,"template":{"metadata":{"labels":{"a":"b"}}}}}"#;
        let runtime = Runtime::new().unwrap();
        let (url, _requests) = stub_with(|request| match request.starts_with("PATCH ") {
            true => (200, AFTER),
            false => versions(request),
        });
        let path = scratch("undo-template");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let to = runtime.block_on(ops.check(&undo(None))).unwrap().undo;
        let to = to.map(|to| *to);
        let outcome = runtime.block_on(ops.apply(&undo(to))).unwrap();
        let after = k8s_openapi::serde_json::from_str(AFTER).unwrap();
        let made = rollout(Workload::Deployment, &after).template;
        assert_eq!((outcome.ok, outcome.template), (true, Some(made)));
        clean(&path);
    }

    #[test]
    fn an_undo_that_would_go_somewhere_else_now_is_not_sent() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub_with(versions);
        let path = scratch("undo-else");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let told = runtime.block_on(ops.check(&undo(None))).unwrap().undo;
        let mut other_image = *told.clone().unwrap();
        other_image.images[0].old = Some("b:other".into());
        let mut other_version = *told.unwrap();
        other_version.revision = 3;
        requests.try_iter().for_each(drop);
        let mut other_template = other_version.clone();
        (other_template.revision, other_template.content) = (1, 0);
        for to in [
            None,
            Some(other_image),
            Some(other_version),
            Some(other_template),
        ] {
            let outcome = runtime.block_on(ops.apply(&undo(to))).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (false, GONE_ON));
        }
        assert!(!requests.try_iter().any(|r| r.starts_with("PATCH ")));
        clean(&path);
    }

    #[test]
    fn a_version_that_became_another_one_since_the_list_is_not_tried() {
        const ANEW: &str = r#"{"metadata":{"name":"web-1","uid":"u-new",
            "annotations":{"deployment.kubernetes.io/revision":"1"}},"spec":{}}"#;
        const RENUMBERED: &str = r#"{"metadata":{"name":"web-1","uid":"u-rs",
            "annotations":{"deployment.kubernetes.io/revision":"3"}},"spec":{}}"#;
        let runtime = Runtime::new().unwrap();
        for body in [ANEW, RENUMBERED] {
            let (url, requests) =
                stub_with(
                    move |request| match request.contains("/replicasets/web-1") {
                        true => (200, body),
                        false => versions(request),
                    },
                );
            let path = scratch("undo-anew");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let verdict = runtime.block_on(ops.check(&undo(None))).unwrap().verdict;
            assert!(!verdict.allowed);
            let says = "Kubernetes has not finished reading the last change of lab/web yet.";
            assert!(verdict.message.starts_with(says), "{verdict:?}");
            assert!(!requests.try_iter().any(|r| r.starts_with("PATCH ")));
            clean(&path);
        }
    }

    #[test]
    fn a_change_at_the_moment_of_an_undo_is_said_in_plain_words() {
        let err = || {
            api_error(
                409,
                "the object has been modified; please apply your changes",
            )
        };
        assert_eq!(
            outcome(&undo(None), Err(err())).message,
            "Not done.\nlab/web changed at the same moment. Close this and try again."
        );
        assert!(
            outcome(&op(), Err(err()))
                .message
                .contains("has been modified")
        );
    }

    #[test]
    fn an_undo_without_the_right_to_the_versions_names_it_and_tries_nothing() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub_with(|request| match request.contains("/replicasets?") {
            true => (403, r#"{"message":"forbidden","code":403}"#),
            false => (200, CURRENT),
        });
        let path = scratch("undo-denied");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let checked = runtime.block_on(ops.check(&undo(None))).unwrap();
        assert_eq!(
            (checked.verdict.allowed, checked.verdict.message.as_str()),
            (
                false,
                "You may not do this: 403, list replicasets in namespace lab."
            )
        );
        assert!(!requests.try_iter().any(|r| r.starts_with("PATCH ")));
        assert!(outcomes(&path)[0].starts_with("refused: "));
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
    fn a_name_changed_for_the_log_is_not_recorded_as_another_name() {
        let runtime = Runtime::new().unwrap();
        for (i, (name, shown, word)) in [
            ("good", "good", "good"),
            ("good\u{200b}", r"good\u{200b}", r"'good\u{200b}'"),
            (
                "a\tb\n\u{202e}c",
                r"a\u{9}b\u{a}\u{202e}c",
                r"'a\u{9}b\u{a}\u{202e}c'",
            ),
            // Nothing is taken out of it.
            ("grün", "grün", "'grün'"),
            // The screen drops the first and keeps the others; none of them is seen.
            ("good\u{180b}", r"good\u{180b}", r"'good\u{180b}'"),
            ("grü\u{200d}", r"gr\u{fc}\u{200d}", r"'gr\u{fc}\u{200d}'"),
            ("good\u{3164}", r"good\u{3164}", r"'good\u{3164}'"),
            ("good\u{a0}", r"good\u{a0}", r"'good\u{a0}'"),
            ("good\u{1d159}", r"good\u{1d159}", r"'good\u{1d159}'"),
            ("good\u{13430}", r"good\u{13430}", r"'good\u{13430}'"),
            // A space is only noticed between letters.
            ("good ", r"good\u{20}", "'good '"),
            ("  a b", r"\u{20}\u{20}a b", "'  a b'"),
            ("good\u{2d7f}", r"good\u{2d7f}", r"'good\u{2d7f}'"),
            ("good\u{13441}", r"good\u{13441}", r"'good\u{13441}'"),
            ("good\u{13442}", r"good\u{13442}", r"'good\u{13442}'"),
            // A name that only looks like an escape.
            (r"good\u{200b}", r"good\\u{200b}", r"'good'\\'u{200b}'"),
        ]
        .into_iter()
        .enumerate()
        {
            let path = scratch(&format!("escaped-{i}"));
            let ops = ops(
                &runtime,
                "http://127.0.0.1:1",
                AuditLog::new(Some(path.clone())),
            );
            let op = Op::ApproveCsr {
                name: name.into(),
                uid: "u-1".into(),
                approval: None,
            };
            ops.cancel(&op).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            let columns: Vec<&str> = text.trim_end().split('\t').skip(4).collect();
            let command = format!("kubectl certificate approve {word}");
            assert_eq!(columns, [shown, &command, "cancelled"]);
            clean(&path);
        }
    }

    #[test]
    fn a_context_or_namespace_changed_for_the_log_is_not_recorded_as_another() {
        let runtime = Runtime::new().unwrap();
        for (i, (raw, shown)) in [
            ("prod", "prod"),
            ("prod\u{180b}", r"prod\u{180b}"),
            ("prod ", r"prod\u{20}"),
            (r"prod\u{180b}", r"prod\\u{180b}"),
        ]
        .into_iter()
        .enumerate()
        {
            let path = scratch(&format!("context-{i}"));
            let log = AuditLog::new(Some(path.clone()));
            let mut ops = ops(&runtime, "http://127.0.0.1:1", log);
            ops.context = raw.into();
            let op = Op::DeletePod {
                namespace: raw.into(),
                name: "web".into(),
                uid: "u-1".into(),
                gone: false,
            };
            ops.cancel(&op).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            let columns: Vec<&str> = text.split('\t').skip(1).take(2).collect();
            assert_eq!(columns, [shown, shown]);
            clean(&path);
        }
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
    fn a_body_that_is_not_an_answer_of_kubernetes_leaves_open_whether_it_was_done() {
        let runtime = Runtime::new().unwrap();
        for (code, body) in [
            (200, "<html><body>Sign in</body></html>"),
            (502, "<html><body>Bad Gateway</body></html>"),
            (504, r#"{"error":"upstream timed out"}"#),
        ] {
            let (url, requests) = edit_stub((200, WEB), (code, body));
            let path = scratch(&format!("not-an-answer-{code}"));
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let outcome = runtime.block_on(ops.apply(&op())).unwrap();
            let first = outcome.message.lines().next();
            assert_eq!((outcome.ok, first), (false, Some(NO_ANSWER)), "{code}");
            let sent = requests.try_iter().filter(|r| r.starts_with("PATCH "));
            assert_eq!(sent.count(), 1, "{code}");
            let lines = outcomes(&path);
            assert_eq!((lines.len(), lines[0].as_str()), (2, "sending"), "{code}");
            assert!(lines[1].starts_with(NO_ANSWER), "{lines:?}");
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
        let read = runtime.block_on(owned_replica_sets(&client, op().workload().unwrap()));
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
    fn a_list_keeps_no_bulk_and_ends_also_when_its_pages_do_not() {
        const PAGE: &str = r#"{"apiVersion":"v1","kind":"PodList","metadata":{"continue":"next"},
            "items":[{"metadata":{"name":"a","annotations":{"big":"x"}}}]}"#;
        const LAST: &str = r#"{"apiVersion":"v1","kind":"PodList","metadata":{},"items":[]}"#;
        let runtime = Runtime::new().unwrap();
        let read = |last: &'static str, limit: Duration| {
            let (url, _requests) = stub_with(move |request| match request.contains("continue=") {
                true => (200, last),
                false => (200, PAGE),
            });
            let client = ops(&runtime, &url, AuditLog::new(None)).client;
            let read = list(Api::<Pod>::all(client), ListParams::default(), slim, limit);
            runtime.block_on(async { tokio::time::timeout(Duration::from_secs(2), read).await })
        };
        let pods = read(LAST, API_TIMEOUT).unwrap().unwrap();
        assert_eq!(pods.len(), 1);
        assert_eq!(pods[0].metadata.name.as_deref(), Some("a"));
        assert!(pods[0].metadata.annotations.is_none(), "{pods:?}");
        let endless = read(PAGE, Duration::from_millis(100));
        assert!(endless.expect("an end within 2 s").is_err());
    }

    #[test]
    fn replicasets_that_may_not_be_listed_are_not_called_none() {
        let runtime = Runtime::new().unwrap();
        let (url, _requests) = stub(403, r#"{"message":"forbidden","code":403}"#);
        let client = ops(&runtime, &url, AuditLog::new(None)).client;
        let read = runtime.block_on(owned_replica_sets(&client, op().workload().unwrap()));
        assert_eq!(read, Err("you may not list replicasets (403)".into()));
    }

    #[test]
    fn a_slow_list_of_replicasets_does_not_hold_up_the_dialog() {
        let runtime = Runtime::new().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = ops(&runtime, &url, AuditLog::new(None)).client;
        let target = op().workload().unwrap().clone();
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
    fn a_refusal_hides_the_mount_options_it_repeats() {
        let denied = || {
            api_error(
                403,
                "denied the request: Mounting arguments: -o password=made-up\nOutput: no",
            )
        };
        let says = "denied the request: Mounting arguments: …Output: no";
        assert_eq!(
            verdict(&op(), Err(denied())).message,
            format!("Dry-run rejected, so nothing was changed.\n{says}")
        );
        assert_eq!(
            outcome(&op(), Err(denied())).message,
            format!("Not done.\n{says}")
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
        let target = op().workload().unwrap().clone();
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
            ..op().workload().unwrap().clone()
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
    fn a_number_that_is_one_now_is_told_in_the_singular() {
        let web = Target {
            kind: Workload::Deployment,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u-1".into(),
        };
        let told = scaling(
            &web,
            (5, 0),
            &k8s_openapi::serde_json::json!({"spec": {"replicas": 1}}),
        );
        let says = "lab/web has 1 pod set now, not 5. Close this and choose the number again.";
        assert_eq!(told.err().as_deref(), Some(says));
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
    fn a_stop_that_comes_while_the_work_ends_still_counts() {
        let runtime = Runtime::new().unwrap();
        for (comes, expected) in [(true, None), (false, Some("answer"))] {
            let stopped = std::cell::Cell::new(false);
            let stop = std::future::poll_fn(|_| match stopped.get() {
                true => std::task::Poll::Ready(()),
                false => std::task::Poll::Pending,
            });
            let work = async {
                stopped.set(comes);
                "answer"
            };
            assert_eq!(runtime.block_on(unless(stop, work)), expected);
        }
    }

    // k8rs is left after the stop was looked at, and the pod is there before the check goes on.
    #[test]
    fn a_stop_that_comes_with_the_answer_of_the_read_is_seen_before_the_dry_run() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let runtime = Runtime::new().unwrap();
        let state = Arc::new((AtomicBool::new(false), AtomicBool::new(false)));
        let (looked, look) = channel();
        let seen = state.clone();
        let (url, _requests) = stub_with(move |_| {
            let (asked, left) = &*seen;
            asked.store(true, SeqCst);
            look.recv().unwrap();
            left.store(true, SeqCst);
            let pod = r#"{"metadata":{"namespace":"shop","name":"db-0","uid":"u-1","ownerReferences":
                [{"apiVersion":"apps/v1","kind":"StatefulSet","name":"db","uid":"u-db","controller":true}]}}"#;
            (200, pod)
        });
        let stop = std::future::poll_fn(|cx| {
            let (asked, left) = &*state;
            if left.load(SeqCst) {
                return std::task::Poll::Ready(());
            }
            if asked.load(SeqCst) {
                looked.send(()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            cx.waker().wake_by_ref();
            std::task::Poll::Pending
        });
        let path = scratch("stop-with-answer");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let checked = runtime.block_on(unless(stop, ops.check(&evict())));
        // The log is opened right before a dry-run is sent.
        let begun = path.exists();
        if begun {
            clean(&path);
        }
        assert!(checked.is_none());
        assert!(!begun, "the dry-run was begun after k8rs was left");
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
        let unsaid = Op::restart(op().workload().unwrap().clone());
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
            let ops = ops(&runtime, &url, AuditLog::new(None));
            let read = runtime.block_on(ops.current_pods(op().workload().unwrap()));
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

    fn delete_pod() -> Op {
        Op::DeletePod {
            namespace: "lab".into(),
            name: "web-1-x".into(),
            uid: "u-1".into(),
            gone: false,
        }
    }

    const POD: &str = r#"{"metadata":{"name":"web-1-x","namespace":"lab","uid":"u-1",
        "ownerReferences":[{"apiVersion":"apps/v1","kind":"ReplicaSet","name":"web-1","uid":"u-rs",
        "controller":true}]}}"#;
    const POD_LEAVING: &str = r#"{"metadata":{"name":"web-1-x","namespace":"lab","uid":"u-1",
        "deletionTimestamp":"2026-12-26T10:00:00Z"}}"#;
    const WEB_1: &str = r#"{"apiVersion":"meta.k8s.io/v1","kind":"PartialObjectMetadata",
        "metadata":{"name":"web-1","uid":"u-rs","ownerReferences":[{"apiVersion":"apps/v1",
        "kind":"Deployment","name":"web","uid":"u-web","controller":true}]}}"#;
    const NO_RIGHT: &str = r#"{"kind":"Status","status":"Failure","reason":"Forbidden","code":403,
        "message":"pods \"web-1-x\" is forbidden: User \"u\" cannot delete resource \"pods\""}"#;

    #[test]
    fn a_deletion_is_tried_then_sent_for_exactly_the_pod_that_was_chosen() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub_with(|request| match request.contains("/replicasets/") {
            true => (200, WEB_1),
            false => (200, POD),
        });
        let path = scratch("delete");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let checked = runtime.block_on(ops.check(&delete_pod())).unwrap();
        let says = "A new pod replaces it: the Deployment lab/web starts one.";
        assert_eq!(checked.consequence.as_deref(), Some(says));
        assert!(checked.verdict.allowed && checked.needs_name);
        let owner = checked.owner.unwrap();
        assert!(matches!(owner, Owner::Workload(target) if target.name == "web"));
        assert!(runtime.block_on(ops.apply(&delete_pod())).unwrap().ok);
        let sent: Vec<String> = requests.try_iter().collect();
        let deletes: Vec<&String> = sent.iter().filter(|r| r.starts_with("DELETE ")).collect();
        let [tried, sent] = deletes[..] else {
            panic!("{sent:?}");
        };
        for request in [tried, sent] {
            assert!(request.starts_with("DELETE /api/v1/namespaces/lab/pods/web-1-x"));
            assert!(
                request.contains(r#""preconditions":{"uid":"u-1"}"#),
                "{request}"
            );
        }
        assert!(tried.contains(r#""dryRun":["All"]"#), "{tried}");
        assert!(!sent.contains("dryRun"), "{sent}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\tlab\tPod\tweb-1-x\tkubectl delete pod web-1-x -n lab\t"));
        assert_eq!(
            outcomes(&path),
            [
                "dry-run: Dry-run passed: Kubernetes would accept this.",
                "sending",
                "Done."
            ]
        );
        clean(&path);
    }

    fn approve() -> Op {
        Op::ApproveCsr {
            name: "jane-laptop".into(),
            uid: "u-1".into(),
            approval: None,
        }
    }

    // As the server gives it: the request is its PEM text in base64.
    fn waiting(uid: &str, conditions: Value) -> &'static str {
        use k8s_openapi::ByteString;
        let pem = include_bytes!("../tests/fixtures/csrs/jane.pem");
        let object = json!({
            "metadata": {"name": "jane-laptop", "uid": uid, "resourceVersion": "7"},
            "spec": {"request": ByteString(pem.to_vec()), "username": "helpdesk",
                "signerName": "kubernetes.io/kube-apiserver-client"},
            "status": {"conditions": conditions}});
        Box::leak(object.to_string().into_boxed_str())
    }

    #[test]
    fn an_approval_is_tried_then_sent_for_exactly_the_request_that_was_read() {
        let runtime = Runtime::new().unwrap();
        // One that k8rs does not know stays.
        let other = json!([{"type": "Seen", "status": "True"}]);
        let (url, requests) = stub(200, waiting("u-1", other));
        let path = scratch("approve");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let checked = runtime.block_on(ops.check(&approve())).unwrap();
        assert_eq!(
            checked.verdict.message,
            "Dry-run passed: Kubernetes would accept this."
        );
        assert!(checked.verdict.allowed && checked.needs_name);
        assert!(
            checked
                .consequence
                .unwrap()
                .starts_with("Signs a client certificate for jane.")
        );
        let seen = checked.approval.unwrap();
        assert_eq!(
            (seen.user.as_str(), seen.requester.as_str()),
            ("jane", "helpdesk")
        );
        assert!(runtime.block_on(ops.apply(&approve())).unwrap().ok);
        let sent: Vec<String> = requests.try_iter().collect();
        let writes: Vec<&String> = sent.iter().filter(|r| !r.starts_with("GET ")).collect();
        let [tried, sent] = writes[..] else {
            panic!("{sent:?}");
        };
        let at =
            "PATCH /apis/certificates.k8s.io/v1/certificatesigningrequests/jane-laptop/approval?";
        for request in [tried, sent] {
            assert!(request.starts_with(at), "{request}");
            let (_, body) = request.split_once('\n').unwrap();
            let body: Value = k8s_openapi::serde_json::from_str(body).unwrap();
            assert_eq!(
                body["metadata"],
                json!({"uid": "u-1", "resourceVersion": "7"})
            );
            let conditions = body["status"]["conditions"].as_array().unwrap();
            let kinds: Vec<&Value> = conditions.iter().map(|c| &c["type"]).collect();
            assert_eq!(kinds, ["Seen", "Approved"]);
            assert_eq!(conditions[1]["status"], "True");
            assert_eq!(conditions[1]["reason"], "K8rsApprove");
        }
        assert!(tried.contains("dryRun=All") && !sent.contains("dryRun"));
        let text = std::fs::read_to_string(&path).unwrap();
        let line =
            "\tCertificateSigningRequest\tjane-laptop\tkubectl certificate approve jane-laptop\t";
        assert!(text.contains(line), "{text}");
        let passed = "dry-run: Dry-run passed: Kubernetes would accept this.";
        assert_eq!(outcomes(&path), [passed, "sending", "Done."]);
        clean(&path);
    }

    #[test]
    fn every_line_of_an_approval_says_whose_certificate_it_is() {
        let runtime = Runtime::new().unwrap();
        let (url, _requests) = stub(200, waiting("u-1", json!([])));
        let path = scratch("approve-about");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let checked = runtime.block_on(ops.check(&approve())).unwrap();
        let Op::ApproveCsr { name, uid, .. } = approve() else {
            panic!("not an approval");
        };
        let approval = checked.approval;
        let seen = Op::ApproveCsr {
            name,
            uid,
            approval,
        };
        assert!(runtime.block_on(ops.apply(&seen)).unwrap().ok);
        runtime.block_on(async { ops.cancel(&seen) }).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let about = "\tkubectl certificate approve jane-laptop\tuser \"jane\", \
             groups \"devs, ops\", signer \"kubernetes.io/kube-apiserver-client\"\t";
        let without: Vec<&str> = text.lines().filter(|l| !l.contains(about)).collect();
        assert!(without.is_empty(), "{without:#?}");
        assert_eq!(text.lines().count(), 4);
        clean(&path);
    }

    #[test]
    fn a_request_made_anew_or_decided_by_someone_else_is_never_approved() {
        let denied = json!([{"type": "Denied", "status": "True"}]);
        for (body, says) in [
            (
                waiting("u-2", json!([])),
                "jane-laptop was deleted and made again since you chose it. \
                 Close this and choose it again.",
            ),
            (
                waiting("u-1", denied),
                "jane-laptop does not wait for an approval any more: it is Denied.",
            ),
        ] {
            let runtime = Runtime::new().unwrap();
            let (url, requests) = stub(200, body);
            let path = scratch("approve-anew");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let checked = runtime.block_on(ops.check(&approve())).unwrap();
            assert_eq!(
                (checked.verdict.allowed, checked.verdict.message.as_str()),
                (false, says)
            );
            let outcome = runtime.block_on(ops.apply(&approve())).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
            assert!(requests.try_iter().all(|r| r.starts_with("GET ")));
            let refused = format!("refused: {says}");
            assert_eq!(outcomes(&path), [&refused, "sending", &refused]);
            clean(&path);
        }
    }

    #[test]
    fn a_refused_approval_names_the_right_the_signer_or_the_change() {
        let right = r#"certificatesigningrequests.certificates.k8s.io "jane-laptop" is forbidden: User "u" cannot patch resource "certificatesigningrequests/approval" in API group "certificates.k8s.io" at the cluster scope"#;
        let signer = r#"certificatesigningrequests.certificates.k8s.io "jane-laptop" is forbidden: user not permitted to approve requests with signerName "example.com/s""#;
        let changed =
            "the object has been modified; please apply your changes to the latest version";
        for (err, says) in [
            (
                api_error(403, right),
                "You may not do this: 403, patch certificatesigningrequests/approval.".to_owned(),
            ),
            (api_error(403, signer), format!("Not done.\n{signer}")),
            (
                api_error(409, changed),
                "Not done.\njane-laptop changed at the same moment. Close this and try again."
                    .into(),
            ),
        ] {
            assert_eq!(outcome(&approve(), Err(err)).message, says);
        }
        assert_eq!(approve().accepted(), "jane-laptop was approved");
    }

    #[test]
    fn a_replicaset_that_cannot_be_read_does_not_stand_in_the_way_of_a_deletion() {
        let runtime = Runtime::new().unwrap();
        let (url, _requests) = stub_with(|request| match request.contains("/replicasets/") {
            true => (403, NO_RIGHT),
            false => (200, POD),
        });
        let path = scratch("delete-rs");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let checked = runtime.block_on(ops.check(&delete_pod())).unwrap();
        let says = "A new pod replaces it: the ReplicaSet lab/web-1 starts one.";
        assert_eq!(checked.consequence.as_deref(), Some(says));
        assert!(checked.verdict.allowed);
        clean(&path);
    }

    #[test]
    fn a_pod_made_anew_or_already_being_deleted_is_never_deleted() {
        let anew = "lab/web-1-x was deleted and made again since you chose it. \
                    Close this and choose it again.";
        for (body, says) in [
            (r#"{"metadata":{"name":"web-1-x","uid":"u-2"}}"#, anew),
            (POD_LEAVING, "lab/web-1-x is already being deleted."),
        ] {
            let runtime = Runtime::new().unwrap();
            let (url, requests) = stub(200, body);
            let path = scratch("delete-anew");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let checked = runtime.block_on(ops.check(&delete_pod())).unwrap();
            assert_eq!(checked.verdict.message, says);
            assert!(!checked.verdict.allowed);
            let outcome = runtime.block_on(ops.apply(&delete_pod())).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
            assert!(requests.try_iter().all(|r| r.starts_with("GET ")));
            let refused = format!("refused: {says}");
            assert_eq!(outcomes(&path), [&refused, "sending", &refused]);
            clean(&path);
        }
    }

    #[test]
    fn a_refused_deletion_names_the_delete_right_and_a_pod_made_anew() {
        let anew = "Precondition failed: UID in precondition: u-1, UID in object meta: u-2";
        let missing = r#"pods "web-1-x" is forbidden: User "u" cannot delete resource "pods" in API group "" in the namespace "lab""#;
        for (err, says) in [
            (
                api_error(403, missing),
                "You may not do this: 403, delete pods in namespace lab.",
            ),
            (
                api_error(409, anew),
                "Not done.\nlab/web-1-x was deleted and made again since you chose it. \
                 Close this and choose it again.",
            ),
        ] {
            assert_eq!(outcome(&delete_pod(), Err(err)).message, says);
        }
    }

    #[test]
    fn a_pod_that_lost_its_owner_under_the_accepted_dialog_is_not_deleted() {
        const BARE: &str = r#"{"metadata":{"name":"web-1-x","namespace":"lab","uid":"u-1"}}"#;
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub(200, BARE);
        let path = scratch("delete-orphan");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let outcome = runtime.block_on(ops.apply(&delete_pod())).unwrap();
        let says = "Nothing would start lab/web-1-x again now; that was not so when you were asked. \
                    Close this and choose delete again.";
        assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
        assert!(requests.try_iter().all(|r| r.starts_with("GET ")));
        assert_eq!(outcomes(&path), ["sending", &format!("refused: {says}")]);
        let mut told = delete_pod();
        if let Op::DeletePod { gone, .. } = &mut told {
            *gone = true;
        }
        assert!(runtime.block_on(ops.apply(&told)).unwrap().ok);
        clean(&path);
    }

    #[test]
    fn a_pod_whose_replicaset_is_gone_is_not_said_to_be_replaced() {
        const ANEW: &str = r#"{"apiVersion":"meta.k8s.io/v1","kind":"PartialObjectMetadata",
            "metadata":{"name":"web-1","uid":"u-new"}}"#;
        const GONE: &str =
            r#"{"kind":"Status","status":"Failure","reason":"NotFound","code":404,"message":"no"}"#;
        for (code, body) in [(404, GONE), (200, ANEW)] {
            let runtime = Runtime::new().unwrap();
            let (url, _requests) =
                stub_with(move |request| match request.contains("/replicasets/") {
                    true => (code, body),
                    false => (200, POD),
                });
            let path = scratch("delete-rs-gone");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let checked = runtime.block_on(ops.check(&delete_pod())).unwrap();
            let says = "lab/web-1-x is gone for good: nothing starts it again.";
            assert_eq!(checked.consequence.as_deref(), Some(says));
            assert_eq!(checked.owner, Some(Owner::None));
            clean(&path);
        }
    }

    fn cordon(cordon: bool) -> Op {
        Op::Cordon {
            node: "worker-2".into(),
            uid: "u-1".into(),
            cordon,
        }
    }

    const OPEN_NODE: &str = r#"{"metadata":{"name":"worker-2","uid":"u-1"},"spec":{}}"#;
    const CLOSED_NODE: &str =
        r#"{"metadata":{"name":"worker-2","uid":"u-1"},"spec":{"unschedulable":true}}"#;

    #[test]
    fn the_patch_of_a_cordon_sets_only_unschedulable_on_the_chosen_node() {
        for (cordon, text) in [
            (
                true,
                r#"{"metadata":{"uid":"u-1"},"spec":{"unschedulable":true}}"#,
            ),
            (
                false,
                r#"{"metadata":{"uid":"u-1"},"spec":{"unschedulable":false}}"#,
            ),
        ] {
            assert_eq!(cordon_patch("u-1", cordon).to_string(), text);
        }
    }

    #[test]
    fn a_cordon_and_an_uncordon_are_tried_then_sent_and_leave_their_lines() {
        for (close, node, says, command) in [
            (
                true,
                OPEN_NODE,
                "No new pods are placed on worker-2. The pods that run there stay. \
                 Kubernetes calls this cordon.",
                "kubectl cordon worker-2",
            ),
            (
                false,
                CLOSED_NODE,
                "worker-2 takes new pods again. Pods that left it do not come back by \
                 themselves. Kubernetes calls this uncordon.",
                "kubectl uncordon worker-2",
            ),
        ] {
            let runtime = Runtime::new().unwrap();
            let (url, requests) = stub(200, node);
            let path = scratch("cordon");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let checked = runtime.block_on(ops.check(&cordon(close))).unwrap();
            assert_eq!(checked.consequence.as_deref(), Some(says));
            assert!(checked.verdict.allowed && !checked.needs_name);
            assert!(runtime.block_on(ops.apply(&cordon(close))).unwrap().ok);
            let sent: Vec<String> = requests.try_iter().collect();
            let patches: Vec<&String> = sent.iter().filter(|r| r.starts_with("PATCH ")).collect();
            let [tried, sent] = patches[..] else {
                panic!("{sent:?}");
            };
            assert!(
                tried.starts_with("PATCH /api/v1/nodes/worker-2?&dryRun=All"),
                "{tried}"
            );
            assert!(sent.starts_with("PATCH /api/v1/nodes/worker-2?"), "{sent}");
            assert!(!sent.contains("dryRun"), "{sent}");
            let body =
                format!(r#"{{"metadata":{{"uid":"u-1"}},"spec":{{"unschedulable":{close}}}}}"#);
            assert!(tried.ends_with(&body) && sent.ends_with(&body), "{sent}");
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(
                text.contains(&format!("\t-\tNode\tworker-2\t{command}\t")),
                "{text}"
            );
            assert_eq!(
                outcomes(&path),
                [
                    "dry-run: Dry-run passed: Kubernetes would accept this.",
                    "sending",
                    "Done."
                ]
            );
            clean(&path);
        }
    }

    #[test]
    fn a_node_that_is_so_already_or_was_made_anew_is_not_changed() {
        let anew = "worker-2 was deleted and made again since you chose it. \
                    Close this and choose it again.";
        const OTHER: &str = r#"{"metadata":{"name":"worker-2","uid":"u-2"},"spec":{}}"#;
        for (close, node, says) in [
            (true, CLOSED_NODE, "worker-2 is already closed to new pods."),
            (false, OPEN_NODE, "worker-2 already takes new pods."),
            (true, OTHER, anew),
        ] {
            let runtime = Runtime::new().unwrap();
            let (url, requests) = stub(200, node);
            let path = scratch("cordon-already");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let checked = runtime.block_on(ops.check(&cordon(close))).unwrap();
            assert_eq!(checked.verdict.message, says);
            assert!(!checked.verdict.allowed);
            let outcome = runtime.block_on(ops.apply(&cordon(close))).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
            assert!(requests.try_iter().all(|r| r.starts_with("GET ")));
            let refused = format!("refused: {says}");
            assert_eq!(outcomes(&path), [&refused, "sending", &refused]);
            clean(&path);
        }
    }

    #[test]
    fn a_node_is_named_without_a_namespace() {
        let missing = r#"nodes "worker-2" is forbidden: User "u" cannot patch resource "nodes" in API group "" at the cluster scope"#;
        let refused = outcome(&cordon(true), Err(api_error(403, missing)));
        assert_eq!(refused.message, "You may not do this: 403, patch nodes.");
        let unreadable = unread(&cordon(true).object(), api_error(403, "forbidden"));
        assert_eq!(unreadable, "You may not do this: 403, get nodes.");
        for (close, verb, accepted) in [
            (true, "cordon", "worker-2 is closed to new pods"),
            (false, "uncordon", "worker-2 takes new pods again"),
        ] {
            let op = cordon(close);
            assert_eq!((op.verb(), op.what().as_str()), (verb, verb));
            assert_eq!(op.accepted(), accepted);
        }
    }

    // As it is after the check that told `says`.
    fn suspend(suspend: bool, says: &str) -> Op {
        Op::Suspend {
            namespace: "lab".into(),
            name: "tick".into(),
            uid: "u-1".into(),
            suspend,
            told: Some(says.into()),
        }
    }

    const NO_NEW_JOBS: &str =
        "lab/tick starts no new Jobs until it is resumed. Jobs that are running go on.";
    const BY_ITS_SCHEDULE: &str = "lab/tick starts Jobs by its schedule again: * * * * *.";
    const RUNS: &str = r#"{"metadata":{"name":"tick","uid":"u-1"},
        "spec":{"schedule":"* * * * *","suspend":false}}"#;
    const SUSPENDED: &str = r#"{"metadata":{"name":"tick","uid":"u-1"},
        "spec":{"schedule":"* * * * *","suspend":true}}"#;

    #[test]
    fn the_patch_of_a_suspension_sets_only_suspend_on_the_chosen_cronjob() {
        for (suspend, text) in [
            (
                true,
                r#"{"metadata":{"uid":"u-1"},"spec":{"suspend":true}}"#,
            ),
            (
                false,
                r#"{"metadata":{"uid":"u-1"},"spec":{"suspend":false}}"#,
            ),
        ] {
            assert_eq!(suspend_patch("u-1", suspend).to_string(), text);
        }
    }

    #[test]
    fn a_suspension_and_a_resumption_are_tried_then_sent_and_leave_their_lines() {
        for (stops, now, says) in [
            (true, RUNS, NO_NEW_JOBS),
            (false, SUSPENDED, BY_ITS_SCHEDULE),
        ] {
            let runtime = Runtime::new().unwrap();
            let (url, requests) = stub(200, now);
            let path = scratch("suspend");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let op = suspend(stops, says);
            let checked = runtime.block_on(ops.check(&op)).unwrap();
            assert_eq!(checked.consequence.as_deref(), Some(says));
            assert!(checked.verdict.allowed && !checked.needs_name);
            assert!(runtime.block_on(ops.apply(&op)).unwrap().ok);
            ops.cancel(&op).unwrap();
            let all: Vec<String> = requests.try_iter().collect();
            let verbs: Vec<&str> = all.iter().filter_map(|r| r.split(' ').next()).collect();
            assert_eq!(verbs, ["GET", "PATCH", "GET", "PATCH"]);
            let at = "PATCH /apis/batch/v1/namespaces/lab/cronjobs/tick?";
            assert!(all[1].starts_with(at) && all[3].starts_with(at), "{all:?}");
            assert!(
                all[1].contains("dryRun=All") && !all[3].contains("dryRun"),
                "{all:?}"
            );
            let body = format!(r#"{{"metadata":{{"uid":"u-1"}},"spec":{{"suspend":{stops}}}}}"#);
            assert!(
                all[1].ends_with(&body) && all[3].ends_with(&body),
                "{all:?}"
            );
            let command = format!(
                r#"kubectl patch cronjob tick -n lab -p '{{"spec":{{"suspend":{stops}}}}}'"#
            );
            assert_eq!(op.kubectl(), command);
            let text = std::fs::read_to_string(&path).unwrap();
            let line = format!("\tkind-k8rs\tlab\tCronJob\ttick\t{command}\t");
            assert_eq!(text.matches(&line).count(), 4, "{text}");
            let tried = "dry-run: Dry-run passed: Kubernetes would accept this.";
            assert_eq!(outcomes(&path), [tried, "sending", "Done.", "cancelled"]);
            clean(&path);
        }
    }

    #[test]
    fn a_cronjob_that_is_so_already_gone_or_made_anew_gets_no_patch() {
        const OTHER: &str = r#"{"metadata":{"name":"tick","uid":"u-2"},"spec":{}}"#;
        const GONE: &str = r#"{"message":"not found","code":404}"#;
        const LEAVES: &str = r#"{"metadata":{"name":"tick","uid":"u-1",
            "deletionTimestamp":"2026-12-29T10:00:00Z"},"spec":{"suspend":true}}"#;
        const LEAVES_TOO: &str = r#"{"metadata":{"name":"tick","uid":"u-1",
            "deletionTimestamp":"2026-12-29T10:00:00Z"},"spec":{}}"#;
        let leaves = "lab/tick is already being deleted.";
        let anew = "lab/tick was deleted and made again since you chose it. \
                    Close this and choose it again.";
        for (stops, code, now, says) in [
            (true, 200, SUSPENDED, "lab/tick is already suspended."),
            (false, 200, RUNS, "lab/tick is not suspended."),
            (true, 200, OTHER, anew),
            (true, 404, GONE, "lab/tick no longer exists."),
            (false, 200, LEAVES, leaves),
            (true, 200, LEAVES_TOO, leaves),
        ] {
            let runtime = Runtime::new().unwrap();
            let (url, requests) = stub(code, now);
            let path = scratch("suspend-already");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let op = suspend(stops, NO_NEW_JOBS);
            let verdict = runtime.block_on(ops.check(&op)).unwrap().verdict;
            assert_eq!((verdict.allowed, verdict.message.as_str()), (false, says));
            let outcome = runtime.block_on(ops.apply(&op)).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
            assert!(requests.try_iter().all(|r| r.starts_with("GET ")));
            let refused = format!("refused: {says}");
            assert_eq!(outcomes(&path), [&refused, "sending", &refused]);
            clean(&path);
        }
    }

    #[test]
    fn a_resumption_by_another_schedule_or_never_told_is_not_sent() {
        const HOURLY: &str = r#"{"metadata":{"name":"tick","uid":"u-1"},
            "spec":{"schedule":"0 * * * *","suspend":true}}"#;
        const BERLIN: &str = r#"{"metadata":{"name":"tick","uid":"u-1"},
            "spec":{"schedule":"* * * * *","timeZone":"Europe/Berlin","suspend":true}}"#;
        let says = "lab/tick would now do something else than it says above, so it was not sent. \
                    Close this and press z again.";
        let mut untold = suspend(false, "");
        if let Op::Suspend { told, .. } = &mut untold {
            *told = None;
        }
        let told = || suspend(false, BY_ITS_SCHEDULE);
        for (op, now) in [(told(), HOURLY), (told(), BERLIN), (untold, SUSPENDED)] {
            let runtime = Runtime::new().unwrap();
            let (url, requests) = stub(200, now);
            let path = scratch("suspend-schedule");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let outcome = runtime.block_on(ops.apply(&op)).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
            assert!(requests.try_iter().all(|r| r.starts_with("GET ")));
            assert_eq!(outcomes(&path), ["sending", &format!("refused: {says}")]);
            clean(&path);
        }
    }

    #[test]
    fn a_suspension_that_is_refused_or_not_answered_says_so() {
        let op = suspend(true, NO_NEW_JOBS);
        let missing = r#"cronjobs.batch "tick" is forbidden: User "u" cannot patch resource "cronjobs" in API group "batch" in the namespace "lab""#;
        let denied = "You may not do this: 403, patch cronjobs in namespace lab.";
        assert_eq!(verdict(&op, Err(api_error(403, missing))).message, denied);
        assert_eq!(outcome(&op, Err(api_error(403, missing))).message, denied);
        assert_eq!(
            verdict(&op, Err(api_error(403, "a policy says no"))).message,
            "Dry-run rejected, so nothing was changed.\na policy says no"
        );
        let late = std::io::Error::from(std::io::ErrorKind::TimedOut);
        let said = outcome(&op, Err(kube::Error::Service(Box::new(late)))).message;
        assert_eq!(said, format!("{NO_ANSWER}\ntimed out"));
    }

    #[test]
    fn a_suspension_and_a_resumption_are_named_for_the_dialog_and_the_status_line() {
        for (stops, verb, what, accepted) in [
            (true, "suspend", "suspension", "lab/tick is suspended."),
            (false, "resume", "resumption", "lab/tick starts Jobs again."),
        ] {
            let op = suspend(stops, "");
            assert_eq!((op.verb(), op.what().as_str()), (verb, what));
            assert_eq!(op.accepted(), accepted);
        }
    }

    fn run_now() -> Op {
        Op::RunNow {
            namespace: "lab".into(),
            name: "tick".into(),
            uid: "u-1".into(),
            run: None,
        }
    }

    // As it is after a check, with the generation that was read then.
    fn asked_to_run(generation: i64) -> Op {
        let mut op = run_now();
        if let Op::RunNow { run, .. } = &mut op {
            *run = Some(Box::new(JobRun {
                name: "tick-manual-101503".into(),
                generation: Some(generation),
                warnings: Vec::new(),
            }));
        }
        op
    }

    const RUNNABLE: &str = r#"{"metadata":{"name":"tick","namespace":"lab","uid":"u-1","generation":3},
        "spec":{"schedule":"* * * * *","suspend":true,"jobTemplate":{"spec":{"template":{"spec":
        {"containers":[{"name":"c","env":[{"name":"A","value":"dummy-value-k8rs"}]}]}}}}}}"#;

    // The answer to the reads, then the one to every POST.
    fn run_stub(now: (u16, &'static str), made: (u16, &'static str)) -> (String, Receiver<String>) {
        stub_with(move |head| if head.starts_with("GET") { now } else { made })
    }

    const MADE: &str = r#"{"apiVersion":"batch/v1","kind":"Job","metadata":{"name":"j"}}"#;

    #[test]
    fn a_run_now_is_tried_then_sent_with_the_same_job() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = run_stub((200, RUNNABLE), (201, MADE));
        let path = scratch("run-now");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let checked = runtime.block_on(ops.check(&run_now())).unwrap();
        assert!(
            checked.verdict.allowed && !checked.needs_name,
            "{:?}",
            checked.verdict
        );
        let said = format!("{checked:?}");
        let mut op = run_now();
        if let Op::RunNow { run, .. } = &mut op {
            *run = checked.run;
        }
        let Op::RunNow { run: Some(run), .. } = &op else {
            panic!("no Job");
        };
        let job = run.name.clone();
        let says = format!(
            "Kubernetes creates the Job lab/{job} from the template of lab/tick. \
             It starts right away."
        );
        assert_eq!(checked.consequence, Some(says));
        // Another second by now must not give it another name.
        std::thread::sleep(Duration::from_millis(1100));
        let outcome = runtime.block_on(ops.apply(&op)).unwrap();
        assert!(outcome.ok, "{outcome:?}");
        ops.cancel(&op).unwrap();

        let all: Vec<String> = requests.try_iter().collect();
        let verbs: Vec<&str> = all.iter().filter_map(|r| r.split(' ').next()).collect();
        assert_eq!(verbs, ["GET", "POST", "GET", "POST"]);
        for (request, tried) in [(&all[1], true), (&all[3], false)] {
            assert!(
                request.starts_with("POST /apis/batch/v1/namespaces/lab/jobs?"),
                "{request}"
            );
            assert!(request.contains("fieldManager=k8rs"), "{request}");
            assert_eq!(request.contains("dryRun=All"), tried, "{request}");
        }
        let body = |request: &str| request.split_once('\n').unwrap().1.to_owned();
        assert_eq!(body(&all[1]), body(&all[3]));
        let sent: Value = k8s_openapi::serde_json::from_str(&body(&all[3])).unwrap();
        assert_eq!(sent["metadata"]["name"], job.as_str());
        let owner = json!([{"apiVersion": "batch/v1", "kind": "CronJob", "name": "tick",
            "uid": "u-1", "controller": true}]);
        assert_eq!(sent["metadata"]["ownerReferences"], owner);

        let log = std::fs::read_to_string(&path).unwrap();
        let line = format!(
            "\tkind-k8rs\tlab\tCronJob\ttick\t\
             kubectl create job {job} --from=cronjob/tick -n lab\tJob \"{job}\"\t"
        );
        assert_eq!(log.matches(&line).count(), 4, "{log}");
        let tried = "dry-run: Dry-run passed: Kubernetes would accept this.";
        assert_eq!(outcomes(&path), [tried, "sending", "Done.", "cancelled"]);
        // A value of the template goes to the cluster and nowhere else.
        let secret = "dummy-value-k8rs";
        assert!(all[1].contains(secret) && all[3].contains(secret));
        for text in [
            log,
            said,
            format!("{op:?}"),
            format!("{outcome:?}"),
            op.accepted(),
        ] {
            assert!(!text.contains(secret), "{text}");
        }
        clean(&path);
    }

    #[test]
    fn a_name_that_a_job_has_already_is_said_and_not_tried_again() {
        const TAKEN: &str = r#"{"kind":"Status","apiVersion":"v1","status":"Failure","reason":"AlreadyExists","message":"jobs.batch \"tick-manual-101503\" already exists","code":409}"#;
        const QUOTA: &str = r#"{"kind":"Status","apiVersion":"v1","status":"Failure","reason":"Conflict","message":"Operation cannot be fulfilled on resourcequotas \"q\": try again","code":409}"#;
        let clash = "There is already a Job lab/tick-manual-101503. Close this and press h again.";
        let quota = "Operation cannot be fulfilled on resourcequotas \"q\": try again";
        let rejected = format!("Dry-run rejected, so nothing was changed.\n{quota}");
        let not_done = format!("Not done.\n{quota}");
        for (answer, tried, sent) in [
            (TAKEN, clash, clash),
            (QUOTA, rejected.as_str(), not_done.as_str()),
        ] {
            let runtime = Runtime::new().unwrap();
            let (url, requests) = run_stub((200, RUNNABLE), (409, answer));
            let path = scratch("run-now-clash");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let op = asked_to_run(3);
            let verdict = runtime.block_on(ops.check(&op)).unwrap().verdict;
            assert_eq!((verdict.allowed, verdict.message.as_str()), (false, tried));
            let outcome = runtime.block_on(ops.apply(&op)).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (false, sent));
            let posts = requests
                .try_iter()
                .filter(|r| r.starts_with("POST"))
                .count();
            assert_eq!(posts, 2);
            clean(&path);
        }
    }

    #[test]
    fn a_cronjob_that_is_gone_made_anew_or_changed_starts_nothing() {
        const OTHER: &str = r#"{"metadata":{"name":"tick","namespace":"lab","uid":"u-2",
            "generation":3},"spec":{"jobTemplate":{"spec":{}}}}"#;
        const GONE: &str = r#"{"message":"not found","code":404}"#;
        const LEAVES: &str = r#"{"metadata":{"name":"tick","namespace":"lab","uid":"u-1",
            "generation":3,"deletionTimestamp":"2026-12-29T10:00:00Z"},
            "spec":{"jobTemplate":{"spec":{}}}}"#;
        let anew = "lab/tick was deleted and made again since you chose it. \
                    Close this and choose it again.";
        let changed = "lab/tick was changed since you were asked, so nothing was started. \
                       Close this and press h again.";
        for (op, code, now, says) in [
            (asked_to_run(3), 200, OTHER, anew),
            (asked_to_run(3), 404, GONE, "lab/tick no longer exists."),
            (
                asked_to_run(3),
                200,
                LEAVES,
                "lab/tick is already being deleted.",
            ),
            (asked_to_run(2), 200, RUNNABLE, changed),
            // Never told of a Job.
            (run_now(), 200, RUNNABLE, changed),
        ] {
            let runtime = Runtime::new().unwrap();
            let (url, requests) = run_stub((code, now), (201, MADE));
            let path = scratch("run-now-changed");
            let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
            let outcome = runtime.block_on(ops.apply(&op)).unwrap();
            assert_eq!((outcome.ok, outcome.message.as_str()), (false, says));
            assert!(requests.try_iter().all(|r| r.starts_with("GET ")));
            assert_eq!(outcomes(&path), ["sending", &format!("refused: {says}")]);
            clean(&path);
        }
    }

    #[test]
    fn a_run_now_without_the_right_names_the_jobs() {
        let op = asked_to_run(3);
        let missing = r#"jobs.batch is forbidden: User "u" cannot create resource "jobs" in API group "batch" in the namespace "lab""#;
        let denied = "You may not do this: 403, create jobs in namespace lab.";
        assert_eq!(verdict(&op, Err(api_error(403, missing))).message, denied);
        assert_eq!(outcome(&op, Err(api_error(403, missing))).message, denied);
    }

    #[test]
    fn a_run_now_without_an_answer_is_not_sent_twice() {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = run_stub((200, RUNNABLE), (504, "{}"));
        let path = scratch("run-now-silent");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let outcome = runtime.block_on(ops.apply(&asked_to_run(3))).unwrap();
        let says = "No answer. The Job lab/tick-manual-101503 may have been created; \
                    look for it before you try again.";
        let first = outcome.message.lines().next();
        assert_eq!((outcome.ok, first), (false, Some(says)));
        let posts = requests
            .try_iter()
            .filter(|r| r.starts_with("POST"))
            .count();
        assert_eq!(posts, 1);
        clean(&path);
    }

    #[test]
    fn a_run_now_is_named_before_and_after_its_job_is_known() {
        let (before, op) = (run_now(), asked_to_run(3));
        assert_eq!(
            before.kubectl(),
            "kubectl create job --from=cronjob/tick -n lab"
        );
        let line = "kubectl create job tick-manual-101503 --from=cronjob/tick -n lab";
        assert_eq!(op.kubectl(), line);
        let says = "Created the Job lab/tick-manual-101503. :jobs shows it.";
        assert_eq!(op.accepted(), says);
        assert_eq!((op.verb(), op.what().as_str()), ("run now", "manual run"));
    }

    #[test]
    fn a_long_job_name_keeps_its_end() {
        let label = job_label(&"n".repeat(60), "tick-manual-101503");
        assert!(
            label.ends_with("/tick-manual-101503") && label.starts_with('…'),
            "{label}"
        );
        assert!(label.chars().count() <= LABEL_MAX, "{label}");
    }

    fn drain() -> Op {
        Op::Drain {
            node: "worker-2".into(),
            uid: "u-1".into(),
        }
    }

    fn evict() -> Op {
        Op::Evict {
            node: "worker-2".into(),
            pod: PodRef {
                namespace: "shop".into(),
                name: "db-0".into(),
                uid: "u-1".into(),
            },
        }
    }

    const MOVES: &str = r#"{"apiVersion":"v1","kind":"PodList","metadata":{},"items":[
        {"metadata":{"namespace":"shop","name":"db-0","uid":"u-1","ownerReferences":[{"apiVersion":
        "apps/v1","kind":"StatefulSet","name":"db","uid":"u-db","controller":true}]},
        "spec":{"nodeName":"worker-2","containers":[]},"status":{"phase":"Running"}}]}"#;
    const LOST: &str = r#"{"apiVersion":"v1","kind":"PodList","metadata":{},"items":[
        {"metadata":{"namespace":"shop","name":"api","uid":"u-2"},
        "spec":{"nodeName":"worker-2","containers":[]},"status":{"phase":"Running"}}]}"#;
    const NO_BUDGETS: &str = r#"{"apiVersion":"policy/v1","kind":"PodDisruptionBudgetList",
        "metadata":{},"items":[]}"#;
    const FORBIDDEN: &str =
        r#"{"kind":"Status","status":"Failure","reason":"Forbidden","code":403,"message":"no"}"#;

    type Answer = (u16, &'static str);

    // What the check of a drain asks, says and writes down.
    fn checked_drain(node: &'static str, pods: Answer, budgets: Answer) -> (Checked, Vec<String>) {
        let runtime = Runtime::new().unwrap();
        let (url, requests) = stub_with(move |request| match request {
            r if r.contains("/pods?") => pods,
            r if r.contains("/poddisruptionbudgets") => budgets,
            _ => (200, node),
        });
        let path = scratch("drain-check");
        let ops = ops(&runtime, &url, AuditLog::new(Some(path.clone())));
        let checked = runtime.block_on(ops.check(&drain())).unwrap();
        let start = if checked.verdict.allowed {
            "dry-run: "
        } else {
            "refused: "
        };
        let said = checked.verdict.message.replace('\n', " ");
        assert_eq!(outcomes(&path), [format!("{start}{said}")]);
        clean(&path);
        (checked, requests.try_iter().collect())
    }

    #[test]
    fn the_check_of_a_drain_reads_the_node_its_pods_and_the_budgets_and_tries_the_cordon() {
        let (checked, requests) = checked_drain(OPEN_NODE, (200, MOVES), (200, NO_BUDGETS));
        let says = "Dry-run passed: Kubernetes would close the node.";
        assert_eq!(checked.verdict.message, says);
        assert!(checked.verdict.allowed && checked.needs_name);
        assert!(checked.consequence.unwrap().contains("its pod is evicted"));
        assert_eq!(checked.plan.unwrap().drain.report.evicted.len(), 1);
        let pods = requests.iter().find(|r| r.contains("/pods?")).unwrap();
        assert!(
            pods.contains("fieldSelector=spec.nodeName%3Dworker-2"),
            "{pods}"
        );
        let writes = requests.iter().filter(|r| !r.starts_with("GET "));
        let writes: Vec<&String> = writes.collect();
        assert!(
            writes.len() == 1 && writes[0].contains("dryRun=All"),
            "{writes:?}"
        );
        assert!(writes[0].starts_with("PATCH /api/v1/nodes/worker-2?"));
        assert!(writes[0].ends_with(r#"{"metadata":{"uid":"u-1"},"spec":{"unschedulable":true}}"#));
    }

    #[test]
    fn a_closed_node_needs_no_dry_run_of_the_cordon() {
        let (checked, requests) = checked_drain(CLOSED_NODE, (200, MOVES), (200, NO_BUDGETS));
        assert!(checked.verdict.allowed && checked.plan.unwrap().closed);
        let says = "The node is closed already. Each eviction gets its own dry-run.";
        assert_eq!(checked.verdict.message, says);
        assert!(requests.iter().all(|r| r.starts_with("GET ")));
    }

    #[test]
    fn a_drain_is_refused_for_a_pod_that_would_be_lost_or_pods_that_cannot_be_read() {
        let (checked, requests) = checked_drain(OPEN_NODE, (200, LOST), (200, NO_BUDGETS));
        assert!(!checked.verdict.allowed && checked.plan.is_some());
        let says = "k8rs does not drain this node: 1 of its pods would be lost.";
        assert_eq!(checked.verdict.message, says);
        assert!(requests.iter().all(|r| r.starts_with("GET ")));
        let (checked, _) = checked_drain(OPEN_NODE, (403, FORBIDDEN), (200, NO_BUDGETS));
        assert!(!checked.verdict.allowed && checked.plan.is_none());
        let says = "You may not do this: 403, list pods.";
        assert_eq!(checked.verdict.message, says);
    }

    #[test]
    fn budgets_that_cannot_be_read_do_not_forbid_a_drain() {
        let (checked, _) = checked_drain(OPEN_NODE, (200, MOVES), (403, FORBIDDEN));
        assert!(checked.verdict.allowed);
        let unread = checked.plan.unwrap().unread;
        let says = "you may not list poddisruptionbudgets (403)";
        assert_eq!(unread.as_deref(), Some(says));
    }

    fn held(cause: &str) -> kube::Error {
        let body = json!({"status": "Failure", "code": 429, "reason": "TooManyRequests",
            "message": "Cannot evict pod as it would violate the pod's disruption budget.",
            "details": {"causes": [{"reason": "DisruptionBudget", "message": cause}]}});
        kube::Error::Api(Box::new(k8s_openapi::serde_json::from_value(body).unwrap()))
    }

    #[test]
    fn a_refused_eviction_names_its_budget_its_right_or_a_pod_made_anew() {
        let missing = r#"pods "db-0" is forbidden: User "u" cannot create resource "pods/eviction" in API group "" in the namespace "shop""#;
        let anew = r#"Operation cannot be fulfilled on Pod "db-0": the UID in the precondition (u-1) does not match the UID in record (u-2). The object might have been deleted and then recreated"#;
        for (err, says) in [
            (
                held("The disruption budget db needs 2 healthy pods and has 2 currently"),
                "Not done.\nthe budget shop/db allows no eviction now.",
            ),
            (
                held("The disruption budget a b\u{1b} is still being processed by the server."),
                "Not done.\nthe budget shop/a b\\u{1b} allows no eviction now.",
            ),
            (
                held("something else"),
                "Not done.\nCannot evict pod as it would violate the pod's disruption budget.",
            ),
            (api_error(429, "slow down"), "Not done.\nslow down"),
            (
                api_error(403, missing),
                "You may not do this: 403, create pods/eviction in namespace shop.",
            ),
            (
                api_error(409, anew),
                "Not done.\nshop/db-0 was deleted and made again since you chose it. \
                 Close this and choose it again.",
            ),
        ] {
            assert_eq!(outcome(&evict(), Err(err)).message, says);
        }
    }

    #[test]
    fn a_refused_eviction_writes_out_what_the_name_of_its_budget_hides() {
        let says = |name: &str| {
            let cause =
                format!("The disruption budget {name} needs 2 healthy pods and has 2 currently");
            outcome(&evict(), Err(held(&cause))).message
        };
        let told =
            |name: &str| format!("Not done.\nthe budget shop/{name} allows no eviction now.");
        assert_eq!(says("good"), told("good"));
        assert_eq!(says("good\u{200b}"), told(r"good\u{200b}"));
        // 60 characters with `shop/`: whole without the hidden one, cut with it.
        let long = "x".repeat(55);
        assert_eq!(says(&long), told(&long));
        let cut = format!("{}…", "x".repeat(54));
        assert_eq!(says(&format!("{long}\u{200b}")), told(&cut));
    }

    #[test]
    fn a_refused_eviction_names_a_budget_whose_name_reads_like_the_sentence() {
        for (cause, budget) in [
            (
                "The disruption budget good needs x needs 2 healthy pods and has 2 currently",
                "shop/good needs x",
            ),
            (
                "The disruption budget good needs x is still being processed by the server.",
                "shop/good needs x",
            ),
            (
                "The disruption budget good is still being x needs 2 healthy pods and has 2 currently",
                "shop/good is still being x",
            ),
            (
                "The disruption budget good is still being x is still being processed by the server.",
                "shop/good is still being x",
            ),
        ] {
            let says = format!("Not done.\nthe budget {budget} allows no eviction now.");
            assert_eq!(outcome(&evict(), Err(held(cause))).message, says, "{cause}");
        }
    }

    #[test]
    fn a_refused_eviction_names_its_budget_in_the_other_sentences_of_the_server() {
        for (cause, budget) in [
            ("web does not allow evicting pods currently", "web"),
            (
                "web does not allow evicting pods currently because it failed sync: \
                 found no controller ref for pod \"db-0\"",
                "web",
            ),
            (
                "web does not allow evicting pods currently (Paused): the team needs 2 days",
                "web",
            ),
            (
                "web does not allow evicting pods currently because it failed sync: \
                 the scale is still being read and needs a retry",
                "web",
            ),
            (
                "good needs x does not allow evicting pods currently",
                "good needs x",
            ),
            (
                "good needs x does not allow evicting pods currently (Paused): it needs 2 days",
                "good needs x",
            ),
            (
                "a does not allow evicting pods currently does not allow evicting pods currently",
                "a does not allow evicting pods currently",
            ),
            (
                "good needs needs 2 healthy pods and has 2 currently",
                "good needs",
            ),
        ] {
            let says = format!("Not done.\nthe budget shop/{budget} allows no eviction now.");
            let err = held(&format!("The disruption budget {cause}"));
            assert_eq!(outcome(&evict(), Err(err)).message, says, "{cause}");
        }
    }

    #[test]
    fn a_refused_eviction_names_no_budget_when_its_sentence_can_be_read_in_two_ways() {
        for cause in [
            "a does not allow evicting pods currently (b): c needs 2 healthy pods and has 2 currently",
            "a does not allow evicting pods currently (b): c is still being processed by the server.",
            "a does not allow evicting pods currently because it failed sync: \
             b does not allow evicting pods currently",
        ] {
            let says =
                "Not done.\nCannot evict pod as it would violate the pod's disruption budget.";
            let err = held(&format!("The disruption budget {cause}"));
            assert_eq!(outcome(&evict(), Err(err)).message, says, "{cause}");
        }
    }

    #[test]
    fn a_very_long_budget_name_that_reads_like_the_sentence_is_read_at_once() {
        for (part, end) in [
            (" needs", " needs 2 healthy pods and has 2 currently"),
            (
                " does not allow evicting pods currently (",
                " needs 2 healthy pods and has 2 currently",
            ),
        ] {
            let build = |n| format!("The disruption budget x{}{end}", part.repeat(n));
            crate::k8s::tests::assert_linear(build, |text| assert!(budget_in(text).is_some()));
            let name = format!("x{}", part.repeat(60_000));
            let sentence = format!("The disruption budget {name}{end}");
            assert!(budget_in(&sentence) == Some(name.as_str()), "{part}");
        }
    }

    // These come as a 403, and the message itself names the budget.
    #[test]
    fn an_eviction_that_a_broken_budget_forbids_keeps_the_text_of_the_server() {
        let text =
            r#"poddisruptionbudget.policy "web" is forbidden: pdb disruptions allowed is negative"#;
        let body = json!({"status": "Failure", "code": 403, "reason": "Forbidden", "message": text,
            "details": {"name": "web", "causes": [{"reason": "DisruptionBudget", "message":
                "The disruption budget web does not allow evicting pods currently: pdb disruptions allowed is negative"}]}});
        let err = kube::Error::Api(Box::new(k8s_openapi::serde_json::from_value(body).unwrap()));
        assert_eq!(
            outcome(&evict(), Err(err)).message,
            format!("Not done.\n{text}")
        );
    }

    #[test]
    fn a_drain_and_each_of_its_evictions_name_the_same_command() {
        let command = "kubectl drain worker-2 --ignore-daemonsets";
        assert_eq!(drain().kubectl(), command);
        assert_eq!(evict().kubectl(), command);
        assert_eq!(
            (drain().what(), evict().what()),
            ("drain".into(), "eviction".into())
        );
    }

    fn request(name: &str, sender: &str, conditions: Value) -> CertificateSigningRequest {
        let mut csr: CertificateSigningRequest =
            k8s_openapi::serde_json::from_str(waiting("u-1", conditions)).unwrap();
        csr.metadata.name = Some(name.into());
        csr.spec.username = Some(sender.into());
        csr
    }

    fn report_row(csr: &CertificateSigningRequest) -> crate::cert_report::CertRow {
        let csr = crate::k8s::slim_csr(csr);
        crate::cert_report::cert_rows(&[csr], &[], &[], AT).remove(0)
    }

    // The sentence and the facts of a binding, where one of its names is `name`.
    fn binding_text<R: crate::k8s::KindRow>(part: &str, name: &str) -> String
    where
        R::Obj: DeserializeOwned,
    {
        let of = |wanted: &str| if part == wanted { name } else { "other" };
        let subject = match part {
            "User" | "Group" => json!({"kind": part, "name": name}),
            _ => json!({"kind": "ServiceAccount", "name": of("account"),
                "namespace": of("namespace")}),
        };
        let binding = json!({"metadata": {"name": "b"}, "subjects": [subject],
            "roleRef": {"kind": "ClusterRole", "name": of("role")}});
        let binding = k8s_openapi::serde_json::from_value(binding).unwrap();
        let summary = crate::k8s::row_of::<R>(&binding).summary;
        let now = Timestamp::UNIX_EPOCH;
        let facts = summary.facts.iter().map(|f| f.value.text(now));
        let told: Vec<String> = [summary.sentence.text(now)]
            .into_iter()
            .chain(facts)
            .collect();
        told.join("\n")
    }

    // The title of the box, the sentence and the facts of an object with one rule, whose `field` is
    // `value`.
    fn role_text<R: crate::k8s::KindRow>(name: &str, field: &str, value: &str) -> String
    where
        R::Obj: DeserializeOwned,
    {
        let mut rule = json!({"apiGroups": [""], "resources": ["pods"], "verbs": ["get"]});
        rule[field] = json!([value]);
        let role = json!({"metadata": {"name": name}, "rules": [rule]});
        let row = crate::k8s::row_of::<R>(&k8s_openapi::serde_json::from_value(role).unwrap());
        let now = Timestamp::UNIX_EPOCH;
        let facts = row.summary.facts.iter().map(|f| f.value.text(now));
        let told = [row.title(), row.summary.sentence.text(now)];
        told.into_iter().chain(facts).collect::<Vec<_>>().join("\n")
    }

    fn summary_text(summary: &crate::k8s::Summary) -> String {
        let now = Timestamp::UNIX_EPOCH;
        let facts = summary.facts.iter().map(|f| f.value.text(now));
        let told = [summary.sentence.text(now)].into_iter().chain(facts);
        told.collect::<Vec<_>>().join("\n")
    }

    // The sentence and the facts of an object with this `spec`; a claim or volume is bound.
    fn spec_text<R: crate::k8s::KindRow>(spec: Value) -> String
    where
        R::Obj: DeserializeOwned,
    {
        let object = json!({"metadata": {"name": "a"}, "spec": spec, "status": {"phase": "Bound"}});
        let object = k8s_openapi::serde_json::from_value(object).unwrap();
        summary_text(&crate::k8s::row_of::<R>(&object).summary)
    }

    // The same for a claim or a volume that names its class in the old annotation.
    fn old_class_text<R: crate::k8s::KindRow>(class: &str) -> String
    where
        R::Obj: DeserializeOwned,
    {
        let old = json!({"volume.beta.kubernetes.io/storage-class": class});
        let object = json!({"metadata": {"name": "a", "annotations": old}});
        let object = k8s_openapi::serde_json::from_value(object).unwrap();
        summary_text(&crate::k8s::row_of::<R>(&object).summary)
    }

    fn gateway_text(kind: crate::k8s::GatewayKind, spec: Value) -> String {
        let object = json!({"metadata": {"name": "a", "namespace": "lab"}, "spec": spec});
        let object = k8s_openapi::serde_json::from_value(object).unwrap();
        summary_text(&crate::k8s::gateway_row(kind, &object).summary)
    }

    fn event_text(object: &str) -> String {
        let event = json!({"metadata": {}, "involvedObject": {"kind": "Pod", "name": object}});
        let event = k8s_openapi::serde_json::from_value(event).unwrap();
        summary_text(&crate::k8s::row_of::<crate::k8s::EventListRow>(&event).summary)
    }

    fn pull_secret_text(name: &str) -> String {
        let account = json!({"metadata": {"name": "a"}, "imagePullSecrets": [{"name": name}]});
        let account = k8s_openapi::serde_json::from_value(account).unwrap();
        let summary = crate::k8s::row_of::<crate::k8s::ServiceAccountRow>(&account).summary;
        let facts = summary.facts.iter();
        let told: Vec<String> = facts.map(|f| f.value.text(Timestamp::UNIX_EPOCH)).collect();
        told.join("\n")
    }

    fn binding_title<R: crate::k8s::KindRow>(name: &str) -> String
    where
        R::Obj: DeserializeOwned,
    {
        let binding = json!({"metadata": {"name": name, "namespace": "lab"},
            "roleRef": {"kind": "ClusterRole", "name": "other"}});
        crate::k8s::row_of::<R>(&k8s_openapi::serde_json::from_value(binding).unwrap()).title()
    }

    fn image_template(image: &str) -> Value {
        json!({"spec": {"containers": [{"name": "c", "image": image}]}})
    }

    // The sentence of Problems and the container row of a pod whose image name is not valid.
    fn failing_image(image: &str) -> (String, String) {
        let mut pod = image_template(image);
        pod["metadata"] = json!({"name": "a", "namespace": "lab"});
        pod["status"] = json!({"phase": "Pending", "containerStatuses": [{"name": "c",
            "image": "", "imageID": "", "ready": false, "restartCount": 0,
            "state": {"waiting": {"reason": "InvalidImageName", "message": "no"}}}]});
        let pod = k8s_openapi::serde_json::from_value(pod).unwrap();
        let why = crate::rules::pod_findings(&pod, Timestamp::UNIX_EPOCH)
            .remove(0)
            .why;
        let row = crate::k8s::PodRow::from(&pod);
        (why, row.containers[0].image.clone())
    }

    // What the key in a popup and the dialog say of the images.
    fn going_back(now: &str, was: &str) -> (String, String) {
        let object = |image: &str| -> kube::api::DynamicObject {
            let template = image_template(image);
            k8s_openapi::serde_json::from_value(
                json!({"metadata": {"name": "web"}, "spec": {"template": template}}),
            )
            .unwrap()
        };
        let (now, was) = (object(now), object(was));
        let web = Target {
            kind: Workload::Deployment,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u".into(),
        };
        let (to, _) = go_back(&web, &now, &was);
        let told = [&to.images[0].old, &to.images[0].new].map(|i| i.as_deref().unwrap());
        (crate::undo::image_text(&was), told.join(" "))
    }

    const AT: Timestamp = Timestamp::UNIX_EPOCH;

    // Every row of a describe view of an object with this `spec`; a claim is bound.
    fn described<T: DeserializeOwned>(spec: Value, view: impl Fn(&T) -> Describe) -> String {
        let object = json!({"metadata": {"name": "a", "namespace": "lab"}, "spec": spec,
            "status": {"phase": "Bound"}});
        let sections = view(&k8s_openapi::serde_json::from_value(object).unwrap()).sections;
        let rows = sections.into_iter().flat_map(|(_, rows)| rows);
        let told: Vec<String> = rows.map(|(key, value)| format!("{key} {value}")).collect();
        told.join("\n")
    }

    // The row of a claim as the watch holds it; its annotation is another row.
    fn described_old_class(class: &str) -> String {
        let old = json!({"volume.beta.kubernetes.io/storage-class": class});
        let claim = json!({"metadata": {"name": "a", "annotations": old}});
        let claim = k8s_openapi::serde_json::from_value(claim).unwrap();
        let view = describe_pvc(&crate::describe::whole(&claim), &[], AT);
        let mut rows = view.sections[0].1.iter();
        rows.find(|(key, _)| key == "StorageClass")
            .unwrap()
            .1
            .clone()
    }

    fn described_gateway(kind: crate::k8s::GatewayKind, spec: Value) -> String {
        described(spec, |o| describe_gateway_api(kind, o, &[], AT))
    }

    fn hpa_metric(name: &str) -> Value {
        let target = json!({"type": "Utilization", "averageUtilization": 50});
        json!({"maxReplicas": 2, "scaleTargetRef": {"kind": "Deployment", "name": "other"},
            "metrics": [{"type": "Resource", "resource": {"name": name, "target": target}}]})
    }

    // The names that the API server takes with nearly any character. A new one is a new row.
    #[test]
    fn no_sentence_tells_a_hidden_name_as_another() {
        use crate::drain::{Blocker, DrainReport, NodeDrain, budgets_text};
        use crate::k8s::{ClusterRoleBindingRow, ClusterRoleRow, RoleBindingRow, RoleRow};
        use crate::k8s::{
            DeploymentRow, GatewayKind, HpaRow, IngressClassRow, IngressRow, PvRow, PvcRow,
        };
        type Field<'a> = (&'a str, &'a dyn Fn(&str) -> String);
        let pod = || PodRef {
            namespace: "lab".into(),
            name: "a".into(),
            uid: "u".into(),
        };
        let report_budget = |name: &str| {
            budgets_text(&NodeDrain {
                name: "n1".into(),
                blocked: 1,
                nowhere_to_go: false,
                report: DrainReport {
                    blockers: vec![Blocker::Pdb {
                        namespace: "lab".into(),
                        name: name.into(),
                        pods: vec![pod()],
                    }],
                    evicted: vec![pod()],
                    ..DrainReport::default()
                },
            })
        };
        let refused_budget = |name: &str| {
            let cause =
                format!("The disruption budget {name} needs 2 healthy pods and has 1 currently");
            outcome(&evict(), Err(held(&cause))).message
        };
        let sender = |name: &str| {
            let csr = request("c", name, json!([]));
            crate::approve::approval(&csr).unwrap().1.requester
        };
        let requester = |name: &str| {
            let summary = report_row(&request("c", name, json!([]))).summary(Timestamp::UNIX_EPOCH);
            summary.sentence.text(Timestamp::UNIX_EPOCH)
        };
        let title = |name: &str| report_row(&request(name, "s", json!([]))).title();
        let decided = |name: &str| {
            let denied = json!([{"type": "Denied", "status": "True"}]);
            crate::approve::approval(&request(name, "s", denied)).unwrap_err()
        };
        let approved = |name: &str| {
            let approve = Op::ApproveCsr {
                name: name.into(),
                uid: "u-1".into(),
                approval: None,
            };
            approve.accepted()
        };
        let fields: Vec<Field> = vec![
            ("budget of Drain safety", &report_budget),
            ("budget of a refused eviction", &refused_budget),
            ("sender in the dialog", &sender),
            ("requester in the report", &requester),
            ("request in the report", &title),
            ("request that does not wait", &decided),
            ("request that was approved", &approved),
            ("role of a RoleBinding", &|n| {
                binding_text::<RoleBindingRow>("role", n)
            }),
            ("account of a RoleBinding", &|n| {
                binding_text::<RoleBindingRow>("account", n)
            }),
            ("namespace of a RoleBinding", &|n| {
                binding_text::<RoleBindingRow>("namespace", n)
            }),
            ("user of a RoleBinding", &|n| {
                binding_text::<RoleBindingRow>("User", n)
            }),
            ("group of a RoleBinding", &|n| {
                binding_text::<RoleBindingRow>("Group", n)
            }),
            ("role of a ClusterRoleBinding", &|n| {
                binding_text::<ClusterRoleBindingRow>("role", n)
            }),
            ("account of a ClusterRoleBinding", &|n| {
                binding_text::<ClusterRoleBindingRow>("account", n)
            }),
            ("namespace of a ClusterRoleBinding", &|n| {
                binding_text::<ClusterRoleBindingRow>("namespace", n)
            }),
            ("user of a ClusterRoleBinding", &|n| {
                binding_text::<ClusterRoleBindingRow>("User", n)
            }),
            ("group of a ClusterRoleBinding", &|n| {
                binding_text::<ClusterRoleBindingRow>("Group", n)
            }),
            ("title of a Role", &|n| {
                role_text::<RoleRow>(n, "verbs", "get")
            }),
            ("title of a ClusterRole", &|n| {
                role_text::<ClusterRoleRow>(n, "verbs", "get")
            }),
            ("title of a RoleBinding", &binding_title::<RoleBindingRow>),
            ("title of a ClusterRoleBinding", &|n| {
                binding_title::<ClusterRoleBindingRow>(n)
            }),
            ("object in a rule of a Role", &|n| {
                role_text::<RoleRow>("other", "resourceNames", n)
            }),
            ("object in a rule of a ClusterRole", &|n| {
                role_text::<ClusterRoleRow>("other", "resourceNames", n)
            }),
            ("verb of a rule", &|n| {
                role_text::<RoleRow>("other", "verbs", n)
            }),
            ("group of a rule", &|n| {
                role_text::<RoleRow>("other", "apiGroups", n)
            }),
            ("resource of a rule", &|n| {
                role_text::<RoleRow>("other", "resources", n)
            }),
            ("URL of a rule", &|n| {
                role_text::<ClusterRoleRow>("other", "nonResourceURLs", n)
            }),
            ("pull secret of a ServiceAccount", &pull_secret_text),
            ("kind of the target of an HPA", &|n| {
                spec_text::<HpaRow>(json!({"maxReplicas": 2,
                    "scaleTargetRef": {"kind": n, "name": "other"}}))
            }),
            ("target of an HPA", &|n| {
                spec_text::<HpaRow>(json!({"maxReplicas": 2,
                    "scaleTargetRef": {"kind": "Deployment", "name": n}}))
            }),
            ("metric of an HPA", &|n| spec_text::<HpaRow>(hpa_metric(n))),
            ("volume of a claim", &|n| {
                spec_text::<PvcRow>(json!({"volumeName": n}))
            }),
            ("old class of a claim", &old_class_text::<PvcRow>),
            ("claim of a volume", &|n| {
                spec_text::<PvRow>(json!({"claimRef": {"namespace": "lab", "name": n}}))
            }),
            ("namespace of the claim of a volume", &|n| {
                spec_text::<PvRow>(json!({"claimRef": {"namespace": n, "name": "other"}}))
            }),
            ("old class of a volume", &old_class_text::<PvRow>),
            ("kind of the backend of an Ingress", &|n| {
                spec_text::<IngressRow>(json!({"defaultBackend":
                    {"resource": {"kind": n, "name": "other"}}}))
            }),
            ("backend of an Ingress", &|n| {
                spec_text::<IngressRow>(json!({"defaultBackend":
                    {"resource": {"kind": "Bucket", "name": n}}}))
            }),
            ("kind of the parameters of an IngressClass", &|n| {
                spec_text::<IngressClassRow>(json!({"parameters": {"kind": n, "name": "other"}}))
            }),
            ("parameters of an IngressClass", &|n| {
                spec_text::<IngressClassRow>(json!({"parameters": {"kind": "Params", "name": n}}))
            }),
            ("parameters of a GatewayClass", &|n| {
                gateway_text(
                    GatewayKind::Class,
                    json!({"parametersRef":
                    {"group": "e.com", "kind": "Params", "name": n}}),
                )
            }),
            ("class of a Gateway", &|n| {
                gateway_text(GatewayKind::Gateway, json!({"gatewayClassName": n}))
            }),
            ("Gateway of a route", &|n| {
                gateway_text(GatewayKind::Route, json!({"parentRefs": [{"name": n}]}))
            }),
            ("target of a route", &|n| {
                gateway_text(
                    GatewayKind::Route,
                    json!({"rules":
                    [{"backendRefs": [{"name": n, "port": 80}]}]}),
                )
            }),
            ("object of an event", &event_text),
            ("image of a Deployment", &|n| {
                spec_text::<DeploymentRow>(json!({"selector": {}, "template": image_template(n)}))
            }),
            ("image in Problems", &|n| failing_image(n).0),
            ("image of a pod", &|n| failing_image(n).1),
            ("image in the key of going back", &|n| going_back("a", n).0),
            ("image that is left", &|n| going_back(n, "a").1),
            ("image to go back to", &|n| going_back("a", n).1),
            ("kind of the target of an HPA in describe", &|n| {
                described(
                    json!({"maxReplicas": 2, "scaleTargetRef": {"kind": n, "name": "other"}}),
                    |o| describe_hpa(o, &[], AT),
                )
            }),
            ("target of an HPA in describe", &|n| {
                described(
                    json!({"maxReplicas": 2,
                        "scaleTargetRef": {"kind": "Deployment", "name": n}}),
                    |o| describe_hpa(o, &[], AT),
                )
            }),
            ("metric of an HPA in describe", &|n| {
                described(hpa_metric(n), |o| describe_hpa(o, &[], AT))
            }),
            ("volume of a claim in describe", &|n| {
                described(json!({"volumeName": n}), |o| describe_pvc(o, &[], AT))
            }),
            ("old class of a claim in describe", &described_old_class),
            ("kind of the backend of an Ingress in describe", &|n| {
                described(
                    json!({"defaultBackend": {"resource": {"kind": n, "name": "other"}}}),
                    |o| describe_ingress(o, &[], AT),
                )
            }),
            ("backend of an Ingress in describe", &|n| {
                described(
                    json!({"defaultBackend": {"resource": {"kind": "Bucket", "name": n}}}),
                    |o| describe_ingress(o, &[], AT),
                )
            }),
            ("backend of a rule of an Ingress in describe", &|n| {
                described(
                    json!({"rules": [{"http": {"paths": [{"pathType": "Prefix", "path": "/",
                        "backend": {"resource": {"kind": "Bucket", "name": n}}}]}}]}),
                    |o| describe_ingress(o, &[], AT),
                )
            }),
            ("parameters of a GatewayClass in describe", &|n| {
                described_gateway(
                    GatewayKind::Class,
                    json!({"parametersRef": {"group": "e.com", "kind": "Params", "name": n}}),
                )
            }),
            ("class of a Gateway in describe", &|n| {
                described_gateway(GatewayKind::Gateway, json!({"gatewayClassName": n}))
            }),
            ("certificate of a listener in describe", &|n| {
                described_gateway(
                    GatewayKind::Gateway,
                    json!({"listeners": [{"name": "https", "protocol": "HTTPS", "port": 443,
                        "tls": {"certificateRefs": [{"name": n}]}}]}),
                )
            }),
            ("Gateway of a route in describe", &|n| {
                described_gateway(GatewayKind::Route, json!({"parentRefs": [{"name": n}]}))
            }),
            ("target of a route in describe", &|n| {
                described_gateway(
                    GatewayKind::Route,
                    json!({"rules": [{"backendRefs": [{"name": n, "port": 80}]}]}),
                )
            }),
            ("image of a Deployment in describe", &|n| {
                described(
                    json!({"selector": {}, "template": image_template(n)}),
                    |o| describe_deployment(o, &[], AT),
                )
            }),
            ("image of a pod in describe", &|n| {
                described(image_template(n)["spec"].clone(), |o| {
                    describe_pod(o, &[], AT)
                })
            }),
        ];
        let wrong = |(_, tell): &&Field| {
            let (plain, hidden, typed) =
                (tell("good"), tell("good\u{200b}"), tell(r"good\u{200b}"));
            let once = plain.replace("good", r"good\u{200b}");
            let shown = |name: &str| tell(name).contains(name);
            hidden != once
                || typed != plain.replace("good", r"good\\u{200b}")
                || !shown(r"CORP\jane")
                || !shown("Jörg")
        };
        let wrong: Vec<&str> = fields
            .iter()
            .filter(wrong)
            .map(|(field, _)| *field)
            .collect();
        assert!(wrong.is_empty(), "told as another name: {wrong:#?}");
    }
}
