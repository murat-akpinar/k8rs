# 2026-12-31: a drain waits as long as the pod may take to stop

[Back to the index](README.md)

A drain gave each pod 120 s and then said `Timed out`, also when the pod was allowed to take longer. Now the limit is the grace period of the pod that is being deleted (`deletionGracePeriodSeconds`) and 30 s more, 120 s at least and 15 minutes at most. After it the pod is still stopping, which is a warning. After `Esc` the drain waits 120 s in all, as before.

## Tried in the running app

On an own kind cluster with two nodes, `k8rs-drain` (v1.37.0), with a kubeconfig of its own:

| Pod on the worker | Seen at 80×24 |
|---|---|
| ignores SIGTERM, grace period 140 s | `stopping · 127 s of 170 s`, then `✓ k8rs-drain-worker is drained: 1 pod evicted.` |
| has a finalizer, so it never goes | after 120 s `◷ lab/held-… is still stopping after 120 s.`, the node stays closed |

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_pod_is_waited_for_as_long_as_it_may_take_to_stop` | the limit for no, a negative, a short, a long and a huge grace period; a drain that goes on past the least wait | failed | passed |
| `a_stop_does_not_wait_for_the_long_time_that_a_pod_may_take` | `Esc` with a grace period of 4 s: over within the least wait | new | passed |
| `a_shorter_grace_period_does_not_end_the_wait` | found by the review: somebody shortens it while the drain waits | failed | passed |
| `a_stop_is_told_as_one_also_when_the_pod_cannot_be_read` | found by the review | failed | passed |
| `a_pod_that_does_not_go_ends_the_drain` | the new text and that it is a warning (was `Timed out: … was still there after 120 s.`) | changed on purpose | passed |
| `a_running_drain_is_drawn_as_in_the_mockup`, `a_long_name_keeps_its_end_and_its_state_goes_to_the_next_row` | the row shows the limit of this pod (330 s in the sample, was 120 s) | changed on purpose | passed |
