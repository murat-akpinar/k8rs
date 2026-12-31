# 2026-12-31: the question before a file is added is read to its end

[Back to the index](README.md)

Of a longer list of login programs and token files only the first names were shown, then `+2 more`. Now all are named. A question that is higher than the window scrolls, and the file is added only once every row was on the screen (decision 029).

## Tried in the running app

k8rs with a kubeconfig whose server does not answer; no cluster is needed. The added file names 4 token files and 7 programs.

| Size | Step | Result |
|---|---|---|
| 80×24 | the question opens | the warning at the end is not in sight, the border says `j/k read to the end` |
| 80×24 | `Enter` after 3 s | nothing is added, `kubeconfigs` is not there |
| 80×24 | `j` six times, 1.3 s, `Enter` | the end is in sight, `⏎ add it` is offered, the file is added |
| 80×24 | made 70×40 (too narrow) and 80×24 again before the end | still `j/k read to the end` |
| 80×24 | read to the end, `Enter`, and the directory of the list cannot be written | the box shows the path and the reason, not scrolled |
| 120×36 | the question opens | all of it fits, no `j/k`; `Enter` adds the file |

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `every_login_of_a_long_question_can_be_brought_on_the_screen` | 7 programs and 4 files, both sizes, and back up | failed: `program-4` to `program-7`, `file-3` and `file-4` were never shown | passed |
| `enter_before_the_end_of_a_long_question_adds_nothing` | `Enter` after 5 s on each step before the end, and at the end before 1 s | failed: `add it` was offered at once | passed |
| `keys_between_two_draws_skip_no_row` | 50 × `j` between two draws | failed: names were skipped | passed |
| `what_a_notice_or_a_small_window_takes_away_was_not_read` | a window that is too small, a notice above the box | failed: `add it` was offered | passed |
| `a_larger_window_shows_the_rows_above_again` | 80×24 at its end, then 120×36 | failed: names were missing | passed |
| `a_window_that_shrinks_as_it_is_drawn_does_not_count_the_rows_it_lost` | 120×36 when k8rs asks for the size, 80×24 when it is drawn | failed: the lost rows counted as read (code review and security review of the first version) | passed |
| `after_a_long_question_the_box_shows_the_path_and_why_it_was_not_saved` | the box after the question was scrolled and the list could not be written | failed: the path was scrolled away (code review of the first version) | passed |
| `a_second_question_in_the_same_box_is_read_from_its_start` | the list could not be written, and the file is looked at again | written with the change; fails when the reset is taken out | passed |
