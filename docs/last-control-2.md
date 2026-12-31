# k8rs: the last control, second time

_2026-12-31, commit 77fe00d. The same test as `docs/last-control.md`, after Phase 10: two Kubernetes experts looked at the app, a manager checked every finding again and wrote this page. Nobody changed code._

## Who looked at what

| Who | Looked at |
|---|---|
| operator | used the running app on `kind-k8rs` (one node, Kubernetes v1.37.0) at 120×36 and 80×24, as admin and as a user with rights in one namespace, and compared it with kubectl |
| API expert | read the code against the Kubernetes v1.37.0 source; did not run the app |
| manager | ran the app again on `kind-k8rs` with new test objects in the namespaces `k8rs-manager2` and `k8rs-manager2-b` (deleted afterwards), with three limited users of its own; read each code path, the decisions 026 to 031 and the test records of today |

"Seen live" below means: the manager saw it in the running app. "Read" means: it follows from the code and its test, and was not run by the manager.

## Verdict

Phase 10 did what it was for. Of the 17 findings of the first control 16 are gone, and one (12) is gone but for one sentence.
Nothing new touches safety: no write without a question, no hidden value shown, refused writes of a limited user are in the audit log.
What is left is smaller than the first time. One thing still stops real use: a user with rights in one namespace is locked out when their kubeconfig context does not name that namespace, and the screen does not say so.
The rest are places where the app says a little too much, too little, or opens the wrong thing: twelve small ones, none of them a wrong number.
Drain was tried by the main session on a cluster with two nodes; the manager read the code and those records and made no cluster.

Counts: 11 to fix now, 2 for the owner to decide, 1 not worth doing, 0 not confirmed. The experts reported 14 new findings. All were found again: two were merged into one, one is true but not worth doing, and one more came from what is left of old finding 12.

## The 17 findings of the first control

| # | Finding | Now | How the manager knows |
|---|---|---|---|
| 1 | A namespace-only user cannot start | gone when the context names the user's namespace; else new finding 1 | seen live: a ServiceAccount with only `view` in one namespace got its 9 pods, `Nodes ready   you may not list nodes`, a note in Problems |
| 2 | Overview numbers stay | gone for pods and nodes | seen live for pods: 44 → 47 without a key after `kubectl scale`, kubectl said 47. Nodes read (`src/app.rs:583`). The namespace count is read again only with the version, as `docs/screens.md:242` says |
| 3 | `✓ ReplicaFailure` | gone | seen live: `× ReplicaFailure  pods "nosa-…" is forbidden: … serviceaccount "missing" not found`, wrapped whole |
| 4 | Rejected pod has no row | gone | seen live: `× k8rs-manager2/outofcpu  OutOfcpu · Pod was rejected: Node didn't have enough resource: cpu, …` in Problems and Overview |
| 5 | A program that does not exist | gone | seen live in `CrashLoopBackOff`: `It could not be started; kubelet says: … no such file or directory`, next step `kubectl describe pod`, last run without "ran 57y" |
| 6 | Drain plan judges each pod alone | gone | read: `src/drain.rs:233`, `src/evict.rs:120`, test `a_budget_with_room_for_fewer_pods_than_leave_is_a_warning`, record `docs/test/2026-12-31-short-budget.md` (drawn by a test, not run live) |
| 7 | Failed try of a Job that succeeded | gone | read: `ended_job_uids` (`src/rules.rs:225`), test `a_job_that_succeeded_leaves_no_row_for_the_try_that_failed`; the operator saw it live |
| 8 | Events watch asks all namespaces | gone | seen live: the limited user had the `FailedCreate` and probe rows, which exist only in events (`src/main.rs:1739`) |
| 9 | Startup probe called liveness/readiness | gone | read: `probe_of` (`src/rules.rs:611`) and its test; the operator saw it live |
| 10 | Exit 0 under `OnFailure` is an Error | gone | read: `src/rules.rs:779` and following; the operator saw it live |
| 11 | Named target port no pod has | gone | seen live: `× 1 ready pod matches, but it has no TCP port named web.`; the EndpointSlice has `<unset>`. With the right name: `✓ 1 ready pod answers for it.` |
| 12 | Workload that cannot create its pods | changed: the row is there, one sentence is left (new finding 11) | seen live: `FailedCreate` rows for a ReplicaSet and a Job, also for the limited user. The box in Resources still says `× The one pod is not ready.` with no pod |
| 13 | Slow start stays in Problems | gone | seen live: a pod with 40 s of readiness failures had a `◷` row while it was not ready, and none 20 s after it became ready |
| 14 | Drain ends at the first 429 | gone | read: decision 031, `src/evict.rs:436` and following, eight tests, record `docs/test/2026-12-31-drain-budget.md` (live on two nodes by the main session: three pods went one by one, a budget that never has room ended the drain at once) |
| 15 | Fixed 120 s for a pod to stop | gone | read: `Pace::limit` (`src/evict.rs:46`), record `docs/test/2026-12-31-drain-wait.md` (live: `stopping · 127 s of 170 s`, then drained) |
| 16 | Long event message cut in describe | gone for warnings | seen live: `Warning Failed` wrapped whole under its row; Normal events are cut, as decided |
| 17 | Nine texts | gone: eight changed, one kept on purpose | read, each in its file (`src/app/owner.rs:118`, `src/ops.rs:450`, `src/k8s/summary.rs:431` and `:462`, `src/waste.rs:229`, `src/restart.rs:179`); `none · nothing replaces it` seen live. `it was killed; the code does not say by whom` stays, as `docs/todo.md` says |

