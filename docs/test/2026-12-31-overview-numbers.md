# 2026-12-31: the numbers of the Overview follow the cluster

[Back to the index](README.md)

"Pods by phase" and "Namespaces" kept the numbers of the start. Now the pods are counted from the watched list, and the namespaces are read again together with the version of the API server. The ready nodes already followed their list; a test holds that now.

## Tried in the running app

On `kind-k8rs`, at 80×24 and 120×36 at the same time, with a Deployment in a namespace of its own.

| Step | `kubectl get pods -A` | Overview | `kubectl get ns` | Namespaces |
|---|---|---|---|---|
| start, 1 replica | 35 | 35 | 9 | 9 |
| scaled to 5, no key pressed | 39 | 39 | 9 | 9 |
| a second namespace, then Analysis and back | 39 | 39 | 10 | 10 |
| scaled to 1, no key pressed | 35 | 35 | 10 | 10 |

At the end the title of the Pods tab said 35 too. Both namespaces were deleted by name.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `the_pod_groups_of_the_overview_follow_the_watched_pods` | the groups of the load stand until the first list; then added, deleted and no pods | failed: 1 pod instead of 3 | passed |
| `a_second_namespace_read_gives_the_names_or_nothing` | the names, sorted; nothing on a 403 | failed: nothing was read | passed |
| `namespaces_read_again_are_counted_unless_their_context_was_left` | the new names, also after a denied first read; an answer of the context that was left | failed: still none | passed |
| `the_overview_counts_a_node_that_stops_being_ready` | `1/1` becomes `0/1` | passed already | passed |
