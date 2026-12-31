# 2026-12-31: a workload that cannot create its pods has a row in Problems

[Back to the index](README.md)

When the API server refuses the pods of a workload there is no pod, so Problems was silent. Now the event of its controller (`FailedCreate`) is the row. See decision 030.

## Tried in the running app

On `kind-k8rs` (v1.37.0), in an own namespace `k8rs-nocreate`, deleted afterwards: a Deployment, a StatefulSet, a DaemonSet and a Job whose service account does not exist.

| Step | Seen at 80×24 and 120×36 |
|---|---|
| All four created | four error rows, the popup with the whole message and the `kubectl describe` command |
| The service account of the Deployment corrected (a new ReplicaSet) | its row is gone within 5 seconds, the other three stay |

The longest pause between two tries was read in the source: client-go `default_rate_limiters.go` (1000 s) and the Job controller (1 minute).

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_workload_whose_pods_are_refused_has_a_row` | events recorded from the cluster: name, command, status and sentence | failed | passed |
| `the_row_goes_once_a_pod_was_made_or_the_controller_is_quiet` | a pod made before, in the same second and after; of a new version; of another Deployment; 20 minutes, and the wake-up for it | failed | passed |
| `one_workload_has_one_row_with_its_newest_event` | two events in both orders; no control characters | failed | passed |
| `a_job_that_ended_and_what_makes_no_pods_have_no_row` | a complete, failed and suspended Job, a CronJob, a StatefulSet of another API group | failed | passed |
| `a_pod_of_the_version_before_or_of_a_namesake_does_not_answer_it` | found by the review: the old version is scaled up; a ReplicaSet `web-canary` beside a Deployment `web` | new | passed |
| `namesakes_of_two_kinds_have_a_row_each_and_one_made_again_has_one` | found by the review: a fixed order, one row for a workload that was made again | new | passed |
| `an_answered_event_does_not_come_back_when_the_pod_goes` | found by the review | new | passed |
| `a_refusal_of_several_lines_keeps_the_policy_and_hides_what_it_quotes` | found by the review: the message of Kyverno, a password and a token in a later line, 5000 lines | new | passed |
| `a_refused_workload_waits_for_the_pods_that_tell_if_it_is_over` | no row before the pods are listed; other events are not kept | failed | passed |
| `denied_events_add_one_note_line_above_the_findings_that_still_show` | both watches denied are said once | extended | passed |
| `a_watch_whose_login_is_refused_asks_once_and_not_again_by_itself`, `a_lost_login_stays_lost_until_r_and_the_new_watches_are_not_stopped_by_the_old_failure`, `every_watch_but_the_nodes_stays_in_the_fallback_namespace` | expect 6 watches, before 5; the new one stays in the namespace too | changed on purpose | passed |
