# 2026-12-31: a pod that the node rejects has a row in Problems

[Back to the index](README.md)

A pod that the node rejected was counted as failing, but no row and no describe view said why. Now Problems, the popup and describe show the pod's own reason and the message of the server.

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 80×24 and 120×36, in a namespace of its own that was deleted by name afterwards.

| Pod | How it was made | Problems |
|---|---|---|
| `greedy` | `nodeName` set, asks for 1000 CPUs | `× OutOfcpu · Pod was rejected: Node didn't have enough resource: cpu, …` |
| `picky` | `nodeName` set, a node selector that the node does not match | `× NodeAffinity · Pod was rejected: Predicate NodeAffinity failed: …` |
| `late` | `activeDeadlineSeconds: 5` | unchanged: `× Error · it was killed; the code does not say by whom`; a box of its own in `docs/todo.md` |

A node that shuts down was not tried live; its reason `Terminated` was read in the source of the kubelet (v1.37.0, `nodeshutdown_manager.go`).

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_pod_the_node_rejected_is_an_error_with_the_message_of_the_server` | one error with reason, message and command; a pod without a message | failed: no finding | passed |
| `a_pod_moved_off_its_node_and_one_that_did_not_fail_get_no_row_from_their_reason` | `Evicted`, `Terminated` (the node shut down), no reason, other phases | failed for `Terminated` with the first fix | passed |
| `a_container_that_failed_says_more_than_the_reason_of_its_pod` | the container's row stays | passed | passed |
| `a_rejected_pod_says_why_and_has_no_empty_conditions_section` | describe has the message, and no heading without rows | failed | passed |
| `next_step_follows_the_pod_health`, `purpose` | the hint under `kubectl describe` does not say that a failed pod waits | failed | passed |

The tests for hiding an address query and for the mark of a cut text have this message too.
