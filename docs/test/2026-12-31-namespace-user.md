# 2026-12-31: a user of one namespace can start k8rs

[Back to the index](README.md)

A user with only a RoleBinding may not list nodes, and that 403 ended the whole load. Now only the nodes are missing, and each place that needs them says so. Warning events are read in the namespace of the pods.

## Tried in the running app

On `kind-k8rs`: a ServiceAccount `viewer` with a RoleBinding to `view` in a namespace of its own, and three pods (healthy, crashing, failing readiness probe). Both sizes, 80×24 and 120×36.

| Tab | Result |
|---|---|
| Overview | 3 pods, `you may not list nodes`, header `● connected` |
| Nodes | `You may not list nodes in the whole cluster`, the missing permission and how to check it |
| Nodes, `r` | after the user got a ClusterRole for nodes: `1/1 ready`, also on the Overview, without a restart |
| Pods | the same three pods as `kubectl get pods` |
| Problems | the crashing pod, the failing probe (known only from events), and a note about the nodes |

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_user_of_one_namespace_gets_its_pods_and_no_nodes` | the load with 403 on nodes, pods and namespaces | failed: the load ended | passed |
| `every_watch_but_the_nodes_stays_in_the_fallback_namespace` | the address of each watch | failed: events of all namespaces | passed |
| `the_overview_of_a_namespace_user_says_that_nodes_are_not_allowed` | the text, the `$` line, and that it goes when nodes arrive | failed: `0/0` | passed |
| `the_nodes_tab_says_which_right_is_missing` | the block, and a long server text in one row | failed: `This cluster has no nodes.` | passed |
| `problems_of_a_namespace_user_has_a_note_for_the_nodes_and_no_stale_notice` | the note, no `rows may be stale` | failed: the stale notice | passed |
| `r_on_the_denied_nodes_reads_them_again_once` | `r` starts the watches again, once, and only when nodes are denied | failed: nothing was asked | passed |
| `probe_events_of_one_pod_become_one_warning_with_the_summed_count` | the command of a probe row names the namespace of the pod; expected `-A` before | failed: `-A` | passed |

The last two, and `/` on the denied tab, came from the code review. `kubectl cluster-info` ends with 1 for this user, so the `$` line of the Overview begins with `kubectl version`.
