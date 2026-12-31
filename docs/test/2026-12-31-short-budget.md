# 2026-12-31: the drain plan warns when a budget has room for fewer pods than leave

[Back to the index](README.md)

The question before a drain warned only of a budget that allows no eviction at all. With one that allows one eviction and two of its pods on the node, the drain could stop at the second pod without a word before. Now the question says how many the budget allows and how many of its pods are there.

A pod that is not ready is not counted when the API server would let it go without counting it (`AlwaysAllow`, or enough healthy pods).

## Tried

The question is drawn by a test at 80×24. A live drain past such a budget needs a cluster with two nodes that take pods; `kind-k8rs` has one, and its node cannot be drained, because pods without a controller run on it.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_budget_with_room_for_fewer_pods_than_leave_is_a_warning` | one and two evictions allowed; enough room; pods that are not ready, both policies; two such budgets; one of them full | failed: no warning | passed |
| `a_drain_past_a_budget_with_too_little_room_is_drawn_as_in_the_mockup` | the whole dialog at 80×24 | failed: no such row | passed |
| `a_drain_with_every_warning_shows_its_end_and_the_typed_name_at_80x24` | every warning at once, with long names (found by the review) | failed: the dry-run and the typed name were cut off | passed |
