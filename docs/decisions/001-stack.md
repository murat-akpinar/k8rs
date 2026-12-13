# 001 - Stack

_Date: 2026-12-13 · Status: proposed (approve in Phase 1 box 1)_

## Context
A single binary that draws a rich terminal UI and reads a Kubernetes cluster through the user's kubeconfig.

## Decision
Rust stable; crates `ratatui` 0.30, `crossterm`, `kube` + `k8s-openapi`, `tokio`, `anyhow`, `x509-parser` (certificate expiry). Nothing else without asking.

## Rationale
ratatui is the most complete Rust TUI library (tables, tabs, gauges, charts, scrollbars, popups). kube-rs is the standard Kubernetes client for Rust and reads kubeconfig the same way kubectl does.

## Alternatives
- Go + bubbletea/client-go — user chose Rust and ratatui.
- Shelling out to `kubectl` — fragile parsing and a second process; rejected.

## Consequences
The exact versions are pinned in `Cargo.lock`. A new crate is a new decision.