## Confirmed new findings

Ordered by what matters to an operator. Group: **fix** = fix now, **decide** = the owner decides.

| # | Severity | Group | Where | What happens | How seen |
|---|---|---|---|---|---|
| 1 | major | decide | `src/k8s.rs:1472` (`pods_or_fallback`), `src/ui/failure.rs:120` | A user with rights in one namespace, whose kubeconfig context names no namespace (or another one), gets `You may not read this cluster` on every tab. k8rs tried `default`. The box is 62 wide and cuts the message before `in the namespace "default"`, so nothing says what was tried. The advice `Ask for a role` is wrong: the user has one. There is no way to name a namespace in k8rs. `kubectl get pods -n <ns>` works with the same file | seen live |
| 2 | minor | fix | `src/k8s/logs.rs:433` (`default_container`) | `l` on a pod with a running native sidecar (an init container with `restartPolicy: Always`) and an app container in `CrashLoopBackOff` opens the log of the sidecar. The operator looks for the crash in the wrong log. `docs/screens.md:3829` promises the first regular container | seen live: title `container proxy`, `● following`, while the app waited; `container app` while the app was `Error` |
| 3 | minor | fix | `src/describe/workloads.rs:108` (`condition_mark`), `:317`, `:320` | Describe gives a red `×` to two normal states: a Deployment that somebody paused (`× Progressing  Deployment is paused`, status `Unknown`, reason `DeploymentPaused`), and an HPA that rests at its minimum (`× ScalingLimited`, reason `TooFewReplicas`). The table row of the same object has `✓` | paused Deployment seen live, with `2/2` ready and `✓` in the table. HPA read: the cluster has no metrics, so the condition cannot be made |
| 4 | minor | fix | `src/rules.rs:120` (`pod_findings`), `docs/screens.md:1179` | A crash of an init container reads like a crash of the app: `× ns/init-crash/setup  Error · it crashed (exit code 1)`. kubectl and the Pods tab say `Init:Error`. The mockup has `Init:CrashLoopBackOff · init container init crashed (exit code 1); the app has not started`, and line 1138 says STATUS is the word kubectl shows. That sentence was never in `src/` (`git log -S`). Older than Phase 10 | seen live |
| 5 | minor | fix | `src/ui.rs:338` (`scope`), `src/ui/pods.rs:43` | A user limited to one namespace picks `all namespaces` with `n`: the title says `Pods · all namespaces · 9`, the `$` line `kubectl get pods -A` (a 403 for this user), and the header loses `scope: ns …` on every tab. The block above still says `Showing namespace … instead` | seen live |
| 6 | minor | fix | `src/main.rs:1840` (`attempt`), `src/app.rs:756` | `r` on a failure block of the first load uses the client it has and does not read the kubeconfig again. The block names `the kubeconfig points at an old address` as a cause, and for finding 1 the cure is a line in the kubeconfig; after correcting the file, `r` and picking the context again with `x` change nothing. Only a new start reads it. For a refused login `r` does read it (`docs/screens.md:6595`) | seen live with finding 1: namespace added to the file, `r`, then `x` and `Enter`: the same block |
| 7 | minor | fix | `src/ops.rs:2008` (`no_connection`) | Shell and port-forward for a user who has `get` but not `create` on `pods/exec`: `× Not done.` / `pods "gate" is forbidden:` and nothing after the colon; the same in the audit log. The server sends an empty reason there, so the search for `cannot create resource` finds nothing | seen live for the shell; port-forward read (same function) |
| 8 | minor | fix | `src/rules/creates.rs:157` (`finding`) | When the events of refused pods are combined (the usual case with a quota: each has a new pod name), the row is `FailedCreate · the ReplicaSet cannot create its pods: (combined from similar events):…` and the cause is cut off. `probe_of` (`src/rules.rs:613`) already takes this lead away | seen live with a quota of one pod and three replicas |
| 9 | minor | fix | `src/ui.rs:917` (`fit_popup`) | At 80×24, for a user with the 403 block above Pods or the note in Problems, the popup of a pod loses what it is for: Status and "What it means" become `…`, and on Pods the command under "Next step to learn" is gone too. Owner and Where stay | seen live; an admin at 80×24 sees all of it on the same pod |
| 10 | minor | fix | `src/ui.rs:1183` (`tab_hints`) | On a Problems row without a pod (`FailedCreate`, Job, HPA) the key line says `l logs   d describe   y YAML`, and the three keys do nothing. The `$` line beside it says `kubectl describe job …`. The popup of the same row leaves the keys out, correctly. More common since Phase 10 added the `FailedCreate` rows | seen live |
| 11 | minor | fix | `src/k8s/summary.rs:144` (`pods_ready`) | The box of a Deployment or StatefulSet that could not create any pod says `× The one pod is not ready.` There is no pod. The rest of finding 12 of the first control | seen live |
| 12 | minor | fix | `src/ui/overview.rs:132` (`namespaces_text`) | For a user who may not list namespaces the Overview says `Namespaces    unknown: list namespaces: ApiError: n…`, an internal text. The row under it does it well: `Nodes ready   you may not list nodes` | seen live |
| 13 | minor | decide | `src/ui/failure.rs:103`, `:127`, `:253`, `src/ui/resources.rs:305`; decision 026 | For a context of an added kubeconfig file the lines `Check it yourself:  kubectl auth can-i …` carry no `--kubeconfig` and `--context`. Pasted, they ask the user's default cluster and user, and can answer `yes` under a 403 block. The same holds for a context of the own kubeconfig that is not the current one | read; the operator saw `yes` and `no` live |

