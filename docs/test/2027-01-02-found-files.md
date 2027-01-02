# 2027-01-02: kubeconfig files found in `~/.kube`

[Back to the index](README.md)

`x` also lists the contexts of the kubeconfig files that lie directly in `~/.kube`. One that names a login program or a token file is asked about before the first connection through it (decision 034).

## Tried in the running app

Against `kind-k8rs` with 14 pods, at 120×36 and 80×24. A made-up home with `~/.kube/ansible-test` (a copy of the kind context), `~/.kube/eks` (a login program that notes each run), a Deployment manifest and a directory `cache`.

| Step | Result |
|---|---|
| `x` | `ansible-test` and `eks`, both `protected`; the manifest and the directory are not there |
| `Enter` on `eks` | `Before k8rs connects` names the program; no run, the old connection stays |
| `Esc` | the list again, nothing on the list of added files |
| `Enter` on `ansible-test` | its pods, `PROTECTED · writes off` |
| `C` on Pods, pasted into a shell | the same 14 pods |
| `Enter` on `eks`, and again after 1.2 s | the path is on the list, the program runs once |
| `D` on it after a switch | `Forgot ~/.kube/eks. It is still listed, because k8rs finds it there.`, the row stays, the list is empty |

With 200 files of 3.9 MB each in `~/.kube` (debug build, 12 cores):

| Files | Picker opens after | Most memory | Wrong rows |
|---|---|---|---|
| manifests, before the word is looked for | 8.5 s | 986 MB | 23 on the screen |
| manifests, after | 1.5 s | 289 MB | 0 |
| the same with the word `contexts` in them | 16 s | 1275 MB | 23 on the screen |

The last row is left as it is: 200 files of that size that speak of contexts are not expected in real use.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `src/k8s/found.rs`, 10 tests | which files are rows, the limit of 200, each file once, sorting, a name that hides something, no home | 8 failed: nothing was found | passed |
| `a_found_file_with_a_program_is_asked_about_and_kept_before_it_is_used` and 7 more (`src/app/add_file.rs`) | the question, `Esc`, no logins, a failure, the current row, `D`, an unread list, a secret in the list | failed: switched without a question | passed |
| `a_found_file_with_a_program_is_on_the_list_before_it_is_used`, `a_found_file_without_logins_is_used_also_when_the_list_is_full` (`src/main.rs`) | the same with the files written | failed: no question came | passed |
| `the_question_before_a_found_file_is_used_names_the_file_and_its_logins` (`src/ui.rs`) | the boxes of `docs/screens.md` | failed: the box of `A` was drawn | passed |
| `d_is_offered_only_on_a_file_of_the_list` (`src/ui.rs`) | border, keys and help | failed: offered on a found file, then in the help (review) | passed |
| `a_bad_line_can_be_taken_off_also_when_kube_has_too_many_files` (`src/app/add_file.rs`) | `D` with the line about 200 files (review) | failed: refused | passed |

## Not tried

- A disk that gives no answer.
