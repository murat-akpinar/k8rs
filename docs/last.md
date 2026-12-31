# Phase 9: what three reviews found before the closure

_2026-12-31, on 2a37e30. Three agents read or used the whole phase and changed no code. The main session checked every finding itself before anything was changed._

| Agent | Looked at |
|---|---|
| bugs | the phase diff of `src`, most of all the last login and file fixes |
| security | an added file as hostile input: can it open a context, leave its quotes, hold up k8rs |
| use | the running app on `kind-k8rs`, 80×24 and 120×36, and every mockup of "added kubeconfig files" |

## Confirmed and fixed

| # | Severity | Finding | Where | Fix |
|---|---|---|---|---|
| 1 | major | An added file, or a token or certificate file, that is a link to `/proc/self/pagemap` filled the memory: 4 GB in 1.5 s until a limit set for the test stopped it. Such a file says its length is 0, and kube reads it without a limit | `refused_file`, `read_regular` in `src/k8s/setup.rs` | the file is really read up to 4 MiB first, and a read that fails refuses it |
| 2 | major | With a long context name and a long path a write dialog showed only the path: the name of the context to delete in was gone | `context_rows` in `src/ui/confirm.rs` | name and path share the rows, and the name keeps at least a third |
| 3 | minor | The context picker did not show that it has more rows | `src/ui/contexts.rs` | a scrollbar |
| 4 | minor | `Ctrl+U` and other letters with `Ctrl` were typed as text and worked as plain keys | `handle_key` in `src/app.rs` | they do nothing; `Ctrl+C` quits |
| 5 | minor | Keys worked behind "Terminal too small": `Enter` switched the context unseen | `is_unseen` in `src/main.rs` | only `Esc`, `Ctrl+C` and `q` where it quits |
| 6 | minor | Overview said `(today)` for the date of yesterday | `age_text` in `src/ui/overview.rs` | dates are counted, not 24 hours |
| 7 | major | The view where `⏎ apply` sends an edit did not name the context in a row of its own; with a long file name the header and the `$` line both lost it (found by the security review of these fixes) | `head` in `src/ui/edit.rs` | a first row `Context` |
| 8 | major | A path with ` · ` in it took the place of the context name where one row is left, as in the port-forward box (same review) | `fit_place` in `src/ui/undo.rs` | name and path are taken apart, not cut out of one text |

Decided by Claude while the user was away, and allowed by the user beforehand (2026-12-31):

- 5: which keys work in a small window. The other way: all of them, as before
- 7: the row stands first, as in the other dialogs. `the_changes_are_drawn_as_in_the_mockup_at_80x24` expected `✓ Dry-run passed…` as the first row and `-           value: <hidden · v reveals>` as the last; now `Context  kind-k8rs` is first and that last row is reached by scrolling

## Confirmed and left as it is

| Finding | Why |
|---|---|
| Two k8rs that change the same list in the same moment: one change is lost, and both say it went well (6 of 6 tries for `D`, 3 of 4 for `p`) | it needs both keys within milliseconds, sent by a script here; the list itself stays whole |
| The picker gets slow with a file of very many contexts: 10 ms for a key with 1,000, about 70 ms with 10,000, up to half a second with 80,000 | no real file is like that; `Esc` and `D` still work |
| A list that goes well does not start the count of decision 028 anew, so 5 short gaps within 10 minutes each can ask for `r` | only for a login that is over at once; with a new count a server that lists but never watches would run the program without an end |
| No row says `current` when the connected file or context is gone | the header still names it, and `D` still refuses the file |

## Not confirmed

| Finding | Why not |
|---|---|
| A refused login of a list on Analysis stays as a notice on the other tabs | `go_to` (`src/app.rs`) empties the lists when the tab is left; `leaving_the_analysis_tab_puts_the_reports_back_to_loading` holds it |

## The three questions of the closure

| Question | Answer |
|---|---|
| Can an added file open a context by itself? | No. Only at the start without an own kubeconfig, as decision 026 says |
| Can a path or a name leave its quotes? | No, not in the `$` line, a copied command, the audit log or a notice |
| Can a read hang the event loop? | No. The reads are on threads of their own, with 2 s and now a real limit of 4 MiB |

A file that is swapped between the look and kube's read is still read without the limit. `docs/todo.md` gives as the reason that only the user can write the file; that is not so for a file in a directory of somebody else. Closing it means that k8rs reads the file itself and does kube's work on relative paths.

## Kinds of fixes that came back in this phase

Proposals only; the user decides.

| Kind | Times | Proposal |
|---|---|---|
| a name from the API that reads as another one, or a cut without a mark | about 20 | a type for a raw API name, whose only ways to the screen write hidden characters out and mark a cut |
| the login program runs again by itself | 7 | none: the gate and the count of decision 028 are now the one place |
| a file read without a limit of time or size | 2, and the swap above | one function that opens a file once and reads it with both limits, used for every file k8rs is given |
