<p align="center">
  <img src="img/logo.png" alt="k8rs logo" width="240">
</p>

[![License: GPL v3](https://img.shields.io/badge/license-GPLv3-1e1e2e?style=flat-square&labelColor=1e1e2e&color=cba6f7)](LICENSE)
[![Built with Claude Code](https://img.shields.io/badge/built%20with-Claude%20Code-1e1e2e?style=flat-square&labelColor=1e1e2e&color=fab387)](https://claude.com/claude-code)
[![crates.io](https://img.shields.io/crates/v/k8rs?style=flat-square&labelColor=1e1e2e&color=f9e2af)](https://crates.io/crates/k8rs)
[![Rust](https://img.shields.io/badge/Rust-2024-1e1e2e?style=flat-square&labelColor=1e1e2e&color=dea584&logo=rust&logoColor=fff)](https://www.rust-lang.org)
[![ratatui](https://img.shields.io/badge/ratatui-0.30-1e1e2e?style=flat-square&labelColor=1e1e2e&color=a6e3a1)](https://ratatui.rs)
[![Kubernetes](https://img.shields.io/badge/Kubernetes-kube--rs-1e1e2e?style=flat-square&labelColor=1e1e2e&color=326CE5&logo=kubernetes&logoColor=fff)](https://kube.rs)

[🇬🇧 English](README.md) | [🇹🇷 Türkçe](README_TR.md)

# k8rs

A terminal UI for Kubernetes, written in Rust with [ratatui](https://ratatui.rs).
It shows the state of a cluster at a glance, in plain language, and next to every
view it shows the `kubectl` command that gives the same data, so you learn the CLI
while you use it.

> k8rs changes your cluster only when you confirm it; with `--read-only` it never does.

![k8rs: a tour of the six tabs, the filter, a describe view and the confirmation before a restart](img/tour-2.gif)

## Why k8rs
- **It says what is wrong, not only the status.** Next to `CreateContainerConfigError` it says
  "the ConfigMap no-such-config does not exist". You don't have to know the jargon first.
- **It teaches `kubectl`.** Every view shows the command behind it, for example
  `kubectl logs api -n demo --previous` on a pod that crashed. Copy it, or learn it by reading.
- **It asks before it changes anything.** A restart first says that Kubernetes replaces the
  2 pods of `demo/web`, tries it with a dry-run, and waits for your `Enter`.

## Features
- **Overview:** context, Kubernetes version, ready/total nodes, pods by phase, cluster creation date.
- **Certificates:** days left on the kubeconfig's cluster CA and client certificate, in green, yellow or red.
- **Nodes:** the same columns as `kubectl get nodes -o wide`, with a detail popup.
- **Pods:** the same columns as `kubectl get pods -A`, coloured by status, filterable with `/`.
- **Problems:** what is broken and why, in plain words.
- **Analysis:** reports on drain safety, capacity, waste, versions and certificates.
- **Resources:** workloads, network, storage, config, access and events, one table per kind.
- **A closer look:** logs, describe with events, and YAML of the selected object; in the YAML, values that may be secret stay hidden until you press `v`.
- **Changes:** restart, scale, undo, edit, delete a pod, cordon, drain, suspend a CronJob or run it now, and approve a certificate request, each after a confirmation and written to an audit log.
- **Into a pod:** a shell in a container, and a port of the pod on this computer; both are written to the audit log too.
- **Teaching:** the footer always shows the equivalent `kubectl` command.

## Screenshots
| Overview: the cluster at a glance | Nodes: as `kubectl get nodes -o wide` |
|---|---|
| ![Overview: the cluster at a glance](img/screenshots/overview.png) | ![Nodes: as kubectl get nodes -o wide](img/screenshots/nodes.png) |
| Pods: coloured by status | Problems: what is broken and why |
| ![Pods: coloured by status](img/screenshots/pods.png) | ![Problems: what is broken and why](img/screenshots/problems.png) |
| Describe: what the state means | Logs: followed live |
| ![Describe: what the state means](img/screenshots/describe.png) | ![Logs: followed live](img/screenshots/logs.png) |
| YAML: hidden values until `v` | Analysis: is a node safe to drain |
| ![YAML: hidden values until v](img/screenshots/yaml.png) | ![Analysis: is a node safe to drain](img/screenshots/drain-safety.png) |
| Resources: a table per kind | A change: asked first, tried with a dry-run |
| ![Resources: a table per kind](img/screenshots/resources.png) | ![A change: asked first, tried with a dry-run](img/screenshots/restart.png) |

## Install
On Linux x86_64, download the ready binary; nothing is compiled:

```sh
curl -fLO https://github.com/murat-akpinar/k8rs/releases/latest/download/k8rs-x86_64-unknown-linux-musl.tar.gz
curl -fLO https://github.com/murat-akpinar/k8rs/releases/latest/download/k8rs-x86_64-unknown-linux-musl.tar.gz.sha256
sha256sum -c k8rs-x86_64-unknown-linux-musl.tar.gz.sha256
tar -xzf k8rs-x86_64-unknown-linux-musl.tar.gz
install -Dm755 k8rs-x86_64-unknown-linux-musl/k8rs ~/.local/bin/k8rs
```

`sha256sum` must say `OK`, and `~/.local/bin` must be in your `PATH`.

Or compile it, which takes a few minutes and needs a stable Rust toolchain (edition 2024):

```sh
cargo install k8rs --locked
```

Or from the source:

```sh
cargo build --release --locked
cargo run --release --locked -- --help
```

The binary is then `target/release/k8rs`; copy it to a directory in your `PATH` to
start it as `k8rs`.

## First run
```sh
k8rs --read-only        # look around; nothing can be changed
```

1. `1` Overview: is the cluster healthy, and what needs attention?
2. `4` Problems: pick a row and press `d` for the details or `l` for the logs.
3. `?` lists the keys of the screen you are on, `q` quits.

Settings:
- **Colours:** `--theme latte`, `frappe`, `macchiato` or `mocha` (the default). The choice is
  remembered in `~/.config/k8rs/theme`.
- **Editor:** `m` opens `$KUBE_EDITOR`, else `$EDITOR`, else `vi`. An editor with a window of its
  own has to wait until the file is closed: `export EDITOR="code -w"`.

## Try it on a test cluster
No cluster at hand, or not one to experiment on? With Docker, [kind](https://kind.sigs.k8s.io)
and `kubectl` installed, a script in this repository makes a local one:

```sh
scripts/cluster.sh up          # a one-node cluster, context kind-k8rs
scripts/cluster.sh seed        # pods that run, crash, wait and are completed
scripts/cluster.sh seed-extra  # optional: more broken pods and one object of most kinds
k8rs --context kind-k8rs
scripts/cluster.sh down        # deletes the test cluster again
```

`seed-extra` also downloads the Gateway API definitions, at a fixed version whose checksum is
checked. The crashing pods need a minute or two before they show their final status.

## Choosing a cluster
k8rs reads your kubeconfig the same way `kubectl` does: the files in `$KUBECONFIG`,
or `~/.kube/config` when it is not set. Other files in `~/.kube` are not picked up
on their own; list them, separated by `:`.

```sh
export KUBECONFIG=~/.kube/config:~/.kube/other.yaml
k8rs                      # the current context
k8rs --context my-cluster # a context by name
k8rs --read-only          # never changes the cluster
```

Inside k8rs, `x` lists every context and switches to the one you pick. `p` in that
list protects a context: writes stay off there until you type its name.

`A` in that list adds a kubeconfig file by its path, without touching `$KUBECONFIG`. Its contexts
stand under your own with the path beside them, also after the next start. k8rs connects to each
through that file alone, so two files may use the same names. If the file runs a login program or
names a token file, k8rs shows that and asks first. `D` takes the file off the list; the file itself
stays. Without a kubeconfig of your own, k8rs starts with the first added file that works.

## Safety
- **Every change is confirmed.** The dialog says in plain words what will happen. To delete a pod,
  drain a node, approve a certificate request or make a scale that deletes disks you also type its name.
- **Run now** starts one Job from the CronJob's template right away. What it has done cannot be taken
  back, and k8rs never sends it a second time by itself.
- **A dry-run comes first.** The API server checks the change before you confirm it; one it rejects
  is not sent. A drain does this for each pod, right before it evicts it. A shell and a port-forward
  have no dry-run.
- **`--read-only`** turns every change off, shell and port-forward included, whatever is pressed.
- **Protected contexts** (`x`, then `p`) start with changes off. Typing the context's name turns
  them on until you leave that context or quit.
- **Added kubeconfig files** (`x`, then `A`): all their contexts start protected. k8rs keeps only the
  path of the file, and the name of a context whose protection you take off; never a credential. The
  list warns about a file that other users of the computer can read.
- **Audit log:** each attempt, also a refused or cancelled one, is written to
  `~/.local/state/k8rs/audit.log` (or under `$XDG_STATE_HOME`). If the log cannot be written, the
  change is not made.
- **Hidden values:** environment variables, commands and arguments, and ConfigMap values are hidden
  in the YAML view until you press `v`. There is no view for Secrets. Logs are shown as they are.
- **Credentials** come only from your kubeconfig and the files you add. k8rs never turns TLS verification off by itself.

## Keys
`?` shows the keys that work on the current screen.

**Everywhere**

| Key | Action |
|---|---|
| `1`-`6` | go to a tab |
| `Tab` `Shift+Tab` | next / previous tab |
| `j` `k` or `↓` `↑` | move down / up, or scroll |
| `g` `G` | first / last row, or top / bottom |
| `Enter` | open the selected row |
| `Esc` | close, or clear the filter |
| `x` | switch context (cluster) |
| `:` | go to a kind by its name, such as `:pvc`, `:deploy` or `:po` |
| `r` | try again after a failure |
| `C` | copy the `$` command |
| `Y` | copy the name of the selected object |
| `?` | help |
| `q` `Ctrl+C` | quit |

`C` and `Y` work over ssh too, but your terminal has to allow OSC 52, and so does tmux
(`set -g set-clipboard on`).

**Looking**

| Key | Action | Where |
|---|---|---|
| `/` | filter by name, or by label (`app=web`) | Nodes, Pods, Resources |
| `n` | pick a namespace, or all | Pods, Resources |
| `b` | sort by restarts, newest first, or by name | Pods |
| `P` | the pods of this object, `Esc` goes back | Nodes, Deployments, StatefulSets, DaemonSets, Jobs, Services, ServiceAccounts |
| `l` | logs | a pod in Pods or Problems |
| `d` | describe | Nodes, Pods, Problems, most kinds in Resources |
| `y` | YAML | Nodes, Pods, Problems, most kinds in Resources |
| `←` `→` | previous / next kind or report | Resources, Analysis |
| `Shift+←` `Shift+→` | previous / next group | Resources |
| `/` | search; `n` `N` next / previous match | log, describe and YAML view |
| `f` | follow on / off | log view |
| `p` | previous run on / off | log view |
| `c` | pick a container, or read all of them at once | log view |
| `T` | show / hide the time of each line | log view |
| `S` | only the last 5m, 15m, 1h or 24h, then all again | log view |
| `v` | show / hide hidden values | YAML view, changes of an edit |
| `p` | protect / unprotect a context | context list |
| `A` | add a kubeconfig file | context list |
| `D` | take an added file off the list; the file stays | context list |

**Changing the cluster** (off with `--read-only`)

| Key | Action | Where |
|---|---|---|
| `t` | rollout restart | Deployments, StatefulSets, DaemonSets, or a pod's owner |
| `s` | scale | Deployments, StatefulSets, or a pod's owner |
| `u` | go back to the previous version | Deployments, Problems |
| `Delete` | delete the pod | a pod |
| `m` | edit it in `$EDITOR`, with the changes shown before they are sent | Deployments, StatefulSets, DaemonSets, or a pod's owner |
| `e` | open a shell in it | a pod with a running container |
| `w` | forward a port of it to this computer, or stop that | a running pod |
| `o` | cordon / uncordon | a node |
| `i` | drain | a node |
| `a` | approve the certificate request | a pending request in Analysis, Certificates |
| `z` | suspend / resume | a CronJob |
| `h` | run now | a CronJob |

In a dialog `Enter` confirms and `Esc` cancels.

## Roadmap
- [x] Phase 1: Foundation and screen design
- [x] Phase 2: Overview, Nodes and Pods
- [x] Phase 3: Problems page
- [x] Phase 4: Logs, describe, YAML and the Resources tab
- [x] Phase 5: Analysis reports
- [x] Phase 6: Write operations, shell and port-forward
- [x] Phase 7: Find and move around (search, sort, label filter)
- [x] Phase 8: Log time window, copy, CronJob actions
- [x] Phase 9: Several kubeconfigs at once
- [x] Phase 10: Clearer findings, users of one namespace, a drain that waits for a budget
- [x] Phase 11: Tests for users with different rights and for normal states

The details are in [docs/todo.md](docs/todo.md).

## License
[GPL-3.0-or-later](LICENSE)
