# 2026-12-31: `r` on a failed first load reads the kubeconfig again

[Back to the index](README.md)

After a first load that failed, `r` asked again with the connection it had, so a corrected kubeconfig counted only after a new start. Now `r` starts the context anew, as after a refused login. The retry every 30 s does not.

## Tried in the running app

On `kind-k8rs`, with a kubeconfig of its own for the user `limited`, at 80×24 and 120×36.

| Step | Screen |
|---|---|
| start with port 1 in the file | `Can't reach the API server`, `× unreachable` |
| correct the port, press `r` | `● connected`, the Overview of the cluster |

## Tests

| Test | Where | Checks | Before | After |
|---|---|---|---|---|
| `r_on_a_failed_first_load_reads_the_kubeconfig_again_and_the_timer_does_not` | `src/main.rs` | unreachable, 403, 404 and no login: `r` connects anew and ends unlocked writes; the timer only loads | failed: no new connection | passed |
