# 2027-01-01: every tab for users with different rights

[Back to the index](README.md)

A test helper, no change of behaviour. It goes with real keys through every tab, report and kind of Resources, at 80×24 and 120×36, and checks rules that hold in every view. The first state comes from the real load against a stub API server that refuses what the user may not list.

## Users

| User | May list |
|---|---|
| everything | every list k8rs reads |
| `view` everywhere | what the ClusterRole `view` has on `kind-k8rs` (v1.37.0), compared with `kubectl describe clusterrole view`: no nodes, RBAC, CSRs or Gateway API |
| `view` in one namespace | the same, only in `lab` |
| the same, and Deployments everywhere | |
| only pods and nodes | every other list is refused |
| nothing | the first load ends in its block |

Each of the first five goes through all views four times: as it starts, after `all namespaces` on Pods, after `all namespaces` on Resources, and after `lab` on Resources.

## The old faults put back

Each in a copy of the source of its own, never in the working tree. Without them all 6 tests pass.

| Fault | What was put back | First thing the test says |
|---|---|---|
| f1c699a | `all namespaces` on Resources gives the one namespace | both users of one namespace, Resources: "the header names the namespace only when the view is limited to it" |
| cbb6d3a | `all namespaces` on Pods clears the namespace | the same users and rule, on Resources after the pick on Pods |
| db70fd6 | a 403 on the nodes ends the load | the three users without nodes: "the load ended"; the one without pods gets the wrong block |
| 5c87848 | a 403 in the namespace of the context is told as one on the whole cluster | the user without pods: the block is `You may not read this cluster` |
| af980f3 | the check of a refused kind without `--context` | "each check asks this cluster" |

The rules found no fault in the screens of today.

## Not covered

A refused shell or port-forward (da7d525): they are dialogs, with tests of their own, see [missing-create](2026-12-31-missing-create.md).
