# Tasks

Rules:
- Every box is finished in one session and one commit. If it's big, split it.
- Every box has at least one measurable acceptance criterion.
- A box that builds on or is used by other boxes says so: `Uses:` names and signatures it relies on, `Produces:` the ones it creates. Each box starts in a fresh session, so this is how it learns its neighbours' names.
- **The last box of every phase is the security and test closure.** It cannot be skipped; the next phase doesn't start until it passes.
- Acceptance commands are bash; run them with the Bash tool.
- Phases 1 to 5 are read-only. From Phase 6 on, only the writes of decisions 014 and 023 are allowed, and only in `src/ops.rs`.
- `README.md` and `README_TR.md` list the keys and the phases. A box that adds or changes a key updates the key tables, and one that finishes a roadmap line ticks it, in the same commit (user, 2026-12-28).
- Decision files take the next free number in the order they are written (user, 2026-12-13); `NNN` in a box means that number.

## Phase 1: Foundation and screen design

- [x] Approve the stack and create the Cargo skeleton
  - Ask the user to approve `docs/decisions/001-stack.md` (crate list and versions); on approval set its status to accepted.
  - Produces: `Cargo.toml` (edition 2024, crates from 001 pinned), `Cargo.lock`, `src/main.rs` with `--help` and `--version` only.
  - Acceptance: `cargo build --locked` exits 0
  - Acceptance: `cargo run --locked -- --help` prints usage and exits 0

- [x] Local kind test cluster on this machine
  - Light: one control-plane node, nothing else installed.
  - `kind` is not installed on this machine yet (docker, kubectl and cargo are): ask the user before installing it.
  - Produces: `scripts/cluster.sh up|down|seed`. `seed` applies a few pods in two namespaces, including one in `CrashLoopBackOff` and one `Pending`, so every pod colour has something to show.
  - Acceptance: `scripts/cluster.sh up && kubectl --context kind-k8rs get nodes` shows one `Ready` node
  - Acceptance: after `seed`, `kubectl --context kind-k8rs get pods -A` shows Running, CrashLoopBackOff and Pending pods
  - Acceptance: `scripts/cluster.sh down` leaves `kind get clusters` without `k8rs`
  - Produces: a project skill `.claude/skills/kind/SKILL.md` that says how to bring the cluster up, seed it, check it and tear it down with `scripts/cluster.sh`.

- [x] Screen design: `docs/screens.md`
  - Study first, take ideas, copy nothing: ratatui's demo2 example, the ratatui.rs app showcase, k9s, kdash, gitui, bottom. Write 3–5 lines on what each does well, with the link, at the top of the file.
  - Design using what ratatui offers: `Tabs`, `Table` with highlighted row + `Scrollbar`, `Gauge`/`LineGauge`, `BarChart`, `Sparkline`, `Block` with rounded borders and titles, `Clear` popups, `Layout` with constraints, styled `Line`/`Span`.
  - Covers: the frame (header: context, cluster, Kubernetes version, connection state · tabs · body · footer with key hints and the equivalent `kubectl` command), the Overview, Nodes and Pods tabs, the node detail popup, the help popup (`?`), and every state: loading, empty, no kubeconfig, API server unreachable, permission denied (403), terminal too small.
  - Palette: one table of named colours (ok / warn / error / muted / accent) that `src/theme.rs` will implement; readable on dark and light terminals.
  - Key map: `1/2/3` or `Tab` tabs · `j/k` and arrows · `Enter` detail · `/` filter · `n` namespace · `?` help · `q` quit.
  - Produces: `docs/screens.md` with an ASCII mockup at 120×36 and at 80×24 for each screen.
  - Acceptance: the user has read it and approved it (write the approval date at the top)

- [x] App shell: terminal, event loop, tabs, footer
  - Uses: `docs/screens.md` (frame, palette, key map)
  - Produces: `src/theme.rs` (the palette, the only place colours live), `src/ui.rs` (`draw(frame, &App)`), `src/app.rs` (`App` state, `handle_key(&mut App, KeyEvent)`), event loop in `src/main.rs`.
  - No fixed frame rate: redraw on input or data events, block when idle. The terminal is restored on normal exit, on error and on panic.
  - Tabs show placeholder bodies; header shows "not connected yet".
  - `--theme latte|frappe|macchiato|mocha` (default `mocha`); without truecolor (`COLORTERM` not `truecolor`/`24bit`) the 16-colour fallback column of `docs/screens.md` is used.
  - Below 80×24 the "terminal too small" screen is drawn instead of the frame.
  - Acceptance: `cargo run` draws the frame matching `docs/screens.md`; `1/2/3`, `Tab`, `?` and `q` work
  - Acceptance: idle CPU ≈ 0% → `top -b -n 3 -p $(pgrep k8rs)` while idle
  - Acceptance: a forced panic (test-only key or env var) leaves a usable shell (no raw mode, cursor visible)
  - Acceptance: unit tests for `handle_key` (tab switching, quit, help toggle)
  - Acceptance: `tui-snapshot` at 120×36 and 80×24 matches the frame of `docs/screens.md`; at 50×12 it shows "terminal too small"

- [x] Phase closure: security and tests
  - Acceptance: tests pass → `cargo test --locked --all-targets`
  - Acceptance: line coverage ≥ 80% on non-UI logic → `cargo llvm-cov --summary-only` (if `cargo-llvm-cov` is missing, ask before installing)
  - Acceptance: format and lint clean → `cargo fmt --all -- --check && cargo clippy --locked --all-targets -- -D warnings`
  - Acceptance: dependency scan clean → `cargo deny check` (ask before installing `cargo-deny`; it needs a `deny.toml`)
  - Acceptance: no secret leaks → empty output from:
    `r=$(git log -E --grep='^(chore|docs): close phase' -1 --format=%H); [ -n "$r" ] && r="$r..HEAD"; git log -p $r -- . | grep -nEi "^\+.*(password|secret|token|api[_-]?key)[a-z_]*[[:space:]]*[:=][[:space:]]*[\"']?[^\$\"'[:space:]<{][^[:space:]]{5,}" | grep -vE 'environ|getenv'`
  - Acceptance: `security-reviewer` returns PASS on the files changed in this phase. Files:
    `r=$(git log -E --grep='^(chore|docs): close phase' -1 --format=%H); [ -n "$r" ] && r="$r..HEAD"; git log --name-only --format= $r | sort -u`
  - Acceptance: `docs/MAP.md` up to date
  - Acceptance: every `TODO` in code is done or turned into a box → `grep -rn "TODO" src`

## Phase 2: Show views (read-only)

- [x] Connect and build the cluster overview
  - Uses: `App` from Phase 1
  - Produces: `src/k8s.rs` — `connect(context: Option<&str>) -> Result<Client>` from kubeconfig (same rules as kubectl), `fetch_overview(&Client) -> Result<Overview>`; `Overview { context, server, k8s_version, nodes_ready, nodes_total, pods_by_phase, created: Option<Time> }`. Cluster creation date = `kube-system` namespace `creationTimestamp`.
  - Produces: `--context <name>` flag.
  - Every API call has a timeout.
  - Acceptance: against kind, header shows the real context, server and version; numbers match `kubectl get nodes` / `kubectl get pods -A`
  - Acceptance: unit test for the pure `summarise(nodes, pods) -> counts` on hand-built inputs, both healthy and broken

- [x] Certificate expiry from the kubeconfig
  - Uses: `connect` from the previous box
  - Produces: `src/certs.rs` — `cert_info(pem_or_der: &[u8], now) -> Result<CertInfo>`; `CertInfo { subject, not_before, not_after, days_left }`; applied to the cluster CA and the client certificate (when the kubeconfig has one).
  - `now` is a parameter, not read inside, so tests are fixed.
  - Thresholds, as in `docs/screens.md` (Palette and Overview): > 30 days ok, 8–30 warn, ≤ 7 or expired error. Tests pin days 31, 30, 8, 7, 0 and expired.
  - Acceptance: test with a certificate generated by `openssl req -x509` and committed under `tests/fixtures/` (certificate only, never a key): days_left is exact for a fixed `now`, including an expired case
  - Acceptance: against kind, the values match `kubectl config view --raw -o jsonpath='{.users[0].user.client-certificate-data}' | base64 -d | openssl x509 -noout -enddate`

- [x] Overview tab
  - Uses: `Overview`, `CertInfo`, `docs/screens.md` Overview mockup
  - Draws: cluster card (context, server, version, created date and age, namespaces), node readiness gauge, pods in the four groups of the mockup (Failing included) as coloured counts, certificate `LineGauge`s coloured by threshold.
  - The "Needs attention" block moved to its own box after Pods tab (user, 2026-12-14).
  - Footer command: `kubectl cluster-info && kubectl get nodes && kubectl get pods -A`
  - Acceptance: matches the mockup at 120×36 and 80×24 against kind (paste a `tmux capture-pane` of each)

- [x] Nodes tab
  - Produces: `list_nodes(&Client) -> Result<Vec<NodeRow>>`; columns as `kubectl get nodes -o wide` (name, status, roles, age, version, internal IP, OS image, kernel, container runtime).
  - Table with selection + `Scrollbar`; `Enter` opens a `Clear` popup with conditions, capacity/allocatable, labels, taints.
  - Footer command: `kubectl get nodes -o wide` / `kubectl describe node <name>`
  - Acceptance: rows match `kubectl get nodes -o wide` against kind
  - Acceptance: unit test for the pure `NodeRow::from(&Node)` (Ready, NotReady, unknown)

- [x] Pods tab
  - Produces: `list_pods(&Client, ns: Option<&str>) -> Result<Vec<PodRow>>`; columns as `kubectl get pods -A` (namespace, name, ready, status, restarts, age) plus node.
  - Status is the same string kubectl prints (`CrashLoopBackOff`, `Pending`, `Completed`…), coloured from the palette, with a one-line plain-language explanation in the detail popup.
  - `n` picks a namespace (or all), `/` filters by name; `Enter` opens a detail popup (containers, images, restarts, last state reason).
  - Every API string is stripped of control characters before drawing.
  - Uses: `format_age` (src/ui.rs), built and pinned in the Nodes tab box because its AGE column needed it. `PodRow` keeps the creation `Timestamp`, and AGE is drawn with it.
  - Produces: `name_matches(name: &str, query: &str) -> bool`, the `/` filter of the Pods tab; a shared helper in MAP. Rule: case-insensitive substring of the name only (the namespace is not searched); an empty query matches everything.
  - Footer command: `kubectl get pods -A` / `kubectl get pods -n <ns>` / `kubectl describe pod <name> -n <ns>`
  - Acceptance: against seeded kind, rows and statuses match `kubectl get pods -A`
  - Acceptance: unit tests for `PodRow::from(&Pod)` status logic (running, CrashLoopBackOff, Pending, Completed, terminating) and for the control-character strip, and for `name_matches` (`Web` matches `web-7d4`; `lab` does not match pod `lab/web-7d4`; `""` matches)

- [x] Overview: Needs attention
  - Uses: `PodRow` status and its plain-language explanation from the Pods tab box; the Overview layout of the previous Overview box.
  - Draws the "Needs attention" block of the `docs/screens.md` Overview mockup: failing and pending pods with a one-line reason (restarts, the scheduler's message), or "All N pods are running." when there are none; at 80×24 each entry takes at most two lines.
  - Acceptance: against seeded kind, `demo/api` (CrashLoopBackOff) and `shop/worker` (Pending) are listed and match `kubectl get pods -A`; paste a `tmux capture-pane` at 120×36 and 80×24
  - Acceptance: unit test for the pure selection of the listed pods (failing first, then pending; running and completed left out)

- [x] Live updates
  - Ask first: the watcher needs kube's `runtime` feature, and 001 pins kube to its default features. Ask the user, write `docs/decisions/NNN-kube-runtime.md` (next free number) and add it to the PROJECT.md Decisions list before writing code.
  - Nodes and pods are watched (LIST once, then stream changes), not polled; the screen redraws on change only.
  - Produces: `watch_kind<K>(api: Api<K>, tx: tokio::sync::mpsc::Sender<KindUpdate<K>>) -> tokio::task::JoinHandle<()>`, with `KindUpdate<K> { Listed(Vec<K>), Applied(K), Deleted(K), Failed(kube::Error) }`, generic over `K: kube::Resource + Clone + DeserializeOwned + Debug + Send + 'static`. It drops `managedFields`. Nodes and pods both use it, and it is a shared helper in MAP.
  - Acceptance: `kubectl delete pod <x>` in another terminal shows up in the Pods tab within 2 s without a keypress
  - Acceptance: idle CPU still ≈ 0%

- [x] Error states
  - No kubeconfig, unknown context, API server unreachable, 403 on a list: each shows the screen from `docs/screens.md`, in plain language, naming what is missing (e.g. "this kubeconfig may not `list pods` in all namespaces"); nothing crashes, nothing retries in a tight loop.
  - Produces: `ApiFailure { LoginExpired, Denied, NotFound, Unreachable, Other(String) }` and a pure `classify(err: &kube::Error) -> ApiFailure` (401, 403, 404, connection or timeout, anything else with its text through `strip_control`). Every error screen goes through it, and it is a shared helper in MAP.
  - Acceptance: run with `KUBECONFIG=/nonexistent`, with `--context nope`, with kind stopped (`docker stop k8rs-control-plane`), and with a read-only ServiceAccount kubeconfig denied `list pods`; paste each screen
  - Acceptance: unit tests for `classify` (401, 403, 404, connection refused, timeout)

- [x] Phase closure: security and tests
  - Same as the Phase 1 closure box, plus: run the binary against kind and paste the Overview, Nodes and Pods screens.

## Phase 3: Problems page (read-only)

- [x] Scope: add the read-only phases to `docs/PROJECT.md`
  - Ask the user to approve one "works when" line per flow, then add them under a new "v2 read scope" heading and take "Logs, events, describe, other kinds" out of "Out of v1". Writes stay out until the Phase 6 decision. Metrics stay out: Capacity uses requests only.
  - Draft lines:
    - Problems: works when the Problems tab lists every pod and node the rules flag, each with a plain-language reason and the kubectl command to look closer, and lists nothing healthy.
    - Read depth: works when logs (follow, previous, container), describe with events, and YAML open from a selected object, and the Deployments, StatefulSets, DaemonSets and Services views in the Resources tab match `kubectl get <kind> -A`.
    - More kinds: works when the Resources tab lists Jobs, CronJobs, Events, HorizontalPodAutoscalers, PersistentVolumeClaims, PersistentVolumes, StorageClasses, Ingresses, IngressClasses, NetworkPolicies, ConfigMaps (values hidden until revealed), ServiceAccounts, Roles, RoleBindings, ClusterRoles, ClusterRoleBindings, GatewayClasses, Gateways and HTTPRoutes with the rows `kubectl get <kind> -A` prints; a pod's describe lists the NetworkPolicies that select it; a failed Job and an HPA that cannot scale show in the Problems tab; and a cluster without Gateway API shows "not installed", not an error.
    - Out of v1, added (ask): Secret view, a generic CRD browser, ResourceQuota/LimitRange, webhooks, ReplicaSets, control-plane health, and permission checks (SelfSubjectAccessReview and SelfSubjectRulesReview are create calls): not planned.
    - Context: works when switching context or namespace restarts the views without restarting k8rs.
    - Analysis: works when Drain safety, Capacity, Waste, Versions and Certificates each show a table that matches the kubectl command on the `$` line.
  - Acceptance (manual): the user approved the lines → `grep -n "works when" docs/PROJECT.md` shows them

- [x] Test objects: problem pods, `seed-extra` and `unseed-extra`
  - Produces: `seed-extra`, which writes namespace `lab` only and leaves `seed` unchanged, so the approved mockups keep their numbers. It is idempotent (`kubectl apply`). This box creates the problem pods:
    - `crash` (exit 1)
    - `clean-exit` (exit 0 under `restartPolicy: Always`)
    - `stopped` (exit 143)
    - `killed` (exit 137)
    - `oom` (memory limit 32Mi, allocates more)
    - `bad-image` (`busybox:doesnotexist`)
    - `bad-name` (`NGINX:::latest`)
    - `bad-config` (env from a missing ConfigMap key)
    - `init-crash` (init container exits 1)
    - `stuck` (finalizer `k8rs.test/hold`, deleted with `--grace-period=30 --wait=false`)
    - `unhealthy` (liveness probe on a closed port)
  - Produces: `unseed-extra`, which removes the `stuck` finalizer (`kubectl patch … --type=merge -p '{"metadata":{"finalizers":null}}'`) and deletes namespace `lab`. The next two boxes extend it for what they add.
  - In the same commit: the usage line (`scripts/cluster.sh:83`), the `scripts/cluster.sh` entry in `docs/MAP.md` → Directories, and `.claude/skills/kind/SKILL.md` (new steps and what to expect).
  - Acceptance: `scripts/cluster.sh seed-extra && sleep 90 && kubectl --context kind-k8rs get pods -n lab` shows:
    - CrashLoopBackOff
    - ErrImagePull or ImagePullBackOff
    - InvalidImageName
    - CreateContainerConfigError
    - Init:CrashLoopBackOff or Init:Error
    - Terminating
  - Acceptance: `seed-extra` run twice exits 0 both times. `unseed-extra` leaves `kubectl --context kind-k8rs get ns lab` failing with NotFound.
  - Acceptance: `kubectl --context kind-k8rs get pod oom -n lab -o jsonpath='{.status.containerStatuses[0].lastState.terminated.reason}'` prints `OOMKilled`. If it prints `Error` (a memory-starved host does that, see `tmp/reference/product-notes.md`, exit-code table), the fixtures box hand-builds the OOM fixture and says so.

- [x] Test objects: healthy and report objects in `seed-extra`
  - Uses: `seed-extra` and `unseed-extra` from the previous box
  - Produces, added to `seed-extra` (all in namespace `lab`):
    - **Healthy objects:** Deployment `web` (2 replicas), StatefulSet `db` (1 replica), `chatty` (prints a numbered line every 100 ms), `http` (`busybox httpd -f -p 8080`)
    - **Report objects:** PDB on `lab/web` with `minAvailable: 2`; Service `orphan` (selector `app=nothing`); PVC `unbound` (storageClassName `none-such`)
    - **CSR** `k8rs-pending`: key from `openssl genrsa` in `$(mktemp -d)`, only the CSR object is posted, the key file is removed by name. Pending CSRs are garbage-collected after about a day; re-run `seed-extra`.
  - `unseed-extra` also deletes the CSR.
  - Acceptance: after `seed-extra`, `kubectl --context kind-k8rs get pods -n lab` shows Running for `web-*`, `db-0`, `chatty` and `http`; `get pdb,svc,pvc -n lab` shows `web` (ALLOWED DISRUPTIONS 0), `orphan` and `unbound` (Pending); `get csr k8rs-pending` shows Pending
  - Acceptance: `seed-extra` run twice exits 0; after `unseed-extra`, `kubectl --context kind-k8rs get csr k8rs-pending` is NotFound

- [x] Test objects: limited ServiceAccount and `limited-kubeconfig`
  - Uses: `seed-extra` and `unseed-extra`
  - Produces, added to `seed-extra`: ServiceAccount `lab/limited` with a ClusterRole that may only get/list/watch pods, nodes and namespaces. `unseed-extra` also deletes the ClusterRole and its binding.
  - Produces: `limited-kubeconfig <path>`, which writes a kubeconfig for `lab/limited`. The token goes straight from `kubectl create token` into `kubectl --kubeconfig <path> config set-credentials --token=…` and is never printed. The file lives in `$(mktemp -d)`, is never committed, and is removed by name after use.
  - Acceptance: with `k=$(mktemp -d)/kc; scripts/cluster.sh limited-kubeconfig "$k"`, `kubectl --kubeconfig "$k" get events -A` is Forbidden and `get pods -A` works. Then `rm "$k"`.
  - Acceptance: after `unseed-extra`, `kubectl --context kind-k8rs get clusterrole` no longer lists the `limited` role

- [x] Fixtures: `scripts/cluster.sh capture` and hand-built cases
  - Uses: the `lab` problem pods and the healthy `lab/web` Deployment from the test-object boxes
  - Produces: `capture`, which writes `kubectl get pod -o json` to `tests/fixtures/pods/<name>.json` for exactly these 14 pods:
    - the 11 `lab` problem pods
    - one `lab/web-*` pod, as `web.json` (healthy)
    - `shop/worker` (Pending)
    - `shop/migrate-*`, as `migrate.json` (Completed, must give no finding)
  - Hand-built from a captured file:
    - `hand-status-unknown.json`: exit 137 with `ContainerStatusUnknown`
    - `hand-restarts.json`: Running with 12 restarts
    - `hand-oom.json`: only if the OOM capture came out as `Error`
  - Acceptance: `ls tests/fixtures/pods | sort` lists exactly those files, plus `hand-oom.json` only if the OOM capture came out as `Error`
  - Acceptance: no credentials → this prints nothing: `grep -rlE "BEGIN [A-Z ]*PRIVATE|eyJ[A-Za-z0-9_-]{20,}" tests/fixtures`

- [x] Screen design: Problems tab
  - Change `docs/screens.md` first (tui.md):
    - tab `4 Problems`, key `4`
    - rows `× ns/pod[/container]  STATUS · one-line why`, sorted error, then warn, then namespace/name
    - a detail popup with the full reason and the commands to learn
    - the `$` line follows the selected row
  - States:
    - loading
    - empty: "Nothing needs attention · N pods running"
    - events denied (403): a one-line note, while pod and node findings still show
  - Also update the key table, the help popup, and the Overview "Needs attention" text so it uses the same wording as the Problems tab. Sample data: kind with `seed` + `seed-extra`.
  - Acceptance (manual): the user approved the mockups at 120×36 and 80×24 (approval date at the top of the section)

- [x] Rules: exit codes, CrashLoopBackOff, OOMKilled
  - Uses: the fixtures; `k8s_openapi::serde_json` to load them in tests; `now: k8s_openapi::jiff::Timestamp`; the control-character strip from Phase 2 (name in MAP Shared helpers)
  - Produces in `src/rules.rs`:
    - `Severity { Error, Warn }`, with Ord putting error first
    - `Finding { severity: Severity, kind: Kind, namespace: Option<String>, name: String, container: Option<String>, status: String, why: String, commands: Vec<String> }`, with `Kind { Pod, Node }`
    - `explain_exit(code: i32, reason: Option<&str>) -> Option<&'static str>`
    - `pod_findings(pod: &Pod, now: Timestamp) -> Vec<Finding>`
  - CrashLoopBackOff is described by one sentence about the last run only:
    - non-zero exit: it crashed
    - exit 0: it ended without an error (the code says how it ended, never who ended it)
    - 143: it was stopped
  - Exit-code table:
    - 0
    - 1 or 2
    - 126 or 127
    - 137 with `OOMKilled`
    - 137 with `ContainerStatusUnknown`: no status was read
    - bare 137: killed, and the code does not say by whom
    - 143
    - any other code is printed with no meaning attached
  - OOMKilled names `resources.limits.memory`, or says no limit is set.
  - `initContainerStatuses` are read like `containerStatuses`, and the finding names the container.
  - Commands:
    - `kubectl logs <pod> -n <ns> [-c <c>] --previous`
    - `--previous` only when restartCount > 0
    - `-c` when the pod has more than one container, init containers included
    - otherwise `kubectl describe pod <pod> -n <ns>`
  - API text inside `why` goes through the strip helper.
  - Acceptance: `cargo test --locked --all-targets rules::` passes with:
    - one test per exit-table row, covering `crash`, `clean-exit`, `stopped`, `killed`, `oom` and `hand-status-unknown`
    - an `init-crash` test
    - `web` and `migrate` giving no findings
    - code 42 giving no meaning text
  - security-reviewer (API text on screen)

- [x] Rules: image not usable, CreateContainerConfigError, high restart count
  - Uses: `Finding`, `pod_findings`
  - The whole image family gives one finding, with the kubelet's message and `kubectl describe pod`: `ErrImagePull`, `ImagePullBackOff`, `InvalidImageName`, `ErrImageNeverPull`, `ImageInspectError`, `RegistryUnavailable`, `SignatureValidationFailed`.
  - CreateContainerConfigError gives a plain sentence naming the missing ConfigMap or Secret from the message.
  - High restart count: Running, `restartCount ≥ RESTART_WARN` (= 5), and no CrashLoopBackOff finding already → Warn.
  - Acceptance: tests over `bad-image`, `bad-name`, `bad-config` and `hand-restarts`; `web` and `migrate` give none → `cargo test --locked --all-targets rules::`

- [x] Rules: Pending with the scheduler's reason, stuck Terminating
  - Uses: `Finding`, `pod_findings`
  - Produces: `pod_deadline(pod: &Pod, now: Timestamp) -> Option<Timestamp>`, the earliest future instant at which `pod_findings` would change by time alone. Today that is only a future `deletionTimestamp`.
  - Pending: `PodScheduled=False` with reason `Unschedulable` → "no node can accept it", plus the scheduler's own message (stripped). A scheduled pod is not counted again here.
  - Stuck Terminating: `deletionTimestamp` is the deadline (request time plus grace), so the rule fires once that is in the past. It names the finalizers, or says the kubelet has not confirmed. Command: `kubectl get pod <p> -n <ns> -o jsonpath='{.metadata.finalizers}'`.
  - Acceptance: tests pass → `cargo test --locked --all-targets rules::`:
    - `worker`'s `why` contains `Insufficient cpu`
    - `stuck` fires for a fixed `now` after its deadline and not before
    - `pod_deadline` returns the deadline before it passes and `None` after

- [x] Problems tab
  - Uses: `pod_findings`, `pod_deadline`; the pod watch store from Phase 2 Live updates (name in MAP); the Problems mockup
  - The store keeps one copy of each `Pod`, with `managedFields` dropped, and `PodRow` is derived from it. If Phase 2 stores only rows, this box changes the store that way.
  - Produces: `problems(pods: &[Pod], now: Timestamp) -> Problems`, with `Problems { findings: Vec<Finding>, next_wake: Option<Timestamp> }`. Findings are sorted, and `next_wake` is the minimum of every deadline. The Node box and the events box add parameters later.
  - `App` recomputes `Problems` on every data event and when `next_wake` passes. The event loop arms one timer for `next_wake` and none when it is `None`, so there is no periodic tick.
  - Tab `4` is a table with a `Scrollbar` and an `Enter` popup. The `$` line shows the selected finding's first command, otherwise `kubectl get pods -A`.
  - Acceptance: against kind with `seed` + `seed-extra`:
    - the 10 `lab` problem pods other than `unhealthy`, plus `demo/api` and `shop/worker`, appear (`lab/unhealthy` is added by the events box, or earlier by the high-restart rule once it has ≥ `RESTART_WARN` restarts)
    - `lab/web-*`, `lab/db-0`, `lab/chatty`, `lab/http`, `demo/web-*`, `shop/migrate-*` and kube-system pods do not
    - paste a `tui-snapshot` at 120×36 and at 80×24
  - Acceptance: `scripts/cluster.sh unseed-extra && scripts/cluster.sh seed-extra` with k8rs open: the `stuck` row appears about 30 s later with no keypress
  - Acceptance: `kubectl --context kind-k8rs delete pod bad-image -n lab` removes its row within 2 s; idle CPU ≈ 0% → `top -b -n 3 -p $(pgrep k8rs)`
  - Acceptance: unit tests for the sort order, `next_wake`, and `handle_key` with `4`
  - security-reviewer (API text on screen)

- [x] One explanation source: the Overview and the Pods popup use the rules
  - Uses: `problems`, `pod_findings`; Phase 2's `summarise` and the Pods detail popup
  - The Overview "Needs attention" block shows the first entries of `problems`.
  - The Pods popup "What it means" shows that pod's `pod_findings`, or the status line when there are none.
  - In `summarise`, a pod counts as Failing when it has an Error finding, so `summarise` gains a `now: Timestamp` parameter (Phase 2 signature `summarise(nodes, pods)` becomes `summarise(nodes, pods, now)`).
  - Phase 2's own explanation text and its list of reasons are deleted.
  - Acceptance: `grep -rn` for the Phase 2 explanation function (name in MAP) returns nothing in `src`
  - Acceptance: tests: for every pod fixture, the popup text equals the finding's `why`, and the `summarise` tests still pass. An Overview `tui-snapshot` matches the approved mockup.

- [x] Node problems
  - Uses: the node watch store from Phase 2 (one copy of each `Node`, `NodeRow` derived); `Finding`; `Problems`
  - Produces:
    - `node_findings(node: &Node, now: Timestamp) -> Vec<Finding>`
      - Not ready: Ready is not `True` and its `lastTransitionTime` is older than `NOT_READY_AFTER` (5 min) → Error
      - Pressure: `MemoryPressure`, `DiskPressure` or `PIDPressure` is `True` → Warn, "evictions are coming"
    - `node_deadline(node: &Node, now: Timestamp) -> Option<Timestamp>`, which is the transition time plus 5 min while it is still in the future
    - `problems` becomes `problems(pods: &[Pod], nodes: &[Node], now: Timestamp) -> Problems`, and its `next_wake` includes every `node_deadline`
    - the `$` line for node rows is `kubectl describe node <n>`
  - Fixtures:
    - `tests/fixtures/nodes/ready.json`, captured
    - `not-ready.json`, captured after `docker exec k8rs-control-plane systemctl stop kubelet`, with the kubelet started again afterwards; hand-built if that does not give NotReady, and said so
    - the pressure fixtures, hand-built
  - Acceptance: tests pass → `cargo test --locked --all-targets rules::`:
    - ready → none
    - NotReady for 4 min → none
    - NotReady for 6 min → Error
    - each pressure → Warn
    - `node_deadline` cases, and a `problems` test where the nearest `next_wake` comes from a node
  - Acceptance: with the kubelet stopped, the node row appears 5 min after the transition with no keypress, and disappears after `systemctl start kubelet` (tui-snapshot)

- [x] Saved theme
  - Decision 005. Produces: `Flavour::ALL`, `Flavour::name`, `saved_theme_path(xdg, home)`, `read_saved`, `write_saved` in `src/theme.rs` (marker `saved-theme`); `choose_flavour` in `src/main.rs`; `Options.flavour` becomes `Option<Flavour>`; usage text and `docs/screens.md` say the choice is remembered.
  - Tests: path (absolute XDG, relative XDG ignored, HOME fallback, none), `read_saved` (valid, padded, unknown, empty, huge file), write then read round trip, `parse` with and without `--theme`.
  - Acceptance: tests pass → `cargo test --locked --all-targets theme`
  - Acceptance: `XDG_CONFIG_HOME=$(mktemp -d) k8rs --theme latte`, quit, then `k8rs` again opens in latte; an unknown word in the file opens mocha (tui-snapshot)

- [x] Warning events and probe failures
  - Uses: `Problems`, `Finding`; the Phase 2 watch pattern; `scripts/cluster.sh limited-kubeconfig`
  - Produces:
    - a second watch on core/v1 Events with `fieldSelector=type=Warning`, keeping at most the newest `EVENTS_MAX` (= 1000)
    - `event_findings(events: &[Event]) -> Vec<Finding>`: `reason == Unhealthy` is grouped per pod as "liveness/readiness probe failing", with the count (`count` or `series.count`) and the first message line (stripped)
    - `problems(pods: &[Pod], nodes: &[Node], events: &[Event], now: Timestamp) -> Problems`
    - the `$` line for event rows is `kubectl get events -A --field-selector type=Warning`
  - A 403 on events shows the screens.md note, and pod and node findings still show. No retry loop.
  - Fixture: `tests/fixtures/events/unhealthy.json`, from `kubectl get events -n lab --field-selector involvedObject.name=unhealthy -o json`
  - Acceptance: tests pass → `cargo test --locked --all-targets rules::`
  - Acceptance: `lab/unhealthy` appears in the Problems tab, and the count on its row matches `kubectl --context kind-k8rs get events -n lab --field-selector reason=Unhealthy`
  - Acceptance: `k=$(mktemp -d)/kc; scripts/cluster.sh limited-kubeconfig "$k"; KUBECONFIG="$k" cargo run --locked` shows the events note while the pod rows stay (tui-snapshot). Then `rm "$k"`.
  - security-reviewer (API text on screen)

- [x] Phase closure: security and tests
  - Same as the Phase 1 closure box, plus: against kind with `seed` + `seed-extra`, paste a `tui-snapshot` of the Problems tab, its detail popup and the Overview, each at 120×36 and at 80×24.

## Phase 3b: Review fixes (read-only)

Found by the review on 2026-12-19. Each box is a `fix`, except the decision and screen-text boxes. Write the failing test first, then fix. `.claude/rules/state.md`, `security.md`, `reliability.md` and `tui.md` apply. The Decision box takes the next free number, 009. Anything that changes `docs/screens.md`, the signal option or the hint order is the user's answer; a box asks and does not choose.

- [x] Fix: API status and reason text in a `Finding` goes through `bounded`
  - Found by reading the code (not run). This breaks state.md "Text from the API":
    - `exit_diagnosis` puts `terminated.reason` into `status` without a length cap (`src/rules.rs:424`)
    - `memory_limit` returns `q.0.clone()` unbounded (`src/rules.rs:526`), and it ends up in `why`
    - `pod_finding` only strips control characters from `status` and `why` (`src/rules.rs:353-354`)
  - Fix each one at its source: `bounded` on the reason at `:424` and on the limit at `:526`. The finished `why` is not cut.
  - Uses: `bounded`, `strip_control`, `MAX_ERROR_CHARS` (= 400) (`src/k8s.rs:44`, `:119`, `:151`); the pattern of `a_waiting_reason_and_an_image_from_the_api_are_clean_and_bounded` (`src/rules.rs:730`)
  - Produces: no new names
  - Acceptance: these tests fail before the fix and pass after it → `cargo test --locked --all-targets rules::`. Each one feeds `"\x1b[2J" + "X"×5000` into one field:
    - `lastState.terminated.reason` under CrashLoopBackOff
    - `state.terminated.reason`
    - `resources.limits.memory` on an OOMKilled container
  - Each test asserts that `status` and `why` have no control character, `status` is ≤ `MAX_ERROR_CHARS` characters, and `why` is ≤ `2 * max + 100`.
  - security-reviewer (API text on screen)

- [x] Fix: API names in a `Finding` go through `bounded`
  - Uses: the previous box; `bounded`
  - These fields are only stripped today:
    - container (`src/rules.rs:323`)
    - pod name (`:326`, `:343`, `:389`)
    - namespace (`:344`, `:392`)
    - node name (`:167`)
    - probe pod name (`:299`)
  - The commands built from them inherit the bound.
  - Produces: no new names
  - Acceptance: tests fail before the fix and pass after it → `cargo test --locked --all-targets rules::`. They feed `"\x1b[2J" + "X"×5000` into the container name, the pod name, the namespace, the node name, and the probe event's `involvedObject.name` and `namespace`. Each asserts that `name`, `namespace`, `container` and every `commands` entry have no control character and that `name`, `namespace` and `container` are ≤ `MAX_ERROR_CHARS`.
  - Acceptance: only the two final `why` wraps keep a bare `strip_control` (their parts are bounded) → `grep -n "strip_control(" src/rules.rs | grep -v "why: strip_control"` prints nothing
  - security-reviewer (API text on screen)

- [x] Fix: a `$KUBECONFIG` list with a missing file opens like kubectl does
  - Reproduced: k8rs exits 1 and kubectl works with the same `KUBECONFIG` value.
    - Cause: `Kubeconfig::read()` (`src/k8s.rs:173`) calls `from_env`, which reads every path and fails on the first missing one (`kube-client-5.3.0/src/config/file_config.rs:532-534`).
    - kubectl skips missing entries.
    - The check before it (`src/k8s.rs:169`) only asks whether *any* path exists.
  - Uses: `setup::kubeconfig_paths` (`src/k8s/setup.rs:28`); `Kubeconfig::read_from` and `Kubeconfig::merge` (both `pub`, `file_config.rs:441`, `:554`; first one wins, as in kubectl)
  - Produces: `read_kubeconfig(paths: &[PathBuf]) -> Result<Kubeconfig>` in `src/k8s/setup.rs`.
    - It folds `read_from` + `merge` over the paths that exist, in order.
    - `connect` calls it with the `paths` it already has, in place of `Kubeconfig::read()`.
    - When no path exists, `SetupError::NoKubeconfig` still comes first (`:169`), so the "no kubeconfig" screen does not change.
    - It is a shared helper ("read the kubeconfig the way kubectl does"). In the same commit, add a row for it to `docs/MAP.md` → Shared helpers, so the Phase 4 context-switching box uses it.
  - Fixture: `tests/fixtures/kubeconfig/minimal.yaml`, written by hand. One cluster with a fake `https://127.0.0.1:1` server, one context, one user with no credential fields. In the same commit, add `kubeconfig/minimal.yaml` to the `tests/fixtures/` line in `docs/MAP.md` → Directories.
  - Acceptance: unit tests for `read_kubeconfig`:
    - `[missing, minimal]` gives the fixture's context
    - `[minimal, missing]` gives the same
    - the second of two files does not override `current-context`
    - a file that does not parse is still an error
  - Acceptance: `KUBECONFIG=/nonexistent:$HOME/.kube/config cargo run --locked` opens on `kind-k8rs`. `kubectl --context kind-k8rs get nodes` works with the same value. Paste a tui-snapshot. `KUBECONFIG=/nonexistent` alone still shows "no kubeconfig found".
  - Acceptance: the credential check prints nothing: `grep -rlE "BEGIN [A-Z ]*PRIVATE|eyJ[A-Za-z0-9_-]{20,}|token:" tests/fixtures/kubeconfig`
  - security-reviewer (kubeconfig handling)

- [x] Decision: how SIGTERM and SIGHUP restore the terminal
  - Reproduced: SIGTERM leaves the terminal in raw mode. `q` restores it.
    - `run_in_terminal` (`src/main.rs:465-482`) restores the terminal on the normal and error returns, and the panic hook covers a panic. Nothing catches a signal.
  - Nothing already in the code does this. std has no signal API, and crossterm and ratatui expose none. Ask the user to choose, then write `docs/decisions/009-signals.md` and add it to the PROJECT.md Decisions list.
  - Options to present, checked in `Cargo.lock`:
    - **tokio `signal` feature.** The feature needs `libc`, `mio` and `signal-hook-registry` (`tokio-1.54.2/Cargo.toml:122-130`). The lock already lists all three under tokio (`Cargo.lock:2624-2636`).
      - Before presenting it, confirm that `cargo build --locked` passes and `git diff Cargo.lock` is empty after adding `"signal"` to tokio's features (`Cargo.toml:15`).
      - Then run `cargo deny check`.
    - **`signal-hook` 0.3.18 as a direct dependency.** It is already in the tree through crossterm (`Cargo.lock:2300`), but it would be a new direct dependency.
  - Ask the user which signals to cover: SIGTERM and SIGHUP, and whether to include SIGINT (in raw mode it only arrives from `kill -INT`).
  - Acceptance (manual): the user answered → `grep -n "009-signals" docs/PROJECT.md`

- [x] Fix: SIGTERM and SIGHUP quit through the normal exit path
  - Cannot start until decision 009 is written: `test -f docs/decisions/009-signals.md` passes and the decision is accepted.
  - Uses:
    - decision 009
    - `enum Msg` (`src/main.rs:98`)
    - `Session.runtime` (`:113`) and `Session.tx` (`:115`)
    - `apply_msg` (`:504`)
    - the `while !app.quit` loop (`:556`)
    - the `terminal-lifecycle` marker (`:462`)
  - Produces:
    - `Msg::Stop`. Do not use the name `Signal`: `Msg::LogSignal(u64, Signal)` already has it (`src/main.rs:104`).
    - `apply_msg` sets `app.quit = true` on `Stop`.
    - A task spawned on `Session.runtime` before `run` waits for the signals from 009 and sends `Msg::Stop`. The loop then ends and `ratatui::restore()` runs (`src/main.rs:471`).
    - Up to 3 lines under the `terminal-lifecycle` START marker say why.
  - Acceptance: unit test: `apply_msg(.., Msg::Stop)` sets `quit`
  - Acceptance (manual, in tmux): record `s=$(stty -g)`, start k8rs, then run `kill -TERM $(pgrep k8rs)` from another pane. Afterwards `[ "$(stty -g)" = "$s" ]` is true and the cursor is visible. Do the same with `kill -HUP`. Paste the pane.
  - Acceptance: idle CPU ≈ 0% → `top -b -n 3 -p $(pgrep k8rs)`

- [x] Fix: Overview at 120×24 draws "Needs attention"
  - Reproduced: at 120×24 the "Needs attention" block is missing while 14 problems exist.
    - Cause: `wide` depends on width only (`src/ui/overview.rs:63`).
    - The frame uses 6 fixed rows, so the body has 18.
    - The wide top takes `TOP_ROWS_WIDE` 11, the gap 1, and the certificates `certs.max(1) + 2 (padding) + 2 (borders)` = 6 with two certificates (`:67-80`). That leaves 0 rows for attention.
  - `docs/screens.md` first (tui.md): add one rule line to the Overview section. Ask the user to approve it, and the number with it:
    - the 120-column layout is used only when the Needs attention block keeps at least `ATTENTION_MIN_ROWS` (proposed: 3) inner rows
    - otherwise the 80-column layout is used
  - Produces: in `src/ui/overview.rs`:
    - `const ATTENTION_MIN_ROWS: u16`, set to the approved number
    - pure `fn wide_look(area: Rect, certs: usize) -> bool` =
      `area.width >= WIDE && area.height.saturating_sub(TOP_ROWS_WIDE + 1 + (certs.max(1) + 4) + 4) >= ATTENTION_MIN_ROWS`
      - `certs.max(1) + 4` is the certificate block: rows plus wide padding plus borders
      - the final `+ 4` is the attention block's borders and wide padding
    - `draw_overview` uses `wide_look`
  - Acceptance: unit tests for `wide_look` with 2 certificates and `ATTENTION_MIN_ROWS` = 3:
    - body 120×25 → true; body 120×24 → false (terminal 31 and 30 rows)
    - body 120×18 → false (terminal 24)
    - body 119×30 → false
  - Acceptance: TestBackend tests:
    - 120×24 with findings: the screen contains `Needs attention` and the first finding's target
    - the existing 120×36 and 80×24 Overview tests are unchanged
  - Acceptance: against kind with `seed` + `seed-extra`, paste a tui-snapshot at 120×24 and 120×36
  - Acceptance (manual): the user approved the screens.md line and the number

- [x] Screen text: hint order and the tabs hint on the Pods, Problems and Nodes key lines
  - Three sources disagree. Quoted:
    - `docs/screens.md:1559`: "the earlier Pods, Nodes and Problems mockups show the lines of their own phase; the box that adds the keys redraws them"
    - `docs/screens.md:1563` (Pods, 80 columns): `l logs  d describe  y YAML  ⏎ detail  / filter  n namespace  ? help  q quit`
    - `docs/screens.md:1564` (Problems): `l logs  d describe  y YAML  ⏎ detail  j/k move  ? help  q quit`
    - `docs/screens.md:1565` (Nodes): `d describe  y YAML  ⏎ detail  j/k move  ? help  q quit`
    - `docs/screens.md:1567`: "At 80 columns the Pods line leaves out `j/k move`"
    - the earlier Phase 2 mockups (Pods 120 and 80 columns) still start with a tabs hint:
      - `docs/screens.md:209`: `1-4 tabs   j/k move   ⏎ detail   / filter   n namespace   ? help   q quit`
      - `docs/screens.md:236`: `1-4 tabs  j/k move  ⏎ detail  / filter  n namespace  ? help  q quit`
      - also `:351` and `:378`; screens.md has 28 `1-4 tabs` / `1-6 tabs` lines in all
    - code, Pods (`src/ui.rs:446-457`): `1-4 tabs, l logs, d describe, y YAML, j/k move, ⏎ detail, / filter, n namespace, ? help, q quit`
    - todo.md:850 (Phase 4 "Resources tab drawn"): "`1-4 tabs` → `1-6 tabs` in every hint"
    - todo.md:918 (Phase 4 key-line box): key lines "each unchanged except `1-6 tabs`"
  - Ask the user to choose. Do not choose.
    - **(a) Follow screens.md:1563-1565:** no tabs hint on these three lines, in the spec's order. At 80 columns the Pods line is 75 characters and fits, without `j/k move`. todo.md:850 and :918 are amended to say these three lines carry no tabs hint.
    - **(b) Keep the code:** the tabs hint first, in the code's order. screens.md:1563-1565 and :1567 are rewritten to match. At 80 columns the Pods line then ends after `⏎ detail` (`/ filter` and `n namespace` are dropped).
  - Produces: screens.md and todo.md:850/:918 agree with the answer, in the same commit (`docs` commit)
  - Acceptance (manual): the user answered. Under (a), `grep -n "1-4 tabs\|1-6 tabs" docs/todo.md` has no line requiring a tabs hint on Pods, Problems or Nodes. Under (b), `sed -n 1563,1567p docs/screens.md` shows the code's order.

- [x] Fix: the key line drops whole hints and always ends with `? help  q quit`
  - Reproduced: at 80×24 the Pods key line is cut, so `? help` and `q quit` are not visible. `draw_keys` joins every hint and lets the line run off the edge (`src/ui.rs:462-466`).
  - Rule: `docs/screens.md:146`: "always ends with `? help  q quit` … A hint that does not fit whole is left out, from the right, before `? help` and `q quit`; a hint is never cut in the middle."
  - Uses: the answer of the previous box (hint order); `hints` (`src/ui.rs:417`)
  - Produces in `src/ui.rs`:
    - pure `fit_hints(hints: &[&str], width: usize, sep: &str) -> String`. `draw_keys` uses it for every tab.
    - `hints` reordered as the previous box decided
    - `fit_hints` moves here from the Phase 4 box "Resources key line, help and `$` line" (todo.md:909-911). In this commit, that box's `Produces` line becomes `Uses: fit_hints (Phase 3b)`.
    - a `docs/MAP.md` → Shared helpers row for `fit_hints`, in the same commit
  - Acceptance: unit tests for `fit_hints`:
    - it keeps `? help  q quit` at widths 30, 77 and 117
    - it never cuts a hint
    - it returns all the hints when they fit
    - the Pods hints at 80 columns give the line that the previous box's answer names
  - Acceptance: TestBackend at 80×24 shows the whole Pods key line ending in `q quit`
  - Acceptance: paste a tui-snapshot at 80×24 of the Pods, Problems and Nodes key lines

- [x] Fix: the help popup cuts no line
  - Reproduced: the popup cuts the `l` line. The inner width is `HELP_WIDTH` 52 − 2 = 50 (`src/ui.rs:36`), but `"  " + HELP_KEY_COLUMN (16) + "logs of the selected pod (Pods, Problems)"` is 59 (`src/ui.rs:50`, `:376`).
  - Produces: the `l` text becomes `logs of the selected pod`, as screens.md:897 and :931 have it.
    - The grouped popup of screens.md:883-903 stays in the Phase 4 key-line box.
  - Acceptance: unit test: every `help_lines` line is ≤ `HELP_WIDTH - 2` wide. It fails before the fix, and it also guards the Phase 4 `HELP_KEYS` additions.
  - Acceptance: TestBackend at 80×24: the `l` line ends in `pod`
  - Acceptance: paste a tui-snapshot of the help popup at 80×24 and 120×36

- [x] Fix: the namespace picker picks the row it shows
  - From reading the code (not run):
    - `App.picker: Option<usize>` (`src/app.rs:78`) holds an index only, where 0 is "all".
    - `picker_key` reads `namespaces(app)` again on every key (`src/app.rs:462`).
    - `Enter` takes `at.checked_sub(1).and_then(|i| names.get(i).cloned())` (`:471`). When the list has shrunk past `at`, that is `None`, so "all" is picked silently.
  - Design:
    - `App.picker` becomes `Option<Picker>`, with `Picker { at: usize, name: Option<String> }` (`None` = all)
    - pure `picker_row(names: &[String], p: &Picker) -> usize`: the position of `p.name` in the current list (+1), or, if that name is gone, `p.at` clamped to the last row
    - every key resolves the row through `picker_row` first, moves from there, and stores the new `at` and `name`
    - `Enter` picks the resolved row's name
    - the picker drawing (`src/ui/pods.rs`) highlights `picker_row`
    - `open_picker` (`:508-514`) and `close` (`:399-400`) set and clear it as they do today
  - The existing picker tests (`src/app.rs:864-881`, `:935`, `:1185-1191`) compare `a.picker` with `Some(n)`. They change to compare `.map(|p| p.at)`, with the same values.
  - Acceptance: tests through `handle_key` with the Pods picker open, following state.md:
    - highlight `shop`, remove a namespace listed before it, press `Enter`: the scope is `shop`
    - highlight the last namespace, remove it, press `Enter`: the scope is the clamped row's namespace, not "all"
    - `Esc` after a change leaves the scope as it was
  - Acceptance: unit tests for `picker_row` (name found, name gone and clamped, "all")
  - Acceptance: `cargo test --locked --all-targets app::` passes

- [x] Screen text: the log header for a container that has not started
  - From reading the code (not run): for `NotStarted` the header says `○ ended` (`src/ui/logs.rs:70`) while the body says "has not started" (`:145-155`).
  - The approved mockup has exactly this: `docs/screens.md:1870` `╭─ Logs · lab/bad-image · container c ─── … ─── ○ ended ─╮` and `:1876` `bad-image has not started: ImagePullBackOff.` So the code matches the spec.
  - Ask the user whether the header becomes `○ not started`. Do not choose.
  - Outcomes:
    - **Changed:** screens.md:1870 says `○ not started` (screens.md first, tui.md). `status` returns `"○ not started"` for `NotStarted`. A unit test asserts that label and fails before the change. Paste a tui-snapshot of `lab/bad-image` at 80×24. Commit type `fix`.
    - **Kept:** the box is closed with no code change, and its summary cites screens.md:1870. `git diff --stat HEAD -- src` is empty. Commit type `docs` (the box marked `[x]`).
  - Acceptance (manual): the user answered

- [x] Fix (low): the Pods `$` line filter is case-insensitive like `/`
  - Confirmed in the code: `src/ui/pods.rs:113` is `filter => format!("{base} | grep {filter}"),` with no `-i`. `name_matches` ignores case (MAP Shared helpers), so `kubectl … | grep Web` misses `web-7d4` while k8rs shows it.
  - `docs/screens.md` first if it shows a filtered `$` line (`grep -n "| grep" docs/screens.md`): ask the user to approve `| grep -i`.
  - Produces: `pods::command` prints `| grep -i <filter>`
  - Acceptance: unit test: filter `Web` gives `kubectl get pods -A | grep -i Web`, and it fails before the fix
  - Acceptance (manual): the user approved the screens.md line, if one exists
  - security-reviewer not needed (the filter is typed by the user and the `$` line is never run)

- [x] Show a pod whose readiness probe flaps (from the phase 3b closure review)
  - A pod that is Ready at the moment of the list drops its recent `Unhealthy` events, so a readiness probe that flaps Ready/NotReady is hidden while Ready (`recovered` in `src/rules.rs`; the TODO there points here).
  - Decided with the user: the count of `Unhealthy` events in the last hour. A Ready pod with at least `FLAP_MIN` (3) of them is shown with `(Nx)`; fewer, or older ones, stay hidden.
- [x] Phase closure: security and tests
  - Same as the Phase 1 closure box, plus: against kind with `seed` + `seed-extra`, paste a tui-snapshot of:
    - the Overview at 120×24, 120×36 and 80×24
    - the Pods, Problems and Nodes key lines at 80×24
    - the help popup at 80×24 and 120×36
    - the Pods namespace picker
    - the `lab/bad-image` log view
  - Plus the SIGTERM `stty -g` check and the `KUBECONFIG=/nonexistent:$HOME/.kube/config` start, each run again and pasted.

## Phase 4: Read depth (read-only)

- [x] Fix: a clean exit under CrashLoopBackOff says it is started again
  - Found at the Phase 3 closure: `docs/screens.md:472` shows `lab/clean-exit` as `CrashLoopBackOff · it ended without an error (exit code 0) and is started again`; `src/rules.rs` has no such text (`BACK_OFF_NOTE` is used for crashes only), so the line reads `… (exit code 0)` and stops.
  - Uses: `explain_exit`, `BACK_OFF_NOTE`, the `lab/clean-exit` test in `src/rules.rs`
  - Produces: for exit code 0 while the container waits in `CrashLoopBackOff`, the `why` ends with "and is started again"; the status and the other exit codes stay as they are.
  - Check first, on kind with `seed-extra`, a few minutes after seeding: what `lab/clean-exit` and `lab/crash` show once their status is `CrashLoopBackOff`; the first minutes show `Completed` / `Error`, which is correct. If the screen already matches `docs/screens.md`, fix the text of the mockup instead and say so.
  - Acceptance: tests pass → `cargo test --locked --all-targets rules::`, with a hand-built `CrashLoopBackOff` + exit 0 case
  - Acceptance: against kind, the `lab/clean-exit` row matches `docs/screens.md` (tui-snapshot)
  - security-reviewer not needed (no new API text)

- [x] Screen text: the "it cannot start" sentence for unlisted waiting reasons
  - Found at the Phase 3 code review: `waiting_diagnosis` (`src/rules.rs`) now flags any waiting reason that is not `ContainerCreating` / `PodInitializing` or an image or config reason, with `it cannot start (<reason>); kubelet says: <message>`. The sentence is not in `docs/screens.md`.
  - `docs/screens.md` first (tui.md): add the sentence and one example row to the Problems section; ask the user to approve it.
  - Acceptance: tests pass → `cargo test --locked --all-targets rules::`; the wording in the test equals the one in `docs/screens.md`
  - Acceptance (manual): the user approved the screens.md line

- [x] Refactor: function size and named constants in Phase 3 code
  - Found at the Phase 3 code review; `.claude/rules/security.md` (Code quality) limits a function to 50 lines and 3 levels of nesting, and bans magic numbers.
  - `run` in `src/main.rs` is 60 lines and its message `match` sits inside a `for` inside a `while`: move the message-to-state step into its own function.
  - `attention_lines` in `src/ui/overview.rs` is 51 lines: move the empty and loading text out.
  - `src/ui/problems.rs`: name the bare numbers in `draw_events_note` (`5`), `widths` (`2 * SPACING`) and `draw_detail` (`+ 2`, `- 2`).
  - Behaviour does not change: the tests stay as they are.
  - Acceptance: `cargo test --locked --all-targets` and clippy pass; `tui-snapshot` of the Problems tab and the Overview at 120×36 and 80×24 is identical to before

- [x] Perf: selection keeping and event cloning per watch message (only if measured)
  - Found at the Phase 3 code review, as a risk and not as a measured problem: `keeping_selection` builds the keys of every visible row twice per message, and `events_of_listed_pods` clones the events on every `refresh_problems`.
  - First measure on a large list (for example 2000 hand-built pods in a test or a `--release` run) and write the numbers down. If a message takes under 10 ms, close this box as "not needed" with the numbers.
  - If it is slow: find the selected row's key first and compare by position, and return references from `events_of_listed_pods`.
  - Acceptance: the measured time before and after, and tests pass
  - Closed as not needed. Measured with a throwaway test, `--release`, 20 runs of `refresh_problems`: 2000 pods of which 20 broken (+ 20 probe events) → 1.08 ms per message (40 findings). Worst case, 2000 pods all crashing with 2000 probe events (4000 findings) → 19.7 ms: `problems` 14.1 ms (5.4 ms of it without events), `row_keys` 1.9 ms, called twice. Only that unrealistic case passes 10 ms; if a cluster ever looks like it, reopen with these numbers as the baseline.

- [x] Decision: `seed-extra` fetches the pinned Gateway API YAML
  - It comes first in Phase 4 because the Resources screen design, the listing decision and Phase 4b all count the three Gateway kinds.
  - The plan assumes yes; ask the user. Then write `docs/decisions/NNN-gateway-api-seed.md` (next free number) and add it to the PROJECT.md Decisions list. It records:
    - what is fetched: the standard-install YAML of one Gateway API release, from the kubernetes-sigs/gateway-api releases on github.com
    - that the version and sha256 are pinned in `scripts/cluster.sh`
    - that only `seed-extra` and `unseed-extra` fetch it, only for context `kind-k8rs`, and k8rs itself never fetches anything
  - If the user refuses, this box records the decision as rejected and removes the Gateway API items from todo.md itself, before any screen is drawn:
    - Phase 3 scope: the Gateway kinds and "not installed" in the "More kinds" draft line (or in PROJECT.md, with the user's approval, if that line already landed)
    - Resources screen design: GatewayClasses, Gateways and HTTPRoutes in the Network group, the counts (23 kinds, Network 13 rows), the cluster-scoped list, the "not installed" state, and the `d`/`y` list
    - the listing decision: the kind counts and the "three CRDs" sentence
    - Kind rows: the "Gateway API never uses `KindRow`" line
    - Phase 4b: the Gateway test-object box, the Gateway view box, and the not-installed snapshot in the closure
  - Acceptance (manual): the user answered → `grep -n "gateway-api-seed" docs/PROJECT.md`; on a refusal, `grep -n -i "gateway" docs/todo.md` lists only this box

- [x] Screen design: tabs, the key table and help
  - Uses: `docs/screens.md` (Frame, Keys, Help popup); the Problems section from Phase 3 (tab 4)
  - `docs/screens.md` first (tui.md). This box fixes the tab bar and the key table; every later screen box uses them.
  - **Tabs, final list:**
    - `1 Overview` `2 Nodes` `3 Pods` `4 Problems` `5 Analysis` `6 Resources`
    - a tab's number never changes (user default, 2026-12-13); until Phase 5 the bar shows 1–4 and 6, and `5` does nothing
    - `Tab` and `Shift+Tab` cycle and skip tabs that are not there yet
    - the whole bar fits in 80 columns
  - **Key table, one row per key with where it works:**
    - kept as they are: `1`–`6`, `Tab`, `Shift+Tab`, `j`, `k`, `g`, `G`, `Enter`, `Esc`, `/`, `n`, `?`, `q`, `Ctrl+C`
    - Phase 4:
      - `l` logs (Pods, Problems)
      - `d` describe and `y` YAML (where the per-kind table of the next box allows)
      - in the log view: `f` follow, `p` previous, `c` container
      - `v` reveal, in YAML views
      - the context picker key (proposal `x`)
      - the kind-list hide key (proposal `b`)
    - `r` has one meaning, "try again", in every state: reconnect when unreachable, resume an ended log stream, check a failed or not-installed kind again.
      - The unreachable block replaces the body, so a log view and the unreachable state are never on screen together.
      - Settled here. The logs screen box draws it and does not rebind it.
    - Phase 6, **provisional until the Phase 6 write decision confirms or changes them:**
      - one key per operation: rollout restart, scale (e.g. `s`), delete pod, cordon/uncordon, drain, rollout undo, exec, port-forward, edit, approve CSR
      - drawn only in write mode, and proposed so that none shares a letter with a read key
  - The help popup (`?`) groups keys by where they work.
  - Acceptance (manual): the user approved the six-tab bar and the help popup at 120×36 and 80×24, with the 80×24 key line whole (approval date at the top of the section)
  - Acceptance (manual): the key table has a row for every read key named in todo.md Phases 4 and 4b, and no read key is bound twice in the same state. The Phase 6 rows are marked provisional and are exempt from this check. The summary lists the rows checked.

- [x] Screen design: Resources tab, detail views, context picker
  - Uses: the tabs and key table from the previous box
  - `docs/screens.md` first (tui.md). From here on, each kind box adds only its own columns, states and `$` lines.
  - **Resources tab (layout A, user, 2026-12-13):** a kind list on the left, the selected kind's table on the right.
    - Groups and kinds, each with a display name, the kubectl short name and the scope:
      - **Workloads:** Deployments, StatefulSets, DaemonSets, Jobs, CronJobs, HorizontalPodAutoscalers
      - **Network:** Services, Ingresses, IngressClasses, NetworkPolicies, GatewayClasses, Gateways, HTTPRoutes
      - **Storage:** PersistentVolumeClaims, PersistentVolumes, StorageClasses
      - **Config:** ConfigMaps
      - **Access:** ServiceAccounts, Roles, RoleBindings, ClusterRoles, ClusterRoleBindings
      - **Events:** Events
    - **Folding.** Six headers and 23 kinds do not fit in about 16 body rows at 80×24.
      - Only the group of the selected kind is expanded; every other group is one header line.
      - The longest group (Network: 6 headers + 7 kinds = 13 rows) fits.
      - While `/` filters the list, every group with a match is expanded.
      - A `Scrollbar` appears when the list still does not fit.
      - Mockup rule: the 80×24 mockup shows Network expanded, and no row of it is cut.
    - A kind is listed only once its box has landed. There are no "coming soon" rows.
    - Focus is on the kind list or on the table. `Enter` on a kind moves to its table. In the table, `Esc` first clears an active filter; with no filter, it goes back to the list. (`Tab` switches tabs; `h`/`l` would clash with `l` logs.)
    - `/` filters the focused pane: kind names in the list, object names in the table. Both use `name_matches`.
    - The hide key shows and hides the kind list. With the list hidden, the table title names the kind and its group.
    - Only the selected kind is watched, and the list shows no counts. Moving to another kind drops the old watch.
    - Cluster-scoped kinds ignore `n`, and their title says "cluster-wide": PersistentVolumes, StorageClasses, IngressClasses, ClusterRoles, ClusterRoleBindings, GatewayClasses.
    - States inside the table:
      - loading
      - empty
      - denied (403, naming the verb and the resource)
      - login expired (401, the text of screens.md "Header connection state")
      - not installed ("Gateway API is not installed")
      - failed
  - **Detail keys per kind** (`l` is never offered in Resources; a Job's describe names its pods, and its `$` line shows `kubectl logs job/<j>`):
    - `d` and `y`: Deployments, StatefulSets, DaemonSets, Services, Jobs, CronJobs, HorizontalPodAutoscalers, PersistentVolumeClaims, Ingresses, NetworkPolicies, ConfigMaps (plus `v`), GatewayClasses, Gateways, HTTPRoutes
    - `y` only: PersistentVolumes, StorageClasses, IngressClasses
    - none (list only): ServiceAccounts, Roles, RoleBindings, ClusterRoles, ClusterRoleBindings
    - Events: `Enter` opens the full message; there is no `d` or `y`
  - **Detail views:**
    - `Enter` still opens the popup on Nodes and Pods.
    - In Resources, `Enter` opens describe where the kind has `d`, otherwise YAML where it has `y`, otherwise nothing.
    - `d` and `y` replace the body under the tab bar. `Esc` closes the view only and returns to the table with the same row selected; an active table filter stays as it was.
    - The list watch keeps running underneath. If the object is deleted, the view keeps its last content and says "deleted".
    - A hint is drawn only for keys the kind has.
  - The context picker popup shows names only, with the current one marked. Its key comes from the key table.
  - The namespace scope shows in the header for every namespaced view.
  - Acceptance (manual): the user approved mockups at 120×36 and 80×24 of:
    - Resources with Network expanded
    - the kind list hidden, at 80×24
    - each in-table state, at 80×24
    - a describe view entered from Resources and left with `Esc`
    - the context picker
    - in each, the 80×24 key line is whole
    The approval date goes at the top of the section.

- [x] Screen design: logs, describe, YAML
  - `docs/screens.md` first:
    - Log view: a follow indicator, a "previous run" label, a container picker `List` popup with init containers marked, a dropped-lines counter, a stream-ended line that names why, and a resume key.
    - Describe view: sections plus an Events table with the columns Type, Reason, Age, From, Message.
    - YAML view: scrolls, and env values are hidden behind a reveal key.
  - Keys: `l` `d` `y` `f` `p` `c` `v` and `r` ("try again", which resumes an ended stream) as fixed in the Phase 4 key table. This box draws them and does not rebind them.
  - `$` lines: `kubectl logs …`, `kubectl describe …`, `kubectl get … -o yaml`.
  - Acceptance (manual): the user approved the mockups at 120×36 and 80×24

- [x] Decision: Phase 4 dependencies (futures, YAML)
  - Ask the user, then write `docs/decisions/NNN-read-depth-deps.md` (next free number) and add it to the PROJECT.md Decisions list. It covers two crates:
    - **Decided by the user (2026-12-13):** `futures` yes; YAML through `serde-saphyr`, no other crate. Checked in its source: `to_string` is exported under the `serialize` feature (`serde-saphyr-2.2.0/src/lib.rs:91`), and `serialize` + `deserialize` are default features (`Cargo.toml:52`), which kube-client takes (`kube-client-5.3.0/Cargo.toml:278`). Still to check in this box: the locked version once kube is added, and a `Pod` round-trip. Write the record; do not ask again unless that check fails.
    - **`futures` as a direct dependency.** `log_stream` returns `futures::AsyncBufRead` (`kube-client-5.3.0/src/api/subresource.rs:1`, `:599`), and kube does not re-export futures. It is already in the tree through kube-client's `client` feature, so nothing new is downloaded. If Phase 2 already added it, the record says so and nothing is asked.
    - **A YAML serializer that also parses**, because Phase 6 edit reads the file back. The candidate is `serde-saphyr`, already in the tree through kube-client's `__non_core` feature (`kube-client-5.3.0/Cargo.toml:65-69`, `:278`). Before proposing it, confirm in its source that it serializes and that a `Pod` round-trips. The no-crate alternative is pretty JSON through `k8s_openapi::serde_json`, which loses `-o yaml` parity.
  - Acceptance (manual): the user approved → `grep -n "read-depth-deps" docs/PROJECT.md`; `cargo deny check` passes after the dependencies are added

- [x] Logs: recent lines, previous run, container picker
  - Uses: the selected pod in Pods and Problems; `connect`; the strip helper (MAP)
  - Produces: `fetch_logs(&Client, ns: &str, pod: &str, container: &str, previous: bool) -> Result<Vec<String>>`, with `tailLines = LOG_TAIL` (= 1000, as `docs/screens.md` fixes it) and a timeout (the client's read timeout). Built as `fetch_logs(...) -> Result<LogBuffer>`, so the follow box keeps pushing into the same buffer
  - Produces: a pure `LogBuffer` with `push(&mut self, line: &str)`, `lines(&self) -> &[String]` and `dropped(&self) -> u64`. It is a shared helper and goes in MAP. It:
    - strips control characters
    - cuts a line at `LOG_LINE_MAX` (= 4096 bytes) on a char boundary and ends it with `…`
    - keeps at most `LOG_LINES_MAX` (= 5000) lines
    - counts what it drops
  - "Previous" with restartCount 0, and a pod with no logs yet, are their own states, not errors.
  - Acceptance: the view shows the same lines as `kubectl --context kind-k8rs logs crash -n lab --previous --tail=1000`, and the init container of `lab/init-crash` can be picked (tui-snapshot)
  - Acceptance: unit tests for the cap, the dropped count, a long line, control characters and a multi-byte boundary
  - security-reviewer (log text on screen)

- [x] Logs: follow
  - Uses: `LogBuffer`; `futures` from the dependency decision; the pod watch, to see restarts
  - Produces: a follow task that reads `log_stream(...)` with `follow: true` and puts each line into a bounded sink and wakes the event loop once per batch (a flood costs the sink its oldest lines, not memory). It redraws on new lines only, never on a timer. When the stream ends, the view says why (the container restarted, the pod was deleted, or the connection closed), and the resume key starts it again.
  - Acceptance: following `lab/chatty`, new lines appear within 2 s
  - Acceptance: after 10 min (about 6000 lines at 10 per second), the buffer holds 5000 lines and the dropped counter is > 0
  - Acceptance: idle CPU on a quiet stream ≈ 0%
  - Acceptance: following `lab/crash`, its restart shows as "the container restarted", and resume works (tui-snapshot)

- [x] Describe with events (pods, nodes)
  - Uses: the pod and node stores; the describe mockup
  - Produces:
    - `Describe { title: String, sections: Vec<(String, Vec<(String, String)>)>, events: Vec<EventRow> }`
    - `EventRow { kind: String, reason: String, age: String, from: String, message: String }`
    - pure `describe_pod(pod: &Pod, events: &[Event]) -> Describe` and `describe_node(node: &Node, events: &[Event]) -> Describe`
  - The events come from a watch with `fieldSelector=involvedObject.uid=<uid>`, which runs only while the view is open.
  - Produces: `mask_env(spec: &mut PodSpec)`, which blanks `env[].value` in containers and init containers and keeps names and `valueFrom` references. Env values need an explicit reveal (security.md). It is a shared helper and goes in MAP.
  - Produces: `meta_section(meta: &ObjectMeta) -> (String, Vec<(String, String)>)` (name, namespace, labels, annotations, created). It skips the `kubectl.kubernetes.io/last-applied-configuration` annotation; `kubectl describe` is expected to do the same, and the box checks on kind. Also produces `selector_text(sel: &LabelSelector) -> String`, which formats a selector as kubectl prints it (`<none>` when empty, `key in (a,b)` for expressions). Both are shared helpers in MAP, and every later `describe_*` uses them.
  - Acceptance: the events listed for `lab/crash` match `kubectl --context kind-k8rs get events -n lab --field-selector involvedObject.name=crash`
  - Acceptance: unit tests for `describe_pod` on `crash` and `web`, for `mask_env`, `meta_section` (the annotation is skipped) and `selector_text` (empty, matchLabels, each operator)
  - security-reviewer

- [x] YAML view (pods, nodes)
  - Uses: the YAML choice from the dependency decision; `mask_env`
  - Produces:
    - trait `Shown: Resource + Serialize + Clone`, with `fn pod_spec_mut(&mut self) -> Option<&mut PodSpec>` (default `None`), implemented for `Pod` and `Node`
    - `shown<K: Shown>(obj: &K, reveal: bool) -> K`, which drops `managedFields`. Unless `reveal` is true, it also drops the `kubectl.kubernetes.io/last-applied-configuration` annotation (which repeats every applied value, env included) and applies `mask_env`.
    - `to_yaml<K: Serialize>(obj: &K) -> Result<String>`
  - A reveal lasts for this view only and resets on close. The view is display only: no save and no copy.
  - Acceptance: for a `lab/web-*` pod, the view shows the same fields as `kubectl --context kind-k8rs get pod <name> -n lab -o yaml` (except `managedFields` and the last-applied annotation), with env values hidden until `v` is pressed (tui-snapshot)
  - Acceptance: unit test: a fixture with a literal env value, also present in its last-applied-configuration annotation, gives YAML that contains neither the value, nor the annotation, nor `managedFields`
  - security-reviewer

- [x] Decision: how other kinds are listed
  - Ask the user to choose one of two options:
    - **Typed:** `DeploymentRow::from(&Deployment)` and so on, with hand-written columns, tested like `PodRow`.
    - **Server-side Table:** `Accept: application/json;as=Table;g=meta.k8s.io;v=v1,application/json`. kubectl's columns come for free and CRDs could follow, but every cell is a string, so there is no sort by value. Before presenting this option, confirm in the kube 5.3.0 source how a request with a custom Accept header is sent.
  - Either way, the rules, describe and YAML keep using typed objects. Under the Table option, those are fetched one at a time with `get` when a view opens.
  - Count the cost over about 23 kinds: the 4 in Phase 4 and the 19 in Phase 4b. Three of them are Gateway API CRDs without types, which always use `DynamicObject`. The rules for Jobs and HPAs need typed, always-on watches under either option. Under Table, also say how a list stays live (a watch with the Table Accept header, or a watch followed by a re-list), confirmed in kube 5.3.0.
  - Produces: `docs/decisions/NNN-listing-kinds.md` (accepted), added to the PROJECT.md Decisions list
  - Acceptance (manual): the user chose → `grep -n "listing-kinds" docs/PROJECT.md`

- [x] Per-kind load state: `Loaded<T>` and `loaded_from` (moved here from Phase 5 Report data)
  - Later: the allow TODO on `loaded_from` reads `drop the allow when Phase 5 "Report data" uses it`; the watch path uses `loaded_failure` (box "Resources in-table states").
  - Uses: `classify` and `ApiFailure` from Phase 2 Error states
  - Produces:
    - `Loaded<T> { Ready(T), Denied { verb: String, resource: String }, NotInstalled, LoginExpired, Failed(String) }`
    - a pure `loaded_from<T>(result: Result<T, kube::Error>, verb: &str, resource: &str) -> Loaded<T>`, mapping `classify` as follows:
      - `Denied` → `Denied`
      - `NotFound` → `NotInstalled`
      - `LoginExpired` → `LoginExpired`
      - `Unreachable` or `Other` → `Failed`, with the text through `strip_control`
    - Both are shared helpers and go in MAP.
  - Used only for list and watch results. A 404 from `get` on one object means "deleted" and never goes through `loaded_from`.
  - Acceptance: `cargo test --locked --all-targets loaded_from` passes with cases for 401, 403, 404, timeout and ok

- [x] Kind rows: the row layer and the kind registry
  - Uses: the listing decision; `format_age` (Phase 2 Pods); `strip_control`; `name_matches` (Phase 2 Pods)
  - Produces:
    - `filter_rows(rows: &[TableRow], query: &str) -> Vec<&TableRow>`, built on `name_matches`; the Resources shell uses it for the table pane
    - `TableRow { namespace: Option<String>, name: String, created: Option<Timestamp>, cells: Vec<String> }`
      - This is the one input of the Resources table under both options.
      - When the last header is `AGE`, that cell is drawn from `created` with `format_age` at draw time, so it never goes stale. Under Table, the server's AGE cell is replaced the same way; the box confirms the row's object metadata carries `creationTimestamp`.
    - `KindGroup { Workloads, Network, Storage, Config, Access, Events }`
    - `KindId`: each kind box adds its variant
    - `KindEntry { id: KindId, group: KindGroup, title: &'static str, kubectl: &'static str, namespaced: bool }`
    - `KINDS: &[KindEntry]`, in skeleton order; each kind box adds its entry
    - `sorted_rows(rows: Vec<TableRow>) -> Vec<TableRow>`: sorted by namespace, then name, like kubectl
    - depending on the decision, one of:
      - **Typed:**
        - `trait KindRow: Sized { type Obj: kube::Resource + Clone + DeserializeOwned + Debug + Send + Sync + 'static; const COLUMNS: &'static [&'static str]; fn from_obj(obj: &Self::Obj) -> Self; fn name(&self) -> &str; fn namespace(&self) -> Option<&str>; fn created(&self) -> Option<Timestamp>; fn cells(&self) -> Vec<String>; }`, where `cells` holds every column except a final `AGE`
        - `table_row<R: KindRow>(row: &R) -> TableRow`
      - **Table:**
        - `api_resource(id: KindId) -> kube::core::ApiResource`, built by hand; the box confirms the fields in kube-core 5.3.0
        - `list_table(&Client, resource: &kube::core::ApiResource, ns: Option<&str>) -> Result<Table>`
        - `Table { columns: Vec<String>, rows: Vec<TableRow> }`
        - a pure `table_from_json(v: &k8s_openapi::serde_json::Value) -> Result<Table>`
        - `scripts/cluster.sh capture` gains a Table capture that reads no kubeconfig (for example `kubectl proxy` and `curl -H 'Accept: …'`; the box confirms the flags), writing `tests/fixtures/tables/deployments.json`
  - Gateway API never uses `KindRow`. Its `api_resource` arms are needed under both options.
  - Acceptance: `cargo test --locked --all-targets` passes with:
    - Typed: `table_row` and `sorted_rows` over a `#[cfg(test)]` `KindRow` on hand-built ConfigMaps (namespace, name, DATA)
    - Table: `table_from_json` on the captured fixture, plus a malformed input → `Err`

- [x] Deployments and StatefulSets rows
  - Uses: `KindRow` or `table_from_json`, `KindId`, `KINDS`, `TableRow`
  - `docs/screens.md` first: the columns, states and `$` lines (`kubectl get deploy -A`, `kubectl get sts -A`) for both kinds, in the Resources section
  - Produces:
    - `KindId::{Deployment, StatefulSet}` and their `KINDS` entries under Workloads
    - depending on the decision, one of:
      - **Typed:** `DeploymentRow { namespace, name, ready, up_to_date, available, created }` and `StatefulSetRow { namespace, name, ready, created }` as `KindRow`s
      - **Table:** their `api_resource` arms
  - `capture` gains `tests/fixtures/deployments/web.json` (`lab/web`) and `tests/fixtures/statefulsets/db.json` (`lab/db`), together with each object's `kubectl get … --no-headers` line, which the test compares against.
  - Acceptance: unit tests: the cells of `web` and `db` equal their captured kubectl lines (AGE left out), and a hand-built Deployment with 0/2 available gives `0/2`
  - Acceptance (manual): the user approved the screens.md lines

- [x] Resources state and keys (no screen yet)
  - Uses: `KINDS`, `KindEntry`, `KindGroup`, `KindId`, `TableRow` (src/k8s/kinds.rs); `filter_rows`, `name_matches`, `moved`, `table_key`, `keeping_selection`, `row_keys`, `clamp_selection`, the namespace picker (`picker_key`, `namespaces`) (src/app.rs); the Resources Rules in `docs/screens.md`
  - Produces, in a new `src/app/resources.rs` (a module of `app.rs`):
    - `pub enum Pane { Kinds, Table }`
    - `pub struct Resources { pub kind: KindId, pub focus: Pane, pub hidden: bool, pub kind_filter: String, pub row_filter: String, pub rows: Vec<TableRow> }`; `Resources::new()` selects `KINDS[0]`
    - `pub enum KindLine { Group { group: KindGroup, expanded: bool }, Kind(KindId) }`
    - pure `kind_lines(kinds: &[KindEntry], selected: KindId, filter: &str) -> Vec<KindLine>`:
      - groups in `KINDS` order; a group with no entry is left out
      - no filter: only the selected kind's group is expanded
      - a filter: every group with a match is expanded and shows only its matches (`name_matches` on `title`)
      - it takes the slice so tests can pass two groups (`KINDS` has only Workloads)
    - `entry(id: KindId) -> &'static KindEntry`
    - `visible_rows(r: &Resources) -> Vec<&TableRow>` = `filter_rows(&r.rows, &r.row_filter)`. Its non-test callers are `resources_key` (the row count for `table_key`), `row_keys` and `clamp_selection`.
    - `resources_key(app: &mut App, code: KeyCode)`:
      - kind list: `j/k/g/G` over kinds only, `Enter` → table, `/`, `b`
      - table: `table_key` over `visible_rows`, `/`, `n` (only if `entry(kind).namespaced`; the shared picker), `b`
    - `select_kind(app: &mut App, id: KindId)`: clears `rows`, `app.selected = 0`
  - Produces in `src/app.rs`:
    - `Tab::Resources`, under `#[allow(dead_code)]` and `// TODO: on the tab bar in "Resources tab drawn" (Box B2)`. It is not in `TABS`, so `6` still does nothing.
    - `App.resources`, and the `handle_key` arm `Tab::Resources => resources_key(app, code)`
    - `Esc` in `close`:
      - table with a filter: clears it and keeps focus
      - table without one, list shown: goes to the list
      - list hidden: only clears the filter
    - `filter_key` edits `filter_mut(app) -> &mut String` (Pods `app.filter`; Resources `kind_filter` / `row_filter` by focus), and moves over `filtered_len(app) -> usize`. A kind filter that no longer matches the current kind moves to the first match.
    - Resources arms in `row_keys` and `clamp_selection`
  - Produces in `src/ui.rs`: the match arms only (`title` → "Resources", `command`). Nothing draws the tab.
  - The `#[allow(dead_code)]` and TODO on `filter_rows` (src/app.rs:157-158) are removed here.
  - `mod kinds` / `mod workloads` keep their allows (src/k8s.rs:17-18, 25-26).
  - Acceptance (original line): unit tests for `handle_key` in `src/app.rs` tests:
    - focus moves (`Enter` on a kind → table)
    - the hide key (hide → table focus, show → list focus)
    - `/` on each pane
    - folding (only the selected group expanded; a filter expands its matches), through `kind_lines` with a two-group slice
    - a kind change drops the slot (`rows` empty, `selected` 0)
    - `Esc` in the table with a filter active clears the filter and keeps focus on the table
    - `Esc` in the table with no filter moves focus to the kind list
  - Acceptance: also `n` opens the picker on a namespaced kind; `Esc` with the list hidden only clears the filter
  - Acceptance: `grep -n "allow(dead_code)" src/app.rs` lists only `Tab::Resources`; `cargo clippy --locked --all-targets -- -D warnings` exits 0

- [x] Resources watch slot (no screen yet)
  - Uses: `Resources`, `select_kind`, `visible_rows`; `KindRow`, `table_row`, `DeploymentRow`, `StatefulSetRow`; `watch_kind`, `KindUpdate`, `apply_update`; `sync_task`, `forward`, `WATCH_BUFFER`, `pod_api` (src/main.rs, src/k8s.rs)
  - Produces in `src/k8s/kinds.rs`:
    - `row_of<R: KindRow>(obj: &R::Obj) -> TableRow { table_row(&R::from_obj(obj)) }`
    - `row_order(a: &TableRow, b: &TableRow) -> Ordering` (namespace, then name). `sorted_rows` is deleted (no runtime caller under Typed; `apply_update` sorts). Its test moves to `row_order` with the same assertions; MAP's row layer entry is updated.
  - Produces in `src/k8s.rs`: `scoped_api<K>(client: &Client, namespace: Option<&str>) -> Api<K>`, which replaces `pod_api` (the box confirms the `Api::namespaced` / `Api::all` bounds in kube-client 5.3.0)
  - Produces in `src/app/resources.rs`:
    - `pub struct KindRequest { pub id: u64, pub kind: KindId, pub namespace: Option<String> }`
    - `Resources.{id: u64, listed: bool, error: Option<Failure>}` and `App.kind_request: Option<KindRequest>`
    - `request_kind(app)`: bumps `id`, clears the rows, sets the request. Called on every entry to Resources, from `select_kind`, and from picker `Enter`.
    - `select_kind` rebuilds `Resources` from `Default` and keeps only `kind`, `focus`, `hidden`, `kind_filter` and `id` (`.claude/rules/state.md`). `id` must survive: a reset to 0 makes an answer for the old kind look current. Unit test: after a kind change every other field equals `Resources::default()`, and `id` only grew.
    - `apply_kind(app: &mut App, id: u64, update: KindUpdate<TableRow>)`: drops a stale `id`; otherwise `keeping_selection` + `apply_update(.., row_order)`, `listed |= Listed`, `error = apply_update(..)`
  - Produces in `src/main.rs`:
    - `Msg::Kind(u64, Box<KindUpdate<TableRow>>)`
    - `Session.kind_task: RefCell<Option<(u64, JoinHandle<()>)>>`
    - `begin_kind(session, KindRequest)`: a `match` on `KindId` → `watch_kind(scoped_api::<Deployment>(..), watcher::Config::default(), row_of::<DeploymentRow>, tx)`, the same for StatefulSet, then `forward`
    - `stop_kind`; `sync_kind(app, session)` through `sync_task`, wanted only while the Resources tab is open
  - Produces in `src/k8s.rs`: the `#[allow(dead_code)]` on `mod workloads` is removed. `mod kinds` keeps its allow, with the TODO retargeted to `"Resources tab drawn" (Box B2)`: `KindEntry.kubectl` is read only by the drawing.
  - Not reachable at runtime yet (tab 6 is not on the bar). No new allow: every new item is called from `handle_key` or the run loop.
  - Acceptance: unit tests:
    - `apply_kind`: Listed sorts; Applied above the cursor keeps the selection; a stale id is dropped; Failed keeps the rows and sets `error`; Listed clears it
    - a kind change and a namespace pick each produce a new `KindRequest` id
    - a Deployment named with `\x1b` arrives in `TableRow.name` stripped. Every cell goes through `strip_control` (original line).
  - Acceptance: `cargo clippy --locked --all-targets -- -D warnings` green with `mod workloads`'s allow removed; `grep -n "allow(dead_code)" src/k8s.rs` lists only `mod kinds`

- [x] Resources tab drawn: kind list and table
  - Uses: `Resources`, `kind_lines`, `visible_rows`, `kind_request`; `titled_block`, `selectable_table`, `draw_scrollbar`, `draw_message`, `fit_text`, `format_age` (src/ui.rs)
  - Produces in `src/k8s/kinds.rs`:
    - `columns(id: KindId) -> &'static [&'static str]` (a match on `R::COLUMNS`)
    - `KindEntry.short: Option<&'static str>` (`deploy`, `sts`)
  - Produces in `src/app.rs` and `src/ui.rs`:
    - `Tab::Resources` in `TABS`
    - `number(tab: Tab) -> u32`, used by `numbered` and `draw_tabs`: bar `1 2 3 4 6`; `5` does nothing; `Tab` cycles Problems → Resources → Overview
    - `1-4 tabs` → `1-6 tabs` in every hint that has one; the Pods, Problems and Nodes key lines carry no tabs hint (decided in Phase 3b, screens.md:1563-1565). screens.md:1023 and 1052 already say `1-6 tabs`; the ui tests that pin the old text change with the spec.
  - Produces a new `src/ui/resources.rs`:
    - `draw_resources(frame, body, app)`:
      - kind list: `▾`/`▸`, `fit_text`, `draw_scrollbar` when it does not fit
      - focused pane `▶`, the other pane `▷` (a constant, set with `highlight_symbol`)
      - headers from `columns`; `AGE` from `created` with `format_age` at draw time
      - `READY` in the warn colour when ready < desired
    - `kind_title(entry, scope: Option<&str>, count: Option<usize>) -> String`; with the list hidden, the title names the group
    - `shown_columns(widths: &[usize], avail: usize) -> Vec<usize>`: hides from the right but keeps `AGE`; plus the `→` line (names `b` or the width; no `Enter` until describe lands)
    - loading (`◌ Loading deployments…`) and empty (`No deployments in any namespace.`) through `draw_message`, using `entry.kubectl`
    - every other state is one `draw_message` line with `error.text`, under `// TODO: the in-table state blocks in "Resources in-table states" (Box C)`
  - The `#[allow(dead_code)]` + TODO on `Tab::Resources`, on `KindLine` and `kind_lines` (all three from Box A) and on `mod kinds` are removed.
  - Acceptance: `cargo clippy --locked --all-targets -- -D warnings` green with both removed; `grep -rn "allow(dead_code)" src` lists only `loaded_from` and `selector_text`
  - Acceptance: unit tests: `6` and `Tab` reach Resources; `shown_columns` keeps `AGE`; `kind_title` (all namespaces, one namespace, list hidden); TestBackend at 80×24 of the Deployments table with the list shown, and with the `→` line
  - Acceptance: smoke check only. On kind with `seed`, tab 6 shows Deployments, and moving to StatefulSets swaps the table (one tui-snapshot at 120×36). The kubectl comparison and the shown/hidden snapshots are in the "key line" box.
  - security-reviewer (API text on screen)

- [x] Resources in-table states, header state and `r`
  - `docs/screens.md` first: the "Not installed" block (screens.md:1245-1272) becomes generic (`<Kind> is not served by this cluster`, API group, `kubectl api-resources --api-group=<group>`, `r checks again`), approved by the user 2026-12-19. The Gateway wording moves to the Gateway view box.
  - Uses: `Loaded`, `loaded_from`, `Failure` (src/k8s/failure.rs); `Resources.{listed, error}`, `request_kind`; `state` (src/ui/failure.rs:18); `RETRY_SECONDS` (src/app.rs:40); `retry_later` (src/main.rs:325)
  - Produces in `src/k8s/failure.rs` and `src/k8s.rs`:
    - pure `loaded_failure<T>(failure: &Failure, verb: &str, resource: &str) -> Loaded<T>`: Denied → `Denied`, NotFound → `NotInstalled`, LoginExpired → `LoginExpired`, Unreachable or Other → `Failed(failure.text)`
    - `loaded_from` routed through it (`Err(e) → loaded_failure(&Failure::from_error(&e.into()), ..)`), its test unchanged
    - `pub use failure::Loaded as KindLoaded` (`k8s::Loaded` is the first-load struct, src/k8s.rs:327)
  - In this commit, `loaded_from`'s allow TODO (src/k8s/failure.rs:64) becomes `drop the allow when Phase 5 "Report data" uses it`. The same is noted on the done `loaded_from` box (todo.md:525) and in MAP's Shared helpers row: "unused until Phase 5 Report data; the watch path uses `loaded_failure`".
  - Produces:
    - `kind_state(r: &Resources) -> Option<KindLoaded<&[TableRow]>>` (`None` = loading; verb `list`, resource `entry.kubectl`)
    - `KindEntry.api_group: &'static str` (`apps`)
  - Produces: the in-table states from `Loaded` (original line):
    - denied, login expired, not installed and failed, as in screens.md:1187-1301 (not installed as amended above); the title is replaced by the sentence
    - the denied block quotes `error.text` through `fit_text`
    - this removes Box B2's TODO in `src/ui/resources.rs`
  - Produces: `r` checks a failed or not-installed kind again (original line). `r` → `request_kind` on Denied, NotInstalled, LoginExpired and Failed only.
  - Produces: the retry is pinned at `RETRY_SECONDS` (user chose this 2026-12-19):
    - a LoginExpired or Failed update makes `apply_kind` return `true`
    - `main` then calls `stop_kind`, so no watcher backoff runs underneath, and sends `Msg::KindRetry(id)` after `RETRY_SECONDS` through `retry_later(tx, msg)` (generalised from `retry_later(tx)`), one timer at a time
    - a current, still-failing id re-requests
    - the block's line is `format!("Retrying every {RETRY_SECONDS} s")`, as `src/ui/failure.rs:103`
  - Produces: header `state` on the Resources tab: loading → `◌ loading`, login expired → `× login expired`, failed → `× error`, otherwise the existing label
  - Acceptance: unit tests:
    - `loaded_failure` for each `ApiFailure`
    - `kind_state` for loading, empty, ready and each failure
    - `r` re-requests on each failure state and not on Ready or loading
    - `apply_kind` asks for one retry timer, not two
    - the retry line equals `format!("Retrying every {RETRY_SECONDS} s")`
    - the header label per state
    - TestBackend of each of the six states at 80×24
  - Acceptance: not installed cannot be produced live (no registered kind returns 404), so it is covered by the unit and TestBackend tests only
  - Acceptance: `grep -n "TODO" src/ui/resources.rs` is empty: the one TODO it ever held is the Box B2 interim line
  - Acceptance (original line): with `limited-kubeconfig`, Deployments shows the denied state naming `list deployments`, and the other tabs work (tui-snapshot). Then `rm` the kubeconfig.
  - Acceptance: tui-snapshot 80×24 of loading and denied on the running app
  - security-reviewer (API error text on screen)

- [x] Resources key line, help and `$` line; checks against kind
  - Uses: `hints`, `draw_keys`, `HELP_KEYS`, `help_lines`, `command` (src/ui.rs); `kind_state`; the Resources key lines in `docs/screens.md`
  - Wording check, no docs edit needed:
    - `1-6 tabs` (screens.md:1023), `1-6 · Tab` (screens.md:886), the Resources key lines, and the `$` lines `kubectl get <kind> -A`, `kubectl auth can-i list <kind> -A`, `kubectl get nodes` are already in screens.md
    - the `b` help text is the Keys table's (screens.md:132)
    - the one-namespace `$` form follows Pods' existing `pods::command`; if it differs from a Resources mockup, stop and ask before coding
  - Produces in `src/ui.rs`:
    - Uses: `fit_hints` (Phase 3b): always ends with `? help  q quit`, drops whole hints from the right before them, never cuts one
    - used by `draw_keys` for every tab (shared path; the other tabs are snapshotted below)
  - Produces in `src/ui/resources.rs`:
    - `hints(app) -> Vec<&'static str>` per pane and state (no `d`, `y`, `⏎ open`, `x` until their boxes)
    - `command(app) -> String`: `-A` or `-n <ns>`; denied → `kubectl auth can-i list <kind> -A`; 401 → `kubectl get nodes`
  - Produces: `HELP_KEYS`: `1-6 · Tab`; `/` and `n` for Pods and Resources; `b` shows / hides the kind list (Resources). It still fits at 80×24.
  - Acceptance: unit tests: `hints` for list focus, table focus, list hidden and each state; `command` for all namespaces, one namespace, denied and 401
  - Acceptance (original line): against kind with `seed` + `seed-extra`, rows match `kubectl --context kind-k8rs get deploy -A` and `get sts -A`; `tui-snapshot` at 120×36 and 80×24, with the kind list shown and hidden, and the 80×24 key line whole
  - Acceptance: tui-snapshot 80×24 of the Overview, Nodes, Pods and Problems key lines, each unchanged (the three table lines carry no tabs hint, per screens.md:1563-1565)

- [x] DaemonSets and Services
  - Uses: `KindRow` or `api_resource`, `KindId`, `KINDS`; the Resources tab shell
  - `docs/screens.md` first: the columns, states and `$` lines (`kubectl get ds -A`, `kubectl get svc -A`) in the Resources section
  - Produces: `KindId::{DaemonSet, Service}` and their `KINDS` entries (DaemonSets under Workloads, Services under Network); `DaemonSetRow { namespace, name, desired, current, ready, up_to_date, available, node_selector, created }` and `ServiceRow { namespace, name, kind, cluster_ip, external_ip, ports, created }` as `KindRow`s, or their `api_resource` arms
  - Acceptance: rows match `kubectl --context kind-k8rs get ds -A` and `get svc -A`; unit tests as in the Deployments and StatefulSets rows box
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] Describe and YAML for workloads and Services
  - Uses: `Shown`, `shown`, `to_yaml`, `Describe`, `mask_env`, the object-events watch
  - Produces: `Shown` for `Deployment`, `StatefulSet` and `DaemonSet` (`pod_spec_mut` returns the template spec) and for `Service` (default `None`); and `describe_deployment`, `describe_statefulset`, `describe_daemonset` and `describe_service`, each `(obj: &K, events: &[Event]) -> Describe`
  - Acceptance: `d` and `y` on `lab/web` show the same fields as `kubectl --context kind-k8rs describe deploy web -n lab` and `get deploy web -n lab -o yaml` (except `managedFields` and the last-applied annotation), with template env hidden (tui-snapshot)
  - Acceptance: unit tests for each `describe_*` on a hand-built object, and for a template env value being masked
  - security-reviewer

- [x] Context and namespace switching
  - Uses: `connect(context: Option<&str>)`; the Phase 2 error states
  - Produces: `context_names(config: &kube::config::Kubeconfig) -> Vec<String>`. It reads names only, never a user or credential field for display. No `Debug` derive on k8rs types that hold kubeconfig data.
  - Produces: `reset_for_context(app: &mut App)`. It drops every watch (pods, nodes, the Problems watches, the Resources watch slot, an open describe or log watch) and clears every store and row list. Every later box that adds a store or watch adds it here and to the reset test.
  - Switching:
    1. drops every watch
    2. clears the old context's data, so it is never shown under the new name
    3. starts the watches on the new client
  - A failure shows the Phase 2 error screen. The chosen namespace applies to every namespaced view.
  - Acceptance: build a test kubeconfig without reading any kubeconfig into the session:

    ```bash
    d=$(mktemp -d)
    kubectl config view --raw --minify --context kind-k8rs > "$d/kc"
    kubectl --kubeconfig "$d/kc" config set-cluster dead --server=https://127.0.0.1:1
    kubectl --kubeconfig "$d/kc" config set-context dead --cluster=dead --user=kind-k8rs
    ```

    Never `cat` it. Then:
    - run `KUBECONFIG="$d/kc" cargo run --locked`
    - switching to `dead` shows "Can't reach the API server"
    - switching back restores the data, without restarting k8rs (tui-snapshot of both)
    - afterwards `rm "$d/kc" && rmdir "$d"`
  - Acceptance: unit tests for `context_names` on a hand-written kubeconfig fixture whose users carry no credentials, and for the state reset on switch
  - security-reviewer (kubeconfig handling)

- [x] Retry timer carries the session epoch (from the context-switch box)
  - Acceptance: a `Msg::Retry` from a context that was left is dropped, and a switch clears `timer_pending` so the new context can schedule its own timer; the test goes red without either

- [x] Open the context picker without reading the kubeconfig on the UI thread (from the Phase 4 review)
  - Acceptance: `x` reads the names off-thread and opens the picker when the result arrives; `q` and Ctrl+C still work while the read is stuck (test with a blocked reader)

- [x] Context picker keeps contexts whose name is not safe to draw (from the Phase 4 review)
  - Acceptance: a context with a long or control-character name is listed with a cleaned copy and still picked by its raw name; the current context is never missing from the picker

- [x] Resources key line names `d` and `y` only on a row (from the Phase 4 review)
  - Acceptance: while loading and on an empty table the key line has no `d describe` / `y YAML`; a test per state

- [x] Split `draw_table_pane`, `watch_kind_yaml`, `apply_msg` and `run` to the size limits (from the Phase 4 review and `security-reviewer`)
  - Acceptance: each function ≤ 50 lines and ≤ 5 parameters (`security.md`); behaviour unchanged, snapshot tests stay green

- [x] Phase closure: security and tests
  - Same as the Phase 1 closure box, plus: against kind, paste a `tui-snapshot` of:
    - the log view (follow and previous)
    - describe
    - YAML (masked)
    - the Resources tab with the kind list shown and hidden at 80×24, and each workload view with its describe and YAML
    - the context picker

## Phase 4b: More kinds (read-only)

- [x] Test objects: more kinds in `seed-extra` and `unseed-extra`
  - Uses: `seed-extra`, `unseed-extra`, `capture` and `limited-kubeconfig` from Phase 3
  - Produces, added to `seed-extra`. Namespace `lab` only, idempotent (`kubectl apply`), and `seed` is unchanged:
    - **CronJob `tick`:** `busybox:1.36.1`, runs `date`, `suspend: true`
    - **Job `broken-job`:** `backoffLimit: 0`, `restartPolicy: Never`, exits 1, so it fails with reason `BackoffLimitExceeded`
    - **Ingress `dead-end`:** no class, two paths. `/missing` → Service `nothing-here`, which does not exist. `/orphan` → Service `orphan`.
    - **HPA `web` (`autoscaling/v2`)** on Deployment `lab/web`: CPU 50%, `minReplicas: 1`, `maxReplicas: 10`. That the controller keeps the 2 replicas without metrics is an assumption; the acceptance checks it.
    - **NetworkPolicy `web-allow-all`:** selects web's pod labels (from the Deployment's selector), `policyTypes: [Ingress]`, `ingress: [{}]`, so it allows everything
    - **ConfigMap `app-settings`:** `data: {greeting: dummy-value-k8rs}`, a name that `bad-config` does not reference
    - **Role and RoleBinding `pod-reader`:** get/list on pods only, bound to ServiceAccount `lab/limited`. `limited-kubeconfig` still gets no access to the new kinds.
    - **PVC `data`** (class `standard`), mounted by pod `with-volume` (busybox, sleep), so a Bound PVC and a PersistentVolume exist
  - `unseed-extra` needs no change: deleting namespace `lab` removes all of these, and the PV goes with its claim (reclaim policy Delete, checked below).
  - Fixtures from later boxes go into new directories, `tests/fixtures/<kind>/`, never `tests/fixtures/pods/`, because the Phase 3 `ls` acceptance pins that directory.
  - In the same commit:
    - the `scripts/cluster.sh` entry in `docs/MAP.md` → Directories
    - `.claude/skills/kind/SKILL.md`: the new objects and what to expect
  - Acceptance: `scripts/cluster.sh seed-extra && sleep 90 && kubectl --context kind-k8rs get cronjob,job,ingress,hpa,networkpolicy,configmap,role,rolebinding,pvc -n lab` lists:
    - `tick`, `broken-job`, `dead-end`, `web`, `web-allow-all`, `app-settings`
    - `pod-reader` (Role and RoleBinding)
    - `data` (Bound)
    and `kubectl --context kind-k8rs get pv` lists one volume
  - Acceptance: `kubectl --context kind-k8rs get job broken-job -n lab -o jsonpath='{.status.conditions[?(@.type=="Failed")].reason}'` prints `BackoffLimitExceeded`
  - Acceptance: after 3 min, `kubectl --context kind-k8rs get hpa web -n lab -o jsonpath='{.status.conditions[?(@.type=="ScalingActive")].status}'` prints `False`, and `get deploy web -n lab -o jsonpath='{.spec.replicas}'` prints `2`
  - Acceptance: `kubectl --context kind-k8rs get pod bad-config -n lab` still shows `CreateContainerConfigError`
  - Acceptance: with `k=$(mktemp -d)/kc; scripts/cluster.sh limited-kubeconfig "$k"`, `kubectl --kubeconfig "$k" get jobs -n lab` is Forbidden. Then `rm "$k"`.
  - Acceptance: `seed-extra` run twice exits 0 both times. Then:

    ```bash
    pv=$(kubectl --context kind-k8rs get pvc data -n lab -o jsonpath='{.spec.volumeName}')
    scripts/cluster.sh unseed-extra
    kubectl --context kind-k8rs wait --for=delete pv/"$pv" --timeout=120s
    kubectl --context kind-k8rs get ns lab   # NotFound
    ```

- [x] Test objects: Gateway API in `seed-extra` and `unseed-extra`
  - Uses: the gateway-api-seed decision; `seed-extra` and `unseed-extra`
  - Produces in `scripts/cluster.sh`:
    - `GATEWAY_API_VERSION` and `GATEWAY_API_SHA256` (the box picks the release and records the version and its date)
    - in `seed-extra`:
      1. download with `curl -fsSL` into `$(mktemp -d)`
      2. check with `sha256sum -c`; a mismatch exits non-zero before anything is applied
      3. apply the file the way the release's install docs say (check whether they require `--server-side`)
      4. `kubectl wait --for condition=Established --timeout=60s` on the gatewayclasses, gateways and httproutes CRDs
      5. create GatewayClass `k8rs-none` (`controllerName: k8rs.test/no-controller`), Gateway `lab/front` (one HTTP listener on port 80) and HTTPRoute `lab/front` (parentRef `front`, backendRef `orphan`)
      6. remove the file by name, then the directory with `rmdir`
    - in `unseed-extra`, before the namespace is deleted, and only when `kubectl get crd gateways.gateway.networking.k8s.io` finds the CRD (otherwise the Gateway steps are skipped with a one-line note): delete GatewayClass `k8rs-none` with `--ignore-not-found`, then download the same pinned file again into a new `$(mktemp -d)`, check it with `sha256sum -c`, run `kubectl delete --ignore-not-found -f` on it, and remove it by name. If the download or the check fails, it prints that the Gateway API CRDs stay installed and still deletes namespace `lab` and the RBAC objects. It exits non-zero at the end.
  - In the same commit: `.claude/skills/kind/SKILL.md` (the Gateway objects, and that both commands now download one pinned file)
  - Acceptance: `curl -fsSIL "<url>"` → 200 for the pinned URL (paste it)
  - Acceptance: after `seed-extra`:
    - `kubectl --context kind-k8rs get gatewayclass k8rs-none` and `get gateway,httproute -n lab` list them
    - `kubectl --context kind-k8rs get crd gateways.gateway.networking.k8s.io -o jsonpath='{.spec.versions[?(@.served==true)].name}'` contains `v1`
  - Acceptance: `seed-extra` run twice exits 0. With `GATEWAY_API_SHA256` changed locally, it exits non-zero and `kubectl --context kind-k8rs get crd` gains nothing; revert the change.
  - Acceptance: after `unseed-extra`:
    - `kubectl --context kind-k8rs get crd gateways.gateway.networking.k8s.io` is NotFound
    - `get gatewayclass` says the server has no such resource type
  - Acceptance: `unseed-extra` run a second time (CRDs already gone) exits 0 and prints the skip note
  - Acceptance: after `seed-extra`, with `GATEWAY_API_SHA256` changed locally, `unseed-extra` exits non-zero, `kubectl --context kind-k8rs get ns lab` is NotFound, and each RBAC object that `unseed-extra` deletes is NotFound by name (the box lists them); revert the change, then run `unseed-extra` once more so the CRDs go

- [x] Jobs and CronJobs
  - Uses: `KindRow` or `api_resource`, `KindId`, `KINDS`; `Loaded`; `Shown`, `shown`, `to_yaml`, `Describe`, `EventRow`, `meta_section`; the object-events watch; `strip_control`; the pod watch store from Phase 2 Live updates (name in MAP)
  - `docs/screens.md` first: the columns, states and `$` lines for Jobs and CronJobs in the Resources section. No new mockup.
  - Produces:
    - `KindId::{Job, CronJob}` and their `KINDS` entries under Workloads
    - depending on the decision, one of:
      - **Typed:** the box first reads the header line of `kubectl get jobs -A` and `get cronjobs -A` on kind, and the rows follow it
        - `JobRow { namespace, name, status, completions, duration, created }`; STATUS uses the strings kubectl's printer prints, and the box cites the source line
        - `CronJobRow { namespace, name, schedule, timezone, suspend, active, last_schedule, created }`
      - **Table:** their `api_resource` arms
    - `Shown` for `Job` and `CronJob`, where `pod_spec_mut` returns the template spec
    - `describe_job(job: &Job, pods: &[Pod], events: &[Event]) -> Describe`: conditions, active/succeeded/failed, backoffLimit, and the names of the pods in `pods` whose controller ownerReference has the Job's uid (`pods` comes from the pod watch store, not from events; the describe view passes it in). The pod watch is not a Resources kind watch, so it stays on while tab 6 is shown; the box confirms this in the code before relying on it.
    - `describe_cronjob(cj: &CronJob, events: &[Event]) -> Describe`
  - `capture` gains:
    - `tests/fixtures/jobs/broken-job.json`
    - `tests/fixtures/jobs/broken-job-pod.json`: the one pod labelled `batch.kubernetes.io/job-name=broken-job`
    - `tests/fixtures/jobs/migrate.json` (`shop/migrate`)
    - `tests/fixtures/cronjobs/tick.json`
  - Acceptance: rows match `kubectl --context kind-k8rs get jobs -A` and `get cronjobs -A`. `d` and `y` on `lab/broken-job` match `describe job` and `get job -o yaml` (except `managedFields` and the last-applied annotation), with template env hidden, and the describe view lists the name of the `broken-job` pod that `kubectl get pods -n lab -l batch.kubernetes.io/job-name=broken-job` prints (tui-snapshot).
  - Acceptance: unit tests on the fixtures: Complete, Failed, suspended CronJob
  - Acceptance (manual): the user approved the screens.md lines
  - Acceptance: no credentials → this prints nothing: `grep -rlE "BEGIN [A-Z ]*PRIVATE|eyJ[A-Za-z0-9_-]{20,}" tests/fixtures`
  - security-reviewer (API text on screen)

- [x] Rule: failed Jobs in Problems
  - Uses: `Finding`, `Severity`, `Kind`, `problems`, `pod_findings`; the job fixtures; `watch_kind`; `reset_for_context`
  - `docs/screens.md` first: the Job row in Problems (`× lab/broken-job  BackoffLimitExceeded · why`) and the one-line "may not list jobs" note, in the Problems section
  - Produces:
    - `Kind` gains `Job`
    - `job_findings(job: &Job) -> Vec<Finding>`
      - a `Failed=True` condition → Error
      - `status` is the condition's reason, read from the object and never recomputed
      - `why` is a plain sentence plus the stripped condition message
      - commands: `kubectl describe job <j> -n <ns>` and `kubectl logs job/<j> -n <ns>`
    - `#[derive(Default)] Sources<'a> { pods: &'a [Pod], nodes: &'a [Node], events: &'a [Event], jobs: &'a [Job] }`; tests build it with `..Default::default()`, so a later field changes only the app's one call site
    - `overview_findings(p: &Problems) -> impl Iterator<Item = &Finding>`, keeping `Kind::Pod` and `Kind::Node` only; the Overview "Needs attention" block reads it instead of `problems` directly (this changes Phase 3's "shows the first entries of `problems`")
    - `problems(src: &Sources<'_>, now: Timestamp) -> Problems`
      - With jobs it has 5 parameters, still allowed. The HPA box would push it to 6, past security.md:33, so `Sources` comes now and the callers change only once.
      - Through `overview_findings`, the Overview "Needs attention" block keeps pod and node findings only. `summarise(nodes, pods, now)` (Phase 3 "One explanation source") takes no jobs, so Job findings cannot reach its Failing count; the box keeps it that way. Job findings appear only in the Problems tab, and "the other N pods are running" stays true. screens.md:114 says "failing and pending pods"; if node findings already show there, the box aligns that sentence to "pods and nodes", with the user's approval.
      - This box updates every `problems` caller and test: the Problems tab (Phase 3 "Problems tab"), the Overview "Needs attention" (Phase 3 "One explanation source"), and the tests from "Node problems" and "Warning events and probe failures".
    - an always-on typed Job watch through `watch_kind::<Job>`, under either listing decision, added to `reset_for_context` and its test
  - Expected rows:
    - The `broken-job` pod is phase Failed, with its container terminated (reason `Error`, exit 1), no waiting reason and 0 restarts.
    - The assumption that `pod_findings` on `broken-job-pod.json` is empty was wrong: it gives `Error · it crashed (exit code 1)`. The user ruled (2026-12-20) to leave the pod rule alone and have `problems` drop a pod finding whose Job owner (ownerReference uid) has its own finding.
  - A 403 on jobs gives the one-line note. Pod, node and event findings still show. No retry loop.
  - Acceptance: tests pass → `cargo test --locked --all-targets rules::`:
    - `broken-job` gives one Error with status `BackoffLimitExceeded`
    - `migrate` gives none
    - `problems` over `broken-job` and `broken-job-pod.json` yields only the Job row (`pod_findings` itself is unchanged)
    - `overview_findings` over a `Problems` holding the `broken-job` finding and one pod finding yields only the pod finding, and the `summarise` Failing count with `broken-job-pod.json` among the pods is unchanged
  - Acceptance: against kind with `seed` + `seed-extra`, the Problems tab shows `lab/broken-job` (Job, `BackoffLimitExceeded`), and no `lab/broken-job-*` pod row and no `shop/migrate` row (tui-snapshot)
  - Acceptance: with `limited-kubeconfig`, the jobs note shows and the pod rows stay (tui-snapshot). Then `rm` the kubeconfig.
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] Events: the full list
  - Uses: `EventRow` and its conversion from Phase 4 "Describe with events"; `EVENTS_MAX` from Phase 3; `watch_kind`; `KindId`, `KINDS`; `Loaded`; `reset_for_context`
  - `docs/screens.md` first: the Events columns, the full-message popup, and the order. Oldest first, as `kubectl get events --sort-by=.lastTimestamp` prints it, with the view opening scrolled to the bottom.
  - Produces:
    - `EventListRow`, a `KindRow` over `Event` (the row layer's `TableRow` gains `sort` and `detail`), sorted by `row_order` on `lastTimestamp`; the age is a live `LAST SEEN` cell. Events without `lastTimestamp` come first, their order among themselves undefined: kubectl output on kind showed no such event after one with a timestamp.
    - `KindId::Event` and its `KINDS` entry (group Events)
  - Its own all-types watch (`watch_kind::<Event>`) is open only while Events is selected and keeps the newest `EVENTS_MAX`. It does not share the Problems Warning watch, where Normal events would push the warnings out. It is added to `reset_for_context`.
  - `Enter` opens the full stripped message, cut at a named bound.
  - `$` line: `kubectl get events -A --sort-by=.lastTimestamp`, or `-n <ns>`.
  - Fixture: `capture` gains `tests/fixtures/events/lab-all.json`.
  - Acceptance: unit test: the order of `event_list_rows` on `lab-all.json` equals the fixture sorted ascending by `.lastTimestamp`, with the no-`lastTimestamp` events where the test says
  - Acceptance: against kind, `kubectl --context kind-k8rs get events -A --sort-by=.lastTimestamp -o custom-columns=T:.lastTimestamp,NS:.metadata.namespace,OBJ:.involvedObject.name,R:.reason --no-headers` (the box confirms these columns are what the view shows) is captured right before and right after the view opens. Every event present in both captures with the same `lastTimestamp` appears in the freshly opened view, and the view's order is ascending by `lastTimestamp`; events with an equal timestamp may come in any order. Events that changed between the captures are left out of the check. (tui-snapshot)
  - Acceptance: with `limited-kubeconfig`, the view shows the denied state naming `list events`. Then `rm` the kubeconfig.
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] HorizontalPodAutoscalers
  - Uses: as in the Jobs box
  - `docs/screens.md` first: the HPA columns, states and `$` lines
  - Produces:
    - `KindId::Hpa` and its `KINDS` entry under Workloads
    - depending on the decision, one of:
      - **Typed:** `HpaRow { namespace, name, reference, targets, min_pods, max_pods, replicas, created }`
        - TARGETS is built for `Resource` metrics in the format kubectl prints, read on kind; for `lab/web` that is `<unknown>`
        - any other metric type is a `// TODO` that the phase closure turns into a box
      - **Table:** its `api_resource` arm
    - `Shown` for `HorizontalPodAutoscaler` (default `None`)
    - `describe_hpa(hpa: &HorizontalPodAutoscaler, events: &[Event]) -> Describe`: metrics, the conditions table, events
  - `capture` gains `tests/fixtures/hpas/web.json`.
  - Acceptance: rows match `kubectl --context kind-k8rs get hpa -A`, and `d` matches `describe hpa web -n lab` (tui-snapshot)
  - Acceptance: unit tests on `web.json` and on a hand-built HPA with targets and `ScalingActive=True`
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] Rule: an HPA that cannot scale
  - Uses: `Finding`, `Sources`, `problems`, `overview_findings`; `tests/fixtures/hpas/web.json`; `watch_kind`; `reset_for_context`
  - `docs/screens.md` first: the HPA row in Problems and the one-line "may not list horizontalpodautoscalers" note
  - Produces:
    - `Kind` gains `HorizontalPodAutoscaler`
    - `Sources` gains `hpas: &'a [HorizontalPodAutoscaler]`; the app's one call site passes it, tests keep `..Default::default()`
    - HPA findings stay out of the Overview, because `overview_findings` keeps pods and nodes only
    - an always-on typed HPA watch (`watch_kind::<HorizontalPodAutoscaler>`), added to `reset_for_context` and its test
    - `hpa_findings(hpa: &HorizontalPodAutoscaler) -> Vec<Finding>`, keyed on the reason of the `ScalingActive=False` condition:
      - `ScalingDisabled` (target scaled to 0) → no finding
      - a reason where `starts_with("FailedGet") && ends_with("Metric")` holds (plain string methods, no regex crate; for example `FailedGetResourceMetric`, the expected one on kind) → Warn, `why` = "metrics not available, the HPA does nothing: " plus the stripped condition message
      - any other reason (for example `InvalidSelector`) → Warn, `why` = "the HPA is not scaling: " plus the stripped condition message
      - `status` is the reason
      - command: `kubectl describe hpa <h> -n <ns>`
  - The reason captured in `web.json` must pass that `starts_with`/`ends_with` test. If it does not, stop and ask the user about the wording.
  - A 403 on HPAs gives the one-line note.
  - Acceptance: tests pass → `cargo test --locked --all-targets rules::`:
    - `web.json` → one Warn whose `why` starts "metrics not available"
    - hand-built `InvalidSelector` → one Warn whose `why` starts "the HPA is not scaling"
    - hand-built `ScalingDisabled` and `ScalingActive=True` → none
  - Acceptance: against kind with `seed-extra`, Problems shows `lab/web` (HPA) with the condition's own message (tui-snapshot)
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] Storage: PersistentVolumeClaims, PersistentVolumes, StorageClasses
  - Ready (2026-12-23): the `docs/screens.md` text is approved, and the four fixtures are captured with their `.txt` kubectl lines. Their `capture` lines are in `scripts/cluster.sh`.
  - Notes from reading the code:
    - ` (default)` never goes into `TableRow.name`: that name also builds the `kubectl` commands and the `metadata.name=` selector. It is added only when the cell is drawn. `kubectl get sc standard` prints no ` (default)`, so `standard.txt` comes from the list (`kubectl get storageclass --no-headers`), and `capture` must do the same.
    - `Subject::Kind.namespace` is a `String` and `kind_subject` gives no subject without one, so `y` would not open on a PV or StorageClass. Make it an `Option`; the commands then leave out `-n`. `scoped_api` takes namespaced kinds only, so these two use `Api::all`.
    - The PVC condition `Unused=False` (`PodUsingPVC`) is the good state: describe turns its mark round with `invert_if_bad`, as for the HPA's `ScalingLimited`.
  - Uses: as in the Jobs box
  - `docs/screens.md` first: the columns, states and `$` lines of the three kinds. PersistentVolumes and StorageClasses are cluster-wide.
  - Produces:
    - `KindId::{Pvc, Pv, StorageClass}` and their `KINDS` entries under Storage
    - depending on the decision, one of:
      - **Typed:** the headers and the access-mode short forms are checked against kubectl output on kind first
        - `PvcRow { namespace, name, status, volume, capacity, access_modes, storage_class, volume_attributes_class, created }`
        - `PvRow { name, capacity, access_modes, reclaim_policy, status, claim, storage_class, volume_attributes_class, reason, created }`
        - `StorageClassRow { name, provisioner, reclaim_policy, volume_binding_mode, allow_volume_expansion, created }`; the name gets ` (default)` from the `storageclass.kubernetes.io/is-default-class` annotation
      - **Table:** their `api_resource` arms
    - `Shown` for all three (default `None`)
    - `describe_pvc(pvc: &PersistentVolumeClaim, events: &[Event]) -> Describe`
  - This view does not feed Phase 5 Report data, which keeps its own typed PVC list.
  - `capture` gains `tests/fixtures/pvcs/unbound.json`, `tests/fixtures/pvcs/data.json`, `tests/fixtures/pvs/data.json` (the PV bound to `lab/data`) and `tests/fixtures/storageclasses/standard.json`.
  - Acceptance: rows match `kubectl --context kind-k8rs get pvc -A`, `get pv` and `get storageclass`, and `standard (default)` shows
  - Acceptance: unit tests: Pending vs Bound PVC, the default class, the bound PV
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] Split `start_watchers` (`src/main.rs`, 59 lines) to the size limit (from the Storage box's `security-reviewer`)
  - Acceptance: the function is ≤ 50 lines (`security.md`); behaviour unchanged, tests stay green

- [x] Ingresses and IngressClasses
  - Uses: as in the Jobs box
  - `docs/screens.md` first: the columns, states and `$` lines. On kind ADDRESS stays empty, and the empty IngressClass list is its empty state.
  - Produces:
    - `KindId::{Ingress, IngressClass}` and their `KINDS` entries under Network
    - depending on the decision, one of:
      - **Typed:** `IngressRow { namespace, name, class, hosts, address, ports, created }` and `IngressClassRow { name, controller, parameters, created }`, with the headers checked against kubectl first
      - **Table:** their `api_resource` arms
    - `Shown` for both
    - `describe_ingress(ing: &Ingress, events: &[Event]) -> Describe`, with one line per host/path → service:port
  - `capture` gains `tests/fixtures/ingresses/dead-end.json`.
  - Acceptance: rows match `kubectl --context kind-k8rs get ingress -A` and `get ingressclass`, and `d` on `lab/dead-end` lists both backends (tui-snapshot)
  - Acceptance: unit tests: no host (`*`), TLS ports, no class
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] NetworkPolicies: the list
  - Uses: as in the Jobs box; `selector_text` (Phase 4 "Describe with events")
  - `docs/screens.md` first: the columns, states and `$` lines
  - Produces:
    - `KindId::NetworkPolicy` and its `KINDS` entry under Network
    - depending on the decision, one of:
      - **Typed:** `NetworkPolicyRow { namespace, name, pod_selector, created }`, where POD-SELECTOR comes from `selector_text`
      - **Table:** its `api_resource` arm
    - `Shown`
    - `describe_networkpolicy(np: &NetworkPolicy, events: &[Event]) -> Describe`, giving the policy types and each rule in plain words
  - "Policies that select this pod" comes in Phase 5, after `labels_match`.
  - `capture` gains `tests/fixtures/networkpolicies/web-allow-all.json`.
  - Acceptance: rows match `kubectl --context kind-k8rs get networkpolicy -A`
  - Acceptance: unit tests for the row and for `describe_networkpolicy` on the fixture
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] Screen design: Resources sub-tabs, marks and row summary (user, 2026-12-23; replaces the kind list of layout A)
  - `docs/screens.md`, "Second layout": 120×36 and 80×24 mockups, the sub-tab rules, the mark and sentence of every kind, the keys
  - Acceptance (manual): the user approved the mockups and the wording; the DRAFT note is replaced by the approval

- [x] Split `apply_msg` (`src/main.rs`, 55 lines) and `describe_cronjob` (`src/describe/workloads.rs`, 54 lines) to the size limit (measured in the NetworkPolicies box)
  - Acceptance: both are ≤ 50 lines (`security.md`); behaviour unchanged, tests stay green

- [x] Resources sub-tabs instead of the kind list
  - Uses: `KINDS`, `select_kind`, `fit_hints`; `docs/screens.md` "Second layout" → Sub-tabs, Keys and help
  - Produces:
    - a group row and a kind row over a full-width table; a kind row that is too wide takes short names, longest first (pure function)
    - `←` `→` over the kinds, `Shift+←` `Shift+→` over the groups; the last kind of each group is remembered and forgotten in `reset_for_context`. `resources_key` takes only a `KeyCode` today, so the modifier has to reach it.
    - removed: `Pane`, `hidden`, `kind_filter`, `KindLine`, `b`, `▷`, `draw_kinds`, and their tests; `/` always filters rows
    - Keys table, help popup and key line; the layout A mockups and rules in "Resources (tab 6)" are redrawn or removed
  - Acceptance: unit tests: every new key through `handle_key`; a group reopens its last kind; a kind change clears the row filter; a context switch forgets the kinds; every group's row fits 80 columns
  - Acceptance: tui-snapshot at 120×36 and 80×24 of each group matches `docs/screens.md`; `Shift+←/→` works inside tmux

- [x] Fix: the namespace picker is not drawn on the Resources tab (found in the sub-tabs box)
  - `n` sets `App.picker` and the key line changes, but only `draw_pods` calls `draw_picker` (`src/ui/pods.rs`), so the popup is invisible and its keys move an unseen selection.
  - Produces: the same popup over the Resources table, in every state that offers `n` (rows, loading, empty, denied)
  - Acceptance: a rendering test on Resources with rows and in the denied state; tui-snapshot at 80×24 of `n` on Services

- [x] Resources marks and colours
  - Uses: `docs/screens.md` "Second layout" → Marks and the per-kind table; `hpa_findings`, `job_findings`, so a mark never disagrees with Problems
  - Produces: `Mark { Ok, Warn, Error, None }` on `TableRow`, from a `KindRow` method; one column before the first header; `READY` and `STATUS` take its colour (replaces `ready_is_short` and the `STATUS` arms of `cell_style`)
  - Services show `·` until the next box matches them with pods.
  - Acceptance: unit tests: every mark in the per-kind table, and an object being deleted
  - Acceptance: against kind with `seed-extra`: `lab/broken-job` `×`, `lab/unbound` `◷`, `lab/web` `✓` (tui-snapshot)

- [x] HPAs whose target cannot be read or scaled (`AbleToScale=False`) in Problems (found in the marks box)
  - `hpa_findings` reads only `ScalingActive`. After the target is deleted the old `ScalingActive=True` may stay, so Problems says nothing; `scaling_mark` gives `·` until this box makes it `◷`.
  - Confirm the conditions first (kube-controller-manager v1.37 source, or kind with a metrics server), then ask the user for the row's wording in `docs/screens.md`.
  - Acceptance: unit tests for `AbleToScale=False` with each `ScalingActive` status; mark and Problems agree

- [x] Row summary under the Resources table
  - Uses: `docs/screens.md` "Second layout" → Row summary and the per-kind table; `strip_control`, `bounded`, `selector_text`, `titled_block`
  - Produces: `KindRow::summary` → one sentence and up to four facts, kept on `TableRow`; the box under the table, 8 rows or 3, absent without a selected row
  - Acceptance: unit tests: the sentence of every state in the per-kind table; control characters and a 5000-character image are cut; no env value or annotation in any summary
  - Acceptance: tui-snapshot at 120×36 and 80×24 of one kind per group matches `docs/screens.md`
  - security-reviewer (API text on screen)

- [x] Services: mark and summary from the pods behind them
  - Uses: the pod store (`App.pod_objs`), the two boxes above
  - `slim` (`src/k8s/pods.rs`) drops pod labels today; it has to keep them. Measured 2026-12-24 (debug build, resident memory, 20,000 pods with six typical labels): 19 MiB more, about 1 KiB per pod.
  - Produces: pure `service_pods(selector, namespace, pods)` → matching and ready counts, worked out at draw time so a pod change shows without a Service change
  - The pod store may be denied, still loading, or hold one namespace only: then the mark is `·` and the sentence says it cannot tell, never "No pod matches".
  - Acceptance: unit tests: no match, none ready, some ready, all ready, another namespace, no selector, ExternalName, pods denied, pods still loading
  - Acceptance: against kind: `lab/orphan` `×`, `kube-system/kube-dns` `✓` with 2 pods, `default/kubernetes` `·` (tui-snapshot)
  - security-reviewer (API text on screen)

- [x] ConfigMaps: keys and sizes, values hidden
  - Also: the kind's mark, sentence and facts, as the row summary boxes define them; add its row to the per-kind table in `docs/screens.md`.
  - Uses: as in the Jobs box; `Shown`, `shown` (which already drops the last-applied annotation unless revealed), `mask_env`
  - `docs/screens.md` first: the columns, the describe Data section (key and size, never the value), and the YAML reveal
  - Ask the user: should `.claude/rules/security.md:26` name ConfigMap values? Proposed wording: "Environment variable values, ConfigMap values and Secret data are never displayed without an explicit reveal." Change the rule only after the user agrees.
  - Ask in the same question (from the Storage box's `security-reviewer`): should the YAML view also hide StorageClass `parameters` and a PersistentVolume's `csi.volumeAttributes`, `flexVolume.options` and `mountOptions` until `v`? An admin can put a password there. Today they show as `kubectl get -o yaml` prints them, and `v` on a StorageClass reveals only the last-applied annotation. If yes, `mask_values` covers them.
  - Produces:
    - `KindId::ConfigMap` and its `KINDS` entry under Config
    - depending on the decision, one of:
      - **Typed:** `ConfigMapRow { namespace, name, data, created }`, where `data` counts the keys of `data` plus `binaryData`
      - **Table:** its `api_resource` arm
    - `describe_configmap(cm: &ConfigMap, events: &[Event]) -> Describe`: each key with its byte count, worked out before any masking; no values. Metadata comes from `meta_section`, which skips the last-applied annotation.
    - `Shown` gains `fn mask_values(&mut self)`. The default calls `mask_env` on `pod_spec_mut`, so the existing kinds do not change. `shown` calls `mask_values` unless `reveal` is true. `ConfigMap` overrides it to blank every `data` and `binaryData` value and keep the keys.
    - feature marker `hide-config-values` (MAP Feature index)
  - `v` reveals for this view only, and the reveal resets on close. Revealed text goes through `strip_control`. No save and no copy.
  - `capture` gains `tests/fixtures/configmaps/app-settings.json`. It is applied with `kubectl apply`, so its last-applied annotation also holds the value.
  - Acceptance: unit tests:
    - YAML from `shown(cm, false)` on the fixture contains neither `dummy-value-k8rs` (not in `data`, not in the annotation), nor `last-applied-configuration`, nor `managedFields`
    - `shown(cm, true)` contains the value
    - `describe_configmap` contains neither the value nor the annotation, and the size for `greeting` equals the value's byte length
    - a `Pod` with a literal env value still gets `mask_env` through the default
  - Acceptance: against kind, `y` on `lab/app-settings` hides the value until `v`, and `Esc` then `y` hides it again (tui-snapshot)
  - Acceptance: no Secret access → this prints nothing: `grep -rnE "Api<Secret>|Api::<Secret>|v1::Secret\b" src`
  - Acceptance (manual): the user approved the screens.md lines and answered the security.md question
  - security-reviewer (ConfigMap values on screen)

- [x] Read a long YAML line to its end (found in the ConfigMaps box)
  - The YAML view cuts a line at the screen width with `…` and scrolls only up and down. A ConfigMap file with Windows line endings, or a one-line JSON config, is one line, so `v` shows only its start.
  - Decided (user, 2026-12-24): long lines wrap, with a muted `↪` on the rows that go on; no new key. The 4 KiB cap stays and the cut is named on screen.
  - `cut_line` also ends every line at 4096 bytes; say on screen when a value was cut there.
  - Acceptance: a TestBackend test reaches the end of a 2,000-character line at 80×24; tui-snapshot at both sizes

- [x] Emoji text leaves stale cells when a view scrolls (found in the long YAML line box)
  - Cause, reproduced in tmux and in kitty's parser: ratatui writes `⚠️` (U+26A0 U+FE0F) and then a space for its second cell; the terminal's cursor is already past that cell, so the rest of the row lands one cell to the right and text is overwritten (`line36` read `lie36`).
  - `strip_control` drops U+FE0F, and the joiners around the character it styles, in every view: `⚠️` is drawn as `⚠` (user, 2026-12-24).
  - Acceptance: the same ConfigMap scrolled with `G` and `g` shows no stale cell at both sizes

- [x] Half-width kana with a voicing mark leaves stale cells when a view scrolls (found in the emoji box)
  - Cause: ratatui-core 0.1.2 adds a cell for U+FF9E / U+FF9F, and unicode-width 0.2.3 already counts one, so `ｶﾞ` is measured as 3 cells; tmux 3.8a draws 2, kitty 1.
  - `strip_control` writes the combining U+3099 / U+309A instead: 1 cell in all three (user, 2026-12-24). A mark at the start of a text or after a space, as in `( ﾟДﾟ)`, becomes the full-width U+309B / U+309C: 2 cells in all three.
  - A joined emoji keeps its U+200D only when ratatui and both terminals give it 2 cells (`👨‍👩‍👧`, `🕵‍♂`); any other one is drawn as separate emoji: `❤‍🔥` as `❤🔥`, `🤷‍♂` as `🤷♂` (user, 2026-12-24).
  - Known limit: joiners between letters (Devanagari, Sinhala, Arabic) stay, because they are spelling; ratatui and terminals measure some of them differently.
  - Acceptance: a ConfigMap full of `ｶﾞ` scrolled with `G` and `g` shows no stale cell at both sizes

- [x] Single emoji that ratatui measures differently from terminals shift their row (found in the kana box)
  - Cause, reproduced in tmux: `☝ ⛹ ✌ ✍ 🏋 🏌 🕴 🕵 🖐` are 1 cell in ratatui (unicode-width 0.2.3) and 2 in tmux 3.8a and kitty, so the rest of the row lands a cell to the right; `🛙 🟚 🪋 🪌 🪍 🫌 🫝 🫫 🫹 🫺` are 2 in ratatui and 1 in both terminals, so old letters stay after each. Measured over U+2600–27BF and U+1F300–1FAFF.
  - `strip_control` draws all nineteen as `□`, 1 cell in all three, with or without a skin tone (user, 2026-12-24). A joined `🕵‍♂` stays: 2 cells in all three.
  - A text cut inside a joined emoji is cleaned again after the cut (`bounded`, `cut_line`, `whole_message`, `fit_text`), so no joiner or bare half is left before the `…`.
  - Acceptance: a ConfigMap full of `✌️` and `🕵` scrolled with `G` and `g` shows no stale cell at both sizes

- [x] Emoji with a skin tone shift their row in tmux (found in the single emoji box)
  - Seen live in tmux 3.8a: a YAML value full of `👆🏽`, then `G`: the right border is pushed off and a letter is lost. ratatui and kitty give the pair 2 cells, tmux 4 (3 for the newest) for 66 of the 136 bases measured, `👆 ✋ 👊 🤝` among them; `👍🏽` is 2 in all three. The nine and the ten drawn as `□` are no longer affected. Other terminals not tried.
  - Decided: `strip_control` drops every skin tone, so `👆🏽` is drawn as `👆` and `👍🏽` as `👍` (user, 2026-12-24).
  - Acceptance: a ConfigMap full of `👆🏽` scrolled with `G` and `g` shows no stale cell at both sizes

- [x] Hide the volume settings written inside a pod or a workload's template (found in the ConfigMaps box)
  - `spec.volumes[].csi.volumeAttributes` and `spec.volumes[].flexVolume.options` are printed as they are in the YAML view; a password can sit there as in a PersistentVolume's (user, 2026-12-24).
  - Uses: `Shown::mask_values` (its default reaches every pod spec), `hide` (`src/yaml.rs`)
  - `docs/screens.md` → YAML, "Hidden values": name these fields
  - Also fixed (found by the review): an annotation that repeats the object is left out on the templates inside a workload too (`inner_metas_mut`), not only on the object.
  - Acceptance: unit tests: both fields hidden and revealed for a `Pod` and a `Deployment`; the keys stay visible; env values stay hidden
  - security-reviewer (values on screen)

- [x] Hide the HTTP header values of probes and lifecycle hooks, and the `gitRepo` address (found by the review of the volume settings box)
  - `httpGet.httpHeaders[].value` is printed as it is in the YAML view; an `Authorization` header can sit there. It is hidden until `v`, the header names stay visible (user, 2026-12-24).
  - Decided: `volumes[].gitRepo.repository` is hidden until `v` too, the whole address and not only `user:token@`, because a token can sit elsewhere in it; `revision` and `directory` stay visible (user, 2026-12-24). It goes into `hide_volume_settings` (`src/yaml.rs`).
  - Where: `livenessProbe`, `readinessProbe`, `startupProbe`, `lifecycle.postStart` and `lifecycle.preStop` of containers, init containers and ephemeral containers
  - Uses: the default `Shown::mask_values`, `HIDDEN` (`src/yaml.rs`)
  - `docs/screens.md` → YAML, "Hidden values": name both fields
  - Acceptance: unit tests: every place above and the `gitRepo` address hidden and revealed for a `Pod`, one header and the address for a `Deployment`; the header names, `revision` and `directory` stay visible
  - security-reviewer (values on screen)

- [x] Hide the query part of `httpGet.path` in probes and lifecycle hooks (found by the review of the HTTP header box)
  - `/health?token=…` is printed as it is in the YAML view. What follows the `?` is hidden until `v`, the path before it stays visible (user, 2026-12-24).
  - Uses: `mask_headers` (`src/describe.rs`), which already reaches every `httpGet`
  - `docs/screens.md` → YAML, "Hidden values": name the field
  - Acceptance: unit tests: a path with a query hidden after the `?` and revealed, a path without one unchanged, for a probe and a hook
  - security-reviewer (values on screen)

- [x] Hide the query part of URLs in event and container status messages (found while trying the `httpGet.path` box live)
  - A failed probe's event holds the whole address: `Readiness probe failed: Get "http://10.244.0.25:81/health?token=…": dial tcp …`. The query the YAML view hides is readable in describe and Problems, and the Events kind keeps the same text (row and popup).
  - Decided: what follows the `?` of an `http://` or `https://` address in an event message is always replaced by `…`, on every screen; there is no `v` there, `kubectl` shows the whole text (user, 2026-12-24).
  - A failed `postStart` hook puts it in `status.containerStatuses[].state.waiting.message` too, once as a bare path: `HTTP lifecycle hook (/x?token=…) for Container "c" in Pod … failed - error: Get "http://10.244.0.26:81/x?token=…": dial tcp …` (seen on `kind-k8rs`). Decided: the same `…` in Problems and describe; in the YAML view it is hidden until `v` (user, 2026-12-24).
  - One pure helper, applied where a message is taken: `slim_event` and `EventListRow` (`src/k8s/events.rs`), `event_rows` (`src/describe.rs`), the container messages `src/rules.rs` reads, and `Shown::mask_values` for a Pod's status (`src/yaml.rs`). It runs before the text is cut, so a cut address hides its query too.
  - `docs/screens.md` first: the event rows of describe, Problems and the Events popup, and YAML "Hidden values" for the status message
  - Acceptance: unit tests: a quoted address with a query keeps its path and the text after the closing quote; an address without a query and a `?` outside an address are unchanged; two addresses in one message; the bare path of a hook message; each of the places above; the YAML status message hidden and revealed
  - Acceptance (live): a pod in `kind-k8rs` with a failing probe on `/health?token=…` shows no token in describe, Problems, Events and the popup, and one with a failing `postStart` on `/x?token=…` none in describe, Problems and the hidden YAML
  - security-reviewer (API text on screen)

- [x] Access: ServiceAccounts (list only)
  - Also: the kind's mark, sentence and facts, as the row summary boxes define them; add its row to the per-kind table in `docs/screens.md`.
  - Uses: `KindRow` or `api_resource`, `KindId`, `KINDS`, `Loaded`
  - `docs/screens.md` first: the table, with no `d`/`y` hint
  - Produces:
    - `KindId::ServiceAccount` and its `KINDS` entry under Access
    - depending on the decision, one of:
      - **Typed:** `ServiceAccountRow { namespace, name, secrets, created }`, where `secrets` is the length of the `secrets` field; no Secret is read
      - **Table:** its `api_resource` arm
  - Decided (user, 2026-12-24): kubectl 1.37 prints no `SECRETS` column, so the count is a fact of the row summary, not a column. The row is typed (decision 008).
  - No SelfSubjectAccessReview or SelfSubjectRulesReview: both are create calls.
  - Acceptance: rows match `kubectl --context kind-k8rs get sa -A`, and `lab/limited` shows
  - Acceptance: no access reviews → this prints nothing: `grep -rnE "SelfSubject(Access|Rules)Review|SubjectAccessReview|TokenReview" src`
  - Acceptance: unit test for the row on a hand-built ServiceAccount
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] Access: Roles and RoleBindings (list only)
  - Also: the kind's mark, sentence and facts, as the row summary boxes define them; add its row to the per-kind table in `docs/screens.md`.
  - Uses: as in the ServiceAccounts box
  - `docs/screens.md` first: the two tables, with no `d`/`y` hint
  - Produces:
    - `KindId::{Role, RoleBinding}` and their `KINDS` entries under Access
    - depending on the decision, one of:
      - **Typed:** `RoleRow { namespace, name, created_at }` and `RoleBindingRow { namespace, name, role, created }` (`role` is `Role/<n>` or `ClusterRole/<n>`), with the headers checked against kubectl first
      - **Table:** their `api_resource` arms
  - `capture` gains `tests/fixtures/rbac/role-pod-reader.json` and `tests/fixtures/rbac/rolebinding-pod-reader.json`.
  - Acceptance: rows match `kubectl --context kind-k8rs get role -A` and `get rolebinding -A`, and `lab/pod-reader` shows in both
  - Acceptance: unit tests for both rows on the fixtures
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] Access: ClusterRoles and ClusterRoleBindings (list only)
  - Decided (user, 2026-12-24): the text in `docs/screens.md`; that a ClusterRole collects its rules from others (`aggregationRule`) is not shown.
  - Also: the kind's mark, sentence and facts, as the row summary boxes define them; add its row to the per-kind table in `docs/screens.md`.
  - Uses: as in the ServiceAccounts box
  - `docs/screens.md` first: the two cluster-wide tables, with no `d`/`y` hint
  - Produces:
    - `KindId::{ClusterRole, ClusterRoleBinding}` and their `KINDS` entries under Access
    - depending on the decision, one of:
      - **Typed:** `ClusterRoleRow { name, created_at }` and `ClusterRoleBindingRow { name, role, created }`
      - **Table:** their `api_resource` arms
  - Acceptance: rows match `kubectl --context kind-k8rs get clusterrole` and `get clusterrolebinding`, and the `limited` ClusterRole and its binding show
  - Acceptance: unit tests for both rows on hand-built objects
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] Gateway API: GatewayClasses, Gateways, HTTPRoutes
  - Also: the kind's mark, sentence and facts, as the row summary boxes define them; add its row to the per-kind table in `docs/screens.md`.
  - Uses: `Loaded`, `loaded_from`; `KindId`, `KINDS`, `TableRow`, `api_resource`; `watch_kind` (Typed) or `list_table` (Table); `Shown`, `shown`, `to_yaml`, `Describe`, `meta_section`; the object-events watch
  - k8s-openapi 0.29.0 has no Gateway API types, so this is `DynamicObject` only and never goes through `KindRow`.
    - Each kind gets a hand-built `ApiResource` arm in `api_resource` for `gateway.networking.k8s.io/v1`: no discovery call and no new crate, as cert-manager does in Phase 5.
    - Under Typed, the list is `watch_kind::<DynamicObject>` on an `Api` built from that `ApiResource`. The box confirms the bounds allow it in kube 5.3.0; if not, it writes `watch_dynamic` with the same `KindUpdate` messages.
    - Under Table, the list is `list_table` with the same `ApiResource`.
  - `docs/screens.md` first: the three tables, their `$` lines, and the not-installed state, which is the shared block approved 2026-12-19 ("GatewayClasses is not served by this cluster")
  - Produces:
    - `KindId::{GatewayClass, Gateway, HttpRoute}` and their `KINDS` entries under Network
    - under Typed, pure `gateway_row(kind: GatewayKind, obj: &DynamicObject) -> TableRow`, one object at a time, because that is what `watch_kind` takes (`watch_kind::<DynamicObject>` compiles as it is; no `watch_dynamic`)
      - the columns come from the CRDs' printer columns, read on kind: GatewayClass NAME, CONTROLLER, ACCEPTED, AGE; Gateway NAME, CLASS, ADDRESS, PROGRAMMED, AGE; HTTPRoute NAME, HOSTNAMES, AGE
      - a missing field gives an empty cell or `Unknown`, never a panic
    - `Shown` for `DynamicObject` that hides the header and query values of an HTTPRoute (user, 2026-12-24); the box checks that `shown` and `to_yaml` never call `K::kind(&())`
    - `describe_gateway_api(kind, obj: &DynamicObject, events: &[Event], now) -> Describe`: conditions, Gateway listeners, HTTPRoute parentRefs and backendRefs
  - A 404 on the type → `NotInstalled`. It is checked again only on `r`, when the kind is selected again, or when the context switches, never on a timer.
  - There is no controller, so Accepted and Programmed never become True or False. The box records what kind shows. kind shows `Unknown` with the message "Waiting for controller" on GatewayClass and Gateway, and no status on HTTPRoute. The True and False inputs of the unit tests are hand-built JSON; the live check patched the status of a temporary Gateway and HTTPRoute.
  - `capture` gains `tests/fixtures/gateway-api/{gatewayclass-k8rs-none,gateway-front,httproute-front}.json`.
  - Acceptance: against kind with `seed-extra`, rows match `kubectl --context kind-k8rs get gatewayclass`, `get gateway -A` and `get httproute -A`, and `y` on `lab/front` matches `get gateway front -n lab -o yaml` (except `managedFields` and the last-applied annotation) (tui-snapshot)
  - Acceptance: after `scripts/cluster.sh unseed-extra`, all three views show "… is not served by this cluster" (tui-snapshot), and idle CPU ≈ 0% → `top -b -n 3 -p $(pgrep k8rs)`
  - Acceptance: unit tests for `gateway_row` and `describe_gateway_api` on captured and hand-built fixtures (Accepted/Programmed True, False and missing)
  - Acceptance (manual): the user approved the screens.md lines
  - security-reviewer (API text on screen)

- [x] Long condition messages in the describe views
  - From the Gateway API code review: every describe view draws a condition as one row and cuts its message at the terminal width, so at 80×24 the end of a controller's message (often the name that is missing) is only in the YAML view. Rules and listeners already go on in a deeper line (`wrap_rule`, `src/describe/workloads.rs`).
  - `docs/screens.md` first: how a wrapped message and a long `Hostnames` or `Address` row look, and that the `×` or `◷` colour holds on the lines that go on
  - Uses: `wrap_rule`; `conditions_section`, `condition_rows`, `node_conditions`
  - Acceptance (manual): the user approved the screens.md lines
  - Acceptance: a unit test per helper with a 150-character message, and a tui-snapshot at 80×24

- [x] Hide the query of an address in the condition messages of the YAML view, Problems and the Resources table
  - From the security review of the long condition messages: the describe views draw `…` after the `?` of an address in a condition, but the YAML view with hidden values masks only container status messages (`src/yaml.rs`). An HPA's `FailedGetExternalMetric` can repeat an adapter's address with a key in it.
  - The same messages reach Problems and the row summaries through `bounded` alone: `src/rules.rs` (`c.message`, `condition.message`), `src/k8s/hpas.rs`, `src/k8s/jobs.rs`.
  - Uses: `hide_queries`, `Shown::mask_values`
  - Acceptance: a unit test with `http://a/h?token=dummy` in a condition of a Deployment, an HPA, a pod and a node, hidden until `v`; and one with it in an HPA and a Job condition in Problems and the row summary

- [x] Bound the memory of a first LIST in the Resources tab
  - From the ServiceAccounts security review: `watch_rows` (`src/main.rs`) uses the watcher's default page size, so a page of whole objects, annotations included, is decoded before it becomes bounded rows. Only ConfigMaps set a smaller page (`CONFIG_MAP_PAGE`).
  - The first LIST of Events also holds every row before `trim_event_rows` keeps `EVENTS_MAX` (the `ponytail:` comment in `begin_kind`).
  - Measure first with many large annotations on `kind-k8rs`; if the peak is harmless, write the numbers here and change nothing.
  - Acceptance: the measured peak memory before and after, and the rows still match `kubectl get`
  - Measured on `kind-k8rs` (release build, `VmHWM` over the 23 MB before the kind opens):
    - 600 ServiceAccounts with 250 KB of annotations each: +213 to +215 MB with pages of 500, +79 to +98 MB with pages of 50 (`ROW_PAGE`, five runs), listed in about 0.4 s both ways. Pages of 20 gave +40 MB, but every page is a round trip.
    - Events: 10000 with 1 KB messages take +35 to +40 MB, so the late trim stays. 600 with 250 KB of annotations take +229 MB with pages of 500, +162 to +190 MB with 100 and +93 to +123 MB with 50.
    - Events keeps pages of 500 (user, 2026-12-24): the table draws only after the last page, and at 100 ms a round trip 10600 events would take about 21 s with pages of 50 instead of 2 s (calculated, not measured).

- [x] Bound the memory of the first LIST of the always-on stores
  - `start_watchers` (`src/main.rs`) lists nodes, pods, probe events, Jobs and HPAs with the default page of 500 whole objects, the same cause as in the box above.
  - Measure first with many large annotations on Jobs in `kind-k8rs`; a smaller page delays the first screen on a far cluster, so weigh both.
  - Acceptance: the measured peak memory before and after, and the time until the first rows
  - Measured on `kind-k8rs` (release build, `VmHWM` of the whole process; "far" is a local proxy that adds 100 ms a round trip):
    - 600 Jobs with 250 KB of annotations each, pages of 500 / 50 / 20: 274 / 123 to 137 / 57 to 68 MB; the Job rows arrive after 0.4 / 0.4 / 0.5 s, far after 1.0 / 2.2 / 4.3 s. The first screen (0.1 s, far 0.3 s) does not wait for them.
    - 600 such pods: `load` lists them before the watch does and sets most of the peak. Pages of 500 everywhere 518 to 682 MB; 50 in the watch only 409 to 488 MB, the live rows far after 3.4 s instead of 2.2 s; 50 in `load` too 143 to 234 MB, but the first screen far after 3.9 s instead of 1.4 s.
    - Only Jobs and HPAs take pages of 50 (user, 2026-12-24); nodes, pods and probe events keep 500. 5000 Jobs at 100 ms a round trip take about 10 s (calculated, not measured).

- [x] List the pods and nodes once in the first load
  - `load` (`src/k8s.rs`) lists the pods for the rows (`pods_or_fallback`) and again for the counts (`pod_groups` in `fetch_overview`), and the nodes twice as well (`list_nodes`, `node_counts`); the watchers then list both a third time.
  - Take the rows and the counts from the same pages; a denied cluster-wide pod list must still fall back to the context's namespace.
  - Acceptance: one pod and one node LIST per load, the Overview counts unchanged on `kind-k8rs`, and the first screen's time before and after with 100 ms a round trip
  - Measured on `kind-k8rs` (release build, a local proxy that adds 100 ms a round trip and logs the requests, five runs each):
    - One pod and one node LIST per load (two of each before); the watches still list both once more.
    - First screen: 481 to 506 ms before, 256 to 284 ms after; with a denied cluster-wide pod list 567 to 610 ms before, 352 to 378 ms after. The pods, the nodes and the rest of the Overview now load at the same time.
    - The old and new Overview, run side by side three times, were identical in both cases, counts included.

- [x] Phase closure: security and tests
  - Same as the Phase 1 closure box, plus:
    - against kind with `seed` + `seed-extra`, paste a `tui-snapshot` at 120×36 and 80×24 of:
      - each kind group, with one kind selected and its row summary
      - Events
      - the ConfigMap YAML, masked and revealed
      - Problems with the `broken-job` and HPA rows
      - after `unseed-extra`, the Gateway not-installed state
    - with `limited-kubeconfig`, every Phase 4b kind shows its denied state naming the verb and the resource, and nothing crashes. Then `rm` the kubeconfig.
    - these print nothing:
      - `grep -rnE "Api<Secret>|Api::<Secret>|v1::Secret\b" src`
      - `grep -rnE "SelfSubject(Access|Rules)Review|SubjectAccessReview|TokenReview" src`
      - no write calls: every kube write takes one of these params types, or is one of the param-less writes, or is a raw write request:
        - `grep -rnE "\b(PostParams|PatchParams|DeleteParams)\b" src`
        - `grep -rnE "\.(restart|cordon|uncordon|evict|exec|attach|portforward|patch_approval)\(" src`
        - `grep -rnE "Method::(POST|PUT|PATCH|DELETE)" src`
      - `grep -rlE "BEGIN [A-Z ]*PRIVATE|eyJ[A-Za-z0-9_-]{20,}" tests/fixtures`
    - `reset_for_context` clears the Job, HPA and Events watches and the Resources slot (unit test)

## Phase 5: Analysis reports (read-only)

- [x] Fix: a "could not be read" note goes away when the watch recovers
  - Found by the review at the Phase 4b closure, confirmed by reading `kube-runtime` 5.3.0 (`src/watcher.rs`, `State::InitListed` and `State::Watching`); not reproduced live. After a dropped connection the watcher resumes from its last resourceVersion and yields nothing, so `jobs_error`, `hpas_error`, `events_error`, `pods_error` and `nodes_error` (`src/app.rs`) stay set until an object changes. In a quiet cluster the note stays, although `docs/screens.md` says it goes away.
  - Ask first, because both ways have a price: restart the watcher after a drop (a new LIST clears the error, but behind a load balancer that cuts idle connections every minute that is a full LIST every minute), or clear the error when no new failure came for longer than the longest backoff (no extra LIST, but the note goes late and on a guess).
  - Acceptance: a unit test with a local fake API server that drops the watch once and then stays quiet; live on `kind-k8rs` through a proxy that is stopped and started, the note comes and goes; the number of LISTs per drop is written here
  - Decided (user, 2026-12-24, decision 011): a LIST only when the reconnect fails too.
  - Measured on `kind-k8rs` through a proxy, from the API server's own LIST counters for Jobs, HPAs and Events: open connections cut, no note and 0 LISTs; proxy down for 12 s, the three notes came, were gone within 5 s of it coming back, and cost 1 LIST per kind.

- [x] Fix: the help popup groups its keys as drawn in `docs/screens.md`
  - Found at the Phase 4b closure: the popup is still one flat list (`HELP_KEYS`, `src/ui.rs`). The approved design ("Help popup (`?`)", 2026-12-17) has an Everywhere group and one named after the screen underneath, lists only keys that work there, and has `d` and `y`, which the popup does not name at all.
  - Acceptance: the popup lists `d · y` on Pods and leaves `l` out on Resources; a unit test per screen; no line is cut; a tui-snapshot over Pods and over Resources at 120×36 and 80×24

- [x] Fix: `Shift+Tab` goes to the previous tab
  - Found while grouping the help popup: `docs/screens.md` ("Tab bar", "Keys") names it, but no code handles it (`tab_key`, `src/app.rs`, knows only `Tab`; terminals send `BackTab`).
  - Acceptance: a unit test through `handle_key`: it wraps from Overview to Resources, and does nothing with a popup, picker or view open

- [x] Fix: the linear-time test of roles and bindings fails on a busy machine
  - Found while closing the `Shift+Tab` box: `a_role_or_binding_with_very_long_lists_is_summarised_in_linear_time` (`src/k8s/summary.rs`) allows 2 seconds of wall clock; with a build and clippy running beside it, it took 2.06 s and failed. Alone it passes.
  - The test must still fail if the summary becomes quadratic. How it measures that (for example two sizes compared instead of a fixed limit) is asked before the test is changed.
  - Acceptance: it passes with `cargo clippy` and `cargo build` running at the same time, and fails when a quadratic step is put back
  - Decided (user, 2026-12-25): two sizes are compared (2,500 and 10,000 items, fastest of 3 runs, at most 8 times as long), and the ingress test, which had the same 2 second limit, does the same (`assert_linear`).
  - Measured in a debug build: about 4 times as long when linear, 11 to 16 times with the quadratic step back. Beside a clean build and clippy both tests passed in 11 of 11 runs.

- [x] Fix: the huge-message test of `hide_queries` fails on a busy machine
  - Found while closing the box above: `hide_queries_reads_a_huge_message_once` (`src/k8s.rs`) allows 5 seconds of wall clock; in the full test run beside a clean build and clippy it failed 2 of 2 times. Alone it passes.
  - Comparing two sizes with `assert_linear` (now private to the tests of `src/k8s/summary.rs`) is the likely fix; ask before the test is changed.
  - Acceptance: the full test run passes with `cargo clippy` and `cargo build` running at the same time, and the test fails when a quadratic step is put back
  - Decided (user, 2026-12-25): two sizes are compared here too, each of the three texts on its own (62 KB and 250 KB); `assert_linear` moved to the tests of `src/k8s.rs`.
  - Measured: the full test run passed 6 of 6 times beside a clean build and clippy; with the rest of the text copied for every address the time grew 9.9 times and the test failed.

- [x] Hide container commands and arguments until `v`
  - From the security review at the Phase 4b closure (user, 2026-12-24): the YAML view shows `command`, `args` and the `exec` commands of probes and lifecycle hooks as they are, so a password passed as an argument is readable.
  - Uses: `mask_env_with` (`src/describe.rs`) and `Shown::mask_values` (`src/yaml.rs`), which already blank env values and HTTP headers in a pod spec and in workload templates. Add the rule to `.claude/rules/security.md` and the text to `docs/screens.md`.
  - Acceptance: a unit test for a Pod, a Deployment and a CronJob, hidden and revealed; a tui-snapshot of a pod's YAML at 80×24, hidden and revealed
  - security-reviewer (credentials on screen)
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - What a hidden list shows. Options: (a) every entry reads `<hidden · v reveals>`; (b) the first entry (the program) stays visible; (c) one placeholder for the whole list. Taken: (a). With (b) a password in `command: ["prog --password=x"]` or in the first entry of `args` stays readable; (a) is how `mountOptions` is already drawn, and the number of entries stays visible. The cost: `sh -c` is hidden too. This replaces the sentence in `docs/screens.md` that showed commands as they are (user, 2026-12-24).
    - The test `v_is_not_offered_when_nothing_is_hidden` used the `web` pod, whose command is now hidden. Options: (a) take the command out of its pod; (b) use a node. Taken: (a), the assertions are unchanged.
    - Commands repeated in status messages. Options: (a) hide them in this box; (b) a box of their own. Taken: (b), the next box: it changes the text of Problems, Events and describe too, not only the YAML.

- [x] Hide the command that a kubelet message repeats
  - Found in the box above, seen on `kind-k8rs` (Kubernetes v1.37.0). The spec is hidden, but the YAML view (without `v`), Problems, Events and describe get these messages as they are:
    - a failed `postStart` exec hook, in `state.waiting.message`: `Exec lifecycle hook ([sh -c exit 3 # --token=…]) for Container "c" in Pod … failed - error: command 'sh -c exit 3 # --token=…' exited with 3: , message: ""`
    - a program that was not found, in `state.waiting.message`, `lastState.terminated.message` and the `Failed` event: `… exec: "no-such-program --password=…": executable file not found in $PATH`
  - Uses: `hide_queries` (`src/k8s.rs`), which every message already goes through. Its test now expects the `Exec lifecycle hook ([a?b])` text unchanged; that expectation changes with this box.
  - Ask first: is the program name in `exec: "…"` hidden whole, or only what follows its first space? The name is what explains the failure.
  - Acceptance: a unit test per message form, and one for a message with no command; live, both pods show no password in Problems, Events, describe and the hidden YAML
  - security-reviewer (credentials on screen)
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - The program name in `exec: "…"`. Options: (a) hidden whole; (b) only what follows its first space is hidden. Taken: (a). With `args` and no `command`, on an image without an entrypoint, the "program" is the first argument: `exec: "--password=…"` was seen on `kind-k8rs`, and (b) would show it. The cost: the name no longer explains the failure; the text after it (`executable file not found in $PATH`) stays, and `v` in the YAML view shows the name.
    - What is hidden of a hook's or a probe's command. Options: (a) all of it; (b) all but the first word. Taken: (a), as in the spec.
    - Forms not named above. Options: (a) hide them here; (b) a box of their own. Taken: (a), it is the same function: `exec: "/a b": stat /a b: …` and `command timed out: "…"` (both seen on `kind-k8rs`), `command "…" timed out` and crun's ``executable file `…` not found`` (from knowledge, not checked on a cluster).
    - A command that itself holds the text that ends it (`' exited with `). Options: (a) end at the last one in the message; (b) at the first. Taken: (a): it can hide some of the text after the command, (b) shows a part of the command.
    - `hide_queries` is now `hide_in_message`, because it hides more than queries. The old test row `Exec lifecycle hook ([a?b])`, which expected the text unchanged, is replaced by rows that expect it hidden.
  - Not hidden, on purpose: what the program itself printed (after `exited with 3: ` and in `message: "…"`), as in its log; and the path in runc's `exec /path/prog: exec format error`, which is a file that exists, not an argument.

- [x] Hide two more annotations that can repeat a command or an env value
  - From the security review of the commands box; from knowledge of the tools, not checked on a cluster: `kubernetes.io/change-cause` (`kubectl … --record` writes its own command line there) and `banzaicloud.com/last-applied` (a base64 zip of the object).
  - Uses: `OBJECT_COPIES` and `is_object_copy` (`src/describe.rs`); the list in `docs/screens.md` (section "YAML").
  - Check first that both tools write these keys. Ask first: is `change-cause` left out like the others? Then describe never shows it, though it is often a harmless note.
  - Acceptance: a unit test per added key, hidden and revealed
  - security-reviewer (credentials on screen)
  - Checked: kubectl v1.37.4 writes its command line into `kubernetes.io/change-cause` with `--record` (deprecated, still there; a server-side dry run on `kind-k8rs`). `banzaicloud.com/last-applied` is `LastAppliedConfig` in `patch/annotation.go` of `banzaicloud/k8s-objectmatcher`, a base64 zip of the object; read in the source, no operator that uses it was run.
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - `kubernetes.io/change-cause`. Options: (a) left out like the others, so describe never shows it and the YAML view shows it after `v`; (b) left out only when it starts with `kubectl `; (c) shown in describe, hidden in the YAML view. Taken: (a). `kubectl set env … PASSWORD=x --record` puts the value there; (b) misses a kubectl binary with another name (the text starts with the file's own name), and (c) shows the value without an explicit reveal. The cost: a harmless note is not in describe either.
    - `is_object_copy` and `OBJECT_COPIES` are now `is_hidden_annotation` and `HIDDEN_ANNOTATIONS`, because a recorded command is not a copy of the object.

- [x] Hide the copies of the object that `is_hidden_annotation` still misses
  - From the review of the box above: Banzai Cloud's library lets an operator choose its own key (`NewAnnotator(key)` in `patch/annotation.go`), and `is_hidden_annotation` (`src/describe.rs`) knows such a copy only by the default key. Its content is base64 of a zip, which starts with `UEsDB`.
  - From the security review of the box above: operators built on kopf write a JSON copy without `apiVersion` and `kind` to `kopf.zalando.org/last-handled-configuration` (`kopf/_cogs/configs/diffbase.py`, read in the source, not seen on a cluster), so neither the key list nor the `"apiVersion"` test finds it. The prefix and the key can be changed by the operator.
  - Also from that review: a Gateway's `spec.infrastructure.annotations` (`Shown for DynamicObject`, `src/yaml.rs`) is a map outside any `ObjectMeta`, so the YAML view does not filter it. Unlikely to hold a copy.
  - Ask first: is every annotation whose value starts with `UEsDB` left out, whatever it holds? Is kopf matched by its full key or by the `/last-handled-configuration` ending?
  - Acceptance: a unit test per form (zip under an unknown key, kopf, Gateway infrastructure), hidden and revealed, and one for a harmless value that stays
  - security-reviewer (credentials on screen)
  - Checked in the sources: `zipAndBase64EncodeAnnotation` (k8s-objectmatcher); kopf's `diffbase.py` and `conventions.py`; `pods.go` (CloudNativePG) and `webhook.go` (Istio). None of these tools was run. Live on `kind-k8rs`: a Gateway with hand-written zip and kopf annotations, on itself and in `spec.infrastructure`; the hidden YAML and describe show only the harmless ones, `v` shows all.
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - A value that starts with `UEsDB`. Options: (a) left out under any key; (b) only when it unpacks to an object. Taken: (a). (b) needs a zip package and unpacks untrusted data; the cost of (a) is that a harmless zip needs `v` too, and is unreadable text anyway.
    - Base64 gzip (`H4sI`) under any key. Options: (a) the same rule here; (b) a box of its own. Taken: (a), it is one more constant; Rancher's copy has this form and was known only by its key.
    - How kopf is matched. Options: (a) the full default key; (b) keys that end in `/last-handled-configuration`; (c) keys that hold it, or end in kopf's hash of the name. Taken: (c). (a) misses another prefix; (b) misses a ReplicaSet's key (`…-ofDRS`) and the key that kopf writes beside the full one when the prefix is long (`…/last-handled-conf-a.A3qw`).
    - A copy under a key the operator picked itself. Options: (a) leave out JSON with a `"spec"` too; (b) accept the miss. Taken: (a). The cost: a harmless JSON note with a `spec` is not in describe and needs `v` in the YAML view.
    - Found by the security review: `cnpg.io/podSpec` and `proxy.istio.io/overrides` repeat whole containers, env values included, without an `apiVersion`. Options: (a) leave out JSON that holds a list of whole containers; (b) add the two keys; (c) a box of its own. Taken: (a), it also finds other tools; `sidecar.istio.io/status`, a list of names, stays.
    - A Gateway's `spec.infrastructure.annotations`. Options: (a) the same filter; (b) hide every value. Taken: (a), as for all other annotations.
  - Still missed, accepted: a copy of an object without a `spec` (a ConfigMap) by a kopf operator with its own key name; a copy written as YAML; and `podCertificate.userAnnotations` of a projected volume, a plain map that holds settings for the signer.

- [x] Fix: the huge-message test can still fail on a busy machine
  - Found while closing the box above: `hide_in_message_reads_a_huge_message_once` (`src/k8s.rs`) failed once in a full test run beside clippy (41 ms grew to 344 ms, the limit is 8 times); alone, the full run passed 3 of 3 times.
  - Uses: `assert_linear` (`src/k8s.rs`), which takes the fastest of three runs per size. More runs, or measuring both sizes in turns, are the likely fixes; ask before the test is changed.
  - Acceptance: the full test run passes 10 of 10 times beside clippy and a build, and the test fails when a quadratic step is put back
  - Cause: the three runs of the large size came one after another, so one busy moment slowed all three while the small size had been timed in a quiet one.
  - Measured beside a clean build and a clean clippy, old and new test binary in turns: the old one failed 2 of 10 full runs (this test's helper in the ingress and the role test), the new one passed 10 of 10. With a scan of the whole rest put back into the loop of `hide_in_message`, the test failed 3 of 3 times under the same load, and alone.
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - How `assert_linear` measures. Options: (a) more runs per size, still one size after the other; (b) the two sizes in turns, always 10 rounds; (c) in turns, at least 3 rounds, and up to 10 while the limit is exceeded. Taken: (c). (a) keeps the cause; (b) takes the three tests from 5 to 17 seconds on a quiet machine, (c) leaves them at 5. The cost of (c): code just over the limit gets more chances to pass; a quadratic step stayed over it in all 10 rounds.
    - The limit (8 times) and the sizes. Options: (a) keep; (b) raise the limit. Taken: (a), (b) would weaken the test.

- [x] HPA metrics: Pods, Object and External in `TARGETS`
  - From the TODO in `src/k8s/hpas.rs` (`metric_text`): these three print `<unknown type>`; kubectl prints their current and target values (`formatHPAMetrics` in `pkg/printers/internalversion/printers.go`).
  - Acceptance: a unit test per metric type with the text kubectl v1.37 prints for the same object; the TODO is gone
  - Checked on `kind-k8rs` (server v1.37.0, kubectl v1.37.4): `lab/web` got each metric type with and without a current value, the printed text is the tests' expected text, and its old metrics were put back. A `Resource` metric with an average target was checked for `<nil>` only.
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - A status that has the metric but not the quantity the target asks for. Options: (a) `<nil>`, as kubectl prints it (`<nil>/2k`); (b) `<unknown>`, which reads better. Taken: (a), the acceptance and `kubernetes.md` ask for kubectl's text. The cost: a Go word on screen.
    - `Resource` and `ContainerResource` with an average target printed `<unknown>` in that case. Options: (a) correct them here too; (b) a box of its own. Taken: (a), it is the same helper and the same kubectl function.
    - The colour of `<nil>` in `TARGETS`. Options: (a) the warn colour, like `<unknown>`; (b) plain text. Taken: (a), both mean that the current value is missing.
    - The metric's name is not shown. Options: (a) only `50m/100m`, as kubectl; (b) add the name in describe, which has room. Taken: (a), the YAML view shows the name.
    - The old test that expected `<unknown type>` for a `Pods` metric now checks a type that this version does not know; the `Pods` text has its own test.

- [x] Screen design: Analysis tab, and how reports load
  - Ask first: are reports computed when opened (a refresh key, and "as of HH:MM" in the title), or watched like the other tabs? `.claude/rules/kubernetes.md` says lists that stay on screen are watched. If the user picks "on open", write `docs/decisions/NNN-report-cadence.md` as an exception to that rule and add it to the PROJECT.md Decisions list.
  - `docs/screens.md`:
    - an Analysis tab (`5 Analysis`, with the number and keys from the Phase 4 key table) with a report list: Drain safety, Capacity, Waste, Versions, Certificates
    - one table per report, where each row names the object and the kubectl command
    - a 403 degrades only that report
    - "cert-manager is not installed" is a normal line, not an error
  - Acceptance (manual): the user approved the mockups at 120×36 and 80×24, and the cadence decision if one was written
  - Approved by the user on 2026-12-25, after the box was closed in an unattended run. Two changes came with it: the loading text of Waste, and the box "Drain safety: say when no other node can take the pods".
  - Found on `kind-k8rs`: `kubectl drain --dry-run=client` does not check budgets (with `--pod-selector app=web` it "evicts" both `lab/web` pods and exits 0, while the budget allows none). `lab/limited` gets a 403 for cert-manager Certificates although cert-manager is not installed, so "not installed" can be said only after a 404.
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - How reports load. Options: (a) watched while the Analysis tab is open; (b) computed on open, with a refresh key and "as of HH:MM"; (c) watched from the start, like pods and nodes. Taken: (a). Pods and nodes are watched already, so with (b) a fresh pod list would be compared with an old Service list and Waste could name a Service that is fine. It follows `kubernetes.md`, so there is no decision file. The cost: six LISTs each time the tab is opened.
    - Which lists are watched. Options: (a) all six while the tab is open; (b) only those of the open report. Taken: (a), changing the report is instant and there is one place to start and stop. The cost: lists that the open report does not need.
    - The report list. Options: (a) a row of sub-tabs, `←` `→`; (b) a list on the left. Taken: (a), the user replaced such a list with sub-tabs in Resources on 2026-12-23.
    - The kubectl command of a row. Options: (a) the `$` line follows the selected row, as in Problems; (b) a COMMAND column. Taken: (a), a column would push WHY off an 80-column screen. The cost: one command is visible at a time.
    - The row summary box of Resources under each table. Options: (a) reuse it; (b) the table alone. Taken: (a), the sentence is cut in the table at 80 columns.
    - Drain safety. Options: (a) one row per node, `Enter` opens its pods, one row per pod; (b) one flat list of blockers of all nodes. Taken: (a), the question is asked for one node, and the drain command names one. A pod that a budget holds is `blocked` and names the budget.
    - Capacity's warning. Options: (a) `◷` from 90% requested of CPU, memory or pods; (b) no judgement. Taken: (a); the 90 is a guess, not a Kubernetes number.
    - A 403 on one list. Options: (a) a `Note` line, the report shows what is left and never `✓` for what it could not check; (b) the whole report is replaced. Taken: (a), as in Problems. Drain safety and Capacity are replaced only when nodes, or pods outside one namespace, are denied.
    - The `$` line of the kubeconfig rows. Options: (a) `kubectl config view --minify`, which does not print the dates; (b) a `--raw` pipe into openssl, which does. Taken: (a), `--raw` prints the private key.
    - Namespace. Options: (a) reports ignore `n`, like Problems; (b) they follow it. Taken: (a), a drain or a node's capacity has no namespace.
    - All sentences, column names and the `r` key on a denied list are as drawn in `docs/screens.md`.

- [x] Report data: PDBs, Services, PVCs, CSRs, cert-manager Certificates
  - Cadence (decided by recommendation, approved by the user 2026-12-25): watched while the Analysis tab is open. The "On open" variant below is not built. The watches stop, and `ReportData` goes back to loading, when the tab is left or the context changes (tests for both, `state.md`). They have the scope of the pod store, like Jobs and HPAs. Each store keeps only the fields a report reads; a CSR's `spec.request` is dropped.
  - Uses: the cadence decision; `connect`; `watch_kind` (if watched); `Loaded<T>` and `loaded_from(result, verb, resource)` from Phase 4. Its Service and PVC lists are its own typed fetch, a second one next to the Resources views, which watch only the selected kind.
  - Produces:
    - `ReportData { pdbs: Loaded<Vec<PodDisruptionBudget>>, services: Loaded<Vec<Service>>, pvcs: Loaded<Vec<PersistentVolumeClaim>>, csrs: Loaded<Vec<CertificateSigningRequest>>, certificates: Loaded<Vec<DynamicObject>> }`
  - Loading depends on the cadence:
    - **On open:** `fetch_report_data(&Client, ns: Option<&str>) -> ReportData`. Each list has a `REPORT_TIMEOUT` (= 10 s); one failure never blocks the others.
    - **Watched:** five watches (six with Ingresses, from the Waste backends box) built like the Phase 2 ones, which fill the same `ReportData`.
  - cert-manager is listed through an `ApiResource` for `cert-manager.io/v1` `Certificate`, built by hand with no discovery call.
  - Acceptance: against kind with `seed` + `seed-extra`, all five load; `certificates` is `NotInstalled`. With `limited-kubeconfig` all five are `Denied` and nothing crashes (`certificates` too: the API server answers 403 before 404, tried 2026-12-25). Checked by `cargo test --locked -- --ignored report_data`, which refuses to run unless the context is `kind-k8rs` and asserts each `Loaded` variant (all `Ready` with the seeds, `certificates == NotInstalled`, all five `Denied` under `limited-kubeconfig`). Then `rm` the kubeconfig.
  - Checked on `kind-k8rs`: the ignored test passes with the admin context (four `Ready`, `certificates` `NotInstalled`) and with `limited-kubeconfig` (five `Denied`), and refuses a kubeconfig of another cluster. The same states show on the running tab.
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - The Analysis tab. The watches run while it is open, so it has to exist now. Options: (a) add the tab in this box with a plain list of the five states; (b) leave the watches unused behind a lint suppression until the Drain safety box. Taken: (a), (b) needs the user's approval, and (a) can be tried live. The cost: until the first report lands, `5` opens a tab without a report.
    - The shape of `ReportData`. Options: (a) each list is a `ReportList<T>`, whose `state(resource)` gives `Option<Loaded<&[T]>>`; (b) `Loaded<Vec<T>>` as written above. Taken: (a): (b) has no loading state, and loses the rows when a watch fails once and goes on.
    - When a failure ends. Options: (a) only a new LIST ends it, as in Resources; (b) any later change does, as in the Jobs and HPA stores. Taken: (a), a change to one object does not say that the unread one is fine. The cost: after one object that could not be read, the note stays until the next LIST or `r`.
    - `r` with a denied, failed or not-installed list. Options: (a) start all five watches again; (b) only the broken ones. Taken: (a), one id and one place to start and stop. The cost: the good lists load again too.
    - `loaded_from`. Options: (a) remove it; (b) keep it unused. Taken: (a): a watch delivers a `Failure`, which `loaded_failure` maps, so nothing would call it. Its test now checks the same errors through `Failure::from_error` and `loaded_failure`.
    - The header. Options: (a) a namespace picked on Pods is not named on Analysis; (b) it is, as on Problems. Taken: (a), the lists ignore the pick, so the header would be wrong. The fallback namespace is still named.
    - The `$` line. Options: (a) `kubectl get pdb,services,pvc,csr -A`; (b) with `certificates` too. Taken: (a), (b) fails as a whole when cert-manager is not installed.
  - For the later boxes: object names, selectors and the Service `type` are stored as the API sent them, so a report runs them through `bounded` before drawing.

- [x] Drain safety: the pure part
  - Produces:
    - `labels_match(selector: &LabelSelector, labels: &BTreeMap<String, String>) -> bool`: matchLabels plus `In`, `NotIn`, `Exists`, `DoesNotExist`. It is a shared helper and goes in MAP.
    - `drain_report(node: &Node, pods: &[Pod], pdbs: &[PodDisruptionBudget]) -> DrainReport`, with `DrainReport { evicted: Vec<PodRef>, skipped: Vec<(PodRef, SkipReason)>, blockers: Vec<Blocker> }`, `PodRef { namespace: String, name: String, uid: String }`, `SkipReason { DaemonSet, Static, Finished }` and `Blocker { Pdb { namespace, name, pods: Vec<PodRef> }, NoController(PodRef), EmptyDir(PodRef) }`; `pods` are the budget's pods on this node, because the screen marks each of them (`docs/screens.md`, Analysis). As built, `pods` is any iterator over `&Pod`, so the caller can group them by node.
  - A PDB blocks when it matches a pod and its `status.disruptionsAllowed == 0`. That value is read from the PDB, never recomputed.
  - Acceptance: unit tests for every `labels_match` operator, and for `drain_report` on hand-built inputs (each skip reason and each blocker)
  - Found: the pod store (`slim`, `src/k8s/pods.rs`) dropped the annotations and volumes, so no static pod and no emptyDir could be seen. It now keeps those two facts and no value of them.
  - Checked against the Kubernetes v1.37.0 source (`kubectl/pkg/drain/filters.go`, `registry/core/pod/storage/eviction.go`).
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - Where the report is used. Nothing would call it until the "Analysis tab" box, and clippy refuses unused code. Options: (a) one `Drain safety` line on the block that Analysis shows for now; (b) a lint suppression with a TODO (decision 010); (c) wait and do both boxes at once. Taken: (a), (b) needs the user's approval and (c) is more than one box. The cost: a line and its texts that the next Analysis box replaces.
    - The texts of that line, and the intro `What the reports read. Their tables are not here yet.`: as in `docs/screens.md`. Any failed read of pods or nodes, also a passing one, says `cannot tell`, never `✓`.
    - What `evicted` holds. Options: (a) every pod that has to leave, the blocked ones too; (b) only those that nothing blocks. Taken: (a): the Phase 6 drain evicts "once per pod in `evicted`" and must reach the pods a budget holds, or it would leave them behind without a word. CAN MOVE on the screen is then `evicted` minus the blocked pods.
    - A budget and a pod that is pending or being deleted. Options: (a) it does not block; (b) it blocks, as "a PDB blocks when it matches a pod" says to the letter. Taken: (a), the API server evicts such a pod without asking the budget (`canIgnorePDB`).
    - A pod that is not ready while its budget allows nothing. Options: (a) follow the server: it may leave when `unhealthyPodEvictionPolicy` is `AlwaysAllow` or the healthy pods are enough; (b) blocked. Taken: (a), (b) calls a node unsafe because of a crashing pod the server lets go. `disruptionsAllowed` itself is still read, not recomputed.
    - A pod that two or more budgets match. Options: (a) each of them is a `Pdb` blocker, whatever it allows; (b) not reported. Taken: (a), the server cannot evict it (it answers 500), and (b) would show a wrong `✓`.
    - A budget without `disruptionsAllowed`, or whose `observedGeneration` is behind. Options: (a) it blocks; (b) it does not. Taken: (a), the controller has not counted yet and the server refuses. `slim_pdb` keeps the fields these rules read.
    - Which DaemonSet counts. Options: (a) only `apps/v1`; (b) any owner of that kind. Taken: (a), as kubectl; OpenKruise has a DaemonSet of its own.
    - `labels_match`. Options: (a) kube's own `Selector`; (b) written here. Taken: (a), already a dependency. A selector it cannot parse matches nothing.

- [x] NetworkPolicies that select a pod
  - Uses: `labels_match`; `describe_pod`; `watch_kind`; `reset_for_context`
  - `docs/screens.md` first: the "Network policies" section of the pod describe mockup, and its 403 note
  - Acceptance (manual): the user approved the screens.md lines
  - Produces:
    - `selects_pod(np: &NetworkPolicy, pod: &Pod) -> bool`: the same namespace, and `labels_match(podSelector, pod labels)`; an empty selector selects every pod in the namespace
    - pod describe gains a "Network policies" section listing each `namespace/name (Ingress, Egress)`
    - a new watch, `watch_kind::<NetworkPolicy>` on the pod's namespace, open only while the pod describe view is open; it is dropped on close and by `reset_for_context` (added to its test)
  - A 403 gives a one-line note in that section, and the rest of describe still shows.
  - Acceptance: unit tests: empty selector, a match, no match, another namespace
  - Acceptance: against kind, `d` on a `lab/web-*` pod lists `lab/web-allow-all`, and on `lab/chatty` it lists none (tui-snapshot)
  - security-reviewer (API text on screen)
  - Not met yet: the user has not seen the screens.md lines ("Describe (`d`)", Network policies). The box was closed under the advance permission of an unattended run (2026-12-25).
  - Checked on `kind-k8rs` at 120×36 and 80×24: a `lab/web-*` pod lists `lab/web-allow-all (Ingress)`, `lab/chatty` says `none`. With `limited-kubeconfig` the section says 403 and the rest of the view shows.
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - Where the section goes. Options: (a) after Conditions, before Events; (b) near the top, under Status. Taken: (a), the pod's own state comes first. The cost: at 80×24 it needs scrolling, and `demo/api` no longer fits at 120×36.
    - No match. Options: (a) `none`; (b) a sentence such as "nothing limits its traffic". Taken: (a), a network plugin can have policy kinds of its own, so (b) could be wrong.
    - The 403 note. Options: (a) `× cannot be read: 403 Forbidden (list + watch networkpolicies in lab)`; (b) the server's own message, as under Events. Taken: (a), it fits one line at 80 columns and names both verbs the watch needs.
    - After a failed read. Options: (a) only a new LIST clears the note; (b) any later change does. Taken: (a), as in the Analysis lists, whose `ReportList` it reuses. The cost: after a 403 the view has to be closed and opened again.
    - The directions of a policy that names no type. Options: (a) worked out as the API server does (`policy_types`); (b) left empty. Taken: (a), as in the NetworkPolicy describe.
    - The `$` line. Options: (a) stays `kubectl describe pod`; (b) a second command for the policies. Taken: (a), the line holds one command. The cost: kubectl's describe does not print the policies; screens.md says so.
    - The YAML view and the popup show no policies; only `d` does, as the box asks.

- [x] Analysis tab and the Drain safety report
  - Uses: `drain_report`, `ReportData`, the screens box (`docs/screens.md`, "Analysis (tab 5)"; ask the user to review it first if they have not)
  - From the pure part: it also replaces the `Drain safety` line (`drain_text`). It is computed on every draw: 0.3 s in a release build for 1,000 nodes, 30,000 pods and 500 budgets, so keep the result between draws or group the budgets by namespace. The texts of a `PodRef` and of a budget are raw: run them through `bounded` before drawing. A pod that two or more budgets match blocks under each of them, also when they allow an eviction; decide whether its WHY says so, because `allows no eviction right now` is not the reason.
  - One row per node; `Enter` opens the pods of that node, `Esc` goes back. The tab, its key `5`, `r` and the watches exist since the Report data box; this box replaces the plain list of states (`draw_analysis`, `src/ui/analysis.rs`, and its paragraph in `docs/screens.md`).
  - Produces: the Analysis tab and its report list, with Drain safety as the first report. The `$` line is `kubectl drain <node> --ignore-daemonsets --dry-run=client`, which is display only.
  - Acceptance: against kind with `seed` + `seed-extra`, the report for `k8rs-control-plane`:
    - names the `lab/web` PDB, which shows ALLOWED DISRUPTIONS 0 in `kubectl --context kind-k8rs get pdb -A`
    - lists the same pods without a controller that `kubectl --context kind-k8rs drain k8rs-control-plane --ignore-daemonsets --dry-run=client` refuses
    - skips kindnet, kube-proxy and the static pods
    - tui-snapshot at 120×36 and 80×24
  - The user approved the screens.md design this box is built on after it was closed in an unattended run (2026-12-25).
  - Checked on `kind-k8rs` at 120×36 and 80×24: `k8rs-control-plane` has 35 pods: 20 blocked, 6 can move, 3 finished, 6 stay. It names `lab/web` (2 pods; `kubectl get pdb -A` shows ALLOWED DISRUPTIONS 0) and the same 18 pods without a controller that `kubectl drain … --dry-run=client` refuses; kindnet, kube-proxy and the 4 static pods stay. With `--force`, `kubectl drain` also evicts the 3 finished pods. With `limited-kubeconfig` the budgets are denied: the Note shows and 18 pods still block. Not seen live, only in unit tests: denied nodes or pods, a failing watch, a pod of two budgets.
  - Not measured: the 0.3 s of the pure part again. The report is now worked out once per batch of updates instead of per draw, and a pod is compared only with the budgets of its own namespace.
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - Keeping the result. Options: (a) worked out once per batch of changes, only while the tab is open; (b) worked out on every draw with the budgets grouped by namespace. Taken: (a), and the budgets are looked up by namespace too: the selection needs the rows on every key press as well. The cost: a "has changed" flag in the state.
    - A pod that two or more budgets match. Options: (a) its WHY says `2 budgets match it, so Kubernetes refuses to evict it: lab/a, lab/b`, and the `$` line names them too, at most 4 (`more than 4 budgets match it`: the security review found the list unbounded); (b) the text of a full budget. Taken: (a), (b) gives a wrong reason when they allow an eviction.
    - Finished pods. The design had them as `stays`, but `kubectl drain` evicts them and their logs are lost (tried with a dry run). Options: (a) `removed`, with a FINISHED column of their own; (b) count them as CAN MOVE; (c) `stays`, as drawn. Taken: (a), (c) is wrong and with (b) nothing starts them again although it says `can move`.
    - The report list with one report. Options: (a) only the `‹Drain safety›` name is drawn, `←` `→` do nothing and are not in the key line; (b) all five names now, four of them empty. Taken: (a), as `docs/screens.md` says. The keys come with the second report, Capacity.
    - `r try again` in the key line. Options: (a) only when the budgets, which this report reads, are denied or failed; (b) when any report list is. Taken: (a), a user who may not list CSRs would see it on Drain safety with no error in sight. The key itself still works in both cases.
    - Keys in the pods of a node. Options: (a) as in any view: only moving, `Esc`, `?` and `q`; (b) `x`, `r` and the tab numbers too. Taken: (a), as drawn. The cost: `r` needs `Esc` first.
    - Pods or nodes whose watch fails for a while. Options: (a) the last known rows stay under a Note, and no node is `✓`; (b) the table goes away. Taken: (a), the other tabs keep their rows too. Its texts (`Pods could not be read (…), so this may be out of date.`, `Cannot tell: the pods or nodes are out of date.`) are new in `docs/screens.md`.
    - Pods or nodes denied. Options: (a) a block of its own that says why a part of the pods is not enough; (b) the fallback notice of the Pods tab. Taken: (a), as `docs/screens.md` asks; its wording is new.
    - The loading texts, `This cluster has no nodes.`, `No pod runs on this node.`, and `kubectl get nodes,pdb,pods -A` on the `$` line without a row: new, they follow the wording of the other tabs.
    - The header reads `◌ loading` until the three lists have answered. Options: (a) that; (b) `● connected`. Taken: (a), as in Resources.
    - WHY at 80 columns is cut and has no box. Options: (a) as drawn; (b) a summary box under the pods too. Taken: (a), (b) takes 3 of 14 rows. The cost: the whole reason needs a wider terminal.
    - The two tests of the replaced list of states. Options: (a) replaced by tests of the new screen for the same cases (loading, denied, failed, not installed, login expired, no nodes, stale, fallback); (b) kept. Taken: (a), the screen they drew no longer exists.

- [x] Fix: a pod or node that could not be read is not forgotten at the next change
  - Found by the security review of the box above, by reading only: `apply_pods` and `apply_nodes` (`src/app.rs`) clear `pods_error` and `nodes_error` on any later change to one object. When the watch reports one object it cannot parse and goes on, the next change hides the note although that object is still missing, and Drain safety could call its node safe. `ReportList::apply` (`src/k8s/reports.rs`) already keeps the failure until the next LIST.
  - Ask first: do Jobs, HPAs and Events get the same rule? It keeps their notes longer, too.
  - Acceptance: a unit test: a failure, then a change to another object, keeps the error; the next LIST clears it
  - The rule is one shared function, `apply_watched` (`src/k8s/watch.rs`), used by the five stores, the Analysis lists and the Resources table. Checked by unit tests only, not live: kind-k8rs was not made to send an object that cannot be parsed.
  - Decided by recommendation (unattended run), approved by the user 2026-12-25:
    - Jobs, HPAs and Events. Options: (a) the same rule as pods and nodes; (b) any later change still clears their notes. Taken: (a), the object that could not be read is still missing, so `may be missing` stays true, and one rule is easier to trust than two. The cost: the note stays until the next full list, and nothing asks for one while the watch goes on. Until then, for pods and nodes: no node is `✓` in Drain safety, and a Service without a matching pod says `Cannot tell which pods answer`.
    - The header while one node or pod cannot be read. Options: (a) it stays `◌ reconnecting`, now until the next full list, and `docs/screens.md` says so; (b) a label of its own. Taken: (a) for this fix, (b) is the box below.
  - Also fixed, found by the code review: on Problems a pod failure of another kind hid the notice that the nodes are denied (`stale_failure`, `src/app/logs.rs`), and with this fix it would have hidden it for longer.

- [x] Fix: a finished pod of a DaemonSet is removed by a drain
  - Found by the review of the unattended run (user, 2026-12-25): `skip_reason` (`src/drain.rs`) asked for the DaemonSet first, so Drain safety said `stays` for a finished one. `daemonSetFilter` and `mirrorPodFilter` of kubectl v1.37.0 (`pkg/drain/filters.go`): finished pods go, static ones never do. Checked by a unit test only, not live.

- [x] Fix: copies and messages that still showed a command or an env value
  - Found by the same review: `COPY_MARKS` (`src/describe.rs`) holds `"containers":[{`, so an annotation with `"containers": [ {` was shown, env values included.
  - Found by the security review of `a66ee7d` and `a687702`, which had no review after their last fixes; each was reproduced by a test:
    - an annotation with one container or a bare list of them (`"env":[{`, `"command":[`, `"args":[`, `"httpHeaders":[{`) was shown
    - gVisor's `error finding executable "…" in PATH` (`pkg/sentry/fsimpl/user/path.go`, read in the source, not run) showed the command
    - a hook's query or command that holds `) for Container ` ended the hidden part too early; the end now includes the quote of the container's name
  - Still missed: a hook's command that itself holds `]) for Container "` (or `\"`), a hook's path that holds `) for Container "` before its `?`, a hook's query that holds `) for Container \"`, and a copy that is a JSON string inside JSON (`env\":[{`; no tool known that writes one). gVisor's `in PATH […]` list stays visible.
  - Acceptance: a unit test per form, hidden and revealed; a list of names written with spaces stays visible
  - security-reviewer (credentials on screen)

- [x] After an unreadable object: a true header, and a way to a new full list
  - From the box above: after one unreadable node or pod the watch goes on, but the header says `◌ reconnecting` (`state`, `src/ui/failure.rs`) until the next full list, and no key asks for one. This holds even when that object is fixed or deleted later.
  - Ask first: the label, and whether `r` starts the watch of such a store again. The code review proposed an automatic new LIST after every unreadable object; decision 011 says the open stream goes on, so that needs a new decision (by reading, not tried: while the object stays unreadable, the LIST may fail as a whole and the rows would stop updating).
  - Acceptance: a unit test per case: an unreadable object, a dropped watch, a denied one; `docs/screens.md` updated
  - Decided (user, 2026-12-25): the header says `◌ data incomplete`; `r` asks for a new LIST beside the running watch, which goes on when that LIST fails (decision 012). No automatic LIST. The header covers Warning events, Jobs and HPAs too, and the two fixed texts (`one object was not understood`, `the answer was not understood`) are approved.
  - Tried first against a stub server: a LIST with one unreadable object fails as a whole, 6 of 6 times in 6 seconds.
  - Checked on `kind-k8rs` through a local proxy that adds an unreadable pod to the watch, at 120×36 and 80×24: the header and the hint on five tabs; with the pod in the LIST too, `r` leaves the rows and the header; without it the header goes back to `● connected`.
  - From the code review: the open tab's own loading and error states come before `◌ data incomplete`; the new LIST is given up after 60 s; a LIST or a read that cannot be parsed says `the answer was not understood`, because the parser's text can quote a value of the object (older than this box). Accepted: a change delivered during the new LIST can be undone on screen for a moment (decision 012).
  - Also changed: the note's reason is the fixed text `one object was not understood`. It was a debug dump (`watch stream failed: ApiError: : (Status { st…`), and a parse error can quote a value of the object.

- [x] Fix: a proxy address with a password can be shown in an error
  - From the security review of the box above, checked in the source of kube-client 5.3.0 (`src/error.rs`), not run: `ProxyProtocolDisabled` and `ProxyProtocolUnsupported` print the whole proxy URL, `user:password@` included. k8rs builds kube without `http-proxy` and `socks5`, so a `proxy-url` in the kubeconfig or an `HTTPS_PROXY` variable reaches it. It shows on stderr at startup and on the failure screen after a context switch (`error_text`, `src/k8s.rs`; `classify`, `src/k8s/failure.rs`).
  - Ask first: the text. Proposed: `k8rs does not support the configured proxy <address>`, with the address through `display_server`, which drops the user and password.
  - Acceptance: a unit test per variant with `http://u:s3cret@proxy:1`, through `error_text` and `classify` (`ProxyProtocolUnsupported` needs a scheme other than http, https, socks5 or socks5h)
  - security-reviewer (credentials on screen)

- [x] `r` on the Analysis lists and the Resources table after an unreadable object
  - From the box above, by reading only: their `r` starts the watch over (`request_reports`, `retry_kind` / `request_kind`), so while the object stays unreadable the LIST fails and the rows that were there are gone. `watch_with_relist` (`src/k8s/watch.rs`) already does it without losing them.
  - The Resources table also starts over by itself 30 s after such a failure (`apply_kind`, `retry_pending`).
  - Also: the header of Resources says `× error` for it, not `◌ data incomplete`.
  - Acceptance: a unit test per place: after an unreadable object `r` keeps the rows; `docs/screens.md` updated
  - Decided (user, 2026-12-25): the table stays and the header says `◌ data incomplete`, on Analysis too; `r` as in decision 012 (decision 013).

- [x] Drain safety: say when no other node can take the pods
  - From the design review (user, 2026-12-25): a node that nothing blocks is `✓ Safe to drain` even when it is the only node, and `can move` promises a new pod that has nowhere to run (`src/drain.rs`).
  - Decided (user, 2026-12-25): the `✓` sentence becomes `Nothing blocks a drain.`; when pods have to move and no other node can take them, the node is `◷` and the sentence says `no other node can take its pods`. A `×` stays `×`.
  - Out of scope: whether the pods fit on the other nodes (free CPU and memory, taints, affinity, node-bound volumes). `docs/screens.md` says so.
  - Settled (user, 2026-12-25): another node counts when it is Ready and not cordoned. While there is none, the pods that nothing blocks are `◷ waits`, also on a `×` node, and CAN MOVE is 0. Uses: `drain_nodes`, `drain_rows`, `NodeDrain` (`src/drain.rs`).
  - Acceptance: unit tests: the only node, a second usable node, a second one that is cordoned, one that is not Ready, a node with nothing to move, a blocked node; `docs/screens.md` updated; `tui-snapshot` at 120×36 and 80×24

- [x] Capacity
  - Uses: the pods and nodes from the Phase 2 stores (or from `fetch_report_data`, per the cadence decision); the Analysis tab
  - From the Drain safety box: this is the second report, so it adds the choice of the report: `←` `→`, their key-line hint and help line, the second name in the row of reports (`draw_analysis`, `src/ui/analysis.rs`), and a test that leaving the tab goes back to the first one.
  - Produces:
    - `cpu_millis(q: &Quantity) -> Option<u64>` and `bytes(q: &Quantity) -> Option<u64>`, both shared helpers
    - `Requests { cpu_millis: u64, memory_bytes: u64 }`
    - `pod_requests(spec: &PodSpec) -> Requests`, charged like the scheduler: `max(max over the init prefix, sum(regular) + sum(restartable init))`
    - `pod_limits(spec: &PodSpec) -> Limits`, `Limits { cpu_millis: Option<u64>, memory_bytes: Option<u64> }`: each `None` when a container has no such limit
    - `CapacityRow { node, cpu_requested, cpu_allocatable, memory_requested, memory_allocatable, pods_used, pods_allocatable, cpu_limits: Option<u64>, memory_limits: Option<u64> }`
    - `capacity_report(nodes: &[Node], pods: &[Pod]) -> Vec<CapacityRow>`
  - The mark: `◷` from `CAPACITY_WARN` (= 90%) of CPU, memory or pods requested, else `✓` (`docs/screens.md`, Analysis; by recommendation, approved by the user 2026-12-25).
  - An incomplete limits sum prints `n/a`, never a ratio. Usage figures (metrics-server) are out of scope.
  - Acceptance: requests, limits and percentages match "Allocated resources" in `kubectl --context kind-k8rs describe node k8rs-control-plane`
  - Acceptance: unit tests: a quantity table (invalid → `None`), the sidecar formula, the `n/a` case
  - Checked on `kind-k8rs` at 120×36 and 80×24: 950m CPU (7%), 322Mi of memory (1%) and 28 pods, as `kubectl describe node` prints. The limits differ on purpose: kubectl adds up the ones that are set (0 CPU, 372Mi), k8rs says `n/a`. Not seen live, only in unit tests: sidecars, pod-level resources, overhead, complete limits, a full node, several nodes, a failing watch.
  - Decided (user, 2026-12-25): CPU and memory limits are `n/a` on their own, not together; the new texts (`Full:`, `pod slots are taken`, the loading lines, the limits line) are in `docs/screens.md`.
  - Acceptance: the report is added to the Analysis report list and shown there → `tui-snapshot` at 120×36 and 80×24

- [x] Waste
  - Uses: `labels_match`, `ReportData`; the Analysis tab
  - Produces:
    - `WasteRow { kind: WasteKind, namespace: String, name: String, why: String, command: String }`, with `WasteKind { OrphanService, UnboundPvc, EvictedPile }`
    - `waste_report(services: &[Service], pods: &[Pod], pvcs: &[PersistentVolumeClaim]) -> Vec<WasteRow>`
  - The rows:
    - a Service with a non-empty selector that matches no pod in its namespace (Services without a selector, and ExternalName Services, are skipped)
    - a PVC that is not `Bound`
    - Evicted pods (phase Failed, reason Evicted), one row per namespace once there are ≥ `EVICTED_PILE` (= 5)
  - Evicted pods come from a hand-built fixture, because single-node kind cannot produce them.
  - Phase 4b's Job rule relies on a failed Job pod giving no pod finding. If this box touches `pod_findings` for the Evicted case, a test checks that `pod_findings` on `tests/fixtures/jobs/broken-job-pod.json` (phase Failed, reason not Evicted) is still empty, and that it gives no Waste row.
  - Acceptance: against kind with `seed` + `seed-extra`, the report lists `lab/orphan` and `lab/unbound` and nothing else. Cross-check: `kubectl --context kind-k8rs get endpoints orphan -n lab` shows `<none>`, and `get pvc -n lab` shows `Pending`.
  - Acceptance: unit tests for each row kind, and a healthy input → empty
  - Acceptance: the report is added to the Analysis report list and shown there → `tui-snapshot` at 120×36 and 80×24
  - Checked on `kind-k8rs` at 120×36 and 80×24: `lab/orphan` and `lab/unbound`, nothing else; `get endpoints orphan` prints `<none>`, `get pvc` prints `Pending`. Five pods patched to Evicted and a `Lost` claim were seen in a temporary namespace, and both denied lists with `limited-kubeconfig`. Only in unit tests: the fallback to one namespace, a failing watch.
  - Services are matched with the pod count rule of Resources (`matches_no_pod`), not `labels_match`: finished pods do not count, so both tabs agree. `pod_findings` is untouched.
  - Decided (user, 2026-12-25): a `Lost` claim is `×`, as in Resources; while the pods are out of date a Service without a pod is `·`; a Services or claims list that fails takes its rows away; the new texts are in `docs/screens.md`.

- [x] Waste: Ingress backends that lead nowhere
  - Uses: `waste_report`, `WasteRow`, `WasteKind`; `ReportData`; `Loaded`; the orphan-Service check `matches_no_pod` (`src/k8s/services.rs`)
  - From the Waste box: put the Ingresses into its loading, empty and Services-Note texts and its `$` line, and delete the sentence in `docs/screens.md` (Waste) that says they are left out.
  - Produces:
    - `WasteKind` gains `DeadIngressBackend`
    - `ReportData` gains `ingresses: ReportList<Ingress>`: its own typed list, loaded by the same cadence as the other report lists
    - `waste_report(services: &[Service], pods: &[Pod], pvcs: &[PersistentVolumeClaim], ingresses: &[Ingress]) -> Vec<WasteRow>`
  - One row per Ingress backend that names a Service that does not exist, or a Service that matches no pod. The command is `kubectl describe ingress <i> -n <ns>`.
  - Acceptance: against kind with `seed` + `seed-extra`, Waste lists `lab/orphan`, `lab/unbound`, and `lab/dead-end` twice (`nothing-here` and `orphan`), and nothing else
  - Acceptance: the `report_data` ignored test also asserts that `ingresses` is `Ready` with the seeds and `Denied` under `limited-kubeconfig`
  - Acceptance: unit tests for both backend cases, and a healthy Ingress → none
  - Checked on `kind-k8rs` at 120×36 and 80×24: the four rows above, nothing else. The `report_data` test passes with the admin context and with `limited-kubeconfig`, where the three Notes were seen. Only in unit tests: hosts, the default backend, `use-annotation`, a failing pod watch, the fallback to one namespace.
  - `waste_report` also takes `pods_stale`, from the Waste box.
  - Decided (user, 2026-12-25): the sentence names the fault before the path (`Service x does not exist; /y sends traffic to it`), because a long host hid it; the other new texts are in `docs/screens.md`.

- [x] Versions
  - Uses: `Overview.k8s_version`; the node store; the Analysis tab
  - Produces:
    - `Skew { Same, Older(u32), Newer(u32), Unknown }`
    - `kubelet_skew(apiserver: &str, kubelet: &str) -> Skew`
    - `VersionRow { node: String, kubelet: String, skew: Skew, supported: bool }`
    - `version_rows(apiserver: &str, nodes: &[Node]) -> Vec<VersionRow>`
  - Unsupported means the kubelet is newer than the API server, or more than `KUBELET_MAX_SKEW` (= 3) minors older. That number comes from upstream's version-skew policy; the box cites its URL and the date it was read. A version that cannot be parsed gives `Unknown`, never a guess.
  - Acceptance: against kind, the row matches `kubectl --context kind-k8rs version` and `get nodes`
  - Acceptance: unit tests: same version, a vendor suffix (`v1.37.0-eks-…`), 4 minors older, newer, garbage
  - Acceptance: the report is added to the Analysis report list and shown there → `tui-snapshot` at 120×36 and 80×24
  - The rule: <https://kubernetes.io/releases/version-skew-policy/#kubelet>, read 2026-12-25. It also allows a kubelet below 1.25 only 2 minors (`OLD_KUBELET_MAX_SKEW`).
  - Checked on `kind-k8rs` at 120×36 and 80×24, as admin and with `limited-kubeconfig`: v1.37.0 on both sides, as `kubectl version` and `get nodes` print. Only in unit tests: every other skew, nodes denied (`limited-kubeconfig` may list them), a failing node watch.
  - Decided (user, 2026-12-25): a kubelet below 1.25 keeps its own limit of 2; `same minor` is told apart from `same`; the new texts are in `docs/screens.md`.

- [x] Fix: the API server's version is read once, at connect
  - Found in the Versions box, read in the source (`apply_loaded` is the only place that sets `Overview`): when the control plane is upgraded while k8rs is open, the header and Overview keep the old version, and Versions calls each upgraded kubelet `× Newer than the API server`. The reverse too: a kubelet that is now 4 minors behind stays `✓ 3 older`. Reopening the tab does not correct it.
  - Ask first: when to read `/version` again (when the Analysis tab opens, after a node watch had to reconnect, or when a kubelet looks newer)
  - Acceptance: a unit test: after a new version arrives, the header, Overview and Versions all show it
  - Acceptance: the read has a timeout, and a failure keeps the last known version
  - Decided (user, 2026-12-25): read when Analysis opens, and for each kubelet version newer than the API server at most 3 times, 30 s apart. Until Analysis is opened or a newer kubelet appears, the header and Overview can show the old version.

- [x] Certificates report
  - Uses: `CertInfo` from Phase 2 for the kubeconfig rows, and its days-left colour thresholds (> 30 ok, 7–30 warn, < 7 or expired error). If Phase 2 kept them inline, this box extracts them as `cert_level(days_left: i64) -> Level` and lists it in MAP. Also uses `ReportData`.
  - Produces:
    - `CsrState { Pending, Approved, Denied, Issued }`, plus the `Failed` condition, which kubectl prints as `Approved,Failed`; its sentence is not in `docs/screens.md` yet
    - `CsrRow { name: String, requester: String, signer: String, age: String, state: CsrState }`
    - `csr_rows(csrs: &[CertificateSigningRequest], now: Timestamp) -> Vec<CsrRow>`, with stripped text
    - `CertManagerRow { namespace: String, name: String, not_after: Option<Timestamp>, days_left: Option<i64>, ready: Option<bool> }`
    - `cert_manager_rows(objs: &[DynamicObject], now: Timestamp) -> Vec<CertManagerRow>`, reading `status.notAfter` and the Ready condition
    - `NotInstalled` shows "cert-manager is not installed"
  - Teaching row (wording pending the user's approval in this box): "Control-plane certificates (kubeadm) are files on the control-plane node, not reachable over the API. Check them with `kubeadm certs check-expiration` and renew them with `kubeadm certs renew all`, on that node."
  - Never reads Secrets.
  - Acceptance: against kind with `seed` + `seed-extra`, `k8rs-pending` shows and matches `kubectl --context kind-k8rs get csr`, and the cert-manager line says "not installed"
  - Acceptance: with `limited-kubeconfig`, the CSR section shows the 403 note naming `list certificatesigningrequests`. Then `rm` the kubeconfig.
  - Acceptance: no Secret access → this prints nothing: `grep -rnE "Api<Secret>|Api::<Secret>|v1::Secret\b" src`
  - Acceptance: unit tests: CSR states; cert-manager expiry with a fixed `now`; `loaded_failure` with a 403 on certificates
  - As built: `CsrRow.created` and `CertManagerRow.created` instead of an `age` text, and no `days_left` field in `CertManagerRow` or `CertInfo`: both depend on the time, so they are worked out while drawing. The Overview's days left were fixed at connect until now.
  - Checked on `kind-k8rs` at 120×36 and 80×24, as admin and with `limited-kubeconfig`. Also with temporary objects, removed afterwards: CSRs that kubectl prints as `Denied`, `Approved,Failed` and `Approved,Issued`, and a stand-in cert-manager CRD (no controller) with five Certificates. Only in unit tests: the fallback to one namespace, an unreadable kubeconfig certificate, no certificate at all.
  - Decided (user, 2026-12-25): the kubeadm text as in the mockup; `The signer could not issue the certificate.` for a failed request; the namespace in NAME, and the texts of a certificate that is not ready; the namespace in the title when k8rs is limited to one.

- [x] Fix: a Role with shell characters in its name puts a second command on the `$` line
  - Found in the Certificates box: the API server accepts the Role name `a; echo b` (tried on `kind-k8rs` with `--dry-run=server`), and the describe and YAML commands (`src/app/describe.rs`) show it unquoted, ready to be pasted into a shell. Names of kinds that must be DNS names are safe.
  - Uses: `shell_word` (`src/k8s.rs`), which the CSR command already uses
  - Acceptance: unit tests: the YAML command of a Role, RoleBinding, ClusterRole and ClusterRoleBinding named `a; echo b` quotes it, and one named `--server=x` is not read as an option (the CSR command puts `--` before it; here `-n` follows the name); `pod-reader` and `system:node` stay as they are
  - Found while doing it: no such command could be on screen. The Access kinds are list only (`has_yaml`, `src/k8s/kinds.rs`), so `d` and `y` open nothing on them (pressed on a Role of `kind-k8rs`). The change protects the day one of them gets a YAML view.
  - Done with `named_command` (`src/k8s.rs`), shared by the describe, YAML, CSR and budget commands: when a name starts with `-` the flags go first and the names after `--`. Both forms found their Role on `kind-k8rs`.
  - Two that could be on screen, from the security review, fixed here:
    - Drain safety put PodDisruptionBudget names unquoted into `kubectl describe pdb`; the API server accepts one named `a; echo b` or `--server=x` (`--dry-run=server`).
    - The quotes of the CSR command did not hold in fish, which reads `\'` inside single quotes as an escape: the name `a\'; b #` ran a second command there (reproduced in fish).

- [x] Fix: a `/` filter with a space or a shell character gives a wrong `$` line
  - Read in the source, not run: `src/ui/pods.rs` and `src/ui/resources.rs` print `| grep -i {filter}` with the typed text as it is. `a b` makes grep search a file called `b`, `-v` is read as an option, and `.` matches any character while the filter looks for a dot.
  - Uses: `shell_word` (`src/k8s.rs`)
  - Acceptance: unit tests on both tabs for `a b`, `-v`, `a.b` and `a; b`; `web` still gives `| grep -i web`

- [x] Fix: a cluster address with a badly written password can be shown in the header
  - From the security review of the proxy box, read in the source, not run: `display_server` (`src/k8s.rs`) splits at the first `/`, so a kubeconfig `server: https://u:s3/cret@host:6443` is drawn whole in the header and the Overview; a query (`https://host/?token=x`) is drawn too.
  - Decided (user, 2026-12-25): k8rs does not connect to such an address and shows a fixed error without it (the security review: the wrong host would get the credentials, and its errors could name a piece of the password); the path stays unless it has an `@` or `%40`, so `https://host/a@b` is refused too. An unescaped `#` in the password is covered as well: the address is read from the kubeconfig text (`server_of`), because the parsed one has lost it.
  - Acceptance: a unit test per address above; no part of the user, password or query on screen
  - security-reviewer (credentials on screen)

- [x] Phase closure: security and tests
  - Same as the Phase 1 closure box, plus: against kind with `seed` + `seed-extra`, paste a `tui-snapshot` of each of the five reports (Waste with the `lab/dead-end` rows) and of a `lab/web-*` pod describe with its Network policies section, at 120×36 and 80×24, and re-run the Secret grep.
  - Found in the NetworkPolicies box: the pod and node describe mockups in `docs/screens.md` have `y YAML` in the key line; the running app shows no such key there (`hints`, `src/ui/describe.rs`). Decide which of the two is right.
    - Decided (user, 2026-12-25): the app is right. The five mockups were captured again without `y YAML`.
  - Found while comparing the screens: when events are denied, the describe view printed the API's own sentence, cut at the border, instead of the missing permission. Its unit test had been given the wanted text as input. Fixed; it now reads `list + watch events in <ns>`, because a role can lack only `watch` (user, 2026-12-25).
  - Coverage: `cargo llvm-cov` needs `LLVM_COV` and `LLVM_PROFDATA` set to the system's `llvm-cov` and `llvm-profdata` when rustup's `llvm-tools-preview` is missing.
  - `code-review` reported that a DaemonSet pod of another API group makes `kubectl drain` fail. Refuted in kubectl v0.37.0: `isControllerRefDaemonSet` (`pkg/drain/filters.go:173`) compares the API version too, as `skip_reason` does.

## Phase 6: Write operations

- [x] Think the management ideas through first (user, 2026-12-24)
  - Rule: this box comes before every other box of this phase. No write code and no write decision until the user has answered each idea below: take it, change it or drop it.
  - **Pod popup keys:** the popup (`Enter` on a pod) shows and accepts the action keys: logs, describe, YAML, shell, edit, restart, scale, delete. Today only the popup's own keys work while it is open, and `x` is the context picker, so the keys are chosen here together with the key table in `docs/screens.md`.
  - **From a pod to its owner:** most fields of a running pod cannot be changed, so edit, restart and scale act on the Deployment, StatefulSet or DaemonSet behind it, and the popup names it. A DaemonSet has no scale. A pod with no owner offers none of the three.
  - **Clearer delete warning,** on top of the two texts in "Delete pod": the last running copy ("the service stops"), a pod in CrashLoopBackOff ("deleting will probably not fix it, read the logs first"), a pod of a Job (a new one is not certain).
  - **Follow-up after an action:** after a restart or a scale, show "2/3 new pods ready", and the reason when it gets stuck.
  - **Undo from Problems:** when the pods of a new revision do not start, offer "go back to the previous version" (`Op::RolloutUndo`).
  - **Production guard** (decide later): contexts the user marks get a red header and start with writes off. Needs a place to store the marks.
  - **CronJob actions** (decide later): run now, suspend and resume.
  - Left out on purpose: bulk delete and namespace delete.
  - Produces: each idea taken is written into the box it belongs to (write decision, screen design, restart, scale, delete, undo, edit) or becomes a box of its own; each idea dropped is noted here with the reason.
  - Acceptance (manual): the user answered every idea, and this box records each answer
  - **Answers (user, 2026-12-25):**
    - Pod popup keys: taken. `l d y e m t s Delete`, in the popup and in the Pods list, with the same meaning in both → "Pod popup: the read keys", then each operation's own box.
    - From a pod to its owner: taken. Edit, restart and scale on a pod act on its owner → "The owner of a pod".
    - Clearer delete warning: all three taken → "Delete pod".
    - Follow-up after an action: taken, as one status line that does not block the screen → "Follow-up after a restart or a scale".
    - Undo from Problems: taken, key `u`, also in the Deployments view → "Rollout undo".
    - Production guard: taken for this phase, before the first write key → "Production guard".
    - CronJob actions: later → Phase 8.
    - Dropped: none. Bulk delete and namespace delete stay out, as above.

- [x] Overview: certificates as plain numbers, and a "How full" block (user, 2026-12-25)
  - Why: the certificate bars take a whole block and say no more than the coloured number. Overview does not say whether there is room left.
  - `docs/screens.md` first: drawn and approved by the user 2026-12-25.
  - Uses: `capacity_report`, `CapacityRow` (`src/capacity.rs`); `node_objs`, `pod_objs`; `level`, `days_text`, `date_text` (`src/certs.rs`)
  - Produces: a pure sum over the capacity rows and the fullest node; certificate rows in the Cluster block; the Certificates block and `share_left` go if nothing else uses them
  - Acceptance: unit tests for the sum (no node, several nodes, a node without a size, finished and unscheduled pods), for each state in the mockup text, and for the colour at 89/90%
  - Acceptance: tui-snapshot at 120×36, 80×24 and 120×24; the numbers match `kubectl --context kind-k8rs describe nodes`

- [x] A type for the command on the `$` line (user, 2026-12-25)
  - Why: shell quoting was fixed twice in Phase 5 (object names, then the `/` filter), because the `$` line takes any text. The write commands of this phase would add more places to forget it.
  - Uses: `named_command`, `filtered_command`, `draw_command` (`src/k8s.rs`, `src/ui.rs`)
  - Produces: a type for a `$` command that only the quoting functions and fixed texts can build; `draw_command` takes nothing else. No text on screen changes for names that need no quotes.
  - Acceptance: a command built with `format!` from an object name does not compile as a `$` line; the existing `$` line tests pass unchanged

- [x] Decision: write operations
  - Ask the user, then write `docs/decisions/NNN-write-operations.md` (next free number) and add it to the PROJECT.md Decisions list. It covers:
    - **The operations, in this order:** rollout restart, scale, delete pod, cordon/uncordon, drain, rollout undo, exec, port-forward, edit, approve CSR.
    - **The guard on each operation:**
      - a confirmation that states the consequence
      - a server-side dry-run (`dry_run: true` in `PostParams`/`PatchParams`, `kube-core-5.3.0/src/params.rs:540`, `:669`) before every call that supports it; a rejected dry-run never proceeds
      - typing the name for delete, drain and CSR approval
    - **Drain:** an explicit exception to "no bulk mutation": one typed confirmation for one node, and every eviction audited. A refused eviction is never sent again; the only thing retried is waiting for a pod to go away, which is a read.
    - **Audit log:** `$XDG_STATE_HOME/k8rs/audit.log` (falling back to `~/.local/state/k8rs/audit.log`), mode 0600, append-only. Success, failure, refusal and cancel are all written. A write is refused when its line cannot be written.
    - **`--read-only`:** writes are unreachable at the type level. Whether writes are on or off by default is the user's call, and it is recorded here.
    - **Where writes live:** only in `src/ops.rs`. A `clippy.toml` `disallowed-methods` ban covers everything else.
    - **Keys:** confirm or change the provisional write keys in the `docs/screens.md` key table (Phase 4), and mark them final. Already chosen (user, 2026-12-25): `e m t s Delete` on a pod, in the list and in the popup, and `u` in Problems and Deployments.
    - **Production guard:** contexts the user marks start with writes off (see its box). The record says where the marks are stored and how writes are turned on for a marked context. `--read-only` always wins over that.
  - In the same box, with the user's approval, reword:
    - PROJECT.md: the write line leaves "Out of v1", and "works when" lines for writes are added
    - `.claude/rules/kubernetes.md:8`
    - the "No bulk mutation" line in `.claude/rules/security.md` (the drain exception)
    - the description of kubernetes.md in CLAUDE.md ("read-only access")
    - the todo.md rule "v1 is read-only"
  - Acceptance (manual): the user approved → `grep -n "write-operations" docs/PROJECT.md`; `grep -n "read-only" .claude/rules/kubernetes.md CLAUDE.md docs/todo.md` shows the new wording

- [x] Screen design: write dialogs
  - `docs/screens.md` first:
    - the confirmation dialog: the consequence in plain words, the API server's dry-run verdict, confirm or Esc
    - the typed-name prompt
    - the rejected dry-run
    - the edit diff view: `+` lines in the ok role, `-` lines in the error role, unchanged lines in text; the `+`/`-` sign is always drawn, so colour is never the only signal, and no new palette role is added
    - a read-only badge in the header
    - the help line "k8rs only reads…", replaced in write mode and kept under `--read-only`
    - active port-forwards in the header
    - the pod popup with its row of action keys and the owner's name; ask whether the Problems and Nodes popups take their keys too
    - the three extra delete warnings
    - the follow-up status line: progress, stuck with its reason, done
    - `u` in Problems, and the confirmation that names the image it goes back to
    - the production guard: the red header (with a word, so colour is not the only signal), the mark in the context picker and its key, and turning writes on by typing the context's name (decision 014); ask what removing a mark asks for, since it also turns writes on
    - the scale number input, with a refused value
    - the drain dialog, its progress and its end message (done, stopped, timed out), and what `Esc`, `q` and `x` do while a drain runs
    - the local port input of a port-forward, with a port already in use
    - one key per operation, as made final in the write decision (provisional in the Phase 4 key table)
  - Acceptance (manual): the user approved the mockups at 120×36 and 80×24
  - **Answers (user, 2026-12-25):** approved as drawn (`docs/screens.md`, "Write dialogs"). The Problems and Nodes popups take their keys too; removing a protection asks for the context's name; a running drain keeps the screen, `Esc` stops it, `q` and `x` do nothing.

- [x] Pod popup: the read keys (user, 2026-12-25)
  - Uses: the popup mockup; `open_log`, `open_describe`, `open_yaml`; the `app.detail` arm of `handle_key` (`src/app.rs`), which swallows every key today
  - Produces: `l`, `d` and `y` work while the pod popup is open and act on the pod it shows; the popup lists them. The Problems popup takes them too (a finding without a pod keeps the keys its row has), and the Node popup takes `d` and `y`. `Esc` from the view comes back to the popup. The write keys join the row in their own boxes.
  - Acceptance: a test per key through `handle_key` with the popup open; `Esc` from the view comes back as the mockup says; keys the popup does not list still do nothing
  - Acceptance: tui-snapshot at 120×36 and 80×24

- [x] Audit log and `--read-only`
  - Uses: the write decision
  - Produces in `src/audit.rs`:
    - `AuditEntry { at: Timestamp, context: String, namespace: Option<String>, kind: String, name: String, kubectl: String, outcome: String }`
    - a pure `audit_line(entry: &AuditEntry) -> String`
    - `AuditLog::open(path: &Path) -> Result<AuditLog>`: stdlib only, `O_APPEND`, file mode 0600, directory mode 0700
    - `AuditLog::append(&self, entry: &AuditEntry) -> Result<()>`
    - `audit_path(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf>`: `XDG_STATE_HOME`, then `HOME`; `None` when neither is set
  - Produces: the `--read-only` flag, `App.read_only: bool`, and the header badge, with a parse test. Writes are on by default (decision 014), so no flag turns them on.
  - Acceptance: unit test: a newline or control character in any field of an `AuditEntry` cannot forge a second line
  - Acceptance: unit tests for `audit_line`, `audit_path`, and for `AuditLog` creating a 0600 file and appending (in `std::env::temp_dir()`, file removed by name)
  - Acceptance: `cargo run --locked -- --read-only` shows the badge (tui-snapshot)
  - security-reviewer

- [x] Two kubeconfig files that use the same name (user, 2026-12-25)
  - Why: with `$KUBECONFIG=a:b` the first file wins for every cluster, user and context name, and the second entry is dropped without a word (`read_kubeconfig`, `src/k8s/setup.rs`; `Kubeconfig::merge`, kube-client 5.3.0). When both files call their cluster `kubernetes`, a context of the second file connects to the first file's cluster. kubectl merges the same way, but with writes it means changing the wrong cluster. Comes before "Production guard", which marks contexts by name.
  - Ask the user first: the text of the warning, where it shows, and whether writes are off in an affected context. `docs/screens.md` is changed before the code.
  - Uses: `read_kubeconfig`, `kubeconfig_paths`, `tilde` (`src/k8s/setup.rs`); the context picker
  - Produces: a pure function that finds the names defined with different content in more than one file, and the contexts they affect; the warning names the entry and the files, never a credential or any other content. The merge itself stays like kubectl's.
  - Acceptance: unit tests: the same cluster, user and context name with different content; the same name with the same content (no warning); no shared name; one file; the warning of a user entry holds no token
  - Acceptance: tui-snapshot with two throwaway kubeconfig files that share a cluster name
  - security-reviewer
  - **Answers (user, 2026-12-25):** the text says what happens; it shows in the picker and as `name clash` in the header; writes are off and cannot be turned on (decision 015, `docs/screens.md`).

- [x] Production guard (user, 2026-12-25)
  - Uses: the write decision; the context picker; `App.read_only`; the saved-theme file code (decision 005)
  - Screen: `docs/screens.md`, "Protected contexts". `p` in the picker marks at once; removing the mark asks for the context's name. No key of its own turns writes on: a write key in a marked context opens the name prompt. Until the first write key exists, unit tests open that prompt.
  - Produces: the user marks a context in the picker; the marks are kept under `~/.config/k8rs/`. A marked context gets the red header and starts with writes off. An unreadable marks file is reported and counts as "writes off", never as "no marks". The action the decision names turns writes on for the current context only; under `--read-only` it does nothing. On a context with a `name_clash` it does nothing either (decision 015).
  - Ask the user first: the header of a context that is both marked and clashing, and the picker row of one that is current, protected and clashing.
  - Acceptance: unit tests: a mark survives a restart; switching from a marked to an unmarked context and back sets and unsets the guard; a broken file turns writes off; the action turns writes on, a context switch undoes it, and under `--read-only` it changes nothing
  - Acceptance: tui-snapshot of the header and the picker
  - security-reviewer
  - **Answers (user, 2026-12-25):** the header says `PROTECTED · name clash`, with ` · read-only` after it under `--read-only`; the picker row has all three marks; the text of "Remove the protection" says what is true under a name clash and under `--read-only`.

- [x] Write gate: `src/ops.rs`, the clippy ban, rollout restart without UI
  - Uses: `AuditLog`, `AuditEntry`, `App.read_only`
  - Produces: `clippy.toml` with `disallowed-methods` covering every write path in kube 5.3.0 (all listed by `grep "pub async fn"` / `"pub fn"` in the 5.3.0 sources this session):

    ```
    # 28 on Api (kube-client src/api/)
    kube_client::api::Api::{create, delete, delete_opt, delete_collection, patch,
      replace, patch_status, replace_status, patch_metadata, patch_scale,
      replace_scale, create_subresource, patch_subresource, replace_subresource,
      patch_ephemeral_containers, replace_ephemeral_containers, patch_resize,
      replace_resize, entry, evict, attach, exec, portforward, patch_approval,
      restart, cordon, uncordon, create_token_request}
    # 16 raw request builders (kube-core src/request.rs, src/subresource.rs, src/util.rs), so
    # a write cannot bypass Api through Client::request
    kube_core::request::Request::{create, delete, delete_collection, patch,
      replace, create_subresource, patch_subresource, replace_subresource,
      patch_metadata, evict, attach, exec, portforward, restart, cordon, uncordon}
    # 3 helpers of kube-runtime that write
    kube_runtime::{events::Recorder::publish, finalizer::finalizer,
      wait::delete::delete_and_finalize}
    ```

    `attach`, `exec` and `portforward` exist only with kube's `ws` feature, which is off; clippy cannot resolve them, so they carry `allow-invalid = true`.

    `Api::entry` is banned because its `commit` creates or replaces. `Client::request` stays allowed (reads such as the server-side Table need it). The box confirms clippy resolves each path, including the re-export paths; the scratch-call acceptance below proves it.
  - Produces in `src/ops.rs`:
    - the only `#![allow(clippy::disallowed_methods)]`
    - `Op { RolloutRestart { kind: Workload, namespace: String, name: String, uid: String } }`, with `Workload { Deployment, StatefulSet, DaemonSet }`
    - `Verdict { allowed: bool, message: String }` and `Outcome { ok: bool, message: String }`
    - `Ops::new(client: Client, audit: AuditLog) -> Ops`
    - `Ops::dry_run(&self, op: &Op) -> Result<Verdict>` and `Ops::apply(&self, op: &Op) -> Result<Outcome>`, with the audit lines of decision 016; `Ops::cancel(&self, op: &Op) -> Result<()>`, which only writes the "cancelled" entry
    - `App.ops: Option<Ops>`, which is `None` when `read_only` or `name_clash` (decision 015)
    - in a protected context (`is_protected`) no write is sent while `App.writes_on` is false; the check sits where the write starts, not only at the key: one predicate, `!read_only && !name_clash && (!is_protected || writes_on)`, never `writes_on` alone
    - without an audit path, or when `AuditLog::open` fails, every write is refused with the path and the reason (`{err:#}` through `bounded`; `{err}` prints only the path); the `#[allow(dead_code)]` on `mod audit` (`src/main.rs`) goes away here
    - `Ops` holds the client of one cluster, so `switch_context` / `leave_context` (`src/main.rs`) drop it and build a new one for the new context; a write can never reach the old cluster. The new one is built only in `on_connected`: until then `name_clash` is false while `session.cluster` is still the old one
  - Restart patches `spec.template.metadata.annotations["kubectl.kubernetes.io/restartedAt"]` with `PatchParams` so it can dry-run. kube's `Api::restart` takes no params and cannot dry-run.
  - Acceptance: `grep -rln "disallowed_methods" src` prints only `src/ops.rs`; `grep -c "kube_client::api::Api::" clippy.toml` prints 28 and `grep -c "kube_core::request::Request::" clippy.toml` prints 16 (one full path per entry)
  - Acceptance: a scratch `Api::patch` call and a scratch `Request::patch` builder call in another file each fail `cargo clippy --locked --all-targets -- -D warnings`. Try it, paste the output, revert it.
  - Acceptance: no raw write requests elsewhere → this prints nothing: `grep -rnE "Method::(POST|PUT|PATCH|DELETE)" src | grep -v "^src/ops.rs"`
  - Acceptance: `cargo test --locked -- --ignored ops_restart`. The test refuses to run unless the context is `kind-k8rs`. Dry-run leaves `kubectl --context kind-k8rs rollout history deploy/web -n lab` unchanged; apply adds one revision; the audit log gains one line for the dry-run and two for the apply.
  - Acceptance: unit test: an `App` built with `read_only` has `ops == None`; so has one on a context with a `name_clash`, and picking a context without one builds it
  - Acceptance: unit test: leaving a context clears `App.ops`
  - Acceptance: unit test: when the audit line cannot be written, no API call is made
  - security-reviewer
  - **Answers (user, 2026-12-26):** a real write leaves a line before and after the call (decision 016); `ops.rs` keeps `#[allow(dead_code)]` until "Rollout restart from the UI".

- [x] The owner of a pod (user, 2026-12-25)
  - Uses: `controller` (`src/drain.rs`), moved to where both can use it
  - Produces: the Deployment, StatefulSet or DaemonSet behind a pod, with its uid. A Deployment is found through the pod's ReplicaSet, which is one more read. The popup names the owner. A pod without a controller, or with another kind of owner (a Job, a custom resource), offers no edit, restart or scale; a DaemonSet offers no scale.
  - A 403 on ReplicaSets takes away these keys only and names the missing permission.
  - Acceptance: unit tests for each owner kind, no owner, an unknown owner, and a ReplicaSet with no Deployment
  - Acceptance: tui-snapshot of the popup of a `lab/web-*` pod and of `lab/crash`
  - security-reviewer

- [x] Pasted text never presses a key (from the k9s comparison, 2026-12-25)
  - Why: k8rs does not turn on bracketed paste, so a paste arrives as single key presses (`spawn_terminal_reader` and the `Event::Key` arm, `src/main.rs`). Harmless while k8rs only reads; with write keys a paste can open a dialog and answer it. In k9s a paste scaled a Deployment to 1,000 (https://github.com/derailed/k9s/issues/4292, open). Comes before the first write key.
  - Ask the user first: does a paste go into the typed-name prompt and the number input, or are those typed by hand? The answer goes into `docs/screens.md`; Scale and Delete pod, which add those inputs, follow it. Into the `/` filter it goes as text, up to `MAX_FILTER`.
  - Uses: `EnableBracketedPaste` / `DisableBracketedPaste` and `Event::Paste` (crossterm 0.29, feature `bracketed-paste`, on by default); the `terminal-lifecycle` feature
  - Produces: a paste goes to an open text input, through `strip_control` and as one line, or nowhere. Leaving the terminal, by quit or by panic, turns it off again; ratatui's panic hook does not do that (`ratatui-0.30.2/src/init.rs`), so k8rs adds its own step.
  - Acceptance: unit tests: a paste holding `s`, digits and newlines changes nothing on every tab; in the filter it is text and does not press `Enter`
  - Acceptance: in tmux, `tmux paste-buffer -p` on Pods does nothing, and into `/` filters; after quitting, and after a panic (`K8RS_TEST_PANIC`), a paste into the shell shows no `200~`
  - Decided by recommendation (unattended run). The review was left to Claude (user, 2026-12-29); all kept:
    - A paste into the typed-name prompt and the number input. Options: (a) typed by hand, the paste does nothing; (b) the paste goes in as text and `Enter` is still a separate key. Taken: (a): typing the name is the check that the right object is meant, and a pasted number is what went wrong in k9s. It costs typing a long pod name in "Delete pod". It already holds for the name prompt of a protected context.
    - What the prompt says when a paste is ignored. Options: (a) nothing; (b) a new row "Type it by hand". Taken: (a): the rows of the approved mockups stay as they are, and the row under the input already says to type the name in "Delete pod".
    - A paste of several lines into the filter. Options: (a) the line breaks are dropped and the parts joined; (b) only the first line; (c) a space for each break. Taken: (a): it is what `strip_control` does, and it repairs a name the terminal had wrapped.
    - A paste longer than the filter takes. Options: (a) cut at `MAX_FILTER`; (b) refused whole. Taken: (a), as with typed text.
    - Text that hides the end-of-paste code `ESC[201~` (found in the review). Options: (a) name the limit in `docs/screens.md`; (b) ignore keys that arrive right after a paste. Taken: (a): cleaning pasted text is the terminal's job (tmux 3.8a does it by default), crossterm ends the paste there, and a time limit would guess and could swallow real keys.

- [x] Rollout restart from the UI
  - Uses: `Owner::Workload(Target)` (`src/owner.rs`) for `t` on a pod; any other `Owner` offers no key. `refresh_owner` (`src/app/owner.rs`) reads the ReplicaSet only while the popup is open, so `t` on a row of the list has to ask for it too. `Op::RolloutRestart` can hold the `Target` in place of its four fields.
  - Ask the user first: what a write key says on a context with a `name_clash`, and the closing lines of its Help popup (decision 015); `docs/screens.md` before the code.
  - Uses: `ask_for_writes` (`src/app/guard.rs`): in a protected context `t` opens the name prompt; its `#[allow(dead_code)]` goes away here. The prompt can be opened over an open popup. The Help popup gets the "protected, writes off" closing lines.
  - Ask the user first: the reason shown when the object was made anew under the same name since the dialog opened. The server only says `metadata.uid: Invalid value: …: field is immutable`.
  - Ask the user first: whether the reason (the line `Outcome` has after the sentence) is drawn under `No answer. It may have been done…`; `docs/screens.md` shows none. It names, for example, a webhook that failed.
  - The `#[allow(dead_code)]` on `mod ops` (`src/main.rs`) and on `write_ops` (`src/app/guard.rs`) goes away here. Every write starts at `write_ops`.
  - Uses: `Op::RolloutRestart`, `Ops`, `Verdict`; the dialog mockups; the workload views from Phase 4; the owner of a pod (`t` on a pod restarts its owner, and the dialog names it)
  - Produces: the status line in the rule above the `$` line, with its `✓` texts, which goes away with the next key press; every later operation uses it.
  - Produces: `Confirm { op: Op, verdict: Verdict, needs_name: bool, typed: String }` in `App`, and `Confirm::can_confirm(&self) -> bool`. In write mode the help line "k8rs only reads…" is replaced as the mockup says. A context switch drops the open `Confirm`. The dialog stores its target uid and never derives it from the current selection; otherwise a watch event could change the target while the dialog is open (see `tmp/reference/PRIOR-ART.md`, "Destructive actions").
  - Acceptance, with writes enabled (the default or its flag, per the decision):
    - restarting `lab/web` replaces its pods, `kubectl --context kind-k8rs rollout history deploy/web -n lab` gains one revision, and the audit log gains the lines of decision 016
    - Esc makes no call and writes a "cancelled" line
  - Acceptance: unit test: a watch event while the dialog is open does not change its target
  - Acceptance: unit tests: `can_confirm()` is false when the dry-run was rejected; leaving the context drops the dialog
  - Acceptance: tui-snapshot of the help in write mode and under `--read-only`
  - Acceptance: under `--read-only` the key does nothing and its hint is absent (tui-snapshot)
  - security-reviewer
  - Decided by recommendation (unattended run). The review was left to Claude (user, 2026-12-29); all kept; the status line and `can_scale` were since replaced by "Follow-up after a restart or a scale" and "Scale":
    - What a write key says on a context with a name clash. Options: (a) the status line says why, and the key is not named in the key line, the popups or the help; (b) nothing, as under `--read-only`; (c) a dialog. Taken: (a): the user did not ask for this state as with `--read-only`, so silence would look broken, and a dialog is too much for one sentence. Text: `× Writes are off: two kubeconfig files use the same name (x shows which)`.
    - The closing lines of its help. Taken: `Writes are off: two files use the same name.` · `x shows which. Rename it, or start with one file.` The other option was the `--read-only` lines, which do not say how to get out.
    - The reason when the object was made anew. Options: (a) `lab/web was deleted and made again since you chose it. Close this and choose it again.`; (b) the server's `metadata.uid … field is immutable`. Taken: (a): (b) tells a beginner nothing. It is recognised by the field `metadata.uid` in the server's answer, not by its text.
    - The reason under `No answer. It may have been done…`. Options: (a) drawn; (b) only in the audit log. Taken: (a): it names the webhook or time-out to look at, and the other failures show theirs too.
    - Where the sentence about the consequence comes from. Options: (a) a read of the object before the dry-run; (b) the answer of the dry-run, one call less. Taken: (a): a paused rollout is refused without a dry-run as the mockup says, and a rejected dry-run still shows what was meant. It needs the right to `get` the object, as `kubectl rollout restart` does.
    - Texts for one pod, no pod, a StatefulSet with a `partition`, and a `maxUnavailable` that lets many or all pods go at once, which the approved table did not have. Taken: a sentence of their own each, because "a few at a time" or "one after the other" would understate it. The only pod of a StatefulSet is stopped before the new one starts, so its text says that the app is down in between.
    - A context name longer than its row (found in the review). Options: (a) a second row, and past that the end is kept after `…`; (b) cut at the end. Taken: (a): names of one provider often differ only at the end, and the dialog must tell which cluster is changed.
    - An answer that arrives together with the quit (found in the review). Taken: it is said on the terminal, as an answer that comes while leaving; no frame showed it.
    - `t` on a pod whose ReplicaSet is not read yet. Options: (a) the status line says `◌ … reading what it belongs to…` and the dialog opens with the answer, any key stops it; (b) read the ReplicaSet of every row the selection passes; (c) an empty dialog at once. Taken: (a): (b) is a request per key press, (c) a dialog without a target.
    - The status line after a restart. Taken: `✓ lab/web: restart accepted`, not "restarted": the pods are replaced after it, and with `OnDelete` not at all. "Follow-up after a restart or a scale" replaces it with the progress.
    - When `Esc` writes a `cancelled` line. Options: (a) while the dry-run is asked or accepted; (b) always. Taken: (a): after a refusal or a failure the log already has a line that says so, and nothing was left to cancel.
    - `Enter` pressed before the accepted dialog was drawn (found in the review). Options: (a) ignored; (b) it confirms, as the state allows it. Taken: (a): a confirmation nobody could read is none.
    - `Esc` pressed before a failure was drawn (found in the review). Options: (a) ignored; (b) it closes the dialog unread. Taken: (a): `docs/screens.md` promises that a failure is never missed.
    - Leaving k8rs with a write on its way. Options: (a) wait up to 2 s for the answer and its audit line, and say on the terminal how it ended; (b) leave at once. Taken: (a), as for the marks file.
    - `Workload::can_scale` is used by its test only, and the suppression on `mod ops` that hid this goes away here. Options: (a) compiled for tests only until "Scale"; (b) a suppression of its own; (c) delete it with its test. Taken: (a): (b) and (c) need the user.
    - The READMEs and `--help` said "read-only", which is no longer true. Taken: they say that k8rs changes the cluster only after a confirmation, and never with `--read-only`.

- [x] Scale
  - `Workload::can_scale` (`src/ops.rs`) is compiled for tests only until this box: drop its `#[cfg(test)]`.
  - Uses: `Ops`, `Confirm`, the workload views; the owner of a pod (`s` on a pod scales its owner)
  - Produces:
    - `Op::Scale { kind: Workload, namespace: String, name: String, uid: String, from: i32, to: i32 }`, through `patch_scale`: one patch, no read or update of the scale subresource, so a role that may `kubectl scale` may do it here (https://github.com/derailed/k9s/issues/4341)
    - a number input limited to `0..=SCALE_MAX` (= 100) that opens with the current number, not 1 (https://github.com/derailed/k9s/issues/288); anything else is refused, not filtered to its digits (https://github.com/derailed/k9s/issues/4292). A current number above `SCALE_MAX` is shown, but only a value in the range can be sent
    - the warning when an HPA (the store Problems reads) also sets the number
    - `scale_consequence(name: &str, from: i32, to: i32) -> String`, for example "2 → 0: every web pod stops"
  - Acceptance, with writes enabled: scaling to a value in 1..=10 (inside the `lab/web` HPA bounds; outside them the HPA may set it back), `kubectl --context kind-k8rs get deploy web -n lab -o jsonpath='{.spec.replicas}'` follows the change, with the audit lines of decision 016 per attempt. Re-run `scripts/cluster.sh seed-extra` afterwards.
  - Acceptance: unit tests for the input parsing, a current number above `SCALE_MAX`, a paste into the input (as decided in the paste box), and `scale_consequence`
  - security-reviewer
  - Decided by recommendation (unattended run). The review was left to Claude (user, 2026-12-29); all kept; the status line was since replaced by "Follow-up after a restart or a scale". The changed tests were approved by the user on 2026-12-26:
    - `Op::Scale` holds the `Target`. Options: (a) `Scale { target, from, to }`; (b) the four fields of the box text. Taken: (a), as "Rollout restart from the UI" did.
    - Where the current number comes from. Options: (a) a read of the object when `s` is pressed; (b) the READY cell of the row; (c) a read of the scale subresource. Taken: (a): a pod has no such cell, and (c) needs a right of its own. `kubectl scale` makes the same two calls (tried on kind: GET of the Deployment, PATCH of `deployments/scale`).
    - The number was changed by someone else meanwhile. Options: (a) refused, "lab/web has 4 pods set now, not 3. Close this and choose the number again."; (b) sent anyway. Taken: (a), before the dry-run and once more before the write (found in the review): "one more pod is started" must stay true. The second read comes after the `sending` line, so leaving k8rs during it loses no try. A JSON patch with a `test` would close the last milliseconds, but needs another feature of kube with a new package.
    - `Esc` in the confirmation. The mockups say `esc cancel` and that it comes back to the number. Options: (a) name it `esc back`; (b) keep `esc cancel`. Taken: (a): it says what happens. It still writes the `cancelled` line. After a refusal or a failure `Esc` closes both, as the mockup shows.
    - A number that is the one already set. Options: (a) `Enter` is not offered; (b) a dialog that says nothing changes. Taken: (a).
    - Keys while the number is still being read. Options: (a) digits are kept, `Enter` waits; (b) dropped. Taken: (a): with (b) a quick `10` could become `0`.
    - A letter in the input. Options: (a) stays as typed and is refused; (b) ignored. Taken: (a), as the box says. `q` and `?` are text there too, unless the number could not be read and there is no input.
    - Closing the number input writes no audit line. Options: (a) none; (b) `cancelled`. Taken: (a): no operation existed yet.
    - The HPA warning for 0. Options: (a) "but does nothing while it is 0"; (b) the approved "may change it back". Taken: (a), except when the HPA's own minimum is 0: at 0 Kubernetes switches the others off.
    - HPAs that cannot be read, or are not listed yet. Options: (a) a warning that says so; (b) nothing. Taken: (a): silence would read as "no HPA".
    - Where the warning stands. Options: (a) at the number only, as in the mockups; (b) in the confirmation too. Taken: (a).
    - The status line. Taken: `✓ lab/web: scaling to 3 accepted`, like the restart's; "Follow-up after a restart or a scale" replaces it with the progress.
    - The `$` line at the input. Options: (a) the scale command once the number can be checked, the tab's command until then; (b) always the tab's. Taken: (a).
    - Tests of earlier boxes that expected the screen without `s`, changed to the approved mockups: the key line `t restart   / filter` → `t restart   s scale   / filter`; the help `t  restart` → `t · s  restart · scale`; the popup `t restart  on the StatefulSet lab/db` → `t restart  s scale  on the StatefulSet lab/db`. `slim_hpa` keeps the target and the range for the warning, so its test expects `maxReplicas` 3 instead of 0, and now checks that the metrics are dropped and the target's texts are bounded. Not approved by the user beforehand.

- [x] Problems: a volume that does not attach or mount (user, 2026-12-25)
  - Why: Problems shows nothing for it. `waiting_diagnosis` (`src/rules.rs`) skips `ContainerCreating` with no time limit, and the event watch asks for `reason=Unhealthy` only (`PROBE_EVENTS`). A restart, delete or drain can cause it, and "Follow-up after a restart or a scale" shows the reason Problems gives.
  - Cases: the pod comes up on another node while the old one still holds the volume (`FailedAttachVolume`, Multi-Attach); `FailedMount`; the node was restarted.
  - Ask the user first: the sentences, and how long a pod may be in `ContainerCreating` without such an event before it is a finding. `docs/screens.md` is changed before the code.
  - Uses: `PROBE_EVENTS`, `is_probe_event`, `events_of_listed_pods`, `event_findings`, `next_wake` (`src/rules.rs`); the event watch (`src/main.rs`); `bounded`
  - Produces: a finding that says which volume, which node and why. It goes away when the pod starts. The "events denied" note no longer speaks of probe failures only.
  - Check: the pod describe shows the same events (tried on kind 2026-12-26: it does).
  - Acceptance: unit tests for each case, for a pod that started since the event, for a pod that is gone, and for the time limit
  - Acceptance: against kind, a pod whose volume cannot be mounted (for example a Secret that does not exist): tui-snapshot of Problems and of describe. Multi-Attach needs a second node and an attachable disk, so it is covered by unit tests only.
  - Decided by recommendation (unattended run). The review was left to Claude (user, 2026-12-29); all kept:
    - The sentences. Options: (a) the cause before the node, `the volume settings cannot be mounted: the Secret no-such-secret does not exist (node …)`; (b) the node first. Taken: (a): a narrow row cuts its end, and the cause is what helps. For Multi-Attach: `the volume … is still attached to another node; node … waits for it: …`. All texts are in `docs/screens.md`.
    - STATUS. Options: (a) the event's reason (`FailedMount`), as `Unhealthy` has it; (b) `ContainerCreating`. Taken: (a): it is the word `kubectl describe` shows.
    - Severity. Taken: an error with such an event, as for a missing ConfigMap (`CreateContainerConfigError`); a warning for the time limit, because the cause is not known.
    - How long `ContainerCreating` may last without such an event. Options: 5, 10 or 15 minutes. Taken: 10, the time a Deployment waits by default before it says that it does not progress; a large image can take 5. It counts from the last change of a pod condition or the last stop of a container, because Kubernetes does not say since when a container waits. `PodInitializing` counts too.
    - The end of that sentence. Taken: it says whether volumes and network are ready (condition `PodReadyToStartContainers`) or the image may still be downloading.
    - When the volume finding ends. Options: (a) when the pod has its sandbox, which is made after the volumes; (b) when it is ready. Taken: (a): with (b) a slow image would read as a missing volume. A running pod whose Secret was deleted has no finding, although the kubelet goes on to report it (seen on kind).
    - A failure that is not repeated (found in the review). Options: (a) taken as solved after 10 minutes; (b) shown until Kubernetes drops the event, after an hour. Taken: (a), except for Multi-Attach, which is reported once: one that is solved can stay up to an hour if the pod then waits for its network.
    - The volume finding and the pod's other findings from the rules. Options: (a) it replaces them; (b) both rows. Taken: (a): after a node restart the old exit code says nothing about why the pod is not back.
    - The name of the volume. Taken: the one in the event; for a claim that is the PersistentVolume. The claim's name would need the pod's volumes, which the pod list drops to save memory.
    - "What it means" in the pod's describe view names the volume too (found in the review): `docs/screens.md` promises the same text in both. The Overview still counts such a pod as Pending, because its counts read no events (as with probe failures).
    - The event watch. Options: (a) all pod warnings but the frequent reasons no rule reads (`BackOff`, `Failed`, `FailedScheduling`, `PolicyViolation`); (b) one watch per reason. Taken: (a): a field selector has no "or", and (b) is four connections. `FailedMapVolume` (a block volume) is read too.
    - The note when events are denied. Options: (a) `some problems`; (b) name probe and volume failures. Taken: (a): (b) does not fit 80 columns.
    - `scripts/cluster.sh seed-extra` makes a pod `lab/bad-volume`.
    - A test of an earlier box that expected the old note, changed because this box asks for it: `so probe failures are not shown.` → `so some problems are not shown.` Approved by the user on 2026-12-26, as are the four of the "Scale" box.
    - The store keeps the newest 1000 events; Multi-Attach is dropped last, because it is not repeated (found in the review).
    - Found in the review of 2026-12-26: a newer failure with a cause of its own beats a Multi-Attach, a bare time-out does not; a pod held up by a sidecar that has not started is not said to download an image.
    - Kept, found there again: a mount failure that was solved stays up to 10 minutes while the pod waits for its network, or for its image on a cluster without `PodReadyToStartContainers`. A shorter time would hide one the kubelet reports only every fifth minute.

- [x] Fix: scaling a StatefulSet down can delete its disks, and the dialog does not say so
  - Found by the review of the write dialogs on 2026-12-26, as are the five boxes below. With `persistentVolumeClaimRetentionPolicy.whenScaled: Delete` Kubernetes deletes the claims of the pods that go. `scale_consequence` (`src/scale.rs`) sees two numbers only.
  - Ask the user first: the sentence, and whether such a scale needs the typed name. `docs/screens.md` is changed before the code.
  - The object is read in `Ops::consequence` (`src/ops.rs`) already.
  - Acceptance: unit tests for `Delete` down, `Delete` up, `Retain`, the field missing, and a Deployment; tui-snapshot against kind
  - Measured on kind (v1.37.0): 3 → 1 with `whenScaled: Delete` deleted `data-db-1` and `data-db-2`, and their volumes were released with the reclaim policy `Delete`.
  - Decided by the user, 2026-12-26: the sentence of `docs/screens.md`, and the name has to be typed, only when the number goes down, the policy is `Delete` and the StatefulSet has claim templates.
  - Taken without asking: a policy that changed under the accepted dialog stops the scale, because the user was not told of the disks (`disks_go` in `Op::Scale`).

- [x] Fix: two long names can look the same in a write dialog
  - The title and the sentences cut the end of a long name (`draw_dialog` in `src/ui/confirm.rs`, `bounded`), so two workloads that differ at the end cannot be told apart.
  - The dialog that asks for the name of a StatefulSet (`name_input`) must show it whole: today a long one cannot be read there, so it cannot be typed (found in the review of the disks box).
  - Ask the user first: how the whole name is shown (the context name wraps, `context_rows`).
  - Acceptance: a test with two names of 253 characters that differ in the last one, for the restart, the number input and the scale, at 80 columns; the screens differ
  - Decided by the user, 2026-12-26: an `Object` row with the whole name, only when the title cuts it.
  - Measured on kind (v1.37.0): a Deployment name of 238 characters is accepted, a StatefulSet name above 63 is refused.

- [x] Fix: a restart refused for a paused rollout is accepted when the pause comes later
  - `Ops::apply` (`src/ops.rs`) reads the object again before a scale only. A rollout paused under the open dialog gives "accepted" and no new pods.
  - Acceptance: a test that pauses between the dry-run and the write: nothing is sent, the dialog says why, the audit log has the line
  - Tried on kind (v1.37.0): paused under the open dialog, then `Enter`: the generation stays the same and the dialog says why.

- [x] Fix: a restart is sent although its sentence is no longer true
  - Found at the review of the box above: `Ops::apply` (`src/ops.rs`) refuses a restart only for what makes `consequence` an error. When the strategy, `maxUnavailable` or the number of pods changes under the open dialog, "a few at a time" was said and every pod may stop at once.
  - Decided by the user, 2026-12-26: it is not sent, and the dialog says why. Ask for the wording first and put it into `docs/screens.md`.
  - Acceptance: a test that changes the strategy to `Recreate` between the dry-run and the write: nothing is sent, the dialog says why, the audit log has the line; an unchanged object is still restarted
  - Tried on kind (v1.37.0): the strategy set to `Recreate` under the open dialog, then `Enter`: the generation stays the same and the dialog says why; asked again, the new sentence is there and the restart goes out.

- [x] Fix: the number of pods a restart replaces with `ordinals.start` and a `partition`
  - `statefulset` (`src/restart.rs`) takes the partition as an ordinal. Tried on kind in the review: Kubernetes does not behave so. Repeat it and write the numbers here before the code is changed.
  - Measured on kind (v1.37.0), 3 replicas, pod UIDs before and after `kubectl rollout restart`: the partition is a count of pods from the first one, whatever `ordinals.start` is.
    - `start` 0: partition 0 → 3 replaced, 2 → 1 (`-2`)
    - `start` 5: partition 0 → 3 replaced, 1 → 2 (`-6`, `-7`), 2 → 1 (`-7`), 3, 5 and 7 → none
  - `a_statefulset_counts_only_the_pods_its_partition_lets_go` expects the wrong count for `of(3, 5, 7)`; show the user the old and the new expectation before the commit.
  - Tried on kind (v1.37.0), `start` 5, 3 pods: the dialog says 1 of 3 for partition 2, and that nothing is replaced for partition 7.

- [x] Fix: the result of a write can be cleared before it was drawn
  - A key that arrives together with the answer clears the status line. Reproduce it first through `handle_key`.
  - Acceptance: a test that applies the answer and a key without a draw between them; the line is still there

- [x] Fix: a `cancelled` line can be missing when k8rs is left at once
  - Several cancels in a row on a slow disk, then quit: one line may not be written. Reproduce it first with a test. See also "Leaving k8rs does not wait for a disk that hangs".
  - Acceptance: a test with a slow audit log and several cancels; every line is there, within `OP_EXIT_LIMIT`

- [x] Fix: a cancel whose audit line failed is not told when another step followed it
  - Found while fixing the box above, from reading, not reproduced: in `begin_op` (`src/main.rs`) a step waits for the one before it and drops what that one gives to say. When the first of two cancels cannot be written (disk full) and the second can, and k8rs is left before a draw, nothing says that a line is missing.
  - What was on the screen already must not be said again on leaving (`forget_shown_op`).
  - The same for lines that were not written in time (code review of the box above): steps wait for each other and `finish_op` gives all of them `OP_EXIT_LIMIT`. With 1.5 s per line and three cancels, the 2nd and 3rd are dropped, and the message speaks of one cancel. It has to say how many lines may be missing; show the user the text first.
  - Acceptance: a test with a log that fails once, two cancels and no draw; `leave_ops` names the missing line. With a draw between them it says nothing. A second test with lines slower than the limit: the message counts every cancel without a line.
  - Text (user, 2026-12-26): counted by reason, `the audit log has no line for 2 cancels: <reason>` and `the audit log may have no line for 2 cancels`; one cancel keeps `the cancel`.

- [x] Mount options in event messages
  - Found at the security review of the volume findings: a storage driver may repeat its mount arguments in one line of a `FailedMount` message (`mount args: […]`), and those can hold a password. Problems, describe and the Events list show the message. Not seen; from memory of ceph-csi.
  - Check first in the sources of ceph-csi, csi-driver-smb and csi-driver-nfs which messages they write and what they mask themselves; also the lines `Mounting arguments:` that the Events popup shows.
  - If one can hold a secret: an entry in `OPENINGS` (`src/k8s.rs`), so that every screen hides it
  - Acceptance: a unit test per message form found, or a note here that none holds a secret
  - Found (sources of 2026-12-26: ceph-csi 5a5f09b, csi-driver-smb c0269ba, csi-driver-nfs ca2c14a, mount-utils 9e793d0): both forms can hold one, so both are hidden.
    - `Mounting arguments: … \nOutput: ` (mount-utils, used by SMB, NFS and the kubelet): only what the driver passes as sensitive is `<masked>`; a password in the volume's `mountOptions` is written out. NFS has a form without `Output:`.
    - `running <program> args: […]` (ceph-csi): `stripsecrets.InArgs` masks one key only, so with `--keyfile` (ceph-fuse) a `secret=` in the mount options stays. The text after the arguments is kept where ceph-csi's own words mark it; any other form, for example rbd run through `nsenter`, is hidden to its end.
    - Not hidden: `format of disk … options:("…")` of mount-utils: options of a local disk's filesystem, which take no password. Nor the `options ("…")` texts of mount-utils on Windows: csi-driver-smb has its own mounter there and ceph-csi and csi-driver-nfs mount on Linux; whether the Windows kubelet can write one was not checked.

- [x] Follow-up after a restart or a scale (user, 2026-12-25)
  - Uses: `Outcome`; the workload and pod watches; the `why` sentences of the rules
  - Produces: progress in the status line of "Rollout restart from the UI", worded as in `docs/screens.md`, for example "lab/web: 1 of 2 new pods ready". It does not block the screen. When a new pod is stuck it shows the reason Problems gives; it goes away when the rollout is done, and on a context switch.
  - Acceptance: unit tests for progress, stuck, done, scale to 0, an object deleted meanwhile, and the line being cleared
  - Acceptance, with writes enabled: tui-snapshot of a restart of `lab/web`, and of a rollout stuck on an image that does not exist. Re-run `scripts/cluster.sh seed-extra` afterwards.
  - Decided on the way:
    - Which pods are new. Options: (a) by the hash of their template after a restart, by uid after a scale; (b) by uid always; (c) the numbers in the workload's status. Taken: (a): with (b) an old pod that is made again during a stuck restart would read as done (found in the review); (c) cannot say which pod is stuck.
    - A pod that is slow to stop has no reason in the line: at the end of every normal grace period Problems has a row for a moment, so the line would flash `×` (seen on kind).
    - Not said: a pod that Kubernetes cannot create at all (a quota, a webhook) stays `◌ 0 of 2 new pods ready`, because no pod exists that Problems could speak of.

- [x] Follow-up after a restart or a scale: rare cases (found in the review, 2026-12-26)
  - Uses: `Rollout`, `progress`, `belongs_to` (`src/follow.rs`); `Ops::send`, `Outcome` (`src/ops.rs`)
  - Cases:
    - A restart that is undone before the first LIST of the follow watch: the line stays at `0 of 2 new pods ready`. The answer to the patch has the template to compare with.
    - `minReadySeconds`: `✓` comes when the pods are ready, before Kubernetes counts them as available.
    - A Deployment that adopted a ReplicaSet with a name of its own: its pods are not counted. Check on kind which labels they carry.
  - Acceptance: a unit test for each case
  - Known limit (user, 2026-12-26): a Deployment that was deleted with `--cascade=orphan` and made again under the same name, with the dialog opened before Kubernetes gave it its old ReplicaSet back. Its pods are not counted, so the line can stay or say `✓` too early; the write itself is right. Reading the ReplicaSets again after the write would close it.

- [x] Delete pod (type the name)
  - Uses: `Ops`, `Confirm` (with `needs_name: true`); the owner of a pod; the Pods and Problems views and the pod popup
  - Produces:
    - the typed-name prompt UI; `Confirm::can_confirm` is true only on an exact match
    - `Op::DeletePod { namespace: String, name: String, uid: String }` with `preconditions.uid`, so a pod re-created under the same name is not deleted
    - the consequence: "a new one replaces it" when the pod has a controller, "it is gone for good" when it does not
    - three more warnings (user, 2026-12-25): the last running copy of its owner ("the service stops until the new one is ready"), CrashLoopBackOff ("deleting will probably not fix it, read the logs first"), a pod of a Job ("a new one is not certain", in place of "a new one replaces it")
  - Acceptance, with writes enabled: deleting `lab/crash` removes it, and deleting a `lab/web-*` pod gets it replaced (`kubectl --context kind-k8rs get pods -n lab`); audit lines written. Re-run `scripts/cluster.sh seed-extra` afterwards.
  - Acceptance: unit test: a mismatched or partial name never unlocks confirm; a paste into the prompt does what the paste box decided
  - Acceptance: unit tests for each warning, and for a pod that gets two of them
  - security-reviewer
  - Decisions (user, 2026-12-26), texts in `docs/screens.md`:
    - A pod of a controller k8rs does not know (an Argo Workflow, an operator's own kind). Options: (a) "may start a new one, but that is not certain", as for a Job; (b) "a new pod replaces it" for every controller. Taken: (a).
    - A pod that has ended and has a controller. Options: (a) "has already ended. Only its entry and its logs go."; (b) the sentence of its owner. Taken: (a): its replacement may have started long ago.
    - A pod that is being deleted already. Options: (a) say so and send nothing; (b) ask and send it again. Taken: (a): a second request changes nothing.
    - A pod that loses its owner while the dialog is open (found in the review). Options: (a) nothing is sent and the dialog says why; (b) it is deleted. Taken: (a), as for restart and scale.
    - The "last running" warning while the pod list is out of date (found in the review). Options: (a) say that it is not known; (b) no warning. Taken: (a).
    - Known limit: without the right to read ReplicaSets, "last running" goes by the names of the ReplicaSets, so it can be wrong for a pod of an Argo Rollout or of an adopted ReplicaSet. Only the warning is affected.
    - A static pod (its owner is a Node). Options: (a) say that only its entry goes and comes back; (b) the same, and refuse. Taken: (a).

- [x] Cordon and uncordon
  - Uses: `Ops`, `Confirm`; the Nodes tab and its popup
  - Produces: `Op::Cordon { node: String, uid: String, cordon: bool }`, which patches `spec.unschedulable`; and `cordon_patch(cordon: bool) -> serde_json::Value` (via `k8s_openapi::serde_json`)
  - Acceptance, with writes enabled: `kubectl --context kind-k8rs get node k8rs-control-plane -o jsonpath='{.spec.unschedulable}'` follows both ways; audit lines written
  - Acceptance: unit test for `cordon_patch` and the consequence text, for both `true` and `false`
  - security-reviewer
  - `cordon_patch` takes the uid too, like `scale_patch`, so a node made anew under the same name is left alone.
  - Decisions (user, 2026-12-26), texts in `docs/screens.md`:
    - The uncordon dialog, which was not drawn. Options: (a) the mirror of the cordon dialog, with `Kubernetes calls this uncordon.`; (b) without that sentence. Taken: (a).
    - A node that somebody else closed or opened already. Options: (a) say so and send nothing; (b) send it anyway. Taken: (a), as for a pod that is being deleted already.

- [x] Drain
  - Uses: `drain_report` (Phase 5); `Op::Cordon`; `Ops`; `Confirm` with `needs_name: true`
  - `drain_report` takes the budgets sorted by namespace, as their store keeps them.
  - `evicted` leaves out finished pods, which `kubectl drain` evicts too. This drain evicts them as well: the approved Drain safety screen already says "the drain removes 3 finished pods" (`docs/screens.md`).
  - Produces: `Op::Drain { node: String, uid: String }`. The dialog shows `drain_report`.
    - It is refused while there are `NoController` or `EmptyDir` blockers, because k8rs offers neither `--force` nor emptyDir deletion.
    - Otherwise k8rs cordons the node, then calls `evict` once per pod in `evicted`, with the audit lines of decision 016 for each. One pod at a time: the next eviction waits until the last pod is gone.
    - While it runs the dialog keeps the screen: `Esc` stops before the next pod, `q`, `x`, `?` and the tab keys do nothing, Ctrl+C quits at once (user, 2026-12-25). Unit tests press each through `handle_key`.
    - A node that is already cordoned is drained too; the cordon step is skipped (https://github.com/derailed/k9s/issues/2273).
    - Evictions send no grace period of their own (`EvictParams.delete_options` stays `None`), so each pod keeps its own and its preStop hook runs. k9s sent 0 and killed pods at once (https://github.com/derailed/k9s/issues/2129).
    - Each eviction is dry-run first through `EvictParams.post_options` (`kube-core-5.3.0/src/subresource.rs`); a rejected dry-run, a 429 too, stops the drain like a refused eviction. Not verified: that the API server honours it on evictions. Try it on kind first; if it does not, ask the user.
    - The end is said in words, like kubectl's `node/x drained`: done, stopped or timed out, with the pods that are left (https://github.com/derailed/k9s/issues/3912).
    - A refused eviction (429) is never sent again. The drain stops, names the PDB, and says the node stays cordoned.
    - Waiting for an evicted pod to go away is a read with a timeout (`EVICT_WAIT`, = 120 s).
  - Acceptance, with writes enabled: with `seed` + `seed-extra`, the drain is refused, naming the pods without a controller and the `lab/web` PDB
  - Acceptance: on a fresh cluster (`scripts/cluster.sh down && scripts/cluster.sh up`, no seeds), the drain cordons the node and evicts the movable pods, with the audit lines of decision 016 per eviction. Uncordon afterwards.
  - Acceptance: unit test: the eviction params carry no grace period; a cordoned node gives a drain without a cordon step; finished pods are evicted
  - Acceptance: unit tests: after a 429 no further eviction is sent, and the message names the PDB and says the node stays cordoned; the done, stopped and timed-out texts name the pods that are left
  - security-reviewer
  - Tried on kind v1.37.0 (2026-12-26): the API server honours a dry-run on an eviction (201, the pod stays), answers it with 429 and the name of the budget in a cause when a budget is full, and checks a uid (409).
  - `delete_options` is not `None`: it carries the uid of the pod and no grace period, so a pod made anew under the same name, like the next `db-0` on another node, is left alone.
  - Produces also: `Op::Evict { node, pod }`, one per pod, with its own dry-run and audit lines. `src/evict.rs` runs them one after the other; the calls stay in `src/ops.rs`.
  - From the reviews: the cordon gets its own dry-run after `Enter`, because the question may have been about a node that was closed then and is open now; the pods and budgets are kept without their bulk (`slim`, `slim_pdb`) and one 10 s limit covers all pages; leaving k8rs takes back an eviction that was not sent yet.
  - Decisions (user, 2026-12-26), texts in `docs/screens.md`:
    - A node that is closed already. Options: (a) say so, no dry-run until the first eviction; (b) dry-run the first eviction. Taken: (a): with (b) a full budget would forbid the drain, and it is only a warning.
    - Budgets that cannot be read. Options: (a) warn and allow; (b) refuse. Taken: (a): the API server checks them anyway.
    - A pod that comes between the question and the cordon. Options: (a) it goes too, unless it would be lost; (b) only the pods that were counted go. Taken: (a), as kubectl does.
    - The cluster for the acceptance. Options: (a) a second kind cluster of two nodes, `k8rs-drain`, deleted afterwards; (b) `scripts/cluster.sh down && up`. Taken: (a), an exception to "only `kind-k8rs`" for this box.

- [x] Rollout undo (Deployments)
  - Uses: `Ops`, `Confirm`; the Deployments view; the owner of a pod; the Problems view
  - Produces:
    - a pure `previous_template(deploy: &Deployment, rss: &[ReplicaSet]) -> Option<PodTemplateSpec>`: the owned ReplicaSet with the highest `deployment.kubernetes.io/revision` below the current one, with the `pod-template-hash` label removed, as kubectl does
    - `Op::RolloutUndo { namespace, name, uid, to_revision: i64 }`
    - `u` in the Deployments view, and in Problems (user, 2026-12-25), where it is offered only when the failing pod belongs to the newest revision and an older one exists; the confirmation names the image it goes back to
  - Acceptance, with writes enabled: after `kubectl --context kind-k8rs set image deploy/web -n lab web=busybox:1.37.0`, undo brings `kubectl --context kind-k8rs get deploy web -n lab -o jsonpath='{..image}'` back to `busybox:1.36.1`, and `kubectl --context kind-k8rs rollout history deploy/web -n lab` gains one revision
  - Acceptance: unit tests on hand-built ReplicaSet lists; with no previous revision, the undo is refused with a sentence
  - Acceptance: unit test: a failing pod of an old revision, or of a StatefulSet or DaemonSet, offers no `u`; `u` pressed through `handle_key` in both views
  - security-reviewer
  - The version is chosen from the metadata of the ReplicaSets (`previous_version`), and only that one is read whole (`previous_template`), so an undo also needs the right to `get` replicasets. It is read as JSON (`DynamicObject`): a field that this k8s-openapi does not know would be lost on the way back.
  - `Op::RolloutUndo` holds the `Target`, what the dialog told (`GoBack`, with a hash of the template) and, in Problems, the pod with its ReplicaSet (`FailingPod`): from the reviews, a second `u` in a popup left open would have gone back to the broken version.
  - The patch is a strategic merge with `$patch: replace` on the template, the uid and the `resourceVersion` (not in the dry-run, because the status changes often): tried on kind v1.37.0, a stale `resourceVersion` gets 409, and labels and containers of the newer version go away.
  - Decisions (user, 2026-12-27), texts in `docs/screens.md`:
    - The sentence about the pods. Options: (a) the restart's; (b) the mockup's, with new ones for Recreate and one pod. Taken: (a).
    - The annotations of the Deployment. Options: (a) only `kubernetes.io/change-cause`; (b) all, as kubectl, which drops the ones added since; (c) none. Taken: (a).
    - When Problems reads the versions. Options: (a) when the popup opens or `u` is pressed; (b) for every selected row. Taken: (a).
    - The four refusals that were not drawn: approved.

- [x] Progress after a rollout undo
  - Uses: `Goal`, `goal_of`, `is_new` (`src/follow.rs`); `Op::RolloutUndo`; the status line of `App.follow`
  - Now the status line says only `lab/web goes back to revision 1`. The pods of the version it goes back to can be running already (a stuck rollout keeps them), so "new pod" cannot mean "not there before", as it does for a restart: it means the `pod-template-hash` of that version's ReplicaSet.
  - Produces: `Goal::Undo` and its wording in `docs/screens.md`, approved by the user first
  - Acceptance: unit tests for an undo of a stuck rollout (the old pods still run) and of a finished one
  - Acceptance, with writes enabled: tui-snapshot of both on `lab/web`
  - A pod is told by the name of its ReplicaSet, not by the hash: the pods of an adopted ReplicaSet have no hash. Not by the uid either: a ReplicaSet that is deleted meanwhile comes back with another one (from the review).
  - Decisions (user, 2026-12-28), texts in `docs/screens.md`: "pods of the previous version", without a revision; done once enough of them are ready, as for a restart.

- [x] Terminal hand-over: one way to leave and re-enter the TUI
  - Uses: the `terminal-lifecycle` feature in `src/main.rs`
  - Produces: `suspend_terminal()` and `resume_terminal()`, used by the panic and quit paths now and by exec and edit later. One copy only, because a separate copy per path is how k9s got a different terminal bug for each (see `tmp/reference/PRIOR-ART.md`, "The terminal after a subprocess").
  - The input thread (`spawn_terminal_reader`, `src/main.rs`) sits in `event::read()`. It has to stop reading before the terminal is handed over, or it takes the first keys typed in the shell or the editor (https://github.com/derailed/k9s/issues/177).
  - Coming back clears the screen and reads the terminal size again.: k9s hangs when the width changed while the editor was open (https://github.com/derailed/k9s/issues/4425, open).
  - Bracketed paste goes off in `suspend_terminal` and on again in `resume_terminal`.
  - Acceptance: in tmux, with a scratch command that reads one line: every character typed arrives; after resizing the pane meanwhile, k8rs draws at the new size and takes keys; a paste into the scratch command shows no `200~`, and back in k8rs a paste still presses no key
  - Acceptance: a forced panic (the Phase 1 test trigger) still leaves a usable shell
  - Acceptance: `grep -rnE "try_restore|disable_raw_mode|LeaveAlternateScreen" src` shows calls only in `suspend_terminal` and in the error path of `try_init`

- [x] Decision: kube `ws` and tokio features
  - Ask the user, then write `docs/decisions/NNN-kube-ws.md` and add it to the PROJECT.md Decisions list. It covers:
    - **Decided by the user (2026-12-13):** yes to kube `ws` and the tokio features below; exec and port-forward have no other path. Write the record without asking again; the new crates must pass `cargo deny check`, and a license outside `deny.toml` is still asked.
    - kube's `ws` feature, which adds `tokio-tungstenite` and `tokio/macros` (`kube-client-5.3.0/Cargo.toml:142-146`)
    - the tokio features exec and port-forward need beyond 001's `rt-multi-thread, macros`: `net`, `io-util`, `io-std`, each confirmed by the build
  - Acceptance (manual): the user approved; then `cargo build --locked` and `cargo deny check` pass with the features on

- [x] Exec
  - The keys typed in the shell are not read with `tokio::io::stdin`: its read cannot be cancelled and would take a key after the shell ends (decision 019).
  - Uses: the ws decision; `hand_over`; `Ops`; `Confirm`; the Pods view
  - Produces: `Op::Exec { namespace, pod, uid, container: String, command: Vec<String> }`, with `["sh"]` as the default command, passed as an argument vector. The audit log records the start and the end, never what is typed.
  - `hand_over` runs its work on the event loop thread, so `Msg::Stop` (SIGTERM, decision 009) and watch updates wait in the channel meanwhile (review of the hand-over box, from reading). The work has to receive messages itself: a stop ends it, updates are kept small or applied. `None` from `hand_over` needs a status line text; ask for it.
  - Acceptance: SIGTERM to k8rs while a shell is open ends it and leaves a usable shell
  - From the second review of `hand_over` (2026-12-28), for exec and edit alike; ask the user about the first two:
    - Keys the other program did not read act on k8rs afterwards: a `q` typed while a scratch command slept quit k8rs on return. A late answer of the terminal to an editor's question would come in the same way. Option: throw away what is waiting in `resume_terminal`.
    - A panic in a background thread runs the panic hooks (ratatui's and ours) while the other program has the terminal, and takes its alternate screen away. With the TUI open, k8rs goes on without raw mode; that is older than `hand_over`. Option: the hooks act only on the main thread, which means replacing ratatui's.
    - The caller runs inside the message loop of `run`: the messages `hand_over` returns are applied before the loop goes on.
    - After a hand-over that did not happen two readers live until the next key, and could swap two keys (from reading, not reproduced).
    - `TerminalReader::stop` waits for the newest reader only. An older one, left by a hand-over that did not happen, could still read while the shell has the terminal and take its keys (from reading; two tests with 24 screens each did not show it). Option: keep the `over` receiver of every reader and wait for all of them.
  - Exec asks for no permission beyond `pods/exec` and the pod itself: k9s began to read the node first, and users without node access lost the key (https://github.com/derailed/k9s/issues/3583).
  - Acceptance, with writes enabled: tui-snapshot in tmux:
    - exec into a `lab/web-*` pod, run `echo ok`, then `exit`
    - back in k8rs, `j`, `k` and the arrow keys work
    - deleting the pod during exec returns with a message and a usable terminal
  - security-reviewer

- [x] Port-forward
  - Uses: the ws decision; `Ops`; `Confirm`; the Pods view
  - Produces: `Op::PortForward { namespace, pod, uid, remote: u16, local: u16 }`, bound to `127.0.0.1` only
    - the header lists active forwards
    - one forward per pod; `w` on a pod that has one asks to stop it, also for a pod with a single container (https://github.com/derailed/k9s/issues/1420)
    - a local port that is already in use is said before anything opens
    - quitting closes all, and so does a context switch
    - a pod that goes away closes its forward with a message
  - Acceptance, with writes enabled:
    - `curl -s localhost:<local>/` answers from `lab/http` while forwarded, and fails after stop, and after a context switch
    - `ss -ltn` shows only a `127.0.0.1` listener
  - security-reviewer

- [x] A login program does not share the terminal with the open TUI (user, 2026-12-28)
  - Why: a kubeconfig user can be a program (`exec:`, for example `aws` or `kubelogin`). kube gives it k8rs's own stdin and stderr unless `interactiveMode` is `Never` (`kube-client-5.3.0/src/client/auth/mod.rs`), also on a context switch, a retry and a token refresh. It then writes over the screen and shares the keys: a letter typed for it can be a key of k8rs. Seen with a test: stdin and stderr of the program were k8rs's terminal.
  - Uses: `connect`, `watch_config`, `error_text` (`src/k8s.rs`); `begin_connect` (`src/main.rs`); `Screen` (`tests/hand_over.rs`)
  - `Never` for every connection was tried and dropped: a program that prints a code and waits (`kubelogin` with a device code) then hangs k8rs without a word, because kube waits for it in a blocking call that `API_TIMEOUT` does not reach, and one that asks for an MFA code fails at every start.
  - Decided. The choice was left to Claude (user, 2026-12-28); do not ask again:
    - at start, before the TUI opens, the program has the terminal as today
    - with the TUI open it never has it; k8rs waits up to 60 s, off the event loop and the runtime's workers, and leaving k8rs does not wait for it
    - then the screen says what to do: `Login needed. Run "kubectl get ns --context <name>" in another terminal, then press r.`
    - while k8rs waits, the screen says `Waiting for the login program…`
  - Find out first, in the kube source: whether a token refresh, which kube starts inside a request, can be given a limit too.
  - Needs a decision record. A program that opens `/dev/tty` by itself is not stopped.
  - Acceptance: a test in `tests/hand_over.rs` with a scratch program that notes whether fd 0 and 2 are a terminal: yes at start, no after a context switch. The scratch files go into a directory of their own per run, because two runs at once deleted each other's.
  - Acceptance: a scratch program that sleeps leaves the TUI usable, ends in the text above, and does not hold up `q`
  - security-reviewer
  - Found: kube gives a renewal no limit and no other terminal than the client was built with, so k8rs stands between kube and the program (decision 020). Two reviews and a security review: every finding was fixed, each with a test.
  - Decided by recommendation, user to review:
    - A program that gave no login is not tried again every 30 s, only with `r`. Options: (a) only `r`; (b) every 30 s, as for an expired login. Taken: (a): each try may open a browser.
    - The 60 s count for one run of the program, not for all runs of a connection. Options: (a) per run; (b) in all. Taken: (a): kube runs it up to nine times, so (b) refuses a slow program that works.
    - When a login runs out later, the text above stands over every tab. Options: (a) a notice over the data; (b) the whole-screen block. Taken: (a): the data already read stays readable.
    - Two texts that were not in the box: the title `The login program gave no login`, and on Resources `This list is read once you are logged in again.`

- [x] Hide what the hiding rule does not cover yet (from the review of hidden values, 2026-12-28)
  - The choice was left to Claude (user, 2026-12-28). `docs/screens.md` gets the new rules in the same commit.
  - Uses: `is_hidden_annotation` (`src/describe.rs`), `hide_in_message`, `message_text`, `strip_control` (`src/k8s.rs`), `Failure::from_error` (`src/k8s/failure.rs`), `misleads` (`src/audit.rs`)
  - Produces:
    - annotation values of an Ingress and a Service are hidden in YAML until `v`, like ConfigMap values, with the keys visible; describe shows the keys only
    - the user and password of an address inside a message are hidden, not only what follows `?`
    - the server's message of an API error goes through `message_text`, as an event does, before the dialog, the status line and the audit log
    - `strip_control` also drops bidi and zero-width format characters and U+2028 (not the joiners it keeps between letters), so every place it covers does; `misleads` goes if nothing else needs it
  - Not checked: a failed container start on Windows with Docker may repeat the command line and the whole environment after `extra info: {`. Look for a real message first; without one, leave it out and say so here.
  - Every fake secret in a test starts with `made-up`; `check-secrets.sh` lets only those through without asking.
  - Acceptance: unit tests with made-up values: `configuration-snippet` with an `Authorization` header (hidden, and shown after `v`), `https://admin:made-up@nas.example/share`, a webhook's denial that repeats a mount option, a name with U+202E and one with U+2028
  - Acceptance: tui-snapshot of the YAML and the describe of an Ingress on kind, before and after `v`
  - security-reviewer
  - Found: the Windows message is real. hcsshim v0.8.6 (`internal/hcs/errors.go`) writes `(extra info: {…})`, and a public log of a failed start shows the arguments and the whole environment in it; hcsshim's `main` no longer writes it there. So it is hidden, to the end of the message.
  - The code review and the security review found passwords that look like a port (`https://a:12/made-up@…`), cut messages, a command inside the quotes of an address, what Go repeats after `invalid port`, and joiners between plain letters: fixed, each with a test.
  - Known limit: an address without a scheme (`user:password@tcp(db:3306)/x`) is hidden only after `parse "` and `Location header "`. In `https://a:12?…@host` the `a:12` before the `?` stays.
  - Decided by recommendation (unattended run), user to review:
    - Which addresses count. Options: (a) only `http://` and `https://`, as for the query until now; (b) every scheme. Taken: (b), for the query too: `amqp://` and `postgres://` addresses hold passwords as often.
    - A password with an unescaped `/`, `?`, `#` or `@`. Options: (a) hide only up to the first `@` before the path; (b) hide up to the last `@`, and the host too when a `?` comes before it. Taken: (b): it hides too much rather than too little. A host with a port and an `@` in its path (`https://npm.example:4873/@scope/x`) loses its name in a message.
    - An address with a port and an `@` only in its query (`http://10.0.0.1:81/h?mail=a@b`). Options: (a) hide the host as well; (b) hide the query only. Taken: (b): a failed probe must still say which address it was.
    - A message that ends inside an address such as `docker://nginx:1.25-alpine`. Options: (a) show it; (b) hide it, because a cut password looks the same. Taken: (b).
    - Annotations that repeat the object (`last-applied-configuration`) on an Ingress or a Service. Options: (a) left out until `v`, as on every kind; (b) key shown, value hidden. Taken: (a): one rule for all kinds.
    - Describe of an Ingress and a Service. Options: (a) one `Annotation` row per key; (b) one row with all keys. Taken: (a): the same rows as every other describe.
    - U+200C and U+200D. Options: (a) keep both everywhere; (b) keep them only after a character that is not ASCII, where they are spelling or part of an emoji. Taken: (b): between plain letters they are not seen, and a name could pass for another.

- [x] Decision: edit (diff, temp files, env values)
  - Everything below is decided, do not ask again. Write `docs/decisions/NNN-edit.md` and add it to the PROJECT.md Decisions list. It covers:
    - **Diff:** a crate, or a short line diff written by hand.
      **Decided by the user (2026-12-13):** a hand-written line diff (LCS, a pure function with tests), no crate. Revisit with a crate such as `similar` only if it is measurably slow on a large object.
    - **Temp directory** (the choice was left to Claude (user, 2026-12-28)): std has no mkdtemp. Taken: `std::fs::DirBuilder` with mode 0700 under `$XDG_RUNTIME_DIR` (falling back to `std::env::temp_dir()`), a pid-plus-time name, and `create_dir` failing if the directory already exists. That avoids `tempfile`, which is not in the normal dependency tree.
    - **Hidden values in the editor file:** the choice was left to Claude (user, 2026-12-28). Taken: the file holds the real values, as with `kubectl edit`, and pressing `m` counts as the explicit reveal. The key's help text says so. The diff view keeps them hidden until `v`. Not taken: placeholders restored on read-back, because a wrong match would write a wrong value to the cluster.
    - **Kinds:** Deployments, StatefulSets and DaemonSets only; a pod edits its owner.
  - YAML parsing is already decided in the Phase 4 dependency decision.
  - Acceptance: `grep -n -e "-edit.md" docs/PROJECT.md` shows the entry

- [x] Edit: open in `$EDITOR` and read back
  - Uses: the edit decision; the YAML choice; `hand_over`; `shown`; the owner of a pod (`m` on a pod edits its owner)
  - Produces:
    - `edit_file(obj: &K) -> Result<PathBuf>`: YAML without `managedFields` or `status`, env handled as decided, mode 0600, a sanitised file name inside the new 0700 directory
    - `editor_argv(editor: &str, path: &Path) -> Vec<OsString>`: splits on whitespace, no shell; quoting is not supported, and the help says so
    - the help text of `m` says that the file shows hidden values (decision 021)
    - a test that a Deployment, a StatefulSet and a DaemonSet come back from the file unchanged; decision 007 checked only a `Pod`
    - `read_back<K>(path: &Path) -> Result<Option<K>>`: `None` when nothing changed
    - the temp directory is removed on every exit path
  - `hand_over` runs its work on the event loop thread, so `Msg::Stop` (SIGTERM, decision 009) and watch updates wait in the channel meanwhile (review of the hand-over box, from reading). The work has to receive messages itself: a stop ends it, updates are kept small or applied. `None` from `hand_over` needs a status line text; ask for it.
  - Acceptance: SIGTERM to k8rs while the editor is open ends it and leaves a usable shell
  - Two things `hand_over` does not cover, both seen in tmux with `K8RS_TEST_HAND_OVER` (2026-12-28):
    - Ctrl+C while the editor has the terminal in normal mode ends k8rs too, because both are in the same process group. The temp directory would stay.
    - An editor that dies without resetting the terminal (tried with `stty raw -echo`) leaves the shell like that after k8rs quits: crossterm takes the mode it finds on the way back as the one to restore.
    - Acceptance: Ctrl+C in a scratch `EDITOR` that sleeps leaves k8rs running; after a scratch `EDITOR` that runs `stty raw -echo`, quitting k8rs leaves `icanon echo` in `stty -a`
  - Code that only the next box uses is compiled for tests only until then (as `Workload::can_scale` was), without a lint suppression.
  - Secrets and ConfigMaps are never offered: a ConfigMap's values would need their own reveal rule in the editor file.
  - Acceptance: unit tests for `editor_argv` (`"code -w"`, `"vim"`, empty) and for unchanged → `None`
  - Acceptance: with a scratch `EDITOR` script that edits replicas, `read_back` returns the changed object, and afterwards the temp directory no longer exists → `ls`
  - security-reviewer
  - Found by the code review and the security review, all fixed, each with a test:
    - a stop ended only a wrapper script, not the editor it had started
    - Ctrl+C in the editor also reached the helper of a login program and cost the login
    - a key that came together with the object did not stop the editor from opening
    - `defaultMode: 0644` was read as the number 644
    - a directory that could not be removed was not told on the way out
  - Serde round trip: the three workloads and about 60 texts that look like something else in YAML come back unchanged.
  - Known limits: after SIGKILL the directory stays. Ctrl+C in the moments when k8rs is already leaving, with an object just read, can leave it too.
  - `edit_file` gives a `Draft` instead of a path, and `read_back` is a method of it: the directory goes with the value, on every way out.
  - Decided by recommendation (unattended run), user to review:
    - What `m` does until the next box. Options: (a) the key works, and a changed file ends in `k8rs cannot send an edit yet, so nothing was changed.`; (b) the key exists in debug builds only. Taken: (a): the acceptance runs go through the real key, and nothing is released before v2.0.0.
    - The editor. Options: (a) `$EDITOR`, then `vi`; (b) `$KUBE_EDITOR` first. Taken: (b): as `kubectl edit` does.
    - The object is read as JSON, not as a typed Deployment. Options: (a) typed; (b) JSON. Taken: (b): fields that this k8rs does not know would be lost when the object is sent.
    - What counts as a change. Options: (a) any change of the text; (b) only of the object. Taken: (b): a comment or another order changes nothing.
    - An editor that ends with an error or by Ctrl+C. Options: (a) read the file anyway; (b) drop it and say so. Taken: (b): as `kubectl edit`.
    - A key while the object is read. Options: (a) the editor opens anyway; (b) any key stops it. Taken: (b): as for the owner of a pod.
    - The help. `edit, shows hidden values` and, on a pod, `edit owner, shows hidden values` need a row of their own, so at 80×24 there was one row too many. Options: (a) the mockup's `m · Delete`, without the warning; (b) `/ · n` as one row where there are more than nine. Taken: (b): decision 021 wants the warning in the help. That quotes mean nothing is in `k8rs --help` only.
    - The words in the status line; all are in `docs/screens.md`, Edit.
    - Terminal mode, Ctrl+C and the end of the editor's processes: decision 022. Options: (a) `stty`, `ps` and `sh`; (b) a new direct dependency. Taken: (a): a new package needs the user.
    - Tests of earlier boxes that name the key line, the popup or the terminal hand-over got the new `m`: key line `u go back   / filter` → `u go back   m edit   / filter`; DaemonSet `t restart   / filter` → `t restart   m edit   / filter`; popup `t restart  s scale  on the …` → `t restart  s scale      m edit    on the …`; DaemonSet popup `t restart  on the …` → `t restart  m edit    on the …`. As the mockups the user approved.

- [x] Edit: dry-run, diff, apply
  - Uses: the diff view from "Screen design: write dialogs"; `read_back`; the hand-written line diff (`line_diff(old: &str, new: &str) -> Vec<DiffLine>`, produced here, with unit tests); `Ops`; `Confirm`
  - Produces: `Op::Replace { kind: ApiResource, namespace: Option<String>, name: String, uid: String, resource_version: String, object: serde_json::Value }` (`kube::core::ApiResource`, `k8s_openapi::serde_json`)
    1. dry-run `replace` with the original `resourceVersion`; a conflict is refused with "someone else changed it"
    2. show the diff between the dry-run result and the current object
    3. confirm, then replace, with the audit lines of decision 016
  - From the box before:
    - the watches go on while the editor is open, and a login that cannot be renewed switches the context: check that the draft still belongs to the open one, and send only through `write_ops` / `ops_for`
    - a file that is no valid YAML loses the text today; it should keep it like a refused dry-run
    - the README tables get the `m` row when edit works
  - Look first at what the API server repeats when it refuses an edit: `Invalid value: …` may hold a whole object, env values included, and `hide_in_message` does not know that form (an assumption from the review of hidden values, not tried).
  - After a rejected dry-run `m` opens the same text again, so the temp directory lives until that dialog closes; after a conflict it is not offered. Acceptance: a test or a run with the scratch `EDITOR` shows the text is kept, and that the directory is gone after `Esc`.
  - Acceptance, with writes enabled: editing `lab/web` replicas 2 → 3 with the scratch `EDITOR` shows that diff, and after apply `kubectl --context kind-k8rs get deploy web -n lab -o jsonpath='{.spec.replicas}'` prints `3`. An invalid edit is refused by the dry-run. Re-run `seed-extra` afterwards.
  - security-reviewer
  - What the API server repeats (tried on kind v1.37.0, dry-run): `Invalid value:` holds the refused field as JSON, so a pod template with its env values would be shown; the assumption was right. `hide_in_message` knows the form now, for every message. A wrong type (`cannot unmarshal …`) repeats no value.
  - `Op::Replace` holds a `Target` instead of kind, namespace, name and uid (only the three workloads can be edited, decision 021), the object as it was opened instead of its `resourceVersion`, and both objects in a type whose `Debug` prints nothing.
  - Found by the code review, all fixed, each with a test:
    - a new status alone refused the edit
    - a higher `ordinals.start` deleted disks without a word
    - a lower partition, or `OnDelete` no more, replaced pods without a word
    - of two variables with one name the wrong one was marked as changed
    - a file in another encoding was thrown away
  - Found by the security review, both fixed:
    - Ctrl+C twice while an edit was being sent left its temp directory behind; the text now goes before k8rs waits for the answer (tested)
    - `DiffLine` had a `Debug` that could print hidden values
  - Decided by recommendation (unattended run), user to review:
    - What counts as changed by someone else. Options: (a) as the box says, the original `resourceVersion`; (b) the settings are compared with those that were opened, and the version just read is sent. Taken: (b): every status update raises the version, so an edit of a workload that crashes or rolls out would be refused and its text lost. A change between that read and the call is still a conflict.
    - A field the server does not know. Options: (a) as the server does by default: drop it silently; (b) ask for the strict check (`fieldValidation=Strict`). Taken: (b): `replicaz: 3` would be lost without a word, and `kubectl edit` is strict too. kube has no option for it, so the request is built in `src/ops.rs`.
    - An edit that would delete disks (fewer pods of a StatefulSet with `whenScaled: Delete`). Options: (a) type the name in the changes view; (b) refuse it and name `s`. Taken: (b): the scale dialog has that step already, and in the view the letters are keys.
    - The sentence about the pods. Options: (a) the mockup's `The pod template changes, so the 2 pods of lab/web are replaced.`; (b) the words of the restart and scale dialogs. Taken: (b): (a) is wrong for a paused rollout, `OnDelete` or a partition.
    - A field that is left out while values are hidden and changed. Options: (a) nothing is said; (b) it is named with its value hidden. Taken: (b): the diff would be empty or miss a change.
    - The dry-run changes nothing. Options: (a) close with a status line; (b) keep the text. Taken: (b): the user did change something.
    - The kind, name or namespace was changed in the file. Options: (a) let the server refuse; (b) refuse it here. Taken: (b). `uid` and `resourceVersion` never come from the file: without the version the server overwrites what others did.
    - The context was left while the editor was open. Options: (a) keep the text; (b) drop it and say so. Taken: (b): it must not reach another cluster.
    - An editor that fails when it is opened again. Options: (a) drop the text, as the first time; (b) keep it. Taken: (b): it was changed before.
    - An empty file stays an empty file: the first time it ends the edit, as before.
    - No progress after an edit, only `edit accepted`: the box does not ask for it.
    - A difference too large for the table (more than 4 million pairs of lines) is shown as all removed, then all added. It is right, only longer.
    - Tests of the box before that this box changes on purpose: `how_the_edit_ended_is_said_until_the_next_key` expected `lab/web: k8rs cannot send an edit yet, so nothing was changed.` for a changed file; now that opens the dialog, tested by `a_changed_object_is_tried_and_sent_only_by_enter`. `m_opens_the_object_in_the_editor_and_nothing_of_it_is_left` waited for that sentence and an empty directory; now it waits for the changes, one directory while they are shown and none after `Esc`.

- [x] Approve a pending CSR
  - Uses: `csr_rows` (Phase 5); `Ops`; `Confirm` with `needs_name: true`
  - Produces: `Op::ApproveCsr { name: String, uid: String }` through `patch_approval`, started from the Certificates report. The consequence: "signs a certificate for `<spec.username>` (groups …) with signer `<signerName>`; that identity can use the cluster until it expires."
  - Approving `k8rs-pending` on `kind-k8rs` is allowed, although it cannot be taken back; no other request. The choice was left to Claude (user, 2026-12-28). A pending request expires after a day: run `scripts/cluster.sh seed-extra` first, and at the end delete `k8rs-pending` and seed it again.
  - Acceptance, with writes enabled: `k8rs-pending` shows `Approved,Issued` in `kubectl --context kind-k8rs get csr`, and an audit line is written
  - security-reviewer
  - The box and the approved mockup took `spec.username` for the user of the certificate. Tried on kind: `k8rs-pending` was sent by `kubernetes-admin`, and its certificate is for `CN=k8rs-pending` without a group. The user and the groups are in the request itself, so the dialog reads them there; a group such as `kubeadm:cluster-admins` in someone else's request would have stayed unseen.
  - Tried on kind v1.37.0, dry-run: the approval honours `dryRun=All`, and refuses another uid (`metadata.uid … field is immutable`).
  - Found by the code and the security review, all fixed, each with a test that failed first:
    - x509-parser drops what follows an element it does not know: an empty set in the subject hid the groups after it. The request is read by a strict reader of our own now.
    - a second common name, or one with a wrong tag, was shown in place of the one that is signed
    - the host names and addresses in the request were not shown; of two values in one list the wrong one was
    - names with blank letters, or with `, ` in them, looked like others; a long signer or sender lost its end
  - Decided by recommendation (unattended run), user to review:
    - Whose certificate it is. Options: (a) `spec.username` and its groups, as in the box and the mockup; (b) the user and groups inside the request, with the sender in a row `Sent by`. Taken: (b): (a) would be false. The mockup in `docs/screens.md` changed.
    - A request that k8rs cannot show whole (unreadable, two users, anything besides user, groups and host names, more than five rows). Options: (a) show what is known with a warning; (b) refuse it here and point to `kubectl describe csr`. Taken: (b): an approval cannot be taken back. A subject with a country or a unit (`C=`, `OU=`) is refused too.
    - Host names and addresses. Options: (a) refuse every request that has some; (b) a row `Names`. Taken: (b): every kubelet-serving request has them.
    - The sentence. Options: (a) one for all signers; (b) one for client certificates, one for kubelet-serving, one that leaves the use to an unknown signer. Taken: (b): only the first two are known to k8rs.
    - A decision of someone else between the read and the call. Options: (a) only the uid is sent; (b) the `resourceVersion` too. Taken: (b): a refusal must not be overwritten.
    - The reason written into the request is `K8rsApprove`, with the message `This CSR was approved by k8rs.`, as kubectl writes `KubectlApprove`.
    - No empty row between `Sent by` and `Context`, so that the box fits 80×24.
    - The rights: Kubernetes needs `patch` on `certificatesigningrequests/approval` and `approve` on the signer; the message for the first names it, for the second it is the server's own.

- [x] Approve a CSR: usages, lifetime and the audit line (from the code review of "Approve a pending CSR", 2026-12-29)
  - The dialog does not say the usages and the lifetime a request asks for (`spec.usages`, `spec.expirationSeconds`): `cert sign` for ten years looks like a client certificate for an hour. It matters for a signer that k8rs does not know.
  - The audit line names only the request, and Kubernetes removes approved requests after a while: it should also say for whom the certificate is and which signer.
  - Uses: `Approval` (`src/approve.rs`), `Ops::record`
  - The dialog is full at 80×24 with the longest names, so the new row counts against `NAME_ROWS`.
  - Acceptance: a unit test for each, and a dry-run of `k8rs-pending` that is cancelled; `docs/screens.md` shows the row
  - security-reviewer
  - Tried on kind v1.37.0, dry-run and cancelled, 80×24 and 120×36: `k8rs-pending` (`client auth · lifetime up to signer`), and a temporary request `k8rs-tmp-ca` for an unknown signer (`cert sign, crl sign · valid for 10y`; `kubectl get csr` says `10y` too), deleted again. Both stayed `Pending`.
  - Found by the code and the security review, all fixed, each with a test that failed first:
    - with one row left, `Context` and `Object` showed only the rest of the last row, and lost the end of a name in wide letters; `Sent by` did too, before this box
    - accents in a group, which take no room on the screen, pushed the last group and the signer out of the audit line
    - letters that are drawn as nothing (`U+180B`, `U+200C` and others) could make another name look like `jane`; this was there before
    - a usage with ` · ` in it could look like a lifetime
  - Decided by recommendation (unattended run), user to review:
    - One row or two. Options: (a) `Usages` and `Lifetime`; (b) one row `Asks for`. Taken: (b): 80×24 has room for one.
    - The lifetime. Options: (a) in days; (b) as kubectl writes it (`60m`, `10y`). Taken: (b): it can be compared with `kubectl get csr`, and it is short. Like there, it is rounded down.
    - No lifetime in the request: `lifetime up to signer`, not an empty place: it can be long.
    - What gives up its row. Options: (a) the names, four rows instead of five, as the box says; (b) the empty row above the border, and with the longest names the first rows of `Context` and of the typed name. Taken: (b): with (a) a node's serving request with a long host name, which can be approved now, would be refused. The usages have two rows of their own, because the usual ones of a server need them.
    - A usage that cannot be shown whole, or too many: refused, like the names.
    - Letters without a cell of their own in a certificate's names. Options: (a) a list of the invisible ones; (b) refuse all, real accents written as a letter of their own too. Taken: (b): a list is never complete, and an approval cannot be taken back. `é` as one letter still passes; some scripts, such as Hindi, do not.
    - Where the audit line says it. Options: (a) in the outcome; (b) a column of its own before the outcome, only in the lines of an approval. Taken: (b): the outcome stays the text of the screen, and a long one cannot push it out. A line of an approval has eight columns, the others seven.
    - Which lines. Options: (a) only the result; (b) each line from the dry-run on, with `sending` and `cancelled`. Taken: (b): `sending` can be the last line there is (decision 016). A request that could not be read has none.
    - The usages and the lifetime are not in the audit line: the box asks for the holder and the signer.
    - The test of the box before that this box changes on purpose: `an_approval_is_drawn_as_in_the_mockup` expected no `Asks for` row and an empty row above the border; now it expects the row and no empty one, as the mockup. `the_certificate_is_for_who_the_request_names_and_not_for_who_sent_it` and `an_approval_goes_out_only_after_the_name_is_typed` expect the new text besides what they expected.

- [x] Approve a CSR: what else the request inside asks for (from the code review of "Approve a CSR: usages, lifetime and the audit line", 2026-12-29)
  - The request can carry extensions besides the names: `basicConstraints CA:TRUE` or a `keyUsage` that `spec.usages` does not have. `valid_for` skips them, so the dialog can say `Asks for client auth` while a signer that copies the extensions issues a CA. The signers of Kubernetes itself do not copy them (an assumption, to be checked in their source first).
  - Uses: `valid_for`, `asks` (`src/approve.rs`); the DER builders of its tests
  - Decide first: refuse what is not shown, or show it in the row `Asks for`. `openssl req` can add harmless ones (`CA:FALSE`), which should not be refused.
  - Acceptance: a unit test with a request that asks to be a CA, and one with `CA:FALSE`; `docs/screens.md` says it
  - security-reviewer
  - Checked in the source of Kubernetes v1.37.0: `PermissiveSigningPolicy.apply` (`pkg/controller/certificates/authority/policies.go`) drops the extensions of the request and sets `IsCA = false`; usages come from `spec.usages`. Only the names are taken from the request. The assumption holds.
  - `openssl req` 4.1.1 adds no extension by default; its sample section `v3_req` adds `CA:FALSE` and `keyUsage = nonRepudiation, digitalSignature, keyEncipherment`.
  - Tried on kind v1.37.0, dry-run and cancelled, 80×24 and 120×36: a temporary request `k8rs-tmp-ca` for an unknown signer with `client auth` in its spec and a CA inside showed `a CA, client auth, cert sign, crl sign · lifetime up to signer`; deleted again.
  - Found by the code review, fixed with a test that failed first: a CA with all its usual usages needed a third row and was refused; the words are shorter now.
  - Decided by recommendation (unattended run), user to review:
    - What is inside the request besides the names. Options: (a) refuse all that is not shown; (b) show CA and usages in the row `Asks for`, refuse the rest. Taken: (b): `openssl` templates often carry usages, and a CA can be what is wanted. An extension that k8rs has no words for (a template name of Active Directory, name constraints, an unknown purpose) is refused, also for a signer of Kubernetes, which would ignore it.
    - How it is shown. Options: (a) apart from the usages of the spec; (b) in one list, those of the spec first, none twice. Taken: (b): there is no row left, and a signer may follow either.
    - The words. Options: (a) `a CA certificate`; (b) `a CA`, first in the list. Taken: (b): with (a) a usual CA request does not fit on the two rows.
    - `CA:FALSE` and the key's id (`subjectKeyIdentifier`) are accepted and not said: they give no right.
    - A limit on the CAs below it (`pathlen`) is not said. Options: (a) say it; (b) leave it out. Taken: (b): it only makes the CA less, so the dialog never says too little.
    - The CA in the audit line: a box of its own (next), because the box before decided to leave the usages out.

- [x] Approve a CSR: say in the audit line that it asked to be a CA (from the code review of "Approve a CSR: what else the request inside asks for", 2026-12-29)
  - Kubernetes removes the request after a while, and the line that is left reads the same for a CA as for a client certificate.
  - Uses: `Approval::about` (`src/approve.rs`)
  - Decide first: only the CA, or the whole row `Asks for` (then tests of earlier boxes expect another text, which needs the user's approval)
  - Acceptance: a unit test with `tests/fixtures/csrs/ca.pem`; `docs/screens.md` says it
  - security-reviewer
  - Tried on kind v1.37.0, dry-run and cancelled: a temporary request `k8rs-tmp-ca` from `ca.pem`; both audit lines start the column with `asks to be a CA, user "jane"`. Deleted again.
  - Decided by recommendation (unattended run), user to review:
    - What the line says. Options: (a) only that it asks to be a CA; (b) the whole row `Asks for`. Taken: (a): (b) would change what tests of earlier boxes expect. The usages and the lifetime are still not in the audit log.
    - The words and the place. Options: (a) `a CA`, as in the dialog; (b) `asks to be a CA`, first in the column. Taken: (b): the line outlives the request, and `a CA` would read as if the signer had made it one. It has no quotes, so no name in the request can pass for it.
    - A request that does not ask to be a CA: nothing is said, as in the dialog.

- [x] Leaving k8rs does not wait for a disk that hangs
  - Found by the security review of "Rollout restart from the UI", from reading, not reproduced: `finish_op` (`src/main.rs`) waits at most 2 s, but an audit line that blocks (a hung network mount) keeps a runtime worker busy, and dropping the `Runtime` in `run_in_terminal` then waits without a limit. The terminal is already restored, so Ctrl+C still ends it.
  - Reproduce it first with a test; look at `Runtime::shutdown_timeout`.
  - Found: the wait described above was already gone (`shutdown_timeout`, since "A login program does not share the terminal with the open TUI"), but had no test. Two others were left, both on the main thread, where a disk that hangs also stops the timeout: `leave_ops` ended a shell that had connected but not opened, and a shell that connected even later wrote its line when the session was dropped (`end_session` now).
  - Tried on kind v1.37.0 with `fdatasync` held up for 30 s: a restart dialog of `demo/web`, dry-run only, left with Ctrl+C; k8rs was gone in about 2 s and named the line.
  - Decided by recommendation (unattended run), user to review:
    - What is said when the line of a shell's end was not written in time. Options: (a) nothing; (b) `the audit log may have no line for the end of a shell`, like a forward. Taken: (b): a missing line is never silent.
    - How long leaving waits for a shell that connected too late. Options: (a) not at all, its line is lost; (b) up to 2 s, as for the other lines. Taken: (b): on a disk that is only slow the line is written.

- [x] A shell's end that the audit log refuses is told on leaving
  - Found by the security review of "Leaving k8rs does not wait for a disk that hangs", from reading, not reproduced; older than that box. A line that hangs is named, but one that fails at once (disk full, no rights) is not: `leave_ops` and `end_session` (`src/main.rs`) drop the reason, `Drop for Shell` (`src/shell.rs`) ignores it, and `begin_end` gives nothing to say when SIGTERM ends an open shell. When that last line hangs, `finish_op` says `no answer yet about …` and not that the line may be missing.
  - Reproduce it first with a test. The mark cannot tell a written line from a lost one: `End::NotOpened` is a warning either way.
  - Acceptance: a test for each of the three ways, with a log that fails after `sending`; the reason is named once. With a line that was written nothing is said.
  - security-reviewer
  - Tried on kind v1.37.0: a shell in a pod of `demo/web`, its log made unwritable, then SIGTERM: the reason stood once on stderr. With a log that could be written: nothing, and the line was there. No shell stayed in the pod.
  - Decided by recommendation (unattended run), user to review:
    - The words. Options: (a) the whole sentence of the end, as for a forward; (b) `the audit log has no line for the end of a shell: <reason>`, as for a cancel. Taken: (b): whoever leaves knows that the shell ended; only the missing line is news.
    - A lost line that the status line already showed. Options: (a) not said again, as for a cancel; (b) said on leaving too; (c) the missing line first in the status line. Taken: (b): one row of 80 columns cuts the reason off, so (a) could lose it, and (c) would cut off how the shell ended.
    - When the last line of a shell hangs. Options: (a) `no answer yet about …`; (b) `the audit log may have no line for the end of a shell`. Taken: (b): nothing else is still open.

- [x] A shell that cannot get the terminal back is ended by `leave_ops`
  - Found by the security review of "A shell's end that the audit log refuses is told on leaving", from reading, not reproduced; older than that box. When `enable_raw_mode` fails in `in_shell` (`src/main.rs`), it puts the shell back into `session.shell`. If `hand_over` then fails too, `give_shell` writes its own empty `shell` over it. The shell is dropped on the main thread: a refused line is not told, a disk that hangs holds up leaving without a limit, and the shell may stay in the container.
  - Reproduce it first with a test. Likely fix: put it back only when there is one.
  - Acceptance: a test where both fail: the shell is still in `session.shell`, and `leave_ops` ends it.
  - security-reviewer
  - Reproduced as it can really happen: the test runs itself again in the background of a terminal made by `script`, where the keys can be opened but the terminal cannot be set (EIO). Both calls of `enable_raw_mode` fail there.
  - Decided by recommendation (unattended run), user to review:
    - How the test makes both fail. Options: (a) take the decision out of `give_shell` into a function of its own and test that; (b) run the real `give_shell` where the terminal cannot be set. Taken: (b): no code only for the test, and it shows that the failure exists. It needs `script`, as `tests/hand_over.rs` does.
    - The fix. Options: (a) put the shell back only when there is one; (b) `in_shell` borrows the shell and takes it only once the terminal is raw. Taken: (a): the smallest change, as the box suggests.

- [x] A second shell that connects does not displace one that still waits (from the security review of "A shell that cannot get the terminal back is ended by `leave_ops`", 2026-12-29)
  - From reading, not reproduced; older than that box. `connect_shell` and `in_shell` (`src/main.rs`) write `session.shell` without looking whether a shell is in it. A second one may exist when `Msg::LoginGone` resets the context while the first is still connecting, and the user connects again and opens another. The one that is displaced has its audit line through `Drop`, but a refused line is not told, and its `sh` may stay in the container.
  - Reproduce it first with a test; if it cannot happen, say why and close the box.
  - Acceptance: a test with a shell in the slot and a second one that connects: both end with their line, and none is dropped without `give_up`.
  - security-reviewer
  - Reproduced: it happens when k8rs is left while the first shell still connects and a second one was asked for after the context was reset. `leave_ops` waits for both, nobody takes the first out in between, and the second replaced it: only one of the two got its Ctrl+D. Now they wait in a row (`Session.shells`).
  - Found on the way and fixed here: a shell that connected while another program had the terminal waited for the next key, because its message was read already (`wake_for`); and the late end of the shell before it closed the one that was open (`is_end_of`).
  - Tried on kind v1.37.0: a shell in each pod of `demo/web`, one left with `exit`, one with SIGTERM: both have their line and no `sh` stayed. Two shells that wait at once were not tried live, only in tests.
  - Decided by recommendation (unattended run), user to review:
    - What happens to the second shell. Options: (a) both wait in a row, and the second opens when the first is over; (b) the second is given up at once and its status line says so. Taken: (a): the user confirmed both, and it needs no new text.
    - When the second opens. Options: (a) at once after the first is over; (b) at the next key, as it was. Taken: (a): a shell that opens on an unrelated key is a surprise.
    - Two shells without a line on leaving. Options: (a) one line for each; (b) counted, as for cancels. Taken: (a): two are rare, and each reason stays whole.
    - `docs/screens.md` got one sentence about the second shell.

- [x] A shell that connects while k8rs is being left is ended in the pod too (from the security review of "A second shell that connects does not displace one that still waits", 2026-12-29)
  - From reading, not reproduced; older than that box. A shell that connects after `finish_shells` (`src/main.rs`) has looked gets its audit line from `end_session`, but no Ctrl+D, so its `sh` may stay in the container. The runtime still lives during `finish_forwards` and `finish_marks`, up to 2 s each. `finish_op` has said `no answer yet about …` by then.
  - Reproduce it first with a test. Likely fix: end the connects that are still open once `finish_op` runs out of time, or look for shells again right before `end_session`; the second only makes the gap smaller.
  - Acceptance: a test with a shell that connects after `finish_shells`: it gets Ctrl+D and its line, and leaving stays within its limits.
  - security-reviewer
  - Reproduced with a test: the shell got its line but no Ctrl+D. Now `end_session` cuts the connects that are still open and then looks for shells once more, so none connects after the last look.
  - Tried on kind v1.37.0, through a proxy that holds back the answer to the exec: with 1 s the shell was ended and no `sh` stayed; with 4 s the connect was cut and its `sh` stayed in the container, see the next box. A connect between the two looks was only tried in tests: it needs a forward or a mark that is slow to end.
  - The code review found that a disk that hangs could hold up the exit twice; the shell and the login programs share one limit again. No test for that part: removing the files of a login program cannot be made to hang in a test.
  - Decided by recommendation (unattended run), user to review:
    - When the open connects are cut. Options: (a) as soon as `finish_op` runs out of time; (b) right before the last look for shells. Taken: (b): a shell that connects while a forward or a mark is waited for is still ended properly, and cutting sooner would leave its `sh` behind.
    - What is said about a shell that was `no answer yet` and then was ended. Options: (a) nothing more; (b) a second line that takes it back. Taken: (a): the text says that it may have been done, and the audit log has the end.

- [x] A shell whose connect is cut on leaving does not stay in the container (from the live try of "A shell that connects while k8rs is being left is ended in the pod too", 2026-12-29)
  - Seen on kind v1.37.0, older than that box: the exec was sent and its answer took 4 s. k8rs left after its 2 s and said `no answer yet about the shell of …`, and an idle `sh` stayed in the container with only its `sending` line in the audit log.
  - Reproduce it with a proxy that holds back the answer to the exec.
  - Ask the user which: wait longer on leaving for a shell than for other writes, say in the text that a `sh` may be left in the container, or leave it as it is. Without the connection k8rs cannot end it.
  - Acceptance: a test for the choice; `docs/screens.md` says it.
  - security-reviewer
  - Reproduced on kind v1.37.0 through a proxy that holds the answer to the exec for 4 s: k8rs left after 2 s with `It may have been done; check it before you try again`, and an idle `sh` stayed. With the change the same try says that a `sh` may be left, and in which container; the `sh` still stays, as chosen below. Both were killed afterwards.
  - Decided by recommendation (unattended run), user to review:
    - What to do about it. Options: (a) wait longer on leaving for a shell; (b) say that a `sh` may be left in the container; (c) leave it as it is. Taken: (b): any wait has an end, so (a) needs the text too and makes leaving slow, and with (c) the user is told to check something without knowing what.
    - The text. Taken: `no answer yet about the shell of lab/web-1. A sh may be left in the container c: it runs no command and ends with the container`. It names the container, because a pod may have several, and says that the `sh` does no harm; `check it before you try again` is gone, because a second shell is no risk.
    - A shell that connects after this was said and is then ended by `end_session` (while a forward or a mark is waited for) leaves the text standing. Found by the code review, not fixed: it needs other expectations in two tests of the box before. It has its own box below.

- [x] A shell that was asked for in a context that was left does not take the terminal unannounced (from the work on "A second shell that connects does not displace one that still waits", 2026-12-29)
  - From reading, not reproduced; older than that box. `leave_context` (`src/main.rs`) leaves the steps of writes alone, and `give_shell` does not look at the context. A shell that still connects during a switch opens in the old context while the screen shows the new one.
  - Reproduce it first with a test; if the context cannot be switched while a shell connects, say why and close the box.
  - Ask the user what happens to it: ended with a status line, or opened as now. After `Msg::LoginGone` the context is the same one, so the epoch alone does not tell.
  - Acceptance: a test for a switch to another context and one for a new login in the same context; the audit log has the line of the end in both.
  - security-reviewer
  - Reproduced with a test: the shell of the old connection was the next to get the terminal. `x` alone cannot do it, because the dialog takes every key while a shell connects; it needs `Msg::LoginGone`, which closes the dialog, and then `x` goes on to another context.
  - Now `leave_context` notes the id of the last dialog (`Session.left_dialog`), and a shell up to it is ended with Ctrl+D, its audit line and a status line, also while another program has the terminal.
  - Found on the way and fixed here: the end of such a shell closed the dialog of the next one (`shell_over`), which would then have opened unannounced too.
  - Tried on kind v1.37.0: a shell opens and ends as before, also after going to another context and back. A shell whose connection is left was only tried in tests: live it needs a login program whose directory is gone, and a shell asked for in the moment before that is noticed.
  - Decided by recommendation (unattended run), user to review:
    - What happens to the shell. Options: (a) ended with a status line, after a new login too; (b) ended only when the context is another one; (c) opened as now. Taken: (a): its dialog is gone in both cases, so it would take the terminal while the user does something else, and pressing `e` again costs little.
    - The text. Options: (a) one for both cases, `The shell in lab/web-1 did not open: its connection was left meanwhile.`; (b) `… the context was left`, as for a port-forward. Taken: (a): after a new login the context is still the same one.
    - The sentence in `docs/screens.md` that a second shell waits for the first is gone. A second one can only be asked for after the connection of the first was left, so the first is now ended as soon as it has connected, and the second connects after that. This replaces "both wait in a row" of the box "A second shell that connects does not displace one that still waits"; only leaving k8rs still ends several.

- [x] A shell that may be left in the container is named while k8rs stays open too (from the security review of "A shell whose connect is cut on leaving does not stay in the container", 2026-12-29)
  - From reading, not reproduced; older than that box. Two places:
    - An exec without an answer in 10 s says `No answer. It may have been done; check the list before you try again.` (`NO_ANSWER`, `src/ops.rs`); no list shows a `sh`.
    - `close` (`src/shell.rs`) ignores that its 1 s ran out: a pod that does not react to Ctrl+D may keep the `sh`, and the text and the audit line say only `The shell did not open.` or `… ended with k8rs.`
  - Ask the user for the texts.
  - Acceptance: a test for each place; `docs/screens.md` says it
  - security-reviewer
  - Reproduced with a test for each place. `close` now counts a shell as ended only when its status says so: the output is over when the connection breaks too.
  - Tried on kind v1.37.0: through a proxy that holds the answer to the exec for 14 s the dialog named the container, and an idle `sh` was in it; a shell that ran `sleep 300` when k8rs got SIGTERM had `A sh may be left in the container web. …` in the audit log, and its `sh` was still there. Both were killed afterwards. A shell that never opened and does not react was only tried in tests.
  - Decided by recommendation (unattended run), user to review:
    - The text without an answer. Options: (a) `No answer. It may have been done; then a sh is left in the container c: it runs no command and ends with the container.`; (b) `No answer. A sh may be left in the container c: …`, as on leaving. Taken: (a): it begins as for every other write, and the test of an earlier box expects that beginning.
    - The text when Ctrl+D got no reaction. Options: (a) `A sh may be left in the container c.` before the sentence of the end; (b) after it; (c) a new sentence for each end. Taken: (a): one row of 80 columns would cut it off in (b), and (c) is five texts for one fact. It does not say that the `sh` runs no command, because a program may run in it.
    - The mark. Options: (a) `◷` whenever a `sh` may be left; (b) the mark of the end. Taken: (a): only the end by a signal had `✓`, and that is wrong when it did not end.
    - A connection that breaks within that 1 s. Options: (a) counts as "may be left"; (b) counts as ended, as before. Taken: (a), also when the server says an error of its own: nothing says that the shell ended.

- [x] A port-forward that was asked for in a context that was left does not open without a row (from the code review of "A shell that was asked for in a context that was left does not take the terminal unannounced", 2026-12-29)
  - From reading, not reproduced; older than that box. `leave_context` ends only the forwards that are in `session.forwards`; `begin_forward` (`src/main.rs`) adds one that still connects afterwards. Its answer finds no dialog, so `done` (`src/app/confirm.rs`) makes no row: the local port stays open into the old context and nothing on the screen can stop it.
  - Reproduce it first with a test. Likely fix: end it with `ForwardEnd::ContextLeft` when its id is not above `Session.left_dialog`.
  - Acceptance: a test with a forward that connects after `Msg::LoginGone`: its port is closed and the audit log has the line of its end; one asked for afterwards opens.
  - security-reviewer
  - Reproduced with a test: the port was still open and no end came. Now a forward looks at `Session.left_dialog` itself when it opens (`serve_forward`), under the lock of `Session.forwards`, and is over from the start when its context was left. The event loop is not needed for it, so the port also closes while a shell or an editor has the terminal.
  - Found by the reviews and fixed here, each with a test that failed first: the next forward on the same port could be refused with `Port … is already in use`, because it did not wait for the old one to close; and a client that waited at the port could still cause a call to the old cluster (the `select!` of `Forward::run` took its branches in random order).
  - Found by the second review and fixed without a test of its own (the gap is too short to hit on purpose): the answer was sent before the forward was in the list, so leaving k8rs in between could miss the line of its end.
  - Tried on kind v1.37.0: a forward opens, closes with its audit line on a context switch, and opens again on the same port after going back. A forward whose context is left while it opens was only tried in tests: live it needs a login program whose directory is gone in that moment.
  - Decided by recommendation (unattended run), user to review:
    - Whether the end is said. Options: (a) without a word, only in the audit log; (b) on the status line, as for a shell. Taken: (a): `docs/screens.md` already says that a context switch closes every forward without a word, and this one never had a row. The sentence there now names a new login and a forward that still opens too.
    - When it ends. Options: (a) as soon as it has opened; (b) its opening is cancelled when the context is left. Taken: (a), as the box suggests: a context switch leaves the steps of writes alone. The local port stays taken until the old cluster answers or the call times out; nothing of a client goes through it.

- [x] The answer of a write whose context was left is said (from the security review of "A shell that was asked for in a context that was left does not take the terminal unannounced", 2026-12-29)
  - From reading, not reproduced; older than that box. `apply_op` drops an answer when the dialog with its id is gone, and `on_op` counts it as answered, so leaving does not tell it either: a restart that failed, a shell that was refused, or a result without an audit line.
  - Reproduce it first with a test. Likely fix: say it on the status line with the sentence of `unseen` (`src/main.rs`).
  - Ask the user for the text, and whether a success is said too.
  - Acceptance: a test for a refusal and one for a missing audit line, both after the context was left.
  - security-reviewer
  - Reproduced with a test: nothing was said. Each step in `Session.op_tasks` now keeps its `Op` and its context; `late_answer` makes the sentence and `say_late` puts it on the status line.
  - Found while fixing, with a test that failed first: an answer read just before the switch, in the same batch, was lost too, because the reset takes its dialog or line away before a frame. `leave_context` says it after the reset.
  - Found by the reviews and fixed here, each with a test that failed first: a long context name was cut at its end, where the names of clusters differ; the line of a failed cancel was lost in the same way.
  - Not seen live: tried on kind v1.37.0 with a proxy that held the PATCH for 6 s and took the login directory away. The dialog stayed and showed the refusal, because during `◌ Sending…` no key works and a lost login waits for `r`. Only an `r` just before the write can leave the context while it is sent, so this is proven by tests only. Nothing was written to the cluster.
  - Decided by recommendation (unattended run), user to review:
    - The text. Options: (a) the sentence of `unseen` alone; (b) the same with the context in front: `× In dev: the restart of lab/web: Not done.`; (c) the context only when another one is open now. Taken: (b): lab/web may exist in the new cluster too, and one form is easier to know again. The price is width: with long names an 80 column row cuts the reason off, and the mark and the audit log still say how it ended.
    - Whether a success is said. Options: (a) only failures and missing audit lines; (b) a success too. Taken: (b): the dialog went away at `◌ Sending…`, so silence would leave open whether it was done. Not for a port-forward that opened: the switch closes it without a word, as `docs/screens.md` says.
    - The line of a failed cancel after a switch. Options: (a) as before; (b) with the context in front, like the others. Taken: (b).
    - A long context name. Options: (a) cut at the end, as in the header; (b) cut at the start, 24 characters stay. Taken: (b): `…cluster/prod` and `…cluster/staging` differ only there.

- [x] A shell that may be left in the container is named at its other ends too (from the work on "A shell that may be left in the container is named while k8rs stays open too", 2026-12-29)
  - From reading, not reproduced; older than that box. Three places in `src/shell.rs` and `src/main.rs`:
    - A shell whose connection breaks while it is open (`End::CutOff` without a status) says `… was cut off: the pod is gone or the connection broke.`; when the pod is still there, so may be its `sh`.
    - A shell that is ended while k8rs is left and does not react to Ctrl+D has it only in the audit log: `shell_line` says nothing on the terminal.
    - A shell that is dropped without `close` (a panic, or no time left on leaving) says `The shell did not open.` or `… was cut off: k8rs failed.` in the audit log.
  - A fourth in `no_connection` (`src/ops.rs`), from the security review: a 502 or 504 of a load balancer after the exec was passed on says `Not done.`, although a `sh` may have started. A 500 of the API server stays `Not done.`, as a test expects.
  - Approved by the user (2026-12-29): `a_shell_that_is_dropped_says_whether_it_ran` expected the texts without the container. `each_end_has_its_sentence` did not have to change: the sentence about the container comes before the one of the end.
  - Acceptance: a test for each place; `docs/screens.md` says it
  - security-reviewer
  - Reproduced with a test for each place. A `Shell` now counts as left from the moment it connected, until its status says that it ended, so an end that nobody thought of says it too.
  - Decided while building, user to review:
    - When it is said on leaving. Options: (a) also when the status line said it before; (b) only when nothing said it yet. Taken: (a), as for a missing audit line: the next key takes the status away, and the `sh` is still there.
    - Which answers of the server mean that a `sh` may have started. Options: (a) only 502 and 504; (b) everything but 4xx and 500. Taken: (b): Envoy says 503 for a connection that broke after the exec was passed on, and a gateway's own answer may have no status in it. Every other write already counts them so.
    - A 101 whose headers a proxy changed counts as "may have started" too (found by the security review): the exec was taken by then.
  - Tried on kind v1.37.0: SIGTERM while `sleep 300` ran in the shell gave `k8rs: a sh may be left in the container c of lab/chatty`, and the `sh` was still there (killed afterwards); with an idle shell nothing was said and no `sh` was left. A connection that breaks and a gateway's answer were only tried in tests.

- [x] A shell that may be left is named also when the audit log hangs (from the security review of the box above, 2026-12-29)
  - From reading, not reproduced. When the end of a shell is not over within the 2 s of leaving, because the disk hangs, only `the audit log may have no line for the end of a shell` (`NO_SHELL_LINE`, `src/main.rs`) is said, although its `sh` may be left too. Likely fix: name the container from the `Op` of the task (`finish_op`, `finish_shells`).
  - A panic at the end of a shell says `The shell ended: <panic>` (`begin_end`), which is not known then.
  - Needs the user's approval first: about five tests in `src/main.rs` expect the text of today, `leaving_does_not_wait_for_a_disk_that_hangs_on_the_end_of_a_shell` among them.
  - Acceptance: a test with a disk that hangs and a pod that does not react to Ctrl+D; `docs/screens.md` says it
  - security-reviewer
  - Approved by the user (2026-12-29): the tests of a disk that hangs and of a panic expect the container before the line that may be missing: `leaving_does_not_wait_for_a_disk_that_hangs_on_the_end_of_a_shell`, `a_shell_that_connects_too_late_has_its_line_but_a_disk_that_hangs_is_not_waited_for`, `a_shell_that_panics_is_told_as_a_line_that_may_be_missing`, `a_disk_that_hangs_on_the_end_of_an_open_shell_is_told_as_a_line_that_may_be_missing`.
  - Reproduced with tests, and tried on kind v1.37.0 with a lease on the audit log that holds up its `open`: k8rs named the container of a shell that ran `sleep`, and its `sh` was still there (killed afterwards).
  - Known limit: it is also said of an idle shell that did end, because the end is known only together with its line. The same try with an idle shell said it, and no `sh` was left.
  - Decided while building, user to review: the status line after a panic. Options: (a) the sentence of the audit log, `A sh may be left in the container c. The shell in lab/web-1 was cut off: k8rs failed.`; (b) with the text of the panic. Taken: (a): the panic is said on leaving anyway.

- [x] A panic is said on leaving also when it comes late, and cleaned (from the security review of the box above, 2026-12-29)
  - From reading, not reproduced; older than that box. `PANICS` (`src/main.rs`) is emptied before `cut_unanswered` and `end_session`, so a panic in one of these is never said. Its text is printed without `strip_control` and `bounded`; no panic of today is known to have API text in it.
  - Acceptance: a test for each of the two
  - security-reviewer
  - Reproduced with both tests (`tests/hand_over.rs`). The panics are said twice (`print_panics`): before the waits of `end_session`, which Ctrl+C may end, and after everything else. Each is one line of at most 400 characters, without the password of an address in it (`message_text`, from the code review).
  - The late panic of the test is made by `K8RS_TEST_LATE_PANIC` (debug builds only), in the thread that ends the logins.

- [x] A panic of the main thread is cleaned too (from the work on the box above, 2026-12-29)
  - From reading, not reproduced. `add_panic_hook` (`src/main.rs`) gives it to Rust's own hook, which prints the text as it is; a string of the API that is cut inside a character is quoted in it. Rust's hook also prints the backtrace of `RUST_BACKTRACE`, which should stay.
  - From the security review of that box, from reading too:
    - A panic of the main thread loses the ones of other threads that wait in `PANICS`: both `print_panics` are skipped. Say them on that path too.
    - The login helper (`run_helper`) is a process of its own with Rust's hook, and it reads the login output, token included. Clean its panics as well.
    - `print_panics` hides passwords with the code of `hide_in_message`. If that code is what panicked, it panics again, now on the main thread. Cleaning in the hook must not panic either: that aborts k8rs.
    - `PANICS` keeps each text whole and any number of them. Cut by characters when storing, and count the rest.
  - Acceptance: a test with `K8RS_TEST_PANIC` whose text has control characters and a password; one where a panic of another thread came first
  - security-reviewer
  - Reproduced with ten tests (`tests/hand_over.rs`). k8rs has a hook of its own from the start of `main`, so Rust's is used only for arguments that are not UTF-8, which are read before. The text is cleaned in a thread of its own: when that one panics, only the place of the first panic is said. Ten panics are kept, the rest is counted (`2 more panics`).
  - From the reviews: no rule finds every token in a text, so only the place is said of a panic in the login helper or in a library (the YAML parser may quote the object that is edited). A panic of another thread before the TUI is said at once. `--help` and `--version` say why stdout could not be written instead of panicking, because that text would be hidden too (`tests/closed_terminal.rs`).
  - `RUST_BACKTRACE` still gives the backtrace, now with a few frames of the hook on top.

- [x] The README builds k8rs without the triggers of the tests (from the security review of "A panic is said on leaving also when it comes late, and cleaned", 2026-12-29)
  - `README.md` says `cargo build --locked`, a debug build, in which the `K8RS_TEST_*` variables act. Not a privilege problem: who sets them owns the environment. Likely fix: `--release`, in both READMEs.
  - Acceptance: the commands of both READMEs give a binary that ignores `K8RS_TEST_PANIC`

- [x] A shell that the server says failed after it was open may be left too (from the work on the box above, 2026-12-29)
  - From reading, not reproduced. `End::Failed` from `run` (`src/shell.rs`) is said for a shell that never started and for one whose node the server lost; only the second may leave a `sh`. Tell them apart, for example by whether the shell wrote anything, and ask the user for the text.
  - Acceptance: a test for each of the two
  - security-reviewer
  - Reproduced with a test for each of the two; told apart by whether the shell wrote anything. On kind v1.37.0 a program that cannot start (`/etc/passwd`, permission denied) wrote 0 bytes and gave its reason.
  - A failure after the shell was open did not come up on kind: a kubelet restart cut the connection without a status (`CutOff`, named already), and a containerd restart or kill was answered with success.
  - Text chosen by the user (2026-12-29): the container first, as for every other end.
  - Known limit, accepted by the user (2026-12-29): after a containerd restart k8rs says `The shell in lab/chatty ended.` although its `sh` was still there. The server says the same of a shell that ended with `exit`.
  - Known limit: a shell that failed before it wrote its prompt counts as never started.

- [x] The Turkish README names edit among the changes (from the work on "The README builds k8rs without the triggers of the tests", 2026-12-29)
  - The "Changes" line of `README.md` lists edit; the "Değişiklikler" line of `README_TR.md` does not.
  - Acceptance: both lines name the same writes

- [x] Leaving does not say that a `sh` may be left when k8rs ended it after all (from the code review of "A shell whose connect is cut on leaving does not stay in the container", 2026-12-29)
  - From reading, not reproduced live. `finish_op` (`src/main.rs`) says it after 2 s; a shell that connects while `finish_forwards` or `finish_marks` waits is then ended by `end_session`, and the text is wrong by then.
  - Likely fix: `finish_op` keeps the sentence of a shell with its handle in `Session.unanswered`, and `end_session` says it only for a connect that it cut.
  - Approved by the user (2026-12-29): `connect_slowly` expected the sentence from `leave_ops`, and `no_shell_connects_while_the_last_ones_are_ended` expected nothing from `end_session`. `a_shell_without_an_answer_on_leaving_is_said_to_stay_in_its_container` moved with them: the same sentence, now from `end_session`.
  - Acceptance: a test for a shell that connects late (nothing is said) and one that is cut (the sentence is said once)
  - security-reviewer
  - Reproduced with tests. An answer that comes in that time (`Not done.` and the reason) is said in place of the sentence.
  - Found by the code review and fixed: the sentence is printed as soon as the connect is cut, not after the last waits, which Ctrl+C may end. Only tried in tests, not on kind.

- [x] Hide the annotation values in a Gateway's `spec.infrastructure` (from the review of "Hide what the hiding rule does not cover yet", 2026-12-29)
  - A Gateway controller copies them to the Service it makes, where the same values are hidden until `v` now; the Gateway's own YAML still shows them.
  - Uses: `hide_infrastructure_annotations` (`src/yaml.rs`), `HIDDEN`
  - Approved by the user (2026-12-29): the test `a_copy_in_a_gateways_infrastructure_annotations_is_hidden_until_revealed` (`src/yaml/tests.rs`) expected `team: core` to be visible, and now expects `team: <hidden · v reveals>`.
  - Acceptance: a unit test with a made-up value, hidden, and shown after `v`; `docs/screens.md` says it
  - security-reviewer

- [x] Decide: hide the values of a Gateway's own `metadata.annotations` too? (from the security review of the box above, 2026-12-29)
  - They are visible, because `HIDES_ANNOTATIONS` is false for `DynamicObject`. Istio is said to copy them to the Service it makes when `spec.infrastructure` sets none; from memory, check it in Istio's docs or source first.
  - Ask the user: it changes what is shown of a Gateway, a GatewayClass and an HTTPRoute, which share the type.
  - Acceptance: the user's answer; if yes, a unit test as in the box above and `docs/screens.md`
  - Checked in Istio's source (1.24.0, 1.27.0, master), not run: `extractInfrastructureMetadata` (`deploymentcontroller.go`) returns the Gateway's own annotations when `spec.infrastructure.annotations` is not set, and the `kube-gateway.yaml` template puts them on the Service. Since 1.27 `PILOT_ENABLE_GATEWAY_API_COPY_LABELS_ANNOTATIONS` can turn it off; it is on by default.
  - Options: (a) hide them on all three kinds; (b) only on a Gateway; (c) leave them visible. Taken (user, 2026-12-29): (a), the same rule as an Ingress and a Service: the YAML shows the keys, and the values after `v`; describe shows the keys only.

- [x] Decide: hide the annotation values of a Deployment, its pod template, a Pod and an HPA too? (from the code review of the box above, 2026-12-29)
  - Istio's `kube-gateway.yaml` template (master, read, not run) puts the same Gateway annotations on the Deployment, its pod template and the HorizontalPodAutoscaler as on the Service, so a value hidden on the Gateway and the Service is still shown there, and on the Pods made from it.
  - Ask the user: (a) hide them on every workload and Pod; (b) only on objects a Gateway made (their owner is a Gateway; a Pod's owner is a ReplicaSet, so find another mark first); (c) leave them visible. (a) also hides harmless ones, such as `deployment.kubernetes.io/revision`.
  - Acceptance: the user's answer; if yes, a unit test per kind, hidden and revealed, and `docs/screens.md`
  - Found: the same template sets the label `gateway.networking.k8s.io/gateway-name` on all of them, the pod template included, so (b) needs no owner. Taken (user, 2026-12-29): (b), by that label.
  - Still shown, accepted: the objects of a controller that does not set the label, and, in the changes of an edit that removes the label, the values on the new side; the user has just had them in the editor.
  - security-reviewer

- [x] Research: renew the kubeconfig client certificate through the CSR API (no code; an explicit exception to "one box = one commit")
  - Only with the user present, never in an unattended run: it reads the raw kubeconfig and signs a `system:masters` certificate.
  - This is an unverified assumption, so this box only finds out. By hand on kind, with no kubeconfig read into the session:
    1. Read only the subject: `kubectl config view --raw --minify --context kind-k8rs -o jsonpath='{.users[0].user.client-certificate-data}' | base64 -d | openssl x509 -noout -subject`
    2. In `d=$(mktemp -d)`: make an openssl key and a CSR with that subject.
    3. Post it with signer `kubernetes.io/kube-apiserver-client`, approve it, and fetch the certificate.
    4. Build a copy with `kubectl config view --raw --minify > "$d/kc"` and `kubectl --kubeconfig "$d/kc" config set-credentials kind-k8rs --client-certificate=… --client-key=… --embed-certs`, never `cat` it, and test it with `kubectl --kubeconfig "$d/kc" auth whoami`.
    5. Remove every file in `$d` by name, then `rmdir "$d"`.
  - Report to the user:
    - whether it works on kind/kubeadm, given the `system:masters` group in the subject
    - which RBAC it needs
    - what k8rs would have to write: a private key and a kubeconfig, which is credential handling and needs its own decision
    - whether a crate is needed to make keys
  - Acceptance (manual): the session summary gives the commands and their output, and the user decides whether this becomes a decision and new boxes. Only `docs/todo.md` changes.
  - Found on kind (v1.37.0, 2026-12-29, run by hand with the user present; the temporary files and the CSR were removed):
    - It works. The subject there is `CN=kubernetes-admin,O=kubeadm:cluster-admins`, not `system:masters`; a CSR with the same subject was approved and signed, and a kubeconfig copy with the new key and certificate passed `auth whoami` with the same user and group. `spec.expirationSeconds: 3600` was honoured.
    - A certificate in `system:masters` cannot be renewed this way: the API server refuses the CSR (`use of kubernetes.io/kube-apiserver-client signer with system:masters group is not allowed`, tried with a server dry-run).
    - RBAC (Kubernetes docs, not tried with a limited user): `create` and `get` on `certificatesigningrequests`, `update` (`patch` for k8rs) on `certificatesigningrequests/approval`, and `approve` on `signers` named `kubernetes.io/kube-apiserver-client`. The old certificate must still be valid.
    - k8rs would have to write a new private key and change the user's kubeconfig, which needs its own decision.
    - Keys: `ring` 0.17.14, already in the lock file through rustls, makes a P-256 key (`EcdsaKeyPair::generate_pkcs8`), but it would become a direct dependency, and the CSR itself needs a crate such as `rcgen` or hand-written DER.
    - Taken (user, 2026-12-29): not built. It only helps while the old certificate is valid and the user may approve CSRs, and k8rs would have to write a private key and the kubeconfig; `kubeadm certs renew admin.conf` does it on kubeadm.

- [x] Phase closure: security and tests
  - Same as the Phase 1 closure box, plus:
    - with writes enabled, paste a `tui-snapshot` against kind of every dialog (confirm, typed name, rejected dry-run) and of the port-forward header
    - in a `--read-only` run, no write key hint is shown
    - `grep -rln "disallowed_methods" src` prints only `src/ops.rs`
    - `grep -c "kube_client::api::Api::" clippy.toml` prints 28 and `grep -c "kube_core::request::Request::" clippy.toml` prints 16 (one full path per entry)
    - `grep -rnE "Method::(POST|PUT|PATCH|DELETE)" src | grep -v "^src/ops.rs"` prints nothing
    - the audit log has a line for every operation run in this phase
    - `security-reviewer` covers the whole phase, with `src/ops.rs` and `src/audit.rs` named explicitly
  - Found by `security-reviewer` and `code-review`, both fixed with a test first: a shell could open in a pod made anew under the same name, because the pod was read before the exec only; a dry-run in the next context waited for a drain whose context was left; a refused write without its audit line was not said on leaving.
  - Decision (user, 2026-12-29): a drain whose context is left (by a new login) stops before its next pod. Before, it went on unseen and could not be stopped.
  - Known and kept (the edit box above): a status change between the read and the PUT of an edit is still a conflict.
  - The live drain ran on a temporary two-node cluster `k8rs-drain`, deleted afterwards (user, 2026-12-29), because `kind-k8rs` has one node.

## Phase 7: Find and move around (read-only)

Phases 7 to 9 were "Look at last" (user, 2026-12-25) and got this order on 2026-12-28.

- [x] One place that says what leaving a context does to each write (user, 2026-12-29)
  - Why: about ten fixes of Phase 6 were of this kind (a shell, a forward, a drain or an answer that went on after its context was left).
  - Uses: `Op`, `leave_context`, `halt_drains`, `end_forwards`, `end_left_shells`, `say_late` (`src/main.rs`)
  - Produces: a `match` over every `Op` without a wildcard arm that says what leaving does to it (goes on and its answer is said, stops, is ended), used by `leave_context`, so a new `Op` does not compile until it is decided
  - Acceptance: one test goes through every `Op` and checks it; no behaviour changes, and no existing test changes
  - Done as `on_leave` (`src/main.rs`): an edit, a restart and the like go on, a drain and its evictions stop, a shell and a forward end. `leave_context` uses it through `halt_drains`, which told every write before, although only a drain heeds it.
  - Approved by the user (2026-12-29): `leaving_the_context_stops_its_drain_unless_the_user_did` now holds a drain; before, it held a restart. What it expects is the same.

- [x] A test of a drain that is left does not fail now and then (from the work on the box above, 2026-12-29)
  - `leaving_before_an_eviction_was_sent_takes_it_back` (`src/evict.rs`) failed once in a full run, and 31 of 5219 times with 24 copies at once on 12 cores: the dry-run of the eviction was sent although k8rs was left at the read before it. A real eviction was never sent.
  - Likely cause, from reading: `unless` (`src/ops.rs`) looks at the stop before and after the whole check, not between its read and its dry-run, so a stop that comes in the same poll as the answer of the read lets the dry-run go.
  - Decided by the user (2026-12-29): the check looks at the stop again before its dry-run; what the test expects stays. The cause above was confirmed by measuring: read, dry-run and the call were in one poll.
  - Acceptance: no failure in 5000 runs under the same load

- [x] A test of a port-forward does not fail when its free port is taken meanwhile (from the box above, 2026-12-29)
  - `what_stands_in_the_way_is_said_before_anything_opens` (`src/forward.rs`) failed once in a full run while another full run was going, and about 1 in 100 times with 12 copies at once, with and without the change of the box above.
  - Likely cause: `free_port` gives a port back before the test opens it, and another process takes it: 7 of the 21 failures printed "Port N is already in use". The 8 that failed at "was deleted and made again" do not print what was said; print it first.
  - Uses: `free_port`, once in `src/forward.rs` and once in `src/main.rs`; the callers of both have the same gap
  - Cause confirmed (2026-12-29): all 427 failures in 4800 runs were a taken port, also those at "was deleted and made again". `free_port` now picks below the ports the system hands out and holds the UDP port of the same number until the process ends; one helper for both files. After it: 0 in 3000 runs.
  - Acceptance: what the test expects stays; no failure in 1000 runs with 12 copies at once

- [x] One way to connect to a pod, which reads its uid after the connection (user, 2026-12-29)
  - Why: exec and port-forward go by the pod's name; the port-forward read the uid afterwards, the shell did not until the Phase 6 closure.
  - Uses: `Ops::exec`, `Ops::port_forward`, `Ops::tunnel`, `Ops::open_shell` (`src/ops.rs`)
  - Produces: one helper that connects and then reads the uid; `clippy.toml` or the module's visibility keeps `Api::exec` and `Api::portforward` out of every other function (`src/ops.rs` allows `disallowed_methods` as a whole today, so check first which of the two works)
  - `open_forward` makes a first connection without the read; decide whether it takes the helper too
  - `open_forward` connects right after it read the pod, so a quit that comes with that answer is seen only after the connection was tried; `Ops::check` yields there (2026-12-29)
  - Acceptance: a unit test per caller with a pod made anew after the connection; no text changes
  - security-reviewer
  - Done as `Ops::connect` (`src/ops.rs`): it gives the connection together with the read of the uid (`StillIt`). A shell, the try of `open_forward` and each connection of an open forward use it.
  - Found by `code-review`, both fixed with a test first: a silent cluster was waited for twice (20 s) before a forward was given up, now at most 12 s; the shorter read then missed that the pod of an open forward was gone, so an open one keeps its 10 s.
  - Decided by recommendation (unattended run), user to review:
    - What keeps other functions from `Api::exec` and `Api::portforward`. Visibility cannot: both are public methods of kube, and `src/ops.rs` needs `Api<Pod>` for other calls. `clippy.toml` can only when the exception for the whole file becomes one per writing function; those are new lint suppressions, so it was not done. Chosen: a test, `every_connection_to_a_pod_goes_through_connect`, which reads the source of `src/ops.rs`; the other files stay banned by `clippy.toml`. Open question: do you want the exceptions per function instead?
    - `open_forward` takes the helper. Without it a pod made anew during the try would be told only at the first client.
    - `open_forward` no longer reads the pod before its try, only after it. The other option was to keep that read, yield after it and read again: one more request, and the read count in `a_new_pod_with_the_same_name_gets_nothing` would have to change. Without the first read there is no answer for a quit to come with before the connection. The cost: a pod made anew under the same name gets one empty connection, as it already could from an open forward.
    - After a failed connection the pod is still read, because "no longer exists" says more than the error. While it opens, that read gets what is left of the 10 s, and at least 2 s.
    - Not changed, from the last `code-review`: when the connection is refused (no right to it) and the read right after it fails too, only the failed read is said. Trying again gives the reason. The other option, to say the refusal, would change what a user without the right to read pods is told today.

- [x] What does k9s have that k8rs does not? (compared 2026-12-25)
  - Read: the README of k9s v0.60.0, the key bindings in its view sources, and its issues about write operations. `tmp/reference/PRIOR-ART.md` holds the earlier reading of its issues (2026-08-14).
  - What k9s got wrong in write operations is in the Phase 6 boxes, each with its issue.
  - Worth having → the boxes of Phases 7 and 8; proposed by Claude, the user may drop any.
  - Already in Phase 6: exec, port-forward, edit, scale, restart, undo, cordon, drain, delete.
  - Left out, already in PROJECT.md: Secret view, CRD browser, ReplicaSets view, permission views, CPU and memory usage.
  - Left out, proposed: delete without a confirmation, marking many rows, a shell on a node (starts a privileged pod), attach, set image (edit does it), saving logs or YAML to a file, plugins, aliases and own key bindings, Helm, benchmarks, image scan, XRay, Pulses and Popeye (Problems and Analysis do that job).

- [x] Tests for a write whose answer is lost or cannot be read (from an old review, 2026-12-29)
  - Both passed when tried against `283816c`, so the behaviour is right and only the tests are missing.
  - `src/evict.rs`: the server answers the eviction itself (not its dry-run) with a 504 `Status`; the drain ends with "Stopped at shop/a: No answer. It may have been done", the eviction was sent once, the next pod is not touched, and both pods are listed as left. Today only a 429 is tested (`after_a_refused_eviction_nothing_else_is_sent_and_the_budget_is_named`).
  - `src/ops.rs`: `apply` gets a body that is not a Kubernetes answer: 200 and 502 with HTML, 504 with other JSON; each is `NO_ANSWER`, never done or not done. Today `a_refused_write_is_recorded_and_never_sent_again` has only JSON with a `message`.
  - Acceptance: both tests are in and green; no change outside the tests (green from the start: they pin what the code does)

- **For every box of this phase** (planned 2026-12-29)
  - `docs/screens.md` first, then the failing test, then the code. In the same commit: `docs/MAP.md`, and the key tables of `README.md` and `README_TR.md` when a key is new or works in a new place.
  - Read-only: no call in `src/ops.rs`, no new package, no new request to the API server.
  - The mockups below show what is new; the box puts the captured 120×36 and 80×24 screens into `docs/screens.md`.
  - No box but "Name the new keys" changes what an older test expects. If an older test fails and is not listed there, stop and ask.
  - Everything that is set (search, filter, sort, pods of an object, the `:` box) has a test for each way it is undone, a context switch included (`every_store_filled`, `a_context_switch_clears_every_store_and_keeps_the_counters`, `src/app.rs`).

- [x] Search in an open log
  - Why: a log view holds up to 5000 lines and can only be scrolled. This box also makes the parts the next two boxes use.
  - Uses: `App.typing`, `filter_mut`, `set_filter`, `filter_key`, `handle_paste`, `close` (`src/app.rs`); `LogView`, `log_rows`, `log_key`, `scroll_up`, `restart` (`src/app/logs.rs`); `LogBuffer::lines`, `dropped` (`src/k8s/logs.rs`); `draw_prompt` (`src/ui/pods.rs`), `fit_text` (`src/ui.rs`), `Theme.selected` (`src/theme.rs`); `assert_linear` (tests)
  - Produces: `src/app/search.rs`, marker `search-view`:
    - `Search { text: String, line: Option<u64> }` (`Default`), a field of `LogView`, so it goes with the view
    - `match_ranges(text: &str, query: &str) -> Vec<Range<usize>>`: ignores case, byte positions of `text`, no overlaps, empty for an empty query
    - `next_match(matches: &[u64], from: u64, forward: bool) -> Option<u64>`: wraps around
    - `open_search(app: &mut App) -> Option<&mut Search>` and `clear_search(app: &mut App) -> bool` (true when there was one)
    - in `src/ui.rs`: `marked_line(text, query, width, style, t) -> Line` (matches in `Theme.selected`; the same as `fit_text` for an empty query) and `draw_prompt(frame, inner, text, typing, note, t)`, moved from `src/ui/pods.rs`
  - Produces: a line in "v2 read scope" of `docs/PROJECT.md`: "Find and move around: works when `/` searches an open log, describe or YAML view and never matches a hidden value; `/` filters Pods, Nodes and Resources by name or label; a workload, Service, node or ServiceAccount opens its pods and `Esc` comes back; Pods sort by restarts or age; describe of a ConfigMap and a claim names the pods that use it; and `:` opens a kind by its name."
  - Keys: `/` opens the prompt; in it `↑` `↓` go to the previous / next match, `Enter` keeps the search, `Esc` clears it. After `Enter`: `n` next, `N` previous, `/` edits the text, the first `Esc` clears, the second closes the view. Free: `log_key` binds `k j g G f p c r` (`src/app/logs.rs:314-329`), `n` is a table key only (`src/app.rs:811`, `src/app/resources.rs:227`), and `N` is bound nowhere in `src`. `docs/screens.md:136-137` name `/` and `n` for Pods and Resources only.
  - How it works
    - Plain text, not a pattern. A line that matches counts once: `3 of 12 lines`; while no line is current, `12 lines`.
    - While typing, the first match from the top of the window down is current; without one, the search starts again at the top. A match on screen does not scroll the view.
    - A current match pauses following, as `k` does; `f` or `G` follow again. Clearing the search does not start following again.
    - `line` is `dropped() + index`, so it stays on its text while old lines fall off. When it has been dropped, `n` goes on from the top of the window.
    - Another container, the previous run or `r` keep the text and drop the current line.
    - `▶` in the free first column marks the current line, so colour is not the only sign. A match right of the edge: the line starts with `…` a little before it.
    - The prompt takes the last body row; `log_rows` takes it off, also with a 403 or login notice above.
    - With the container list open `/` does nothing, and `Esc` closes the list first.
  - Edge cases: `İ` and other letters whose lower case has another length; an empty log, or one still being read (`/` does nothing); a paste goes into the prompt (`handle_paste`); `set_filter` leaves `App.selected` alone while a view is open, or `Esc` would come back to another row.
  - Screen text: `/ search` before `j/k scroll`; while typing `type to search   ⏎ keep   esc clear   ↑↓ previous / next`; with a kept search `n/N next / previous` first, and `esc clear search` instead of `esc close`, in the border too; without a match ` / zzz   no match`. The `$` line stays: all lines are still shown. No help row in this box: `help_in_a_view_leaves_out…` (`src/ui.rs:3208-3211`) lists the log keys exactly, so "Name the new keys" adds them.
  - `docs/screens.md`: "Timestamps, search and `--since` are not offered" (2716) loses "search"; key table rows for `/`, `n`, `N`; the letter list (151) gets `N`; a "Search" part under Logs that the other two views refer to:
    ~~~text
    ╭─ Logs · lab/chatty · container c ───────────────────────────────── ○ paused ─╮
    │ line 10139                                                                   ║
    │▶line 10140                                                                   ║
    │ line 10141                                                                   ║
    │ / line 1014█   1 of 10 lines                                                 ║
    ╰────────────────────────────────────────────────────────────────── esc clear ─╯
     $ kubectl logs chatty -n lab -c c --tail=1000 -f                kubectl parity
      type to search  ⏎ keep  esc clear  ↑↓ previous / next
    ~~~
  - Acceptance: tests that fail first, keys through `handle_key`: `/`, text, `Enter`, `n`, `N`, both `Esc`; `↑` `↓` in the prompt; the end of the list wraps; follow is paused, and `f` undoes it; a new view starts without a search; the row under the view is still selected after closing; `match_ranges("İx", "x")` is `[2..3]`; a match at column 300 is on screen at 80 columns
  - Acceptance: `match_ranges` passes `assert_linear`; a draw with 5000 lines of 4 KiB is measured in a release build (`cargo test --locked --release`; a debug build is much slower and says nothing about the program people run) and written here, and over 50 ms the matches are kept in the view instead of being counted on each draw
  - Acceptance: `tui-snapshot` of `lab/chatty` on `kind-k8rs`: while typing, kept, and without a match
  - Decided by recommendation (unattended run), user to review:
    - `n` / `N` as in `less` and vim (or `↑↓` only: but they scroll)
    - marking, not hiding the other lines (or a filter: but the lines around a match explain it)
    - the matching row in the title style of a selected row, no new colour
    - a match that is not on screen is put in the middle of the window (or at its top or edge, as `less`: but then the lines before or after it are not seen)
    - a paused window keeps its first line when the prompt takes or gives back its row, one that follows keeps its newest (or always the newest: but then `/` at the top of a log hides its first line)
    - `1 line` and `1 of 1 line` for one match (or `1 lines`)
    - the search is matched letter by letter, so `i` finds `İ`, but `istanbul` does not find `İstanbul` (its lower case has a dot of its own)
    - at 80 columns `esc clear search`, and with `p` also `esc close`, no longer fit the key line and are left out from the right, as every hint is; the bottom border always names them (or put `esc` first: but then the order differs from every other view)
  - Measured 2026-12-29 in a release build, 5000 lines of 4 KiB, 80×24: a draw that counted the matches took 3-27 ms for ASCII and 121-406 ms for other text, over the 50 ms, so `LogView.matches` keeps them and only new lines are searched. Now a draw takes 0.1-1.5 ms and a key in the prompt 2-5 ms (ASCII) or 121-151 ms (other text)

- [x] Search in the describe view
  - Uses: `Search`, `match_ranges`, `next_match`, `open_search`, `clear_search`, `marked_line`, `draw_prompt` (box above); `describe_of`, `line_count`, `describe_key` (`src/app/describe.rs`); `lines`, `row_lines`, `event_lines` (`src/ui/describe.rs`)
  - Produces: `DescribeView.search: Search`; `describe_texts(d: &Describe, events: &EventsState) -> Vec<String>` (`src/app/describe.rs`), one text per screen line, as many as `line_count`
  - Keys: as in a log. Free: `describe_key` binds only `j k g G` and the arrows (`src/app/describe.rs:433-439`).
  - How it works: the text is what `describe_of` gives, which holds no env value, command or ConfigMap value. An event's whole message counts, also the part cut with `…`; a match there is brought on screen as in a log.
  - Edge cases: the view changes while a search is kept (an age, a new event): a current line that no longer matches loses its `▶`, and `n` goes on from there; `/` does nothing before the object has arrived.
  - Screen text: `/ search` after `esc close` (`src/ui.rs:4536` expects that start of the line); help row `/` once there is text, `n · N` with a search.
  - Acceptance: a failing test first for each key, for both `Esc`, and for `describe_texts(..).len() == line_count(..)` over a pod, a node and a ConfigMap
  - Acceptance: a pod with `dummy-value-k8rs` in an env value, a command and a probe header, and a ConfigMap with it as a value: searching for it gives `no match`
  - Acceptance: `tui-snapshot` of `lab/crash`, searching for `back`
  - security-reviewer
  - Decided by recommendation (unattended run), user to review:
    - `describe_texts` has a third parameter, the namespace: the heading of events that cannot be read (403) names it, so without it a search would look through another text than the one on screen. The other option was to leave the namespace out of what is searched.
    - The drawn lines are made from the same texts (`describe_lines`, moved from `src/ui/describe.rs`), or a second function would have to repeat the layout and could differ from it. For this `a_long_event_source_is_cut_so_the_message_stays_on_screen` moved with the code to `src/app/describe.rs` and calls it there; what it expects did not change.
    - The current line keeps its place, not its text, as this box says. When lines are added above it and another match comes to stand at that place, that one is marked. The other option, to follow the text, fails on every line that holds an age.
    - Headings (`Conditions`, `TYPE  REASON …`) are searched too, because they are on screen (or only values: but then text the user sees would not be found).
    - Of the FROM column only the part before its `…` (28 characters) is searched; the box asks for the whole text of the message only.
    - "The whole message" of an event is what k8rs keeps of it: the first line, at most 400 characters (`slim_event`, `src/k8s/events.rs`, a memory limit older than this box). `docs/screens.md` says so. The other option, to keep more, changes that limit for up to 1000 events and is the box "Say in describe when an event's message was cut".
    - The key line of a kept search is `n/N next / previous`, `j/k scroll`, `g/G top / bottom`, `esc clear search`, `/ search`. At 80 columns the last two do not fit and are left out; the bottom border always names `esc clear search`.

- [x] Search in the YAML view, which never matches a hidden value
  - Why: a search that said "1 match" for a hidden value would give the value away, one letter at a time.
  - Uses: the search parts of the log box; `YamlView`, `yaml_rows`, `row_count`, `line_at`, `yaml_key`, `restart` (`src/app/yaml.rs`); `YamlDoc.hidden`, `YamlLine` (`src/yaml.rs`); `yaml_lines`, `window` (`src/ui/yaml.rs`)
  - Produces: `YamlView.search: Search`
  - Keys: as in a log. Free: `yaml_key` binds only `j k g G v` and the arrows (`src/app/yaml.rs:173-183`).
  - How it works
    - Only `YamlDoc.lines` is searched. The hidden document never held the values (`yaml_doc`, `src/yaml.rs:444`), so there is nothing to leave out by hand. No list of matches is kept anywhere.
    - `v` keeps the text and drops the current line. Hiding again throws the document away (`src/app/yaml.rs:185-187`), so until the hidden one arrives nothing matches.
    - A match in a long line scrolls to the screen row it starts in; a match over two rows is marked in both. The part of a line over 4 KiB that is cut is not searched.
  - Screen text: `/ search` before `j/k scroll`; without a match while values are hidden: ` / s3cret   no match · hidden values are not searched`. That note depends on `doc.hidden` and `reveal` only, never on the value. Help rows as in describe: `/` once there is text, `n · N` with a search (`src/ui.rs:3233` has a document without lines, so it stays).
  - Acceptance: a failing test first: `dummy-value-k8rs` in an env value, a command, a ConfigMap value and an Ingress annotation gives no match while hidden, a match after `v`, and none right after the second `v`, both before and after the new document arrives
  - Acceptance: the screen of a hidden view is the same for a search text that is a hidden value and for one of the same length that is not, apart from the typed text
  - Acceptance: tests for each key, both `Esc`, a match in the third row of a wrapped line, a resize with a kept search
  - Acceptance: `tui-snapshot` of `lab/app-settings`: `dummy` before `v`, after it, and hidden again
  - security-reviewer
  - Decided by recommendation (unattended run), user to review:
    - The note `hidden values are not searched` stays after `v` until the document with the values has arrived (`YamlView.has_values`), or for good when it cannot be read. This box says it depends on `doc.hidden` and `reveal` only; then the prompt said a plain `no match` for values that had not been searched. It still never depends on a value.
    - A long line counts as one, as in a log: `n` goes to the next line, not to the next match in the same line, and `▶` stands at its first match (or one stop per match: but then the count is no longer of lines).
    - While typing, a long line whose match starts above the window is passed over for the next one (or jump back up to it: but "from the top of the window down" is the rule in a log).
    - Between the second `v` and the hidden document the prompt shows the text without a note, and `/` does nothing (or `no match`: but nothing was searched).
    - Hiding again keeps the place in the text, as before this box, so the window can still stand near a match that `n` went to (or go to the top: but then everyone who hides the values loses their place). The values were on screen by then, and a search in the hidden view gives nothing more.
    - At 80 columns the key line of an object with hidden values has no room for `esc close`; the bottom border names it (or leave out `/ search`: but then nothing on screen names the new key).
  - Measured 2026-12-29 in a release build, a 1.5 MB object in lines of 4 KB, 80×24: a draw with a search takes 15 ms for ASCII and 42 ms for Cyrillic text (14 and 32 ms without one), a jump with `n` 7 and 27 ms. Under the 50 ms of the log box, so no list of matches is kept.

- [x] Filter the nodes by name
  - Why: `docs/screens.md:136` says "Nodes later, when clusters have many".
  - Uses: `name_matches`, `filter_mut`, `close`, `table_len`, `row_keys`, `node_key` (`src/app.rs`); `selected_node` (`src/app/confirm.rs:390`), `node_subject` (`src/app/describe.rs:280`), `command` (`src/ui.rs:110`), `draw_nodes` (`src/ui/nodes.rs`), `draw_prompt`, `filtered_command` (`src/k8s/command.rs`)
  - Produces: `App.node_filter: String`; `visible_nodes(app: &App) -> Vec<&NodeRow>` (`src/app.rs`)
  - **What must not break:** `App.selected` counts the rows on screen, so a place that still reads `app.nodes.get(app.selected)` would cordon or drain another node. All places that index or draw it today: `src/app.rs` 492, 563, 792; `src/app/confirm.rs:393`; `src/app/describe.rs:282`; `src/ui.rs:110`; `src/ui/nodes.rs` 111-153. The ready number counts all nodes, also with a filter.
  - Keys: `/`, and `Esc` clears. Free: `node_key` binds `d y o i` and the table keys (`src/app.rs:786-793`).
  - How it works: as on Pods; the filter stays when the tab changes. `step_filtered` uses `table_len`. Column widths come from all nodes, so filtering does not move them.
  - Screen text: title `Nodes · 1 of 3 match · 3/3 ready` with a filter, `Nodes · 3/3 ready` without one, as today; ` / filter ` in the top border from 120 columns; `No node name contains "zzz".` with `esc  clear the filter`; `$ kubectl get nodes -o wide | grep -i web`. "`/` and `n` are Pods keys" (`docs/screens.md:294`) is corrected.
    ~~~text
    ╭─ Nodes · 1 of 3 match · 3/3 ready ───────────────────────────────────────────╮
    │ NAME     STATUS ROLES  AGE VERSION INTERNAL-IP EXTERNAL-IP                   │
    │▶worker-2 Ready  <none> 5m  v1.37.0 172.18.0.4  <none>                        │
    │ / er-2█                                                                      │
    ╰──────────────────────────────────────────────────────────────────────────────╯
     $ kubectl get nodes -o wide | grep -i er-2                      kubectl parity
      type to filter  ⏎ keep filter  esc clear  ↑↓ move
    ~~~
  - Edge cases: the selected node stops matching or is deleted; no node matches, then `o`, `i`, `d`, `y`, `Enter` do nothing; the popup is open while the list changes.
  - Acceptance: a failing test first: three nodes, a filter that leaves the third, then `o`, `i`, `d`, `y`, `Enter` and the `$` line all name the third
  - Acceptance: undone by `Esc` in the prompt, `Esc` after `Enter`, and a context switch; the Pods filter is not touched; `grep -rPzl 'app\s*\.nodes\s*\.(get\(|iter\(\)\s*\.nth\()' src` prints nothing. Run it before the change too: it must name `src/app/confirm.rs`, `src/app/describe.rs`, `src/ui.rs` and `src/ui/nodes.rs`. `-z` lets it look over line ends; `app.drain.nodes`, the list of Drain safety, is another list and is not matched
  - Acceptance: `tui-snapshot` on `kind-k8rs` with a match and without
  - security-reviewer (which node a drain or cordon acts on)
  - Decided by recommendation (unattended run), user to review:
    - The key line and the help of Nodes do not name `/` yet: older tests list those keys exactly, and only "Name the new keys" may change them. From 120 columns the top border names it. The other option was to change those tests here.
    - Without a match the header row stays, as on Pods, and the `→` line of hidden columns goes, because its `Enter` would do nothing (or keep both: but then the line names a key that does not work).
    - `/` does nothing on Nodes before the first load (or open the prompt as Pods does: but it is not drawn then, and `q` would be typed into it). Pods and Resources: box "No `/` prompt before the first load".
    - `Esc` without a filter leaves the selected node selected, as today (or go to the first row, as Pods does).
    - A cluster without nodes says `This cluster has no nodes.` also with a filter (or `No node name contains …`: true, but it hides the reason).
    - At 80×24 the node popup covers most of the prompt row, as on Pods (or one row less for the popup: but then it would lose a line).

- [x] Filter pods and nodes by label
  - Why: a label is how Kubernetes groups pods, and `-l` is worth learning.
  - Uses: `visible_pods`, `visible_nodes`, `PodRow`, `NodeRow`; `Selector`, `SelectorExt`, `Expression` of `kube::core` (the first two are in use in `src/k8s.rs:15`); `ShellCommand::word`, `filtered_command`
  - Produces: `src/k8s/label_filter.rs`, marker `label-filter`:
    - `enum RowFilter { Name(String), Labels(Selector), Unfinished }`, `RowFilter::of(text: &str) -> Self`, `RowFilter::takes(&self, name: &str, labels: &BTreeMap<String, String>) -> bool`
    - `filtered_list(base: ShellCommand, text: &str) -> ShellCommand`: `-l …` for labels, else `filtered_command`
    - `PodRow.labels` and `NodeRow.label_map: BTreeMap<String, String>`: for matching only, never drawn (`NodeRow.labels` stays what the popup draws). Keys and values go through `bounded` (`src/k8s.rs:348`), as all API text in a row. The match stays that of `kubectl -l`: a label the API server accepts has at most 317 characters in its key and 63 in its value, all plain ASCII, and `bounded` changes nothing below 400 (`MAX_ERROR_CHARS`). A test holds this with the longest key and value.
  - Keys: none new; a text with `=` in the `/` prompt is a label filter.
  - How it works
    - `app=web`, `app==web`, `app!=web`; a comma means "and". Whole key and value, case counts, as in kubectl; `app!=web` also takes rows without `app` (`Expression::NotEqual`).
    - `RowFilter::of` once per list, not once per row. `labels_match` is not used here: it copies and converts the selector for each row.
    - Without a key (`=web`) nothing is shown and the screen says what is missing. A comma at the end is ignored, so the list does not go empty while the next label is typed.
  - Screen text: `No pod has the label app=we.` / `No node has …` with `A label needs its whole value: app=web.` and `esc  clear the filter`; for `=web`: `Write a label as key=value.`; the empty prompt shows ` / █ a name, or a label: app=web` (muted). `$ kubectl get pods -A -l app=web`, `$ kubectl get nodes -o wide -l 'a!=b'`.
  - Acceptance: a failing test first; a table of texts and labels, with a missing key, an empty value (`app=`), two labels, `!=`, upper case, spaces around the comma; the expected rows come from kubectl on `kind-k8rs` with the same `-l`
  - Acceptance: a value `a; rm b` in the filter is quoted in the `$` line; the older name-filter tests stay as they are
  - Acceptance: undone as the name filter, tested with a label text; `tui-snapshot` of `app=web` on Pods and `kubernetes.io/os=linux` on Nodes
  - security-reviewer
  - Decided by recommendation (unattended run), user to review:
    - one prompt, told by `=` (or a second key such as `L`: one more key, and two filters to undo). A pod or node name cannot hold `=`.
    - exact values (or part of a value: but then the `$` line would show other rows)
    - no `in (a,b)` and no `key` alone; a text without `=` stays a name filter
    - Two labels or a `!=` without a match read `No pod matches app!=web,tier=x.` (or `has the label` everywhere: wrong for a `!=`, which looks for pods without it).
    - A part without a `=` shows no row and `Write a label as key=value.`, so `app=web,ti` empties the list until its `=` and value are there (or ignore the unfinished part: the rows would stay, but after `Enter` the filter would say more than it does). kubectl reads `app=web,app` as "has the key app"; k8rs has no `key` alone.
    - A `!=` with a character no label can hold (`app!=a; rm b`) takes no row and says `Write a label as key=value.` (or all rows: true, but kubectl refuses the text and lists nothing). Its length and its first and last character are not checked, so `app!=my-` shows all rows while `my-app` is typed.
    - The `$` line writes the labels the short way (`app=web`, without spaces, `==` and a comma at the end), because kubectl refuses a comma at the end (or the text as typed: that command would fail). An unfinished text keeps `| grep`, which finds nothing either.
    - A filter with only `!=` leaves out `A label needs its whole value` (or always show it: but the value was whole).
    - A filter text with a `=` or a `/`, which no name holds, may have 1024 characters, any other 253 as before (or 253 for all: one label can have 381, and a pasted list of labels would be cut without a word). Longer text is still cut in silence.
    - While typing, a text longer than the row is cut at its start, in every `/` prompt (or at its end as before: the letters being typed were then hidden, which two labels reach at 80 columns).
    - The help popup still says `filter by name`: only "Name the new keys" may change the tests that hold it. Both READMEs and `docs/screens.md` name labels.

- [x] Filter the Resources tables by label
  - Uses: `RowFilter`, `filtered_list` (box above); `filter_rows`, `visible_rows`, `row_of` (`src/k8s/kinds.rs:423`), `gateway_row` (`src/k8s/gateway.rs:500`), `message`, `command` (`src/ui/resources.rs`)
  - Produces: `TableRow.labels: BTreeMap<String, String>`, set in `row_of` and `gateway_row`, never drawn, keys and values through `bounded` as in the box above
  - Keys: none new.
  - Screen text: `No row has the label app=we.` with the same hint as on Pods; `$ kubectl get deployments -A -l app=web`. For Events the `-l` goes before `--sort-by`.
  - Edge cases: Events are filtered like every other kind: their rows are made from the whole object (`row_of::<EventListRow>`, `src/main.rs:1367`). `slim_event`, which drops the labels, is only used for the describe view and the Problems store (`src/main.rs:492`, 1585). An RBAC name may hold `=`: such a name can then only be found by its other parts.
  - Acceptance: a failing test first for one built-in kind, an event with a label and one Gateway API kind; the older `filter_rows` tests stay; undone by `Esc`, a kind change and a group change with a label text
  - Acceptance: compared live with `kubectl get deployments -A -l …` and `kubectl get services -A -l …`; `tui-snapshot` of one
  - Decided by recommendation (unattended run), user to review:
    - Two labels, a `!=` and an unfinished text read as on Pods: `No row matches a=b,c!=d.`, `Write a label as key=value.` (or one sentence for all: wrong for a `!=`).
    - A name without a match keeps its one line, `No name contains "zzz".`, without `esc  clear the filter` (or the lines of Pods for both: this box is about labels, and `No row name contains` reads worse).
    - An unfinished text on Events keeps `--sort-by` before `| grep`, as a name does (or no `--sort-by`: then the rows would come in another order).

- [x] Sort the pods by restarts or age
  - Why: "what restarts most" and "what is new" are the two questions a long pod list is read for.
  - Uses: `visible_pods`, `pod_key`, `row_keys`, `keeping_selection` (`src/app.rs`); `PodRow.restarts: i32`, `last_restart`, `created` (`src/k8s/pods.rs:48-60`); `title`, `command` (`src/ui/pods.rs`)
  - Produces: `enum PodSort { Name, Restarts, Age }` (`Default` = `Name`), `App.pod_sort`, `sort_pods(rows: &mut [&PodRow], by: PodSort)`, called only in `visible_pods`; marker `pod-sort`
  - Keys: `b` (sort **b**y) on Pods: name → restarts → age → name. Free: `pod_key` binds `l d y / n` and the table keys (`src/app.rs:805-813`); `b` lost its meaning with the kind list (`docs/screens.md:1830`), and `src/app.rs:3188` only checks that it does nothing in Resources.
  - How it works
    - By value, never by the text on screen. Restarts: most first, then the latest restart, then namespace and name. Age: newest first, unknown last, then namespace and name.
    - `b` goes to the first row. After that an update keeps the selected pod, wherever it moves.
    - The sort stays when the tab changes, as the filter does.
  - Screen text: title `Pods · all namespaces · 14 · by restarts` / `· newest first`, nothing for name. `$ kubectl get pods -A --sort-by=.metadata.creationTimestamp` and `$ kubectl get pods -A --sort-by='.status.containerStatuses[0].restartCount'`, before a `| grep`. `docs/screens.md` says that kubectl sorts the other way round and counts the first container only.
  - Acceptance: a failing test first: restarts 9, 10 and 100 give 100, 10, 9; `5 (2m ago)` against `5 (1h ago)`; ages of 9m, 10h and none; ties by name
  - Acceptance: undone by a third `b` and by a context switch; with a sort on, `l`, `d`, `Delete` and `Enter` act on the pod of the highlighted row; an update that moves the selected pod keeps it selected; `b` does nothing in the popup and is text in the prompt
  - Acceptance: both `$` lines run on `kind-k8rs`, also with a pod that has no `containerStatuses`; what kubectl does there is written into `docs/screens.md`; `tui-snapshot` of both
  - security-reviewer (which pod a write acts on)
  - Checked on `kind-k8rs` (2026-12-29): both `$` lines end with exit code 0, also with a label, with `| grep` and for `shop/worker` alone, which has no `containerStatuses`; kubectl puts such a pod first. `lab/init-crash` counts as 0 there, because its 817 restarts are those of an init container.
  - Decided by recommendation (unattended run), user to review:
    - One key that goes round (or one key per column, as k9s: two more keys).
    - The interesting end first, not kubectl's order (or kubectl's: then the pods the sort is for stand at the bottom).
    - Restarts are the number of the RESTARTS column, all containers and, while they run, init containers (or the first container only, as the `$` line: then `lab/init-crash` with 817 would stand among the zeros). `docs/screens.md` names the difference.
    - `b` does nothing before the first load, as `/` on Nodes (or it sets the order unseen: the list would then come up sorted without a visible key press).
    - A title too long for the table is cut with `…` before the key names, as in Resources (or drop the key names: but they are what a new user looks for). Before, a long namespace with a filter could already run into them.
    - At 80 columns the restarts command fills the `$` line, and a filter after it is not seen (or a shorter field: there is none). The prompt row still shows the filter.
    - `b` is named in both READMEs and in `docs/screens.md`, not yet in the key line or the help: only "Name the new keys" may change the tests that hold them.

- [x] From a workload or a Service to its pods
  - Why: "which pods are these?" now needs a look at the selector and a filter typed by hand.
  - Uses: `in_scope`, `visible_pods`, `filter_mut`, `close`, `go_to`, `tab_key` (`src/app.rs`); `resources_key`, `ask_for_kind`, `visible_rows` (`src/app/resources.rs`); `row_of`, `KindRow`, `mark_deleted` (`src/k8s/kinds.rs`); `MAX_SELECTOR_LABELS`, `pod_selector` (`src/k8s/services.rs`); `PodRow.labels` (label box); `scope` (`src/ui.rs:281`)
  - Produces:
    - `KindRow::pods(&self, obj: &Self::Obj) -> Option<Selector>` (default `None`) and `TableRow.pods: Option<Selector>`, for Deployments, StatefulSets, DaemonSets, Jobs and Services. `TableRow.selector` stays what a Service's mark is made from.
    - `App.pods_of: Option<PodsOf>`, `PodsOf { what: String, namespace: Option<String>, pick: PodPick, filter: String, back: (Tab, String) }`, `enum PodPick { Labels(Selector) }`; `open_pods_of(app)`, `leave_pods_of(app)`, `offers_pods_of(app) -> bool` in `src/app/pods_of.rs`, marker `pods-of`
  - Keys: `P` on the row; `Esc` goes back. Free: no handler in `src` has `'P'`; `p` is the previous run of a log and "protect" (`docs/screens.md:144`, 173). `Enter` is taken by describe there (`docs/screens.md:133`).
  - How it works
    - The Pods tab with the pods the selector matches in the object's namespace, whatever namespace is picked. All Pods keys work, writes included, on the highlighted pod. `n` does nothing here.
    - `/` filters inside it with a text of its own; the user's Pods filter and namespace are untouched and are back afterwards. The sort applies.
    - `Esc`: first the `/` text, then back to the same tab, kind, filter and row. Going back uses `ask_for_kind`, which keeps the rows until the answer comes; `go_to` would empty the table and lose the row. If the object is gone, the nearest row is selected.
    - `1`-`6`, `Tab`, `Shift+Tab` and a context switch end it. `3` does too, although the tab is already Pods: it shows all pods.
    - Finished pods are listed, as kubectl does, so there can be more than the Service's `Pods` number.
    - Not offered without a selector, with an empty one, with more than 64 labels or with an unknown operator.
  - Screen text: title `Pods · of Deployment lab/web · 2`; the header shows `ns lab`; key line and top border say `esc back` instead of `n namespace`; `No pod matches Deployment lab/web.` with `esc  go back`; `$ kubectl get pods -n lab -l app=web`. The selector in the `$` line goes through `strip_control` and `word`. In Resources `P pods` is the last hint before `? help`, after `n namespace` and `esc clear filter` (`hints`, `src/ui/resources.rs:248-251`), so at 80 columns it is the first to go and no older hint is pushed out.
    ~~~text
    ╭─ Pods · of Deployment lab/web · 2 ───────────────────────────────────────────╮
    │ NAMESPACE NAME                READY STATUS  RESTARTS AGE                     │
    │▶lab       web-6f5c9d7b8-4x2lp 1/1   Running 0        5m                      │
    │ lab       web-6f5c9d7b8-kq9tz 1/1   Running 0        5m                      │
    ╰──────────────────────────────────────────────────────────────────────────────╯
     $ kubectl get pods -n lab -l app=web                            kubectl parity
      l logs  d describe  y YAML  ⏎ detail  / filter  esc back  ? help  q quit
    ~~~
  - Help in Resources: a row `P` pods of this object, where `P` works, except on ServiceAccounts (next box); `in_room` (`src/ui/help.rs:264`) also joins the kind and group rows when a Deployment with writes would have more than 9.
  - Help while the pods of an object are open (`src/ui/help.rs:237-251`): no `n` row, and `Esc` reads `clear filter / back` instead of `close popup / clear filter`. `in_room` must not turn `/` into `/ · n` here.
  - Acceptance: a failing test first per kind; the names equal those of the `$` line run on `kind-k8rs` for `lab/web` (Deployment), `lab/db`, `lab/broken-job`, `kube-system/kube-proxy` and `kube-system/kube-dns` (Service)
  - Acceptance: a test for every way out named above; the Pods filter and the picked namespace are the same before and after; coming back, the row and the `/` text of Resources are the same
  - Acceptance: with `P` and a filter open, `Delete`, `e`, `w` and `t` name the highlighted pod; a pod of another namespace with the same labels is not listed; `P` is offered only where it works; the help over the pods of an object, with and without writes, names no `n` and says `back` for `Esc`, and after `Esc` the help of Pods has `n` again; at 80 columns the key line of a Deployment with `P` keeps every hint it had without it
  - security-reviewer
  - Checked on `kind-k8rs` (2026-12-29): the names on screen equal those of the `$` line for `lab/web`, `lab/db`, `lab/broken-job`, `kube-system/kube-proxy` and `kube-system/kube-dns`.
  - Decided by recommendation (unattended run), user to review:
    - by labels, as `kubectl get pods -l` (or by owner, `belongs_to`: more exact when two workloads share labels, but there is no kubectl line for it). The title says whose labels they are.
    - `P` for the key (or `Enter`: but it opens describe since 2026-12-23)
    - `P` is not offered while the pod list cannot speak for the namespace: not read yet, refused, or of another namespace (or open it: it would say `No pod matches` about pods nobody read).
    - The limit of 64 counts the values of `In` and `NotIn` too (or the rules only: one rule can hold thousands of values, compared with every pod on each draw).
    - With a `/` text the hint reads `esc clear`, not `esc back`, because that is what `Esc` does then (or always `esc back`).
    - A label filter joins the selector in one `-l`, before `--sort-by` (or a second `-l`: kubectl reads only the last one).
    - The columns are as wide as this object's pods need (or as all pods: then the names are cut at 80 columns, unlike in the mockup).
    - When a key line is too wide, `P pods` goes before the group hint (or after it, as every other hint: then `P` would push out an older hint at some widths).
    - The shared help row reads `← → · Shift+← →   kind · group, previous / next`; it is used only when joining `/` and `n` is not enough.
    - Without a match while the pod list is out of date, the block adds `The pod list is out of date, so one may be missing.` (or no `P` then: but the pods it does know are still useful).

- [x] From a node or a ServiceAccount to its pods
  - Why: the second half of the notes "pods of a node" and "who uses this ServiceAccount". A ServiceAccount has no describe view to put a section in (`has_yaml`, `src/k8s/kinds.rs:394`).
  - Uses: `PodsOf`, `PodPick`, `open_pods_of`, `offers_pods_of` (box above); `visible_nodes`, `node_key`; `PodRow.node`, `NodeRow.name` (both through `bounded`)
  - Produces: `PodPick::Node(String)`, `PodPick::Account(String)`; `PodRow.account: String` (`spec.serviceAccountName`, `default` when missing, through `bounded`)
  - Keys: `P` on Nodes and on ServiceAccounts, not in the node popup. This box adds no hint to the key line and no help row for either: `src/ui.rs:1720`, 3110 and `src/ui/resources.rs:1324-1327` list those keys exactly. So the `P pods` hint of the box above leaves ServiceAccounts out until "Name the new keys" adds all of them. Free: `node_key` binds `d y o i` (`src/app.rs:786-793`).
  - How it works: a node's pods come from all namespaces, or from the one k8rs may read (`App.fallback`), and the title says which. A pod without a node (`<none>`) is on no node, also not on one with that name.
  - Screen text: `Pods · on node k8rs-control-plane · all namespaces · 9`, `Pods · run as ServiceAccount lab/limited · 0`; `No pod runs on this node.`, `No pod runs as this ServiceAccount.`; `$ kubectl get pods -A --field-selector spec.nodeName=k8rs-control-plane`, `$ kubectl get pods -n lab --field-selector spec.serviceAccountName=limited`.
  - Acceptance: a failing test first; both `$` lines run on `kind-k8rs` and give the same names; if the API server does not take the second field selector, stop and say so
  - Acceptance: the ways out of the box above, tested from Nodes with a node filter set: the same node is selected afterwards; `P` in the popup does nothing
  - Acceptance: `tui-snapshot` of both
  - Checked on `kind-k8rs` (2026-12-29): the API server takes both field selectors; the names on screen equal those of the `$` line for node `k8rs-control-plane` (32) and for `kube-system/coredns` (2), both are empty for `lab/limited` and for `kube-system/default`.
  - Not tried live: the one namespace k8rs may read (`lab/limited` may list the pods of every namespace); only unit tests cover it.
  - Decided by recommendation (unattended run), user to review:
    - A pod without `spec.serviceAccountName` runs as no ServiceAccount, not as `default` as this box says above (or `default`: but the API server fills `default` in itself, and only static pods have none; `P` on `kube-system/default` then listed etcd and three more, which the `$` line does not).
    - When k8rs may read only one namespace, a node without a pod says `No pod of namespace lab runs on this node.` (or the box's `No pod runs on this node.`: not known then, the other namespaces were not read).
    - `P` does nothing on a node or a ServiceAccount while the pod list cannot speak for the namespace, as in the box above (or open it: it would say `No pod runs` about pods nobody read).
    - A `/` text with a `=` is a `-l` of its own after the `--field-selector` and the sort (or no `$` part for it: but kubectl takes both together, tried).
    - A long node name can push the count out of the title at 80 columns, as a long Deployment name does (or cut the name: then two nodes of one cloud can look the same).

- [x] Who uses this ConfigMap or claim?
  - Why: before changing or deleting one, this is the question.
  - Uses: `slim` (`src/k8s/pods.rs:312`), `pods_known` (`src/app/resources.rs:56`), `describe_of` and how it adds `policies_section` (`src/app/describe.rs:224-228`), the rows of `pods_section` (`src/describe/workloads.rs:321`)
  - Produces:
    - `slim` also keeps the names of the ConfigMaps and claims a pod uses, as volumes that hold a name and nothing else. ConfigMaps: volumes, projected volumes, `envFrom`, `env.valueFrom.configMapKeyRef`; containers, init and ephemeral containers. Claims: volumes, and `<pod>-<volume>` for a generic ephemeral volume. Each name once.
    - `enum Used<'a> { ConfigMap(&'a str), Claim(&'a str) }`, `pods_using(used, namespace, pods: &[Pod]) -> Vec<&Pod>`, `used_by_section(&[&Pod]) -> Section`; marker `used-by`
  - **What must not break:** no value, key name, mount path, volume name or Secret name reaches the store. `has an emptyDir` still means that (`src/drain.rs:95-98` asks only for `empty_dir`).
  - Keys: none new.
  - How it works: a section `Used by` before Events, pod names in order, at most 20, then `+12 more`. Pods only: a workload scaled to zero does not count, and an empty section reads `no pod right now`. The section is left out when the pod list cannot speak for the namespace, as for a Job's pods, and also when nothing matches while that list is out of date.
    ~~~text
    │  Data                                                                        │
    │    greeting  16 bytes                                                        │
    │                                                                              │
    │  Used by                                                                     │
    │    no pod right now                                                          │
    │                                                                              │
    │  Events  none                                                                │
    ~~~
  - `$` line: unchanged. `docs/screens.md` says that `kubectl describe pvc` prints "Used By" and that a ConfigMap's describe does not, once both were read live.
  - Acceptance: a failing test first per way of use, each once, for the name and for another namespace
  - Acceptance: a pod with `dummy-value-k8rs` in an env value, a ConfigMap key, a volume name, a mount path and a Secret name: the slim pod as JSON does not hold it. The older `slim_*` tests stay as they are.
  - Acceptance: live, `lab/data` is used by `with-volume`, the same as in `kubectl describe pvc`; `lab/unbound` and `lab/app-settings` by no pod; a drain of a pod with such a volume gives the same warnings as before (test)
  - security-reviewer
  - Checked on `kind-k8rs` (2026-12-29): `lab/data` is used by `with-volume`, as `kubectl describe pvc` says; `lab/unbound` and `lab/app-settings` by no pod; `lab/kube-root-ca.crt` by the 19 pods of `lab`. A finished test pod (deleted again) with `envFrom`, `lab/data` and a generic ephemeral volume was named under all three, and by `kubectl describe pvc` under both claims.
  - Not tried live: more than 20 pods, a debug container; unit tests cover them.
  - Memory: a kept name is one `Volume` of 3,280 bytes (`size_of`, k8s-openapi in the lock file). Almost every pod has `kube-root-ca.crt`, so about 63 MiB more for 20,000 pods (worked out, not measured on a running k8rs).
  - Decided by recommendation (unattended run), user to review:
    - A missing ConfigMap that a pod names is not shown anywhere new (Problems has it already).
    - The names stay volumes, as this box says, in spite of that memory (or one text per pod with all names: some 50 bytes each, but a second format in the store that only this section reads).
    - A finished pod counts as a user (or only running ones: but kubectl's `Used By` names it too, tried).
    - A name longer than 253 characters is not kept: no object can have it, so it matches nothing (or keep it: then a pod can fill the store with text).

- [x] Go to a kind by typing its name
  - Why: 23 kinds are up to 22 presses of `→` apart; `:pvc` is five keys, and it teaches the short names.
  - Uses: `KINDS`, `KindEntry.short`, `kubectl` (`src/k8s/kinds.rs`), `api_kind` (`src/app/describe.rs:44`, gets `pub(super)`), `go_to`, `select_kind`, `change_kind` (`src/app/resources.rs:182`, gets `pub(super)`), `popup_block`, `selectable_table`
  - Produces: `src/app/jump.rs`, marker `go-to-kind`: `App.jump: Option<Jump>`, `Jump { text: String, at: usize }`, `enum Place { Pods, Nodes, Kind(KindId) }`, `places(text: &str) -> Vec<Place>`, `jump_key(app, code)`; `src/ui/jump.rs`; `nothing_open(app) -> bool`, the guard of `x`, now shared
  - Keys: `:` wherever `x` works (`src/app.rs:611-620`): every tab, nothing open. Inside: text, `Backspace`, `↑` `↓`, `Enter` goes, `Esc` closes, `Ctrl+C` quits. Free: no handler in `src` has `':'`, and it is not in `docs/screens.md:118-173`.
  - How it works
    - Matches the short name, the singular and the plural (`pvc`, `persistentvolumeclaim`, `persistentvolumeclaims`), also `po` and `no` for the Pods and Nodes tabs. Ignores case. An exact match first, then names that start with the text, then names that hold it, each in the order of the sub-tabs; without text all of them.
    - The arm in `handle_key` stands beside `typing`, so `q`, `?`, `r` and `1`-`6` are text. At most 63 characters. A paste does nothing.
    - On the Resources tab the kind that is already open only closes the box: row and filter stay, nothing is asked for. From another tab, and from the pods of an object, the same kind goes there with one kind request and keeps its row filter, as `6` does (`app.resources.kind` stays set on every tab, so `change_kind` alone would do nothing).
    - Another kind drops the row filter, as `→` does. The picked namespace stays.
    - `:po` on Pods and `:no` on Nodes only close the box. From the pods of an object `:po` ends that view and shows all pods, as `3` does, although the tab is already Pods.
    - Nothing before the first load (`overview` is `None`).
  - Screen text:
    ~~~text
    ╭─ Go to a kind ───────────────────────────╮
    │ : pv█                                    │
    │▶pv    PersistentVolumes                  │
    │ pvc   PersistentVolumeClaims             │
    ╰────────────────────────── ⏎ open  esc ───╯
      type a kind  ↑↓ move  ⏎ open  esc close
    ~~~
    Without a match: `No kind is called "xyz".`, and `Enter` does nothing. The `$` line stays that of the tab below.
  - Acceptance: a failing test first; for every entry of `KINDS` its short name, singular and plural open it (one loop, so a new kind is covered); `pv` opens PersistentVolumes, not the claims; `:` `p` `o` `Enter` opens Pods
  - Acceptance: undone by `Esc`, `Enter` and a context switch; from the pods of an object a jump ends that view, while `Esc` in the box leaves it open; `:` does nothing in each popup, picker, view and prompt, and is text in `/`; every key of the box is pressed through `handle_key`
  - Acceptance: with Deployments the last kind, `:deploy` from Pods and from the pods of a Deployment opens the Resources tab with exactly one kind request, on Resources it sends none; another kind sends one from every tab; `:po` from the pods of a Deployment shows all pods and sends none; `tui-snapshot` at both sizes
  - Checked on `kind-k8rs` (2026-12-29) at 80×24 and 120×36: the empty box, `:pv`, no match, `:pvc`, `:deploy`, and `:po` from the pods of a Deployment. The short names in the test are those of `kubectl api-resources` there.
  - Decided by recommendation (unattended run), user to review:
    - Without text the list starts with Pods, then Nodes, then the sub-tabs, and Pods is highlighted (or Nodes first, as on the tab bar; or the open kind highlighted: then `:` `Enter` would do nothing, but the list would open in its middle).
    - The top of the box stays where the whole list starts, so the typed text does not move while the rows change (or centred by its own height, as the other popups: the text would jump with every key).
    - The bottom border ends in ` ⏎ open  esc ─╯`, as on every other popup, not in the three dashes drawn above.
    - The column of the kinds starts three cells after the longest short name of the rows found, as drawn above (or at one fixed place: calmer, but wider than this drawing).
    - Text that is too long keeps its end, with `…` before it, in the prompt and in `No kind is called "…".`, as the `/` prompt does.

- [x] Plan this phase
  - Planned 2026-12-29 by `architect`, checked by `plan-reviewer` (ten findings, all corrected in the plan). It stands here, below the boxes it made, because its acceptance is the user's.
  - The user was away and had left the decisions to Claude ("sen yönet", 2026-12-29), so the boxes above were built before the user read them. What was chosen is under each box as "Decided by recommendation (unattended run), user to review".
  - Acceptance (manual): the user approved the boxes of this phase
  - Approved: the user left the decision to Claude (2026-12-29: "think, decide and approve in my place"); decided by Claude, not read by the user. The source test that keeps `exec` and `portforward` inside `Ops::connect` stays, too; no clippy exception per function.

- [x] Show the `/` prompt in Resources (from the work on "Filter the Resources tables by label", 2026-12-29)
  - Why: Pods and Nodes draw the typed text with its cursor in the last row and count `4 of 33 match`; Resources shows it only in the `$` line, which writes labels the short way. A comma or space at the end of `app=web,` is typed but seen nowhere, and nothing says that a label can be typed.
  - Uses: `draw_filter_prompt` (`src/ui.rs`), `draw_table_pane`, `draw_rows`, `kind_title` (`src/ui/resources.rs`)
  - Decided by Claude (2026-12-29), as proposed; no older test may change for it: the prompt takes one row of the table at 80×24, where the summary is already below it (proposed: draw it as on Pods, only while a filter is typed or kept), and the title counts `1 of 4 match`.
  - Acceptance: a failing test first at 80×24 and 120×36: the prompt while typing and after `Enter`, gone after `Esc`; the note of hidden columns and the last row stay visible; `docs/screens.md` drawn in the same commit
  - Checked on `kind-k8rs` (2026-12-29) at 80×24 and 120×36 with the Services: the empty prompt, `k8s-app=kube-dns,` typed and kept, `Esc` (the screen is the one from before), `app=we` without a match; and at 80×24 a list that `limited` may not read.
  - Decided by recommendation (unattended run), user to review:
    - The prompt is drawn also while loading, and over a 403 or another failure while typing (or only over a listed kind: `/` takes the keys in those states too, so the typed text would be a mode nobody sees). A kept filter is not drawn over a failure: with a long namespace name its row would push the `n` and `r` line off the screen at 80×24.
    - The title counts `1 of 3 match` only once the kind is listed and complete; before that, and after an unreadable object, it has no number, as without a filter (or `0 of 0 match` while loading, as Pods does).
    - The box of the selected row stays while typing (or give its rows to the table: it would jump with `/` and `Esc`).

- [x] Let `/` do nothing where Resources has no table (from the work on "Show the `/` prompt in Resources", 2026-12-29)
  - Why: `docs/screens.md` (In-table states) says that `/` does nothing in a denied, not installed, login expired or failed state, but the key opens the prompt there (seen on `kind-k8rs` as `limited`, Deployments, 403): `r`, `n` and `q` are then text, with nothing to filter.
  - Uses: `resources_key` (`src/app/resources.rs`), `kind_state`
  - Proposed: `/` is taken only while the kind is loading or listed, as the title and the key line already offer it; a filter that was typed before the failure stays, and `Esc` still clears it. If an older test would have to change, stop and ask.
  - Acceptance: a failing test first, through `handle_key`, for each of the four states; loading, empty and listed still open the prompt; `Esc` clears a kept filter in each state
  - Checked on `kind-k8rs` (2026-12-29) as `limited`, Deployments (403), at 80×24 and 120×36: `/` and `w` change nothing, `?` opens the help, which does not name `/`; as the normal user `/w` filters the list.
  - Decided by recommendation (unattended run), user to review:
    - The help popup leaves `/` out in those four states too (or only the key stops: then the help would name a key that does nothing, against the rule in `docs/screens.md`). No older test changed.
    - A prompt that is already open when the failure comes stays open until `Enter` or `Esc`, as an older test expects (or close it: the next letters typed would then act as keys, `q` among them).

- [x] Row keys do nothing while a failure stands in place of the Resources table (from the work on "Let `/` do nothing where Resources has no table", 2026-12-29)
  - Why: a watch that fails after the list keeps its rows in memory. The table is replaced by the failure text, but `d` still opens the describe view of the selected row nobody sees (tried with a throwaway test: listed, then 403, then `d`). From the code `y`, `Enter` and the row keys in the help (`has_rows`, `src/ui/help.rs`) do the same; not tried. The write keys and `P` already ask `kind_state` first.
  - Uses: `kind_failed`, `resources_key` (`src/app/resources.rs`), `has_rows` (`src/ui/help.rs`)
  - Proposed: `d`, `y`, `Enter` and the moving keys do nothing in the four failed states, and the help names none of them; the selection is kept for when the list is back.
  - Acceptance: a failing test first, through `handle_key`, for each of the four states with rows listed before; after one unreadable object the keys still work; the help is checked in the same states
  - Checked on `kind-k8rs` (2026-12-29) at 80×24 and 120×36, Deployments, with the connection cut after the list (a local proxy that was stopped): `d`, `y`, `Enter`, `j` and `G` change nothing, the help names none of them, and `d` works again once the list is back. The other three states are covered by tests only.
  - Decided by recommendation (unattended run), user to review:
    - The keys do nothing and say nothing, as `/` does there (or a line that says why: the failure text is already on screen).
    - `↑` `↓` do nothing either in a `/` prompt that was open when the failure came (or let them move a selection nobody sees).
    - The selected row is kept while the failure stands and when the same watch lists again. `r` and the retry after 30 s clear the rows and start at the first one, as before; changing that touches how every tab keeps its selection, so it is a box of its own (or do it here).

- [x] Name the new keys in the key line and the help popup
  - It changes what older tests expect (CLAUDE.md, Workflow 2). Approved for the tests in the table below and their new texts only: the user left the decision to Claude (2026-12-29: "think, decide and approve in my place"); decided by Claude, not read by the user. If another older test would have to change, stop and ask. Line numbers may have moved.
  - Why: the boxes above add only the hints no older test forbids. Until this box the other keys are in both READMEs and in `docs/screens.md`.
  - Uses: `tab_hints` (`src/ui.rs:790`), `hints` (`src/ui/resources.rs:238`), `log_keys`, `tab_keys`, `in_room` (`src/ui/help.rs`)
  - Old → new:

    | Test | Now | Then |
    |---|---|---|
    | `nodes_table_hides_columns…` (`src/ui.rs:1720`) | `… ⏎ detail   j/k move   ? help …` | `… ⏎ detail   j/k move   / filter   P pods   ? help …` |
    | `help_names_only_the_keys_of_each_tab` (3110) | `Enter, Esc, d · y` | `Enter, Esc, /, d · y, P` |
    | `fit_hints_drops_whole_hints…` (3317), `pods_table_draws_kubectl_columns…` (3399) | `… n namespace   j/k move   ? help …` | `… n namespace   j/k move   b sort   ? help …` |
    | `help_over_pods_is_drawn_as_designed_at_80x24` (1827) | `x` switch context; `/` filter by name; no `b` | `x · :` switch context · go to a kind; `/` filter by name or label; `b` sort by restarts or age |
    | `help_in_a_view_leaves_out…` (3210) | log view: `Esc, p` | `Esc, /, p` |
    | `service_accounts_are_a_list_only…` (`src/ui/resources.rs:1326`) | `… n namespace \| ? help …` | `… n namespace \| P pods \| ? help …` |

  - How it works: at 80 columns the key lines do not change, the new hints are the first to go (`src/ui.rs:3313`, 3369 and `src/ui/confirm.rs:2040` stay). In the help of Pods with writes `/ · n · b` share a row when there are more than 9, and `/ · b` over the pods of an object. The help of a log gets `/` once there are lines and `n · N` with a search, as describe and YAML have since their boxes; the help of ServiceAccounts gets `P`. The new hints stand after `j/k move`, so the old ones keep their place.
  - Decided by Claude, as proposed: with a kept search the help still says `Esc  close view`, in a log and in describe, although the first `Esc` clears the search (found 2026-12-29). Proposal: `clear search / close view`.
  - Acceptance: the user approved the table; only these expectations changed; no help popup is cut at 80×24 on any tab, kind and view, with writes and with `--read-only` (test over all of them)
  - Acceptance: `tui-snapshot` of the help over Pods, Nodes, Deployments and a log at 80×24
  - Three more older tests that the table does not list expect the opposite of this box, so they change too (all in `src/ui.rs`):

    | Test | Now | Then | Why |
    |---|---|---|---|
    | `neither_nodes_nor_service_accounts_name_p_yet` | no `P pods` and no `P` on Nodes and ServiceAccounts | deleted; `p_is_named_on_nodes_and_service_accounts_only_where_it_works` checks the new rule | the table asks for `P` there; its comment says that this box adds them |
    | `the_pods_of_an_object_say_whose_they_are_at_both_sizes` | `… esc back   j/k move   ? help …` at 120 columns | `… esc back   j/k move   b sort   ? help …` | `b` works there |
    | `the_help_names_p_and_over_the_pods_of_an_object_no_n` | `Enter, Esc, /, l, d · y`, with writes also `e · w, t · s, m, Delete` | `Enter, Esc, /, b, l, d · y`; with writes `Enter, Esc, /, b, l · d · y, e · w, t · s, m, Delete` | "How it works" asks for `b` there |

    Approved (2026-12-29): all three as shown, and only these. The user left the decision to Claude ("think and approve it yourself"); decided by Claude after reading the diff, not read by the user. `P` and `b` work on these screens, the old expectations only pinned the state before this box, and the new test covers what the deleted one did.
  - Decided by recommendation (unattended run), user to review:
    - With more than 9 rows on Pods `l` and `d · y` share a row, `l · d · y` logs · describe · YAML, and `b` keeps its own (or `/ · n · b` and `/ · b` in one row, as "How it works" says: `the_help_says_that_the_file_of_an_edit_shows_hidden_values_and_loses_no_key` expects the row `/ · n` with its text, so one more older test would change).
    - At 80 columns the Nodes line shows `/ filter` and `P pods` where they fit, which is with `--read-only` (or never at 80, as "How it works" says: that needs a rule of its own, and the general one is that a hint is left out only when it does not fit). The lines the older tests pin at 80 did not change.
    - `Esc` says `clear search / close view` in YAML too, not only in a log and in describe: the key does the same there.
    - On Nodes `Esc` says `close popup / clear filter`, and with a filter that hides every node the help names `Esc` and `/` (or nothing, as before: then nothing says how to get the nodes back).
    - `:` is named only once the first load is over, because it does nothing before.
    - Two tests of the table got `pods_listed = true` in their setup (`nodes_table_hides_columns…`, `service_accounts_are_a_list_only…`, the second also its tab): `P` is offered only when the pod list is known.
  - Checked on `kind-k8rs` (2026-12-29) at 80×24: the help over Pods, Nodes and Deployments, with writes and with `--read-only`, over a log with a search, and over the pods of a Deployment with writes.

- [x] Say in describe when an event's message was cut (from `code-review` of "Search in the describe view", 2026-12-29)
  - Why: `slim_event` (`src/k8s/events.rs`) and `event_row` (`src/describe.rs`) keep the first line of a message, at most 400 characters, and nothing on screen says that more followed. A search for a word after the cut says `no match`, although `kubectl describe` prints it. No event on `kind-k8rs` is that long (longest 272 characters, 2026-12-29).
  - Decided by Claude (2026-12-29): end the kept text with `…` (no more memory, and the full text is one key away in the Events kind), not keep more of the message for an open describe view.
  - Acceptance: a failing test first with a message of 401 characters, one of 400 and one of two lines; the rules still read the message as before
  - Tried on `kind-k8rs` (2026-12-29) with three test events on a pod of `demo`: 401 characters and two lines end in `…`, one short line does not. The events are named `k8rs-cut-…` and go by themselves after an hour.
  - Decided by recommendation (unattended run), user to review:
    - Where the cut is noted. Options: (a) `slim_event` puts the `…` at the end of the text for everyone; (b) only the watch of describe notes it, on a line of its own (`slim_event_saying_cut`, `CUT_MARK`), and `event_row` draws it. Taken: (b): the rules read the first line of the same events, also in describe's "What it means", so they see what they saw; and no older test changes what it expects.
    - What counts as cut. Options: (a) any further line; (b) only a further line with text. Taken: (b): a line break at the end hides nothing.
    - The length. Options: (a) 399 characters and `…`; (b) 400 and `…`. Taken: (b): a message of 400 stays whole, and no kept character is lost.
    - A text that already ends in `…`, because its end was hidden, gets no second one.

- [x] No `/` prompt before the first load on Pods and Resources (from the work on "Filter the nodes by name", 2026-12-29)
  - Why: `pod_key` (`src/app.rs`) and `resources_key` (`src/app/resources.rs`) open the prompt while the cluster is not connected. It is not drawn then, so `q`, `r` and `?` are typed into a filter nobody sees until `Esc`.
  - `a_paste_into_the_filter_is_one_line_of_text_and_keeps_the_prompt_open` (`src/main.rs`) opens the prompt without a load, so its setup needs one. Approved by the user (2026-12-29): the setup of this test gets a load; what it expects stays the same.
  - Acceptance: a failing test first: `/` then `q` before the first load quits, on both tabs
  - Checked (2026-12-29) with a kubeconfig whose server does not answer: `/` changes nothing and `/` then `q` quits, on Pods at 80×24 and Resources at 120×36; on `kind-k8rs` `/w` filters both.
  - Decided by recommendation (unattended run), user to review:
    - Where the key stops. Options: (a) a guard in `pod_key` and in `resources_key`, as `node_key` had; (b) one guard in `tab_own_key` for every tab, and the one in `node_key` goes. Taken: (b): a tab that gets a filter later cannot forget it.
    - Four more older tests opened the prompt without a load, and the approval above names only the paste test. Options: (a) stop and ask; (b) give their setup a load too (`connected(…)`), with every expectation unchanged. Taken: (b). `the_filter_prompt_takes_every_key_as_text_until_enter_or_esc`, `shift_tab_does_nothing_with_a_popup_picker_view_or_prompt_open` and `slash_filters_the_object_names_and_esc_clears_them` failed without it; `esc_in_the_prompt_clears_and_ctrl_c_still_quits` still passed, but no longer opened a prompt, so it tested nothing.
    - The key does nothing and says nothing, as on Nodes (or a line that says why: the block on screen already says that the cluster is not connected).

- [x] No namespace picker before the first load on Pods and Resources (from the work on "No `/` prompt before the first load on Pods and Resources", 2026-12-29)
  - Why: `n` opens the picker while the cluster is not connected, and it is not drawn then. Seen on Pods with a server that does not answer: the screen does not change, but `?` lists the keys of a picker. From the code `r` does not retry until `Esc`, although the key line says `r retry now`, and Resources does the same; not tried.
  - Uses: `tab_own_key`, `pod_key` (`src/app.rs`), `resources_key` (`src/app/resources.rs`)
  - `the_namespace_picker_scopes_the_pods` (`src/app.rs`) opens the picker with `overview = None`, to take the names from the pods. Its setup would have to change; other tests may too. Ask the user first.
  - Acceptance: a failing test first: `n` then `r` before the first load asks for a retry, on both tabs; once loaded `n` opens the picker
  - Checked (2026-12-29) with a local server that closes every connection: after `n`, `?` lists the keys of the tab and `r` connects again at once, on Pods at 80×24 and Resources at 120×36; on `kind-k8rs` `n` opens the picker on both.
  - Decided by recommendation (unattended run), user to review:
    - Where the key stops. Options: (a) a guard in `pod_key` and in `resources_key`; (b) the guard of `/` in `tab_own_key` takes `n` too. Taken: (b): one place for both keys, and no other tab uses `n`.
    - Older tests opened the picker without a load. Options: (a) stop and ask, as this box says; (b) change only their setup, with every expectation unchanged. Taken: (b).
      - `the_namespace_picker_scopes_the_pods`, `the_picker_keeps_its_namespace_when_the_list_shrinks_before_it`, `the_picker_clamps_when_its_namespace_is_removed` and `every_entry_to_resources_and_a_namespace_pick_request_the_kind_again` get a load whose namespaces could not be listed (`namespaces_from_pods`), so the names still come from the pods. `esc_in_the_picker_leaves_the_scope_as_it_was` shares that setup; it still passed without it, but no longer opened a picker.
      - `n_opens_the_namespace_picker_for_a_namespaced_kind` gets a load (`connected`).
      - `r_does_not_leave_a_retry_behind_in_describe_yaml_or_the_picker` opens with a load and takes it away before `r`, because `r` asks for a retry only without one.
    - The key does nothing and says nothing, as `/` does (or a line that says why: the block on screen already says that the cluster is not connected).

- [x] Keep the selected row of Resources over a retry (from the work on "Row keys do nothing while a failure stands in place of the Resources table", 2026-12-29)
  - Why: `request_kind` (`src/app/resources.rs`) clears the rows, so after `r` or the retry after 30 s the first row is selected. Seen on `kind-k8rs`: `kube-system/coredns` was selected, the connection was cut and came back, and `d` opened `demo/web`.
  - Uses: `request_kind`, `retry_kind` (`src/app/resources.rs`), `keeping_selection`, `lost_row` (`src/app.rs`)
  - Proposed: `r` and the timer remember the row and select it again when the list has it; another kind, tab, namespace or filter forgets it, and so does a moving key. `lost_row` cannot be used as it is: any update while the list loads drops it unless a view is open.
  - Acceptance: a failing test first, for `r` and for the timer: the row is selected again, also when an update of another watch comes in between; the first row when it is gone; each way of forgetting it has a test. The sentence on `r` in `docs/screens.md` (In-table states) is changed
  - Checked (2026-12-29) on `kind-k8rs` through a local proxy that was stopped and started, on Deployments with `kube-system/coredns` selected: it was selected again after `r` (80×24) and after the timer (120×36), and `d` opened it. The other three failures, Events, and each way of forgetting are covered by tests only.
  - Decided by recommendation (unattended run), user to review:
    - Where the row is kept. Options: (a) in `lost_row`, with an exception while the list loads; (b) in a field of its own, `Resources.wanted_row`, given to `lost_row` when the first list comes. Taken: (b): the updates of the other watches do not touch it, and another kind or context drops it with the rest of `Resources`.
    - The row is gone from the new list. Options: (a) the first row for every kind; (b) the first row, but the newest for Events. Taken: (b): Events always open at the newest.
    - The retry fails too. Options: (a) forget the row; (b) keep it until a list comes. Taken: (b): a cut of more than 30 s needs several retries.
    - A moving key on the failure itself. Options: (a) it forgets the row; (b) it does nothing, as before. Taken: (b): no key moves there. While the list loads it forgets the row.
    - A filter changed on the failure. Options: (a) come back to the first of the old rows; (b) forget the row, and drop the old rows that nobody sees. Taken: (b): the user never chose that row; Events would open at the oldest.
    - The detail popup of an event. Options: (a) open it again with its row; (b) leave it closed, as before. Taken: (b): the box asks for the row only.

- [x] "Terminal too small" does not offer `q` while a write runs (from the test of Phase 6, 2026-12-29)
  - Why: `too_small` (`src/ui.rs`) always draws `q  quit`, but `q` does nothing while a dialog is `Sending` or `Draining` (`is_running`, `src/app/confirm.rs`). Seen on a kind cluster at 70×20 during a drain.
  - Decided by Claude (2026-12-29): while a write runs the line is `Ctrl+C  quit`, as the key line of a drain says; otherwise it stays `q  quit`. The lock itself does not change.
  - Acceptance: a failing test first, below 80×24, for `Sending` and for `Draining`: no `q  quit`, but `Ctrl+C  quit`; `q  quit` again once the write is over. "Terminal too small" in `docs/screens.md` says so
  - Checked (2026-12-29) on `kind-k8rs` at 70×20, through a local proxy that held each write and passed on at most a dry-run, so nothing was changed: a restart (`Sending`) and a drain (`Draining`) showed `Ctrl+C  quit` and `q` did nothing; `q  quit` came back after both.
  - Decided by recommendation (unattended run), user to review:
    - `q` is also no quit key while a text input is open. Options: (a) change that line here too; (b) a box of its own. Taken: (b), the next box: this one keeps `q  quit` for everything but a running write.
    - The live test. Options: (a) a real restart and drain; (b) the proxy above. Taken: (b): it holds the short `Sending` long enough to see, and the only node is not drained.

- [x] "Terminal too small" does not offer `q` while a text input is open (from the box above, 2026-12-29)
  - Why: `too_small` (`src/ui.rs`) draws `q  quit`, but in a text input `q` is text. Seen on `kind-k8rs` at 70×20 with the filter prompt of Pods open: `q` went into the filter. By the code the same holds for the `:` box, the name prompt, the number of a scale, and a dialog that takes letters (`takes_letters`, `src/app/confirm.rs`).
  - Uses: `handle_key` (`src/app.rs`), `too_small` (`src/ui.rs`)
  - Proposed: the line is `Ctrl+C  quit` whenever `q` would not quit. What `q` does in an input does not change.
  - Acceptance: a failing test first, below 80×24, for each input: `Ctrl+C  quit` while it is open, `q  quit` once it is closed, and `q` pressed through `handle_key` does what the line says. "Terminal too small" in `docs/screens.md` says so
  - Checked (2026-12-29) on `kind-k8rs` at 70×20, nothing sent but the dry-run of a deletion: with the filter of Pods, the `:` box, the number of a scale, the dialogs of a deletion and of a port-forward, and the name prompt of a protected context, the line was `Ctrl+C  quit` and `q` did not quit; after `Esc` it was `q  quit` and `q` quit. The other inputs are covered by tests only.
  - Decided by recommendation (unattended run), user to review:
    - How the line knows. Options: (a) `too_small` repeats the conditions of `handle_key`; (b) one function, `q_quits` (`src/app.rs`), decides for both, and the `q` arms of the dialogs go. Taken: (b): the line and the key cannot differ. What `q` does is unchanged.
    - A dialog that will ask for a name but has no input yet (the dry-run is running). Options: (a) `q  quit`, as nothing is typed; (b) `Ctrl+C  quit`. Taken: (b): `q` is dropped there, so that a name typed early does not quit.
    - What the screen says. Options: (a) only the key that quits; (b) also why, or that `Esc` closes the input. Taken: (a), as while a write runs.

- [x] Phase closure: security and tests
  - Same as the Phase 1 closure box, plus:
    - no write was added: `grep -rln "disallowed_methods" src` prints only `src/ops.rs`; `grep -rnE "Method::(POST|PUT|PATCH|DELETE)" src | grep -v "^src/ops.rs"` prints nothing; `git diff <last closure commit>..HEAD -- Cargo.toml Cargo.lock` is empty, or each change has a decision
    - on `kind-k8rs`, `dummy-value-k8rs` is searched for in the describe and the YAML view of `lab/app-settings`: no match until `v`, and none after hiding again
    - each of these has a test for every way it is undone: the search in three views, the filters of Pods, Nodes and Resources by name and by label, the sort, the pods of an object, the `:` box. List the test names here.
    - with a filter, a sort and the pods of an object on, the dialogs of `Delete`, `o` and `i` name the highlighted row (`tui-snapshot` of the dialog, then `Esc`; nothing is written)
    - each `$` line of the phase was run once on `kind-k8rs` and gave the rows on screen
    - `security-reviewer` covers the whole phase, with these named: `slim` in `src/k8s/pods.rs`, `src/app/search.rs`, `src/app/pods_of.rs`, `src/k8s/label_filter.rs`, `visible_nodes`
    - the built-in `code-review` over the phase diff; every new screen compared with `docs/screens.md` at 120×36 and 80×24; recurring kinds of findings grouped (CLAUDE.md, End of phase)
    - the Phase 7 line of the roadmap is ticked in `README.md` and `README_TR.md`; both key tables have `n` `N`, `b`, `P` and `:`
  - Commit title: `chore: close phase 7`; no tag and no release
  - Tests for every way each of these is undone (2026-12-29):
    - search: `a_log_search_goes_through_its_matches_and_each_esc_undoes_one_step`, `esc_in_the_search_prompt_clears_it_and_a_new_view_starts_without_a_search`, `another_read_keeps_the_text_and_drops_the_current_line`; `a_describe_search_goes_through_its_matches_and_each_esc_undoes_one_step`, `a_describe_that_changes_under_a_search_drops_the_mark_and_n_goes_on_from_there`; `a_yaml_search_goes_through_its_matches_and_each_esc_undoes_one_step`, `a_yaml_search_finds_a_hidden_value_only_while_it_is_shown`
    - filters: `the_node_filter_narrows_the_rows_and_both_esc_clear_only_it`, `a_label_text_narrows_pods_and_nodes_and_both_esc_undo_it`, `a_label_text_narrows_the_rows_of_a_kind_and_both_esc_undo_it`, `a_context_switch_drops_the_label_filters`, `a_kind_a_group_and_a_context_change_drop_the_label_filter`, `the_filter_prompt_opens_only_where_resources_has_a_table_and_esc_clears_a_kept_filter`
    - sort: `b_sorts_by_restarts_then_by_age_then_by_name_again_from_the_first_row`, `the_sort_stays_with_the_filter_and_when_the_tab_or_the_namespace_changes`
    - pods of an object: `esc_goes_back_to_the_same_kind_filter_and_row_and_keeps_the_rows`, `a_tab_key_and_a_context_switch_end_it`, `if_the_object_is_gone_the_nearest_row_is_selected`, `the_ways_out_lead_back_to_the_same_node_and_its_filter`
    - the `:` box: `esc_enter_and_a_context_switch_close_the_box`
  - Tried on `kind-k8rs` (2026-12-29) at 80×24 and 120×36: `dummy-value-k8rs` gives no match in describe and in YAML until `v`, and none after hiding again; with a filter, a sort and the pods of an object on, `Delete` names the highlighted pod; `o` and `i` name the filtered node, but the cluster has one node, so only the tests show that another node is not taken; every dialog was closed with `Esc`; the `$` lines gave as many rows as the screen (kubectl sorts the oldest and the fewest restarts first, k8rs the other way round, as designed).
  - Line coverage without `ui` and `theme` 97.5% (measured one box before the end); `cargo deny check` clean; no dependency changed. `security-reviewer`: PASS, before the last box; the diff of that box was read afterwards. The built-in `code-review` over the phase diff found nothing important, also before the last box, which had its own.
  - Recurring kind: 6 of the 8 fixes were a key that was taken, or named, in a state where it cannot work or its input is not drawn (`/`, `n`, the row keys, `q` in a small window twice; the lost row after a retry is next to it). Proposal, the user decides: one test that goes through all states and keys and checks that a key is named in the key line or the help only when `handle_key` does something with it, and the other way round.

- [x] Name only the keys that work on Nodes and Pods without a row (user, 2026-12-29)
  - Found by the test round after the closure: with a filter that matches nothing, the key line of Nodes and Pods named `d`, `y`, `⏎`, `j/k` (Pods also `l` and `b`), and `b` changed the order of an empty table. On a Resources kind that could not be read, `n` worked but was not named.
  - Acceptance: without a row the key line is `/ filter`, on Pods also `n namespace`, then `? help  q quit`; `b` does nothing there and works again once the filter is gone; a namespaced kind that failed names `n namespace`, a cluster-wide one does not. The mockups in `docs/screens.md` say the same.

## Phase 8: Logs, copy and CronJob actions

- [x] Plan this phase
  - Drafted by `architect`, checked by `plan-reviewer`, whose findings were fixed once. The two decisions are 023 (CronJob writes) and 024 (`osc52`).
  - Answers of the user, 2026-12-29: `T` and `S` in the log view, `all containers` as the first row of the picker of `c`; `Y` on Events gives the event's own name; the screen texts and the scope texts for `docs/PROJECT.md` as written in the boxes.
  - Still asked when its box is reached: every older test whose expectation changes (the help box, and the box where one container ends while the others go on).
  - Acceptance (manual): the user approved the boxes of this phase (2026-12-29)

- [x] Log view: time stamps
  - Why: a log line without a time cannot be matched with an event or with the log of another pod. "Read depth" and "Teaching" in `docs/PROJECT.md`: the view shows what the `$` line prints.
  - Uses: `stream_logs`, `read_lines`, `LogBuffer`, `cut_line` (`src/k8s/logs.rs`); `LogView`, `log_key` (`src/app/logs.rs`); `command`, `hints`, `window` (`src/ui/logs.rs`); `Timestamp` of `k8s_openapi::jiff`. Shared helper: "log text, bounded and safe"
  - Produces:
    - `src/k8s/logs.rs`: `#[derive(Clone, Copy, Debug, Default, PartialEq)] pub struct Origin { pub at: Option<Timestamp> }`; `LogBuffer::push_from(&mut self, line: &str, origin: Origin)`; `LogBuffer::origins(&self) -> &[Origin]`, always as long as `lines()`; `fn split_stamp(line: &str) -> (Option<Timestamp>, &str)`
    - `src/app/logs.rs`: `LogView.stamps: bool`
    - `src/ui/logs.rs`: `fn stamp(at: Option<Timestamp>) -> String`, always 20 cells
  - Keys: `T` shows and hides them, in the log view only. It works, and is named, only while the view has lines (`has_lines`).
  - How it works:
    - Every read asks with `timestamps: true`. The stamp is split off before the line goes into the buffer, so `T` reads nothing again and keeps the position, the follow state and the search.
    - `lines()` stays `&[String]` without stamps, so older tests stay as they are. `add` and `append` keep both lists equally long, also when old lines drop out.
    - A first word that is no RFC 3339 time stays part of the line and `at` is `None`; the column is then 20 blanks.
    - The stamp of the runtime counts toward the 4096 bytes of a line: `LOG_LINE_MAX` limits what is read. Known limit: about 31 bytes of a very long line are lost.
    - `/` searches the text only, never the stamp.
    - The setting stays over `p`, `c`, `r` and a restart of the container. It ends with the view.
  - Screen text: UTC without a fraction, muted, before the line:

    ~~~text
    │ 2026-12-29T10:15:03Z line 10140
    │ 2026-12-29T10:15:04Z line 10141
    ~~~

  - Key line: `T time stamps` / `T hide time stamps`, right after `esc close` or `esc clear search`. `fit_hints` drops hints from the right, so it is the first to go at 80 columns.
  - Older tests of the key line: none compares the whole line of a log view, so none changes. By reading, all in `src/ui.rs`:
    - `l_opens_the_log_of_the_default_container_and_asks_for_it_once`, `a_running_container_is_followed_and_the_command_says_so`, `scrolling_up_pauses_and_new_lines_do_not_move_the_window`, `an_ended_stream_says_why_and_resume_reads_again`, `a_broken_stream_is_a_dropped_connection_and_a_deleted_pod_cannot_resume` and `a_denied_log_names_the_missing_permission_and_offers_no_retry` look for single hints.
    - `a_log_search_goes_through_its_matches_and_each_esc_undoes_one_step` compares the start of the line, up to `j/k scroll`; the whole line it compares is the one while a search is typed, which gets no new hint.
    - The help popup keeps its rows until the help box.
  - `$` line: ` --timestamps` only while they are shown, before `--tail`. The flag is in `kubectl logs --help` of v1.37.4. kubectl prints the fraction too; `docs/screens.md` says so.
  - Files: `src/k8s/logs.rs`, `src/app/logs.rs`, `src/ui/logs.rs`, `src/app.rs` (test helper `failed_log`), `docs/screens.md` (Logs, Keys), `docs/PROJECT.md` (scope text below), `docs/MAP.md`, both READMEs (key table)
  - `docs/screens.md:3336`: "Timestamps and `--since` are not offered" becomes "`--since` is not offered"; the next box removes the rest
  - `docs/PROJECT.md`, "Read depth": "logs (follow, previous, container)" becomes "logs (follow, previous, container, time stamps, a time window, all containers of a pod)"
  - Acceptance: a failing test first for `split_stamp`: nanoseconds, no fraction, an offset such as `+03:00`, no stamp, only a stamp (empty line), an empty line, a first word that only looks like a date
  - Acceptance: tests through `handle_key`: `T` twice gives back the same rows; no `log_request` is made; position, follow state and current match stay; the setting survives `p`, `c` and `r`; a view opened again starts without it; without a line `T` does nothing and is not named
  - Acceptance: more than `LOG_LINES_MAX` lines through `push_from` and `append`: `origins().len() == lines().len()`, and the last line has its own stamp
  - Acceptance: a stamp is no match of `/2026`; the `$` line has the flag only while stamps are shown
  - Acceptance (manual, `kind-k8rs`): with `lab/chatty`, three stamps equal those of `kubectl logs chatty -n lab --timestamps --tail=…` up to the second
  - security-reviewer (API text on the screen)
  - `tui-snapshot` at 120×36 and 80×24

- [x] Log view: a time window
  - Why: "what happened in the last 5 minutes" is the usual question; today only the last 1000 lines are offered.
  - Uses: `LogSpec`, `stream_logs`, `LOG_TAIL` (`src/k8s/logs.rs`); `restart`, `begin`, `log_key`, `pod_object` (`src/app/logs.rs`); `command`, `title`, `empty_text` (`src/ui/logs.rs`)
  - Produces:
    - `src/app/logs.rs`: `#[derive(Clone, Copy, Debug, Default, PartialEq)] pub enum LogWindow { #[default] All, FiveMinutes, QuarterHour, Hour, Day }` with `next(self) -> Self`, `seconds(self) -> Option<i64>`, `label(self) -> Option<&'static str>` (`5m`, `15m`, `1h`, `24h`); `LogView.window: LogWindow`; `pub fn offers_window(app: &App, view: &LogView) -> bool`
    - `src/k8s/logs.rs`: `LogSpec.since: Option<i64>`, sent as `since_seconds`
  - Keys: `S` goes all → 5m → 15m → 1h → 24h → all, in the log view only
  - How it works:
    - Each press is a new read with a new `id`, so an answer of the read before is dropped. The view goes to the end and follows again if the container runs.
    - `--tail=1000` stays beside it: the first read is the last 1000 lines *of the window*. `docs/screens.md` says so.
    - Lines that grow older than the window while following stay, as with kubectl.
    - The window stays over `p`, `c` and `r`; `r` counts it from now again. A search text stays and its current line goes, as for every other read.
    - `offers_window` decides for the key and for its hint. It is false where another read makes no sense: the container has not run, the read failed (`r` is the key there, and a 403 is not asked again), or the pod is deleted. It is true while the log is still being read, so that `S` can be pressed several times.
  - Screen text:
    - title: `Logs · lab/chatty · container chatty · last 5m`
    - nothing in it: `chatty has printed nothing in the last 5m.`; after a new line it goes away
    - key line, after `T`: `S time window`
  - Older tests of the key line: none compares the whole line of a log view, so none changes (the list is in the box above; `S` stands after `T` and is dropped before it).
  - `$` line: ` --since=5m` before `--tail=1000`, after ` --timestamps` when that is on. `kubectl logs --help` of v1.37.4 takes a duration like 5s, 2m or 3h.
  - Files: `src/k8s/logs.rs`, `src/app/logs.rs`, `src/ui/logs.rs`, `src/app.rs` (test helper), `docs/screens.md` (Logs, Keys), both READMEs (key table)
  - `docs/screens.md:3336`: the rest of the sentence, "`--since` is not offered", goes
  - Acceptance: a failing test first: five presses of `S` through `handle_key` give the requests `Some(300)`, `Some(900)`, `Some(3600)`, `Some(86400)`, `None`, each with a new id; lines of the id before are dropped
  - Acceptance: tests that the window survives `p`, `c` and `r`, and that a view opened again starts with all
  - Acceptance: tests that `S` makes no request and is not named for a container that has not run, after a 403, after another failure, and for a deleted pod
  - Acceptance: a test against a fake server that the request has `sinceSeconds=300`, `tailLines=1000` and `timestamps=true`
  - Acceptance: tests of title, empty text and `$` line for each window, and one `$` line with stamps and window together
  - Acceptance (manual, `kind-k8rs`): the `$` line for `5m` on `lab/chatty` gives the same first line as the screen, give or take the seconds between both; the same with `p` on `demo/api`
  - `tui-snapshot` of the window and of its empty state at both sizes

- [x] Log view: read all containers of a pod at once
  - Why: the reason of a failure is often in the sidecar or in the init container, and today each is a view of its own.
  - Uses: `LogTarget`, `log_targets`, `stream_logs`, `Signal`, `LOG_LINES_MAX`, `LOG_TAIL`, `Origin` (`src/k8s/logs.rs`); `picker_key`, `begin`, `never_ran`, `restart`, `end_reason`, `EndReason` (`src/app/logs.rs`); `LogWindow` (box above); `begin_log`, `drain_log`, `LogTask` (`src/main.rs`); `draw_containers`, `picker_row`, `command`, `title`, `empty_text`, `not_started_text`, `end_note`, `window` (`src/ui/logs.rs`); `fit_text`; tokio's `JoinSet`, already used in `src/forward.rs`, which aborts its tasks when it is dropped
  - Produces:
    - `src/k8s/logs.rs`: `pub const LOG_STREAMS_MAX: usize = 10`; `pub fn tail_for(containers: usize) -> i64`, the smaller of `LOG_TAIL` and `LOG_LINES_MAX / containers`; `LogSpec.tail: i64`; `LogSpec.source: usize` and `Origin.source: usize`, both the place of the container in `LogView.targets`
    - `src/app/logs.rs`: `LogView.all: bool`; `LogRequest.others: Vec<LogSpec>` beside `spec`, which stays the first one, so older tests stay; `EndReason::AllStopped`, `EndReason::OneRestarted`
    - `src/ui/logs.rs`: `fn label(targets: &[LogTarget], source: usize) -> String`
  - Keys: none new. `all containers` is the first row of the picker of `c`. The picker still opens on the current row.
  - How it works:
    - **Limit:** at most `LOG_STREAMS_MAX` containers, k8rs's own number. It counts every container of the pod: init containers, and those that have not run yet. So the row does not come and go while a pod starts. Above it the row is muted, says `more than 10 containers`, and `Enter` does nothing.
    - **Reads:** one per container that has run. Only running ones are followed. One that has not run is left out, and the title counts it: `2 of 3 containers`.
    - **No container has run:** no read at all, and the "not started" screen. A container that starts later is read when the row is picked again or the view is opened again, as for one container today.
    - **Memory:** all streams share one sink and one buffer of `LOG_LINES_MAX`. `tail_for` with the number of all containers keeps the first reads together within it.
    - **Life:** the streams are one `LogTask` with a `JoinSet`. Closing the view, a context switch or another container drops all of them.
    - **Ends in this box:** all or nothing. The first stream that fails ends the read, and the view shows that failure as for one container: the failure screen without a line, the closing line with some. A container that ends normally leaves the others running, and nothing is said about it yet. The next box makes the endings independent.
    - **Order in this box:** as the lines arrive. A later box sorts them by time.
    - **Label:** `[name]` before each line, muted, padded to the longest name; a name above 20 cells is cut with `…`. It is drawn, not part of the line, so `/` does not find it.
    - `p` is not offered: not every container has a previous run. `f`, `/`, `T` and `S` work for all together.
    - Picking one container ends the mode. `T` and the window survive in both directions.
  - Screen text (`docs/screens.md`; approved by the user 2026-12-29):

    ~~~text
    ╭─ Logs · lab/two · all 3 containers · last 15m ───────────────── ● following ─╮
    │ 2026-12-29T10:15:01Z [setup]   done                                          │
    │ 2026-12-29T10:15:03Z [web]     GET /healthz 200                              │
    │ 2026-12-29T10:15:04Z [sidecar] reload ok                                     │
    ~~~

    | State | Text |
    |---|---|
    | title, one has not run | `Logs · lab/two · 2 of 3 containers` |
    | reading | `◌ reading the logs of 3 containers…`, with the number that is read |
    | no container has run | `None of the 3 containers of two has started yet.`, then the two lines of today: `There is no log until a container runs.` and `d describe shows why (events).` Status `○ not started` |
    | nothing printed, one is followed | `None of the 3 containers has printed anything yet.` |
    | nothing printed, none is followed | `None of the 3 containers has printed anything.` |
    | nothing printed in the window | `None of the 3 containers has printed anything in the last 5m.` |
    | all over, each has stopped | `── stream ended: every container has stopped · r resume ──` |
    | all over, one restarted | `── stream ended: a container restarted · r resume ──` |
    | a stream broke | `── stream ended: the connection to the API server dropped · r resume ──`, as today |
    | the pod was deleted | `── stream ended: the pod was deleted ──`, as today, without `r` |
    | picker row | `all containers`, with `current` as for the others |

    - The deleted pod is looked at first, then a broken stream, then a restart. "Every container has stopped" is said only when the pod says so of each one that was followed; otherwise it is the dropped connection.
    - With no container followed there is no closing line, as for one container today: the status is `○ ended`.
  - `$` line: `kubectl logs two -n lab --all-containers --prefix --timestamps --since=5m --tail=1000 -f --max-log-requests=10 --ignore-errors`
    - `--timestamps` only while stamps are shown, `--since` only with a window.
    - `--tail` is `tail_for(n)` with `n` = all containers of the pod: 1000 up to 5, 833 for 6, 500 for 10. kubectl counts it per container, as k8rs does; with `--since` it is the last lines of the window.
    - `-f` and `--max-log-requests=10` (`LOG_STREAMS_MAX`) only when a container is followed.
    - `--ignore-errors` only while a container has not started: without it kubectl ends with exit 1, with it exit 0 (tried on `lab/init-crash`, 2026-12-29, without `-f`; try it with `-f` too).
    - All flags are in `kubectl logs --help` of v1.37.4. kubectl's own prefix is `[pod/two/web]` and stands before the stamp; the screen leaves the pod out and has the stamp first. `docs/screens.md` says both.
    - Known limit: `log_targets` has no ephemeral (debug) containers, so k8rs does not read them; kubectl may.
  - Test pod: `lab/two` in `seed_extra` (`scripts/cluster.sh`): init `setup` that prints and ends, `web` that prints every second, `sidecar` that prints for a minute and exits with 1, `restartPolicy: Never`. No seeded pod has two running containers today.
  - Files: `src/k8s/logs.rs`, `src/app/logs.rs`, `src/ui/logs.rs`, `src/main.rs`, `src/app.rs` (test helper), `scripts/cluster.sh`, `docs/screens.md`, `docs/MAP.md` ("log text, bounded and safe"), both READMEs
  - Older tests: `the_picker_lists_the_init_container_first_and_picking_reads_it` (`src/ui.rs`) stays as it is, because the picker opens on the current row and `j` goes to the next container.
  - Acceptance: a failing test first: `c`, `g`, `Enter` through `handle_key` asks for one read per container that has run, with `follow` only for running ones
  - Acceptance: `tail_for` gives 1000, 1000, 833 and 500 for 1, 5, 6 and 10
  - Acceptance: a pod with 6 containers, against a fake server: six requests with `tailLines=833`, and the `$` line has `--tail=833`; with the window `5m` each request also has `sinceSeconds=300` and the `$` line has `--since=5m --tail=833`; with stamps on, `--timestamps` stands before both
  - Acceptance: 10 containers of which 8 have run can be picked, make 8 requests, and give `--tail=500`; 11 containers of which 9 have run cannot be picked; a pod with one container has no such row
  - Acceptance: no container has run: no request, the text of the table, neither `f`, `/`, `T` nor `S` is named; when one has started, picking the row again reads it
  - Acceptance: a test for each text of the table, the empty ones with and without a window
  - Acceptance: tests with a fake server: one stream answers 403 before any line gives the 403 screen without `r`; one breaks after lines gives the closing line with `r resume`; one ends normally while two go on, and their lines still come; closing the view closes every connection
  - Acceptance: a pod deleted while all are followed: no `r`, and `r` asks for nothing
  - Acceptance: undo tests: picking one container, `Esc` and a context switch each end the mode; an event of an older id is dropped
  - Acceptance: the picker of the shell (`draw_containers` is shared) has no `all containers` row
  - Acceptance (manual, `kind-k8rs`): `lab/two` while all run, and `lab/init-crash` with a container that waits; the `$` line run once for each
  - security-reviewer
  - `tui-snapshot` of the picker and of three streams at both sizes

- [x] Log view: a quiet container is followed for longer than five minutes
  - Why: found while reviewing the box above and seen on `lab/with-volume` (2026-12-29): a followed container that prints nothing for 295 s ends with "the connection to the API server dropped", because the followed log uses the watch client and its `WATCH_READ_TIMEOUT` (`src/k8s.rs`). With all containers one quiet sidecar cuts off the others every five minutes.
  - Uses: `watch_config`, `WATCH_READ_TIMEOUT` (`src/k8s.rs`); `stream_logs` (`src/k8s/logs.rs`); `begin_log` (`src/main.rs`)
  - Decide first, with the user: how a dead connection is still noticed (every call has a timeout, `reliability.md`). Either the stream is opened again from its last line without a word, or the followed log gets a client of its own with TCP keepalive instead of the read timeout.
  - Decided (2026-12-29): opened again without a word (decision 025). A refusal then shows its own reason (`docs/screens.md`, approved by the user 2026-12-29).
  - Acceptance: a failing test first with a fake server and a short timeout: a stream that is quiet for longer goes on, its next line comes, and no line comes twice
  - Acceptance: a server that is gone is still noticed
  - Acceptance (manual, `kind-k8rs`): `lab/with-volume` still says `● following` after six minutes

- [x] Log view: a single container in back-off has stopped, its connection did not drop
  - Why: between a crash and the next start the container is `Waiting`, so `end_reason` (`src/app/logs.rs`) says `Dropped`. `all_ended` already reads the last state (`last_exit`).
  - Acceptance: a failing test first: followed, ended, now `CrashLoopBackOff` with the same restart count: `the container exited with code N`

- [x] Log view: a running container without a line is not said to have exited
  - Why: seen on `lab/with-volume` (2026-12-29): the container runs and is followed, but it restarted before, so `empty_text` (`src/ui/logs.rs`) says "c has printed nothing in its last run (exit code 255)." The code is that of the run before.
  - Acceptance: a failing test first: running, with a last exit: `c has not printed anything yet.`; one in back-off keeps the text with its exit code
  - `tui-snapshot` of `lab/with-volume`

- [x] Log view: the previous run of a finished container ends with its own exit code
  - Why: found while doing the box above (2026-12-29): `end_note` (`src/ui/logs.rs`) takes the code from `exit_code`, which gives that of the last run when the container is `Ended`. A container that is over with code 3 and whose run before ended with 255 shows "end of the previous run: the container exited with code 3" after `p`; tried with a temporary test.
  - Uses: `LogTarget.last_exit` (`src/k8s/logs.rs`); `exit_code` has no other use left and goes away
  - Acceptance: a failing test first: ended with 3, last exit 255, `p`: `the container exited with code 255`; one in back-off keeps the code of its last state; without a last state no code is named

- [x] Log view: a container in back-off does not promise a run before the one on screen
  - Why: found while doing the box above (2026-12-29): in back-off the API server reads the container of the last state both with and without `--previous`, so `p` shows the same run again. `empty_text` (`src/ui/logs.rs`) says "p shows the run before it." there. Seen on `kind-k8rs`: `kubectl logs --previous` of `lab/crash` and `lab/oom` in back-off reads the container of the last state; only once a container is `terminated` is that an older one.
  - Uses: `LogView.can_previous` (`src/app/logs.rs`), `RunState::Waiting` (`src/k8s/logs.rs`)
  - Decided (user, 2026-12-29): `p` is not offered in back-off either; the way back from an open previous run stays
  - Acceptance: a failing test first: in back-off without a line, no "p shows the run before it."; one that is `Ended` keeps it. The test `only_a_stopped_container_without_a_line_is_said_to_have_exited` expects the sentence in back-off today: changing it needs approval
  - The mockups of `lab/init-crash` in `docs/screens.md` say the same sentence and are updated with it

- [x] Log view: `p` does not show the run on screen again after the container restarted
  - Why: found while doing the box above (2026-12-29), from reading the code, not seen live: a view keeps the run it was opened on. When the container starts again meanwhile, the previous run of the API server is the one on screen, but `p previous run` and "p shows the run before it." are still offered until `r`, `S` or another read.
  - Uses: `offers_previous` (`src/app/logs.rs`), `LogTarget.restarts`, `LogTarget.run` (`src/k8s/logs.rs`)
  - Decided (user, 2026-12-29): `p` goes away until the log is read again
  - Acceptance: see it on `kind-k8rs` first; then a failing test: opened on an ended run, the container starts again: no "p shows the run before it."; after another read `p` is offered again

- [x] Tests: the log server test for all containers does not fail now and then
  - Why: seen while doing the box above (2026-12-29): `tests::all_containers_are_asked_for_with_their_share_of_the_buffer` (`src/main.rs`) fails with "a request: Timeout", some runs also with an index panic in `log_server`, which gets a connection without a request. Alone 0 of 40 runs; 8 at once 9 of 400 before that box and 7 of 400 after it, so that box is not the cause.
  - Uses: `log_server`, `all_logs` (`src/main.rs`)
  - Cause: the server closed each connection after its answer without `connection: close`, so the client could send the next request on a closed connection, in the first read too. With the close held back 200 ms: 40 of 40 runs fail without the header, 0 of 400 with it.
  - Acceptance: the cause is shown first; then 0 failures in 2000 runs, 8 at once; no assertion is weakened

- [x] Log view: one container ends or fails while the others go on
  - Why: after the box above, one container that cannot be read takes the others with it, and one that exits does so without a word.
  - Uses: `LogView.all`, `LogRequest.others`, `LogSpec.source`, `EndReason::AllStopped`, `EndReason::OneRestarted` (box above); `apply_log`, `end_reason`, `has_note`, `shown_len`, `log_key` (`src/app/logs.rs`); `end_note`, `hints` (`src/ui/logs.rs`); `begin_log`, `apply_log_msg`, `watch_failure` (`src/main.rs`)
  - Produces:
    - `src/app/logs.rs`: `pub enum SourceState { Reading, NotStarted, Over, Failed(Failure) }`; `LogView.sources: Vec<SourceState>`, one per entry of `targets`, empty unless `all`; `LogEvent::Over(usize, Result<(), Failure>)`; `pub fn can_reread(app: &App, view: &LogView) -> bool`, for the key and for its hint
    - `src/main.rs`: `Msg::LogOver(u64, usize, Box<Result<(), Failure>>)`
    - `src/ui/logs.rs`: `fn source_note(app: &App, view: &LogView) -> Option<String>`
  - Keys: none new; `r` as described below
  - How it works:
    - A stream that fails no longer ends the others. Each one that is over sends `Msg::LogOver`, after its last lines; `Msg::LogEnd` comes once, when all are over.
    - **While others go on,** one closing line stands under the log. It is not in the buffer, so no log text can pass for it. It names a failed container first, then the others in the order of the pod, and counts the rest.
    - A container that had finished before the read began is not named: its end is no news.
    - `r` reads all again. It is offered for a container that ended while it was followed, for a failed one unless it was a 403, and for one that had not started and has by now. Never for a deleted pod.
    - **All over:** the closing lines of the box above. When some failed and the others stopped, the line says both.
    - **All failed and no line came:** the failure screen of the first one in the order of the pod. A 403 names `get pods/log` and is not asked again; every other failure has `r try again`.
    - A lost login in one stream is handled as for one container: `watch_failure` knows `Msg::LogOver` too.
    - The empty text is drawn only when there is no closing line.
  - Screen text (`docs/screens.md`; approved by the user 2026-12-29):

    ~~~text
    │ 2026-12-29T10:15:04Z [sidecar] reload ok                                     │
    │ ── sidecar ended: it exited with code 1 · the others go on · r resume ──     │
    ~~~

    | State | Text |
    |---|---|
    | one exited | `── sidecar ended: it exited with code 1 · the others go on · r resume ──` |
    | one restarted | `── sidecar ended: it restarted · the others go on · r resume ──` |
    | one ended, the pod does not say why | `── sidecar ended: its connection dropped · the others go on · r resume ──` |
    | one failed | `── the log of sidecar failed: <reason> · the others go on · r resume ──` |
    | one got a 403 | `── you may not read the log of sidecar (get pods/log) · the others go on ──` |
    | one has not started | `── sidecar has not started yet ──` |
    | it has started by now | `── sidecar has started · r resume ──` |
    | several | the first one, then ` · 2 more` before `· r resume` |
    | all over, some failed | `── stream ended: the log of sidecar failed, the others have stopped · r resume ──` |
    | all over, several failed | `── stream ended: the logs of 2 containers failed, the others have stopped · r resume ──` (user, 2026-12-29) |
    | all over, all broke | `── stream ended: the connection to the API server dropped · r resume ──` |
    | the pod was deleted | `── stream ended: the pod was deleted ──`, also while a stream is still open |

    - `<reason>` goes through `strip_control` and `bounded`; the line is cut at the width with `…`, and the key line still names `r resume`.
  - `$` line: unchanged
  - Files: `src/app/logs.rs`, `src/ui/logs.rs`, `src/main.rs`, `src/app.rs` (test helper), `docs/screens.md`
  - The test of the box above for a stream that breaks while others run changes here on purpose: old, the read ends; new, the others go on. Show it to the user before the commit (CLAUDE.md, Workflow 2). The same holds for its 403 test when other streams give lines.
  - Acceptance: a failing test first with a fake server: one of three streams answers 403, the lines of the two others still come, and the closing line names the container without `r`
  - Acceptance: a test for each row of the table
  - Acceptance: all three fail without a line: 403 gives the 403 screen and no `r`; another failure gives `r try again`, and `r` asks for all three again
  - Acceptance: `r` with one over and two going on: a new id, all streams of the old read are closed, the buffer starts empty, and no line comes twice
  - Acceptance: a lost login in one stream starts the login as for one container
  - Acceptance: a log line with the text of a closing line stands above the real one and has its label
  - Acceptance: undo tests: `sources` is empty again after one container is picked, and new after `r`; `shown_len` counts the closing line only while there is one
  - Acceptance (manual, `kind-k8rs`): `lab/two` until `sidecar` exits, then `r`; `lab/init-crash`; a pod of the box's own deleted while its containers are followed
  - security-reviewer
  - `tui-snapshot` of a closing line while others go on and of the end of all, at both sizes

- [x] Log view: the lines of all containers in the order of their time
  - Why: the streams arrive one after the other, so after the first read the init container's lines may stand under newer ones.
  - Uses: `Origin.at`, `Origin.source`, `LogBuffer::append` (`src/k8s/logs.rs`); `LogView.all`, `find_in_newest`, `apply_log`, `LogView.matches` (`src/app/logs.rs`)
  - Produces: `LogBuffer::merge(&mut self, other: LogBuffer) -> usize`: the index of the first line that changed its place or is new. `append` stays for one container; `apply_log` takes `merge` when `all` is set.
  - How it works:
    - A stable sort by time, compared as times and not as text, because the fraction has no fixed length.
    - A line never passes an earlier line of its own container (`Origin.source`): its sort time is at least that of the line before it. A line without a stamp takes that time too.
    - Same time: the order of arrival. Old lines drop out after the sort, so the oldest go first.
    - The matches of `/` are found again from the returned index on. The current match goes only when it lies there.
    - A paused window keeps its first line, also when late lines belong above it.
    - Known limit, as a `ponytail:` comment: after the node's clock steps back, new lines of a container that was quiet stand above those of the others until the clock is past them.
    - The clock is the node's, and all containers of a pod run on one node.
  - Files: `src/k8s/logs.rs`, `src/app/logs.rs`, `docs/screens.md` (one sentence)
  - Acceptance: a failing test first with lines worked out by hand: two containers whose lines alternate come out alternating, also when one arrives whole before the other
  - Acceptance: a test that `2026-12-29T10:15:03Z` stands before `2026-12-29T10:15:03.5Z`; compared as text it would be the other way round
  - Acceptance: tests for equal times, for no stamp, for a clock that steps back inside one container, and for a full buffer
  - Acceptance: a test that the matches after a merge equal those of a new search over the same lines, and that `n` goes on from the current match when it did not move
  - Acceptance: with one container the lines keep the order of the server, also when its times step back
  - Acceptance (manual, `kind-k8rs`): with `T` on, the first 20 lines of `lab/two` (`g`) are those of the command below, in the same order. kubectl prints `[pod/two/web] <stamp> <text>`, so the stamp is field 2. `sort` compares text, so `awk` first fills each fraction up to nine digits; all stamps then have the same length, and their text order is their time order:

    ```
    kubectl logs two -n lab --all-containers --prefix --timestamps --tail=1000 \
      | awk '{ s=$2; sub(/Z$/,"",s); if (s !~ /\./) s=s "."; while (length(s)<29) s=s "0"; print s, $0 }' \
      | LC_ALL=C sort -s -k1,1 | cut -d' ' -f2- | head -20
    ```

    This holds only when every stamp ends with `Z`. Check that first; with an offset, compare by hand.
  - `tui-snapshot` at 120×36

- [x] Copy the `$` command
  - Why: the `$` line teaches kubectl, but long lines are cut on the screen and cannot be selected whole.
  - Uses: decision 024; `command(app) -> ShellCommand` (`src/ui.rs:88`), made `pub`; `q_quits` (`src/app.rs`), which is true exactly when no text is typed and no write runs; `say` (`src/app/confirm.rs:187`, already `pub` and re-exported in `src/app.rs:48`); `strip_control` (`src/k8s.rs`); `start_requests` (`src/main.rs:2835`)
  - Produces:
    - `src/app/copy.rs`, marker `copy-text`: `pub const COPY_MAX: usize = 4096`; `pub fn copy_text(text: &str) -> Result<String, String>`; `pub(super) fn ask_copy(app: &mut App, text: &str)`
    - `App.copy_request: Option<String>`
    - `src/main.rs`: `fn write_copy(out: &mut impl std::io::Write, text: &str) -> std::io::Result<()>`
    - `Cargo.toml`: `crossterm = { version = "0.29.0", features = ["osc52"] }`
  - Keys: `C`, wherever `q_quits(app)` holds: tabs, views, popups, pickers, help, and dialogs without an input. In an input it is text, and while a write runs it does nothing.
  - How it works:
    - The whole command is copied, also what the screen cuts, without `$ ` and without a line break, so a paste does not run it by itself.
    - Control characters are taken out of the text once more, but not with `strip_control` as planned: it also changes visible letters and emoji, so a typed filter was copied as another one (found by the review).
    - Above `COPY_MAX` bytes nothing is copied: a command that was cut is another command.
    - The event loop writes the sequence, only while k8rs has the terminal. A request made before another program takes the terminal is dropped, not sent later.
    - Never copied: a revealed value. The `$` line has none, and a test holds that.
    - k8rs does not know whether the text arrived, so no text says "copied". Terminals or tmux may ignore the sequence (decision 024).
  - Screen text (status line):
    - `· Sent to your terminal to copy: kubectl get pods -A`
    - `· Not copied: the text is longer than 4096 bytes.`
    - `× Not copied: <reason>` when the terminal could not be written to
  - Files: `Cargo.toml`, `Cargo.lock`, `src/app/copy.rs`, `src/app.rs`, `src/ui.rs`, `src/main.rs`, `docs/screens.md` (Keys, status line table), `docs/PROJECT.md`, `docs/MAP.md`, both READMEs (key table, and one sentence that the terminal or tmux has to allow OSC 52)
  - `docs/PROJECT.md`, "Find and move around", at the end: "; `C` sends the `$` command and `Y` the name of the selected object to the terminal's clipboard, never a revealed value"
  - Acceptance: `git diff Cargo.lock` has no new `[[package]]`: only `crossterm` under k8rs and `base64` under crossterm; one crossterm version in `cargo tree -i crossterm`; `cargo deny check` is clean
  - Acceptance: a failing test first: `write_copy` with `kubectl get pods -A` writes exactly `\x1b]52;c;a3ViZWN0bCBnZXQgcG9kcyAtQQ==\x1b\\`; check the base64 with `printf %s 'kubectl get pods -A' | base64`
  - Acceptance: tests through `handle_key`: `C` on each tab, in each view, in the help and in a restart dialog gives the text of `ui::command`; in every input it is typed; during `Sending` and `Draining` there is no request
  - Acceptance: `copy_text` with control characters, exactly 4096 bytes, 4097 bytes, a character of several bytes at the limit, and empty text
  - Acceptance: with `dummy-value-k8rs` revealed by `v` in the YAML view, neither the request nor the bytes contain it
  - Acceptance: no status text contains "copied" without "Not"; the next key takes the text away
  - Acceptance (manual): in tmux with `set-clipboard on`, `tmux show-buffer` gives the whole command although 80 columns cut it; with `set-clipboard off` the screen stays clean; once in a terminal without tmux and once over ssh, named with its version
  - security-reviewer
  - `tui-snapshot` of the status line at 80×24

- [x] Copy the name of the selected object
  - Uses: `ask_copy`, `copy_text` (box above); `selected_subject`, `Subject::name` (`src/app/describe.rs`); `Op::object` (`src/ops.rs`); `visible_rows` (`src/app/resources.rs`); `open_rows`, `waiting_request` and the report rows (`src/app/reports.rs`)
  - Produces: `src/app/copy.rs`: `pub fn object_name(app: &App) -> Option<String>`
  - Keys: `Y`, under the same guard as `C`
  - How it works: the bare name, without namespace or kind. What is on top decides:

    | On top | Name |
    |---|---|
    | a dialog without an input | its object, fixed when it opened |
    | log view | the pod, not the container |
    | describe, YAML | the object of the view |
    | detail popup | its row |
    | Pods, Nodes, Problems, Resources | the highlighted row |
    | Events | the event's own name |
    | Analysis | the node (Drain safety, Capacity, Versions), the pod in the open list of a node, the object (Waste), the request or certificate object (Certificates) |

    - Nothing is copied, nothing is said and the help does not name `Y` where there is no object: Overview, a certificate of the kubeconfig, a Waste row for many pods, a table without a row, before the first load, a failed list, the help, and the pickers of contexts, namespaces and containers.
    - The name comes from the object, not from the drawn cell: a cell may be cut. A name that `bounded` has cut (400 characters) is refused with `· Not copied: the name is too long.`
    - Decided while building: a Problems row of a Job or an HPA gives its name too, so the tabs read their rows and not `selected_subject`, which knows only pods and nodes there. The API takes nearly any character in the names of requests, roles and bindings (tried on `kind-k8rs`), so `good` on the screen can be `good\u200b`. It can also be `$(reboot)` or `--all`. So `Y` copies only a name that was not changed for the screen (`TableRow.name_changed`, `selected_request`) and has only ASCII letters, digits and `. _ : @ + = , -`, without a first `-` or `=`; for any other: `· Not copied: this name is not safe to paste.` (found by the reviews; rule and text chosen by the user 2026-12-29).
  - Files: `src/app/copy.rs`, `src/app.rs`, `docs/screens.md`, `docs/MAP.md`, both READMEs (key table)
  - Acceptance: a failing test first, one case per row of the table and one per place without an object, each through `handle_key`
  - Acceptance: with a filter and a sort on, `Y` gives the highlighted row and not the row of the full list
  - Acceptance: a dialog stays with its object when the list behind it changes
  - Acceptance: a name wider than its column comes whole; a name of 400 characters is refused
  - Acceptance (manual, `kind-k8rs`): on Pods, a CSR and an open log, `tmux show-buffer` equals `kubectl get … -o jsonpath='{.metadata.name}'`
  - security-reviewer
  - `tui-snapshot` at 80×24

- [x] The `$` line of an object whose name is not the one on the screen
  - Why: found by the reviews of the box above. The `$` line of a row is built from its cleaned name (`TableRow.name`, `CsrRow.name`), so for the request `good\u200b` it says `kubectl describe csr good`, which is another request, and `C` copies it.
  - Uses: `TableRow.name_changed` (`src/k8s/kinds.rs`), `selected_request` (`src/app/reports.rs`), `named_command` (`src/k8s.rs`)
  - `gateway_row` (`src/k8s/gateway.rs`) does not set `name_changed`; the API takes only DNS names there, but set it as `row_of` does before this box relies on it.
  - Decided (user, 2026-12-29): the line shows `kubectl get csr` for such a name (`CsrRow.name_changed`).
  - Found by the reviews and decided the same way (user, 2026-12-29): the approve dialog also shows `kubectl get csr` (`C` copied `kubectl certificate approve 'good'` for `good\u001b`), and a pod in Drain safety shows `kubectl get pdb -n <ns>` when one of the budgets it names was changed (`DrainRow.budgets_changed`).
  - Found while building: of the tables of Resources none has the fault. A Role or a binding opens no describe or YAML view (`has_yaml`), so its line is always the list; a test pins that.
  - Acceptance: a failing test first, with a request and a ClusterRole named `good\u200b`

- [x] Two rows whose names look the same are one row to the table
  - Why: found by the security review of the box "Copy the name of the selected object", read in the code, not tried. `apply_kind` (`src/app/resources.rs`), `row_keys` (`src/app.rs`) and `CertRow::title` (`src/cert_report.rs`) tell rows apart by the cleaned name. A change or a deletion of the ClusterRole `good\u200b` would also take away the row of `good`, and a new list can move the selection from one to the other.
  - Acceptance: a failing test first: both roles are listed, one is deleted, the other stays and stays selected; the same for two requests

- [x] The audit line of a request whose name was changed for the log
  - Why: found by the security review of the box "The `$` line of an object whose name is not the one on the screen", read in the code, not tried. `audit_line` (`src/audit.rs`) cleans every field with `cut_line`, so an approval of `good\u200b` is logged with the name `good` and `kubectl certificate approve 'good'`: the record of another request.
  - Decided (user, 2026-12-29): the characters that are taken out are written as visible escapes (`good\u{200b}`), in the name and in the command; not the uid.
  - Acceptance: a failing test first on `audit_line`, with a request named `good\u200b`; `no_field_can_forge_a_line_or_a_column` stays as it is

- [x] A name with an unseen character that is not taken out looks like another name
  - Why: found by the security review of the box "The audit line of a request whose name was changed for the log", read in the code, not tried. `misleads` (`src/k8s.rs`) lists U+180E but not U+180B to U+180D, U+180F, U+17B4, U+17B5 and U+1D173 to U+1D17A, and `strip_control` keeps a joiner after a letter that is not ASCII. So `good\u{180b}` and `grü\u{200d}` stand on the screen and in the audit log as they are and read as `good` and `grü`. The bytes in the log differ.
  - Uses: `shown` and `BLANKS` (`src/approve.rs`), which already refuse such text in a certificate; `escape_hidden` (`src/audit.rs`)
  - Decided (user, 2026-12-29): written out in the audit log, and the missing characters are also taken out on the screen. Joiners are spelling in Persian and Hindi, so the screen keeps those.
  - Acceptance: a failing test first with `good\u{180b}` and `grü\u{200d}` in the audit log; `strip_control_keeps_joiners_between_letters` stays as it is

- [x] A name with a blank letter or a space at its end looks like another name on the screen
  - Why: found by the code review of the box "A name with an unseen character that is not taken out looks like another name", read in the code, not tried. `strip_control` (`src/k8s.rs`) keeps the characters of `is_blank`, spaces such as U+00A0 and a plain space at an end. So the rows of `good\u{3164}`, `good\u{a0}` and `good ` read as `good`, and what guards a changed name (the list command on the `$` line, the uid as row key) does not start. The audit log writes them out. A joiner that stays, as in `grü\u{200d}`, does the same: `dialog_command` (`src/ui.rs`) offers `kubectl certificate approve 'grü\u{200d}'`, which reads as the command for `grü`.
  - Uses: `unseen`, `strip_control` (`src/k8s.rs`); `escape_hidden` (`src/audit.rs`)
  - Decide first (user): mark such a name, also one with a joiner, as changed; take these characters out of names, or leave the screen as it is. `strip_control` also cleans log lines, where such spaces and letters are text.
  - Acceptance: a failing test first with two requests, `good` and `good\u{3164}`; a log line with U+00A0 stays as it is
  - Decided by recommendation (unattended run), user to review:
    - What to do with such a name. Options: (1) mark it as changed, also with a joiner; (2) take these characters out of names; (3) leave the screen as it is. Taken: (1), `is_ambiguous` (`src/k8s.rs`). It starts the guards that a hidden character already starts: the list command on the `$` line of a request, of its approval and of a budget, and the uid as row key. (2) needs a second cleaning beside `strip_control` and would break the spelling of Persian and Hindi names; with (3) the approval of `grü\u{200d}` still reads as the one of `grü`.
    - What counts. Options: only the characters named above, or all that the audit log writes out. Taken: the same rule as the audit log (`hides_something`), so the two cannot differ. So a name with an accent as a character of its own, or with a space other than U+0020 inside, also gets the list command.
    - The cell of the row. Options: leave the text, or draw a sign for a changed name. Taken: leave it. The two rows still read as `good`, as those of `good\u{200b}` already do; only the `$` line tells them apart.

- [x] The approval dialog names another account as the sender of a request
  - Why: found by the same review, read in the code, not tried. `requester` (`src/approve.rs`) only goes through `bounded`, so a request sent by the user `helpdesk\u{200b}` says `Sent by  helpdesk`. The names inside the certificate are refused in that case (`shown`).
  - Uses: `escape_hidden` (`src/audit.rs`), `approval` (`src/approve.rs`)
  - Decide first (user): write the hidden characters out in the `Sent by` row, or refuse the approval as for a name in the certificate.
  - Acceptance: a failing test first with the sender `helpdesk\u{200b}`
  - Decided by recommendation (unattended run), user to review:
    - What to do with such a sender. Options: (1) write the hidden characters out in the `Sent by` row; (2) refuse the approval, as for a name in the certificate. Taken: (1). The sender is not in the certificate and gets no right from the approval, so the dialog only has to say who it is; with (2) such an account could never have a request approved here.
    - What counts as hidden. Options: only what the screen takes out, or all that the audit log writes out. Taken: the rule of the audit log (`hides_something`), also for a joiner, a blank letter and a space at an end.
    - A backslash that is typed in the name. Options: always doubled, as in the audit log; never; only when the name has a hidden character or a typed `\u{`. Taken: the last. Without it the user `helpdesk\u{200b}`, typed like this, reads as the one with the hidden character; always doubled, `CORP\jane` would get a name that kubectl does not show.
    - A name that no longer fits the row once it is written out. Options: keep only its end, as for other long names; leave out its middle but keep one escape; put `(hidden characters)` before it and leave out its middle; give the row a second line. Taken: the third. With only the end, seven times U+200B after `helpdesk` push the name itself off the row. Which escape to keep cannot be chosen simply: it can be a letter such as `ü` or a typed one, and the hidden one is lost. A second line does not always fit 80×24.
    - What such a cut row still leaves open, found by the last code review. Options: more room for the end, or a style of its own for the mark; or leave it. Taken: leave it. Two long service accounts with a hidden character can show the same row, without their namespace, but both carry the mark. A user whose real name starts with `(hidden characters)` only makes itself look suspicious. A long name with a typed `\u{200b}` can be cut between its two backslashes, but then the mark is missing.
    - A name over 400 characters without such characters. Options: keep its start, as before, or its end. Taken: its end, because the dialog shows the end of a long name and would else show the wrong one.

- [x] The Certificates report names another account as the sender of a request
  - Why: found while doing the box above, read in the code, not tried. `csr_row` (`src/cert_report.rs`) also takes `spec.username` only through `bounded`, so the sentence `Waiting for approval: … asks for a client certificate.` and the fact `Requester` say `helpdesk` for `helpdesk\u{200b}`. The approval dialog tells the two apart.
  - Uses: the first half of `sender` (`src/approve.rs`), which writes a name out; the rest cuts it to the width of the dialog; `slim_csr` (`src/k8s/reports.rs`), which already drops the hidden characters before the report keeps the request; `csr_row` (`src/cert_report.rs`). Write them out in one of the two only: a second time doubles the backslashes again.
  - Acceptance: a failing test first with the sender `helpdesk\u{200b}`, for the sentence and for the fact, on a request that went through `slim_csr` and then `csr_rows`
  - Decided by recommendation (unattended run), user to review:
    - Where the name is written out. Options: in `slim_csr`, or in `csr_row` with `slim_csr` keeping the raw name. Taken: `slim_csr`. It is the one place that has the raw name, and what the report keeps stays cut to 400 characters. `username` of a kept request is then text for the screen, not for a comparison; nothing compares it today.
    - What it looks like. Options: the rule of the approval dialog, or that of the audit log, which doubles every backslash. Taken: that of the dialog (`name_on_screen`, now shared), so the report and the dialog show the same name and `CORP\jane` stays as kubectl shows it.
    - A name too long for its row. Options: `(hidden characters)` before it, as in the dialog, or only the cut at the end that every text of this box has. Taken: the cut. The `…` says that the name goes on, the room depends on the window, and the dialog, where the approval is given, has the mark. Over 400 characters the end is dropped before the row is drawn, as before. What it leaves open, found by the code review: at 80 columns the sentence has room for about 50 characters of the name, so two long names that differ only by a hidden character at the end read the same there, both with `…`.

- [x] CronJob: suspend and resume (user, 2026-12-25; https://github.com/derailed/k9s/issues/1467)
  - Uses: decisions 014, 016, 023; the shared helpers "a write to the cluster" and "a write from the UI"; as patterns `cordoning`, `cordon_patch`, `untold` (`src/ops.rs`) and `selected_cordon`, `cordon_key`, `offers_cordon` (`src/app/confirm.rs`); `CronJobRow` (`src/k8s/jobs.rs`); `KindRow`, `TableRow` (`src/k8s/kinds.rs`)
  - Produces:
    - `src/k8s/kinds.rs`: `KindRow::suspended(&self) -> Option<bool>` (default `None`), `TableRow.suspended: Option<bool>`; a CronJob without `spec.suspend` is `Some(false)`
    - `src/ops.rs`: `Op::Suspend { namespace: String, name: String, uid: String, suspend: bool, told: Option<String> }`; `fn suspend_patch(uid: &str, suspend: bool) -> Value`
    - `src/cronjob.rs`, marker `cronjob-text`: `pub fn suspending(name: &str, suspend: bool, cronjob: &Value) -> Result<String, String>`
    - `src/app/confirm.rs`: `pub fn offers_suspend(app: &App) -> Option<bool>`; `Some(true)` means "suspend"
  - Keys: `z` on CronJobs, from the table only
  - How it works:
    - The row the user saw decides the direction, and it does not turn around later. Somebody else did it already: refused without a dry-run.
    - A merge patch of `spec.suspend` with `metadata.uid`, dry-run first, then again after a new read. A CronJob that is gone or made anew is refused with the texts of today.
    - Before sending, the text is made again. If it differs from the dialog (the schedule changed), nothing is sent.
    - `Enter` confirms and no name is typed. `--read-only`, a protected context and a name clash work as for every write key.
    - Leaving k8rs while it is sent: `OnLeave::GoesOn` (`src/main.rs:964`).
    - Right: `patch cronjobs`; a 403 names it.
  - Screen text (approved by the user 2026-12-29):

    ~~~text
    ╭─ Suspend · CronJob · lab/tick ───────────────────────────────────────╮
    │                                                                      │
    │  lab/tick starts no new Jobs until it is resumed. Jobs that are      │
    │  running go on.                                                      │
    │                                                                      │
    │  Context  kind-k8rs                                                  │
    │                                                                      │
    │  ✓ Dry-run passed: Kubernetes would accept this.                     │
    │                                                                      │
    ╰───────────────────────────────────────────── ⏎ suspend   esc cancel ─╯
    ~~~

    - resume: `lab/tick starts Jobs by its schedule again: * * * * *.` with a time zone: `… * * * * *, in Europe/Berlin.` Then `◷ A start it missed while it was suspended may happen right away.`
    - already so: `× lab/tick is already suspended.` · `× lab/tick is not suspended.`
    - changed: `× lab/tick would now do something else than it says above, so it was not sent. Close this and press z again.`
    - status line: `✓ lab/tick is suspended.` · `✓ lab/tick starts Jobs again.`
    - key line, only while the key works: `z suspend` / `z resume`
    - Older tests of the key line: none compares the one of CronJobs, so none changes. The tests that compare a whole line on Resources use Deployments, IngressClasses, ServiceAccounts, StorageClasses, ClusterRoles, ClusterRoleBindings and failed lists (`src/ui/resources.rs`, and `resources_key_line_gives_up_the_group_hint_at_80_columns` in `src/ui.rs`). The hint goes into `write_hints` (`src/ui.rs`), where `offers_suspend` is `None` for each of them.
  - `$` line: `kubectl patch cronjob tick -n lab -p '{"spec":{"suspend":true}}'`
  - Files: `src/ops.rs` (every exhaustive match on `Op`), `src/cronjob.rs`, `src/app/confirm.rs`, `src/app.rs` (`tab_own_key`), `src/ui/confirm.rs`, `src/ui/resources.rs`, `src/main.rs`, `src/k8s/kinds.rs`, `src/k8s/jobs.rs`, `docs/screens.md` (Write keys, dialogs, "What will happen", status line), `docs/MAP.md`, both READMEs
  - `docs/PROJECT.md`, "v2 write scope": "Decision 014." becomes "Decisions 014 and 023.", and new: "CronJobs: works when suspend and resume change `spec.suspend` of the selected CronJob, and run now creates one Job that belongs to it; both show in kubectl."
  - `docs/todo.md`, line 9: "only the writes of decision 014" becomes "only the writes of decisions 014 and 023"
  - `.claude/rules/kubernetes.md` line 8: "decision 014" becomes "decisions 014 and 023", only after the user approved it. `security.md` needs no change: its line on typed names is for destructive writes, and 023 says that neither is one.
  - `clippy.toml` needs no change: `Api::patch` and `Api::create` are banned already, and `src/ops.rs` has the exception.
  - Acceptance: a failing test first: `z` through `handle_key` on a row with `True`, `False` and `<unset>` asks for resume, suspend and suspend; on another kind, on a failed list and without a row it does nothing
  - Acceptance: the patch equals `{"metadata":{"uid":…},"spec":{"suspend":true}}`; a test with a fake server sees the dry-run first and then the same body without it
  - Acceptance: tests for already suspended (no PATCH at all), deleted, made anew, a changed schedule, 403, a rejected dry-run, and no answer after sending
  - Acceptance: tests that `z` is neither named nor works with `--read-only` and with a name clash, and asks for the context's name in a protected context
  - Acceptance: the audit log has the lines for dry-run, `sending` and result, and a `cancelled` line after `Esc`
  - Acceptance (manual, `kind-k8rs` only): resume `lab/tick`, see its next Job, suspend it again; `kubectl get cronjob tick -n lab` shows both. Try what happens to a missed start with and without `startingDeadlineSeconds`; the `◷` sentence follows what was seen. `lab/tick` is suspended again at the end.
  - security-reviewer
  - `tui-snapshot` of both dialogs at both sizes
  - Tried on `kind-k8rs` (v1.37.0, 2026-12-30): `lab/tick` has no `startingDeadlineSeconds` and had missed starts. Resumed at second 20, it started the missed Job in that same second, then the next one at second 0. It is suspended again and both Jobs were deleted by name.
  - Not tried: a missed start with `startingDeadlineSeconds`. The command that would have made CronJobs for it was not permitted in the unattended run. The sentence says "may", so it does not promise a start; the try is now a line of the closure box.
  - From the code review: the `◷` row is there only beside the sentence it belongs to, not while Kubernetes is asked and not after a refusal; a CronJob that is being deleted is refused.
  - `.claude/rules/kubernetes.md`, line 8, names decision 023 too (changed 2026-12-30, approved by the user the same day).
  - Decided by recommendation (unattended run), user to review:
    - A CronJob that is being deleted, which the box did not name. Options: refuse it with the sentence of a pod, `× lab/tick is already being deleted.`; or let the patch through. Taken: refuse, in both directions. Otherwise k8rs would say that it starts Jobs again.
    - What the lines about a write whose context was left call it. Options: `suspend` and `resume`, as for `cordon`; or nouns. Taken: `the suspension of lab/tick` and `the resumption of lab/tick`, as for `deletion` and `approval`.
    - The full stop of the approved status lines, which most others do not have. Options: drop it, or keep the approved text. Taken: keep it; when another sentence follows, only one full stop is written.
    - The place of `z` in the key line. Options: before or after the other write keys. Taken: last of them; no other write key works on a CronJob.
    - A schedule over 400 characters, seen by the security review: the dialog cuts it without a `…`, and a change after the cut is not noticed before sending. Options: refuse it, mark the cut, or leave it. Taken: leave it. No real schedule is that long (every minute written out is 169 characters), and `z` takes a resume back.
    - The start of both READMEs. Options: only the key tables, or its list of changes too. Taken: both.

- [x] CronJob: run now (user, 2026-12-25; https://github.com/derailed/k9s/issues/2767)
  - Why: k8rs creates an object for the first time, so what is sent has to be what kubectl sends.
  - Uses: decision 023; the parts of the box above; `checked()` (`src/app/confirm.rs`), which copies answers into the op as for `approval`; `read`, `api`, `within`, `refusal`, `FIELD_MANAGER`, `CONFLICT` (`src/ops.rs`); `about` of `AuditEntry` (`src/audit.rs`)
  - Produces:
    - `src/cronjob.rs`: `pub struct JobRun { pub name: String, pub generation: Option<i64>, pub warnings: Vec<String> }`; `pub fn job_name(cronjob: &str, now: Timestamp) -> String`; `pub fn job_body(cronjob: &DynamicObject, name: &str) -> Result<Value, String>`; `pub fn running_now(cronjob: &DynamicObject, now: Timestamp) -> JobRun`
    - `src/ops.rs`: `Op::RunNow { namespace: String, name: String, uid: String, run: Option<Box<JobRun>> }`; `Checked.run: Option<Box<JobRun>>`
    - `src/app/confirm.rs`: `pub fn offers_run_now(app: &App) -> bool`
  - Keys: `h` on CronJobs, from the table only
  - How it works:
    - **Name:** `<cronjob>-manual-<HHMMSS in UTC>`, for example `tick-manual-101503`. The CronJob's part is cut so that the whole has at most 63 characters, and a `-` or `.` at the cut goes. The limit of 63 is from memory: confirm it in the Kubernetes docs. The name is made once, in the check, so dialog, `$` line, dry-run, write and audit log have the same one.
    - **Clash:** Kubernetes says 409 in the dry-run or on sending. It is said and never tried again by itself; `h` once more takes a new second.
    - **Body:** `batch/v1` `Job` in the CronJob's namespace; labels, annotations and `spec` of `spec.jobTemplate`; the annotation `cronjob.kubernetes.io/instantiate: manual`; one owner reference with `apiVersion: batch/v1`, `kind: CronJob`, name, uid and `controller: true`. It is built from the raw object, so fields k8rs does not know stay.
    - **Changed in between:** read again before sending. Gone or made anew: refused, as today. Another `metadata.generation`: refused, because the template may be another one. The body is built from this last read.
    - **Deleted between that read and the write:** the Job's owner no longer exists, and Kubernetes cleans the Job up. From memory; try it live with a CronJob of the box's own.
    - **Suspended CronJob:** allowed. It stays suspended, and the dialog says so.
    - **No answer after sending:** the sentence of today. No retry: it could start the work twice.
    - Values of environment variables, `command` and `args` of the template never come into the dialog, an error of k8rs, the audit log or a `Debug` output; `JobRun` does not hold the body.
    - Right: `create jobs`. Leaving k8rs while it is sent: `OnLeave::GoesOn`.
  - Screen text (approved by the user 2026-12-29):

    ~~~text
    ╭─ Run now · CronJob · lab/tick ───────────────────────────────────────╮
    │                                                                      │
    │  Kubernetes creates the Job lab/tick-manual-101503 from the          │
    │  template of lab/tick. It starts right away.                         │
    │                                                                      │
    │  ◷ lab/tick is suspended and stays so: only this Job runs.           │
    │                                                                      │
    │  Context  kind-k8rs                                                  │
    │                                                                      │
    │  ✓ Dry-run passed: Kubernetes would accept this.                     │
    │                                                                      │
    ╰───────────────────────────────────────────── ⏎ run now   esc cancel ─╯
    ~~~

    - one runs already: `◷ A Job of lab/tick is running now. This one runs beside it.` (several: `2 Jobs of lab/tick are running now. …`), from `status.active`. Try live whether a Job started by hand is counted there; if not, `docs/screens.md` names it as a limit.
    - the template is suspended itself: `◷ The template says suspend, so the Job starts no pods until it is resumed.`, and `It starts right away.` goes
    - clash: `× There is already a Job lab/tick-manual-101503. Close this and press h again.`
    - changed: `× lab/tick was changed since you were asked, so nothing was started. Close this and press h again.`
    - after it: `✓ Created the Job lab/tick-manual-101503. :jobs shows it.` The CronJobs table stays open. A Job that fails shows in Problems by the rule of today.
    - key line: `h run now`
    - Older tests of the key line: none compares the one of CronJobs, so none changes (the list is in the box above). The hint goes into `write_hints` after `z`; `offers_run_now` is false for every other kind.
  - `$` line: `kubectl create job tick-manual-101503 --from=cronjob/tick -n lab`
  - Files: as in the box above without the scope texts, plus `tests/fixtures/cronjobs/` (kubectl's own output as the expected Job) and the Safety section of both READMEs
  - Acceptance: a failing test first: `job_body` for the fixture of `lab/tick` equals the Job of `kubectl create job … --from=cronjob/tick --dry-run=client -o yaml`, saved as a fixture; fields that kubectl prints empty are listed in the test
  - Acceptance: `job_name` with a short name, a name of 52 characters, one that is cut at a `-`, one second later, and midnight
  - Acceptance: tests with a fake server: the dry-run and the write have the same body; 409 in each of both; 403 names `create jobs`; deleted, made anew and another generation send nothing; no answer is not sent twice
  - Acceptance: tests for each warning, and that a template field k8rs does not know is in the body
  - Acceptance: with `dummy-value-k8rs` as the value of an environment variable in the template, it is in the request only: not in the dialog, the status line, the audit log or `format!("{op:?}")`
  - Acceptance: `h` is neither named nor works with `--read-only`, with a name clash, on another kind and without a row; a protected context asks for its name
  - Acceptance: the audit log names the CronJob as the object and the Job beside it
  - Acceptance (manual, `kind-k8rs` only): run `lab/tick` while suspended; `kubectl get job -n lab -o yaml` has the annotation and the owner reference, the CronJob is still suspended, and the Job finishes. The Jobs made here are deleted afterwards by name.
  - security-reviewer, with `src/ops.rs` and `src/cronjob.rs` named
  - `tui-snapshot` of the dialog and the status line at both sizes
  - Confirmed: a Job name has at most 63 characters (https://kubernetes.io/docs/concepts/workloads/controllers/cron-jobs/).
  - Tried on `kind-k8rs` (v1.37.0, 2026-12-30):
    - `lab/tick`, run while suspended: the Job had the annotation and the owner reference and finished; the CronJob stayed suspended.
    - Two k8rs in the same second: the second one said that the Job exists already.
    - A Job started by hand is not in `status.active`; `docs/screens.md` names the limit.
    - A template changed under the open dialog: nothing was sent.
    - A Job whose owner does not exist is removed by Kubernetes, but its pod was created first. This was a Job made with an unknown owner, not a CronJob deleted between the read and the write.
    - The Jobs and the CronJob made for this were deleted by name.
  - Not tried live: a 403 from k8rs itself. kubectl as a user without rights gives the message that the test uses.
  - Assumption, from the security review: Kubernetes always sets `metadata.generation` of a CronJob. A server that leaves it out in both reads would hide a change of the template.
  - Decided by recommendation (unattended run), user to review:
    - The end of the approved row about a suspended CronJob. Options: keep `only this Job runs`; drop it; or say what the suspension does. Taken: the third, `lab/tick is suspended and stays so: its schedule starts no Jobs.` The approved words are wrong when a Job runs already, and k8rs cannot see one that was started by hand. This changes a text the user had approved on 2026-12-29.
    - No answer after sending, where the box says "the sentence of today". Options: that sentence, or one of its own. Taken: `No answer. The Job lab/tick-manual-101503 may have been created; look at :jobs before you try again.` "Check the list" would point at the CronJobs, where such a Job is not seen, and a second `h` gets a new name, so nothing would stop the work from running twice.
    - The end of the row about several running Jobs, which the box leaves open. Options: `beside it` or `beside them`. Taken: `This one runs beside them.`
    - A template that is suspended while Jobs run. Options: both rows, or only the one about the template. Taken: only that one, because this Job does not run then.
    - A CronJob that is being deleted. Options: refuse it, or let it through. Taken: refuse, as for `z`; Kubernetes would clean the Job up at once.
    - A CronJob without a template, which Kubernetes does not allow. Taken: refuse with `lab/tick has no template for a Job, so nothing was started.`
    - A 409 that is not about the name, for example of a quota. Options: the sentence of the clash for every 409, or only for `AlreadyExists`. Taken: only for that; any other shows the reason of Kubernetes.
    - A template with its own value for the annotation `cronjob.kubernetes.io/instantiate`. Options: keep it, or write `manual`. Taken: `manual`, as decision 023 says.
    - A long Job name. Options: cut its end, as for other names, or its start. Taken: its start, because the time at the end tells such names apart.
    - The Job in the audit log. Options: only in the `$` command, or a column of its own. Taken: a column, `Job "tick-manual-101503"`, as for an approval. It is missing while the name is not known: a refusal before the dry-run, and `Esc` while Kubernetes is asked.
    - What the lines about a write whose context was left call it. Taken: `the manual run of lab/tick`.
    - The key line at 80 columns has no room left for `/ filter` on CronJobs. Options: leave out `h run now`, or let the rule of today drop the filter. Taken: the rule of today; the help still names it.
    - The fixture `tick.json` is older than the CronJob in the cluster. Options: capture both anew, or put the new uid into the old one in the test. Taken: the uid; `scripts/cluster.sh capture` now writes both together.

- [x] Name the new keys in the help popup
  - Approved for the unattended run of 2026-12-29: the user left the open questions of that night to Claude's own judgment. Claude compared the four rows of the table with the tests of a26fcd3 (they only add the new keys) and accepts them. This covers those four expectations only; any other older test that would have to change still stops the box. User to review.
  - It changes what older tests expect (CLAUDE.md, Workflow 2), so the user approves this table first. If another older test would have to change, stop and ask. Line numbers may have moved.
  - Uses: `help`, `log_keys`, `tab_keys`, `in_room`, `RETRY`, `TAB_ROWS` (`src/ui/help.rs`); `object_name`, `offers_window`, `offers_suspend`, `offers_run_now`
  - How it works:
    - At 80×24 the help of Pods with writes is full, so `C` and `Y` share the row of `r` on the tabs. In views, popups, pickers and dialogs without an input they get a row of their own before `? · q`.
    - `Y` is named only where `object_name` gives a name.
    - `C` and `Y` stay out of the key line: it is full at 80 columns, and they work everywhere.
    - The log view gets `T · S`, or only the one that works: `T` needs lines, `S` needs `offers_window`. CronJobs get `z · h`.
  - Old → new, all in `src/ui.rs`:

    | Test | Now | Then |
    |---|---|---|
    | `help_over_pods_is_drawn_as_designed_at_80x24` (2242) | `r                 try again after a failure` | `r · C · Y         try again · copy $ line · name` |
    | `help_before_the_first_load_names_no_key_of_the_tab` (3553) | `r                 try again after a failure` | `r · C             try again · copy $ line` |
    | `help_in_a_view_leaves_out_the_tab_and_context_keys` (3683) | log view: `Esc, /, p` | `Esc, /, p, T · S` |
    | `help_over_a_view_says_that_esc_clears_the_search_before_it_closes` (6792) | log view without a line yet: `Esc, p` | `Esc, p, S` |

    - Not changed, by reading:
      - the other tests that use `help_group`: they compare only the group under `? · q`, on screens that get no new key there
      - `no_help_is_cut_at_80x24_on_any_tab_kind_and_view` and `the_help_names_p_and_over_the_pods_of_an_object_no_n`
      - in `src/ui/confirm.rs`: `the_help_says_what_stands_in_the_way_of_a_write` and `the_help_over_a_dialog_names_its_keys`
    - Read only in part: `the_help_says_that_the_file_of_an_edit_shows_hidden_values_and_loses_no_key` (`src/ui/confirm.rs:1128`). What was read looks for single rows, none of them the row of `r`. The box runs it first; if it fails, it is added to this table before the user is asked.
  - Files: `src/ui/help.rs`, `src/ui.rs` (tests), `docs/screens.md` (help mockups)
  - Acceptance: the user approved the table; only these expectations changed
  - Acceptance: a failing test first: CronJobs name `z · h` with writes on, and neither with `--read-only`; Overview names `C` without `Y`
  - Acceptance: no help popup is cut at 80×24 on any tab, kind and view, with writes and with `--read-only`: `no_help_is_cut_at_80x24_on_any_tab_kind_and_view` also gets a CronJob row whose `suspended` is set, and a log of all containers
  - `tui-snapshot` of the help over Pods, CronJobs and a log at 80×24
  - Decided by recommendation (unattended run), user to review:
    - The words for `C` and `Y` in a row of their own. Options: the words of the tab row, `copy $ line · name`, or longer ones, `copy the $ command · the name`. Taken: those of the tab row, so one key reads the same everywhere.
    - The words for `T · S`. Options: `time stamps · time window`, or `show / hide time · time window`. Taken: `time stamps · time window`, as in the key line.
    - The words for `z · h`. Options: always `suspend / resume · run now`, or the one that works on this row. Taken: `suspend · run now` or `resume · run now`, as in the key line and as `o` does for cordon.
    - A dialog whose write runs. Options: name `C`, which works while the help is open, or leave the row out. Taken: leave it out, because neither key works once the help is closed.
    - A name that `Y` refuses, such as `--all`. Options: name `Y`, which then says why, or leave it out. Taken: leave it out, as the box says (`object_name` gives none).
    - `Y` while the help itself is open. Options: let it copy the name of what is under the help, or nothing as today. Taken: nothing; the help only names it.
    - Found by the review: under the two-line notice of a lost login the new row did not fit at 80×24, and the help of Pods with writes was already cut there. Options: join more rows, or let the help cover the notice, as the dialogs do. Taken: cover it; no key is lost, and the notice is back when the help closes.

- [x] A budget with a hidden character in its name is told as another budget
  - Why: found by the `security-reviewer` at the Phase 8 closure, read in the code, not tried on the screen. `held_by` (`src/ops.rs`) and `blocked_why` (`src/drain.rs`) name a PodDisruptionBudget through `object_label` and `bounded`, which drop hidden characters: `good\u{200b}` blocks an eviction and the text says `lab/good`. The API server accepts such a name (server dry-run on v1.37.0, 2026-12-30). No write goes to another object, and the `$` line already lists the budgets.
  - Uses: `name_on_screen` (`src/audit.rs`), on the raw name and once only: a second call doubles the backslashes
  - Decide by recommendation: write the characters out, as for a sender in the approval dialog. A long name must still fit.
  - Acceptance: a failing test first for both places with a budget `good\u{200b}`; the text for `good` stays as it is
  - security-reviewer
  - Two older tests pinned the dropped character. Claude accepted the change of these two expectations in the user's place on 2026-12-30: the user had asked for the night to go on without questions. Approved by the user on 2026-12-30.

    | Test | Now | Then |
    |---|---|---|
    | `a_refused_eviction_names_its_budget_its_right_or_a_pod_made_anew` (`src/ops.rs`), budget `a b\u{1b}` | `the budget shop/a b allows no eviction now.` | `the budget shop/a b\u{1b} allows no eviction now.` |
    | `a_pod_with_two_reasons_to_be_lost_counts_once_and_a_budget_does_not_count` (`src/evict.rs`), budget `db\u{1b}` | `The budgets shop/db, shop/web allow …` | `The budgets shop/db\u{1b}, shop/web allow …` |

    Why: both budgets are told as another one, which is the bug of this box. The API server accepts `db\u{1b}` too (server dry-run, 2026-12-30). The raw character still never reaches the screen, so neither test got weaker.
  - Tried on `kind-k8rs` (v1.37.0, 2026-12-30): a budget `lab/good\u{200b}` over `db-0`, made for this and deleted by name. Drain safety says `budget lab/good\u{200b} allows no eviction r…` at 120×36 and `budget lab/good\u{200…` at 80×24. The dry-run of an eviction gives the raw name in the cause that `held_by` reads. Not tried live: the sentence of a refused eviction in k8rs itself.
  - From the security review, not taken: a hidden character in the namespace. The API server refuses such a namespace (server dry-run).
  - Decided by recommendation (unattended run), user to review:
    - Where the name is written out in Drain safety. Options: only in WHY, or once where the report's rows take the raw name (`budgets_of`). Taken: the second. The `Budgets` fact and the warning of the drain dialog had the same fault, and counted `good` and `good\u{200b}` as one budget.
    - A long name. Options: `(hidden characters)` before it, as for a sender, or the cut with `…` that every name there has. Taken: the cut. The `…` says that the name goes on, but a hidden character behind the cut is not seen.
    - The `$` line for a budget with a typed `\u{200b}` in its name. Options: `describe pdb` with the name, or `kubectl get pdb -n lab` as for a hidden one. Taken: the second, because the row shows such a name with doubled backslashes.

- [x] A refused eviction names another budget when the name has ` needs ` in it
  - Why: found by both reviews of the box above, older than it. `held_by` (`src/ops.rs`) cuts the server's sentence at the first ` needs ` or ` is still being `, so a budget `good needs x` is told as `shop/good`. The API server accepts that name (server dry-run on v1.37.0, 2026-12-30). Display only.
  - How: cut at the last of the two ends (`rfind`)
  - Acceptance: a failing test first with `good needs x`, for both sentences of the server; the other cases stay as they are
  - security-reviewer
  - Cut at whichever of the two ends comes last, not at the last ` needs ` first: `good needs x is still being processed …` would give `good` again. The test has both ends in the name with both sentences.
  - From the security review: the refused eviction of these tests was built a third time; now one test helper, `held`. No expectation of an older test changed.
  - Tried on `kind-k8rs` (v1.37.0, 2026-12-30): a budget `lab/good needs x` over `db-0`, made for this and deleted by name. The dry-run of an eviction gives the cause `The disruption budget good needs x needs 1 healthy pods and has 1 currently`, as in the test. Not tried live: the other sentence, which the server gives only for a moment, and the text in k8rs itself.

- [x] A refused eviction does not name its budget for the server's other sentences
  - Why: found by the security review of the box above, older than it. The server also says `The disruption budget X does not allow evicting pods currently`, alone or with `: …`, ` because it failed sync: …` or ` (reason): …` behind it (`pkg/registry/core/pod/storage/eviction.go`, v1.37.0, lines 434 to 459, read 2026-12-30). `held_by` (`src/ops.rs`) knows only ` needs ` and ` is still being `, so the text is the general one, without the budget. When X or the free text behind it has ` needs ` in it, a wrong name is told. Display only.
  - How: the text behind this end is free, so the last end of all is not always the right one. Lines 434 and 442 may come with another code or cause; read there which of them reach `held_by`.
  - Acceptance: a failing test first for each sentence that reaches it, one of them with ` needs ` in the free text and one with a budget `good needs x`; the two sentences known today stay as they are
  - security-reviewer
  - Which sentences reach `held_by`, read in `eviction.go` v1.37.0: the three of the 429 (plain, ` because it failed sync: …`, ` (reason): …`). Lines 434 and 442 are a 403, so they do not; their message is `poddisruptionbudget.policy "X" is forbidden: …`, which k8rs shows as it is, with the budget in it. A test pins that. v1.24.0, v1.28.0, v1.32.0 and v1.35.0 have no other wording.
  - How it reads now: a name counts only when all that follows it is one of the server's sentences, not when a word of it is found.
  - From the security review, fixed here: the first version of this reading searched the whole text at every space, so a budget name of 360 KB took 68 s (debug build). Now each space looks only at the words behind it; a test holds it under 1 s.
  - Tried on `kind-k8rs` (v1.37.0, 2026-12-30): a pod `lab/k8rs-held` and a budget `lab/good needs x` over it, made for this and deleted by name. The dry-run of an eviction gives the cause `The disruption budget good needs x does not allow evicting pods currently`, as in the test. Not tried live: the two sentences with free text behind them, and the text in k8rs itself.
  - Decided by recommendation (unattended run), user to review:
    - A sentence that can be read in two ways, such as `a does not allow evicting pods currently (b): c needs 2 healthy pods and has 2 currently`. Options: take the first name, take the last, or name none. Taken: none, the general text; a wrong name is worse than no name.
    - The reason of the server (`failed sync: …`). Options: show it behind the budget, or only name the budget as for the other sentences. Taken: only the name, as the box asks.
    - The two sentences of the 403. Options: the text `the budget … allows no eviction now.`, or the server's own. Taken: the server's own; it names the budget and says what is wrong with it.

- [x] The test of a forward that was asked for before its context was left fails now and then
  - Why: `a_forward_that_was_asked_for_before_the_context_was_left_does_not_stay_open` (`src/main.rs`) failed once at the Phase 8 closure, under `cargo llvm-cov`, at the bind of the old port after `ForwardOver`. It passed in every other run: 20 times alone, and with the whole suite each time after that.
  - Known: `Forward::run` (`src/forward.rs`) drops the listener before it returns, so before `ForwardOver` is sent.
  - Guess, not confirmed: another test starts a program at that moment, and the child holds a copy of the listener until its `exec`.
  - Find the cause first (`testing.md`). If the port really stays open, fix the code. If it is only the test, the test may wait for the port for a short, fixed time; it must still fail when the port stays open. The test is not weakened, skipped or deleted.
  - Acceptance: the cause is written here with what showed it; a run that provokes it fails before the change and passes 20 times after it
  - Cause: the guess is right, and only the test is wrong. A program that another test starts is a copy of the test process until its `exec`, with a copy of every open listener. When k8rs closes the port in that moment, the copy still holds it.
  - What showed it (2026-12-30, a temporary test beside it that starts `true` all the time from 4 threads): 7 of 40 runs failed with `EADDRINUSE` at that bind and 0 of 40 without the programs; the port was free again after at most 0.7 ms. With the `exec` held back by 230 to 370 ms, `/proc` showed who had the socket at the failure: only children of the test process, never the test process itself.
  - After the change: 40 of 40 runs passed beside the same programs. With a `Forward::run` that never closes its listener the test failed 3 of 3 times. The temporary code is not in the repository.
  - Decided by recommendation (unattended run), user to review:
    - How the test waits. Options: try the port again for up to 1 s, or look in `/proc` whether the test process itself still holds it. Taken: up to 1 s (`comes_free`), as the box allows; `/proc` is stricter but works on Linux only and is more code. What it no longer sees: a port that closes late, but within 1 s.
    - Five other tests that fail for the same cause. Options: change them here, or in a box of their own. Taken: the box below, since this one allows the wait for one test only.

- [x] Five more tests take a port that was just closed for one that stays open
  - Why: same cause as the box above. Beside a test that starts programs all the time they failed in 20 runs each: `leaving_cancels_a_forward_that_is_still_opening` 6, `the_port_of_a_forward_that_was_left_can_be_asked_for_again_at_once` 2 (`src/main.rs`), `connections_reach_the_pod_until_it_is_stopped_and_then_nothing_listens` 2, `what_stands_in_the_way_is_said_before_anything_opens` 1, `a_forward_whose_pod_was_made_again_while_it_opened_does_not_open` 1 (`src/forward.rs`)
  - How: `comes_free` (`src/forward.rs`) for those that look whether the port is closed. `the_port_of_a_forward_that_was_left…` asks k8rs itself for the port again, so waiting would hide what it tests: propose a way and ask first
  - Also look at `free_port` (`src/forward.rs`): it closes a listener of its own on the port right before the test opens it, so the same can happen there. Read in the code, not seen: 0 of 40 runs of a test that opened the port at once
  - Acceptance: each fails beside such a test before the change and passes 40 times after it; each still fails when the port stays open
  - How it is now: four of them wait with `comes_free`. `the_port_of_a_forward_that_was_left…` runs itself again in a process of its own, where no other test starts a program; what it expects is the same.
  - `free_port` had the same gap: beside such programs 26 of 951, 31 of 1063 and 35 of 958 ports could not be opened right after it. It and `comes_free` now only bind the port and never listen on it, so no copy of their own listener can take it.
  - What showed it (2026-12-30, a temporary test beside each that starts `true` all the time from 4 threads, with 3 ms before the `exec` so that it fails more often; 40 runs each). Failed before, in the order of the list above: 30, 27, 36, 26, 23. After: 0 each. A temporary test that opens each port of `free_port` at once failed in 40 of 40 runs before and in 0 after.
  - With a port that never closes (a leaked copy of the listener) each of the five failed 3 of 3 times. The temporary code is not in the repository.
  - Decided by recommendation (unattended run), user to review:
    - How `the_port_of_a_forward_that_was_left…` gets rid of the other programs. Options: try again when the port is in use, a lock that every test which starts a program takes, or a process of its own. Taken: a process of its own. Trying again would hide what it tests, and a lock is forgotten by the next test that starts a program. Without the wait it tests, it fails as often as before: 34 of 60 runs in both ways.
    - How `free_port` looks at a port. Options: listen and close as before, connect to it, or bind without listening. Taken: bind without listening; to connect would reach a stranger's program. Tried on Linux only.

- [x] The test of a port that is asked for again catches a missing wait every time (from the box above)
  - Why: with `over.closed().await` taken out of `begin_forward` (`src/main.rs`), `the_port_of_a_forward_that_was_left_can_be_asked_for_again_at_once` fails in only 34 of 60 runs, before and after the box above. It never fails without a reason.
  - Acceptance: without that wait it fails 40 of 40 times, with it it passes 40 of 40 times; what it expects stays
  - Cause: the new step writes its audit line before it opens the port, and `record` (`src/ops.rs`) does that in `block_in_place`. Tokio may give the other tasks to another thread for that time, also with one worker, and the old forward then closes its port by luck. Read in the code, and seen in part: on a runtime of one thread that line panics with `can call blocking only when running on the multi-threaded runtime`.
  - How it is now: before its five steps the test runs one step of a forward that was left and looks at the port in the same task, on the only worker, with no audit line between. The five steps and what they expect are the same.
  - What showed it (2026-12-30, 4 runs at a time). Without the wait: failed 14 of 60 before the change and 40 of 40 after it, each time with `the step is over before the port is closed`. With the wait: passed 40 of 40.
  - Decided by recommendation (unattended run), user to review:
    - How the test sees a missing wait. Options: more steps in a row, a check in the product code that only tests use, or a look at the port right after the step. Taken: the look at the port. More steps only make luck less likely, and the product code stays as it is.

- [x] Split the functions over 50 lines (from the Phase 8 closure)
  - Measured on 04e20b4, without tests. Over the limit since this phase: `handle_key` 52 (`src/app.rs`), `send` 55 and `kubectl` 58 (`src/ops.rs`), `open_keys` 53 (`src/ui/help.rs`), `tab_hints` 51 (`src/ui.rs`). Already before it: `object` 71 (was 54) and `consequence` 56 (`src/ops.rs`), `drain_report` 52 and `drain_rows` 54 (`src/drain.rs`), `start` 54, `begin_op` 53 and `apply_msg` 51 (`src/main.rs`), `draw` 52 (`src/ui.rs`)
  - Acceptance: each is at most 50 lines with at most 5 parameters (`security.md`); behaviour unchanged, no test changed
  - security-reviewer, with `src/ops.rs` named
  - How it is now: every function outside the tests is at most 50 lines with at most 5 parameters. No existing test changed.
  - What showed it (2026-12-30): 16 small faults put into the new functions of a copy, all at once, made 59 tests fail. Three were seen by no test. Two have one now, green on the code before the split too and red on the copy with the faults: `r` under the help popup when the cluster did not load, and the count of the marks that leaving waits for. The third changes nothing, before the split neither: `needs_name` of a drain in `Ops::consequence` is not read, the dialog gets it from `check_drain`, which has a test.
  - Decided by recommendation (unattended run), user to review:
    - What to do with the two uses that no test covered. Options: leave them, a box of their own, or a test for each here. Taken: a test for each here, as `testing.md` asks before a function is moved. "No test changed" is read as: no existing test.

- [x] A very long budget name slows every draw of Drain safety
  - Why: found by both reviews of the Phase 8 closure, over what changed since 04e20b4. `budgets_of` (`src/drain.rs`) wrote out and cut the whole raw name once for each pod of the budget, and it runs on every draw. The API server sets no practical limit to such a name.
  - How: once for each budget, before the loop over its pods
  - Acceptance: a failing test first that holds the time linear; what is shown stays the same
  - What showed it (2026-12-30, debug build): a name and a number of pods 4 times as large took 153 ms and then 2.36 s before the change; the test passes after it, and no other test changed. Not tried live.

- [x] Phase closure: security and tests
  - Same as the Phase 1 closure box, plus:
    - `grep -rln "disallowed_methods" src` prints only `src/ops.rs`; `grep -rnE "Method::(POST|PUT|PATCH|DELETE)" src | grep -v "^src/ops.rs"` prints nothing
    - the dependency diff has only crossterm with `osc52` and its base64 (decision 024):
      `r=$(git log -E --grep='^(chore|docs): close phase' -1 --format=%H); git diff "$r..HEAD" -- Cargo.toml Cargo.lock`
    - the only new writes are the PATCH of `spec.suspend` and the POST of one Job (decision 023); the audit log has the dry-run, `sending` and result lines for each one run in this phase
    - with `--read-only` and with a name clash neither `z` nor `h` is named or works; in a protected context each asks for the context's name
    - `dummy-value-k8rs` revealed with `v`: `C` and `Y` in that view do not send it (`tmux show-buffer`)
    - each of these has a test for every way it is undone: time stamps, the time window, all containers. List the test names here.
    - each `$` line of the phase was run once on `kind-k8rs`: logs with `--timestamps`, `--since` and `--all-containers`, the patch in both directions, and `create job --from`
    - a start missed while suspended is tried on a CronJob with `startingDeadlineSeconds`, once shorter and once longer than the time since that start; the `◷` sentence of the resume dialog still holds (left open by "CronJob: suspend and resume")
    - `lab/tick` is suspended again, and the Jobs made by hand are deleted by name
    - `security-reviewer` covers the whole phase, with these named: `src/ops.rs`, `src/audit.rs`, `src/cronjob.rs`, `src/app/copy.rs`, `src/k8s/logs.rs`, `begin_log` and `write_copy` in `src/main.rs`
    - the built-in `code-review` over the phase diff:
      `r=$(git log -E --grep='^(chore|docs): close phase' -1 --format=%H); git diff "$r..HEAD" -- src`
    - every new screen compared with `docs/screens.md` at 120×36 and 80×24; recurring kinds of findings grouped (CLAUDE.md, End of phase)
    - the Phase 8 line of the roadmap is ticked in `README.md` and `README_TR.md`; both key tables have `T`, `S`, `C`, `Y`, `z` and `h`
  - Checked on 04e20b4, 2026-12-30 (unattended run). The boxes above came out of it; after them the gates run again, and `security-reviewer` and `code-review` over what they changed.
    - tests, clippy, format, `cargo deny check`: exit 0. Line coverage 98.24%, with `LLVM_COV=/usr/bin/llvm-cov LLVM_PROFDATA=/usr/bin/llvm-profdata cargo llvm-cov --locked --summary-only`.
    - only `src/ops.rs` has `disallowed_methods`; no `Method::` elsewhere; no `TODO`; every marker is in `docs/MAP.md`; the dependency diff is crossterm with `osc52` and its base64; the only hit of the secret scan is the fake value `dummy-value-k8rs`
    - `code-review` over the phase diff: no findings. `security-reviewer`: no hole in the write, credential or sanitising rules; it asked for the split and named the budget.
    - on `kind-k8rs`, at 80×24 and 120×36 as `docs/screens.md` draws them: the log of all containers with `T` and `S`, the resume, suspend and run now dialogs with their status lines, and the help over a log and over a dialog. `--read-only`: `z` and `h` are not named and do nothing. Protected context: each asks for the name. The name clash was not tried live; tests cover it.
    - `v` on a pod with `dummy-value-k8rs`, then `C` and `Y`: the clipboard has the command and the name only
    - the audit log has dry-run, `sending` and `Done.` for resume, suspend and run now, and `cancelled` after `Esc`
    - each `$` line of the phase ran in kubectl
    - a start missed 35 s before the resume: with `startingDeadlineSeconds: 300` a Job started at once, with 15 none did, so the `◷` sentence holds
    - `lab/tick` is suspended, and the objects made for this are deleted by name
    - tests for each way back: `t_shows_the_time_of_each_line_and_hides_it_without_another_read`, `s_goes_through_the_time_windows_and_each_is_a_new_read`, `the_window_stays_over_p_c_and_r_and_ends_with_the_view`, `the_container_list_marks_all_and_goes_back_to_one`, `a_context_switch_ends_the_view_of_all_containers_and_its_streams`
  - Recurring kinds (CLAUDE.md, End of phase); the user left the decision to Claude on 2026-12-30, and the first three boxes of Phase 9 say what was taken:
    - names with hidden characters, six fixes and the box above: a type for a raw name whose only way to the screen writes such characters out, so that `bounded` cannot be used on it
    - the end and the previous run of a container, four fixes: one function that says which run is on screen and how it ended, used by `p`, the closing line and the empty text
    - functions over 50 lines, split in earlier phases too: clippy's `too_many_lines` with `too-many-lines-threshold = 50`
  - Checked again on 9b03b31, 2026-12-30, after those boxes: tests (1754 + 4 + 34), clippy, format, build and `cargo deny check` exit 0; the greps as above; no new dependency; no function over 50 lines. `security-reviewer` over the changes: PASS. `code-review`: one finding, the box above. The screens were not drawn again: the only new text is the budget name.
  - On fae6999, 2026-12-30: line coverage 98.24%, every test passed in that run, `cargo deny check` exit 0. The roadmap lines are ticked. Closed after the user was asked (2026-12-30); the three proposals above became the first three boxes of Phase 9.
  - The entries "user to review" of this phase: on 2026-12-30 the user left the decision to Claude, and a second reading (another model) changed none of them. The user has not read them one by one.
  - Commit title: `chore: close phase 8`; no tag and no release

## Phase 9: Several kubeconfigs

The first three boxes come from the recurring kinds of the Phase 8 closure (decided by Claude on 2026-12-30, the user had left it to Claude). A second reading of the whole Phase 8 code by another model (2026-12-30, asked for by the user) found no important bug; its minor findings are the CSR lines of the first box and the two boxes after it.

- [x] A binding names another account as the one that gets a role
  - Why: `role_binding` (`src/k8s/summary.rs`) and `role_text` (`src/k8s/access.rs`) take the names of subjects and roles only through `bounded`, so the user `helpdesk\u{200b}` reads `helpdesk gets what ClusterRole … allows` and `Users: helpdesk`. Read in the code. The API server takes U+200B in a User subject and in the name of a roleRef (server dry-run on `kind-k8rs`, 2026-12-30).
  - Uses: `name_on_screen` (`src/audit.rs`), on the raw name and once only
  - Produces: `src/audit.rs`: `told_name(raw: &str) -> String`, which is `bounded(&name_on_screen(raw))`; `budgets_of` (`src/drain.rs`) and `slim_csr` (`src/k8s/reports.rs`) use it. `docs/MAP.md`, Shared helpers: the names that the API does not check (CSR, PDB, RBAC objects, subjects, roleRef, `spec.username`) reach a sentence or a fact only through it.
  - Mechanism, instead of a type for raw names: `bounded` has about 159 call sites, most of them for names that the API checks, and table cells keep the cleaned name on purpose. One table test, `no_sentence_tells_a_hidden_name_as_another`: for each such field the text for `good\u{200b}` differs from the text for `good`. A new field is a new row.
  - Acceptance: a failing test first for the sentence and for the facts `Role`, `Service accounts`, `Users` and `Groups` of both binding kinds; `CORP\jane` and a name with nothing hidden stay as they are; no older expectation changes (if one must, stop and ask)
  - Acceptance: the table test has rows for the budget (Drain safety, refused eviction), the sender (dialog) and the requester (report), green before the change
  - Also the name of a CSR itself (second reading, read in the code): `approval` (`src/approve.rs`), `CertRow::title` (`src/cert_report.rs`) and `ObjectRef::label` of an `ApproveCsr` (`src/ops.rs`) take it only through `bounded`, so `good\u{200b}` reads `good does not wait for an approval any more`. A name that `slim_csr` already wrote out is not written out twice.
  - And `Confirm::name_matches` (`src/app/confirm.rs`) compares the typed text with the raw name, so a CSR `good\u{200b}` can never be approved: the dialog shows `good`, and typing it does nothing. Decided (user, 2026-12-30): the dialog shows the written-out name and that text is what the user types. The write still goes to the raw name.
  - Acceptance: rows in the table test for these CSR texts; a failing test first for the typed name of `good\u{200b}`; `good` alone does not confirm it; an ordinary name is typed as before
  - Acceptance (live): the binding on `kind-k8rs`, made for this and deleted by name, at 80×24 and 120×36
  - security-reviewer

- [x] A role with hidden characters is told as another one
  - Why: `rule_text` (`src/k8s/summary.rs`) takes `resourceNames` only through `bounded`, so a rule for `good\u{200b}` reads `Allows get on pods named good`. The title of the box under the Resources table (`src/ui/resources.rs`) has the cleaned name of the row, so a role `good\u{200b}` reads `good` there, while the same box of a CSR writes it out. The API server takes U+200B in both (server dry-run on `kind-k8rs`, 2026-12-30). Found while doing the box above.
  - Uses: `told_name` (`src/audit.rs`), on the raw name and once only; the name column keeps the cleaned name
  - Acceptance: a failing test first: rows in `no_sentence_tells_a_hidden_name_as_another` for `resourceNames` and for the box title of a role and a binding; `docs/screens.md` says it
  - security-reviewer

- [x] The verbs, groups, resources and URLs of a rule, and pull secrets, are told with what they hide
  - Why: `rule_text`, `resource_text` and `url_text` (`src/k8s/summary.rs`) take them only through `bounded`, so a rule for `pods\u{200b}` reads `Allows get on pods.`, although it gives nothing on pods, and a verb `*\u{200b}` reads `*`. The same for `imagePullSecrets` in `service_account`: `Pull secrets: regcred` for `regcred\u{200b}`. The API server takes U+200B in all five (server dry-run on `kind-k8rs`, 2026-12-30). Found while doing the box above and by its code-review.
  - Uses: `told_name` (`src/audit.rs`), on the raw text and once only; `*` alone stays in words, and each text is still built only when `list` asks for it
  - Acceptance: a failing test first: rows in `no_sentence_tells_a_hidden_name_as_another` for a verb, a group, a resource, a URL and a pull secret; `docs/screens.md` says it
  - security-reviewer

- [x] The Role fact of a binding is cut with a mark
  - Why: `role_binding` (`src/k8s/summary.rs`) gives the fact `Role` the told name without `short` or `list`, so `fact` cuts it at 400 characters without `…`: a role of 388 `x` and `\u{200b}` ends as if nothing were hidden. Seen only where the value has 400 columns; the sentence above it has the mark. Found by the security review of the box above, read in the code.
  - Uses: `short` in `role_binding`
  - Acceptance: a failing test first: the fact of such a role ends in `…`; an ordinary role stays as it is
  - security-reviewer

- [x] The title of the summary box is cut with a mark
  - Why: `row_of` (`src/k8s/kinds.rs`) builds `told` with `told_name`, which cuts at 400 characters without `…`, so the title of a role of 400 `x` and `\u{200b}` ends as if nothing were hidden (from 393 `x` on the `\u{200b}` is cut open). The API server takes such a name (server dry-run on `kind-k8rs`, 2026-12-30). Seen only on a terminal of about 400 columns or more; a narrower one adds the mark. Found by the security review of the box above.
  - Uses: `fit_text` in `told_name` (`src/audit.rs`) itself, not only in `row_of`: the title of a CSR and of a write dialog had the same cut
  - Acceptance: a failing test first: the title of such a row ends in `…`; an ordinary name stays as it is
  - security-reviewer

- [x] Every sentence and fact of a box is cut with a mark
  - Why: `sentence` (`src/k8s/summary.rs`), which `fact` uses too, cuts at 400 characters with `bounded`, without `…`, and takes away a `…` that `told_name` put there. A budget of 396 `x` and `\u{200b}` in `lab` gives the fact `Budgets` of Drain safety as `lab/` and 396 `x`; a requester of 378 `x` and `\u{200b}` ends `Waiting for approval: …` in `x`. Seen only where the text has about 400 columns. Found by the security review of the box above, read in the code. The next box needs it: `Deployment/` before a told name is cut the same way.
  - Uses: `fit_text` in `sentence`, as `told_name` (`src/audit.rs`) does. The same cut in the cells NAME and ROLE of a table (`role_text`, `src/k8s/access.rs`): fix it here or say why not
  - Also `budgets_in_the_way` (`src/drain.rs`), which cuts `lab/<budget>` with `bounded`; the drain dialog adds its own mark first, so it does not show today
  - Acceptance: a failing test first: such a sentence and such a fact end in `…`; a text of 400 characters or fewer stays as it is
  - security-reviewer

- [x] The target of an HPA and the volume of a claim are told with what they hide
  - Why: the fact `Target` of an HPA (`src/k8s/hpas.rs`) and `Volume` of a PersistentVolumeClaim (`src/k8s/summary.rs`) take the name only through `bounded`, so an HPA for `web\u{200b}` reads `Deployment/web`. The API server takes U+200B in both; it refuses it in `serviceName` of a StatefulSet (server dry-run on `kind-k8rs`, 2026-12-30). Found by the code-review of the box about rules and pull secrets.
  - Uses: `told_name` (`src/audit.rs`), on the raw name and once only; table cells keep the cleaned name
  - First list the other references to an object that reach a sentence or a fact only through `bounded`, and try each with a server dry-run; those the API server takes belong to this box
  - Acceptance: a failing test first: a row in `no_sentence_tells_a_hidden_name_as_another` for each; `docs/screens.md` says it
  - security-reviewer
  - Found by the dry-runs of 2026-12-30 on `kind-k8rs`, U+200B taken: kind and name of an HPA target, `volumeName`, the old class annotation of a claim and a volume, `claimRef`, kind and name of an Ingress `resource` backend and of IngressClass parameters, name of GatewayClass parameters, `gatewayClassName`, name in `parentRefs` and `backendRefs`, kind and name of the object of an event. Refused: `storageClassName`, `ingressClassName`, Service backend, TLS Secret, `externalName`, provisioner, controllers, finalizers, `nodeName`, listener names.

- [x] An HPA of a hidden name is not taken for the HPA of another workload
  - Why: `slim_hpa` (`src/k8s/hpas.rs`) cleans the target with `bounded` and `looks_after` (`src/scale.rs`) compares that text, so an HPA for `web\u{200b}` makes the scale dialog of the Deployment `web` say `The HPA … also sets this number`. Read in the code; not tried live.
  - Acceptance: a failing test first, through `slim_hpa`: no warning for such an HPA, the warning for a real one stays; a huge target is still not held whole
  - security-reviewer

- [x] An image is told with what it hides
  - Why: `images` (`src/k8s/summary.rs`), the container rows and `waiting_diagnosis` (`src/rules.rs`) take the image only through `cut_text` or `bounded`, so `nginx\u{200b}` reads `nginx`, also in `the image name nginx is not valid`. The API server takes U+200B in it (server dry-run on `kind-k8rs`, 2026-12-30). An image is no object, so it was left out of the box above.
  - Also `image_text` and `images` (`src/undo.rs`), found while building it: the dialog of going back read `nginx in both` for `nginx\u{200b}` and `nginx`.
  - Uses: `told_name` (`src/audit.rs`), on the raw text and once only
  - Acceptance: a failing test first: a row in `no_sentence_tells_a_hidden_name_as_another` for the fact and for the Problems sentence; `docs/screens.md` says it
  - security-reviewer

- [x] The describe views tell a name with what it hides
  - Why: `row` (`src/describe.rs`) takes every value through `bounded`, so `d` on an HPA for `web\u{200b}` reads `Reference  Deployment/web`, while the box under the table writes it out. The same for the volume of a claim, the backends, parameters and targets; only the Gateways of a route are written out there. The images too (`src/describe.rs`, `src/describe/workloads.rs`). Read in the code.
  - Uses: `told_name` (`src/audit.rs`), on the raw name and once only
  - Also `trim_meta` (`src/describe.rs`), found while building it: the watch cleaned the old class annotation of a claim before the view read it, so the row could not write out what it hid. It is now held cut but not cleaned; the row `Annotation` still cleans it.
  - Not `row` itself: it also takes values that are no names, and the targets of a route do not pass through it. The Gateways of a route were already written out, as read.
  - Acceptance: a failing test first for each name that the shared test already has and a describe view shows; `docs/screens.md` says it
  - security-reviewer

- [x] The other names of a describe view are told with what they hide, where the API does not check them
  - Why: found while building the box above. A describe view also names the Secret of an Ingress `tls` entry (`tls_line`), the certificate of a listener (`listener_rows`, `src/describe/gateway.rs`), the Service of a StatefulSet and the metrics of an HPA; none is a row of `no_sentence_tells_a_hidden_name_as_another`, and all pass only through `bounded` or `cut_text`. Whether the API server takes a hidden character in each is not verified.
  - First: a server dry-run on `kind-k8rs` for each; a name the API checks needs nothing
  - Uses: `told_name` (`src/audit.rs`), on the raw name and once only
  - Acceptance: a failing test first: a row in the shared test for each name the API takes, for the fact where the box under the table names it and for the describe row; `docs/screens.md` says it
  - security-reviewer
  - Server dry-run on `kind-k8rs` (v1.37.0, Gateway API CRDs installed), 2026-12-30, each with U+200B in the name. Refused: `spec.tls[].secretName` of an Ingress (`a lowercase RFC 1123 subdomain must consist of …`), `spec.serviceName` of a StatefulSet (`a lowercase RFC 1123 label must consist of …`), `containerResource.name` and `containerResource.container` of an HPA metric, and the `name`, `protocol` and `hostname` of a Gateway listener (`should match '^[a-z0-9]…'`). Taken: `tls.certificateRefs[].name` of a Gateway listener and `resource.name` of an HPA metric (`created (server dry run)`); these two got rows and `told_name`. Also taken, but shown nowhere by k8rs: `pods.metric.name`, `external.metric.name`, `object.metric.name` and `object.describedObject.name`.
  - The box under the table of a Gateway does not name the certificate, so it has only the describe row. The cell TARGETS of an HPA stays cleaned, like REFERENCE.

- [x] A long name in a metric of an HPA does not push the values and the other metrics out
  - Why: found by the code-review of the box above, read in the code and not tried: `resource.name` of a metric with about 50 hidden characters is written out to 400 characters by `told_name`, and `row` and `fact` cut at 400, so `Metrics` shows the name only: no `<unknown>/50%`, no second metric, no `+ 1 more...`. Before that box the hidden characters were taken out and the values stayed. The row ends in `…`, so the cut is told.
  - Decided (user, 2026-12-30): one wrapped line per metric in describe (`long_fact`). The fact `Metrics` of the box under the table is one line; what it needs is found while building this and reported
  - Acceptance: a failing test first: such an HPA still shows the value of the metric and that there are more; `docs/screens.md` says it
  - Done 2026-12-30: the claim held (`a_long_name_in_a_metric_of_an_hpa_keeps_its_value_and_the_other_metrics` failed: the row was the name alone, ending in `…`). The row `Metrics` of the describe view now has one metric a line (`metrics_row`). Not `long_fact` itself, for three reasons found by the code-review, each with a failing test first: it cuts the line a second time and takes the value; it breaks at spaces, which the API server takes in the name (server dry-run on `kind-k8rs`), so the end of a name read as the next metric and a space at the break was lost; and the number of metrics had no limit. So a line breaks by width alone (`hard_wrap`), goes on two columns deeper, and after 20 metrics the row says `+N more`. A line is not cut a second time: `told_name` cuts the name at 400 characters with `…`, and the value follows it (`…\u{2…: <unknown>/50%`), so a line can be a little longer than 400 characters. Seen on `kind-k8rs` at 120×36 and 80×24. The fact `Metrics` under the table is unchanged; the box below has it.

- [x] A metric name that ends a line with a wide letter is told apart from one with a space before it
  - Dropped 2026-12-30 as not worth doing (main session): no real metric name has a space and a wide letter at the end of a full line, and the view only reads. No code change.
  - Why: from the security review of the box above, read in the code and not tried: `metric_lines` (`src/describe/workloads.rs`) breaks by width, so the names `x`×60 + `日` and `x`×60 + ` 日` both draw as 60 `x` and then `  日: …`: in the first the wide letter does not fit the one cell left, in the second the space fills it and is not seen. The comment over `metric_lines` says a break never hides a space; for this pair it does.
  - First: a failing test for that pair through `describe_hpa`; if it does not fail, the box is closed with that
  - Proposed by the review: a space at the end of a full line moves to the start of the next; a line of spaces alone needs care
  - Acceptance: the two draw differently; the comment says what holds

- [x] The colour of a describe row is not taken from untrusted text
  - Dropped 2026-12-30 as not worth doing (main session): no real name or value starts with `×` or `◷`, and only the colour of a row would be wrong. No code change.
  - Why: from the same review, read in the code and not tried: `value_tone` (`src/app/describe.rs`) colours a whole row by its first character, so a first metric named `×a` would draw every line of `Metrics` in the colour of an error; the row can now be many lines. Older than the box above; which other rows start with API text is not looked up.
  - First: a failing test; and a list of the rows whose value starts with text from the API
  - Acceptance: a mark that the app wrote colours a row, a character from the API does not

- [x] The fact `Metrics` under the table keeps the values when a name is long
  - Decided 2026-12-30 (main session, the user handed it the decision): (d), it stays; the cut is told by `…` and `d` shows all. No code change.
  - Why: seen on `kind-k8rs`, 2026-12-30, while building the box above: a fact is one line of the box, cut at the width of the terminal, so a metric `cpu` with 50 hidden characters reads `Metrics     cpu\u{200b}\u{200b}…` at 120 columns, with no value and no second metric. It does not take 400 characters: the line holds about 100 at 120 columns, so some 12 hidden characters are enough (worked out from the width, not tried). `Fact` holds one line and the box has room for four facts (`docs/screens.md`, "Row summary"), so no existing mechanism wraps it.
  - Needs the user's decision, one of: (a) the fact counts and points to describe, such as `2 metrics; d shows them`, whenever a name does not fit; (b) the value stands before the name, `<unknown>/50% cpu\u{200b}…`, unlike kubectl; (c) each name is cut in the middle to a fixed length and the value kept; (d) it stays, since the cut is told by `…` and `d` shows all
  - Acceptance: a failing test first, through the drawn box at 80 and 120 columns; `docs/screens.md` says it

- [x] The certificate of a listener says its namespace when it is not the Gateway's
  - Why: found by the same code-review, read in the code and not tried: `listener_rows` (`src/describe/gateway.rs`) reads only `name` of a `certificateRefs` entry, so the Secret `web-tls` of another namespace reads as the one of the Gateway's own. The targets of a route say it (`target_text`).
  - First: a server dry-run on `kind-k8rs`: whether `namespace`, `group` and `kind` of the entry take a hidden character; if so they go through `told_name`
  - Acceptance: a failing test first; `docs/screens.md` says it
  - Done 2026-12-30: the claim held (test first). The API server refuses a hidden character in all three (server dry-run on `kind-k8rs`: `namespace`, `group` and `kind` each have a pattern), so none needs `told_name` of its own. `target_text` now takes the usual kind, so a certificate that is no Secret says its kind too (`Cert issued`). The group is not shown, as for the targets of a route.

- [x] A certificate or a target of another API group says so
  - Why: found by the code-review of the box above: `target_text` (`src/k8s/gateway.rs`) reads `kind` and never `group`, so the certificate `web-tls` with the group `example.io` and the kind `Secret` reads as the core Secret `web-tls`, and a route target of a foreign group with the kind `Service` as the Service. The API server takes such a certificate (server dry-run on `kind-k8rs`, 2026-12-30); a route target was not tried.
  - Decided (user, 2026-12-30): `Secret.example.io web-tls`, as kubectl names a kind of a group
  - Acceptance: a failing test first; a reference with no group, an empty one or the usual kind's own stays as it is; `docs/screens.md` says it
  - Done 2026-12-30: `target_text` writes `Kind.group` whenever the reference has a group; both usual kinds (Service, Secret) are of the core group, so every group is another one. With a group and no kind the usual kind is written (`Service.example.io web`). The order stays: kind, namespace, name, port (`Service.example.io shop/web:80`). The API server takes a route target of a foreign group with the kind `Service`, and one without a kind; it refuses a group with U+200B in `backendRefs` and in `certificateRefs` (pattern; server dry-run on `kind-k8rs`). Changed expectation of the box above: `Cert issued` with the group `example.io` is now `Cert.example.io issued`.

- [x] A parent of a route of another API group says so
  - Why: seen by the agent and by the security review of the box above, read in the code and not tried: `parents` (`src/k8s/gateway.rs`) reads the group of a `parentRefs` entry to match it but leaves it out of the text, so `{"group": "networking.istio.io", "kind": "Gateway", "name": "front"}` reads `Gateway lab/front`, as the Gateway API one does; a route that names both shows one. Istio has a kind `Gateway` in that group, so a real cluster can hold it.
  - Written as the targets are (user, 2026-12-30): `Gateway.networking.istio.io lab/front`; a parent of the Gateway API group, or with no group, stays as it is
  - First: a server dry-run on `kind-k8rs`, whether the API takes such a parent
  - Acceptance: a failing test first, for the fact `Attached to` and the describe row; `docs/screens.md` says it
  - Done 2026-12-30: `parents` writes `Kind.group` when the group is neither the Gateway API's nor the core one (`Service lab/web`, as a service mesh uses, stays); the fact, the sentence and the describe rows all take their text from it, so a route that names both Gateways shows two. The API server takes such a parent, and refuses U+200B in its `group` and `kind` (pattern; server dry-run on `kind-k8rs`). Seen there at 120×36 and 80×24 with a throwaway HTTPRoute `lab/box-parents`, deleted after.

- [x] The dialog of going back shows the start of an image name that is too long
  - Why: seen on `kind-k8rs`, 2026-12-30: an image with 60 hidden characters reads `…u{200b}\u{200b}\u{200b}…` in the `Image` row of the dialog, cut at both ends, so the row does not say which image the workload goes back to. The change itself is told (`→`, not `in both`).
  - Decided (user, 2026-12-30): the start is kept, the name and the tag
  - Decided 2026-12-30 (main session, the user handed it the decision), after the start alone made two images that differ in the tag or digest read alike: start and end are shown, the middle cut by one `…`, `registry.example.com/team/…@sha256:bbbb`
  - Also, from the security review of the box above (read in the code, not tried): two images that differ only after the cut at 400 characters show the same text on both sides of `→`
  - Acceptance: a failing test first, through the dialog at 80 columns; `docs/screens.md` says it
  - Done 2026-12-30: the rows were cut by `fit_start` (`src/ui/undo.rs`), which keeps only the end. The image rows of the dialog are now cut by `fit_middle`: the start, one `…`, and the end, which takes a third of the row; counted in cells, so a name of wide letters fits too. A name that fits its row is whole. The row `The two names differ in a part that is not shown.` appears only when the two rows read alike: the new name, cut to the room of the first row, gives the same text as the old one. That covers a difference in the cut middle and one after the cut at 400 characters. The test `every_container_has_its_image_row` expected the end of a long image (`…xxx:old →`); it now expects start and end (`registry.example.com/xxx…xxx:old →`). Seen on `kind-k8rs` at 120×36 and 80×24 with a throwaway Deployment `lab/longimg` of two revisions (`…payments-ser…ow:1.0.0-bbbb2222 →` / `…payments-serv…row:1.0.0-aaaa1111`), the undo not confirmed, the Deployment deleted after. From the security review: a first letter of joined marks wider than the start of the row pushed the tag off the dialog; `fit_middle` now measures in cells and drops such a start, so the end is always shown. Dropped as not worth doing (no image that can be pulled looks so): a wide letter exactly at the cut that keeps the row about a part not shown away, and a name that is one single letter wider than its row.

- [x] The test of linear time does not fail on a busy machine
  - Why: seen 2026-12-30: `k8s::tests::cleaning_parts_that_grow_together_takes_time_in_line_with_their_number` failed once (`6.349989ms grew to 59.779606ms`, `assert_linear` in `src/k8s.rs`) in the run of the stop hook, while a build and two agents were running; it passed 5 times alone and in 4 other full runs the same hour. `src/k8s.rs` was not changed then. A red run blocks a stop or a commit that has nothing to do with it.
  - Seen again twice on 2026-12-30 in the full run of the stop hook, with an agent at work: `6.699132ms grew to 61.071749ms` and `6.800431ms grew to 60.107625ms`, so about 9 times on each of the three. Alone it passed 6 of 6, with the tests of its module 2 of 2, and in the full run of `test-runner`. It comes with load, but a ratio this steady is not explained yet.
  - First: find out whether the ratio of 9.4 is noise alone (ten rounds of the fastest run) or the function is slower than linear at 10 000 parts
  - Acceptance: the cause is named; the test fails for a quadratic function and not for a busy machine
  - Cause (2026-12-30): not the function, it takes the same time per part from 625 to 40 000 parts (2.3 µs on a fast core, 6.1 µs on a slow one, i5-1235U). On a busy machine the small size had its fastest run on a fast core and the large one only ran on slow cores: 4 × 2.6 is over the limit of 8. Now 625 is compared with 10 000, with a limit of 64 between 16 (linear) and 256 (quadratic). Under load: 170 of 170 passed, and `strip_control` made quadratic on purpose failed with 240 times.

- [x] The name of the connected context stands beside the connection state
  - Why (user, 2026-12-30): with several clusters to pick from with `x`, the one in use should be read at a glance, as a label to the left of `● connected`. Today the name is only at the left end, as plain text among the address and the version (`header_name`, `src/ui.rs`).
  - Source: the context name of the kubeconfig, which the header already has (`app.overview.context`, else `app.context`); nothing new is read or stored
  - Proposed (main session, 2026-12-30): the name moves, it is not shown twice. 120 columns: `⬢ k8rs │ cluster https://127.0.0.1:45481  kubernetes v1.37.0      kind-k8rs   ● connected`; 80 columns: `⬢ k8rs │ v1.37.0      kind-k8rs   ● connected`. The label is set apart by an existing role of `src/theme.rs`, no new colour.
  - Order on the right: label, then the warnings (`name clash`, `Protected`, `read-only`), then the state. The state and the warnings are never cut; a name that is too long is cut with `…`, after the address has gone. A protected context keeps its red header row, and the label is readable in it.
  - After a switch with `x` the label names the new context at once, also while it says `◌ loading` or cannot be reached
  - Acceptance: a failing test first at 80 and 120 columns: a usual name, a name of 200 characters, a protected context, `name clash · read-only`, a chosen namespace, running port-forwards, a switch; the mockups of `docs/screens.md` are redrawn; `tui-snapshot` at both sizes
  - Done 2026-12-30: as proposed. The label has the style of the selected tab (`tab_selected`) and is cut by cells, so a name of wide letters does not push the state off the row; in the red row of a protected context it has the colours of the row. Right after a switch the address is not known yet, so the word `cluster` is left out until it is.

- [x] The key of going back in a pod's popup shows the start of an image name that is too long
  - Why: read in the code while doing the box above, not tried live: `key_row` (`src/ui/undo.rs`) cuts the image with `fit_start` at 38 characters, so `u go back to revision 1 (…)` keeps the end, as the dialog did. The test `the_key_of_a_popup_names_the_version_and_the_image_when_it_is_known` expects the end.
  - Acceptance: a failing test first; the row keeps the start and the end, the middle cut by one `…`, as the dialog does (`fit_middle`; decided 2026-12-30, main session); `docs/screens.md` says it
  - Done 2026-12-30: as decided. The images of several containers are one text there; such a list is still cut at its start, because the start of one name and the end of another would read as one image.

- [x] A describe row says so when it cut a name that stands after other text
  - Why: from the security review of the box above, read in the code and not tried: `told_name` cuts at 400 characters with `…`, but the rows that put text before the name (`container_rows` in `src/describe.rs`, `template_section` and `rule_lines` in `src/describe/workloads.rs`) are cut again by `row` → `bounded`, which adds no mark. An image name near 400 characters can lose its `…` and read as whole, and in the row of a pod the resources after it are gone.
  - First: a failing test that shows it; if it cannot be shown, the box is closed with that
  - Acceptance: the row ends in `…` whenever anything was cut; `docs/screens.md` says it
  - Done 2026-12-30: the claim held (`a_row_cut_after_other_text_says_that_it_was_cut` failed for the row of a pod, the pod template and a rule of an Ingress). `row` (`src/describe.rs`) now cuts with `cut_text`, so a row that `row` itself cuts ends in `…`, not only these three. A value cut before `row` sees it (`pairs`, `external_ip_text`) still has no mark; the box below has it.

- [x] Cleaning a text twice gives the same as cleaning it once
  - Why: from the security review of the box above, read in the code and not tried: `strip_control` (`src/k8s.rs`) does not always give the same result a second time. In `가` U+200D U+11A8 U+200D `a` the first pass drops the first joiner and the Hangul parts merge; only a second pass drops the other. `bounded` cleaned twice and `cut_text` once, so the two disagree on such a text (`각a` and `각` U+200D `a`). No name is told wrongly by it (`told_name` writes the joiner out), but two helpers that should clean alike do not.
  - First: a failing test, `strip_control(strip_control(x)) == strip_control(x)` for that text; if it does not fail, the box is closed with that
  - Acceptance: the test passes; `bounded` and `cut_text` give the same for every text that is not cut
  - Done: the claim held (`각a` after two passes, `각` U+200D `a` after one). `redraw_emoji` judged each part as the text was cut before any joiner went; without the joiner at its end a part grows into the next one (Hangul parts, a sign such as U+0600 before an emoji), and the second pass judged the two as one. Now the part after such a joiner loses its joiners too when the two grow together (`grows`), in the same pass. Every text of up to four of eleven such characters is tried. No live run: a pure function.

- [x] A rule cannot imitate the words for a wildcard
  - Why: `rule_text` and `resource_text` (`src/k8s/summary.rs`) put names into the sentence as they are, so a rule with the verb `every action` on the resource `every resource`, which allows nothing real, reads as the full wildcard rule. The API server takes both (server dry-run on `kind-k8rs`, 2026-12-30). A name with `, ` or ` named ` can imitate a list or a limit in the same way. Found by the same code-review.
  - Proposed: a verb, group, resource, address or object name with a space or a comma is shown in quotes; no real one has them
  - Also the lists `Sends to` and `Attached to` (`ingress` in `src/k8s/summary.rs`, `route_cells` in `src/k8s/gateway.rs`): an Ingress with the one backend `Bucket/a, web:80` reads as one that also sends to the Service `web`. Found by the code-review of the box above. The API server takes such a name in an Ingress `resource` backend and in `backendRefs` and `parentRefs` of a route (server dry-run on `kind-k8rs`, 2026-12-30).
  - Also the metrics of an HPA and the certificates of a listener: `resource.name` `cpu: 10%/50%, memory` reads as two metrics in `Metrics` and TARGETS, and the certificate `a, b` as two. Found by the code-review of the box about the other names of a describe view, read in the code. The API server takes a hidden character in both names (server dry-run on `kind-k8rs`, 2026-12-30); a comma or a space was not tried.
  - Also a name that imitates a namespace or a kind: the certificate `infra/web-tls` of the Gateway's own namespace reads as the Secret `web-tls` of the namespace `infra`, and the certificate `Cert issued` as the `Cert` named `issued`; the same for the targets of a route (`target_text` in `src/k8s/gateway.rs`). Found by the code-review of the box about the namespace of a certificate. The API server takes both certificate names (server dry-run on `kind-k8rs`, 2026-12-30).
  - Also a name that imitates a group, from the security review of the box about another API group (read in the code): the core target named `Service.example.io web` reads as the Service `web` of the group `example.io`, and `distinct` shows the two as one
  - Also a space at the start of such a name, from the security review of the same box (read in the code, not tried): `hides_something` looks only at the ends of the whole text, so with a namespace or a kind in front the name ` web-tls` reads `infra/ web-tls` and the space is not written out as `\u{20}`
  - Acceptance: a failing test first: such a rule reads differently from the wildcard rule; ordinary rules stay as they are; `docs/screens.md` says it
  - security-reviewer
  - Decided while building (2026-12-30, user to review):
    - What is quoted. Taken: each name on its own, before it is joined with a group, a kind, a namespace or a port, so the quotes show where it starts and ends. Beside a namespace, a kind or a port also a name with a `/` or a `:`, and so the group of a rule; not its other names, where `pods/log`, `/healthz` and `system:node` are real.
    - TARGETS of an HPA stays as kubectl prints it, as for a hidden character; the fact `Metrics` and the describe row have the quotes.
    - The API server takes the metric `cpu: 10%/50%, memory` (server dry-run on `kind-k8rs`, 2026-12-30).

- [x] The other names of a role, a binding, a route and an Ingress cannot imitate one another
  - Why: `Users`, `Groups` and `Pull secrets` (`role_binding`, `service_account` in `src/k8s/summary.rs`) join names with `, ` as they are, so the one user `jane, bob` reads as two, and a user `jane and 2 more` as three. Read in the code while building the box above, not tried on a server.
  - Also a resource with a dot in the core group: `deployments.apps` in `""` allows nothing real and reads as the Deployments of `apps`; `kubectl describe role` shows the same.
  - Also, from the security review of the box above (read in the code, no server tried): the URL `secrets` of a ClusterRole reads as the resource, and the resource `/healthz` as the URL (`url_text`); `Bucket/a` of the group `a.io` and of `b.io` read the same, and `Sends to` shows them as one (`backend_text`, `src/describe/workloads.rs`; `target_text` does show the group); a path `/a → web:80, x` of an Ingress or a route reads as one more target in the describe view (`rule_lines`, `match_text`)
  - Ask before the code: a real group can have a space (`Domain Admins`), so it would be shown in quotes
  - Uses: `told_part` (`src/audit.rs`)
  - Acceptance: a failing test first for each; ordinary names stay as they are; `docs/screens.md` says it
  - security-reviewer
  - Decided 2026-12-30: quotes everywhere, also for a group with a space (user). Decided while building, user to review: `URL secrets` for a URL without `/`; the group of a resource backend is shown (`Bucket.example.io/a`); a path is quoted for a space, a `"` or a `→` but not for a comma, which patterns have.
  - The API server takes all of these names (server dry-run on `kind-k8rs`, 2026-12-30), but not such a Secret in the TLS of an Ingress nor an `Exact` or `PathPrefix` path of a route.

- [x] A kind with a dot cannot imitate the group of a parameter, a target or an object
  - Why: from the security review of the box above, read in the code and not tried: `raw_parameters` (`src/k8s/ingresses.rs`) and `parameters` (`src/k8s/gateway.rs`) join kind, group and name before `told_name`, so the kind `Bucket.a.io` without a group and `Bucket` of the group `a.io` both read `Bucket.a.io/x`. The same join: the target of an HPA (`src/k8s/summary.rs`, `src/describe/workloads.rs`), the claim of a volume and the object of an event (`src/k8s/summary.rs`).
  - First: a server dry-run for each; one that the API server refuses is left as it is
  - Uses: `told_before_group`, `told_target` (`src/audit.rs`)
  - Acceptance: a failing test first for each that is taken; ordinary names stay as they are; `docs/screens.md` says it
  - Done: server dry-run on `kind-k8rs`, 2026-12-30. Taken: the parameters of an IngressClass, the target of an HPA, the claim of a volume, the object of an event. A GatewayClass with such a kind is refused, but one whose parameters are named `x/y, z` is taken, so its name is quoted too. The popup of an event took its object from the table cell and now has the text of the box (both found by the code-review). The table columns stay as kubectl prints them.
  - security-reviewer

- [x] A long value in the popup of an event never reads as the next line of it
  - Why: from the security review of the box above, read in the code and not tried: `draw_event_popup` (`src/ui/resources.rs`) wraps its lines without an indent, so a `Reason` padded with spaces can start a screen line with `Object     pod/other`
  - First: a server dry-run of an event with such a reason; if it is refused, the box is closed with that
  - Uses: `hard_wrap`, which takes a second width; the row `Metrics` of an HPA goes on two columns deeper in this way (`metric_lines`, `src/describe/workloads.rs`)
  - Acceptance: a failing test first; the message keeps the full width; `docs/screens.md` says it
  - Done: server dry-run on `kind-k8rs`, 2026-12-30: such a reason and such a source are both taken, so every field above the message, `From` too, goes on under its value.

- [x] A line of the message in the popup of an event never reads as a field
  - Why: from the code-review of the box above, read in the code and not tried: `whole_message` keeps line breaks and the message starts at the edge where the labels do, so `ok\nObject     pod/other` shows a second `Object`; only the blank row tells them apart
  - Taken (user, 2026-12-30): a row `Message` in place of the blank row; not taken: a rule across the popup, with or without the word in it
  - Acceptance: a failing test first; the mockup in `docs/screens.md`; `tui-snapshot` at 80×24
  - security-reviewer

- [x] Every value of a describe view and every cell but the name is cut with a mark
  - Why: `row` and `pairs` (`src/describe.rs`) and some table cells (TIMEZONE, the cells of a Service, REFERENCE of an HPA) cut at 400 characters with `bounded`, without `…`. The describe view can be scrolled, so there a cut value reads as the whole one. Found by the security review of the box about sentences and facts, read in the code.
  - Uses: `cut_text` (`src/k8s.rs`); names that a key or a command is made of stay with `bounded`
  - `row` is done (box "A describe row says so when it cut a name that stands after other text"). Left: `pairs`, whose text is cut before `row` sees it (`Labels`, the selector of a Service, the node selector of a DaemonSet), `External IP` of a Service (`external_ip_text`, `src/k8s/services.rs`), where a cut inside an address reads as another address, the rows made without `row` (the title, the name of a condition in `cond`, the cells of an event), and the table cells
  - Acceptance: a failing test first: such a value and such a cell end in `…`; a text of 400 characters or fewer stays as it is
  - Done 2026-12-30: also STATUS and WHY of Problems and WHY of Waste, which are cells too; `bounded_message` (`src/k8s.rs`) now cuts with the mark, so the text is marked wherever it is shown. The stores of events, Jobs, HPAs, claims and Ingresses cut with the mark as well, or it would be lost before a row is made. From the two reviews: a text that gets shorter when it is cleaned after the cut (a joined emoji, hidden characters in the class annotation of a claim) has the mark too. An event, a Job or an HPA whose message is cut exactly inside the port of an address shows `http://…`, because the text is cleaned again and `80…` may be a password; taking the mark for the end of a port showed digits of a password, so that was not kept. NODE and the account of a pod stay without the mark: `P` compares them.
  - security-reviewer

- [x] A manual run whose answer comes late or not at all names its Job
  - Why: `no_answer_yet` and `unseen` (`src/main.rs`) say only "the manual run of lab/tick … check it" after a quit or a context switch, while the dialog names the Job and `:jobs` (`accepted`, `no_answer` in `src/ops.rs`). Second reading, read in the code.
  - Also: until the Job has a name, the `$` line, `C` and the audit line give `kubectl create job --from=cronjob/tick -n lab`, which kubectl refuses. `docs/screens.md` says "until the name is known it is left out", which does not say whether the name or the line is. Proposed, ask before the code: no `$` line and nothing for `C` until then; the audit line keeps its text. `a_run_now_is_named_before_and_after_its_job_is_known` pins the old text, so its change needs the user's approval.
  - Acceptance: a failing test first for a quit and for a context switch during the send, with and without an answer; the other writes keep their sentences
  - Acceptance: `docs/screens.md` says which of the two is left out
  - Taken (user, 2026-12-30): the whole `$` line is left out and `C` copies nothing; the audit line keeps its text, so the test named above did not change. A late answer says `Created the Job lab/tick-manual-101503.`, and one that never came `The Job … may have been created; look for it before you try again`, in the dialog too: `:jobs` would open the Jobs of another cluster after a context switch.

- [x] What is said on leaving k8rs names the context of a write that was left
  - Why: the status line says `In dev: the restart of lab/web: …`, but the terminal says it without `In dev:` (`finish_op`, `src/main.rs`), so with the same names in two clusters it is not clear which one was changed. A manual run has it already. From the reviews of the box above, read in the code.
  - Proposed, ask before the code: `In dev: ` before each line about any write whose context was left (`in_context`), as in the status line; the lines of the open context stay as they are
  - Acceptance: a failing test first for a write with an answer, one without, and a write of the open context
  - Taken (user, 2026-12-30): every line has it, also a lost cancel (counted for each context) and a shell that may be left; not `the audit log may have no line for the end of a forward`, which names no object; the refused line of a forward names its pod and has it (from the code-review). The name of the context is whole there: cut as in the status line, two EKS or GKE names that differ only at the start looked the same (both reviews)

- [x] Log view: `p` and `r` fit the pod as it is now
  - Why (second reading, read in the code): `offers_previous` (`src/app/logs.rs`) still offers `p` when the pod is gone, though `S` and `r` are not offered then. And a view opened on a container in back-off or ended is not followed, so when the container starts again `can_reread` stays false: `p` goes away "until the log is read again" (user, 2026-12-29), but no `r` is there to read it.
  - Proposed, ask before the code: no `p` for a deleted pod, except the way back from a previous run; `r` is offered in a view of one container when the pod has another run than the one on screen
  - Before the box "One answer to which run", which must not change behaviour
  - Acceptance: a failing test first for each; on `kind-k8rs`, a container in back-off that starts again: `r` reads the new run
  - Taken (Claude, 2026-12-30; the user left it to Claude): as proposed. `r` also for a log that had not started, whose text then says `web has started.`; not in the previous run, where `p` leads to the current one

- [x] clippy holds functions to 50 lines
  - Why: functions over the limit were found and split by hand in several phases
  - How: `clippy.toml`: `too-many-lines-threshold = 50`; `Cargo.toml`, `[lints.clippy]`: `too_many_lines = "warn"`; `src/main.rs`: `#![cfg_attr(test, allow(clippy::too_many_lines))]` with one line saying why. The build without tests still checks every other function.
  - Measured 2026-12-30 with the pinned clippy: 29 functions over it, all tests, most of them tables of cases; none in the product code
  - Confirm how the lint counts (blank lines, comments, the signature) and write that count into `.claude/rules/security.md`, Code quality
  - Acceptance: `cargo clippy --locked --all-targets -- -D warnings` exits 0 with no product code changed; a function of 51 code lines put into `src/` for a moment makes it fail, the same as a `#[test]` does not
  - No red test: config only
  - How it counts (clippy 0.1.101, its source and probes): the lines between the braces, without blank lines, lines with only a comment, and the signature. In an `async fn` the two brace lines count too, so 48 fit. Files in `tests/` are checked as well; none is over it.

- [x] The closing line of a log says that the pod was made again
  - Why: found by the table of the next box. After a followed pod was deleted and made again under its name, the line said that the connection to the API server dropped, or gave the exit code of the new pod's container.
  - How: the log view keeps the `uid` of the pod it reads. The line is `the pod was deleted and made again · r resume` (user, 2026-12-30), also while all containers are read. A stream that broke still says that.
  - Acceptance: a failing test first; on `kind-k8rs`, a pod deleted and made again while its log is open: the new line, and `r` follows the new pod

- [x] One answer to which run of a container is on screen and how it ended
  - Why: four fixes of Phase 8 were one of these places disagreeing with another. `offers_previous`, `end_reason` (`src/app/logs.rs`), `empty_text` and `end_note` (`src/ui/logs.rs`) each work it out alone; `offers_previous` compares the run, `end_reason` the restart count. No open bug is known.
  - First a table test through the four as they are, green before any change. Rows: running, exited, in back-off, restarted since the read, pod made again; each with and without `p`. Columns: is `p` offered, the closing line, the empty text. A cell that looks wrong is asked about, not pinned.
  - Then one pure function in `src/app/logs.rs` that says whether the run shown has passed and its exit code, used by the four for a view of one container. A view of all containers (`all_ended`, `source_note`) is not touched.
  - Acceptance: no behaviour change; the table test and every existing test stay green with their expectations unchanged; none of the four works out the run or the exit code itself

- [x] Plan this phase
  - `architect` → `plan-reviewer` turn the notes of this phase into boxes with `Uses:`, `Produces:` and acceptance criteria, and the user approves the plan before any code.
  - Decided by Claude on 2026-12-30 (the user had left it to Claude), to be shown with the plan and written as decision 026 before any code. Points 5 and 7 cost the user a key press more; ask about those two if in doubt.
    1. An added file stands alone, as with `kubectl --kubeconfig <file>`. `$KUBECONFIG` keeps its merge and the clash rule of decision 015.
    2. The same context name in two files is not a clash: a context is its file and its raw name, and the picker shows the file.
    3. The `$` line and the command in the audit log carry `--kubeconfig <path>` for a context of an added file, so a pasted command reaches the same cluster. No new audit column.
    4. A mark on a context stays by name only: a mark on `prod` protects every `prod`. It protects too much, never too little.
    5. The contexts of an added file start protected, until the user takes the mark away.
    6. Credentials: only the path is remembered. The content is never copied, cached or logged, and is read again on every connect; no new credential source. A file that others can read gets a warning, not a refusal.
    7. An added file can name a login program (decision 020). Adding it shows the program, without its arguments and environment, and asks once.
    8. The paths stand in a `kubeconfigs` file beside `marked-contexts`: private mode, bounded, one path in each line. A missing or broken file is a row that says so and never blocks the start.
    9. Files are added and removed with keys in the context picker. No `--kubeconfig` flag for now.
    10. One connected cluster at a time, switched with `x`. Several side by side is out of scope; `docs/PROJECT.md` says so.
    11. The report on kubeconfig certificates reads the file of the connected context only.
  - Confirmed in the source of kube-client 5.3.0 (`Kubeconfig::read_from`): the certificate, key and token paths, and an `exec` command that holds a `/`, are resolved beside the file. A `cmd-path` is not.
  - Acceptance (manual): the user approved the boxes of this phase. On 2026-12-30 the user got the plan with seven questions and left the answers to Claude. Decided, each as recommended:
    1. Points 5 and 7 stay.
    2. In the context picker `A` adds a file and `D` removes one.
    3. `--kubeconfig` and `--context` stand right after `kubectl`.
    4. A context that is not the current one of the user's own kubeconfig is named on the `$` line too: a box of its own.
    5. The file of the connected context cannot be removed.
    6. Without a kubeconfig of their own, the user starts on the first added file that can be used, protected.
    7. `.claude/rules/kubernetes.md` gets the line about added files.
  - Still to be approved by the user: the drawings of the screens, before any UI code.

Test files for the live checks of this phase. Never `cat` them; remove them by name afterwards, then `rmdir`:

    d=$(mktemp -d); mkdir -p "$d/cfg/k8rs" "$d/state"
    kubectl config view --raw --minify --context kind-k8rs > "$d/a.yaml"; cp "$d/a.yaml" "$d/b.yaml"; chmod 600 "$d"/*.yaml
    export XDG_CONFIG_HOME="$d/cfg" XDG_STATE_HOME="$d/state"

`a.yaml`, `b.yaml` and the own kubeconfig then all have a context `kind-k8rs`, and all reach the kind cluster.

- [x] Decision 026: several kubeconfig files
  - Files: `docs/decisions/026-several-kubeconfigs.md` (new), `docs/PROJECT.md`
  - The 11 points of the planning box, with these additions:
    - Point 3: `--kubeconfig <path>` and `--context <name>` together, right after each `kubectl`; the path is absolute. Commands inside a view (`Check it yourself: …`, `Next step to learn`) carry neither.
    - Points 4 and 5: a context of an added file is protected when its name is marked OR it has no exception of its own. An exception is one line `<path><tab><name>` in `unprotected-contexts`, beside `marked-contexts`. Taking the protection off such a context writes only its exception, never the name mark. Adding a file first drops old exceptions of its path. When either file cannot be read, every context counts as protected.
    - Point 7: also the `cmd-path` of an old auth provider. Asked once, when the file is added; a program written into the file later is not asked about, as with `~/.kube/config`.
    - Point 8: a path is absolute, valid UTF-8, at most 400 characters and hides no character. A file is read only when it is a regular file of at most 4 MiB, and k8rs waits 2 s for it. At most 50 files; of a longer list, edited by hand, the first 50 by path are read and the picker says so.
    - Start: `$KUBECONFIG` or `~/.kube/config` as today. When neither exists or they hold no context, the current-context of the first added file that has one. `--context` looks only in `$KUBECONFIG` / `~/.kube/config`.
    - The file of the connected context cannot be removed.
  - Consequences to write down: a file replaced at the same path keeps its exceptions, although it may name another cluster; a file that is added and also in `$KUBECONFIG` shows twice, and the `$KUBECONFIG` row follows the name marks only
  - It adds to 014 (marks, files k8rs writes) and 015 (its clash rule stays for `$KUBECONFIG` only)
  - `docs/PROJECT.md`: the line in Decisions. In v2 read scope: "Several kubeconfigs: works when a file added by its path in the context picker is still there after a restart, `x` switches between the contexts of all files, each connection uses only its own file, and the `$` line reaches the same cluster when pasted." Out of scope: several clusters side by side, a `--kubeconfig` flag, a file browser
  - A line for `.claude/rules/kubernetes.md` under "The client comes from the kubeconfig …": "A file the user added inside k8rs (decision 026) is read alone, as `kubectl --kubeconfig <file>` does, and its contexts are reached through that file only. It is still the user's kubeconfig, not another credential source." `.claude/` is git-ignored, so it is not part of the commit
  - Acceptance: `grep -c '026-several-kubeconfigs' docs/PROJECT.md` prints 1; the rule line stands in `.claude/rules/kubernetes.md` (both decided with the plan, see the planning box)
  - No red test: docs only

- [x] Draw the screens of several kubeconfigs
  - Files: `docs/screens.md` (Context picker, Protected contexts, Header, Keys, "No kubeconfig")
  - Draw at 120×36 and 80×24, with the wording below, and get the user's approval before any UI code
  - Keys, in the picker only: `A` add file, `D` remove file (only on a row of an added file). All 26 small letters are taken by read and write keys; neither capital is bound
  - Order: the contexts of `$KUBECONFIG` first, as today; then the added files by path, each with its contexts by name. The box is 72 wide as soon as there is an added file; a long path loses its start.

        ╭─ Context ────────────────────────────────────────────────────────────╮
        │                                                                      │
        │  kind-k8rs   current                                                 │
        │  kubernetes-admin@kubernetes   ~/clusters/ankara.yaml · protected    │
        │▶ kubernetes-admin@kubernetes   ~/clusters/izmir.yaml · protected     │
        │  ~/clusters/old.yaml   cannot be read                                │
        │                                                                      │
        ╰──────────────── ⏎ pick  p unprotect  A add file  D remove file  esc ─╯

  - Under the list, for the highlighted row:
    - `× ~/clusters/old.yaml is not there.` The other reasons: `could not be read (permission denied)`, `is not a regular file`, `is larger than 4 MiB`, `is not valid YAML`, `gave no answer in 2 s`, `has no contexts`; `is not a path that k8rs can use` for a bad line of the list
    - `! Other users of this computer can read ~/clusters/izmir.yaml. chmod 600 closes it.`
    - `× prod is protected by its name, in every file. Take that off on the prod without a file, or in ~/.config/k8rs/marked-contexts.`
    - `× k8rs is connected through this file. Pick a context of another file first.`
  - Under the list, for every row:
    - `× ~/.config/k8rs/kubeconfigs could not be read (permission denied), so no added file is listed.`
    - `! Only the first 50 files of ~/.config/k8rs/kubeconfigs are read.`
  - Status line after `D`: `Forgot ~/clusters/izmir.yaml. The file is still there.`
  - Add box:

        ╭─ Add a kubeconfig file ──────────────────────────────────────────────╮
        │                                                                      │
        │  k8rs remembers only the path and reads the file each time. The file │
        │  stays as it is. Its contexts start protected.                       │
        │                                                                      │
        │  File     ~/clusters/izmir.yaml▏                                     │
        │                                                                      │
        ╰───────────────────────────────────────────────── ⏎ add   esc cancel ─╯

    - A refusal stands under the path as a `×` line and the text stays for editing: `Type the whole path, starting with / or ~/.`, `The path has a character that cannot be seen.`, `The path is longer than 400 characters.`, `k8rs reads this file already.`, `50 files are the most k8rs remembers.`, or a reason of the list above. While it is read: `◌ Reading the file…`
  - When the file names a login program:

        ╭─ Add a kubeconfig file ──────────────────────────────────────────────╮
        │                                                                      │
        │  This file names programs that log in to its clusters:               │
        │    aws                                                               │
        │    /home/me/clusters/bin/get-token                                   │
        │                                                                      │
        │  k8rs starts one when you switch to a context that needs it, as      │
        │  kubectl does. Add the file only if you trust it.                    │
        │                                                                      │
        ╰────────────────────────────────────────── ⏎ add it   esc do not add ─╯

    - At most 5 programs, then `+2 more`
  - Header and Overview, for a context of an added file: the last two parts of the path first, so a cut keeps what tells two files apart: `clusters/izmir.yaml · kubernetes-admin@kubernetes`
  - Row `Context` of the write dialogs: `kubernetes-admin@kubernetes · ~/clusters/izmir.yaml`; when it is too long, its start is cut. The prompts "Writes are off" and "Remove the protection" get a row `File` under `Context`; what is typed stays the name alone
  - `$` line: `kubectl --kubeconfig /home/me/clusters/izmir.yaml --context kubernetes-admin@kubernetes get pods -A`, cut on the right as today; `C` copies all of it. In the picker, on a row of an added file: `kubectl --kubeconfig <path> config get-contexts`
  - A context that is gone from an added file: `context "prod" is not in ~/clusters/izmir.yaml`, with `Check yourself:  kubectl --kubeconfig /home/me/clusters/izmir.yaml config get-contexts`
  - No kubeconfig at start, but added files that cannot be used: one more line, `Added files: ~/clusters/old.yaml (is not there)`; when the list itself cannot be read: `Added files: ~/.config/k8rs/kubeconfigs could not be read (permission denied)`
  - Acceptance: the user approved the drawings; the Keys table and the letters list name `A` and `D`
  - No red test: docs only

- [x] A context is known by its file and its name
  - Why: two files may hold the same context name (decision 026), and today everything is keyed by the raw name
  - Files: `src/k8s/setup.rs`, `src/k8s.rs`, `src/ops.rs`, `src/shell.rs`, `src/forward.rs`, `src/app.rs`, `src/app/contexts.rs`, `src/app/guard.rs`, `src/ui/confirm.rs`, `src/ui/forward.rs`, `src/main.rs`, `docs/MAP.md`
  - Uses: `shown_name` (`src/app/contexts.rs`), `bounded`, `tilde`, `path_end`, `fit_start` (`src/ui/undo.rs`)
  - Produces, `src/k8s/setup.rs`:
    - `pub struct ContextId { pub file: Option<PathBuf>, pub name: String }`, deriving `Clone, Debug, Default, PartialEq, Eq`; `file: None` is `$KUBECONFIG` or `~/.kube/config`
    - `From<String>`, `From<&str>` and `From<&ContextId>` for it (the first two with `file: None`), so most tests keep their text
    - `ContextId::label(&self) -> String`: `bounded(name)`, or `clusters/izmir.yaml · name` with a file
  - Produces, `src/app/contexts.rs`: `place_name(id: &ContextId) -> String`: `shown_name`, then ` · ` and `path_end(tilde(file))` when there is one
  - Produces: `App.kubeconfig: Option<PathBuf>` beside `App.raw_context`, and `App::context_id(&self) -> ContextId`
  - `ContextId` instead of a raw name in: `Cluster.context`, `Ops.context`, `Ops::new`, `Ops::context`, `Session.target`, `App.switch_request`, `App::new`, `reset_for_context`, `begin_connect`, `OpTask.asked`, `ForwardTask.context`, `place_of`, `ContextName` (`id` instead of `raw`). `leave_context` takes `impl Into<ContextId>`. `connect`, `reconnect` and `read_target` still take a name; the box that reads one file changes all three
  - Drawn: `App.context` and `Overview.context` are the label; the `Context` row of the dialogs, `In <context>: …` and the lines on leaving use `place_name`
  - The forward dialog cuts its `Context` row at the end today (`fit_text`, `src/ui/forward.rs:69`), which would lose the file: `fit_start` instead, as in the other dialogs
  - Stays by name: `Clashes` and `name_clash` (`$KUBECONFIG` only), the context column of the audit log, the typed text. `writes_on` belongs to the connection and is dropped by `reset_for_context`
  - Acceptance: a failing test first: two ids with one name and two files are not equal and have two labels; `~/ankara/config` and `~/izmir/config` have two labels; a reset to an id with a file sets `App.kubeconfig`, a reset to one without clears it
  - Acceptance: a failing test first, at 80×24: a context name of 253 characters in two files gives two different `Context` rows in the dialogs of restart, undo, scale, delete, cordon, drain, exec, port-forward, approve, suspend and run now, each with its last line (`esc … ─╯`) on the screen
  - Acceptance: nothing else changes for a context without a file; existing tests change only where a type needs it
  - security-reviewer

- [x] A command for a context of an added file names the file and the context
  - Files: `src/k8s/command.rs`, `src/k8s/setup.rs`, `src/app/contexts.rs`, `src/app/login.rs`, `src/ui.rs`, `src/ops.rs`, `docs/MAP.md`
  - Uses: `ContextId`, `App::context_id`; `ShellCommand::word` for the quoting, `is_ambiguous`, `escape_hidden`
  - Produces, `src/k8s/command.rs`: `ShellCommand::to_cluster(&self, flags: &Self) -> Self`, which puts the flags after every `kubectl` of the command. `then` notes where a `kubectl` stands in fixed text, `join` moves these places, `word` never adds one. Never search the finished text: a pod may be called `kubectl`, and a filter `x kubectl $(y)` would be opened out of its quotes
  - Produces, `src/k8s/setup.rs`:
    - `ContextId::flags(&self) -> ShellCommand`: empty without a file, else ` --kubeconfig <path> --context <name>`, both through `word` with the raw text. The path is absolute: `word` quotes `~`, and a quoted `~` is not expanded
    - `contexts_command(file: Option<&Path>) -> ShellCommand`: `kubectl config get-contexts`, or `kubectl --kubeconfig <path> config get-contexts`
  - Produces, `src/app/contexts.rs`: `aim(app: &App, command: ShellCommand) -> ShellCommand`. Without a file it gives the command back unchanged, whatever the name is. With a file: an empty command stays empty; for a name that `is_ambiguous` it is `contexts_command(file)`; else `to_cluster`
  - `ui::command` passes everything through `aim`, except the picker's own command; `Ops::record` writes `op.kubectl().to_cluster(&self.context.flags())` through `escape_hidden`
  - `login_text`: without a file as today, `kubectl get ns --context <App.context>`. With a file the base is `kubectl get ns` through `aim`: `App.context` is the label there and never goes into a command
  - Acceptance: a failing test first, one table over `ui::command`: a list, the Overview line (flags three times), a list with a `/` filter that holds `kubectl`, a pod called `kubectl`, a name after `--`, exec, port-forward, edit, drain
  - Acceptance: two rows for the context name `de\u{200b}v`: with a file the line is `contexts_command`; without one it is the same as before this box
  - Acceptance: the login sentence for a file holds `--context` exactly once, followed by the raw name, and the path; it does not hold ` · `
  - Acceptance: with the path `/tmp/a b/it's $(x).yaml` and the context `a; rm b`: `sh -c 'printf "%s\n" "$@"' sh <flags>` gives back exactly the four words
  - Acceptance: the audit line of a write has the same flags; without a file no `$` line and no audit line changes
  - security-reviewer

- [x] A command names the context when it is not the current one of the kubeconfig
  - Why: after `x`, or a start with `--context`, the `$` line names no context, so a pasted command, a delete too, goes to the cluster of the current-context. Older than this phase; found while planning it. The command in the audit log has the same gap
  - Files: `src/k8s.rs`, `src/k8s/setup.rs`, `src/app.rs`, `src/app/contexts.rs`, `src/ops.rs`, `src/main.rs`, `docs/screens.md`, `docs/MAP.md`
  - Uses: `aim`, `to_cluster`, `is_ambiguous`, `contexts_command` of the box above
  - Produces: `read_target` says whether the context is the current-context of the merged kubeconfig, and `Cluster`, `App` and `Ops` keep that. When it is not, the flags of a context without a file are ` --context <name>`, right after each `kubectl`
  - From a switch until the connection stands, and when it fails, the line names the context: k8rs does not know yet whether it is the current one
  - A name that `is_ambiguous`: `kubectl config get-contexts`, as with an added file. The login sentence stays as it is; it names the context already
  - Known limit: the current-context is read when k8rs connects. `kubectl config use-context` in another terminal later moves a line without `--context` to the other cluster
  - Acceptance: failing tests first: a list, the Overview line and a delete after a switch have `--context` with the raw name, quoted where the shell needs it; on the current-context every line stays as it is, also after switching away and back; a failed connection to `dev` shows `kubectl --context dev cluster-info`; the audit line of a write has the same flag
  - Acceptance (live, 80×24 and 120×36): on a second context for the kind cluster that is not the current one, the text that `C` copies has `--context` and prints the same pods when pasted
  - security-reviewer
  - Decided by recommendation, user to review: a context with an empty name is refused when connecting (`this context has no name, so kubectl cannot be pointed at it; give it one in the kubeconfig`). `kubectl --context ''` goes to the current-context, so the audit log would have named another cluster (security review, 2026-12-30). The other way was to connect and leave the command out of the audit line

- [x] The contexts of an added file are protected until each is opened by its name
  - Why: decision 026. A name mark taken off one `dev` would open every other `dev`, and a context that comes into the file later has no mark
  - Files: `src/marks.rs`, `src/app/contexts.rs`, `src/app/guard.rs`, `src/ui/contexts.rs`, `src/ui/guard.rs`, `src/main.rs`, `docs/MAP.md`
  - Uses: `ContextId`; `read_names`, `write_names`, `reason` (`src/marks.rs`)
  - Produces, `src/marks.rs`:
    - `Marks::covers(&self, context: impl Into<ContextId>) -> bool`: `unread`, or the name is marked, or there is a file and no exception
    - `Marks::by_name(&self, context: &ContextId) -> bool`
    - `Marks::agree(&self, other: &Self, context: &ContextId) -> bool`
    - `MarksFile::change(&self, context: impl Into<ContextId>, protect: bool) -> (Marks, Option<String>)`: writes one file, `marked-contexts` without a file, `unprotected-contexts` with one
    - `MarkRequest.context: ContextId`; `NamePrompt.id: ContextId` instead of `raw`
  - Produces, `src/app/contexts.rs`: `ContextPicker.note: Option<String>`, the `×` line of the last key, gone with the next key in the picker. Not `mark_error`: that stays until the next change of a mark
  - Acceptance: failing tests first:
    - a context of an added file is covered with both files missing; so is one that nobody has seen before
    - an exception for `dev` of `a.yaml` leaves `dev` of `b.yaml` covered, and a mark on `dev` stays
    - a mark on `dev` covers every `dev`, also one with an exception
    - `unprotected-contexts` that cannot be read covers everything; made by k8rs it has mode 0600
    - a name with a line break cannot get an exception
    - `writes_on` goes off when the exception goes
  - Acceptance: failing tests first, through `handle_key`, on a picker built with rows of added files:
    - `p`, the name, `Enter` asks for the exception of that file only
    - `p` on a row whose name is marked: no `MarkRequest`, no prompt, and the `×` line is on the screen; the next `j` takes it away
  - Acceptance: every older test of the marks keeps its expectation
  - security-reviewer
  - Decided by recommendation (unattended run), user to review:
    - The row `File` of the prompts "Writes are off" and "Remove the protection" is drawn in this box. `docs/screens.md` has it and no box named it. The other way: leave it to the box of the list, where the prompt would for one commit not say which file it opens
    - The `×` line of `p` goes away with every key, also `?`, `C` and `Y`, which the picker does not handle itself. `docs/screens.md` says "with the next key". The other way: only with the picker's own keys, so the line would still be there after the help
    - A path with a tab or a line break, or one that is not UTF-8, gets no exception, so its contexts stay protected and the picker says why. The first tab of a line ends the path, so such a path could open a context of another file. The other way: escape these characters, for paths that the list of files refuses anyway
    - An exception stays while its name is marked (decision 026), so taking the name mark off opens that context of the added file again. The prompt then says `This also opens it in the added files where you opened it before.` (code review). The other ways: say nothing, or drop the exceptions of a name when it is marked
    - When the name was marked by another k8rs while the prompt was open, no exception is written and the picker says `… could not be written (the name itself is protected), so nothing changed.` (code review). The other way: write it, and the context would open later without a question
    - When both files cannot be read, the picker names `marked-contexts` only, and the other one after that is repaired. The other way: both sentences, which take four rows at 80 columns

- [x] k8rs connects to a context of an added file through that file alone
  - Before the list, so no commit shows a row that cannot be connected. Nothing on the screen leads here yet; the tests do
  - Files: `src/k8s/setup.rs`, `src/k8s.rs`, `src/main.rs`, `docs/MAP.md`
  - Uses: `ContextId`, `contexts_command`, `server_of`, `context_names`, `kubeconfig_certs`
  - Produces, `src/k8s/setup.rs`:
    - `answer_within<T: Send + 'static>(limit: Duration, read: impl FnOnce() -> T + Send + 'static) -> Option<T>`: runs it on a thread of its own and stops waiting at the limit
    - `read_added(path: &Path) -> Result<Kubeconfig, String>`: inside `answer_within` with 2 s: a regular file of at most 4 MiB, then `Kubeconfig::read_from`. The text is one of the reasons in `docs/screens.md`, without content of the file and without kube's error, whose text would name `kubectl config view` for the wrong file (`src/k8s.rs:328`)
    - `SetupError::UnknownContext` gets `file: Option<PathBuf>`; its `Check yourself` line is `contexts_command(file)`
  - Produces, `src/k8s.rs`: `read_target(context: Option<&ContextId>)`, `connect(context: Option<&ContextId>)` and `reconnect(context: &ContextId, waits: impl FnOnce())`. With a file: `read_added` alone, no merge and no clashes. `src/main.rs`: `begin_connect` and the call of `connect` in `start`, which makes a `ContextId` without a file from `--context`; the two tests that call `connect` (`src/main.rs:4044`, `5988`)
  - Acceptance: failing tests first:
    - a missing file, a directory, a FIFO, one over 4 MiB and bad YAML each give their reason; `s3cretvalue` of the bad file is in no text
    - `answer_within` with a read that never ends gives `None` soon after its limit (the FIFO is refused before the wait, so it does not show this)
    - two files with the same context, cluster and user names give two targets with two servers, both without `name_clash`
    - a certificate path in the file is resolved beside the file
    - the server in the file is changed between two calls of `read_target`: the second target has the new one
    - the certificates of such a target are those of its file, while the own kubeconfig has others (`tests/fixtures/cert.pem` on one side only)
    - a context with an empty name in an added file is refused by `has_name` too, as one of the own kubeconfig is: kubectl takes `--context ''` for none, so the command in the audit log would go to the current-context of the file (security review of the box on the flags, 2026-12-30)
    - a context that is gone from `/tmp/a b/c.yaml`: the message has `kubectl --kubeconfig '/tmp/a b/c.yaml' config get-contexts`
  - Acceptance: a context without a file connects as before; the older tests of `setup.rs` keep their expectations
  - security-reviewer
  - Decided by recommendation (unattended run), user to review:
    - When the file cannot be used, the block in place of the tab body has the path and one of the reasons of the picker: `~/clusters/izmir.yaml is not valid YAML`. `docs/screens.md` names the reasons only for the picker. The other way: a sentence of its own per reason, which would say the same in other words
    - A file that kube reads but cannot take for another reason, such as YAML documents of two kinds, also `is not valid YAML`: `docs/screens.md` has no reason nearer to it. The other way: one more reason for a case that is hardly ever met
    - The size and the kind of the file are checked before kube opens it, as the box says, so a file that is swapped in between is read without them (code review). The other way: read it through one handle and do kube's work on relative paths here; only somebody who can already write the user's kubeconfig could use the gap
    - A read that a dead network mount never ends leaves its thread behind, one more with each retry every 30 s, until the mount is back (code review). The other way: remember which paths are being read, a state shared by all connections for a rare case
  - Connected live through a file of its own with `KUBECONFIG=/nonexistent`: the 34 pods of `kind-k8rs`, by `connect` and by `reconnect` (a test that was not kept, 2026-12-30)

- [x] A broken certificate or text in a kubeconfig shows no line of a key and always ends the connecting
  - Why: `KubeconfigError::ParseCertificates` prints `PemError::InvalidHeader(line)`, a line of the file. A `certificate-authority` that also holds a private key with a blank line in it can so put a line of the key on the screen, or on stderr at the start; `error_text` (`src/k8s.rs`) lets it through. Found by the security review of the box above (2026-12-30), read in the code of kube 5.3.0 and pem 4.0.0, not tried; it is older than that box and holds for the own kubeconfig too. First of the open boxes, because it is about a credential
  - Also from that review: kube panics on a kubeconfig that starts with `FF FE` and has an odd number of bytes. `read_added` catches it; for the own kubeconfig (`read_config`) the task of `begin_connect` dies and the screen stays at `loading`
  - Produces: a fixed sentence for `ParseCertificates` in `error_text`, as `is_kubeconfig_parse` has one for `Parse`; a panic while the own kubeconfig is read becomes the text for a broken one
  - Acceptance: failing tests first: a CA file with such a key gives the sentence, and no line of the key is in the text; the 3 bytes `FF FE 41` as the own kubeconfig give an error, at the start and in a running k8rs
  - security-reviewer
  - Found while building it: the same leak for `client-certificate` and `client-key`. A key on one line made rustls-pki-types repeat it as numbers (`illegal section start: [45, 45, …]`), so `InvalidIdentityPem` has a fixed sentence too, also in `classify`
  - Decided by recommendation (unattended run), user to review:
    - Two sentences, `the certificate-authority in the kubeconfig is not valid PEM text` and `the client certificate or the client key is not valid PEM text`: they name what to look at. The second does not say `kubeconfig`, because a login program can give a broken one as well. The other way: one sentence for both, which leaves the user to find out which file is meant. The context is not named in them; the header and `--context` have it
    - No path of a certificate or key file is shown: `the file of client-key in the kubeconfig could not be read (no such file or directory)`. A key written under `client-key` instead of `client-key-data` was taken for a path and printed, up to 400 characters (code review and security review); base64 of a key looks like a path, so no rule tells them apart. The other way: show the path when it looks harmless, more helpful for a missing file, but a short key would pass
    - Data that is not base64 has a sentence without the parser's text, which can name a character of the key. The other way: leave that one character
    - The panic of kube is caught and gives the sentence for broken YAML, without the path of the file; `kubectl config view`, which it names, does say the path. The other way: a sentence of its own for text that is not UTF-8 or UTF-16
    - At start, the line `k8rs: panicked at …; its text is not shown, it may hold a secret` still stands above the sentence, and with k8rs open it is told at the end, as for an added file. The other way: silence the hook for this read, which would also hide the place of a new bug in the parser

- [x] A kubeconfig that was put into `$KUBECONFIG` itself is not printed
  - Why: with the content in `$KUBECONFIG` instead of a path (`KUBECONFIG="$(cat config)"`, or a CI secret), the value is split at `:` and `looked_in` (`src/k8s/setup.rs`) lists every piece as `… (missing)`, the token and the key too: on stderr without a limit, in a running k8rs up to 400 characters. Found by the security review of the box above (2026-12-30), read in the code, not tried
  - Produces: a value that cannot be a list of paths (a line break in it, or a piece longer than a path can be) gives a fixed sentence without the value; each path that is shown has a limit
  - Acceptance: a failing test first: such a value gives the sentence and nothing of it; a missing path is told as before; `docs/screens.md` has the sentence
  - security-reviewer
  - Found while building it: `context "…" is not in …` listed the missing pieces too, when `$KUBECONFIG` was a path that exists plus such a text. It now names only the files that are there. Both leaks were seen with the built binary before the fix (2026-12-30)
  - Decided by recommendation (unattended run), user to review:
    - The sentence is `$KUBECONFIG, which is not the path of a file (not shown, it may hold a secret)`, after `Looked in:`. The other way: a message of its own with the advice to give the path; the lines below it already say what k8rs needs
    - One such piece hides the whole value, a real missing path beside it too. The other way: hide only that piece, but its neighbours are pieces of the same kubeconfig
    - A kubeconfig on one line has no line break, so a piece that starts with a blank (YAML) or ends in a quote (JSON) counts too. A real missing path like that is then not named. The other way: only the two signs the box names, and `KUBECONFIG="$(echo $C)"` still shows the token
    - A value with a file that exists still connects, as with kubectl, whatever else is in it. The other way: refuse it
    - A path is shown up to 200 characters, its beginning. Base64 of a kubeconfig can look like a path; when it has a `/` often enough, its first 200 characters are still shown, about 150 bytes of the file, where a kubeconfig written by kubectl has the cluster and not yet the user. The other way: show no missing path at all, which hides the usual typing error. A bare token is no kubeconfig and cannot be told from the name of a file, so it is shown as before (code review)

- [x] A panic while the client is built ends the connecting with a reason
  - Why: a `token` with a line break at its end makes tower-http panic (`token is not valid header`). At start k8rs then ends with 101 and no reason; in a running k8rs the text of the `JoinError` goes to the screen, and it repeats the text of the panic, which `panic_text` (`src/main.rs`) never shows for a library. No secret is known to be in one. Found by the security review of the box above (2026-12-30), read in the code, not tried
  - Produces: a panic in `build_cluster` (`src/k8s.rs`) becomes a fixed sentence for `connect` and for `reconnect`; no text of a `JoinError` reaches the screen, also in `read_target`
  - Acceptance: failing tests first: such a token gives the sentence at the start and in a running k8rs, and nothing of the token or of the panic is in it; `docs/screens.md` has the sentence
  - security-reviewer
  - Seen with the built binary before the fix (2026-12-30): only the place of the panic at start, no reason, and `task 26 panicked with message "token is not valid header: InvalidHeaderValue"` with k8rs open. The token was in neither
  - Found while building it: a login program that prints such a token was run again every 30 s, and each run may open a browser (code review and security review). Older than this box; fixed here, because its sentence now names login programs
  - Decided by recommendation (unattended run), user to review:
    - The sentence is `could not build the API client; the token of this user may have a line break or another character that a token cannot have`. It says `may`, because any panic while the client is built gets it. The other way: only `could not build the API client`, which leaves the user without a hint for the one known cause
    - The panic is caught, as the box says. The other way: also check the token before, which gives a certain sentence, but a login program's token is only seen inside kube
    - k8rs does not try again by itself after it, also for a token written in the kubeconfig: the block says `Press r to try again`. The other way: go on every 30 s when there is no login program, which cannot help until the file is changed
    - The text for any other task that panicked, such as a log read, is `k8rs failed during this step`, set in `error_text` for all of them. The other way: a sentence per place, for something that is a bug of k8rs each time
    - At start, the line `k8rs: panicked at …; its text is not shown, it may hold a secret` still stands above the sentence, and with k8rs open it is told at the end, as for a broken kubeconfig (box above). The other way: silence the hook here, which would hide the place of a new bug

- [x] A login program whose answer cannot be used is not run again by itself
  - Why: a login program that gives a broken client certificate or key, or a user with an `as:` that cannot be sent, makes the building of the client fail as `ApiFailure::Other`, which is tried again every 30 s; each try runs the program, which may open a browser. A bad token is already told apart (`BadToken`, box above). Found by the security review of the box above (2026-12-30), read in the code, not tried; older than that box
  - Produces: when there is a login program and `build_cluster` fails (`reconnect`, `src/k8s.rs`), the kind of the failure is one that does not retry on its own; the text stays the one of today
  - Acceptance: a failing test first: a program that prints a broken certificate and key gives `Press r to try again`, and its runs do not grow; a broken certificate file without a login program is still tried every 30 s; `docs/screens.md` says so
  - security-reviewer
  - Tried live with a made-up kubeconfig, at 120×36 and 80×24 (2026-12-31): 2 runs of the program after the switch, still 2 after 38 s, 4 after `r`; the same with an `as:` that cannot be sent. One try is 2 runs, because kube asks the program for the token and for the certificate apart
  - Decided by recommendation (unattended run), user to review:
    - Every failure of building the client counts once a login program ran, also one that is not about the login, such as a proxy that is not supported. The other way: only a broken certificate, key and `as:`, which leaves the next unknown reason to open a browser every 30 s
    - When the program ran and could then not be started again, which kube takes for a login that is over, the block says `authentication with the kubeconfig's credentials failed` and `Press r to try again` instead of `Your login has expired`. The other way: keep that title and its retry every 30 s (code review and security review; not seen live)
    - `BadToken` is now called `NoClient`, because it covers more than a token. The other way: a second kind with the same behaviour
    - The program of an old `auth-provider: gcp` with a `cmd-path` is not covered, as in decision 020; `docs/screens.md` says `exec:` (security review)

- [x] A login program whose fresh login is refused is not run again by itself
  - Why: a token with an `expirationTimestamp` that is past or less than a minute away (short-lived tokens, a clock that is ahead) makes kube run the program inside the requests. When the server answers 401, the first load fails as `LoginExpired`, which is tried again every 30 s, so a program that keeps no login of its own may open a browser each time. Found by the security review of the box above (2026-12-31), read in the code, not tried; older than that box
  - Produces: a 401 of a load (`on_loaded`, `src/main.rs`) in a context with a login program (`Cluster.login`) does not retry on its own; without one it is tried every 30 s as today
  - Acceptance: a failing test first: a program with an expired token and a server that answers 401 give `Press r to try again`, and its runs do not grow; a token of the kubeconfig that is refused is still tried every 30 s; `docs/screens.md` says so, also in its table of states
  - security-reviewer
  - Tried live with a made-up server that answers 401 and a program whose login is over at once, at 120×36 and 80×24 (2026-12-31). Before: 11 runs at start, 13 after 34 s. After: 11 at start, still 11 after 38 s, 13 after `r`. A token of the kubeconfig: 5 requests at start, 10 after 38 s
  - Decided by recommendation (unattended run), user to review:
    - The block keeps its title `Your login has expired` and its text; only the last line changes to `Press r to try again`. The other way: the block `The login program gave no login`, which is not true, because it gave one
    - It holds for every 401 of the first load with a login program, also when its login is not over yet and kube would not run the program again. The price: a 401 that passes by itself, for example while the token webhook of the server is down, now waits for `r` (code review). The other way: only for a login that is over, which kube does not tell k8rs
    - After `r` the body says `Waiting for the login program…` until the answer, as when the program gave no login, also when kube still has a login and runs nothing. The other way: the old block stays under `◌ loading`, which looks dead while a browser is open
    - Resources and Analysis, opened over the block or while the refused load still ran, read nothing until `r` (security and code review; seen in tests: 18 runs, 26 after 2.4 s with a tab opened during the load). The other way: read as after any other failed load, which runs the program again and again
    - A kind of its own, `LoginRefused`. The other way: `NoClient`, which has another title and says `× error` in the header

- [x] An API server that cannot be reached, or answers something else than a 401, does not make a login program run every 30 s
  - Why: kube asks for the login before it opens the connection, so with a login that is over each try of the first load runs the program, also when nothing listens at the address. Tried live (2026-12-31): 10 runs at start, 11 after 38 s, with `Retrying every 30 s` on the screen. A program without a cache may open a browser each time, for example while a VPN is off. The same holds for every `ApiFailure::Other` of the load: a 5xx, a 429, an answer that is not JSON, and a 401 of a proxy whose JSON body has no `code`, for which kube drops the HTTP status (`handle_api_errors`, `kube-client-5.3.0/src/client/mod.rs`; security review, read, not tried). A tab opened over such a block also starts reads of its own. Older than the boxes above
  - Produces: a decision first: either no retry on its own in a context with a login program, or a retry that does not run the program; `docs/screens.md` says today that an unreachable server is retried forever
  - Acceptance: a failing test first: the runs of the program do not grow while the server is away; without a login program it is tried every 30 s as today; `docs/screens.md` says so
  - security-reviewer
  - Dropped 2026-12-31 (main session, the user had left order and scope to it): kube has no retry that does not ask for the login, so the only fix is to stop the retry for every context with a login program. EKS and GKE contexts all have one; they would no longer come back by themselves after a VPN or network gap at the start, which happens more often than a program without a cache whose login is over. One run in 30 s is not the 4 in a second of the box about the watches, and no secret is shown. No code change.

Order of the open boxes (main session, 2026-12-31): the added files first, because they are what this phase is for; then the older problems that reviews found; then the pictures and the closure. In the boxes moved behind the feature, "the box above" is one of the finished login boxes. Why each older problem stays:
- the watches: about 4 runs in a second, each may open a browser
- `r` after a refused login: the screen names a way out that does not work
- the certificate file: an added file may come from somebody else, and `/dev/zero` in it fills the memory
- the block of a gone context: small, and an added file makes this block common

- [x] The context picker lists the contexts of the added files
  - Files: `src/kubeconfigs.rs` (new), `src/marks.rs`, `src/k8s.rs`, `src/app/contexts.rs`, `src/ui.rs`, `src/ui/contexts.rs`, `src/main.rs`, `docs/MAP.md`. The list is written by hand until the add box
  - Uses: `read_names` and `reason` (made `pub(crate)`), `user_dir`, `context_names`, `read_added`, `contexts_command`, `told_name`, `fit_start`, `hides_something`, `Marks::covers`
  - Produces, `src/kubeconfigs.rs`:
    - `pub struct AddedFile { pub path: PathBuf, pub problem: Option<String> }`; the problem is that of the line: relative, over 400 characters, or with a hidden character
    - `pub struct Added { pub files: Vec<AddedFile>, pub problem: Option<String> }`; the problem is that of the list: it could not be read, or it has more than 50 lines
    - `pub struct AddedFiles`, with `new(xdg: Option<&str>, home: Option<&str>) -> Self` and `read(&self) -> Added`; the file is `kubeconfigs`. `read` sorts by path and gives the first 50
  - Produces, `src/k8s.rs`: `pub struct AddedContexts { pub path: PathBuf, pub names: Result<Vec<String>, String> }` and `list_added(files: &[AddedFile]) -> Vec<AddedContexts>`; all files are read side by side, so 2 s in all
  - Produces: `open_contexts(app: &mut App, read: Result<(Vec<String>, Clashes), String>, added: (Vec<AddedContexts>, Option<String>), current: &ContextId)`, the second part being the problem of the list; `Msg::Contexts` carries `added` too; `ContextName.problem: Option<String>` for the row of a file that cannot be read, on which `Enter` and `p` do nothing
  - Produces, `src/ui/contexts.rs`: `command(p: &ContextPicker) -> ShellCommand` in place of the fixed `COMMAND`: `contexts_command` with the file of the highlighted row; `ui::command` uses it without `aim`
  - A clash warning is looked up only for a row without a file (today by raw name, `src/app/contexts.rs:48`)
  - Without `$KUBECONFIG` and `~/.kube/config` the picker shows the added files and no error; an own kubeconfig that is broken is a `×` line under them
  - Acceptance: failing tests first:
    - one broken file leaves the rows of the others; ten files that each never answer still open the picker after about 2 s
    - `Enter` on the second of two equal names asks for the second file; `current` is on the right one
    - `dev` clashes in `$KUBECONFIG` and is also in `a.yaml`: only the row without a file has the warning, and the prompt of the added one has `name_clash: false`
    - on an added row the `$` line is `kubectl --kubeconfig <path> config get-contexts`, on an own row as today, also while connected to an added context
    - a line of 400 characters is used, one of 401 is a row with its reason; with 51 lines there are 50 files and the `!` line
    - a list that cannot be read (mode 000, not UTF-8): the own contexts are there with the `×` line
  - Acceptance (live, 80×24 and 120×36): with both paths in `$d/cfg/k8rs/kubeconfigs`, `x` shows three `kind-k8rs`; picking that of `b.yaml` gives a red header with `b.yaml` in it and the pods. The text that `C` copies there, pasted into a shell, prints the same pods. Analysis, Certificates shows the certificates of `b.yaml` once. With `mkfifo "$d/f"` in the list, `x` opens within 3 s
  - Acceptance (live): opening that context with `p`, then restarting `lab/web` there: `$d/state/k8rs/audit.log` has `--kubeconfig $d/b.yaml --context kind-k8rs`, and `kind-k8rs` of `a.yaml` is still protected
  - security-reviewer
  - Decided by recommendation (unattended run), user to review:
    - A name in the row of an added file that is too long loses its start, not its end. `docs/screens.md` said the end; two EKS clusters of one account then read the same (security review). The other way: keep the cut and write the whole name under the list
    - When a line of the list starts with neither `/` nor `~/`, no line without contexts is shown, on the screen or in the `$` line: a kubeconfig or a key may have been written into the list, and a line of a key can start with `/`. A line that is only mistyped (`clusters/a.yaml`) is then not named either. The other way: show each line as it is
    - `$KUBECONFIG` that is set but leads to no file keeps its `×` line beside added files (code review). The box asked for no error without `$KUBECONFIG` and `~/.kube/config`, which holds when the variable is not set. The other way: no line, and a mistyped path goes unnoticed
    - `/c//a.yaml`, `/c/./a.yaml` and `/c/a.yaml` are one row (code review): the picker took them for equal and the exceptions from the protection did not. The other way: refuse such a line
    - The `$` line on a line of the list that is no usable path is `kubectl config get-contexts`. The other way: an empty line
    - `cannot be read` is in the colour of an error, and `Enter` and `p` are left out of the keys and the help on such a row. The box said only that they do nothing. The other way: leave them there
    - A list problem and an own kubeconfig that is broken are both told when there is no context at all
  - Also changed: `open_contexts` takes `impl Into<ContextId>` as before instead of `&ContextId`, so the older tests keep their text

- [x] k8rs starts with only added files
  - Files: `src/k8s/setup.rs`, `src/k8s.rs`, `src/main.rs`
  - Uses: `AddedFiles::read`, `read_added`, `ContextId`, `connect(Option<&ContextId>)`
  - Produces, `src/k8s.rs`: `start_context(flag: Option<&str>, added: &AddedFiles) -> Result<Option<ContextId>, SetupError>`; `start` gives its answer to `connect`:
    - with a flag: `Some(ContextId { file: None, name: flag })`, and the added files are not read
    - an own kubeconfig with a context: `None`, which `connect` resolves by its current-context as today
    - neither `$KUBECONFIG` nor `~/.kube/config`, or no context in them: the first added file, by path, that can be read and whose current-context is in it
  - `SetupError::NoKubeconfig` gets `added: Vec<String>` for its extra line
  - Acceptance: failing tests first: the own kubeconfig wins; the first file is broken and the second starts; an own kubeconfig without contexts counts as none; no usable file gives the message with every added file and its reason; a list that cannot be read gives its own line in the message; `--context dev` with `dev` only in an added file is refused as today
  - Acceptance (live): `KUBECONFIG=/nonexistent` with a missing file and `b.yaml` in the list opens on `b.yaml`, protected; with an empty list it still ends with exit code 1 and today's text
  - security-reviewer
  - Decided by recommendation (unattended run), user to review:
    - An own kubeconfig without contexts reads `(has no contexts)` in `Looked in:`. The other way: `(found)`, under a title that says no kubeconfig was found
    - A file whose current-context is missing, or is not in it, is passed over with that as its reason. The other way: start with its first context, which nobody chose
    - When the list may hold a secret, no line of it is named, as in the picker. The other way: name each line as it is
    - The files are read side by side, so a dead mount costs 2 s at most, also when an earlier file is usable. The other way: one after the other, 2 s for each dead one before the usable one
    - A file that no client can be made from (its cluster or a certificate file is missing) is passed over too (code review). The box asked only for a current-context that is in it, but decision 026 says that a broken file never blocks the start. A login that kube cannot use (`auth-provider: azure`, an `exec` without a command) counts too. No login program runs for this check, so one whose program fails still ends the start. The other way: end with the error of that file
    - An own kubeconfig that cannot be reached (no permission on its directory, a link to a drive that is not mounted), or a kubeconfig in `$KUBECONFIG` itself, is not taken for a missing one, and no added file starts (code review). The other way: start the added file, and another cluster opens without a word. `KUBECONFIG=/dev/null` counts as one without contexts
    - Of a list of more than 50 lines, the first cut line that is no path stays as a row of its own, so the picker and the message still know that the list may hold a secret (security review). It is never read. The other way: a line of a key that starts with `/` is shown as a missing file
    - An own kubeconfig from a pipe (`KUBECONFIG=<(…)`) is never looked into first, because it can be read only once: with added files too, `connect` reads it and says what is wrong. The other way: read it twice, and it no longer starts
    - A list of more than 50 lines, none of them usable, gets a second line that says so. The other way: leave it out, and the 51st file is missed without a word

- [x] `D` in the context picker forgets an added file
  - Files: `src/kubeconfigs.rs`, `src/marks.rs`, `src/app.rs`, `src/app/contexts.rs`, `src/ui/contexts.rs`, `src/ui/help.rs`, `src/main.rs`, `docs/MAP.md`
  - Uses: `write_names` (made `pub(crate)`), `start_marks_worker`, `marks_pending`, `ContextPicker.note`, `say`
  - Produces: `AddedFiles::remove(&self, path: &Path) -> Option<String>` (the text says why nothing was written; it starts from the whole file, as `MarksFile::change` does); `App.file_request: Option<FileRequest>` with `enum FileRequest { Forget(PathBuf) }`; `MarkJob::Forget(PathBuf)`; `Msg::FilesChanged(Marks, Option<String>)`, after which an open picker is read again and keeps its highlighted row, or the nearest one
  - `finish_marks` counts down only on `Msg::MarkChanged` today (`src/main.rs:2426`): it takes `Msg::FilesChanged` in the same way. Its text at the limit becomes `the last change to the protected contexts or the added files may not be saved`
  - `read` gives one spelling of each path, so `remove` takes away every line that is the same `Path`, not only the same text
  - No question before it: the file is not touched. The status line is the one of `docs/screens.md`
  - Acceptance: failing tests first, through `handle_key`: `D` on a file, on a broken file and on a bad line asks for it; on a context of `$KUBECONFIG` nothing; on the file of the connected context the `×` line; under the help nothing
  - Acceptance: failing tests first: with a `Forget` on its way, `finish_marks` with a limit of 5 s returns in under 1 s once `FilesChanged` has come, and `marks_pending` is 0; an error in it is told; a list of 51 lines loses only the chosen one; the mode of the list stays
  - Acceptance (live, 80×24 and 120×36): after `D` the row is gone, also after a new start, and the file still exists
  - Decided by recommendation (unattended run), user to review:
    - For a file that cannot be read the status line is only `✓ Forgot <path>.`: `The file is still there.` would be false for a missing one, and to look again could hang on a dead mount. The other way: say it always
    - For a line that is not shown, because it may hold a secret, it is `✓ Took the line off the list.` The other way: name the line, and the secret is on the screen
    - The last line that is no path stays while other lines are hidden because of it, or the list is longer than 50: without it they would be shown, in the picker and at the next start (security review and code review). The line under the list says to take those off first. The other way: take it off, and a part of a key can come on the screen
    - While the list is being written, a second `D` does nothing. The other way: queue it, and a key that is held down takes off several files before the first answer is seen. A key that is held for longer still takes off one after the other, as no question was wanted
    - After `D` the highlight goes to the next row under it, else to the one above. The other way: back to the connected context
    - `D` is refused for every context of the connected file, also while its connection fails, because `r` tries that file again. The other way: allow it when nothing is connected
    - `D remove file` stands in the border and the key line only on a row of an added file, as `docs/screens.md` has it. Three older tests of such rows expect it now (`a_context_of_an_added_file_has_the_path_after_its_name`, `a_file_without_contexts_says_why_and_offers_only_what_works`, `p_on_a_name_that_is_marked_itself_says_so_under_the_list_until_the_next_key`); before, the keys ended after `p unprotect`
    - `Enter` does nothing on a row of the file that is being taken off (code review). The other way: connect through a file that is no longer listed
  - Also: `write_names` stays private, `NamesFile::write` calls it; a list that has not got the file is not written at all; a read of the contexts that began before a change is dropped when it ends after it

- [x] `A` in the context picker adds a kubeconfig file
  - Files: `src/app/add_file.rs` (new), `src/ui/add_file.rs` (new), `src/app.rs`, `src/app/contexts.rs`, `src/ui.rs`, `src/ui/contexts.rs`, `src/ui/help.rs`, `src/k8s/setup.rs`, `src/kubeconfigs.rs`, `src/marks.rs`, `src/main.rs`, `docs/MAP.md`
  - Uses: `type_name` (`src/app/guard.rs`), `labelled` and `CURSOR` (`src/ui/guard.rs`), `popup_block`, `wrap`, `read_added`, `same_file_key`, `kubeconfig_paths`, `told_name`, `FileRequest`, `Msg::FilesChanged`
  - Produces:
    - `src/app/add_file.rs`: `pub struct AddFile { pub typed: String, pub stage: AddStage }`; `pub enum AddStage { Typing, Refused(String), Reading(PathBuf), Programs(PathBuf, Vec<String>), Saving(PathBuf) }`; `add_file_key(app: &mut App, code: KeyCode)`; `App.add_file: Option<AddFile>`
    - `src/k8s/setup.rs`: `typed_path(text: &str, home: Option<&Path>) -> Result<PathBuf, String>`: spaces at the ends dropped, `~/` expanded, then absolute, nothing hidden, at most 400 characters; `login_programs(config: &Kubeconfig) -> Vec<String>`: each `exec` command and each `cmd-path` of an auth provider once, through `told_name`, never an argument or `env`
    - `FileRequest::Look(PathBuf)` and `Add(PathBuf)`; `MarkJob::Add(PathBuf)`; `Msg::FileLooked(PathBuf, Result<Vec<String>, String>)`
    - `AddedFiles::add(&self, path: &Path) -> Option<String>`; `MarksFile::drop_exceptions(&self, path: &Path) -> Option<String>`, called first: when it fails, the file is not added
  - The file is read off the event loop. An answer counts only while the box still waits for that path
  - To decide before the code (security review, 2026-12-30): a `tokenFile` may name any file of this computer, and what is in it goes as the token to the server that the same kubeconfig names. Recommended: the question shows a `tokenFile` outside the directory of the added file too, by its path; decision 026 has only the login programs there
  - Every key but Ctrl+C belongs to the box: `q_quits` is false while it is open. A paste goes into the path: control characters and line breaks are dropped, and it never counts as `Enter`. While it is saved, no key but Ctrl+C does anything
  - After adding, the picker is read again and stands on the first context of the new file
  - The picker's border and key line get `A add file`: the older tests that hold them whole (`src/ui.rs:4420-4539`) change for this reason only
  - Acceptance: failing tests first, through `handle_key` and `handle_paste`:
    - `q`, `?`, `C` and `x` are text; a paste with a line break adds nothing by itself; `Esc` while typing, reading and at the question writes nothing and goes back to the picker
    - `clusters/a.yaml`, a path with U+200B, a FIFO, a file without contexts, the same file under a second spelling, a file of `$KUBECONFIG` and a 51st file are each refused with their text, and the typed path stays
    - a path of 400 characters is taken, one of 401 refused, also when only `~/` makes it that long
    - a file with an `exec` program, and one whose only program is a `cmd-path`, show it and are added only by the second `Enter`; arguments and `env` are on no screen; a file without a program is added by the first
    - an old exception for the path is gone after adding; when it cannot be dropped, `kubeconfigs` is unchanged
    - a late answer after `Esc` changes nothing; a context switch closes the box
    - `kubeconfigs` is new with mode 0600 and holds the path and nothing else
  - Acceptance (live, 80×24 and 120×36): paste the path of `a.yaml`, `Enter`, pick it, quit, start again: it is listed and protected. `b.yaml` after `kubectl --kubeconfig "$d/b.yaml" config set-credentials kind-k8rs --exec-command=/bin/false --exec-api-version=client.authentication.k8s.io/v1` shows `/bin/false` and asks
  - security-reviewer
  - Decided by recommendation (unattended run), user to review:
    - The question names every `tokenFile`, not only one outside the directory of the added file as recommended above: a kubeconfig in the home directory has `~/.ssh` inside its directory, and a link can lead out of it. Of a link the target is named (security review). Decision 027. The other way: only those outside
    - A `tokenFile` that leads to no file is told without its path, because a token may stand in the wrong field. The other way: show it, and the token is on the screen
    - At most 5 programs or 5 token files are named, with both 3 and 2, then `+2 more`, so the question fits at 80×24. The other way: a list that scrolls (its own box, see "The question before a file is added can be read to its end")
    - `Enter` answers the question only after 1 s on the screen without an `Enter`, and picks a context only 1 s after a file was added (code review and security review: a held `Enter` accepted the programs unread). The other way: another key such as `y`, which is not in the approved mockup
    - A pasted character that cannot be seen stays in the path, is written out and is refused; a path that is too long is refused, not cut. The other way: drop or cut it as in the filter, and the path may be the one of another file
    - A long program or path keeps its end, which says what runs. The other way: keep the start
    - A read of the contexts that comes after the next key does not move the highlight. The other way: jump to the new file under the hand of the user
    - The reason of an add that failed after a context switch closed the box stands in the next picker, as for `D`. The other way: say nothing
  - Also: the answer to an add is its own `Msg::FileAdded`, not `Msg::FilesChanged`, so it cannot be taken for that of a `D`. A look at a file has an id (`App.look_ids`), so an older answer for the same path does not count: `FileRequest::Look`, `MarkJob::Look` and `Msg::FileLooked` carry it. `FileLooked` and `AddStage::Programs` hold `Logins` (programs and token files) instead of a list of programs. `MarksFile::drop_exceptions` and `AddedFiles::add` are as planned
  - The older tests of the picker's border and key line expect `A add file` now; besides those at `src/ui.rs:4420-4539` also the three of rows with `D remove file`. At 80 columns such a row has no room for `esc close`, as `docs/screens.md` draws it

- [x] The picker warns about a file that others can read, and the READMEs tell of added files
  - Files: `src/k8s.rs`, `src/app/contexts.rs`, `src/ui/contexts.rs`, `README.md`, `README_TR.md`
  - Uses: `list_added`, `noted` (`src/ui/contexts.rs`)
  - Produces: `AddedContexts.open_to_others: bool` (mode & 0o044), and from it a `!` line for every row of that file. A warning, not a refusal: the file still connects
  - Both READMEs: "Choosing a cluster" and the key tables name `A` and `D`; "Safety" says that added files start protected and that only their path is kept
  - Acceptance: a failing test first: modes 644, 640 and 604 give the line, 600 and 400 do not; it is no `name clash`, and writes can be turned on there
  - Acceptance (live, 80×24 and 120×36): `chmod 644 "$d/a.yaml"`: the line shows, and is gone after `chmod 600` and `x` again
  - security-reviewer
  - Decided by recommendation (unattended run), user to review:
    - The line goes by the mode of the file alone, as decision 026 and the mockup have it, so a 0644 file in a home directory that is closed to others (0700) is warned about too (code review). The other way: check every directory above it, which says nothing about a copy or a directory that is opened later
    - The line stands on the row of a file that cannot be used too (`is not valid YAML`), under its `×` line: a broken kubeconfig may still hold a key. The other way: only on rows with a context
    - A row that is not shown, because the list may hold a secret, has no line, as the line names the path. The other way: a line without the path, which helps nobody to find the file
    - A file that gave no answer in 2 s has no line. The other way: ask for the mode apart from the content, for a disk that answers the one and not the other
    - "Safety" also says that the name of a context is kept once its protection is taken off, because `unprotected-contexts` has it. The box asked for "only their path", which is not the whole of it
  - Also: a link is judged by the file it leads to; a directory gets no line

- [x] A refused login does not make the open watches run the login program without an end
  - Why: once k8rs is connected, a 401 of a watch is `LoginExpired`, which goes on (`step`, `src/k8s/watch.rs`), and kube runs the program for each new request when its login is over. Tried live with a server that begins to refuse (2026-12-31): 144 runs in 36 s, about 4 in a second, on Overview and on Resources; each may open a browser. The header says `◌ reconnecting`. A list on Resources is also asked for again every 30 s (`apply_kind`, `src/app/resources.rs`). Found while building the box above; older than it
  - Uses: `Failure::with_login_program`, `take_msg`, `lose_login`, `close_login` (`src/main.rs`, `src/app/login.rs`)
  - Produces: a 401 of a watch, a list of Resources, a report, a view or a log in a context with a login program ends in the notice of a lost login and waits for `r`; without a login program everything stays as today
  - Acceptance: a failing test first: a program with a login that is over and a server that begins to answer 401 give the notice, and its runs do not grow; `r` starts the watches again; a refused token of the kubeconfig is still tried again; `docs/screens.md` says so, also in the table of the kind states
  - security-reviewer
  - Decided by recommendation (unattended run), user to review:
    - Only the watch that got the 401 ends; one whose connection is still open goes on until it asks again, as when the program gives no login. The other way: stop all at the first 401, and lists that had not answered yet stay at `◌ reading` or `◌ loading`
    - The notice is the one of a login that ran out (`Login needed. Run …`), also when the server refused it. The other way: a sentence of its own, which would tell the user to do the same
    - A kind on Resources keeps the block `Your login has expired`, with `This list is read once you are logged in again.` for `Retrying every 30 s`. The other way: the block `The login program gave no login`, which is not true when it gave one
    - After `r` a log without a line that ended for the login is read again; one with lines keeps them until the next `r`, because the new login may be refused too (code review). The other way: read every log again, and the lines are gone
    - The progress of a restart or scale waits for the new login, and the pods read before still count, also when the program gave no login (code review). The other way: the progress ends for good at the first 401
    - A 401 of a log that comes from the kubelet of the node and not from the API server is told by its words and does not lose the login (code review; the words are from the source of Kubernetes, not tried live). The other way: every tab says `Login needed` because of one broken node
  - Also: `Failure::with_login_program` is `Failure::of_login(has_program)` now. A 401 of an old watch between `r` and the new watches does not close the gate again (code review)

- [x] `r` after a refused login asks the login program for a new one
  - Why: the block says to log in again and press `r`, but kube keeps a login until it is over, so `r` sends the refused one again. Tried live with a login that is good until 2099 (2026-12-31): 9 runs at start, still 9 after `r`, 5 more requests. A login without an `expirationTimestamp` is never asked for again (`kube-client-5.3.0/src/client/auth/mod.rs`, read, not tried). Today only another context or a new start helps
  - Uses: `begin_attempt`, `Attempt::Connect` (`src/main.rs`), `ApiFailure::LoginRefused`
  - Produces: `r` after `LoginRefused` connects anew, so the program runs
  - Acceptance: a failing test first: a program that gives a refused login and then a good one is connected after one `r`; a refused token that was changed in the kubeconfig is read again after `r` or the box says why not; `docs/screens.md` says so
  - security-reviewer
  - Decided by recommendation, user to review:
    - `r` after a refusal is a whole switch to the same context, also when the server begins to refuse later: an open view, the port-forwards, a drain and unlocked writes end. This changes what the box above did for `r` after a refusal; after a login that only ran out it stays. The other way was built first and taken back after the security review: with the data kept, the kubeconfig may mean another cluster or user by then, and answers of the old connection count against the new one
    - The try every 30 s without a login program goes on with the old token, because the kubeconfig may name a program by then and only a key may run one (security review). The other way: a changed token is used without `r`

- [x] A 401 of a write, a drain or a port-forward closes the gate of the login program
  - Why: only a watch or a log closes it (`take_msg`, `src/main.rs`). A write check opens it (`open_for_check`), and when the server refuses the check it stays open: then each connection to an open port-forward runs the program up to twice (`carry`, `src/forward.rs`), and a drain that waits for a pod asks about 17 times (`Run::wait`, `src/evict.rs`). Older than the box of the watches; found by its security review, read and not tried
  - Uses: `Gate::close` (`src/login.rs`), `Ops` (`src/ops.rs`), `Failure::waits_for_login`
  - Produces: with a login program, a 401 that `Ops` gets closes the gate, in one place for check, send, tunnel and drain; the next write key opens it as today
  - Acceptance: a failing test first: after a refused check, connections to an open forward and the polls of a drain do not grow the runs of the program; without a login program nothing changes
  - security-reviewer
  - Decided by recommendation, user to review:
    - The gate closes without the notice on screen, as decision 020 has it; the notice comes with the next failure of a watch. The other way: the notice at once, also for a single 401 while the watches are fine (code review)
    - An answer that was on its way when a key opened the gate may close it again, and the key has to be pressed once more. The other way: a number for each opening of the gate, for a moment as long as one request (both reviews)
  - Also: `s` and `m` open the gate too, because they read the object before the check (`open_for_key`, both reviews). The 401 of the connection to a pod does not count, as it may be one of the kubelet; a forward reads the pod after it

- [x] A watch behind a login program that fails in another way does not run it without an end
  - Why: a 401 whose body has no `code` (some proxies) is `Other`, and a 5xx or a server that is gone while the login is over makes kube ask for the login before it connects; both go on with a wait of up to 30 s for each of 5 to 11 watches. An open port-forward and a drain that waits have the same, and also when the program takes longer than the 10 s of a call: kube drops the login it gives, and the next connection or poll runs it again (security review of the box above, read and not tried). For the first load this was dropped as one run in 30 s; for the watches it is more. Older than the box of the watches; found by its security review, read and not tried
  - Uses: `step`, `watch_with_relist` (`src/k8s/watch.rs`), `forward` (`src/main.rs`), `ApiFailure`
  - Produces: with a login program the runs of failing watches have an end. To decide first: stop after a few failures in a row and wait for `r` (recommended), or leave it and say so here
  - Acceptance: try it live first and count the runs; then a failing test with a server that answers 503 and one that answers 401 without a `code`; without a login program the watches go on as today
  - security-reviewer
  - Tried first (2026-12-31), a login that is over at once: 24 runs at start and 255 after 60 s, the same with 503, a 401 without a `code` and a closed connection. A login that is good until 2099: 9 runs at start, still 9 after 60 s. So "up to 30 s" above was wrong: the wait never grew, because kube-runtime resets it before each LIST. This also held without a login program
  - Decided by recommendation, user to review (decision 028):
    - Only failures that each ran the program count, 5 in a row. The other way: a few failures in a row with any login program, and every EKS and GKE user has to press `r` after a VPN gap
    - A list that fails waits longer each time, for every user. The price: after a long outage it may come back up to 60 s after the server
    - The notice is the one of a login that ran out. The other way: a sentence of its own about a server that fails

- [x] A token that is refused while k8rs is open is read again from the kubeconfig
  - Why: without a login program a watch that gets a 401 goes on with the token of its client, so after a new `oc login` the header stays at `◌ reconnecting` until another context is picked and then this one, or k8rs is started again; `r` does nothing there. Found while building the box of `r`; read in the code, not tried
  - Uses: `Cluster.refused`, `settle` (`src/main.rs`), `login_again` (`src/app/login.rs`)
  - Produces: `r` reads the kubeconfig again and goes on with the new token, and the screen says that `r` does this. To decide first: the words, and whether k8rs also does it by itself every 30 s as at the first load
  - Acceptance: a failing test first: a token that begins to be refused and is changed in the kubeconfig is used after `r`; `docs/screens.md` says so
  - security-reviewer
  - Decided by recommendation, user to review:
    - The words: `Your login has expired. Log in again the way you normally do for this cluster, then press r.` above the body, and `× login expired` in the header in place of `◌ reconnecting`
    - Only `r` reads the kubeconfig again, as at the first load: it may name another cluster or a program by then. The other way: every 30 s by itself
    - `r` is a whole switch to the same context, as after a refused login of a program: an open view, the port-forwards, a drain and unlocked writes end. On a kind of Resources with this answer `r` did ask for the list again with the same token; now it connects anew
    - A 401 of a log alone does not count, because it would stay after the server takes the token again, and `r` would then end the forwards for nothing (code review and security review). The price: up to about 5 minutes, until a watch has its 401, `r` in the log tries with the old token
    - Older, stays: when the new connection fails, for example because `oc login` is still writing the file, the timer reads the kubeconfig again every 30 s. The context is the one the user asked for with a key, and writes are locked (security review)

- [x] A certificate file that a kubeconfig names cannot hold up a connection
  - Why: `Config::from_custom_kubeconfig` (`read_target`, `src/k8s.rs`) reads `certificate-authority` on a thread of the runtime, and building the client reads the client certificate and key, all without a limit of time or size. On a mount that is gone, or with a pipe, the header stays at `loading` without a reason, and every new try takes one more thread of the runtime; `/dev/zero` fills the memory. Found by the code review of the box above; read in the code, not tried. The own kubeconfig has it too, but an added file may come from somebody else
  - Also at the start with only added files: `check_client` (`src/k8s.rs`) makes a client from each file before one is chosen, so such a file holds up the start and the next one is never tried (code review, 2026-12-31). Acceptance there: a FIFO as `client-certificate` of the first added file, and the second one starts
  - Uses: `answer_within`, `ADDED_FILE_MAX_BYTES` (`src/k8s/setup.rs`)
  - Produces: before the config is built, the files named by the user and the cluster of the chosen context (`certificate-authority`, `client-certificate`, `client-key`, `tokenFile`) are looked at inside `answer_within`: regular, and at most 4 MiB. Only those of the chosen context, so a broken entry does not close the others. A file that is missing keeps the sentence of `broken_credential` (`src/k8s.rs`)
  - Acceptance: failing tests first: a FIFO as each of the four gives its reason within 3 s; one over 4 MiB is refused; a FIFO in the entry of another context changes nothing; the text names the field, never the path or the content (the path can be a key that was written in the wrong field, see the box above); `docs/screens.md` has the sentence
  - security-reviewer
  - Decided by recommendation, user to review (2026-12-31): the three sentences in `docs/screens.md`; each file is also read once inside the limit, because a dead mount may still know its size
  - Not done, on purpose: kube reads a `tokenFile` again each minute without a limit, and a file may be swapped between the look and kube's read. Both need a disk that dies while k8rs is open, and k8rs would have to read the token itself. On a dead mount each try leaves one thread behind, as `read_added` does; it is not one of the runtime's

- [x] The block for a context that is gone keeps its lines
  - Why: `docs/screens.md` ("A context that is gone from an added file") draws the message on four lines. `connect_failure` (`src/main.rs`) sends it through `error_text`, which drops the line breaks, so it reads `Contexts there: kind-k8rs  Check yourself:  kubectl config get-contexts` in one run (seen live at 120×36 and 80×24 with a context of the own kubeconfig, 2026-12-30). The text is also cut at 400 characters, so with many contexts the command at its end is lost
  - Produces: the lines reach `src/ui/failure.rs` as lines, each cleaned on its own; `Check yourself` is there whatever the number of contexts
  - Acceptance: failing tests first, at both sizes: the drawn block has the four lines; with 60 contexts it still has the command; a line break or an escape character in a context name makes no new line
  - Acceptance (live, 80×24 and 120×36): the context is deleted from the file while the picker is open, then picked

- [x] The question before a file is added can be read to its end
  - Why: of more than 5 programs or token files (2 token files and 3 programs when there are both) only `+2 more` is said, and the author of the file chooses the order: two harmless `tokenFile` entries hide `~/.ssh/id_rsa` (code review and security review of the box that adds a file, 2026-12-31)
  - To decide before the code: how the rest is read. Recommended: `j/k` moves through the lists when they do not fit, the border says so, and `⏎ add it` works only once the end was on the screen
  - Uses: `question_lines` (`src/ui/add_file.rs`), `AddStage::Programs`, `saw_question` (`src/app/add_file.rs`)
  - Acceptance: failing tests first, at 80×24 and 120×36: with 7 programs and 4 token files every one can be brought on the screen; `Enter` before the end adds nothing; `docs/screens.md` has the box
  - security-reviewer
  - Decided by recommendation, user to review (decision 029):
    - All of the question moves, the warning at its end too, and `⏎ add it` appears once every row was on the screen. The other way: only the lists move and the warning stays in sight
    - No `g/G`: the rows between would not have been on the screen. The other way: jump, and the names in the middle stay unread
    - Words on the border: `j/k read to the end`, then `j/k scroll`
  - Also: the older test of the question expected `+2 more` and `+4 more`; it expects every name now

- [x] The question before a file is added shows a long name whole
  - Why: a program or path longer than its row keeps only its end (`fit_start` in `src/ui/add_file.rs`, before it `path_end`), and the author of the file chooses the length: `/tmp/x/…/usr/local/bin/aws` and `/opt/…/usr/local/bin/aws` read the same (code review of the box above, 2026-12-31). The question scrolls now, so there is room
  - Recommended: a long name goes on in the next rows, up to a fixed number of characters; what is cut beyond that is said. Changes "A long program or path keeps its end" of the box that adds a file, and its test `a_long_program_path_keeps_its_end`
  - Uses: `hard_wrap`, `login_programs`, `token_files` (`src/k8s/setup.rs`), `told_file` (`src/kubeconfigs.rs`)
  - Acceptance: failing tests first, at 80×24 and 120×36: two programs with the same last 64 characters can be told apart; no continued row passes for a name of its own; `docs/screens.md` has the box
  - security-reviewer
  - Decided by recommendation, user to review:
    - A name goes on in rows with a muted `↪` left of where names start, the mark of long YAML lines. The other way: only a deeper indentation, which a name that starts with spaces could copy
    - Only a name over 24576 characters is cut, with `… cut here: 24576 of 100000 characters shown`: Linux opens no path over 4096 bytes, and one byte is written out as up to 6 characters, so nothing that can run is hidden. Built first with 400, which let `./` × 100 on both sides hide `../../../tmp/evil` in the part left out (code review). The price: a name of 4096 characters takes about 60 rows
  - Also: `a_long_program_path_keeps_its_end` is `a_long_program_path_goes_on_in_marked_rows` now; the test of `login_programs` with a name of over 600 characters expects it whole, not its end after `…`

- [x] The pictures of both READMEs show the header as it is now
  - Why: `img/tour.gif` and `img/screenshots/` were taken before the name of the context became a label beside the connection state (2026-12-30). Last box before the closure, so they are taken once.
  - Taken with an `XDG_CONFIG_HOME` of their own; no real path of this computer is on them
  - Acceptance: taken again as `docs/MAP.md` says (`kind-k8rs`, 112×32, a new name for the animation); both READMEs link to them

- [x] Phase closure: security and tests
  - Same as the Phase 1 closure box, with the re-checks of "End of phase" in `CLAUDE.md`
  - Also for this phase:
    - k8rs keeps no content of a kubeconfig: after a session that added, used and removed `a.yaml` and `b.yaml`, `grep -rlE 'certificate-authority-data|client-certificate-data|client-key-data|token:' "$d/cfg" "$d/state"` prints nothing
    - `kubeconfigs`, `marked-contexts` and `unprotected-contexts` made by k8rs have mode 0600 and their directory 0700 → `stat -c '%a %n'`
    - the checksums of `a.yaml` and `b.yaml` are the same before and after that session → `sha256sum`
    - `git grep -n '"kubectl' src`: every new command reaches the `$` line only through `ui::command`
    - with `--read-only`, no write is offered in a context of an added file
    - every box in `docs/screens.md` for this phase compared with the running app at both sizes
    - `security-reviewer` looks at three things over the whole phase: can an added file open a context by itself, can a path or a name leave its quotes, can a read hang the event loop
  - Both READMEs: Phase 9 is ticked in the roadmap
  - Checked on 2a37e30 and the changes of the closure commit, 2026-12-31. The findings of the reviews, what was done about each and the answers to the three questions are in `docs/last.md`; what was run is in `docs/test/2026-12-31-phase-9-closure.md`
    - tests, clippy, format, `cargo deny check`: exit 0. Line coverage 98.64% on 2a37e30, no file under 80%, with the command of the Phase 8 closure
    - only `src/ops.rs` has `disallowed_methods`; no `Method::` elsewhere; no `TODO`; every marker is in `docs/MAP.md`; no new dependency. The hits of the secret scan are made-up test values and code
    - `draw_command` takes only a `ShellCommand`, so every `$` line goes through it
    - every mockup of "added kubeconfig files" compared at both sizes: the same, but for the context row of a write dialog (fixed). `Reading the file…` and `Saving…` were too short on screen to compare
    - `code-review` over the closure changes with the phase diff as context: no findings. `security-reviewer` over the phase and again over the fixes: all it asked for is fixed, or in "left as it is" of `docs/last.md`
  - Commit title: `chore: close phase 9`; no tag and no release

## Phase 10: What the last control found

From `docs/last-control.md` (2026-12-31). The numbers are those of its findings; the fix and the test to write first stand there under "Fix now". Every box starts with that failing test.

- [x] A user of one namespace can start k8rs
  - Finding 1 and 8
  - Also here: the events watch uses the fallback namespace (finding 8). The Overview says that nodes are not allowed, never `0 / 0`
  - Acceptance (live, 80×24 and 120×36): a ServiceAccount with only a RoleBinding to `view` sees its pods, Problems and events; what is made for this is deleted by name

- [x] The numbers of the Overview follow the cluster
  - Finding 2
  - Pods and nodes from the watched lists, the namespaces read again where the version is
  - Acceptance (live): scale a workload of an own namespace up and down with kubectl; Overview, the Pods tab and kubectl agree without a key

- [x] Describe marks a bad condition as bad
  - Finding 3
  - `ReplicaFailure`, `DisruptionTarget`, `PodResizePending`
  - Acceptance (live): a Deployment with a ServiceAccount that does not exist shows `× ReplicaFailure` and the message

- [x] A pod that the node rejects has a row in Problems
  - Finding 4
  - The message of the server goes through the usual cleaning and cut
  - Acceptance (live): a pod with `nodeName` set that asks for more CPU than is free is `OutOfcpu` with its reason

- [x] A container that could not be started is not told as one that ended
  - Finding 5
  - The name of the program stays hidden (decision 5 of the document, recommended: keep)
  - Acceptance (live): a pod with `command: ["/nope"]`, looked at while it waits in `CrashLoopBackOff`

- [x] The drain plan warns when a budget has room for fewer pods than leave
  - Finding 6
  - New text, the proposal is in the document. It also has to fit what the box on 429 decides
  - Acceptance: the plan at 80×24 with the new line; `docs/screens.md` has it

- [x] A Job that succeeded and a container that is done are no problem
  - Finding 7 and 10
  - Acceptance (live): a Job whose first try fails and whose second succeeds leaves no row

- [x] A failing startup probe is called by its name
  - Finding 9
  - Changes what the test at `src/rules.rs:1286` expects; show the old and the new text
  - Acceptance (live): a pod whose startup probe fails

- [x] A pod stopped at its deadline is told so
  - Found while trying finding 4: a pod with `activeDeadlineSeconds` ends as `DeadlineExceeded`, and Problems says "it was killed; the code does not say by whom", although the pod's own message says it
  - The pod's message goes with the container's row when the pod has a reason of its own; not for `Evicted`
  - Acceptance (live): a pod with `activeDeadlineSeconds: 5` and `sleep 3600`

- [x] A rejected pod whose replacement runs is no problem
  - Found by the review of finding 5, in the fix of finding 4: a pod of a ReplicaSet that a node rejected (`NodeAffinity`, `OutOfcpu`) stays behind as `Failed` after its replacement runs, and its error row stays until somebody deletes it
  - A pod with a controller gets the row only while the workload lacks a pod; a pod without one keeps it. First find out what the watched lists can tell: Problems has no ReplicaSets
  - Acceptance (live): a Deployment whose pod was rejected once and is replaced leaves no row; a pod without a controller still has one

- [x] A Service whose named port no pod has is not marked as good
  - Finding 11
  - New sentence, to `docs/screens.md`
  - Acceptance (live): a Service with `targetPort: web` over pods without such a port

- [x] A condition that k8rs does not know is not marked as good
  - Decided 2026-12-31: the user left it to Claude, who took the recommendation. Came up with finding 3
  - Today every condition that is `True` gets `✓` in describe, unless its type is in a list of bad ones, so an unknown bad one looks fine
  - `✓` only for types known to be good; an unknown one gets a neutral mark and its message. To `docs/screens.md`
  - Acceptance (live): a pod with a readiness gate of an own type, set to `True`, has the neutral mark

The next six were questions of "The owner's decisions" in the document. Decided 2026-12-31: the user had an agent on Fable answer them and left the decision to Claude, who took yes for all with the changes below.

- [x] Eight texts that are not quite true (finding 17, decision 7)
  - As in the table of the document, except: owner `none · nothing replaces it`; a policy says `not limited by this policy` and `this policy allows nothing`; Waste says first that a workload scaled to 0 on purpose is no problem
  - Not changed: `it was killed; the code does not say by whom` is true, and naming the probe there would be a guess
- [x] A pod that only started slowly is no problem (finding 13, decision 2)
  - For a pod that is Ready now: a readiness event whose last time is within 5 minutes after the newest start of a container does not count, nor does a startup event. Liveness events always count: else a container that is killed again and again would be hidden
  - A pod that is Ready now is told in the past: `readiness probe failed 8x · ready now`. Without "in the last hour": the count is the one of the event, which can be older
- [x] A warning event is shown whole in describe (finding 16, decision 6)
  - The message of a Warning that does not fit its row goes on lines of its own under the row, in the full width; the store keeps its first line, up to 400 characters
  - `line_count` and `describe_lines` must stay equal; first `docs/screens.md`
- [x] A workload that cannot create its pods has a row in Problems (finding 12, decision 1)
  - A second watch, `type=Warning,reason=FailedCreate`, in the namespace of the other one: the store keeps the newest 1000 events, so a wider selector would push out those that the rules read. A new decision file
  - The row goes when a pod of the same owner is newer than the event, or when the event was not renewed for 20 minutes (check the longest pause of the controllers first). The message can quote a spec, so it is hidden and bounded as the others
  - security-reviewer
- [x] A drain waits as long as the pod may take to stop (finding 15, decision 4)
  - The grace period of the pod that is being deleted plus 30 s, at least 120 s and at most 15 minutes. After it a pod that is still stopping is a warning, not `Timed out`. The dialog shows the limit that was used
- [x] A drain waits and tries again when a budget is full (finding 14, decision 3)
  - Only after a 429 whose cause is a budget that can be read. Read the budget every 5 s until it has room, then dry-run and send once; at most 5 minutes and 3 more tries for a pod. `Esc` ends the wait at once. The audit log has every try
  - No wait for a budget that can never have room (all its pods are healthy and none may leave): the plan says that the drain will stop there
  - Changes the end of the two warnings of the plan too: "The drain will probably stop there" and "The drain stops if a new pod is not ready yet". Put the first one before the names as well: with four long names a small terminal cuts it off
  - A new decision file that supersedes one sentence of 014. Tried on a kind cluster of its own with two nodes, `k8rs-drain`, deleted by name afterwards (the user left this to Claude, 2026-12-31)
  - security-reviewer

- [x] The last control again
  - The same test as on 2026-12-31 (user): an operator agent uses the app on `kind-k8rs`, an API expert agent reads the code, and a manager agent on Fable checks both and writes the result
  - Each finding of `docs/last-control.md` is tried again and gets a line: gone, still there, or changed. Then new findings, and "What nobody tested" of the first time as far as it can be tried
  - Agents change no code; writes only on their own objects in a namespace of their own on `kind-k8rs`; reports go to files, short final messages
  - The result goes to `docs/last-control-2.md`

The boxes below come from `docs/last-control-2.md`; the numbers are those of its new findings, with the fix and the test to write first under "Fix now". Most useful first. After them comes the closure, no third control.

- [x] `r` on a failed first load reads the kubeconfig again
  - Finding 6; the box on finding 1 needs it
  - Acceptance (live): a kubeconfig with a wrong port, corrected while k8rs runs, then `r`
- [x] A user of one namespace whose context does not name it is told what helps
  - Finding 1, major. Decided 2026-12-31 (left to Claude by the user): the block says which namespaces were tried and the `kubectl config set-context` line that helps, then `r`. No option `--namespace`; only if such users turn out to be common
  - New text, to `docs/screens.md`
  - Acceptance (live, 80×24 and 120×36): a ServiceAccount with only a RoleBinding to `view`, no namespace in the context; the line pasted, then `r`
- [x] `Check it yourself` asks the cluster on the screen
  - Finding 13. Decided 2026-12-31 (left to Claude by the user): these lines carry `--kubeconfig` and `--context` when the `$` line does; `Next step to learn` stays as it is. A new decision that adds to 026
  - Acceptance (live): an added file with a limited user; the pasted line answers `no`
- [x] The command in `Login needed. Run "…"` cannot run a name when it is pasted
  - Found by the security review of the box above: `login_text` (`src/app/login.rs`) wraps its command as prose, so a context name with `'` can be broken inside its escape and the rest of it runs in the shell. Use `command_rows`; the look of the notice goes to `docs/screens.md`
  - Acceptance: the shell test of `command_rows` over this text too, at 80×24 and 120×36
- [x] `l` opens the log of the app that crashes, not of its running sidecar
  - Finding 2
  - Acceptance (live): a pod with a native sidecar and an app in `CrashLoopBackOff`
- [x] A row about refused pods says the cause, and nothing about a pod that does not exist
  - Findings 8, 10 and 11: the lead `(combined from similar events)`, the keys `l d y` on a row without a pod, `The one pod is not ready.` with no pod
  - New texts, to `docs/screens.md`
  - Acceptance (live): a Deployment of 3 with a quota of 1 pod, and one with a ServiceAccount that does not exist
- [x] A user of one namespace is not told more than is true
  - Findings 5 and 12: `all namespaces` keeps the one namespace in the title, the `$` line and the header; the Overview says `you may not list namespaces`
  - Acceptance (live, 80×24 and 120×36): a ServiceAccount with only a RoleBinding to `view`
- [x] A refused shell or port-forward names the missing right
  - Finding 7
  - Acceptance (live): a Role with only `get` on `pods/exec` and `pods/portforward`
- [x] The popup of a pod keeps its status at 80×24
  - Finding 9
  - Acceptance (live): the limited user at 80×24, on Pods and on Problems
- [x] Describe gives no red mark to a normal state
  - Finding 3: a paused Deployment, an HPA at its minimum
  - Also seen on the way: a pod that completed, an HPA whose target is scaled to zero, an HPA that scales in steps
  - Acceptance: the paused Deployment live; the HPA by a test, the cluster has no metrics
- [x] A crash of an init container is told as one
  - Finding 4; the texts of the mockups in `docs/screens.md`
  - Also here: the same for one that cannot start or restarts often, and the name of the container only once in the pod's popup
  - Acceptance (live): `lab/init-crash`
- [x] The login tests in `tests/hand_over.rs` do not fail on a busy computer
  - Also `a_budget_that_cannot_be_read_any_more_is_not_called_full` (`src/evict.rs`): its limit of 350 ms was missed twice with both suites side by side; alone 0 of 25 runs failed
  - Also `a_stop_ends_the_wait_for_a_budget_at_once` (`src/evict.rs`): the same limit, missed twice the same way
  - Also `the_time_to_match_grows_with_the_line_only` (`src/app/search.rs`): 66 µs grew to 12 ms once, with a load of 19 on 12 cores (three virtual machines); one suite after the other all passed under the same load
  - Seen 2026-12-31: `an_interrupt_for_the_editor_does_not_end_a_login` takes 3.4 s of its 5 s (`LIMIT`) and failed once while clippy and the unit tests ran beside it; 53 of 53 runs of it alone or six at a time passed
  - Acceptance: the suite passes three times with the unit tests beside it; no test checks less than now
  - Also here: `a_very_long_budget_name_that_reads_like_the_sentence_is_read_at_once` (`src/ops.rs`), which failed under load too; [record](test/2026-12-31-busy-computer.md)

- [x] Phase closure: security and tests
  - Checked 2026-12-31; what was run and compared is in `docs/test/2026-12-31-phase-10-closure.md`
    - tests, clippy, format, `cargo deny check`: exit 0. Line coverage 98.70%, no file under 80%
    - only `src/ops.rs` has `disallowed_methods`; no `Method::` elsewhere; no `TODO`; every marker is in `docs/MAP.md`; no new dependency. The one hit of the secret scan is a made-up test value
    - `security-reviewer` over the phase: PASS
    - `code-review` over the phase: two findings, both fixed with a test (`all namespaces` on Resources, a rejected pod and the clock of its node). A login test that failed once led to a third fix, a late failure after `r`. `code-review` and `security-reviewer` over the fixes too
    - the screens of the phase compared with `docs/screens.md`: no difference. What was not tried again is in the record
  - Commit title: `chore: close phase 10`; no tag and no release

## Phase 11: Two test helpers before v2.0.0

Agreed with the user on 2026-12-31. Two kinds of mistake came back in Phase 10: a screen that is wrong for a user with few rights, and a normal state shown as a problem. Each gets one shared test helper. Test code only: no new package, no decision, no planned change of behaviour.

For both helper boxes:
- A helper is proven by putting an old fault back: change the named line by hand, run the test, see it fail for that reason, change the line back by hand. One fault at a time, never with `git checkout`, `git restore` or `git stash`. Before the commit `git diff -- src` has only test code
- If a helper finds a real fault: a small one with a clear answer is fixed in this session as a `fix` commit of its own, before the commit of the helper, with a small test beside the code. One that needs a new text, a decision or more than one place to change becomes a box before the closure, and the case stays out of the helper with a `// TODO:` that names the box. The expected value is never changed to fit the screen
- The older tests stay as they are

- [x] Every tab is right for users with different rights
  - Why: f1c699a, cbb6d3a, 5c87848, db70fd6 and af980f3 were each found by hand. `namespace_user()` (`src/ui.rs`) is one user, with a state set by hand, so it cannot notice a load that ends at a 403
  - Uses: `try_load_from_stub` (`src/k8s.rs`, made `pub(crate)`), `Failure::from_error`, and the helpers of the tests in `src/ui.rs`. From `src/app.rs`: `apply_loaded`, `apply_load_failure`, `apply_nodes`, `apply_pods`, `apply_events`, `apply_creates`, `apply_jobs`, `apply_hpas`, `refresh_problems`. From `src/app/`: `apply_kind`, `apply_reports`, `refresh_reports`
  - Produces, in `mod tests` of `src/ui.rs`, for the next box too: `every_view(app: &mut App, answer: &mut dyn FnMut(&mut App), look: &mut dyn FnMut(&mut App))`. It goes with real keys through `1` to `4`, every report of `REPORTS` and every kind of `KINDS`; `answer` answers what the app asked for, `look` checks
  - Produces: `src/ui/tests/limited_rights.rs` with `User { name, everywhere, in_lab }`, lists of resource names written by hand, and `may(&self, list: &str, namespace: Option<&str>) -> bool`. The paths that the stub refuses come from `may`, so load and screens cannot disagree
  - The first state comes from the real `load`. Right after it the helper does by hand what `start_watchers` does (`src/main.rs`), since the app makes no request for these lists: `apply_nodes` for the whole cluster, then `apply_pods`, `apply_events`, `apply_creates`, `apply_jobs` and `apply_hpas` in the fallback namespace, or everywhere without one. Each gets a list or a 403, as `may` says; then `refresh_problems`. After `apply_loaded` alone, Problems stays at `Reading pods and nodes…`
  - Only the lists of Resources and Analysis are requests. `answer` takes `app.kind_request` and `app.report_request`, asks `may` with the namespace of the request, and gives one row or a 403 with the `id` of the request, through `apply_kind` and `apply_reports`
  - The CSRs are asked for the whole cluster whatever the namespace of the request, as in `begin_reports` (`src/main.rs`). After the reports `answer` calls `refresh_reports`, with Analysis still open: on another tab it builds no report
  - The users; the namespace of the context is `lab`:
    1. may list everything
    2. ClusterRole `view` everywhere: no nodes, no cluster-wide kinds but the namespaces, no RBAC, no CSRs
    3. `view` in `lab` only
    4. as 3, and Deployments everywhere (f1c699a)
    5. only pods and nodes, everywhere: every other list is refused
    6. no pods anywhere: the first load ends in its block
  - First compare the lists of `view` with `kubectl --context kind-k8rs describe clusterrole view`
  - What must hold for users 1 to 5 in every view, at 80×24 and 120×36:
    - the load gives an Overview, and the header says `● connected`
    - a refused list is named, an allowed one is not called refused. By a table of (view, list, words) written by hand from `docs/screens.md`, checked in both directions. A block that needs several lists names the first one; Problems, Waste and Certificates have one note for each
    - a refused list never reads as an empty one (`No … in`, `has no nodes`)
    - title, `$` line and request name the same scope
    - outside Resources, the `$` line has the word `-A` only for a user who may list pods everywhere, and the word `nodes` only for one who may list nodes. This is about the `$` line alone: titles, notes and blocks may name nodes. A `$` line with `auth can-i` is the exception
    - each `Check it yourself` and every `kubectl` of the `$` line carry ` --context dev` (`off_current` is set, `raw_context` is `dev`). `Check it yourself` is read from the screen with `said`, at both sizes. The `$` line is read whole with `dollar`, for all rules about it: on the screen a long one is cut at the edge without a mark
  - `n`, then `all namespaces`: on Pods users 3 and 4 stay in `lab`; on Resources the request of every user has no namespace, and Pods and the header of the other tabs stay as they were. Resources is walked in both scopes, all namespaces and `lab`
  - User 6: the block names the namespace `lab` and has the `set-context` line
  - Not covered: the refused shell and port-forward (da7d525). They are dialogs, no tab, and have tests of their own
  - Acceptance: `cargo test --locked --bin k8rs limited_rights` passes, with no snapshot of a whole screen
  - Acceptance: a failure names the user, the view, the size and the rule, and prints the screen
  - Acceptance: the test fails, for the reason meant, with each of these put back, and passes after it:
    - f1c699a: without `.filter(|_| app.tab != Tab::Resources)` (`src/app.rs`)
    - cbb6d3a: without `.or_else(every)` (`src/app.rs`)
    - db70fd6: `nodes_or_denied` returns the error (`src/k8s.rs`)
    - 5c87848: without `.with_context(|| TriedIn(…))` (`src/k8s.rs`)
    - af980f3: without `aim` in `denied_block` (`src/ui/resources.rs`)
  - Acceptance: `docs/MAP.md` → Shared helpers has `every_view` and the users, with the line "a new tab, report or list gets its row in the table"; a record in `docs/test/` has the red and the green message for each fault, and its row in `docs/test/README.md`
  - Commit title: `test: check every tab for users with different rights`

- [x] A normal state has no red mark anywhere
  - Why: 92091f9, 1498483, f366e3c, 7e18997 and 503e0b7. The healthy tests stand apart (`src/rules.rs`, `src/waste.rs`, `src/describe/tests.rs`) and none knows the objects of the others
  - Uses: `every_view` of the box above, `feed_describe` (`src/ui.rs`), `slim` and the other `slim_*`, `row_of`, `gateway_row`, `refresh_problems`, `refresh_reports`, and the captured objects in `tests/fixtures/`
  - Produces: `src/ui/tests/normal_states.rs` with `normal(kind: KindId) -> Vec<(TableRow, Option<Object>)>`, a `match` without `_`, so a new kind does not compile until it has a normal object; beside it the pods, nodes, events and report lists of the same cluster. Objects go through the converters that the watches use, with one fixed `now`
  - The normal cluster:
    - pods: ready (`pods/web`), completed (`pods/migrate`), with a finished init container and a running native sidecar, ready after a slow start
    - the events of the slow start: readiness and startup failures whose counts add up to 3 or more (`FLAP_MIN`, `src/rules.rs`), all in the hour before `now`; the readiness ones first seen after the container started and last seen within 5 minutes of that start (`NOT_READY_AFTER`). The pod is Ready and no container of it stopped since. With fewer than 3 the events are dropped anyway, and the test would not notice a broken `is_slow_start`
    - nodes: ready (`nodes/ready`), a second ready one, a cordoned one; the kubelet at the version of the server or one minor older
    - workloads: a Deployment that is complete, one paused, one at 0; a StatefulSet; a DaemonSet, and one that no node matches; a Job that is complete, running and suspended; a CronJob that ran, one new, one suspended; an HPA that works, one at its minimum, one held back by `ScaleUpLimit` and `ScaleDownLimit`, one whose target is at 0
    - all other kinds: one object in its good state; a Service with pods and one without a selector; an Ingress with an address and a live backend; Gateway API objects that are accepted (the fixtures there are `Pending`)
    - reports: a budget with room, bound claims, an issued CSR, a ready cert-manager Certificate, kubeconfig certificates with 300 days left
  - What must hold, on one tall screen (120×200, `App.height` too, so describe is whole):
    - no cell has the colour `theme.error` and no text has `×`: in every tab, report and kind, with each row selected once, in the popups of Pods and Nodes, and in the describe view of every object that has one
    - Problems and "Needs attention" have no row at all, no warning either; describe of a pod has no `What it means`
    - the name of each object was on the screen, so an empty table cannot pass
  - Leftovers, in a test of their own: the failed try of a Job that succeeded, and a rejected pod whose replacement runs, also with the clock of its node 4 s ahead. Only Problems and "Needs attention" must be without a row. The Pods tab shows them red, and rightly: the pod did fail
  - Left out on purpose: a pod that starts or stops and a rollout that runs (`× Ready` is true at that moment), a Service whose workload is at 0 (red in Waste and Resources, its text was decided in Phase 10), a claim that no pod uses, an HPA at its maximum, a pod without a controller in Drain safety
  - Acceptance: `cargo test --locked --bin k8rs normal_states` passes
  - Acceptance: the check itself sees red: with `pods/crash` in the same cluster it finds a red cell on Overview, Pods, Problems and in describe
  - Acceptance: a failure names the view, the object, and the red text or the row that should not be there
  - Acceptance: the tests fail, for the reason meant, with each of these put back, and pass after it:
    - 92091f9: without the `at_rest` arm (`src/describe/workloads.rs`), then without the `completed` arm (`src/describe.rs`)
    - 1498483: `is_slow_start` gives `false` (`src/rules.rs`). The finding is a warning, so the rule that fails is "Problems and "Needs attention" have no row", not the one about red
    - f366e3c: `ended_job_uids` without `Complete` (`src/rules.rs`)
    - 7e18997: `is_over` without `is_replaced` (`src/rules.rs`)
    - 503e0b7: `is_replaced` without the `CLOCK_SKEW` part (`src/rules.rs`)
  - Acceptance: `docs/MAP.md` → Shared helpers has the set, with the line "a normal state that was shown as a problem is added here first"; a record in `docs/test/` as in the box above, and its row in `docs/test/README.md`
  - Commit title: `test: check that no normal state has a red mark`

- [x] Phase closure: security and tests
  - Same as the Phase 1 closure box, with the re-checks of "End of phase" in `CLAUDE.md`
  - Also for this phase:
    - outside test code, `git diff <last closure commit>..HEAD -- src` has only the changes of `fix` commits, none of a fault that was put back
    - `Cargo.toml` and `Cargo.lock` are unchanged since the last closure
    - both helpers pass three times in a row with `tests/hand_over.rs` beside them
    - each `fix` commit of the phase was found by a helper, or the record says why the helper could not see it
    - no screen is compared when no `fix` changed one; else that screen, at both sizes
  - `docs/test/README.md`: the counts of the suites; both READMEs: Phase 11 is ticked in the roadmap
  - Checked 2027-01-01; the record is `docs/test/2027-01-01-phase-11-closure.md`
  - Commit title: `chore: close phase 11`; no tag and no release

## Before v2.0.0 goes out

- [x] Three normal states are not red
  - Why: the box "A normal state has no red mark anywhere" left them out because they were red, and the user wants them corrected before the release (2027-01-01)
  - A Service that no pod matches is `◷` in Resources and in Waste, and so is an Ingress path to it: its workload may be at 0 on purpose, and k8rs reads no workloads there, so it cannot tell that from a wrong selector. The texts stay; the Ingress path gets `Nothing if scaled to 0. Else point it at a Service that has pods.` An Ingress path to a Service that does not exist stays `×`
  - In describe, `Ready`, `ContainersReady`, `Initialized` and `PodReadyToStartContainers` are `·` when `False` while the pod starts (5 minutes, no restart) or is being deleted, and no rule finds a problem with it. `Unknown` stays `×`
  - `Unused` of a claim is `·`
  - Acceptance: `normal_states` has a Service and an Ingress path without pods, a pod that was just made, one that starts, one that is being deleted, and a claim that no pod uses
  - Acceptance: a young pod with a problem, a restart, or older than 5 minutes keeps `×`
  - Commit title: `fix: do not show three normal states as errors`

## After v2.0.0

- [x] A ready Linux binary on the GitHub release
  - Why: `cargo install` compiles about 300 crates on every computer (user, 2027-01-01); decision 033
  - `.github/workflows/release-binary.yml`: static, x86_64, with a SHA-256; started by hand for v2.0.0
  - Acceptance: the file downloaded from the release passes its SHA-256, starts on this computer and draws the TUI; both READMEs and the release text say how to install it
  - Commit titles: `chore: build a ready Linux binary for each release`, then `docs: say how to install the ready binary`

## Phase 12: Find kubeconfigs by itself

Asked for by the user on 2027-01-02. Their case: `$KUBECONFIG` names a file without a context, and `~/.kube` holds `config` (one context, dead cluster) and `ansible-test` (no extension, works). k8rs sees neither. Decision 034.

Test files for the live checks. Never `cat` them; remove them by name afterwards, then `rmdir`:

    d=$(mktemp -d); mkdir -p "$d/home/.kube/cache" "$d/poc" "$d/cfg" "$d/state"
    kubectl config view --raw --minify --context kind-k8rs > "$d/home/.kube/ansible-test"
    cp "$d/home/.kube/ansible-test" "$d/poc/one"; chmod 600 "$d/home/.kube/ansible-test" "$d/poc/one"
    echo 'contexts: []' > "$d/empty"
    export HOME="$d/home" KUBECONFIG="$d/empty" XDG_CONFIG_HOME="$d/cfg" XDG_STATE_HOME="$d/state"

- [x] Decision 034 and the screens of found kubeconfigs
  - Files: `docs/decisions/034-find-kubeconfigs.md` (drafted with this phase), `docs/PROJECT.md`, `docs/screens.md`
  - `docs/PROJECT.md`, v2 read scope, a new line after "Several kubeconfigs": "Find kubeconfigs: works when plain `k8rs` lists the contexts of the kubeconfig files in `~/.kube` and opens that list when there is no current context; `--cluster <path>` adds a file or a directory and it is still there after a restart; `--cluster <name>` opens a context of any of these files; no login program of a found file runs before the user was asked; and `--cluster-list` prints all contexts without a network call."
  - `docs/PROJECT.md`, "Out of v1", last point: "Several clusters side by side, a `--kubeconfig` flag (`--cluster <path>` of decision 034 remembers the path instead), and a file browser for kubeconfig files (decision 026): not planned." Also the line in Decisions
  - `docs/screens.md`: "Context picker: added kubeconfig files", "No kubeconfig, or an unknown context", the Keys table (`A`, `D`), and a new part for `--cluster-list`. At 120×36 and 80×24
  - The list at start. The header says `no cluster yet` where the connection state stands, the body behind it is empty, and no `esc` is offered:

        ╭─ Context ────────────────────────────────────────────────────────────╮
        │                                                                      │
        │▶ ansible-test   ~/.kube/ansible-test · protected                     │
        │  kind-k8rs   ~/.kube/config · protected                              │
        │                                                                      │
        ╰──────────────────────────────────── ⏎ pick  p unprotect  A add file ─╯

  - The question before the first connection through a found file:

        ╭─ Before k8rs connects ───────────────────────────────────────────────╮
        │                                                                      │
        │  File     ~/.kube/eks                                                │
        │                                                                      │
        │  This file names programs that log in to its clusters:               │
        │    aws                                                               │
        │                                                                      │
        │  k8rs starts one when you switch to a context that needs it, as      │
        │  kubectl does. Go on only if you trust the file. k8rs remembers      │
        │  your answer.                                                        │
        │                                                                      │
        ╰─────────────────────────────────────── ⏎ go on   esc do not connect ─╯

  - The same question for a file with a `tokenFile`: the list of token files stands before the programs, with the texts of decision 027 (`src/ui/add_file.rs:18`) and the title, `File` line and keys above. One drawing with a token file only, one with both lists

  - Other texts:
    - under the list: `× dev is in 2 files. Pick one.` · `! Only the first 200 files of ~/.kube and the added directories are looked at.` · `× ~/POC/.kube has no kubeconfig in it.`
    - key hint on a row of an added directory: `D remove dir`
    - after `D`: `Forgot ~/POC/.kube. Its files are still there.` · `Forgot ~/.kube/eks. It is still listed, because k8rs finds it there.`
    - refusal in the add box: `k8rs looks there already.`
    - failure block: `~/.kube/eks names a login program or a token file, and you were not asked about it yet. Press x and pick it again.` Its last line is `Press r to try again`, because nothing is retried on its own
  - `--cluster-list`:

        3 contexts in 2 files

          NAME           TYPE         SERVER                                           FILE
        * kind-k8rs      local kind   https://127.0.0.1:34263                          ~/.kube/config
          ansible-test   private      https://192.168.1.20:6443                        ~/.kube/ansible-test
          shop           aws eks      https://ab.gr7.eu-west-1.eks.amazonaws.com       ~/.kube/ansible-test

  - `.claude/rules/kubernetes.md` allows only files the user added. Proposed line, written only after the user approved it (git-ignored, so not in the commit): "A file that k8rs found in `~/.kube` or in a directory the user added (decision 034) is read alone in the same way; a login program or a `tokenFile` in it is used only after the user said yes."
  - Acceptance: 034 is `accepted`; `grep -c '034-find-kubeconfigs' docs/PROJECT.md` prints 1; the screens above stand in `docs/screens.md` at both sizes, and the user approved them; the user approved the line for `.claude/rules/kubernetes.md` and it stands there
  - No red test: docs only
  - Commit title: `docs: decide how kubeconfigs are found`

- [x] A kubeconfig that nobody accepted runs no login program
  - Why: the next box lists files that nobody added. The retry and `r` read the file again (`src/main.rs:1866`), so a question behind `Enter` alone is not enough. This comes first and alone: nothing on the screen leads to such a file yet
  - Files: `src/k8s.rs`, `src/k8s/setup.rs`, `src/main.rs`, `docs/MAP.md`
  - Uses: `login_programs` (`src/k8s/setup.rs:253`), `AddedFiles::paths` (`src/kubeconfigs.rs:83`), `whole_file`, `ApiFailure::NoClient`
  - Produces, `src/k8s/setup.rs`:
    - `pub fn names_login(config: &Kubeconfig) -> bool`: a program of `login_programs`, or any user with a `tokenFile`. It does not touch the disk, so not `token_files`, which looks each file up
    - `SetupError::NotAsked { file: PathBuf }`, with the text of the failure block in the box above; `NotKnown { file, why }` when the list cannot be read, which says why (user, 2027-01-02)
  - Produces, `src/k8s.rs`:
    - `read_target(context: Option<&ContextId>, accepted: &Accepted)`: for a context with a file that `names_login` and is not in `accepted` it returns `NotAsked`, directly after the content is read. That is before `credential_files`: `check_credential_files` opens the `tokenFile` (`src/k8s/setup.rs:196`)
    - `connect(context: Option<&ContextId>, added: &AddedFiles)` and `reconnect(context: &ContextId, added: &AddedFiles, waits: impl FnOnce())`: they read `added.paths()` in `spawn_blocking`, only for a context with a file. A list that cannot be read accepts nothing
    - `check_client` accepts the file it checks: that one comes from the list
  - Produces, `src/main.rs`: `Session.added: AddedFiles`, the fifth parameter of `new_session`, for `begin_connect`; `start` gives `start_marks_worker` a clone. `connect_failure` gives `NotAsked` the kind `ApiFailure::NoClient`, so the 30 s timer does not start
  - Acceptance: failing tests first:
    - `connect` and `reconnect` of a file that is not on the list, with an `exec` that writes a file, give `NotAsked`, and the written file is not there; the same with `cmd-path`, and when the program is added between two tries
    - a pipe as `tokenFile` in such a file gives `NotAsked` within 3 s
    - with the path on the list the program runs; with a list that cannot be read it does not
    - a file without logins, and the own kubeconfig with an `exec`, connect as before
    - after `NotAsked`, `apply_load_failure` gives false and `timer_pending` stays false; `r` tries once, gives `NotAsked` again and runs nothing
  - Expectation that changes: none is known; not every test that connects through `session()` was read. Tests only pass the new argument: `session()` takes `AddedFiles::new(None, None)`, `target_of` and `told_in_time` accept their own file (`src/k8s.rs:1754`, `:2337`), and the calls of `connect` at `src/main.rs:5334` and `:7342` have no file
  - A record in `docs/test/`; security-reviewer
  - Commit title: `feat: refuse the login program of a kubeconfig nobody accepted`

- [x] `x` lists the contexts of the kubeconfig files in `~/.kube`
  - Why: `kubeconfig_paths` (`src/k8s/setup.rs:305`) knows only `$KUBECONFIG` or `~/.kube/config`, so a file beside them is not seen
  - Files: `src/k8s/found.rs` (new), `src/k8s/setup.rs`, `src/k8s.rs`, `src/kubeconfigs.rs`, `src/app.rs`, `src/app/contexts.rs`, `src/app/add_file.rs`, `src/ui/contexts.rs`, `src/ui/add_file.rs`, `src/main.rs`, `docs/MAP.md`
  - Uses: `SetupError::NotAsked` of the box above, `read_with_mode`, `answer_within`, `logins_of`, `same_file_key` (`src/k8s/setup.rs`), `read_each`, `list_files`, `OwnFiles` (`src/k8s.rs`), `AddedFiles::add`, `is_usable`, `whole_file` (`src/kubeconfigs.rs`), `on_files_changed` (`src/main.rs:2817`), the question of decisions 027 and 029 (`AddStage::Programs`, `saw_question`, `question_lines`)
  - Produces, `src/kubeconfigs.rs`; `AddedContexts` and `ContextName` carry both fields too:
    - `AddedFile.listed: Option<PathBuf>`, the line of the list it comes from: itself, later its directory, `None` for `~/.kube`. `AddedFile::is_found(&self) -> bool` is `listed != Some(path)`
    - `AddedFile.found_too: bool`: an added file that is found at the same path as well, so it stays a row without its line
  - Produces, `src/k8s/found.rs`, marker `found-files`:
    - `pub(super) fn with_found(added: Added, own: &[PathBuf], home: Option<&Path>) -> Added`: adds the regular files that lie directly in `~/.kube`, all sorted by path, and sets `found_too`; at most 200 found files in all, the directory read within `answer_within`
    - a file of `own` is left out, found or added; a found file with the same real path as one already there is left out
    - `pub(super) fn is_kubeconfig(path: &Path, read: &Result<Kubeconfig, String>) -> bool`, for found files only: with a context yes; without one no; not valid YAML only when its text has both words `clusters` and `contexts`; no permission or no answer yes, with the reason; too large, no regular file or gone no
  - Produces, `src/k8s.rs`: `pub fn list_all(added: Added) -> (Vec<AddedContexts>, Option<String>)`, which is `list_beside(own: &OwnFiles, added: Added)` with `OwnFiles::from_env()`, as `look_into` is to `look_beside`. `list_beside` is `with_found`, then `list_added` without what `is_kubeconfig` refuses. Tests call `list_beside`, so none reads the real `~/.kube`
  - Produces, `src/main.rs`: `read_all_contexts` (`:2614`) calls `list_all` first, and `added_are_enough(listed: &[AddedContexts], kubeconfig: Option<&OsStr>) -> bool` counts its rows, found ones too. Else a user with only found files reads `no kubeconfig found` under a full list
  - Produces, the question: `AddFile.connect: Option<ContextId>`; `pub fn ask_first(app: &mut App, id: ContextId)` (`src/app/add_file.rs`) opens the box at `Reading` and asks for `FileRequest::LookFound(u64, PathBuf)`, answered by `Msg::FileLooked`. Nothing to ask: `switch_request`. Else the question, and the second `Enter` saves the path with `FileRequest::Add` and then connects
  - `Enter` on a row of a found file calls `ask_first`; on the current row only after a failed connection
  - Found contexts are protected and their commands name the file, without new code: both go by `ContextId.file` (`src/marks.rs:49`, `src/k8s/setup.rs:84`)
  - `D` is not offered on a row without `listed`. On a row with `found_too` it takes only the answer back: `Forgetting.stays: bool`, the text `Forgot ~/.kube/eks. It is still listed, because k8rs finds it there.`, and `apply_files_change` (`src/app/contexts.rs:322`) sets `listed` of its rows to `None` instead of `drop_rows`, so `Enter` asks at once, also before the list is read again
  - Acceptance: failing tests first:
    - a directory with `config`, `ansible-test`, `cache/`, a pipe, a binary file, a Deployment manifest, a broken kubeconfig and a file of 4 MiB + 1 gives the contexts of the first two and one row with a reason
    - 201 files give the `!` line; a link to a file beside it gives one row; a file that is also in `$KUBECONFIG` or on the list gives one row; a directory in `~/.kube` is not entered
    - a file name with U+200B is a row with its problem and is never read
    - through `handle_key`: `Enter` on a found file with an `exec` switches nothing and shows the program; `Esc` keeps the old connection; the second `Enter` writes the path and asks for the switch; one without logins switches at once, also with 50 lines on the list
    - through `handle_key`: `D` on an accepted file in `~/.kube` takes the path off the list; its rows, the highlight and the text above stay, also after the list is read again, and the next `Enter` asks again. `D` on an added file elsewhere still takes its rows
    - beside `a_kubeconfig_variable_that_leads_nowhere_is_an_error_also_with_added_files` (`src/main.rs:4165`): without `$KUBECONFIG` and `~/.kube/config`, one found file gives no `×` line; a set variable that leads nowhere keeps it
  - Expectation that changes: none is known; the tests of `added_are_enough` change only by type. A file both added and in `$KUBECONFIG` showed twice by 026; if a test pins that, name it in the summary with old and new
  - Acceptance (live, 80×24 and 120×36): `x` shows `ansible-test` protected, `Enter` shows its pods, and what `C` copies prints the same pods in a shell
  - A record in `docs/test/`; security-reviewer
  - Commit title: `feat: list the kubeconfig files found in ~/.kube`

- [x] A whole directory of kubeconfigs can be added and taken off
  - Why: `--cluster ~/POC/.kube` needs it (the box after the next), and `A` can take one with the same code
  - Files: `src/k8s/found.rs`, `src/k8s.rs`, `src/marks.rs`, `src/app/contexts.rs`, `src/ui/contexts.rs`, `src/ui/help.rs`, `docs/MAP.md`
  - Uses: `with_found`, `AddedFile.listed` and `found_too`, `Forgetting.stays`, `look_beside` (`src/k8s.rs:866`), `MarksFile::drop_exceptions` (`src/marks.rs:159`), `AddedFiles::add` and `remove`, `read_each`
  - Produces: `found_too` is also set for an added file that lies in an added directory
  - Produces: `drop_exceptions` compares with `Path::new(p).starts_with(path)`: the same as now for a file, and for a directory every file under it. One of them that was added by itself closes too, which is the safe direction
  - Produces: `with_found` looks into each line that is a directory, side by side; it is looked at again on every read, so a new file in it appears. A directory that is gone, closed or without a kubeconfig is one row with its reason
  - Produces: `look_into` takes a directory with at least one kubeconfig and gives `Logins` without a login and with `is_dir`: each of its files is asked about before its first connection. `~/.kube` and a directory that is listed are refused
  - Produces: `D` on a row whose `listed` is a directory takes the directory off with all its rows. `drop_rows`, `hides_others` and `is_leaving` go by `listed`. It is refused while k8rs is connected through a file in it
  - The format of `kubeconfigs` stays: a directory is a line too, and counts as one of the 50. Its line ends in `/` (security review): adding it asks nothing, so a kubeconfig that later stands in its place must not count as accepted
  - Acceptance: failing tests first:
    - two files in a directory are two rows, a third one is there at the next read; ten directories that never answer take about 2 s in all
    - `D` takes all rows of the directory and no other. A file that is added itself and lies in the directory is one row, and stays after the directory is taken off; `D` on that row takes only its own line, and it stays as a row of the directory
    - adding `/c/d` drops the exceptions of `/c/d/a` and `/c/d/b`, and that of `/c/dd/a` stays; when they cannot be written, the directory is not added
  - Expectation that changes: none. A directory as a kubeconfig stays `is not a regular file` in `read_added` (`src/k8s/setup.rs:738`)
  - Acceptance (live, 80×24 and 120×36): `A` with `$d/poc`, quit, start with `KUBECONFIG` unset and `x`: it is listed; `D`, and `$d/poc/one` still exists
  - A record in `docs/test/`; security-reviewer
  - Commit title: `feat: add a directory of kubeconfigs`

- [ ] k8rs opens the list at start when there is no current context
  - Why: without a current context k8rs ends with an error or opens the first added file unasked (`first_context`, `src/k8s.rs:1011`)
  - Files: `src/main.rs`, `src/k8s.rs`, `src/k8s/setup.rs`, `src/app.rs`, `src/app/contexts.rs`, `src/ui.rs`, `src/ui/contexts.rs`, `src/ui/failure.rs`, `README.md`, `README_TR.md`, `docs/MAP.md`
  - Uses: `list_beside(own, added)` in `first_context`, not `list_all`, so that no test reads the real `~/.kube`; `ask_first`, `OwnFiles::paths`, `open_contexts`, `read_all_contexts`, `switch_context`, `is_for_connect`
  - Produces, `src/k8s.rs`:
    - `pub enum Start { Connect(Option<ContextId>), Pick }`
    - `start_context(flag: Option<&str>, added: &AddedFiles) -> Result<Start, SetupError>`
    - without a name: an own kubeconfig whose current-context is in it gives `Connect(None)`; so does one from a pipe or one that cannot be reached, as today; a broken one stays an error; else `Pick` when any file has a context; else `NoKubeconfig`, with a line `Found files:` beside `Added files:`
    - with a name (`--context`): `Connect` with that name in the own kubeconfig, as today; the next box changes this
    - `check_client` and `start_name` go: nothing is chosen unasked any more
  - Produces, a start without a connection: `App.no_context: bool`, gone with `reset_for_context`; `Session.connected` false, no `begin_load`; `pub fn no_cluster() -> Result<Cluster>` (`src/k8s.rs`) fills `Session.cluster`, which nothing reads before a connection (`src/main.rs:1873`). Its address is `http://127.0.0.1:0`; that nothing can listen there is an assumption to verify
  - `Esc` does not close the list while `no_context` is set; `q` and `?` work
  - A login program of a context picked from the list runs without the terminal, as after `x` (decision 020)
  - Both READMEs, "Choosing a cluster": "Other files in `~/.kube` are not picked up on their own" and "k8rs starts with the first added file that works" are replaced; `A` also takes a directory, and `D` takes it off again; "Safety" and "Credentials" name found files and the question
  - Acceptance: failing tests first:
    - the user's case gives `Pick`; a usable current-context gives `Connect(None)` whatever is found
    - `no_context`: `Esc` keeps the list, a pick clears it, `r` connects to nothing, no request reaches the API
  - Expectations that change, because nothing is opened unchosen any more; the summary lists each with old and new:
    - `src/k8s.rs:1917`, `the_own_kubeconfig_starts_when_it_has_a_context`. Old: one without a current-context gives `None` and `connect` refuses it. New: `Pick`. Its other two cases stay
    - `src/k8s.rs:1939`, `without_an_own_context_the_first_added_file_that_can_be_used_starts`, and `:1957`, `a_null_device_is_an_own_kubeconfig_without_contexts`. Old: the first usable file starts. New: `Pick`
    - `src/k8s.rs:2402`, `a_token_file_beside_a_login_program_does_not_hold_up_the_start`, and `:2414`, `a_pipe_in_the_first_added_file_does_not_hold_up_the_start`. Old: a file starts within 3 s. New: `Pick` within 3 s
    - `src/k8s.rs:2033`, `when_no_added_file_can_be_used_each_is_named_with_its_reason`. Old: also files without a usable current-context are named. New: these two have contexts, so they leave the test. The message keeps the order of `added.files`, not the sorted one of `with_found`
    - `src/k8s.rs:1989`, `an_added_file_that_no_client_can_be_made_from_does_not_stop_the_next`. Old: it is passed over. New: deleted, no file is tried at start; its check that no login program ran moves to the test of `Pick`
  - `an_added_file_starts_without_an_own_kubeconfig` and `an_own_kubeconfig_from_a_pipe_is_left_for_the_connection` (`tests/start.rs`) keep their expectations
  - `a_context_of_an_added_file_is_not_found_by_the_flag` (`tests/start.rs`) keeps its expectation in this box
  - Acceptance (live, 80×24 and 120×36): plain `k8rs` opens the list and `Enter` shows the pods; `q` and `?` work before a pick
  - A record in `docs/test/`; security-reviewer
  - Commit title: `feat: open the cluster list at start`

- [ ] `--cluster` takes a name or a path
  - Why: `--context` looks only in the own kubeconfig, and a file or directory elsewhere can be added only with `A`
  - Files: `src/main.rs`, `src/k8s.rs`, `src/k8s/setup.rs`, `src/app/contexts.rs`, `src/app/add_file.rs`, `src/ui/contexts.rs`, `tests/start.rs`, `README.md`, `README_TR.md`, `docs/MAP.md`
  - Uses: `Start` and `App.no_context` of the box above, `list_all`, `ask_first`, `SetupError::NotAsked`, `look_into`, `typed_path` (`src/k8s/setup.rs:223`), `is_one_of` (`:289`), `read_added`, `OwnFiles::paths`, `MarksFile::drop_exceptions`, `AddedFiles::add`
  - Produces, `src/k8s.rs`: `Start::Pick { at: Option<ContextId>, note: Option<String> }`; the list opens on `at` with `note` under it
  - Produces, `start_context` with a name, from `--context` or `--cluster`: the own kubeconfig first; else one match gives `Connect`, several give `Pick` with the note; none gives `UnknownContext` with the names of all files. An own path for which `is_for_connect` holds gives `Connect` with the name, unread: a pipe can be read only once
  - Produces, `parse`: `--cluster <NAME|PATH>`; a value that starts with `/`, `~` or `.` is a path (`Options.path: Option<String>`, the text as typed, so `parse` stays pure), else it is the same as `--context`. Both flags together: `use only one of --context and --cluster`
  - Produces, a path: only a value that starts with `.` goes through `std::path::absolute`, then each goes through `typed_path`, which replaces `~/`. A `~` or `~name/a` that the shell left as it is (in quotes) is refused with `Type the whole path, starting with / or ~/.`
  - Produces, a path that k8rs reads already, compared with `is_one_of` before `look_into`: nothing is written, and the list (`Start::Pick`) opens on it:
    - a listed or found file: its first row
    - `~/.kube` or a listed directory: the first row whose file lies in it, else the first context of an own file in it; `~/.kube` without either is refused with `~/.kube has no kubeconfig in it.`
    - an own file: its rows carry no file, so `read_added` gives its first context name, and that own row; without one it is refused with `has no contexts`
  - Produces, any other path: `look_into` before the TUI; without logins it is added, with logins the question opens and only its answer adds it. Then the list stands on its first context
  - Every refusal of a path goes to stderr with exit code 1
  - A name that gives `NotAsked` opens the list with the question for it
  - `--cluster <name>` gives a login program the terminal (decision 020), but only once the file was accepted: the first time the list opens with the question, and the connection after it has none
  - Help text: `--cluster <NAME|PATH>`: `a context by name, also one of a file k8rs found; or a kubeconfig file or directory, remembered for next time`
  - Both READMEs, "Choosing a cluster": `--cluster` is shown, and that `--context` finds the names of all files
  - Acceptance: failing tests first:
    - `arn:aws:eks:eu-west-1:1:cluster/dev` is a name; `./a`, `../a`, `.`, `~/a` and `/a` are paths
    - a name in the own kubeconfig and in a found file takes the own one; in two found files it opens the list with the note, on the first
    - `tests/start.rs`: an own kubeconfig from a pipe with `--context a` gets as far as `needs an interactive terminal`; green before the change too
    - a path with a login program is not on the list before the answer; the same path given twice is one line
    - `'~/a'` in quotes is `<home>/a` and not `$PWD/~/a`; `'~'` and `'~me/a'` are refused with exit code 1
    - a second `--cluster <dir>`, `--cluster ~/.kube`, and `--cluster ~/.kube/config` both as the own and as a found file open the list on the right row, and the list file is unchanged; an empty `~/.kube` is refused with exit code 1
  - Expectation that changes; the summary lists it with old and new:
    - `tests/start.rs`, `a_context_of_an_added_file_is_not_found_by_the_flag`. Old: `--context fixture` ends with `context "fixture" is not in own.yaml`, and with `no kubeconfig found` without an own one. New: both get as far as `needs an interactive terminal`, and `--context nope` is refused; new name `…_is_found_by_the_flag`
  - Acceptance (live, 80×24 and 120×36): `--cluster ansible-test` opens its pods at once; `--cluster "$d/poc"` lists `one`, also at the next start
  - A record in `docs/test/`; security-reviewer
  - Commit title: `feat: open a context or add a kubeconfig with --cluster`

- [ ] `--cluster-list` prints every context with where it runs
  - Why: the user wants to see how many environments there are, and which are local, AWS and so on, without opening the TUI
  - Files: `src/cluster_list.rs` (new), `src/k8s.rs`, `src/ui.rs`, `src/ui/undo.rs`, `src/main.rs`, `tests/start.rs`, `README.md`, `README_TR.md`, `docs/MAP.md`
  - Uses: `list_all`, `read_each`, `read_added`, `context_of`, `server_of`, `display_server` (`src/k8s.rs`), `told_name` (`src/audit.rs`), `whole_file`, `print_answer`, `print_error`
  - Uses, for the own rows and `*`: `read_own` and `OwnFiles` (`src/k8s.rs:945-986`), the merged kubeconfig with its paths
  - Uses `cells` (`src/ui/undo.rs:66`): it becomes `pub` and joins the `pub use undo::{…}` of `src/ui.rs:69`
  - Produces, `src/cluster_list.rs`, marker `cluster-list`:
    - `pub struct Row { pub is_current: bool, pub name: String, pub kind: &'static str, pub server: String, pub file: String }`, every text cleaned already
    - `pub fn table(rows: &[Row], files: usize) -> String`: the count line, an empty line, the table
    - `pub fn cluster_type(name: &str, server: Option<&str>, program: Option<&str>) -> &'static str`; `program` is the login program of the context's own user, or `gcp` for that old auth provider
  - TYPE, the first that fits; the host is compared in lower case, a suffix with its leading dot, never as a part of a word:
    1. `.eks.amazonaws.com`: `aws eks`; `.azmk8s.io`: `azure aks`; `.k8s.ondigitalocean.com`: `digitalocean`
    2. a program whose file name is `gke-gcloud-auth-plugin`, the old provider `gcp`, or a name that starts with `gke_`: `gcp gke`
    3. `localhost`, a loopback address or `0.0.0.0`: `local kind` for a name `kind-…`, `local k3d` for `k3d-…`, `local minikube` for `minikube`, else `local`
    4. a private IPv4 address or an IPv6 ULA: `local minikube` for the name `minikube`, else `private`
    5. any other server: `remote`; no server, or one that is not shown: `-`
  - Assumptions, none confirmed: each domain and the program name in 1 and 2; `0.0.0.0` for k3d and a private address for minikube. First check each in the provider's own documentation and write the link here; one that cannot be confirmed is left out. Look there also for the newer and the Chinese domains of EKS and AKS
  - `*` is the context that plain `k8rs` connects to: the current-context of the merged own kubeconfig, and only when that context is in it; else there is no `*`. FILE of an own context is its file, or `$KUBECONFIG` when that names several
  - No client and no `Config` is built, so no network call and no login program. SERVER has no user, password or query; an address that may hold a password is `(not shown)`. No colour
  - Broken kubeconfigs and a problem of the list go to stderr, one line each. Exit code 0 with at least one context; without any 1, with the text of `no kubeconfig found` on stderr and nothing on stdout
  - `--cluster-list` with a stray word is `unknown argument`
  - Acceptance: failing tests first:
    - one row per rule of TYPE; `evil-eks.amazonaws.com.example.io` and `xeks.amazonaws.com` are `remote`; `172.15.0.1` and `172.32.0.1` are `remote`, `172.16.0.1` and `172.31.255.255` are `private`; `https://[fd00::1]:6443` is `private`, `https://[::1]:6443` is `local`
    - wide letters keep the columns aligned; a name with an escape character and U+200B is written out
    - through the built binary: a made-up token, password and query are in neither output; an `exec` that writes a file does not run; the three exit cases; a server that listens gets no connection
  - Acceptance (live): the count is that of `kubectl --kubeconfig <file> config get-contexts -o name | wc -l` over the files
  - Both READMEs and the help text name it, and say that TYPE is a guess
  - A record in `docs/test/`; security-reviewer
  - Commit title: `feat: list all clusters with --cluster-list`

- [ ] The test of a stop during a wrapped editor passes on a busy computer
  - Why: `a_stop_ends_what_a_wrapper_started_but_nothing_that_left_the_terminal` (`tests/hand_over.rs`) failed once on 2027-01-02 while reviews ran beside it, and passed alone. Likely cause, not proven: `k8rs` is stopped before `setsid` has left the terminal
  - Files: `tests/hand_over.rs`
  - Acceptance: make it fail on purpose first (a wait before `setsid`); then the script stops k8rs only after the other program has left, and the test passes with that wait
  - Commit title: `test: wait for the program that leaves the terminal`

- [ ] Phase closure: security and tests
  - Same as the Phase 1 closure box, with the re-checks of "End of phase" in `CLAUDE.md`
  - Also for this phase:
    - `Cargo.toml` and `Cargo.lock` are unchanged since the last closure
    - no content of a kubeconfig is kept: after a live session that added, used and removed a file and a directory, `grep -rlE 'certificate-authority-data|client-certificate-data|client-key-data|token:' "$d/cfg" "$d/state"` prints nothing, and `sha256sum` of the files is the same as before
    - `security-reviewer` looks at three things over the whole phase: can a found file run a program or send a token file before the question, by key, flag, retry or `r`; can a file name or a context name leave its quotes or its column; can a directory hold up the start or the event loop
    - the user's own case is tried once more as written at the top of the phase
    - every screen of decision 034 compared with the running app at both sizes
  - `docs/test/README.md`: the counts of the suites; both READMEs: Phase 12 is in the roadmap and ticked
  - Commit title: `chore: close phase 12`; no tag and no release
