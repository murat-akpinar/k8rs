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

![k8rs: Overview, Nodes and Pods tabs](docs/demo.gif)

## v1 scope
- **Overview:** context, Kubernetes version, ready/total nodes, pods by phase, cluster creation date.
- **Certificates:** days left on the kubeconfig's cluster CA and client certificate, in green, yellow or red.
- **Nodes:** the same columns as `kubectl get nodes -o wide`, with a detail popup.
- **Pods:** the same columns as `kubectl get pods -A`, coloured by status, filterable with `/`.
- **Teaching:** the footer always shows the equivalent `kubectl` command.

## Build
Needs a stable Rust toolchain (edition 2024).

```sh
cargo build --locked
cargo run --locked -- --help
```

k8rs reads your kubeconfig the same way `kubectl` does.

## License
[GPL-3.0](LICENSE)
