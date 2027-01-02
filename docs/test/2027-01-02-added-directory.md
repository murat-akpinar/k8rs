# 2027-01-02: a directory of kubeconfigs

[Back to the index](README.md)

`A` takes a directory too. Its files are looked at again at every read, each is asked about before its first connection, and `D` takes the directory off with all its rows (decision 034).

## Tried in the running app

Against `kind-k8rs` with 14 pods, at 80×24 and 120×36, without `$KUBECONFIG`. A made-up home with `~/.kube/config`, and `~/poc` with `one` (the kind context), `eks` (the same with a login program) and `notes`.

| Step | Result |
|---|---|
| `A` with `~/poc` | two rows, `eks` and `one`, both `protected`; the highlight is on the first; `D remove dir` |
| `A` with `~/poc/`, with a link to it, with `~/.kube` | `k8rs looks there already.` |
| `A` with an empty directory, with a missing path | `~/empty has no kubeconfig in it.`, `~/none is not there.` |
| `q`, start, `x` | the two rows are there |
| `Enter` on `one` | its 14 pods, `PROTECTED · writes off` |
| `D` while connected through `one` | refused, with the reason under the list |
| `Enter` on `eks` | the question names the login program |
| `D` after a switch | `Forgot ~/poc. Its files are still there.`, both rows are gone, the list is empty, the three files exist |
| the directory is moved away, `x` | one row, `~/poc is not there.` |
| a kubeconfig with a login program stands in its place, `x`, `Enter` | one row, `~/poc is not a directory.`; the program does not run |

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `src/k8s/found.rs`, 6 tests | rows of a directory, a new file, a file with a line of its own, reasons, a second name for it, ten that never answer in about 2 s | failed: `is not a regular file` | passed |
| `a_directory_with_a_kubeconfig_is_taken_and_asks_nothing_yet`, `a_directory_where_k8rs_looks_already_is_refused_under_every_spelling`, `a_full_list_takes_no_directory` (`src/k8s.rs`) | what `A` takes and refuses | failed: `is not a regular file` | passed |
| `the_exceptions_of_every_file_under_a_directory_go_and_those_beside_it_stay` (`src/marks.rs`) | `/c/d` drops those of `/c/d/a`, not of `/c/dd/a` | failed: all stayed | passed |
| `a_directory_is_added_only_when_the_old_exceptions_under_it_are_gone` (`src/main.rs`) | the same with the files written | failed: no answer, the directory was refused | passed |
| `src/app/contexts.rs`, 6 tests | `D`, its text, the connected file, `Enter` meanwhile, a bad line, the highlight | 5 failed: `D` named the file | passed |
| `d_on_a_row_of_an_added_directory_speaks_of_the_directory` (`src/ui.rs`) | border, keys, help, the `$` line | failed: `D remove file` | passed |

After the two reviews:

| Test | Checks | Before | After |
|---|---|---|---|
| `a_kubeconfig_in_the_place_of_an_added_directory_runs_nothing` (`src/k8s.rs`), `a_file_in_the_place_of_an_added_directory_is_one_row_with_its_reason` (`src/k8s/found.rs`) | the line of a directory accepts no file that stands there later | failed: the program ran | passed |
| `a_link_to_a_pipe_in_a_directory_is_not_opened` (`src/k8s.rs`) | a pipe is not opened | failed: it was opened | passed |
| `the_first_200_files_are_shared_out_between_the_directories` (`src/k8s/found.rs`) | 251 files in one directory leave room for the next one | failed: the next one was not looked at | passed |

## Not tried

- A real disk that gives no answer.