Merged: finding 3 is N2 and N3 of the API expert (one function, one cause). Finding 11 is what both experts wrote under old finding 12.

## Fix now

Each has the smallest fix and the test to write first. The test must fail before the fix.

2. **Log of a pod with a sidecar.** Fix: in `default_container` (`src/k8s/logs.rs`), a sidecar that has started (an init container with `restartPolicy: Always` and `started: true`) is left out of `unready`. `LogTarget` has no field for that yet; `src/k8s/pods.rs:104` and `:156` already have both checks. Test: targets `init proxy run`, `app wait`; expect the index of `app`. Keep the test of `lab/init-crash` green.
3. **Red mark on a normal state.** Fix: `condition_mark` (`src/describe/workloads.rs`) gets the reason too, or the two callers map before it: `·` for `Progressing` with status `Unknown` of a Deployment, and for `ScalingLimited=True` with reason `TooFewReplicas`. Not for every `Unknown`: `Ready=Unknown` of a pod on a lost node stays bad. Tests: `describe_deployment` with `Progressing=Unknown, DeploymentPaused` gives `· Progressing`; an HPA with `TooFewReplicas` gives `· ScalingLimited`; the test with `TooManyReplicas` stays as it is.
4. **Init container.** Fix: in `pod_findings` (`src/rules.rs`), a finding of an init container gets `Init:` before its status and the sentence of the mockup (`init container <name> crashed (exit code 1); the app has not started`). Test: the fixture `init-crash`; expect a status that starts with `Init:` and a text with "the app has not started". This changes what `init_container_is_named_and_the_waiting_app_container_is_not_reported` sees only if it reads the status. If the owner prefers today's text, the mockups at `docs/screens.md:1179`, `:1218`, `:1467`, `:1506` are corrected instead.
5. **"all namespaces" for one namespace.** Fix: while `app.fallback` is set, `all namespaces` in the picker means the fallback namespace: title, `$` line and header keep it. Test: an app with a fallback, `n`, pick the first entry; expect the title `Pods · namespace shop`, the `$` line with `-n shop` and `scope: ns shop` in the header.
6. **`r` reads the kubeconfig again.** Fix: in `begin_attempt` (`src/main.rs`), while no load has ever succeeded in this context, `r` connects anew (`Attempt::Connect`), as it does after a refused login. Test: a session that is connected, with a failure and no overview; `r`; expect `begin_connect`. Then live: a kubeconfig with a wrong port, corrected, `r`.
7. **A 403 with an empty reason.** Fix: in `no_connection` (`src/ops.rs`), a 403 whose message ends in `is forbidden: ` is `Not allowed: your user needs create and get on pods/exec.` (`op.right()` and `get`). Test: a status 403 with the message `pods "gate" is forbidden: ` for `Exec` and `PortForward`; expect that sentence. Then live with a Role that has only `get`.
8. **Combined events.** Fix: in `finding` (`src/rules/creates.rs`), strip `(combined from similar events): ` before `Error creating: `; one shared constant with `probe_of`. Test: an event with that lead; expect a `why` that starts with `the ReplicaSet cannot create its pods: pods "…" is forbidden: exceeded quota`.
9. **Popup with little room.** Fix: in `fit_popup` (`src/ui.rs`), when `cut` is used up, take rows from `end` (Where, Owner) before the last rows of `top` (Status, What it means); or let the popup cover the notice above the table, as the help popup may (`docs/screens.md:1521`). Test: the pod popup drawn at 80×24 with a fallback; expect the row `Status` and the first row of "What it means".
10. **Key line of Problems.** Fix: in `tab_hints` (`src/ui.rs`), a selected finding without a pod gets `⏎ detail   j/k move   ? help   q quit`. Test: Problems with a `FailedCreate` row selected; expect a key line without `l logs`. `docs/screens.md:3817` gets the second line.
11. **Box of a workload without pods.** Fix: `pods_ready` (`src/k8s/summary.rs`) gets `status.replicas`; with 0 of them and at least one wanted the sentence says that no pod exists. Text, as a proposal: `× No pod exists: 0 of 1.` Test: `(ready 0, desired 1, replicas 0)` gives that sentence; `(0, 1, 1)` keeps `The one pod is not ready.` The new sentence goes to `docs/screens.md:2438`.
12. **Namespaces denied.** Fix: `namespaces_text` (`src/ui/overview.rs`) says `you may not list namespaces` for a 403 and `could not be read` for any other error, as the node row does. Test: both cases; expect no `ApiError`.

