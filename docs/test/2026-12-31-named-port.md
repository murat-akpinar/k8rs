# 2026-12-31: a Service whose named port no pod has is not marked as good

[Back to the index](README.md)

A Service with `targetPort: web` over ready pods without a port of that name had `✓`, although Kubernetes gives it no port to send traffic to. Now it is `×` and says so; `◷` when another port of it works.

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 80×24 and 120×36, in the namespace `k8rs-svc` that was deleted by name afterwards. One ready pod with one port, named `http`.

| Service | Its EndpointSlice | k8rs |
|---|---|---|
| `bad`, `targetPort: web` | no ports | `×` 1 ready pod matches, but it has no TCP port named web. |
| `half`, `http` and `metrics` | only the port of `http` | `◷` 1 ready pod matches, but it has no TCP port named metrics. |
| `good`, `targetPort: http` | port 80 | `✓` 1 ready pod answers for it. |

A headless Service was tried in `k8rs-headless`: with the same wrong name its DNS name gave the address of the pod and the pod answered, while the normal Service did not answer. So a headless one keeps `✓`.

Limit: when only some of the ready pods have the port, for example during a rollout, the Service is not marked.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_service_whose_named_port_no_pod_has_is_not_good` | one and more pods, more names, a second port that works, the protocol, a sidecar and an init container, a pod with more ports than are looked at (found by the review), no pod | failed: `✓` | passed |
| `slim_keeps_the_first_tcp_port_and_those_with_a_name` | was `slim_keeps_the_number_of_the_first_tcp_port_and_nothing_else_of_it` and expected only the number; the names are needed now, the host port still goes | changed on purpose | passed |
| `only_a_pod_that_gets_traffic_gives_a_service_its_named_port` | found by the review: a pod that is not ready does not give the port, not being ready is said first, `publishNotReadyAddresses`, a headless Service | failed | passed |
