# Tests

Bookmark page: what is tested, how to run it, how to take a backup before a test and go back to it.

| Go to | For |
|---|---|
| [Test suites](#test-suites) | what each test file covers |
| [How to run](#how-to-run) | the commands |
| [Test cluster](#test-cluster) | kind: start, fill, remove |
| [Backup and restore](#backup-and-restore) | k8rs's own files, one workload, the test cluster |
| [Records](#records) | what was tested for a change, with the results |

## Test suites

Counts of 2027-01-02.

| Suite | Tests | What it covers | Needs |
|---|---|---|---|
| unit tests in `src/` | 2194 | rows, findings, keys, drawing, writes against a fake API server | nothing |
| [`tests/hand_over.rs`](../../tests/hand_over.rs) | 63 | the built k8rs in a real terminal: editor, panics, login programs | `script` (util-linux) |
| [`tests/closed_terminal.rs`](../../tests/closed_terminal.rs) | 4 | k8rs when its stderr is closed | nothing |
| [`tests/start.rs`](../../tests/start.rs) | 3 | start with added kubeconfig files, with `--context`, with a kubeconfig from a pipe | nothing |
| ignored tests in `src/main.rs` | 2 | k8rs against a real cluster; one of them writes | `kind-k8rs`, seeded |

## How to run

| Goal | Command |
|---|---|
| all tests | `cargo test --locked --all-targets` |
| one suite | `cargo test --locked --test hand_over` |
| tests with a word in their name | `cargo test --locked --bin k8rs gate` |
| format | `cargo fmt --all -- --check` |
| lint | `cargo clippy --locked --all-targets -- -D warnings` |

A change is committed only when all tests, the format and the lint pass.

## Test cluster

[`scripts/cluster.sh`](../../scripts/cluster.sh) touches only the context `kind-k8rs`.

| Goal | Command |
|---|---|
| create it | `scripts/cluster.sh up` |
| pods in every state | `scripts/cluster.sh seed` |
| one object of each other kind | `scripts/cluster.sh seed-extra` |
| a user with few rights | `scripts/cluster.sh limited-kubeconfig <path>` |
| the ignored tests (one writes) | `cargo test --locked --bin k8rs -- --ignored` |
| remove it, with all that is in it | `scripts/cluster.sh down` |

## Backup and restore

k8rs has no backup of a cluster. These are the steps for a test, done by hand.

### k8rs's own files

| File | Holds |
|---|---|
| `~/.config/k8rs/theme` | the chosen theme |
| `~/.config/k8rs/marked-contexts` | the protected contexts |
| `~/.config/k8rs/unprotected-contexts` | added contexts whose protection was taken off |
| `~/.config/k8rs/kubeconfigs` | the paths of added kubeconfig files, not the files |
| `~/.local/state/k8rs/audit.log` | one line for each attempt to write |

With `$XDG_CONFIG_HOME` or `$XDG_STATE_HOME` set, they are there instead. A file exists only once k8rs has written it.

**Back up:**

```sh
(umask 077; tar -C "$HOME" -czf "$HOME/k8rs-backup.tar.gz" .config/k8rs .local/state/k8rs)
tar -tzf "$HOME/k8rs-backup.tar.gz"
```

**Restore.** Quit k8rs first. Audit lines written since the backup are lost, and files made since then stay.

```sh
tar -C "$HOME" -xzpf "$HOME/k8rs-backup.tar.gz"
```

### One workload

Back up a Deployment before a write is tried on it. The second line takes out what the server fills in; with it, the restore could be refused.

```sh
umask 077   # the file may hold passwords from environment variables
kubectl --context kind-k8rs -n demo get deployment web -o json \
  | jq 'del(.metadata.resourceVersion, .metadata.uid, .metadata.creationTimestamp, .metadata.generation, .status)' \
  > web-backup.json
```

| Step | Command |
|---|---|
| see what is different now | `kubectl --context kind-k8rs diff -f web-backup.json` |
| go back, also after a delete | `kubectl --context kind-k8rs apply -f web-backup.json` |
| wait until it runs | `kubectl --context kind-k8rs -n demo rollout status deployment web` |

This brings back the settings, not the data on a disk. For only the previous version of a Deployment, `u` in k8rs is shorter.

### The whole test cluster

It holds nothing worth keeping, so it is built anew: `down`, `up`, `seed`, `seed-extra`.

## Records

Newest first. One file for each tested change: what, how, result.

| Date | Change | Record |
|---|---|---|
| 2027-01-01 | A ready Linux binary on the release | [2027-01-01-ready-binary.md](2027-01-01-ready-binary.md) |
| 2026-12-31 | A user of one namespace is not told more than is true | [2026-12-31-one-namespace-only.md](2026-12-31-one-namespace-only.md) |
| 2026-12-31 | A row about refused pods says the cause, and nothing about a pod that does not exist | [2026-12-31-refused-pods-cause.md](2026-12-31-refused-pods-cause.md) |
| 2026-12-31 | `l` opens the log of the app that crashes, not of its running sidecar | [2026-12-31-log-beside-sidecar.md](2026-12-31-log-beside-sidecar.md) |
| 2026-12-31 | The command under `Login needed` cannot run a name when it is pasted | [2026-12-31-login-command.md](2026-12-31-login-command.md) |
| 2026-12-31 | `Check it yourself` asks the cluster on the screen | [2026-12-31-check-this-cluster.md](2026-12-31-check-this-cluster.md) |
| 2026-12-31 | A user of one namespace whose context does not name it is told what helps | [2026-12-31-namespace-not-named.md](2026-12-31-namespace-not-named.md) |
| 2026-12-31 | `r` on a failed first load reads the kubeconfig again | [2026-12-31-r-reads-kubeconfig.md](2026-12-31-r-reads-kubeconfig.md) |
| 2026-12-31 | A drain waits and tries again when a budget is full | [2026-12-31-drain-budget.md](2026-12-31-drain-budget.md) |
| 2026-12-31 | A drain waits as long as the pod may take to stop | [2026-12-31-drain-wait.md](2026-12-31-drain-wait.md) |
| 2026-12-31 | A workload that cannot create its pods has a row in Problems | [2026-12-31-refused-pods.md](2026-12-31-refused-pods.md) |
| 2026-12-31 | A warning event is shown whole in describe | [2026-12-31-whole-warning.md](2026-12-31-whole-warning.md) |
| 2026-12-31 | A pod that only started slowly is no problem | [2026-12-31-slow-start.md](2026-12-31-slow-start.md) |
| 2026-12-31 | Eight texts that were not quite true | [2026-12-31-eight-texts.md](2026-12-31-eight-texts.md) |
| 2026-12-31 | A condition that k8rs does not know is not marked as good | [2026-12-31-unknown-condition.md](2026-12-31-unknown-condition.md) |
| 2026-12-31 | A failed pod whose replacement runs is no problem | [2026-12-31-replaced-pod.md](2026-12-31-replaced-pod.md) |
| 2026-12-31 | A Service whose named port no pod has is not marked as good | [2026-12-31-named-port.md](2026-12-31-named-port.md) |
| 2026-12-31 | A pod stopped at its deadline is told so | [2026-12-31-deadline.md](2026-12-31-deadline.md) |
| 2026-12-31 | A failing startup probe is called by its name | [2026-12-31-startup-probe.md](2026-12-31-startup-probe.md) |
| 2026-12-31 | A Job that succeeded and a container that is done are no problem | [2026-12-31-job-succeeded.md](2026-12-31-job-succeeded.md) |
| 2026-12-31 | The drain plan warns when a budget has room for fewer pods than leave | [2026-12-31-short-budget.md](2026-12-31-short-budget.md) |
| 2026-12-31 | A container that could not be started is not told as one that ended | [2026-12-31-not-started.md](2026-12-31-not-started.md) |
| 2026-12-31 | A pod that the node rejects has a row in Problems | [2026-12-31-rejected-pods.md](2026-12-31-rejected-pods.md) |
| 2026-12-31 | Describe marks a bad condition as bad | [2026-12-31-bad-conditions.md](2026-12-31-bad-conditions.md) |
| 2026-12-31 | The numbers of the Overview follow the cluster | [2026-12-31-overview-numbers.md](2026-12-31-overview-numbers.md) |
| 2026-12-31 | A user of one namespace can start k8rs | [2026-12-31-namespace-user.md](2026-12-31-namespace-user.md) |
| 2026-12-31 | The closure of Phase 9: an endless file, the context in a write dialog, the picker, keys in a small window | [2026-12-31-phase-9-closure.md](2026-12-31-phase-9-closure.md) |
| 2026-12-31 | The question before a file is added shows a long name whole | [2026-12-31-question-long-names.md](2026-12-31-question-long-names.md) |
| 2026-12-31 | The question before a file is added names everything and is read to its end | [2026-12-31-question-to-its-end.md](2026-12-31-question-to-its-end.md) |
| 2026-12-31 | The block for a context that is gone keeps its lines, and its command with many contexts | [2026-12-31-context-gone-block.md](2026-12-31-context-gone-block.md) |
| 2026-12-31 | A certificate, key or token file that is a pipe or too large is refused before it is read | [2026-12-31-credential-files.md](2026-12-31-credential-files.md) |
| 2026-12-31 | A token that is refused while k8rs is open: a notice, and `r` reads the kubeconfig again | [2026-12-31-token-refused-later.md](2026-12-31-token-refused-later.md) |
| 2026-12-31 | A login program that runs in vain is stopped; a list that fails waits longer each time | [2026-12-31-runs-in-vain.md](2026-12-31-runs-in-vain.md) |
| 2026-12-31 | A refused login of a write, a drain or a port-forward stops the login program | [2026-12-31-login-gate.md](2026-12-31-login-gate.md) |
| 2026-12-31 | A refused shell or port-forward names the missing right | [2026-12-31-missing-create.md](2026-12-31-missing-create.md) |
| 2026-12-31 | The popup of a pod keeps its status at 80×24 | [2026-12-31-popup-status.md](2026-12-31-popup-status.md) |
| 2026-12-31 | Describe gives no red mark to a normal state | [2026-12-31-normal-state.md](2026-12-31-normal-state.md) |
| 2026-12-31 | A crash of an init container is told as one | [2026-12-31-init-crash.md](2026-12-31-init-crash.md) |
| 2026-12-31 | Tests that failed on a busy computer | [2026-12-31-busy-computer.md](2026-12-31-busy-computer.md) |
| 2026-12-31 | The closure of Phase 10: every screen the phase changed, at both sizes | [2026-12-31-phase-10-closure.md](2026-12-31-phase-10-closure.md) |
| 2027-01-01 | Every tab for users with different rights | [2027-01-01-limited-rights.md](2027-01-01-limited-rights.md) |
| 2027-01-01 | No normal state has a red mark | [2027-01-01-normal-states.md](2027-01-01-normal-states.md) |
| 2027-01-01 | The closure of Phase 11 | [2027-01-01-phase-11-closure.md](2027-01-01-phase-11-closure.md) |
| 2027-01-01 | Three normal states are not red any more | [2027-01-01-three-normal-states.md](2027-01-01-three-normal-states.md) |
| 2027-01-02 | The login program of a kubeconfig that nobody accepted does not run | [2027-01-02-not-asked.md](2027-01-02-not-asked.md) |
| 2027-01-02 | Kubeconfig files found in `~/.kube` | [2027-01-02-found-files.md](2027-01-02-found-files.md) |
| 2027-01-02 | A directory of kubeconfigs | [2027-01-02-added-directory.md](2027-01-02-added-directory.md) |
