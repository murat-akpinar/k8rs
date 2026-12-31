# 2026-12-31: the block for a context that is gone keeps its lines

[Back to the index](README.md)

The message was drawn as one run of text and cut at 400 characters, so with many contexts the command at its end was lost. Now each line is cleaned and cut on its own, and the command is never cut. When the block is higher than the screen, the longest line above the command is shortened with `…`.

## Tried in the running app

`kind-k8rs` open, an added file with the context `prod`. `prod` was deleted from the file while the context picker was open, then picked. 80×24 and 120×36.

| The file still has | Result at both sizes |
|---|---|
| `dev`, `test` | the lines of `docs/screens.md`; long paths go on in the next row |
| 60 contexts with names of about 60 characters | the list ends in `…`, `Check yourself` and `Retrying every 30 s` are there |

## Tests

All in `src/main.rs`, each at both sizes.

| Test | Checks | Before | After |
|---|---|---|---|
| `the_block_of_a_context_that_is_gone_keeps_its_lines` | the whole block, row by row | failed: `… izmir.yaml  Contexts` in one row | passed |
| `the_command_is_there_with_60_contexts_and_long_names` | short names and names of about 60 characters | failed: the text ended in the list; the long names failed again with the first version of the fix, at 80×24 | passed |
| `a_line_break_in_a_context_name_makes_no_line` | a line break and an escape character in the names | failed: all in one run | passed |
| `a_long_context_name_cannot_wrap_into_a_line_of_the_block` | a name that ends in `Check yourself:  curl …` after a row full of letters | failed: a second `Check yourself` row (security review of the first version) | passed |
| `the_command_of_a_file_with_a_long_path_is_whole` | paths of 240, 345 and 400 characters | failed: the end of the command was cut (code review) | passed |
| `an_error_that_starts_with_many_blanks_can_be_read` | an error text after 80 blanks | failed: only `…` in each row (code review; not so before this change) | passed |
