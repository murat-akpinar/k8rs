# 2026-12-31: `Check it yourself` asks the cluster on the screen

[Back to the index](README.md)

For a context of an added kubeconfig file, or one that is not the current one, the line had no `--kubeconfig` and `--context`. Pasted under a 403 block it asked the default cluster and could answer `yes`. Now it has the flags of the `$` line (decision 032).

## Tried in the running app

On `kind-k8rs`, at 80x24 and 120x36: an added file with the user `limited` of `scripts/cluster.sh limited-kubeconfig`; the default context is the admin of the same cluster.

| Step | Result |
|---|---|
| Resources, Deployments | the 403 block, its line has `--kubeconfig <path> --context limited` |
| `l` on a pod | the log's 403, its line has the same flags, wrapped |
| the line of Deployments, run in a shell | `no` |
| the same line without the flags, as before | `yes` |

The other views (first load, the notice over Pods, Nodes, Analysis, login expired, kind not installed) were drawn by a test only.

## Pasting a long line

The security review found that a wrapped command could run a part of a context name, such as `ccc…';reboot;'`. A test pasted every view at 80x24 into `sh`, with the names of 64 lengths and four endings: 32 pastes ran the name before the fix, none after it. The quick test that stays does the same with the function that makes the rows.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_line_to_check_with_asks_the_cluster_on_the_screen` | 11 states, both sizes: no flags, `--context` alone, both | failed: `kubectl get nodes` | passed |
| `a_long_check_of_a_denied_log_keeps_off_the_frame` | a path of 200 characters at 80x24 | failed: text on the frame | passed |
| `a_command_that_goes_on_in_the_next_row_never_runs_a_name` | rows pasted into `sh`: bare, with padding, with the frame | failed: 32 pastes ran the name | passed |
| `the_rows_of_a_long_command_start_with_a_flag_or_a_fixed_word` | the rows themselves, also a broken and a cut name | written with the fix | passed |
| `a_view_draws_the_rows_of_a_command_as_they_are` | names of wide letters, in two views that wrap text | failed: a row was broken again, inside the escape | passed |
| `the_notice_over_the_pods_takes_no_room_from_a_popup` | the popup of a pod under the notice at 80x24 | failed: Status was `…` | passed |
| `the_notice_over_the_pods_grows_with_its_command_and_leaves_the_table` | a path of about 100 and a context of 50 characters at 80x24 | passed: the line had no flags | passed |
