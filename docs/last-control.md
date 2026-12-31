# k8rs: the last control

_2026-12-31, commit 2f722cb. Two Kubernetes experts looked at the app. A manager checked every finding again and wrote this page. Nobody changed code._

## Who looked at what

| Who | Looked at |
|---|---|
| operator | used the running app on `kind-k8rs` (one node, Kubernetes v1.37.0) at 130×50, 120×36 and 80×24, and compared it with kubectl |
| API expert | read the code against the Kubernetes v1.37.0 source; did not run the app |
| manager | ran the app again on `kind-k8rs` with new test objects in a namespace `k8rs-manager` (deleted afterwards), read each code path, and read the decisions the experts doubt |

"Seen live" below means: the manager saw it in the running app. "Read" means: it follows from the code, and was not run.

## Verdict

k8rs is safe to use. No finding lets it change a cluster without a question, show a hidden value, or write without an audit line, and the protection of a context held when it was tried.
What it reads is right: rows and numbers matched kubectl wherever they were compared.
It is weaker at telling why something is wrong. In five common cases it says nothing, or says the wrong cause, and one of them shows a green tick on a failure.
Two things stop real use: a user with rights in only one namespace cannot start the app at all, and the Overview numbers do not change after the start.
Drain was never run to its end, because the test cluster has one node; by the code it stops early on a normal cluster with budgets.

Counts: 11 to fix now, 7 for the owner to decide, 7 not worth doing, 2 not confirmed.

## Confirmed findings

Ordered by what matters to an operator. Group: **fix** = fix now, **decide** = the owner decides, see the next sections.

