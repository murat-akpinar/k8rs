# 2026-12-31: a Job that succeeded and a container that is done are no problem

[Back to the index](README.md)

Two red rows stayed in Problems although everything had ended well: the first try of a Job that succeeded with the second one, and a container that ended with 0 after a retry in a pod with `restartPolicy: OnFailure`.

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 120×36, in the namespace `k8rs-jobs` that was deleted by name afterwards.

| Object | How it was made | Before | After |
|---|---|---|---|
| Job `second-try` | the first pod fails, the second succeeds | `× second-try-… Error · it crashed (exit code 1)`, while the Job still ran | no row once the Job is `Complete` |
| pod `retried` | `OnFailure`; one container ends with 1, then with 0; another one runs on | `× retried/once Completed · it ended without an error (exit code 0)` | no row |

While the Job still runs, its failed try keeps its row: it is not known yet how it ends.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_job_that_succeeded_leaves_no_row_for_the_try_that_failed` | `Complete`, and a Job without a condition yet | failed: one row | passed |
| `a_container_that_is_done_after_a_retry_is_a_problem_only_when_it_is_started_again` | `OnFailure` with 0 and 1, `Always`, no policy | failed: one row | passed |
| `the_restart_policy_of_a_container_goes_before_that_of_its_pod` | `Never` with `Always` on the container, and `Always` with `OnFailure` (found by the review) | failed: no row | passed |
| `a_pod_that_does_not_go_away_is_told_although_its_job_ended` | a pod past its grace period, of a succeeded and of a failed Job (found by the review) | failed: no row | passed |
