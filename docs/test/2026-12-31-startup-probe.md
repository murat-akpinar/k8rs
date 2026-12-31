# 2026-12-31: a failing startup probe is called by its name

[Back to the index](README.md)

Every probe failure was told as "liveness/readiness probe failing", a startup probe too. Now the row names the kind of the probe that the kubelet's message starts with. When more than one kind failed, all are named, because the count is that of all.

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 80×24 and 120×36, in the namespace `k8rs-probe` that was deleted by name afterwards.

| Pod | Problems |
|---|---|
| `slow`, a startup probe on a port nobody listens on | `◷ Unhealthy · startup probe failing (25x); Startup probe failed: dial tcp …` |
| `lab/unhealthy`, a liveness probe | `◷ Unhealthy · liveness probe failing (426x); Liveness probe failed: dial tcp …` |

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_failing_probe_is_called_by_its_name` | startup, readiness in an unknown state, two kinds at once, a combined event (found by the review), other words | failed: "liveness/readiness" | passed |
| `probe_events_of_one_pod_become_one_warning_with_the_summed_count` | expects "liveness probe failing (13x); …" now; it was "liveness/readiness probe failing (13x); …" | failed with the new text | passed |