| # | Severity | Group | Where | What happens | Proposal |
|---|---|---|---|---|---|
| 1 | major | fix | `src/k8s.rs:1466` (`load`), `src/k8s/nodes.rs:234` | A user who may not list nodes gets "You may not read this cluster" and nothing else. Nodes are cluster-wide, so every user with only a RoleBinding (`view`, `edit`, `admin`) is locked out. The namespace fallback for pods is never reached. Seen live with such a user: kubectl listed the pods, k8rs showed only the error | a denied node list gives an empty Nodes tab with its own notice, not the end of the load |
| 2 | major | fix | `src/app.rs:559` (`apply_loaded`), drawn in `src/ui/overview.rs:107` and `:176` | "Pods by phase", "Nodes ready" and "Namespaces" keep the numbers of the start. Seen live: Overview said 39 pods, the Pods tab of the same session and kubectl said 43, also after `r`. By the code a node that goes NotReady stays `1 / 1 100%` in green | count from the watched pods and nodes |
| 3 | major | fix | `src/describe/workloads.rs:104` and `:158`, `src/describe.rs:402` | Describe of a Deployment that cannot create its pods shows `✓ ReplicaFailure  FailedCreate`. The message with the cause is left out. Seen live with a missing ServiceAccount. Pod conditions `DisruptionTarget` and `PodResizePending` get the same wrong `✓` (read) | `×` and the message, as Jobs, HPAs and claims already do |
| 4 | major | fix | `src/rules.rs:83` (`pod_findings`) | A pod that the node rejects (`OutOfcpu`, `OutOfmemory`, `NodeAffinity`, `UnexpectedAdmissionError`) is counted as Failing, but has no row in Problems and no reason in describe. Seen live with `OutOfcpu`: `status.message` held the reason, k8rs showed it nowhere | one Error row from `status.reason` and `status.message` |
| 5 | major | fix | `src/rules.rs:593` (`exit_diagnosis`), `src/describe.rs:343` (`last_run_text`) | A container whose program does not exist is `CrashLoopBackOff · it exited with code 128` most of the time, with the advice `kubectl logs --previous`, which prints nothing. It never ran. Describe says `ran 57y`. Seen live | for `StartError` and `ContainerCannotRun`: "it could not be started", the kubelet's message, and `kubectl describe pod` |
| 6 | major | fix | `src/drain.rs:412` (`in_the_way`), `src/evict.rs:130` (`warnings`) | The drain plan judges each pod alone. Two pods of one budget that allows one eviction both read "can move". The first eviction uses the budget up, the second is refused, and the drain stops with the node cordoned. No warning before. Read | a warning when more pods of one budget are on the node than it allows now |
| 7 | minor | fix | `src/rules.rs:190` (`failed_job_uids`) | The failed try of a Job that then succeeded stays in Problems as an Error until the Job is deleted. Seen live: Job `Complete 1/1`, its first pod `× Error · it crashed` | drop the pods of a Job that is Complete, as for a failed Job |
| 8 | minor | fix | `src/main.rs:1727` (`start_watchers`) | The events watch asks for all namespaces also when pods, Jobs and HPAs use the fallback namespace. A one-namespace user loses probe and volume causes that they may read. Read; hidden by number 1 today | watch events in the same namespace |
| 9 | minor | fix | `src/rules.rs:475` (`probe_finding`) | A failing startup probe is called `liveness/readiness probe failing`. Read; the operator saw it live | take the kind of probe from the event text |
| 10 | minor | fix | `src/rules.rs:593` (`exit_diagnosis`) | With `restartPolicy: OnFailure`, a container that failed once and then ended with code 0 is an Error. Kubernetes does not start it again; it is done. Read | no finding for exit code 0 unless the policy is `Always` |
| 11 | minor | fix | `src/k8s/services.rs:193` (`service_pods`) | A Service whose named target port no pod has is `✓ 1 ready pod answers for it`. Its EndpointSlice has no port, so nothing answers. Seen live | do not count a pod that has no port of that name |
| 12 | major | decide | `src/rules.rs` (`Sources`, `POD_EVENTS` at `:380`), `src/k8s/summary.rs:144` | The same Deployment as in 3 has no row in Problems or "Needs attention", and its box says `× The one pod is not ready` although there is no pod. Only Resources > Events has the cause. Seen live | decision 1 |
| 13 | major | decide | `src/rules.rs:376` (`FLAP_MIN`), `:394` | A healthy pod that needed 20 s to start stands in Problems as `probe failing (8x)`. Seen live: still there 12 minutes after it became ready. All 8 failures were in its first 20 seconds | decision 2 |
| 14 | major | decide | `src/evict.rs:375` (`one`, `refused`), decision 014 | The drain ends at the first 429. On a cluster with budgets that is the normal answer while a new pod is not ready yet. Read; `kubectl drain` waits and sends it again | decision 3 |
| 15 | minor | decide | `src/evict.rs:20` (`EVICT_WAIT`) | A pod with a grace period above 120 s ends the drain as "Timed out" while it stops as it should. Read | decision 4 |
| 16 | minor | decide | describe Events table, `docs/screens.md:3140` | A long event message is cut with `…`, and the cut often takes the cause. Seen live: `…failed to create shim task: OCI runt…` | decision 6 |
| 17 | minor | decide | several, listed in decision 7 | Nine texts that say a little more or less than is true | decision 7 |

Findings 3 and 12 are one report of both experts, split because one half needs no decision. Finding 6 and 14 are one report of the API expert, split for the same reason.

## Fix now

Each has the smallest fix and the test to write first. The test must fail before the fix.

