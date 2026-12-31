# 2026-12-31: `l` opens the log of the app that crashes, not of its running sidecar

[Back to the index](README.md)

A native sidecar is an init container with `restartPolicy: Always`: it never ends. While the app waited in `CrashLoopBackOff`, `l` took the sidecar for an init container that the pod still waits for, and opened its log. Now a sidecar that has started counts as done.

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 80×24 and 120×36, in the namespace `k8rs-sidecar` that was deleted by name afterwards. The old and the new k8rs ran side by side, so both saw the pods in the same state.

| Pod | State | `l` before | `l` after |
|---|---|---|---|
| `crash`: `proxy` runs, `app` ends with 1 | `1/2 CrashLoopBackOff` | `container proxy`, `● following` | `container app`, `○ ended`, the line of the crash |
| `slow-proxy`: the startup probe of `proxy` never passes | `0/2 Init:0/1` | `container proxy` | `container proxy` |

Between the crash and the back-off the pod is `Error` for a while; there the log of `app` was opened before the change too.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_sidecar_that_has_started_is_not_the_default` | the app in `CrashLoopBackOff` and in `ImagePullBackOff`; an init container after the sidecar that fails or runs; a sidecar that has not started or crashes | failed: `proxy`, not `app` | passed |
