# 2026-12-31: a token that is refused while k8rs is open

[Back to the index](README.md)

Without a login program, a token that began to be refused left the header at `◌ reconnecting`, and `r` did not help. Now the screen says to log in again and press `r`, and `r` reads the kubeconfig again.

## Tried against a real API server

`kind-k8rs`, a ServiceAccount made for this and removed after it. Its token was in a kubeconfig of its own.

| Step | Screen at 80×24 and 120×36 |
|---|---|
| start with the token | `● connected` |
| delete the ServiceAccount, open Resources after 12 s | `× login expired`, and the notice above the body, whole at both sizes |
| make it again, write its new token into the kubeconfig, press `r` (120×36 only) | `● connected`, the Deployments are listed, no notice |

## Tests

| Test | Where | Checks | Before | After |
|---|---|---|---|---|
| `r_after_a_token_that_is_refused_later_reads_the_kubeconfig_again` | `tests/hand_over.rs` | the notice comes, and `r` connects with the new token | failed: no `then press r.` in 5 s | passed |
| `a_refused_token_says_what_to_do_until_the_server_takes_it_again` | `src/app/login.rs` | the notice goes with the next good list, and `r` then does nothing | new | passed |
| `a_token_refused_for_a_list_or_a_report_counts_and_r_asks_for_a_new_login` | `src/app/login.rs` | Resources and the reports | new | passed |
| `a_token_refused_for_describe_or_yaml_counts` | `src/app.rs` | the open view | new | passed |
| `a_log_that_was_refused_once_is_read_again_with_r_and_leaves_the_connection_alone` | `src/app.rs` | the 401 of a log alone (both reviews) | failed: the notice was there | passed |
| `r_in_the_container_list_of_a_log_asks_for_no_login` | `src/app.rs` | `r` is no key there (security review) | failed: a login was asked for | passed |
| `r_after_a_refused_login_leaves_the_connection_and_after_a_missing_one_keeps_it` | `src/main.rs` | the switch also ends unlocked writes | new case | passed |
| `a_token_that_is_refused_later_says_what_to_do_over_the_data` | `src/ui.rs` | the text at both sizes, with the data under it | new | passed |

## Expectations of older tests that changed

| Test | Old | New | Why |
|---|---|---|---|
| `a_server_that_begins_to_refuse_a_token_is_asked_again_without_a_key` | `reconnecting` | `× login expired` | the header names the cause; that it connects again without a key is still checked |
| `r_asks_again_on_every_failure_and_on_nothing_else`, `the_filter_prompt_opens_only_where_resources_has_a_table_and_esc_clears_a_kept_filter` | after a 401 `r` asks for the list again | after a 401 `r` asks for a new connection | the list would get the same token |

## Not tested

| What | Why |
|---|---|
| a real `oc login` | the token was changed by hand; k8rs reads the same file |
| how long an open watch goes on with a refused token | about 5 minutes, read from the 295 s limit of a watch |
