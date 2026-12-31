# 2026-12-31: describe marks a bad condition as bad

[Back to the index](README.md)

`ReplicaFailure` of a Deployment, and `DisruptionTarget` and `PodResizePending` of a pod, are bad when they are `True`. Describe showed them with `✓` and without their message. Now they have `×` and the message.

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 80×24 and 120×36, in a namespace of its own that was deleted by name afterwards.

| Object | How the condition was made | Describe |
|---|---|---|
| Deployment `no-account` | a ServiceAccount that does not exist | `× ReplicaFailure`, `… serviceaccount "nobody" not found` |
| pod `evicted` | evicted, and held by a finalizer | `× DisruptionTarget  Eviction API: evicting` |
| pod `resize` | asked for more CPU than is free on the node | `× PodResizePending  Node didn't have enough resource: cpu, …` |

At 80×24 the message of the Deployment starts on the last line; the rest is there after scrolling.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_deployment_that_cannot_create_its_pods_says_why` | `True` is `×` with the message, `False` is `✓`, `Unknown` is `×` | failed: `✓ ReplicaFailure  FailedCreate` | passed |
| `a_pod_condition_that_is_bad_when_true_is_marked_bad` | both pod conditions, `True` and `False` | failed: all in the `✓` line | passed |
