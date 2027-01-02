# Project

## Goal
k8rs is a single-binary Rust terminal UI (ratatui) for Kubernetes. It shows the
state of a cluster at a glance, in plain language. For every view it also shows
the equivalent `kubectl` command, so the user learns the CLI while using it.
It is for people who run clusters and for beginners who don't know `kubectl` by heart yet.

## v1 scope
v1 is **read-only**: it shows the cluster and changes nothing.
- Cluster overview: works when the Overview tab shows the context name, Kubernetes
  version, node count (ready/total), pod count by phase, and cluster creation date.
- Certificates: works when the Overview tab shows the days left on the kubeconfig's
  cluster CA and client certificate, in green, yellow or red.
- Nodes: works when the Nodes tab lists every node with the same columns
  `kubectl get nodes -o wide` shows, and Enter opens a detail popup.
- Pods: works when the Pods tab lists pods (all namespaces or one), with the same
  columns `kubectl get pods -A` shows, coloured by status, filterable with `/`.
- Teaching: works when the footer always shows the `kubectl` command that
  produces the same data.

## v2 read scope
These views only read; writes are under "v2 write scope". Metrics stay out: Capacity uses requests only.
- Problems: works when the Problems tab lists every pod and node the rules flag, each with a
  plain-language reason and the kubectl command to look closer, and lists nothing healthy.
- Read depth: works when logs (follow, previous, container, time stamps, a time window, all
  containers of a pod), describe with events, and YAML open from a selected object, and the Deployments, StatefulSets, DaemonSets and Services views in the
  Resources tab match `kubectl get <kind> -A`.
- More kinds: works when the Resources tab lists Jobs, CronJobs, Events, HorizontalPodAutoscalers,
  PersistentVolumeClaims, PersistentVolumes, StorageClasses, Ingresses, IngressClasses,
  NetworkPolicies, ConfigMaps (values hidden until revealed), ServiceAccounts, Roles, RoleBindings,
  ClusterRoles, ClusterRoleBindings, GatewayClasses, Gateways and HTTPRoutes with the rows
  `kubectl get <kind> -A` prints; a pod's describe lists the NetworkPolicies that select it; a
  failed Job and an HPA that cannot scale show in the Problems tab; and a cluster without Gateway
  API shows "not installed", not an error.
- Context: works when switching context or namespace restarts the views without restarting k8rs.
- Several kubeconfigs: works when a file added by its path in the context picker is still there after a
  restart, `x` switches between the contexts of all files, each connection uses only its own file, and
  the `$` line reaches the same cluster when pasted.
- Find kubeconfigs: works when plain `k8rs` lists the contexts of the kubeconfig files in `~/.kube` and
  opens that list when there is no current context; `--cluster <path>` adds a file or a directory and it
  is still there after a restart; `--cluster <name>` opens a context of any of these files; no login
  program of a found file runs before the user was asked; and `--cluster-list` prints all contexts
  without a network call.
- Analysis: works when Drain safety, Capacity, Waste, Versions and Certificates each show a table
  that matches the kubectl command on the `$` line.
- Find and move around: works when `/` searches an open log, describe or YAML view and never
  matches a hidden value; `/` filters Pods, Nodes and Resources by name or label; a workload,
  Service, node or ServiceAccount opens its pods and `Esc` comes back; Pods sort by restarts or
  age; describe of a ConfigMap and a claim names the pods that use it; and `:` opens a kind by its
  name; `C` sends the `$` command and `Y` the name of the selected object to the terminal's
  clipboard, never a revealed value.

## v2 write scope
Decisions 014 and 023. Every write asks first and is recorded in the audit log.
- Workloads: works when restart, scale, rollout undo and edit change the selected workload, and
  the change shows in kubectl.
- Pods: works when delete, exec and port-forward act on the selected pod.
- Nodes: works when cordon, uncordon and drain act on the selected node, and a drain that
  cannot finish says why.
- CronJobs: works when suspend and resume change `spec.suspend` of the selected CronJob, and run now
  creates one Job that belongs to it; both show in kubectl.
- Certificates: works when a pending CSR can be approved from the Certificates report.
- Safety: works when `--read-only` leaves no way to write, and a marked context starts with
  writes off.

## Out of v1 (deliberately not done)
- Secret view, a generic CRD browser, ResourceQuota/LimitRange, webhooks, ReplicaSets, control-plane
  health, and permission checks (SelfSubjectAccessReview and SelfSubjectRulesReview are create
  calls): not planned.
- Metrics (CPU/memory usage): needs metrics-server; later.
- API server serving-certificate expiry: needs its own TLS handshake; later.
- Several clusters side by side, a `--kubeconfig` flag (`--cluster <path>` of decision 034 remembers the
  path instead), and a file browser for kubeconfig files (decision 026): not planned.

## Components
| Component | Role | Stack |
|---|---|---|
| k8rs binary | TUI + cluster client | Rust, ratatui, crossterm, kube, k8s-openapi, tokio |
| test cluster | local cluster for manual runs | kind, one node, on this machine |

