# 2026-12-31: a failed pod whose replacement runs is no problem

[Back to the index](README.md)

A pod that a node rejects stays behind as `Failed` after its Deployment has a new one, and its error row stayed until somebody deleted it. Now the row goes once a pod of the same Deployment runs that was created when it failed or later.

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 80×24 and 120×36, in the namespace `k8rs-reject` that was deleted by name afterwards. Two pods that ask for 1000 CPU were rejected with `OutOfcpu`. One of them was then given to the ReplicaSet of the Deployment `web` by hand, because a Deployment that is always rejected makes new pods without an end.

| Moment | `owned` (of `web`) | `loose` (no controller) |
|---|---|---|
| the ready pod of `web` is older | `×` row | `×` row |
| that pod was deleted and its replacement is ready | no row | `×` row |

The table is from the first form of the rule. After the review changed it, the setup was made again: this time the running pod was made in the same second as `owned`, so `owned` had no row from the start, and `loose` kept its row.

Limits: the time of the failure is the latest one that the pod carries (its conditions, else its start), in whole seconds, so a pod of the same second counts as the replacement. One newer running pod is enough for all the failed ones before it, so a replacement that could not be created is not told; that belongs to the open decision about `FailedCreate`. A Deployment that was scaled to 0 has no running pod, so the row comes back. The Overview still counts the pod under Failing.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_failed_pod_whose_replacement_runs_gets_no_row` | a newer, an older, a waiting and an unready pod, a pod that failed long after it was made, a ReplicaSet beside a Deployment of the same name (the last three found by the review), the same second, a new version, another Deployment and namespace, a pod that is being deleted on either side, no controller, a DaemonSet | failed: the row stayed | passed |
