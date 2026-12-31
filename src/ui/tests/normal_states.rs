use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{ConfigMap, Event, Node, PersistentVolumeClaim, Service};
use k8s_openapi::api::networking::v1::{Ingress, NetworkPolicy};
use k8s_openapi::jiff::SignedDuration;
use k8s_openapi::serde::de::DeserializeOwned;
use k8s_openapi::serde_json::{Value, from_str};
use ratatui::crossterm::event::KeyCode::{Enter, Esc};
use ratatui::style::Color;

use super::*;
use crate::app::{self, DescribeEvent, Object, Report};
use crate::k8s::{self, GatewayKind, KindId, KindRow, TableRow, has_describe, row_of};

const WIDTH: u16 = 120;
// So tall that every describe is whole.
const HEIGHT: u16 = 200;

fn now() -> Timestamp {
    "2026-12-31T12:00:00Z".parse().unwrap()
}

// A captured object with `changes` over it, as a JSON merge patch: `null` takes a field away.
fn like<T: DeserializeOwned>(path: &str, changes: Value) -> T {
    let path = format!("{}/tests/fixtures/{path}.json", env!("CARGO_MANIFEST_DIR"));
    let mut object = from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    merge(&mut object, changes);
    from_value(object).unwrap()
}

fn merge(into: &mut Value, changes: Value) {
    let Value::Object(changes) = changes else {
        *into = changes;
        return;
    };
    if !into.is_object() {
        *into = json!({});
    }
    for (key, value) in changes {
        match value {
            Value::Null => {
                into.as_object_mut().unwrap().remove(&key);
            }
            value => merge(&mut into[key], value),
        }
    }
}

fn of<T: DeserializeOwned>(object: Value) -> T {
    from_value(object).unwrap()
}

// `metadata` of an object that is not captured.
fn named(name: &str) -> Value {
    json!({"name": name, "namespace": "lab", "uid": format!("uid of {name}"),
        "creationTimestamp": "2026-12-20T09:37:49Z", "generation": 1})
}

fn condition(kind: &str, status: &str, reason: &str) -> Value {
    json!({"type": kind, "status": status, "reason": reason, "message": format!("{reason}."),
        "lastTransitionTime": "2026-12-20T09:38:00Z", "observedGeneration": 1})
}

fn pods() -> Vec<Pod> {
    let second = json!({"metadata": {"name": "web-55ff88695f-second", "uid": "second"}});
    // One init container is done and one goes on beside the app, which took three minutes to answer.
    let slow = json!({
        "metadata": {"name": "slow", "uid": "slow", "labels": {"app": "slow"}},
        "spec": {"initContainers": [
            {"name": "prepare", "image": "busybox:1.36.1"},
            {"name": "sidecar", "image": "busybox:1.36.1", "restartPolicy": "Always"},
        ]},
        "status": {
            "startTime": "2026-12-31T11:29:50Z",
            "initContainerStatuses": [
                {"name": "prepare", "ready": true, "restartCount": 0, "image": "", "imageID": "",
                    "state": {"terminated": {"exitCode": 0, "reason": "Completed",
                        "startedAt": "2026-12-31T11:29:51Z", "finishedAt": "2026-12-31T11:29:55Z"}}},
                {"name": "sidecar", "ready": true, "restartCount": 0, "started": true, "image": "",
                    "imageID": "", "state": {"running": {"startedAt": "2026-12-31T11:29:56Z"}}},
            ],
            "containerStatuses": [{"name": "c", "ready": true, "restartCount": 0, "started": true,
                "image": "busybox:1.36.1", "imageID": "",
                "state": {"running": {"startedAt": "2026-12-31T11:30:00Z"}}}],
        },
    });
    // Two in their first seconds and one that is being deleted.
    let unready = |kind: &str| {
        json!({"type": kind, "status": "False", "reason": "ContainersNotReady",
            "lastTransitionTime": "2026-12-31T11:59:58Z"})
    };
    let ran = |started: &str| {
        json!([{"name": "c", "ready": false, "restartCount": 0, "started": true, "image": "",
            "imageID": "", "state": {"running": {"startedAt": started}}}])
    };
    let starting = json!({
        "metadata": {"name": "starting", "uid": "starting", "labels": {"app": "starting"},
            "creationTimestamp": "2026-12-31T11:59:50Z"},
        "status": {"startTime": "2026-12-31T11:59:50Z",
            "conditions": [unready("Ready"), unready("ContainersReady")],
            "containerStatuses": ran("2026-12-31T11:59:55Z")},
    });
    let created = json!({
        "metadata": {"name": "created", "uid": "created", "labels": {"app": "starting"},
            "creationTimestamp": "2026-12-31T11:59:58Z"},
        "status": {"phase": "Pending", "startTime": "2026-12-31T11:59:58Z",
            "conditions": [unready("PodReadyToStartContainers"), unready("Initialized"),
                unready("Ready"), unready("ContainersReady")],
            "containerStatuses": [{"name": "c", "ready": false, "restartCount": 0, "image": "",
                "imageID": "", "state": {"waiting": {"reason": "ContainerCreating"}}}]},
    });
    let stopping = json!({
        "metadata": {"name": "stopping", "uid": "stopping", "labels": {"app": "stopping"},
            "deletionTimestamp": "2026-12-31T12:00:20Z", "deletionGracePeriodSeconds": 30},
        "status": {"conditions": [unready("Ready"), unready("ContainersReady")],
            "containerStatuses": ran("2026-12-31T09:00:00Z")},
    });
    vec![
        like("pods/web", json!({})),
        like("pods/web", second),
        like("pods/web", slow),
        like("pods/web", starting),
        like("pods/web", created),
        like("pods/web", stopping),
        like("pods/migrate", json!({})),
    ]
}

