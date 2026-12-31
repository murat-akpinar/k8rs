# 2026-12-31: a container that could not be started is not told as one that ended

[Back to the index](README.md)

A container whose program does not exist was told as "it exited with code 128", with `kubectl logs --previous` as the next step, although it never ran and has no log. Now Problems, the popups and describe say that it could not be started and why, and point to `kubectl describe pod`.

## Tried in the running app

On `kind-k8rs` (v1.37.0, containerd), at 80×24 and 120×36, in the namespace `k8rs-start` that was deleted by name afterwards. Each pod has `command: ["/nope"]`.

| Pod | How it was made | Problems |
|---|---|---|
| `nope` | restarts, in `CrashLoopBackOff` | `× CrashLoopBackOff · it could not be started; kubelet says: …` |
| `nope`, while it is tried again | the same pod, in `RunContainerError` | `× RunContainerError · it cannot start (RunContainerError); kubelet says: …` |
| `nope-init` | an init container | `× nope-init/setup CrashLoopBackOff · it could not be started; …` |
| `nope-once` | `restartPolicy: Never` | `× StartError · it could not be started; …` |
| `pair` | a second container that restarted once and runs | seen in the popup of the Pods tab: `kubectl describe pod`, not `logs --previous` |

`kubectl logs nope --previous` prints nothing. With the first fix the popup at 80×24 was filled by the runtime's own words and did not reach `no such file or directory`; so what runc writes before the cause is left out.

`ContainerCannotRun`, the reason of other runtimes, was not tried live.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_container_that_could_not_be_started_is_not_told_as_one_that_ended` | sentence, status and command, looping and not; no message; another message; control characters and length | failed: "it exited with code 128" | passed |
| `a_container_that_is_tried_again_and_does_not_start_names_the_cause_first` | the same cause in `RunContainerError` | failed: the runtime's words first | passed |
| `a_container_that_could_not_be_started_ran_for_no_time_at_all` | describe has no "ran" | failed: "ran 57y" | passed |
| `a_container_that_never_started_has_no_previous_log_to_show` | the command in the popup of the Pods tab | failed: `logs --previous` | passed |
| `a_container_that_cannot_start_goes_before_one_that_restarted_once` | the same with a second container that restarted once; a container that started in the end | failed: `logs --all-containers --previous` | passed |
