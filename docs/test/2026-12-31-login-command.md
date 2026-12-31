# 2026-12-31: The command under `Login needed` cannot run a name when it is pasted

[Back to the index](README.md)

`Login needed. Run "kubectl …" in another terminal, then press r.` was wrapped as prose, with the command in double quotes. A context name from somebody else could run when the text was pasted: a long one with `'` when a row ended inside its escape, and even a short `$(…)`, because a shell expands it inside `"…"`. Now the command has rows of its own, without quotes around it, made by the function that makes the rows of `Check it yourself`.

## Tried in the running app

On `kind-k8rs`, at 80x24 and 120x36, with a login program that stops giving a login, and two contexts called `$(touch pwned)` and `team-ccc…';touch pwned;'`.

| Step | Result |
|---|---|
| the login runs out, then Resources is opened | the sentence and the command above the body, the long name cut with `…` at 80x24 |
| these rows pasted into sh, bash, zsh and fish, with the sentence and without | nothing ran |
| a switch to the context with the long name | the block `The login program gave no login` with the same sentence, its command cut with `…` |

A command that goes on in a second row, and one of an added file, were drawn by tests only.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `the_notice_of_a_lost_login_never_runs_a_name_at_80x24`, `…_at_120x36` | the rows of the screen pasted into `sh`, all of them and the command alone; names and paths of every length up to 30 more than the width, six endings | failed: `$(pwned)` ran | passed |
| `the_block_of_a_login_that_failed_never_runs_a_name` | the same for the block | not run alone before the fix | passed |
| `a_command_that_goes_on_in_the_next_row_never_runs_a_name` | now also the ending `$(pwned)`, and sees what runs inside `$(…)` | passed | passed |

Four older tests expected the old sentence and now expect the new one.
