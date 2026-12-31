# 2026-12-31: a refused login stops the login program

[Back to the index](README.md)

A kubeconfig user can be a login program (`exec:`), and each run may open a browser. When the server refused the login (401) of a write, a waiting drain or an open port-forward, the program was run again and again. Now the first 401 stops it until the next key of the user (decision [020](../decisions/020-login-program.md)).

## Tests

| Test | Where | Checks | Before | After |
|---|---|---|---|---|
| `a_drain_that_is_refused_while_it_waits_does_not_run_the_program_again_and_again` | `tests/hand_over.rs` | real k8rs, fake server: 5.5 s of a waiting drain after the first refusals | failed: 42 runs became 44 | passed |
| `scale_and_edit_let_the_program_run_again` | `tests/hand_over.rs` | `s` and `m` may run the program after it was stopped | failed: `s runs nothing` | passed |
| `a_refused_login_closes_the_gate_wherever_it_is_met` | `src/ops.rs` | check, undo, scale, drain plan, poll of a drain, end of a shell, connection of a forward | failed: gate open | passed |
| `a_write_and_the_try_of_an_edit_that_are_refused_for_the_login_close_the_gate` | `src/ops.rs` | the write itself, and the dry-run of an edit | failed: gate open | passed |
| `the_gate_stays_open_when_the_login_was_not_refused` | `src/ops.rs` | 403, 404, 500, 200, and a 401 that comes only from the node | passed | passed |

## All checks

| Check | Result |
|---|---|
| unit tests | 2033 passed, 2 ignored |
| `hand_over` | 57 passed |
| `closed_terminal` | 4 passed |
| `start` | 3 passed |
| clippy | no warning |

## Found on the way

| Found | What was done |
|---|---|
| The first version of the fix made k8rs overflow its stack during a drain (debug build). | Rewritten. The stack a drain needs is the same as before the change: 1400 KiB is enough and 1300 KiB is not, of 2048 KiB. |
| `s` and `m` read the object before anything let the program run, so they failed until another key was pressed (code and security review). | Fixed, with a test. |
| `the_watch_of_every_kind_and_report_list_hears_the_request_for_a_new_list` failed now and then when two test runs shared the computer. Older than this change: nobody listened to its channel, so a watch could end before it was counted. | The test keeps the channel open; what it expects is the same. A wait of 100 ms before the count made it fail before the fix and pass after it. |

## Not tested

| What | Why |
|---|---|
| a real login program against a real server | the server and the program of these tests are made up |
| the runs of the program for an open port-forward, counted in the running k8rs | only the connection's call is tested; it uses the same gate as the drain |

## Backup and restore

The steps of the [index](README.md#backup-and-restore) were tried the same day.

| Step | Result |
|---|---|
| k8rs's own files, in a scratch home directory | the changed theme came back, with mode 600 |
| `demo/web` on `kind-k8rs`, scaled from 2 to 3, then restored | 2 replicas again |
| `demo/web` deleted, then restored | created again, 2 of 2 ready |