1. **Namespace-only user.** Fix: in `load` (`src/k8s.rs`), a denied `list_nodes` gives no rows and empty counts instead of the error (`denied_reason` already tells a 403). The node watch then gets the same 403 and shows the screen that exists: "You may not list nodes in the whole cluster". Check that the Overview then says that nodes are not allowed, not `0 / 0`. Test: the stub API of the `k8s.rs` tests answers 403 on `/api/v1/nodes` and on the cluster-wide pods, 200 on `/api/v1/namespaces/shop/pods`; expect `load` to be `Ok`, the fallback set, no nodes. Then live: a ServiceAccount with only a RoleBinding to `view`.
2. **Overview numbers.** Fix: in `refresh_problems` (`src/app.rs`), which runs once for each batch of updates, set `overview.counts` from `summarise(&app.node_objs, &app.pod_objs, now)` for each list that has arrived (`pods_listed`, `nodes_listed`). The namespace count has no watch: read the names again where the version is read again (`read_version_again`). Test: `apply_loaded` with 1 pod, then `apply_pods` with a list of 3 and `refresh_problems`; expect 3 in the counts. The same with a node that is not Ready; expect 0 ready.
3. **Wrong tick in describe.** Fix: in `describe_deployment` (`src/describe/workloads.rs`) use `invert_if_bad` with `["ReplicaFailure"]`, as `describe_job` does at `:308`; in `pod_conditions` (`src/describe.rs`) do the same for `DisruptionTarget` and `PodResizePending`. Test: `describe_deployment` with `ReplicaFailure=True`, reason `FailedCreate` and a message; expect a row that starts with `× ReplicaFailure` and holds the message.
4. **Rejected pods.** Fix: in `pod_findings` (`src/rules.rs`), when nothing else was found, the phase is `Failed`, and `status.reason` is set and is not `Evicted`: one Error with the reason as status and the bounded `status.message` as text. Describe gets "What it means" from the same function. Tests: `{phase: Failed, reason: OutOfcpu, message: "Pod was rejected: …"}` gives one Error with that message; `tests/fixtures/jobs/broken-job-pod.json` still gives none (docs/todo.md:1793); reason `Evicted` still gives none, because Waste reports those.
5. **A program that does not exist.** Fix: in `exit_diagnosis` (`src/rules.rs`), when the last run has reason `StartError` or `ContainerCannotRun`: "it could not be started; kubelet says: …" with the bounded `terminated.message`, and `describe: true` so the command is `kubectl describe pod`. In `last_run_text` (`src/describe.rs`) leave out "ran" when the start time is 1970. Test: a container waiting in `CrashLoopBackOff` with `lastState.terminated` `{exitCode: 128, reason: StartError, message: …no such file or directory}`; expect "could not be started" and "no such file or directory", not "exited with code 128", and no `logs --previous`.
6. **Drain plan warning.** Fix: in `in_the_way` (`src/drain.rs`) count the pods of each budget that ask it, and report a budget whose `disruptionsAllowed` is lower than that count; `warnings` (`src/evict.rs`) says it. Text, as a proposal: "The budget X allows 1 eviction now and 2 of its pods are here. The drain will probably stop there." Test: two ready pods on the node, one budget, `disruptionsAllowed: 1`; expect that line.
7. **Job that succeeded.** Fix: in `problems` (`src/rules.rs`), the set that `owned_by` checks also holds the Jobs with condition `Complete=True`. Test: such a Job with one failed and one succeeded pod; expect no finding.
8. **Events in the fallback namespace.** Fix: `scoped_api::<CoreEvent>(&client, pod_namespace)` in `start_watchers` (`src/main.rs`). Test: 403 on the cluster-wide events, 200 in the namespace; expect the watch on the namespace path. Do it with number 1.
9. **Startup probe.** Fix: in `probe_finding` (`src/rules.rs`) the first word of the message (`Startup`, `Liveness`, `Readiness`) names the probe; any other text keeps today's words. Test: "Startup probe failed: …" gives "startup probe failing (5x)". This changes what the test at `src/rules.rs:1286` expects ("liveness/readiness probe failing (13x); Liveness probe failed…" becomes "liveness probe failing (13x); …").
10. **Exit code 0 under OnFailure.** Fix: in `exit_diagnosis`, `restart_count > 0` makes an exit with 0 a finding only when the pod's `restartPolicy` is `Always`. Test: that pod with a second container still running; expect no finding.
11. **Named target port.** Fix: `service_pods` (`src/k8s/services.rs`) gets the Service's named target ports and counts a pod only when one of its containers has a port of that name. The sentence for "pods match, but none has the port" is new text. Test: a Service with `targetPort: web` and a ready pod without such a port; expect no `✓`.

## The owner's decisions

1. **A workload that cannot create its pods has no row in Problems (finding 12).** PROJECT.md promises pods and nodes, a failed Job and an HPA, so the silence is inside the scope. But a missing ServiceAccount, a quota and a refusing webhook are common reasons for "my app does not start", and then there is no pod to make a row.
   - (a) A rule from the `FailedCreate` warning events of ReplicaSets, StatefulSets, DaemonSets and Jobs. The events watch exists, but its selector takes Pods only and a field selector has no "or", so it needs a second watch or a wider selector.
   - (b) Watch Deployments and read `ReplicaFailure` and `ProgressDeadlineExceeded`. This misses StatefulSets and DaemonSets, which have no such condition.
   - (c) Leave it; describe (after fix 3) and Events tell it.
   - Recommendation: (a). It covers all four kinds with one rule. With it, the box of the workload can say "no pod could be created" instead of "The one pod is not ready".

