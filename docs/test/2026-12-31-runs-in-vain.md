# 2026-12-31: a login program that runs in vain is stopped

[Back to the index](README.md)

When a login is over at once, kube runs the login program for every request, also when the server is away or answers 503. The watches then ran it without an end. Now it is stopped after 5 failures in a row that each ran it, and a list that fails is asked for less and less often (decision [028](../decisions/028-runs-in-vain.md)).

## Runs of the program, counted in the running k8rs

A made-up server that fails after k8rs has connected. The first number is from the start.

| Server | Login | Before: at 0, 10, 20, … 60 s | After: at 0, 10, 20, … 50 s |
|---|---|---|---|
| answers 503 | over at once | 24, 60, 98, 136, 176, 216, 255 | 24, 38, 40, 40, 40, 40 |
| answers 401 without a `code` | over at once | 24, 62, 101, 142, 182, 226, 263 | 24, 38, 40, 40, 40, 40 |
| closes the connection | over at once | 24, 61, 99, 140, 178, 216, 256 | 24, 39, 40, 40, 40, 40 |
| each of the three | good until 2099 | 9, and it stays 9 | tested below |

## Tests

| Test | Where | Checks | Before | After |
|---|---|---|---|---|
| `a_server_that_is_busy_ends_the_runs_of_a_login_that_is_over_at_once`, and the same for `gone` and `a_refusal_without_a_code` | `tests/hand_over.rs` | the notice comes, the runs stop, `r` connects again | failed: no `Login needed.` in 40 s | passed |
| `a_login_that_is_still_good_waits_for_a_server_that_is_gone` | `tests/hand_over.rs` | 28 s without a server: no notice, no run, back without a key | passed | passed |
| `a_list_that_always_fails_is_asked_for_less_and_less_often` | `src/k8s/watch.rs` | 3 or 4 lists in 9 s, also without a login program | failed: 8 lists | passed |
| `a_watch_that_held_for_a_while_waits_shortly_again` | `src/k8s/watch.rs` | a second short outage is not waited for as long as the first | failed: 38 s | passed |
| `a_kind_that_is_tried_again_by_the_timer_does_not_run_the_program_without_an_end` | `src/main.rs` | the 30 s timer of Resources does not begin the count anew | failed: never enough | passed |
| `only_a_watch_that_had_its_list_has_held` | `src/k8s/watch.rs` | a connection given up after a while is no recovery, so the waits go on growing | failed: 51 ms | passed |
| `a_new_login_or_context_forgets_the_failures_of_a_kind` | `src/main.rs` | the count of Resources after `r` and after a switch | failed: enough after one try | passed |
| `failures_at_the_same_time_count_once` | `src/login.rs` | connections of a forward side by side | failed: never enough | passed |
| `a_login_that_kube_keeps_is_never_enough` | `src/login.rs` | 20 minutes of failures with a renewal every 2 minutes | passed | passed |
| `a_call_that_goes_well_or_is_refused_with_an_answer_is_not_in_vain` | `src/ops.rs` | a good poll between bad ones; five times 409 | failed: gate closed | passed |
| `calls_that_fail_and_run_the_program_each_time_close_the_gate` | `src/ops.rs` | 5 polls of a drain or a forward | failed with the count taken out | passed |
| `the_program_has_run_enough_after_five_failures_that_each_ran_it` | `src/login.rs` | the count, and tries 6 minutes apart | failed for 6 minutes apart | passed |
| `the_helper_counts_its_runs_and_nothing_is_left_of_the_gate` | `src/login.rs` | one byte for each run; the directory goes away | new | passed |

## All checks

| Check | Result |
|---|---|
| unit tests | 2044 passed, 2 ignored |
| `hand_over` | 61 passed |
| `closed_terminal` | 4 passed |
| `start` | 3 passed |
| clippy | no warning |

## Found on the way

| Found | What was done |
|---|---|
| The first version of the count was lost in four ways: the timer of Resources, a server that never answers, connections side by side, refused writes (code review and security review). | Fixed, each with a test. |
| The fix of the waits took a connection that timed out after 10 s for a recovery, so the waits did not grow (second security review). | Fixed, with a test. |
| A proxy that ends each WATCH at once makes kube-runtime connect again without a pause. | Older; named as a known limit in decision 028. |

## Not tested

| What | Why |
|---|---|
| a real login program against a real server | the server and the program of these tests are made up |
| a program that takes longer than the 10 s of a call | it goes the same way as the other failures of a call; only read in the code |