// The failures of `slow` before it was up: more than FLAP_MIN, within the last hour.
fn events() -> Vec<Event> {
    let failed = |probe: &str, count: i32, first: &str, last: &str| {
        of(json!({
            "metadata": {"name": format!("slow.{probe}"), "namespace": "lab", "uid": probe},
            "type": "Warning", "reason": "Unhealthy", "count": count,
            "message": format!("{probe} probe failed: connection refused"),
            "firstTimestamp": first, "lastTimestamp": last,
            "source": {"component": "kubelet"},
            "involvedObject": {"kind": "Pod", "namespace": "lab", "name": "slow", "uid": "slow",
                "fieldPath": "spec.containers{c}"},
        }))
    };
    vec![
        failed("Startup", 6, "2026-12-31T11:30:05Z", "2026-12-31T11:31:30Z"),
        failed(
            "Readiness",
            6,
            "2026-12-31T11:31:35Z",
            "2026-12-31T11:33:00Z",
        ),
    ]
}

// The second one is a minor version behind, as during an upgrade; the third one is cordoned.
fn nodes() -> Vec<Node> {
    let older = json!({"metadata": {"name": "older", "uid": "older"},
        "status": {"nodeInfo": {"kubeletVersion": "v1.36.4"}}});
    let cordoned = json!({"metadata": {"name": "cordoned", "uid": "cordoned"},
        "spec": {"unschedulable": true}});
    [json!({}), older, cordoned]
        .map(|changes| like("nodes/ready", changes))
        .into()
}

fn deployments() -> Vec<Deployment> {
    let paused = json!({"metadata": {"name": "paused", "uid": "paused"},
    "spec": {"paused": true},
    "status": {"conditions": [
        condition("Available", "True", "MinimumReplicasAvailable"),
        condition("Progressing", "Unknown", "DeploymentPaused"),
    ]}});
    let off = json!({"metadata": {"name": "off", "uid": "off"}, "spec": {"replicas": 0},
        "status": {"replicas": null, "readyReplicas": null, "availableReplicas": null,
            "updatedReplicas": null}});
    [json!({}), paused, off]
        .map(|changes| like("deployments/web", changes))
        .into()
}

fn daemon_sets() -> Vec<DaemonSet> {
    let nowhere = json!({"metadata": {"name": "nowhere", "uid": "nowhere"},
        "status": {"currentNumberScheduled": 0, "desiredNumberScheduled": 0, "numberReady": 0,
            "numberAvailable": null, "updatedNumberScheduled": null}});
    [json!({}), nowhere]
        .map(|changes| like("daemonsets/kindnet", changes))
        .into()
}

fn jobs() -> Vec<Job> {
    let running = json!({"metadata": {"name": "running", "uid": "running"},
        "status": {"active": 1, "ready": 1, "succeeded": null, "completionTime": null,
            "conditions": null}});
    let suspended = json!({"metadata": {"name": "suspended", "uid": "suspended"},
        "spec": {"suspend": true},
        "status": {"active": null, "succeeded": null, "completionTime": null, "startTime": null,
            "conditions": [condition("Suspended", "True", "JobSuspended")]}});
    [json!({}), running, suspended]
        .map(|changes| like("jobs/migrate", changes))
        .into()
}