## Decisions
Kept under `docs/decisions/`. Current list:
- 001-stack.md — Rust + ratatui/crossterm for the UI, kube-rs for the cluster (accepted 2026-12-13)
- 002-dependency-policy.md — `deny.toml`: minimal license allowlist, crates.io only (accepted 2026-12-13)
- 003-tls-licenses.md — allow ISC, BSD-3-Clause and CDLA-Permissive-2.0 for kube's TLS stack (accepted 2026-12-13)
- 004-kube-runtime.md — kube `runtime` feature + `futures` for watching nodes and pods (accepted 2026-12-14)
- 005-saved-theme.md — `--theme` is remembered in `~/.config/k8rs/theme` (accepted 2026-12-17)
- 006-gateway-api-seed.md — `seed-extra` fetches the pinned Gateway API YAML for `kind-k8rs` only (accepted 2026-12-17)
- 007-read-depth-deps.md — `futures` (already direct) and `serde-saphyr` 2.2.0 for the log and YAML views (accepted 2026-12-17)
- 008-listing-kinds.md — typed rows for the other kinds, the existing `watch_kind`; `DynamicObject` for Gateway API (accepted 2026-12-19)
- 009-signals.md — tokio `signal` feature (no new package); SIGTERM and SIGHUP end the app through the normal restore path (accepted 2026-12-19)
- 010-dead-code-with-a-todo-box.md — `#[allow(dead_code)]` stays only under a `// TODO` that names an open box (accepted 2026-12-20)
- 011-watch-restart.md — a watch starts over with a LIST only when its reconnect fails; tokio `time` feature, no new package (accepted 2026-12-24)
- 012-relist-on-request.md — `r` asks for a new LIST beside the running watch after an unreadable object (accepted 2026-12-25)
- 013-relist-on-every-list.md — the same for the Resources table and the Analysis lists (accepted 2026-12-25)
- 014-write-operations.md — which writes, their guards, on by default with `--read-only`, marked contexts, audit log, keys (accepted 2026-12-25)
- 015-name-clashes.md — writes are off in a context that two kubeconfig files define differently (accepted 2026-12-25)
- 016-audit-before-and-after.md — a write leaves an audit line before and after the call (accepted 2026-12-26)
- 017-rust-1-101.md — Rust stable 1.101; supersedes 001 for the Rust version only (accepted 2026-12-26)
- 018-stop-the-key-reader.md — `signal-hook` as a direct dependency, to wake the key reader before the terminal is handed over (accepted 2026-12-28)
- 019-kube-ws.md — kube `ws` and tokio `net`, `io-util`, `io-std` for exec and port-forward (accepted 2026-12-13)
- 020-login-program.md — a login program of the kubeconfig runs behind k8rs: the terminal only at start, 60 s at most after it (accepted 2026-12-29)
- 021-edit.md — edit: a hand-written line diff, a private temp directory, real values in the editor file, workloads only (accepted 2026-12-29)
- 022-editor-terminal.md — `stty`, `ps` and a SIGINT handler around the editor, no new package (by recommendation 2026-12-29, user to review)
- 023-cronjob-writes.md — suspend, resume and run now for a CronJob, keys `z` and `h`; adds to 014 (accepted 2026-12-29)
- 024-clipboard.md — copy with OSC 52, `crossterm` 0.29 as a direct dependency with `osc52`; keys `C` and `Y` (accepted 2026-12-29)
- 025-quiet-log.md — a followed log that is quiet for 295 s is opened again from its newest line; adds to 011 (accepted 2026-12-29)
- 026-several-kubeconfigs.md — kubeconfig files added by path in the context picker, each read alone, protected until opened by name; adds to 014 and 015 (accepted 2026-12-30)
- 027-token-files-in-the-question.md — the question before a kubeconfig file is added names its `tokenFile`s too; adds to 026 (by recommendation 2026-12-31, user to review)
- 028-runs-in-vain.md — a login program is stopped after 5 failures that each ran it; a list that fails waits longer each time; adds to 011 and 020 (by recommendation 2026-12-31, user to review)
- 029-question-read-to-its-end.md — the question before a kubeconfig file is added names everything and is added only once all of it was on the screen; supersedes the limit of 5 names in 027 (by recommendation 2026-12-31, user to review)
- 030-second-event-watch.md — a second watch that is always on, `reason=FailedCreate`, so that a workload whose pods are refused has a row in Problems (by recommendation 2026-12-31, user to review)
- 031-drain-waits-for-a-budget.md — a drain waits up to 5 minutes for a full budget and tries again at most 3 times; supersedes one sentence of 014 (by recommendation 2026-12-31, user to review)
- 032-check-asks-this-cluster.md — a `Check it yourself` line names the kubeconfig and the context when the `$` line does; adds to 026 and supersedes one sentence of it (left to Claude, 2026-12-31)
- 033-ready-binary.md — GitHub Actions adds a static Linux x86_64 binary to each release; adds to 001 (accepted 2027-01-01)
- 034-find-kubeconfigs.md — k8rs lists the kubeconfig files in `~/.kube` and in added directories, and asks before a login program of one runs; `--cluster` and `--cluster-list`; adds to 014, 020, 026, 027 and 029, supersedes sentences of 026 (accepted 2027-01-02)

## Source material
`tmp/reference/` holds notes from an earlier attempt (requirements, prior art from
k9s's issue tracker, rule set). Read when a box needs it; it is not a plan.