2. **`FLAP_MIN`: 3 probe failures in the last hour (finding 13, docs/todo.md:522).** The owner wanted a pod whose readiness goes up and down to stay visible while it is Ready. That goal is right, and the rule does it. The operator is right about the cost: the rule cannot tell a slow start from a flap, so every rollout of an app that starts slowly puts healthy pods in Problems for up to an hour, in the present tense. PROJECT.md says Problems "lists nothing healthy". The Kubernetes objects do not say whether a pod was Ready before a failure, so there is no exact rule.
   - (a) Keep it.
   - (b) Change only the words for a pod that is Ready now: "probe failed 8x in the last hour · ready now".
   - (c) Do not count failures from the first 5 minutes after the container started (`NOT_READY_AFTER` is already that long; a pod that is still not ready after it has its own row).
   - Recommendation: (c) and (b) together. Both sides are right in part; the decision stays, with a start time added to it.

3. **Drain stops at the first 429 (finding 14, decision 014, `.claude/rules/reliability.md`: "retries only for idempotent reads").** The rule is right for a write with an unknown result, like the 504 in docs/todo.md:2908. A 429 from the eviction API is different: its result is known, nothing was done, and the server source says "TooManyRequests so clients will retry". Each eviction also carries the pod's uid. So the API expert is right about Kubernetes. The owner is right that k8rs should not send writes in a loop by itself.
   - (a) Keep it. On a cluster with budgets the drain then often needs several starts.
   - (b) After a 429, wait with reads only: read the budget until it allows an eviction, then dry-run and send. A limit for each pod (5 minutes), `Esc` stops, each try has its audit lines.
   - (c) Send it again after a short wait, as kubectl does.
   - Recommendation: (b), written as a new decision that supersedes that sentence of 014. It keeps "only reads are repeated" and makes the drain usable. This needs a cluster with two or more nodes to try.

4. **Fixed wait of 120 s for a pod to stop (finding 15, docs/todo.md:2289).**
   - (a) Keep it. (b) Wait for the pod's own grace period plus 30 s, at least 120 s.
   - Recommendation: (b). Databases and queues often have 300 or 600 s, and "Timed out" is wrong for a pod that stops as told.

5. **The program name is hidden whole in `exec: "…"` (docs/todo.md:1543, option (a)).** The operator wants the name, because it is the finding. The owner's reason holds: with `args` and no `command` the "program" can be `--password=…`, with no space to cut at. Recommendation: keep the decision. After fix 5 the row says "could not be started … no such file or directory", which is enough to look at the command with `v` in the YAML view.

6. **The Events table in describe cuts long messages (finding 16, docs/screens.md:3140 says so).**
   - (a) Keep it. (b) Wrap the message of Warning events, as conditions are wrapped. (c) A key that opens the selected event whole.
   - Recommendation: (b). Describe is where the operator goes for the cause, and Resources > Events is far away.

7. **Nine texts (finding 17).** Each is a change of one sentence. Recommendation: take all.

   | Where | Today | Why it is not quite true | Proposal |
   |---|---|---|---|
   | `src/app/owner.rs:118` | `none · nothing starts it again` | the kubelet does restart its containers; seen beside `restarts 229` | "none · nothing replaces it if it is deleted" |
   | `src/ops.rs:450` | `was deleted` | the pod is still stopping, or a finalizer holds it | "is being deleted" |
   | scale dialog, `src/app/scale.rs:128` | the HPA line is only in the first step | the check step and the result do not have it. Seen live: `✓ 5 pods are running` stayed while the HPA had set 4 | repeat the line in the check step |
   | `src/k8s/summary.rs:419` | `No address yet: no controller has taken it.` | an empty address does not prove that | "No address yet." |
   | `src/k8s/summary.rs:448` | `Outgoing: not limited`, `Incoming: nothing allowed` | other policies add up | "by this policy", as describe says |
   | `src/waste.rs:226` | "Correct its selector, or remove the Service" | wrong for a workload scaled to 0 on purpose | add "or its workload is scaled to 0" |
   | `src/restart.rs:176` | "a few nodes at a time" | the default is one | "one node at a time" when `maxUnavailable` is 1 or not set |
   | `src/rules.rs:31` | `it was killed; the code does not say by whom` beside a second row with the liveness probe | the cause is known from the event | name the probe in the first row |
   | `src/ops.rs:1471` | `has 1 pods set now` | grammar | "1 pod" |