## The owner's decisions

1. **A user of one namespace whose context does not name it (finding 1).** Phase 10 made the fallback as the first control asked: the namespace of the context. That is what kubectl does without `-n`, so the API expert calls it a limit, not a bug. The operator is right about the result: kubeconfig files made by other tools often have no namespace, the user is locked out, and the screen hides the one fact that would help.
   - (a) Text only. The block shows the whole message and says what was tried and the cure. As a proposal: `k8rs tried all namespaces, then "default" (from your kubeconfig context).` / `If your rights are in another namespace:` / `kubectl config set-context --current --namespace=<name>`, then `r`. This needs fix 6, or `r` will not see the change.
   - (b) An option `-n` / `--namespace <name>` that sets the fallback namespace, as kubectl has.
   - (c) Both.
   - Recommendation: (a) now, with fix 6. It needs no new option and makes the screen tell the truth. (b) is a small box for later if such users turn out to be common; it is new scope, not a repair.

2. **`Check it yourself` without the flags of the context (finding 13, decision 026).** 026 says on purpose that commands inside a view carry neither flag, and names the cost: "pasted, goes to the default cluster. These commands only read." What it did not weigh: a line that is there to prove a 403 can then prove the opposite.
   - (a) Keep it.
   - (b) The `Check it yourself` lines carry the flags of the `$` line when that line has them. "Next step to learn" stays as it is: a `describe` at the wrong cluster says "not found", which does not mislead.
   - Recommendation: (b), as a new decision that adds to 026. A proof about another user is worse than none, and the `$` line of the same screen already shows that the flags fit.

