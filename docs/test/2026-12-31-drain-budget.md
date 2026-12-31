# 2026-12-31: a drain waits and tries again when a budget is full

[Back to the index](README.md)

A budget with room for one pod stopped the drain at the second pod of the same workload. Now the drain reads the budget every 5 s and tries again once it has room. See decision 031.

## Tried in the running app

On an own kind cluster with two nodes, `k8rs-drain` (v1.37.0), at 80×24. On the worker: `web` with 3 pods that need 12 s to be ready and a budget of `minAvailable: 2`, and `zdb` with 1 pod and a budget of `minAvailable: 1`.

| Step | Seen |
|---|---|
| The question | `The drain will stop at a budget that never has room for an eviction: lab/zdb.` before `The drain waits up to 5 minutes for each new pod to be ready. …` |
| The drain | `db-1`: `waiting for the budget lab/db · 0 s of 300 s`; the 3 pods of the workload went one by one, each with one dry-run and one eviction after the wait |
| The end | `Stopped at lab/zdb-…: the budget lab/zdb never has room for an eviction.` 3 of 4 pods were evicted |
| `Esc` during the wait, with a budget that stays full | the wait ended at once (4 ms in the audit log), no eviction was sent |

The first try had `web` as a Deployment; the second, after the review, `db` as a StatefulSet that is ready after 8 s.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_pod_waits_for_room_in_its_budget_and_is_then_sent_once` | one more dry-run and one eviction; the budget is named; one refusal in the audit log | failed | passed |
| `a_budget_that_never_has_room_is_not_waited_for` | ends at once, with its own text | failed | passed |
| `a_budget_whose_new_pod_is_not_made_yet_is_waited_for` | a budget that looks like "never" only because the new pod is not made yet does not end the drain | failed | passed |
| `a_budget_that_cannot_be_read_any_more_is_not_called_full` | a 403 or a lost login ends the wait at once, a failed read is tried again until the limit; both say why | failed | passed |
| `a_report_names_only_the_budgets_that_hold_a_pod_as_never_free` | the report of a node does not go through all budgets | failed | passed |
| `a_line_lost_for_a_refused_eviction_is_said_once` | a line that the audit log did not take is told also when the eviction is tried again, and only once | failed | passed |
| `the_wait_for_a_budget_has_an_end_in_time_and_in_tries` | the limit in time sends nothing; 3 more tries when the budget and the server disagree | failed | passed |
| `a_stop_ends_the_wait_for_a_budget_at_once` | `Esc`, and a context that is left | failed | passed |
| `only_a_budget_that_wants_all_its_pods_never_has_room` | full, never, not counted yet, no pods, unknown, free, another workload, two budgets; a finished pod does not ask its budget (failed before) | new | passed |
| `a_drain_that_waits_for_a_budget_names_it_and_how_long` | the row of the dialog, also with a long name (it was 2 cells too wide at first) | failed | passed |
| `after_a_refused_eviction_nothing_else_is_sent_and_the_budget_is_named` | not changed: the budgets may not be listed there, so there is no wait | passed | passed |
| the warnings of the plan (also `may stop` in place of `stops` when the budgets could not be read), the end of a stopped drain, `a_pdb_keeps_what_decides_whether_it_allows_an_eviction` | the new texts; `expectedPods` is kept | changed on purpose | passed |
| `r_on_the_denied_nodes_reads_them_again_once` | reads 6 requests, was 5: left behind by the second event watch, it failed now and then | changed on purpose | passed |
