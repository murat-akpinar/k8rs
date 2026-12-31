# 2026-12-31: tests that failed on a busy computer

[Back to the index](README.md)

Five tests failed now and then while other work ran beside them. k8rs itself is not changed.

| Test | Cause | Now |
|---|---|---|
| `an_interrupt_for_the_editor_does_not_end_a_login` | its login program sleeps and runs up to nine times: 3.4 s of a limit of 5 s | this wait may take 20 s; so may the one in `a_tab_opened_before_a_login_is_refused_…`, whose program sleeps too |
| `a_budget_that_cannot_be_read_any_more_is_not_called_full` | at most 350 ms for a whole drain, to tell it from a wait of 400 ms | the wait would take 60 s and the limit is 20 s; the reads after the refusal are counted too |
| `a_stop_ends_the_wait_for_a_budget_at_once` | the same | the same, and the stop must also end the pause between two reads |
| `the_time_to_match_grows_with_the_line_only` | the run on the long text takes longer than one turn on a shared core, so all of its runs were interrupted and the short ones were not | `assert_linear` runs the short text 16 times, so both take as long |
| `a_very_long_budget_name_that_reads_like_the_sentence_is_read_at_once` | at most 1 s; found here | `assert_linear`, as for the other texts |

Two more tests of the drain (`a_pod_waits_for_room_…`, `a_budget_whose_new_pod_is_not_made_yet_…`) have the wait of 60 s too: they end by a count, not by time.

## Under load

24 busy loops on 12 cores, the tests in loops beside each other for 45 s.

| Tests | Failed before | Failed after |
|---|---|---|
| all tests of `evict` | 13 of 21 | 0 of 19 |
| the time to match | 33 of 237 | 0 of 158 |
| the very long budget name | 3 of 80 | 0 of 35 |
| the interrupt during a login, three at a time | 0 of 28 | 0 of 27 |

The failure of the login test was not seen again, before or after; its cause is taken from the time it needs. More rounds in `assert_linear` (100 for 10) were tried first and were not enough: 2 of 187 failed.

## Without the load

All four suites side by side, three times: 2174, 62, 4 and 3 passed each time, clippy and the format check beside the first.

## They still find the mistake

Each mistake was put into the code for one run and taken out again.

| Mistake | Test | Result |
|---|---|---|
| a stop does not end the pause | `a_stop_ends_the_wait_…` | failed: `Stop` |
| a 403 on the budgets is read again | `a_budget_that_cannot_be_read_…` | failed: `at once` |
| the search reads the rest of the line at each letter | `the_time_to_match_…` | failed: `1.341053ms grew to 335.5017ms` |
| the name of the budget is read again at each space | `a_very_long_budget_name_…` | failed: `8.227561ms grew to 2.173231879s` |