// The captured one is suspended.
fn cron_jobs() -> Vec<CronJob> {
    let new = json!({"metadata": {"name": "new", "uid": "new"}, "spec": {"suspend": false}});
    let ran = json!({"metadata": {"name": "ran", "uid": "ran"}, "spec": {"suspend": false},
        "status": {"lastScheduleTime": "2026-12-31T11:55:00Z",
            "lastSuccessfulTime": "2026-12-31T11:55:04Z"}});
    [json!({}), new, ran]
        .map(|changes| like("cronjobs/tick", changes))
        .into()
}

fn hpas() -> Vec<HorizontalPodAutoscaler> {
    let with = |name: &str, active: (&str, &str), limited: (&str, &str), replicas: i32| {
        like(
            "hpas/web",
            json!({"metadata": {"name": name, "uid": name}, "status": {
            "currentReplicas": replicas, "desiredReplicas": replicas,
            "currentMetrics": [{"type": "Resource", "resource": {"name": "cpu",
                "current": {"averageUtilization": 40, "averageValue": "40m"}}}],
            "conditions": [
                condition("AbleToScale", "True", "ReadyForNewScale"),
                condition("ScalingActive", active.0, active.1),
                condition("ScalingLimited", limited.0, limited.1),
            ]}}),
        )
    };
    let active = ("True", "ValidMetricFound");
    let free = ("False", "DesiredWithinRange");
    vec![
        with("works", active, free, 2),
        with("at-minimum", active, ("True", "TooFewReplicas"), 1),
        with("goes-up", active, ("True", "ScaleUpLimit"), 4),
        with("goes-down", active, ("True", "ScaleDownLimit"), 4),
        with("target-off", ("False", "ScalingDisabled"), free, 0),
    ]
}

fn services() -> Vec<Service> {
    let web = json!({"metadata": {"name": "web", "namespace": "lab"},
        "spec": {"selector": {"k8s-app": null, "app": "web"}}});
    let outside = json!({"metadata": {"name": "outside", "namespace": "lab", "uid": "outside"},
        "spec": {"selector": null}});
    // Its workload is scaled to 0.
    let at_zero = json!({"metadata": {"name": "at-zero", "namespace": "lab", "uid": "at-zero"},
        "spec": {"selector": {"k8s-app": null, "app": "at-zero"}}});
    [web, outside, at_zero]
        .map(|changes| like("services/kube-dns", changes))
        .into()
}

fn ingresses() -> Vec<Ingress> {
    let path = |path: &str, service: &str| {
        json!({"path": path, "pathType": "Prefix",
            "backend": {"service": {"name": service, "port": {"number": 53}}}})
    };
    vec![like(
        "ingresses/dead-end",
        json!({"metadata": {"name": "shop"},
            "spec": {"ingressClassName": "nginx",
                "rules": [{"http": {"paths": [path("/", "web"), path("/zero", "at-zero")]}}]},
            "status": {"loadBalancer": {"ingress": [{"ip": "172.18.0.9"}]}}}),
    )]
}

fn claims() -> Vec<PersistentVolumeClaim> {
    let unused = json!({"metadata": {"name": "unused", "uid": "unused"},
        "status": {"conditions": [condition("Unused", "True", "NoPodsUsingPVC")]}});
    vec![like("pvcs/data", json!({})), like("pvcs/data", unused)]
}

type Shown = Vec<(TableRow, Option<Object>)>;

fn rows<R: KindRow>(objects: Vec<R::Obj>, whole: fn(Box<R::Obj>) -> Object) -> Shown {
    let shown = |o: R::Obj| (row_of::<R>(&o), Some(whole(Box::new(o))));
    objects.into_iter().map(shown).collect()
}

fn row_only<R: KindRow>(object: Value) -> Shown {
    vec![(row_of::<R>(&of(object)), None)]
}

fn gateway(kind: GatewayKind, path: &str, status: Value) -> Shown {
    let object = like(&format!("gateway-api/{path}"), json!({"status": status}));
    let row = k8s::gateway_row(kind, &object);
    vec![(row, Some(Object::GatewayApi(kind, Box::new(object))))]
}

