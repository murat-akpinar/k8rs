# 001 - Stack

_Date: 2026-12-13 · Status: accepted (2026-12-13)_

## Context
A single binary that draws a rich terminal UI and reads a Kubernetes cluster through the user's kubeconfig.

## Decision
Rust stable (1.100, edition 2024); these crates, at these versions. Nothing else without asking.

| Crate | Version | Features | For |
|---|---|---|---|
| ratatui | 0.30.2 | default | widgets |
| crossterm | 0.29.0 | default | terminal and keys |
| kube | 5.3.0 | default (client, rustls-tls, ring) | cluster client, kubeconfig |
| k8s-openapi | 0.29.0 | `latest` (v1_37) | API types |
| tokio | 1.54.2 | rt-multi-thread, macros | async runtime |
| anyhow | 1.0.105 | default | errors |
| x509-parser | 0.18.1 | default | certificate expiry |

All seven built together with `cargo build --locked` on 2026-12-13. Each crate is added to `Cargo.toml` by the first box that uses it (cargo warns about unused dependencies), at the version above.

## Rationale
ratatui is the most complete Rust TUI library (tables, tabs, gauges, charts, scrollbars, popups). kube-rs is the standard Kubernetes client for Rust and reads kubeconfig the same way kubectl does.

## Alternatives
- Go + bubbletea/client-go — user chose Rust and ratatui.
- Shelling out to `kubectl` — fragile parsing and a second process; rejected.

## Consequences
The exact versions are pinned in `Cargo.lock`. `k8s-openapi`'s `latest` feature is revisited once the kind cluster's Kubernetes version is known. A new crate is a new decision.
