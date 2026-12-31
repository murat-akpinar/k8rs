# 2026-12-31: a warning event is shown whole in describe

[Back to the index](README.md)

The table of events in describe cut every message at the edge, also the one that says why something fails. Now the message of a Warning whose row does not fit in 76 columns goes on below the row, over the full width. The store keeps the first line of a message, up to 400 characters, so that is what "whole" means here. Other events are cut as before.

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 80×24 and 120×36, read only: `demo/api` and `lab/crash`. The `BackOff` message with the uid of the pod is whole, `G` reaches the last line, and `/back` marks the right line.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `only_a_long_warning_goes_below_its_row` | a long Normal, a long and a short Warning, the colour, as many lines as `line_count` says | failed | passed |
| `time_alone_does_not_change_the_lines_of_the_events` | found by the review: the width of the ages decided, so a row could go from one line to two by itself | failed | passed |
| `a_warning_that_does_not_fit_its_row_goes_on_below_it` | was `an_event_is_one_text_with_its_whole_message`: all 300 characters are there, no line is wider than 76 | changed on purpose | passed |
| `a_describe_search_goes_through_its_matches_and_each_esc_undoes_one_step` | its events have a short message now: a long one repeats the word that is searched on a line of its own | setup changed | passed |