// Without `_`: a new kind needs its normal objects here before it compiles.
fn normal(kind: KindId) -> Shown {
    let accepted = || condition("Accepted", "True", "Accepted");
    match kind {
        KindId::Deployment => rows::<k8s::DeploymentRow>(deployments(), Object::Deployment),
        KindId::StatefulSet => {
            let sets: Vec<StatefulSet> = vec![like("statefulsets/db", json!({}))];
            rows::<k8s::StatefulSetRow>(sets, Object::StatefulSet)
        }
        KindId::DaemonSet => rows::<k8s::DaemonSetRow>(daemon_sets(), Object::DaemonSet),
        KindId::Job => rows::<k8s::JobRow>(jobs(), Object::Job),
        KindId::CronJob => rows::<k8s::CronJobRow>(cron_jobs(), Object::CronJob),
        KindId::Hpa => rows::<k8s::HpaRow>(hpas(), Object::Hpa),
        KindId::Service => rows::<k8s::ServiceRow>(services(), Object::Service),
        KindId::Ingress => rows::<k8s::IngressRow>(ingresses(), Object::Ingress),
        KindId::IngressClass => row_only::<k8s::IngressClassRow>(
            json!({"metadata": named("nginx"), "spec": {"controller": "k8s.io/ingress-nginx"}}),
        ),
        KindId::NetworkPolicy => {
            let policies: Vec<NetworkPolicy> =
                vec![like("networkpolicies/web-allow-all", json!({}))];
            rows::<k8s::NetworkPolicyRow>(policies, Object::NetworkPolicy)
        }
        KindId::GatewayClass => gateway(
            GatewayKind::Class,
            "gatewayclass-k8rs-none",
            json!({"conditions": [accepted()]}),
        ),
        KindId::Gateway => {
            let programmed = || condition("Programmed", "True", "Programmed");
            let refs = || condition("ResolvedRefs", "True", "ResolvedRefs");
            let listener = json!({"name": "http", "attachedRoutes": 1, "supportedKinds": [],
                "conditions": [accepted(), programmed(), refs(),
                    condition("Conflicted", "False", "NoConflicts")]});
            gateway(
                GatewayKind::Gateway,
                "gateway-front",
                json!({"addresses": [{"type": "IPAddress", "value": "172.18.0.8"}],
                    "conditions": [accepted(), programmed()], "listeners": [listener]}),
            )
        }
        KindId::HttpRoute => gateway(
            GatewayKind::Route,
            "httproute-front",
            json!({"parents": [{"controllerName": "k8rs.test/controller",
                "parentRef": {"group": "gateway.networking.k8s.io", "kind": "Gateway",
                    "name": "front"},
                "conditions": [accepted(), condition("ResolvedRefs", "True", "ResolvedRefs")]}]}),
        ),
        KindId::Pvc => rows::<k8s::PvcRow>(claims(), Object::Pvc),
        KindId::Pv => vec![(row_of::<k8s::PvRow>(&like("pvs/data", json!({}))), None)],
        KindId::StorageClass => {
            let class = like("storageclasses/standard", json!({}));
            vec![(row_of::<k8s::StorageClassRow>(&class), None)]
        }
        KindId::ConfigMap => {
            let map: ConfigMap = like("configmaps/app-settings", json!({}));
            let keys = Object::ConfigMap(Box::new(k8s::ConfigMapKeys::of(&map)));
            vec![(row_of::<k8s::ConfigMapRow>(&map), Some(keys))]
        }
        KindId::ServiceAccount => {
            row_only::<k8s::ServiceAccountRow>(json!({"metadata": named("limited")}))
        }
        KindId::Role => {
            let role = like("rbac/role-pod-reader", json!({}));
            vec![(row_of::<k8s::RoleRow>(&role), None)]
        }
        KindId::RoleBinding => {
            let binding = like("rbac/rolebinding-pod-reader", json!({}));
            vec![(row_of::<k8s::RoleBindingRow>(&binding), None)]
        }
        KindId::ClusterRole => row_only::<k8s::ClusterRoleRow>(
            json!({"metadata": named("node-reader"), "rules": [{"apiGroups": [""],
                "resources": ["nodes"], "verbs": ["get", "list"]}]}),
        ),
        KindId::ClusterRoleBinding => row_only::<k8s::ClusterRoleBindingRow>(
            json!({"metadata": named("node-reader"), "roleRef": {
                "apiGroup": "rbac.authorization.k8s.io", "kind": "ClusterRole",
                "name": "node-reader"},
                "subjects": [{"kind": "ServiceAccount", "name": "limited", "namespace": "lab"}]}),
        ),
        KindId::Event => row_only::<k8s::EventListRow>(json!({"metadata": named("web.scaled"),
            "type": "Normal", "reason": "ScalingReplicaSet", "count": 1,
            "lastTimestamp": "2026-12-31T11:50:00Z", "message": "Scaled up replica set",
            "involvedObject": {"kind": "Deployment", "namespace": "lab", "name": "web"}})),
    }
}

