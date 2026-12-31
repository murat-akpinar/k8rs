# 2026-12-31: describe gives no red mark to a normal state

[Back to the index](README.md)

Finding 3 of [`docs/last-control-2.md`](../last-control-2.md).

Describe marked a condition by its type and status only, so a state that somebody chose, or that is a normal part of the work, had a red `×`. Now such a state has the neutral `·`, its status and its message. The finding names the first and the fourth row below; the others are the same mistake.

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 80×24 and 120×36, in the namespace `k8rs-calm` that was deleted by name afterwards. The new marks were captured there; the old ones come from the tests before the fix.

| Object | Condition | Before | After |
|---|---|---|---|
| a paused Deployment, `2/2` ready | `Progressing=Unknown`, `DeploymentPaused` | `×` | `· Progressing  Unknown · Deployment is paused` |
| a pod that completed | `Ready`, `ContainersReady`, `PodReadyToStartContainers` are `False` | `×` | `· Ready  False · PodCompleted`, the others alike |
| an HPA whose target is scaled to zero | `ScalingActive=False`, `ScalingDisabled` | `×` (not captured) | `· ScalingActive  False · scaling is disabled since …` |
| an HPA at its minimum | `ScalingLimited=True`, `TooFewReplicas` | by test only | by test only: the cluster has no metrics |
| an HPA that scales in steps | `ScalingLimited=True`, `ScaleUpLimit` or `ScaleDownLimit` | by test only | by test only |

The reasons were read in the source of Kubernetes v1.37.0 (`horizontal.go`, `deployment/sync.go`). An HPA at its maximum (`TooManyReplicas`), any other reason, and a pod that failed keep the `×`.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_paused_deployment_has_no_bad_mark` | paused and resumed are `·`; another reason and a rollout past its deadline stay `×` | failed: `× Progressing  Deployment is paused` | passed |
| `an_hpa_at_rest_has_no_bad_mark` | minimum, steps and target at zero are `·`; the maximum and missing metrics stay `×` | failed: `× ScalingLimited  as it is` | passed |
| `a_pod_that_completed_has_no_bad_mark` | what is not ready any more is `·`; `DisruptionTarget` and a failed pod stay `×` | failed: `× Ready  PodCompleted` | passed |
