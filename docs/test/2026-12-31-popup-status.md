# 2026-12-31: the popup of a pod keeps its status at 80×24

[Back to the index](README.md)

Finding 9 of [`docs/last-control-2.md`](../last-control-2.md).

The popup in Problems had only the rows under the notes, and a popup without room gave up its status before Where and Owner. It may cover the notes now, and gives up Where and Owner first.

## Tried in the running app

On `kind-k8rs` (v1.37.0), with the limited user of `scripts/cluster.sh` and a user with only a RoleBinding to `view` in an own namespace `k8rs-popup`, deleted afterwards.

| User, size | Popup | Before | After |
|---|---|---|---|
| limited, 80×24 | Problems, `demo/api`, three notes | no Status, no "What it means", two `…` rows | both, and the container |
| limited, 80×24 | Pods, `demo/api` | Status and "What it means" were there | the same |
| one namespace, 80×24 | Problems, a pod of a Deployment, one note | Status, then two `…` rows | Status, "What it means" and the container |
| one namespace, 80×24 | Pods, the same pod with two crashing containers, under the 403 block | the meaning of the first container, then two `…` rows | the meaning of both, one `…` row |
| limited, 120×36 | Problems, `demo/api` | not captured | nothing cut, below the notes and the first row |

The loss on Pods that the finding names could not be seen again: the popup already covered the 403 block.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `the_popup_of_a_problem_keeps_its_status_and_meaning_under_three_notes` | Status, "What it means" and its first row, the next step and the keys at 80×24; without notes the first row of the table stays visible | failed: `…` below Status | passed |
| `a_popup_text_that_is_too_long_is_cut_with_a_mark_and_keeps_its_end` | the order in which rows go; changed on purpose: one `…` row where there were two, and Where and Owner are a part of their own that goes before the meaning | failed: `"t2", "…", "…"` | passed |
| the same, from the code review | with still less room the next step stays whole | failed: `"t2", "…", "e1"` | passed |
