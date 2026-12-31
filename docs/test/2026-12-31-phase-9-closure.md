# 2026-12-31: the closure of Phase 9

[Back to the index](README.md)

What the reviews found is in [last.md](../last.md). Here is what was run.

## Tried in the running app

On `kind-k8rs`, each time with a configuration directory of its own. Nothing was sent to the cluster: every write dialog was left with `Esc`.

| Step | Before | After |
|---|---|---|
| `A`, a link to `/proc/self/pagemap`, under a memory limit of 6 GB | over 4 GB, then `could not be read (out of memory)` | 51 MB, `could not be read (invalid argument)` |
| start with that file as `tokenFile` | not tried | exit 1, `the file of tokenFile in the kubeconfig could not be read (invalid argument)` |
| `Delete` on a pod, context name of 55 characters and a long path, 80×24 | only the path | `…cluster/prod-eu-1 · …` and the path |
| `x` with 26 contexts, 80×24 | no sign of more rows | a scrollbar |
| Overview, a cluster made yesterday | `(today)` | `(1 day ago)` |
| `--read-only` in a context of an added file, both sizes: `t s u m Delete e w` | - | no dialog opens, no key of a write is named |

## k8rs keeps nothing of a kubeconfig

One session added, used and removed `a.yaml` and `b.yaml`.

| Check | Result |
|---|---|
| `sha256sum` of both files before and after | the same |
| `stat -c '%a %n'` | directory 700; `kubeconfigs`, `marked-contexts`, `unprotected-contexts` 600 |
| `grep -rlE 'certificate-authority-data\|client-certificate-data\|client-key-data\|token:'` over the configuration and state directories | nothing |

## Tests

| Test | File | Before | After |
|---|---|---|---|
| `an_added_file_that_hides_its_length_is_refused_too` | `src/k8s/setup.rs` | failed | passed |
| `a_file_whose_reading_fails_is_refused_and_not_left_to_kube` | `src/k8s/setup.rs` | failed, also with the first version of the fix | passed |
| `a_long_path_leaves_the_end_of_the_context_name_on_screen` | `src/ui/confirm.rs` | failed | passed |
| `a_scrollbar_says_that_the_context_picker_has_more_rows` | `src/ui.rs` | failed | passed |
| `a_letter_with_ctrl_is_no_text` | `src/app/add_file.rs` | failed | passed |
| `a_window_that_is_too_small_takes_only_the_keys_that_leave` | `src/main.rs` | failed | passed |
| `age_counts_dates_and_not_24_hours` | `src/ui/overview.rs` | failed | passed |
| `the_changes_say_which_context_they_go_to` | `src/ui/edit.rs` | failed | passed |
| `a_path_with_a_dot_between_words_does_not_pass_for_the_name` | `src/ui/confirm.rs` | failed | passed |

## Not tested

| What | Why |
|---|---|
| a network mount that is gone | none here; the limit of 2 s has a test of its own |
| a real login program of a cloud | only a script with a made-up token |
| the layout of `Reading the file…` and `Saving…` | on screen too shortly to compare; they were drawn |