fn reports() -> Vec<ReportUpdate> {
    let budget: PodDisruptionBudget = of(json!({"metadata": named("web"),
        "spec": {"minAvailable": 1, "selector": {"matchLabels": {"app": "web"}}},
        "status": {"disruptionsAllowed": 1, "currentHealthy": 2, "desiredHealthy": 1,
            "expectedPods": 2, "observedGeneration": 1}}));
    let request: CertificateSigningRequest = of(json!({"metadata": named("csr-kubelet"),
        "spec": {"request": "", "signerName": "kubernetes.io/kube-apiserver-client-kubelet",
            "username": "system:node:older"},
        "status": {"certificate": "Y2VydA==",
            "conditions": [condition("Approved", "True", "AutoApproved")]}}));
    let certificate: DynamicObject = of(json!({"metadata": named("shop-tls"),
        "status": {"notAfter": "2027-10-27T12:00:00Z",
            "conditions": [condition("Ready", "True", "Ready")]}}));
    fn listed<T>(objects: Vec<T>, slim: fn(&T) -> T) -> Box<KindUpdate<T>> {
        Box::new(KindUpdate::Listed(objects.iter().map(slim).collect()))
    }
    vec![
        ReportUpdate::Pdbs(listed(vec![budget], k8s::slim_pdb)),
        ReportUpdate::Services(listed(services(), k8s::slim_service)),
        ReportUpdate::Pvcs(listed(claims(), k8s::slim_pvc)),
        ReportUpdate::Ingresses(listed(ingresses(), k8s::slim_ingress)),
        ReportUpdate::Csrs(listed(vec![request], k8s::slim_csr)),
        ReportUpdate::Certificates(listed(vec![certificate], k8s::slim_certificate)),
    ]
}

// The cluster on the screen, as after the first answer of every watch.
fn cluster(pods: &[Pod], jobs: &[Job], events: &[Event]) -> App {
    let mut app = connected();
    app.now = now();
    (app.width, app.height) = (WIDTH, HEIGHT);
    let overview = app.overview.as_mut().unwrap();
    overview.namespaces = Ok(vec!["lab".into(), "shop".into()]);
    let valid = |kind| KubeCert {
        kind,
        info: Ok(CertInfo {
            not_before: now(),
            not_after: now() + SignedDuration::from_hours(300 * 24),
        }),
    };
    overview.certs = vec![valid(CertKind::ClusterCa), valid(CertKind::Client)];
    fn listed<T, R>(objects: &[T], slim: fn(&T) -> R) -> KindUpdate<R> {
        KindUpdate::Listed(objects.iter().map(slim).collect())
    }
    app::apply_nodes(&mut app, listed(&nodes(), k8s::slim_node));
    app::apply_pods(&mut app, listed(pods, k8s::slim));
    app::apply_events(&mut app, listed(events, k8s::slim_event));
    app::apply_creates(&mut app, KindUpdate::Listed(vec![]));
    app::apply_jobs(&mut app, listed(jobs, k8s::slim_job));
    app::apply_hpas(&mut app, listed(&hpas(), k8s::slim_hpa));
    app::refresh_problems(&mut app, now());
    app
}

fn answer(app: &mut App) {
    if let Some(request) = app.kind_request.take() {
        let rows = normal(request.kind).into_iter().map(|(row, _)| row);
        app::apply_kind(app, request.id, KindUpdate::Listed(rows.collect()));
    }
    if let Some(request) = app.report_request.take() {
        for update in reports() {
            app::apply_reports(app, request.id, update);
        }
    }
    refresh_reports(app);
}

