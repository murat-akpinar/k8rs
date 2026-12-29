<p align="center">
  <img src="img/logo.png" alt="k8rs logo" width="240">
</p>

[![License: GPL v3](https://img.shields.io/badge/license-GPLv3-1e1e2e?style=flat-square&labelColor=1e1e2e&color=cba6f7)](LICENSE)
[![Built with Claude Code](https://img.shields.io/badge/built%20with-Claude%20Code-1e1e2e?style=flat-square&labelColor=1e1e2e&color=fab387)](https://claude.com/claude-code)
[![Status](https://img.shields.io/badge/status-alpha-1e1e2e?style=flat-square&labelColor=1e1e2e&color=f38ba8)](https://github.com/murat-akpinar/k8rs/releases)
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

> **Alpha.** v1 is being built. k8rs changes your cluster only when you confirm it;
> with `--read-only` it never does.

![k8rs: a tour of the six tabs, the filter, a describe view and the confirmation before a restart](img/tour.gif)

## v1 scope
- **Overview:** context, Kubernetes version, ready/total nodes, pods by phase, cluster creation date.
- **Certificates:** days left on the kubeconfig's cluster CA and client certificate, in green, yellow or red.
- **Nodes:** the same columns as `kubectl get nodes -o wide`, with a detail popup.
- **Pods:** the same columns as `kubectl get pods -A`, coloured by status, filterable with `/`.
- **Problems:** what is broken and why, in plain words.
- **Analysis:** reports on drain safety, capacity, waste, versions and certificates.
- **Resources:** workloads, network, storage, config, access and events, one table per kind.
- **A closer look:** logs, describe with events, and YAML of the selected object; in the YAML, values that may be secret stay hidden until you press `v`.
- **Changes:** restart, scale, undo, edit, delete a pod, cordon, drain and approve a certificate request, each after a confirmation and written to an audit log.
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

## Build
Needs a stable Rust toolchain (edition 2024).

```sh
cargo build --release --locked
cargo run --release --locked -- --help
```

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
| `r` | try again after a failure |
| `?` | help |
| `q` `Ctrl+C` | quit |

**Looking**

| Key | Action | Where |
|---|---|---|
| `/` | filter by name | Pods, Resources |
| `n` | pick a namespace, or all | Pods, Resources |
| `l` | logs | a pod in Pods or Problems |
| `d` | describe | Nodes, Pods, Problems, most kinds in Resources |
| `y` | YAML | Nodes, Pods, Problems, most kinds in Resources |
| `←` `→` | previous / next kind or report | Resources, Analysis |
| `Shift+←` `Shift+→` | previous / next group | Resources |
| `f` | follow on / off | log view |
| `p` | previous run on / off | log view |
| `c` | pick a container | log view |
| `v` | show / hide hidden values | YAML view, changes of an edit |
| `p` | protect / unprotect a context | context list |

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

In a dialog `Enter` confirms and `Esc` cancels.

## Roadmap
- [x] Phase 1: Foundation and screen design
- [x] Phase 2: Overview, Nodes and Pods
- [x] Phase 3: Problems page
- [x] Phase 4: Logs, describe, YAML and the Resources tab
- [x] Phase 5: Analysis reports
- [x] Phase 6: Write operations, shell and port-forward
- [ ] Phase 7: Find and move around (search, sort, label filter)
- [ ] Phase 8: Log time window, copy, CronJob actions
- [ ] Phase 9: Several kubeconfigs at once

The details are in [docs/todo.md](docs/todo.md).

## License
[GPL-3.0](LICENSE)
