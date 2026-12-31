# 2026-12-31: the closure of Phase 10

[Back to the index](README.md)

## Screens compared with the mockups

On `kind-k8rs`, with a namespace of its own that was deleted by name afterwards. Every write dialog was left with `Esc`; only dry-runs were sent.

| Screen | Size | Result |
|---|---|---|
| Overview, Nodes, Pods, Problems, as admin | both | as drawn |
| the same as a user with only `view` in one namespace | both | as drawn |
| the same user, a context without a namespace | both | the block with `kubectl config set-context`, as drawn |
| Problems: `FailedCreate`, `OutOfcpu`, a deadline, a program that does not exist, a startup probe, an init container that crashes | both | as drawn |
| popup of a pod, over Pods and over Problems | both | the status stays at 80×24 |
| log of an app that crashes beside a sidecar | 120×36 | opens the log of the app |
| describe: an event below its row | both | as drawn |
| describe: a condition of an unknown type | 120×36 | neutral mark |
| describe: a paused Deployment | 80×24 | neutral mark |
| Service with a named port that no pod has | both | `×` and its sentence |
| NetworkPolicy, Waste | 120×36 | as drawn |
| scale with an HPA, restart of a DaemonSet, a refused drain | 80×24 | as drawn |
| a refused port-forward | 80×24 | names the missing right |
| `Login needed`, a context name of 101 characters | both | the command in rows, the name inside its quotes |

## Found on the way and fixed

| What | Test | Before | After |
|---|---|---|---|
| A user who may list a kind everywhere but not the pods got only one namespace for `all namespaces` on Resources | `all_namespaces_on_resources_asks_for_all_also_when_the_pods_were_denied` (`src/ui.rs`) | failed: asked for `shop` | passed |
| A rejected pod kept its row after its replacement ran, when the clock of its node was ahead | `a_failed_pod_whose_replacement_runs_gets_no_row` (`src/rules.rs`), a new case | failed: 1 row | passed |
| After `r` a late failure of a watch from before `r` could close the login again: `Login needed` came back, and `r` had to be pressed once more. Seen once, in a test that failed: `a_server_that_is_busy_ends_the_runs_of_a_login_that_is_over_at_once` | `a_new_login_waits_for_the_last_message_of_the_old_watches` (`src/main.rs`) | failed: opened before the old watch ended | passed |

The cause of the third was made visible with a copy of k8rs in which that failure is sent 2.5 s late: 3 of 16 runs of the two login tests failed before the fix, 0 of 24 after it. Without the delay 46 runs in a row passed, so it is rare. Not covered: a login program that is still running when `r` is pressed and fails after it.

`all_namespaces_of_a_namespace_user_stays_the_one_namespace` expected the one namespace on Resources too; now it checks that a pick there does not change Pods or the header of the other tabs.

The first one live, at both sizes, as a user with `view` in one namespace and `list, watch` on Deployments everywhere: Resources lists the 4 Deployments of all namespaces, Pods and Overview keep `scope: ns …`, and ConfigMaps say which right is missing. The second one was not tried live: the only node here has the clock of the API server.

## Checks

| Check | Result |
|---|---|
| tests | 2176 + 62 + 4 + 3 passed, 2 ignored (they need a cluster) |
| line coverage, before the three fixes | 98.70 %, lowest file `src/tty.rs` 91.43 % |
| format, clippy, `cargo deny check` | exit 0 |

`cargo llvm-cov` finds no LLVM tools by itself on this computer. The command: `LLVM_COV=/usr/bin/llvm-cov LLVM_PROFDATA=/usr/bin/llvm-profdata cargo llvm-cov --locked --all-targets --summary-only`.

## Not tried again

| What | Why |
|---|---|
| a drain that waits for a budget | needs two nodes; tried live in [drain-budget](2026-12-31-drain-budget.md), and since then only tests of `src/evict.rs` changed, and the words of a refused right in `src/ops.rs` |
| a refused shell after `Enter` | tried live in [missing-create](2026-12-31-missing-create.md) |
| a `Check it yourself` line of an added file | tried live in [check-this-cluster](2026-12-31-check-this-cluster.md) |