// The rows that have a red cell or a `×`.
fn red_rows(app: &App) -> (Vec<String>, String) {
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|f| draw(f, app)).unwrap();
    let buffer = terminal.backend().buffer();
    let red: Option<Color> = app.theme.error.fg;
    assert!(red.is_some());
    let mut found = Vec::new();
    let mut all = String::new();
    for y in 0..HEIGHT {
        let cells = || (0..WIDTH).map(|x| &buffer[(x, y)]);
        let text: String = cells().map(|c| c.symbol()).collect();
        let is_red = |c: &ratatui::buffer::Cell| {
            c.symbol() == "×" || (Some(c.fg) == red && !c.symbol().trim().is_empty())
        };
        if cells().any(is_red) {
            found.push(text.trim().to_owned());
        }
        all += &text;
        all.push('\n');
    }
    (found, all)
}

struct Watcher<'a> {
    pods: &'a [Pod],
    // `view · object: row`, also of what should not be there.
    wrong: Vec<String>,
}

impl Watcher<'_> {
    fn look(&mut self, app: &App, view: &str, object: &str) -> String {
        let (red, text) = red_rows(app);
        let told = red.iter().map(|row| format!("{view} · {object}: {row}"));
        self.wrong.extend(told);
        if !text.contains(object) {
            self.wrong
                .push(format!("{view} · {object}: it is not on the screen"));
        }
        text
    }

    fn describe(&mut self, app: &mut App, name: &str, object: Object) {
        let is_pod = matches!(object, Object::Pod(_));
        press(app, 'd');
        let listed = KindUpdate::Listed(vec![object]);
        feed_describe(app, DescribeEvent::Object(Box::new(listed)));
        let of = |e: &Event| e.involved_object.name.as_deref() == Some(name);
        let events = events().into_iter().filter(|e| is_pod && of(e)).collect();
        feed_describe(
            app,
            DescribeEvent::Events(Box::new(KindUpdate::Listed(events))),
        );
        if is_pod {
            let none = KindUpdate::Listed(vec![]);
            feed_describe(app, DescribeEvent::Policies(Box::new(none)));
        }
        let text = self.look(app, "describe", name);
        assert!(!text.contains("reading "), "{text}");
        if is_pod && text.contains("What it means") {
            self.wrong
                .push(format!("describe · {name}: it has What it means"));
        }
        press_key(app, Esc);
        assert!(app.describe.is_none());
    }

    // The tab with each of its rows selected, their popups and their describe.
    fn visit(&mut self, app: &mut App) {
        match app.tab {
            Tab::Overview => {
                let text = self.look(app, "Overview", "Needs attention");
                self.quiet(app, "Overview", &text);
            }
            Tab::Problems => {
                let text = self.look(app, "Problems", "Problems");
                self.quiet(app, "Problems", &text);
            }
            Tab::Nodes => {
                for (i, name) in names(app.nodes.iter().map(|n| &n.name)) {
                    app.selected = i;
                    self.popup(app, "Nodes", &name);
                    let node = nodes()
                        .into_iter()
                        .find(|n| n.metadata.name.as_ref() == Some(&name));
                    self.describe(app, &name, Object::Node(Box::new(node.unwrap())));
                }
            }
            Tab::Pods => {
                for (i, name) in names(app.pods.iter().map(|p| &p.name)) {
                    app.selected = i;
                    self.popup(app, "Pods", &name);
                    let mut pods = self.pods.iter();
                    let pod = pods.find(|p| p.metadata.name.as_ref() == Some(&name));
                    self.describe(app, &name, Object::Pod(Box::new(pod.unwrap().clone())));
                }
            }
            Tab::Analysis => {
                let (view, shown) = report_rows(app.report);
                for name in shown {
                    self.look(app, view, name);
                }
                loop {
                    self.look(app, view, "");
                    if app.report == Report::Drain {
                        press_key(app, Enter);
                        self.look(app, "Drain safety, pods of a node", "");
                        press_key(app, Esc);
                    }
                    let row = app.selected;
                    press(app, 'j');
                    if app.selected == row {
                        break;
                    }
                }
            }
            Tab::Resources => {
                let kind = app::entry(app.resources.kind);
                let mut objects = normal(kind.id);
                let shown = app.resources.rows.iter().map(|r| &r.name);
                for (i, name) in names(shown) {
                    app.selected = i;
                    self.look(app, kind.title, &name);
                    let at = objects
                        .iter()
                        .position(|(row, _)| row.name == name)
                        .unwrap();
                    match objects.swap_remove(at).1 {
                        Some(object) => self.describe(app, &name, object),
                        None => assert!(!has_describe(kind.id), "{} has a describe", kind.title),
                    }
                }
                assert!(objects.is_empty(), "{}", kind.title);
            }
        }
    }

    fn popup(&mut self, app: &mut App, view: &str, name: &str) {
        self.look(app, view, name);
        press_key(app, Enter);
        assert!(app.detail);
        self.look(app, &format!("popup of {view}"), name);
        press_key(app, Esc);
    }

    fn quiet(&mut self, app: &App, view: &str, text: &str) {
        let told = app
            .problems
            .findings
            .iter()
            .map(|f| format!("{view} · {}: {}", f.name, f.why));
        self.wrong.extend(told);
        if !text.contains("✓ Nothing needs attention") {
            self.wrong
                .push(format!("{view}: something needs attention"));
        }
    }
}

