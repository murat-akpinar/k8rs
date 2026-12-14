# Project

## Goal
k8rs is a single-binary Rust terminal UI (ratatui) for Kubernetes. It shows the
state of a cluster at a glance, in plain language. For every view it also shows
the equivalent `kubectl` command, so the user learns the CLI while using it.
It is for people who run clusters and for beginners who don't know `kubectl` by heart yet.

## v1 scope
v1 is **read-only**: it shows the cluster and changes nothing.
- Cluster overview: works when the Overview tab shows the context name, Kubernetes
  version, node count (ready/total), pod count by phase, and cluster creation date.
- Certificates: works when the Overview tab shows the days left on the kubeconfig's
  cluster CA and client certificate, in green, yellow or red.
- Nodes: works when the Nodes tab lists every node with the same columns
  `kubectl get nodes -o wide` shows, and Enter opens a detail popup.
- Pods: works when the Pods tab lists pods (all namespaces or one), with the same
  columns `kubectl get pods -A` shows, coloured by status, filterable with `/`.
- Teaching: works when the footer always shows the `kubectl` command that
  produces the same data.

## Out of v1 (deliberately not done)
- Any write (delete, scale, edit, exec): read-only first; writes come after the show views are solid.
- Logs, events, describe, other kinds: next phases.
- Metrics (CPU/memory usage): needs metrics-server; later.
- API server serving-certificate expiry: needs its own TLS handshake; later.

## Components
| Component | Role | Stack |
|---|---|---|
| k8rs binary | TUI + cluster client | Rust, ratatui, crossterm, kube, k8s-openapi, tokio |
| test cluster | local cluster for manual runs | kind, one node, on this machine |

## Decisions
Kept under `docs/decisions/`. Current list:
- 001-stack.md — Rust + ratatui/crossterm for the UI, kube-rs for the cluster (accepted 2026-12-13)
- 002-dependency-policy.md — `deny.toml`: minimal license allowlist, crates.io only (accepted 2026-12-13)
- 003-tls-licenses.md — allow ISC, BSD-3-Clause and CDLA-Permissive-2.0 for kube's TLS stack (accepted 2026-12-13)
- 004-kube-runtime.md — kube `runtime` feature + `futures` for watching nodes and pods (accepted 2026-12-14)

## Source material
`tmp/reference/` holds notes from an earlier attempt (requirements, prior art from
k9s's issue tracker, rule set). Read when a box needs it; it is not a plan.
