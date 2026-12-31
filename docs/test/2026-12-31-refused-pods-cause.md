# 2026-12-31: a row about refused pods says the cause, and nothing about a pod that does not exist

[Back to the index](README.md)

Findings 8, 10 and 11 of [`docs/last-control-2.md`](../last-control-2.md).

## Tried in the running app

On `kind-k8rs` (v1.37.0), in an own namespace `k8rs-refused`, deleted afterwards: a Deployment of 3 with a quota of one pod, and one whose service account does not exist. The same at 80×24 and 120×36.

| Step | Seen |
|---|---|
| Problems, both rows | the cause (`exceeded quota: …`) follows `cannot create its pods: `, without `(combined from similar events)` and without the name of a pod; at 80 columns the cause is in the popup |
| The key line on such a row, and `?` | no `l`, `d` or `y` |
| Resources, the Deployment without a pod | `× No pod is running or starting; 1 is wanted.` |

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_combined_event_says_the_cause` | an event with the lead of combined events | failed | passed |
| `a_workload_whose_pods_are_refused_has_a_row` | expects the sentence without `pods "…" is forbidden: ` | changed on purpose, failed | passed |
| `a_failing_probe_is_called_by_its_name` | the lead is left out of the message of a probe too | extended, failed | passed |
| `each_message_of_kubernetes_names_its_volume` | and of a volume | extended, failed | passed |
| `a_problem_names_only_the_read_keys_that_work_on_it` | key line and help on a pod, a node, a Job, an HPA and a ReplicaSet | failed | passed |
| `a_workload_without_a_pod_does_not_speak_of_one` | a Deployment and a StatefulSet with `replicas` 0 or left out | failed | passed |