// What must be on the screen, so that an empty report does not pass.
fn report_rows(report: Report) -> (&'static str, &'static [&'static str]) {
    let nodes = &["k8rs-control-plane", "older", "cordoned"];
    match report {
        Report::Drain => ("Drain safety", nodes),
        Report::Capacity => ("Capacity", nodes),
        Report::Waste => (
            "Waste",
            &["at-zero", "Service at-zero matches no pod; /zero"],
        ),
        Report::Versions => ("Versions", nodes),
        Report::Certificates => (
            "Certificates",
            &[
                "csr-kubelet",
                "shop-tls",
                "cluster CA",
                "client certificate",
            ],
        ),
    }
}

fn names<'a>(all: impl Iterator<Item = &'a String>) -> Vec<(usize, String)> {
    all.cloned().enumerate().collect()
}

// What is wrong in any view of a cluster with these pods.
fn wrong_with(pods: &[Pod]) -> Vec<String> {
    let mut app = cluster(pods, &jobs(), &events());
    let wrong = Vec::new();
    let mut watcher = Watcher { pods, wrong };
    every_view(&mut app, &mut answer, &mut |app| watcher.visit(app));
    watcher.wrong
}

#[test]
fn no_normal_state_has_a_red_mark() {
    let wrong = wrong_with(&pods());
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// Else the test above could pass without looking.
#[test]
fn a_crash_among_the_normal_states_is_seen_red() {
    let mut pods = pods();
    pods.push(like("pods/crash", json!({})));
    let wrong = wrong_with(&pods);
    for view in ["Overview", "Pods", "popup of Pods", "Problems", "describe"] {
        let red = |w: &String| w.starts_with(&format!("{view} · ")) && w.contains('│');
        assert!(wrong.iter().any(red), "{view}: {wrong:#?}");
    }
}

// The pods that failed stay behind, and Pods shows them red: they did fail. Nothing is left to do.
#[test]
fn what_a_job_or_a_replaced_pod_left_behind_needs_no_attention() {
    let job = &jobs()[0];
    let tried = json!({"metadata": {"name": "first-try", "uid": "first-try", "namespace": "lab",
            "ownerReferences": [{"apiVersion": "batch/v1", "kind": "Job", "controller": true,
                "name": "migrate", "uid": job.metadata.uid}]},
        "status": {"phase": "Failed", "containerStatuses": [{"name": "migrate", "ready": false,
            "restartCount": 0, "image": "", "imageID": "",
            "state": {"terminated": {"exitCode": 1, "reason": "Error",
                "startedAt": "2026-12-16T21:50:16Z", "finishedAt": "2026-12-16T21:50:17Z"}}}]}});
    // Its node wrote the start, with a clock that is `ahead` of the one that dates the replacement.
    let rejected = |name: &str, start: &str| {
        like(
            "pods/web",
            json!({"metadata": {"name": name, "uid": name,
                "creationTimestamp": "2026-12-14T19:26:50Z"},
            "status": {"phase": "Failed", "reason": "OutOfcpu", "conditions": null,
                "containerStatuses": null, "startTime": start,
                "message": "Pod was rejected: Node didn't have enough resource: cpu"}}),
        )
    };
    let mut pods = pods();
    pods.push(like("pods/migrate", tried));
    pods.push(rejected("rejected", "2026-12-14T19:26:50Z"));
    pods.push(rejected("rejected-clock-ahead", "2026-12-14T19:26:59Z"));
    let mut app = cluster(&pods, &jobs(), &events());
    for tab in ['1', '4'] {
        press(&mut app, tab);
        answer(&mut app);
        let text = red_rows(&app).1;
        assert_eq!(app.problems.findings, vec![], "{text}");
        assert!(text.contains("✓ Nothing needs attention"), "{text}");
    }
}
