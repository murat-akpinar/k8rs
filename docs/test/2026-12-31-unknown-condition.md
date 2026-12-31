# 2026-12-31: a condition that k8rs does not know is not marked as good

[Back to the index](README.md)

In describe every condition that was `True` had `✓` unless its type was in a list of bad ones, so an unknown bad one looked fine. Now `✓` and `×` are only for types whose meaning is known. Any other has `·`, its status and its message.

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 80×24 and 120×36, in the namespace `k8rs-gate` that was deleted by name afterwards. A pod with two readiness gates of own types, set by hand.

| Condition | Status | k8rs |
|---|---|---|
| `example.com/gate` | `True` | `· example.com/gate  True · checked by hand` |
| `example.com/later` | `False` | `× example.com/later  not yet` (a gate of the pod that is not `True` keeps it from being ready) |
| `PodScheduled` and others | `True` | `✓` as before |

Known types: those that Kubernetes itself sets on pods, Deployments, Jobs, HPAs and claims, and those of the Gateway API. `Suspended` of a Job and `Resizing` of a claim are neutral now: they say what goes on, not whether it is good. StatefulSets and DaemonSets have no condition of their own that k8rs knows.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_condition_that_is_not_known_is_neither_good_nor_bad` | Deployment, Job, claim and pod with each status, a gate of the pod, no message | failed: `✓` | passed |
| `a_gateway_condition_that_is_not_known_is_neither_good_nor_bad` | the same for a Gateway API object | failed: `×`, `✓`, `◷` | passed |
| `a_listener_shows_only_the_conditions_that_are_wrong_or_not_known` | renamed, with an unknown type added: a listener left it out (found by the security review) | failed | passed |