## Not worth doing

| Finding | Why |
|---|---|
| A user who may only `create` on `pods/exec` has a shell in kubectl and none in k8rs (operator N5). Seen live: k8rs says `Not allowed: your user needs get on pods/exec.`, `kubectl exec` works | The sentence is true and names the right to ask for. k8rs has only the WebSocket way (decision 019), which needs `get`; kubectl falls back to an older one. The built-in roles `admin` and `edit` give both verbs |
| The Overview's "Needs attention" has no row for a workload whose pods are refused | `docs/screens.md:232` limits that block to pods and nodes; Problems has the row |
| The namespace count of the Overview follows late | `docs/screens.md:242` says when it is read again |
| A CronJob whose Jobs all fail has `✓ Last started a Job 37s ago.` | the sentence is true and each failed Job has its row in Problems |
| A Deployment scaled to 0 after a refusal keeps its `FailedCreate` row up to 20 minutes | decision 030 says so |

## Not confirmed

None. Each new finding of the experts was found again, twelve of them in the running app. One half of finding 3 (the HPA) and finding 13 are from the code only.

## What works well

Only what the manager saw in the running app this time:

| Area | What was seen |
|---|---|
| One-namespace user | starts with the namespace in the context; Overview, Pods, Problems and the event rules work; `scope: ns …` in the header until `all namespaces` is picked (finding 5) |
| Refused writes | a shell for a user without `create`: nothing opened, `sending` and the refusal are both in the audit log |
| Problems | `OutOfcpu`, a program that does not exist (both states), `FailedCreate` of a ReplicaSet and a Job, a slow start that leaves when the pod is ready |
| Describe | `× ReplicaFailure` with its message; a `Warning` event wrapped whole, with the program name hidden as `"…"` |
| Services | a named port that no pod has is `×`, the right name is `✓`, as the EndpointSlices say |
| Overview | the pod numbers follow the cluster without a key |
| Limits kept | no object outside the two test namespaces was changed; both are deleted, no ClusterRole or binding of the control is left, the node is `Ready` |

By the experts, not repeated by the manager: cordon and uncordon; ClusterRoles, ClusterRoleBindings and Events against kubectl; the themes; the clipboard codes; an added kubeconfig file; scale, restart, undo, delete, port-forward as admin; the 403 of restart, scale, delete, suspend and run now for the limited user; the drain code against `eviction.go` and `disruption.go`.

## What nobody tested

- In this control: any drain. Findings 6, 14 and 15 rest on the code, its tests and the main session's records. Finding 6 (the plan's warning) was drawn by a test and never seen in a live drain.
- `Esc` during the wait for a budget was seen live once by the main session (`docs/test/2026-12-31-drain-budget.md`); a limit of 5 minutes or of 3 tries that runs out was not.
- A node that is NotReady or under pressure, so "Nodes ready" changing live; a CSR approval; an eviction by the kubelet.
- An HPA with real metrics: the cluster has no metrics server, so `ScalingLimited` (finding 3) and "Scaling works" were never seen live.
- A rejected pod of a Deployment that is replaced (the box "A rejected pod whose replacement runs is no problem"): a ReplicaSet makes rejected pods in a fast loop, which nobody wanted on a shared cluster.
- Port-forward with the empty 403 of finding 7; the shell was tried.
- `FLAP_MIN` to the end of its hour; a large cluster; KEDA; a Kubernetes version other than v1.37.0; login programs.
- Whether a terminal takes the clipboard codes.
- Not read by the API expert: `src/k8s/{jobs,events,reports,clashes,label_filter}.rs` as whole files, `src/{approve,edit,audit,yaml,marks,kubeconfigs}.rs`, `src/describe/gateway.rs`, `src/app/{contexts,jump,resources,search,edit,yaml,guard,copy}.rs`, most of `src/ui/`, and the test code.