## Not worth doing

| Finding | Why |
|---|---|
| "The HPA does nothing while it is 0" is not true with KEDA | true for every plain HPA; KEDA is in no scope of the project, and the expert did not try it |
| Undo exists for Deployments only | written down as the scope (docs/screens.md:179); a gap, not a wrong result |
| Versions does not look for deprecated APIs | a new feature; one sentence in the report text would do if wanted |
| A LoadBalancer Service without an address has `✓` | its box says "no address yet" |
| At 80×24 the pod name is cut to 10 characters | the width; the popup and describe have the whole name |
| A paging token that expires during the first load fails the load | needs a list that takes minutes; `r` reads again |
| The answer body of an eviction is not read (`src/ops.rs:1400`) | see "Not confirmed": the server sends the failure as an HTTP error |

## Not confirmed

| Finding | Why not |
|---|---|
| "An eviction that was not done is logged as Done" (API expert, major). The claim: for a pod under two budgets the server sends HTTP 201 with a failure in the body, so k8rs takes it as done | Tried on the test cluster, v1.37.0: a pod with two budgets, a dry-run eviction. The server answered **HTTP 500** with "This pod has more than one PodDisruptionBudget…". The client then gets an error, and k8rs refuses and stops, as for any refusal. The expert had proved the 201 only against a stub of their own. The pod stayed |
| "Scaling a Deployment that an HPA controls gives no warning" (operator, minor) | The dialog showed `◷ The HPA … also sets this number (1 to 4) and may change it back.` in its first step, with an HPA like the operator's. What is true is smaller and is in decision 7: the line is not repeated, and the result line stays |

## What works well

Only what was checked. By the manager, in the running app:

| Area | What was seen |
|---|---|
| Protected context | `p` in the picker protects it; the header says `PROTECTED · writes off`; a write key asks for the name; a wrong name and a name with a space after it do not turn writes on; removing the protection asks for the name too |
| Lost connection | with the API cut off the header says `◌ reconnecting` and the rows stay; 30 s after it came back the app was `● connected` and had a pod made meanwhile |
| Previous run of a log | `p` shows the same lines as `kubectl logs --previous`, with the exit code at the end |
| Scale | dry-run, then the write; three audit lines (`dry-run`, `sending`, `Done.`); the HPA warning in the first step |
| Problems texts | missing ConfigMap and Secret, bad image, bad image name, out of memory with the limit, finalizer: each names the cause |
| Describe of a pod | the kubelet's message is wrapped whole under "What it means", with the program name hidden |
| Limits kept | no object outside the test namespace was changed by the app or by the control |

By the experts, not repeated by the manager: all 49 pod rows against kubectl twice; nodes; the five Analysis reports; the Resources kinds; hidden values in YAML; restart, scale, undo, edit, delete pod, CronJob writes, port-forward and shell for real; the audit log; `--read-only`; the write guards read in the code (dry-run, a new read, uid in each precondition, writes only in `src/ops.rs`); the drain filters and budget rules against the Kubernetes source.

## What nobody tested

- A real drain, cordon, uncordon or CSR approval. The test cluster has one node, so a drain can never finish there. Finding 6 and decision 3 are from the code only.
- A cluster with more than one node; a node that is NotReady or under pressure; an eviction by the kubelet.
- The one hour of `FLAP_MIN` to its end: the row was seen for 12 minutes.
- The 403 of shell, port-forward and restart for a limited user.
- A large cluster. 5000 pods were judged from the code only.
- KEDA, and a Kubernetes version other than v1.37.0.
- In this control: added kubeconfig files, login programs, the clipboard and the themes. The phase 9 review (docs/last.md) covered the first two.
- ClusterRoles, ClusterRoleBindings and Events row by row; the Gateway kinds in the code.
- Not read by the API expert: `src/k8s/{gateway,setup}.rs`, most of `kinds.rs` and `logs.rs`, `cert_report.rs`, `certs.rs`, `forward.rs`, `shell.rs`, `login.rs`, most of `src/app/` and `src/ui/`.
