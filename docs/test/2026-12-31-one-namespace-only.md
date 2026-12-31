# 2026-12-31: a user of one namespace is not told more than is true

[Back to the index](README.md)

Findings 5 and 12 of [`docs/last-control-2.md`](../last-control-2.md).

## Tried in the running app

On `kind-k8rs` (v1.37.0): a ServiceAccount with only a RoleBinding to `view` in an own namespace `k8rs-onens`, deleted afterwards, and a Deployment of 2. The same at 80×24 and 120×36.

| Step | Seen |
|---|---|
| Overview | `Namespaces    you may not list namespaces`; at 80 columns `you may not list them` |
| Pods, `n`, `all namespaces` | title `Pods · namespace k8rs-onens · 2`, `$ kubectl get pods -n k8rs-onens`, header `scope: ns k8rs-onens` |
| The other tabs after it | the header keeps `scope: ns k8rs-onens` |
| Resources, `n`, `all namespaces` | title `Deployments · deploy · namespace k8rs-onens · 1`, `$ kubectl get deployments -n k8rs-onens` |

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `all_namespaces_of_a_namespace_user_stays_the_one_namespace` | header, title and `$` line on Pods and Resources, header on Overview | failed: `Pods · all namespaces · 1` | passed |
| `the_overview_says_why_the_namespaces_are_not_counted` | a 403 and another failure, both sizes | failed: `unknown: list namespac…` | passed |
| `overview_shows_unknowns_and_errors_inside_their_blocks` | expects `could not be read`, before `unknown: list namespa…` | changed on purpose | passed |
| `a_user_of_one_namespace_gets_its_pods_and_no_nodes` | the 403 of the namespaces is known as one, before only that there was an error | made stricter | passed |
