# 2026-12-31: a pod that only started slowly is no problem

[Back to the index](README.md)

Three probe failures in the last hour kept a pod in Problems although it was Ready, so every rollout of an app that starts slowly put healthy pods there. Now the failures of the start do not count for a Ready pod, and one that fails later is told in the past.

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 80×24 and 120×36, in the namespace `k8rs-slow` that was deleted by name afterwards. Both pods have a readiness probe every second.

| Pod | Failures | Before | Now |
|---|---|---|---|
| `slow` | 16 in the first 15 s, then Ready | `readiness probe failing (16x)` | no row |
| `flaps`, 3 minutes old | 4 at the start | `readiness probe failing (4x)` | no row |
| `flaps`, after it failed again 5 minutes 21 seconds after its start | 13 in all | not looked at | `readiness probe failed 13x · ready now` |

Limits: a repeated failure is one event with one count, so the 4 of the start are in the 13. A pod that fails again only within its first 5 minutes and is Ready has no row.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_ready_pod_that_only_started_slowly_is_no_problem` | readiness before and after 5 minutes, startup, liveness, a pod that is not Ready, two containers | failed | passed |
| `a_restart_neither_brings_a_slow_start_back_nor_hides_what_failed_before_it` | found by the review: another container restarted; a pod that is Ready after a kill is told in the past; one event that goes on over a restart is no slow start | failed | passed |
| `a_ready_pod_whose_probe_failed_often_in_the_last_hour_is_shown_with_the_count` | expected `(3x)`, now `probe failed 3x · ready now`; the counts are the same | changed on purpose | passed |
