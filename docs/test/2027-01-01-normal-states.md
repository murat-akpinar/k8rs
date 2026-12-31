# 2027-01-01: no normal state has a red mark

[Back to the index](README.md)

A test helper, no change of behaviour. It draws a cluster in which every object is in a normal state, goes with real keys through every tab, report and kind of Resources, selects each row, opens the popups of Pods and Nodes and each describe, and looks for a red cell or a `×`. Problems and "Needs attention" must have no row, not even a warning.

## The normal states

| Object | States |
|---|---|
| pod | ready; completed; with a finished init container and a native sidecar, ready three minutes after its start with 12 failed probes before |
| node | ready; a kubelet one minor version older; cordoned |
| Deployment | complete; paused; at 0 |
| StatefulSet, DaemonSet | complete; a DaemonSet that no node matches |
| Job | complete; running; suspended |
| CronJob | new; ran; suspended |
| HPA | works; at its minimum; held back by `ScaleUpLimit` and `ScaleDownLimit`; its target at 0 |
| Service | with pods; without a selector |
| every other kind | one object in its good state |
| reports | a budget with room, a bound claim, an issued CSR, a ready cert-manager Certificate, certificates with 300 days left |

A test of its own adds what stays behind: a failed try of a Job that succeeded, and two pods that their node rejected and whose replacement runs, one with the clock of its node 4 s ahead. Pods shows them red, and rightly; Problems and "Needs attention" must not.

## The old faults put back

Each in a copy of the source, never in the working tree. Without them all 3 tests pass; the screens of today have no such fault.

| Fault | What was put back | What the test says |
|---|---|---|
| 92091f9 | describe reads a condition without its reason | `× Progressing  DeploymentPaused`, and `× ScalingLimited` or `× ScalingActive` of four HPAs |
| 92091f9 | describe does not ask whether a pod completed | `× Ready  PodCompleted` and two more of the pod `migrate` |
| 1498483 | failures of a slow start count | Problems and Overview have a row for the pod `slow` |
| f366e3c | only a failed Job tells of its pods | a row for the failed try |
| 7e18997 | a replaced pod is not left out | a row for each rejected pod |
| 503e0b7 | the clock of the node is not allowed to be ahead | a row for the pod whose node is ahead |

With a crashed pod in the same cluster the check finds red on Overview, Pods, its popup, Problems and describe, so it does look.

## Left out on purpose

| State | Why |
|---|---|
| a pod that starts or stops, a rollout that runs | `× Ready` is true at that moment |
| a Service whose workload is at 0 | red in Waste and Resources; its text was decided in Phase 10 |
| a claim that no pod uses, an HPA at its maximum, a pod without a controller in Drain safety | the mark is meant |
