# 2026-12-31: a crash of an init container is told as one

[Back to the index](README.md)

Problems told a crash of an init container like one of the app: `CrashLoopBackOff · it crashed (exit code 1)`. Now the status is the word of kubectl, and the sentence says that the app waits.

## Tried in the running app

On `kind-k8rs` (v1.37.0), with `lab/init-crash`, at 80×24 and 120×36. `kubectl get pod` said `Init:CrashLoopBackOff`.

| Where | k8rs |
|---|---|
| Overview (120×36) and Problems | `× lab/init-crash/init  Init:CrashLoopBackOff · init container init crashed (exit code 1); the app has not started` |
| popup of the pod, "What it means" | `Init container init crashed (exit code 1); the app has not started`, on one line at both sizes |
| describe, "What it means" | the same |

Only by test: the other states below. `lab` has no pod in them.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_finding_of_an_init_container_has_the_status_of_kubectl_and_says_the_app_waits` | crash loop, an end without a reason, a command that was not found (found by the code review), many restarts, a missing ConfigMap; a crash after the app started keeps its text | failed: `CrashLoopBackOff` | passed |
| `the_popup_names_a_crashed_init_container_once` | no `init: ` before the sentence | failed: `init: It crashed (exit code 1)` | passed |
| `init_container_is_named_and_the_waiting_app_container_is_not_reported` | expectation changed on purpose: `it crashed (exit code 1)` is now `init container init crashed (exit code 1); the app has not started` | failed | passed |
