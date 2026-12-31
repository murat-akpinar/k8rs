# 2026-12-31: the question before a file is added shows a long name whole

[Back to the index](README.md)

A login program or token file longer than its row kept only its end, so two different programs could read the same. Now a name goes on in the next rows, each marked with `↪`. Only a name longer than any path on Linux is cut, and a row says so.

## Tried in the running app

k8rs with a kubeconfig whose server does not answer; no cluster is needed. The added file names a token file with a long path, two programs with the same last 64 characters, and one of 1010 characters.

| Size | Step | Result |
|---|---|---|
| 80×24 | the question opens | the two programs differ in their first row (`/tmp/x/…`, `/opt/…`), the rest is in rows with `↪` |
| 80×24 | `j` twenty times | the name of 1010 characters is whole to its end; `⏎ add it` is offered and adds the file |
| 120×36 | `j` twenty times | the same; the box scrolls here too because of the long name |

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `two_programs_with_the_same_last_64_characters_can_be_told_apart` | from the file to the screen, both sizes | failed: no row with `/tmp/x/` | passed |
| `a_long_program_path_goes_on_in_marked_rows` | a rest that reads as a name, spaces inside a name, wide characters | failed; its first run also had a mistake in the test helper | passed |
| `a_program_path_that_can_run_hides_no_part_of_itself` | `/tmp/evil` between two runs of `./`, 436 characters, both sizes | failed: it was in the part left out (code review of the first version, which cut at 400) | passed |
| `only_a_name_longer_than_any_path_is_cut_and_says_so` | 24576, 24577 and 100000 characters | failed: 24576 were cut | passed |
| `a_program_of_any_length_is_named_whole` | two programs of over 600 characters | failed: both were the same `…/tmp/evil` | passed |
| `two_token_files_with_one_end_are_two` | two token files that differ only at their start | failed: both were the same `…/token` | passed |
