# 004 - kube runtime feature for watching

_Date: 2026-12-14 · Status: accepted (2026-12-14)_

## Context
Nodes and pods are watched (LIST once, then stream changes) instead of polled. 001 pins kube to its default features, which do not include `kube::runtime`.

## Decision
Enable kube's `runtime` feature (kube 5.3.0) and use `kube::runtime::watcher`. Add `futures` (0.3.34, already in `Cargo.lock` through kube) to consume the watcher stream.

## Rationale
The watcher already handles reconnects, backoff and 410 Gone relists; writing that by hand is more code and more room for bugs. The watch is read-only, so it stays inside the read-only rule.

## Alternatives
- Hand-written `Api::list` + `Api::watch` — no new kube feature, but resourceVersion tracking, relist and backoff are ours to maintain; `futures` would still be needed.

## Consequences
`kube-runtime` and its dependencies join the graph; `cargo deny check` runs again at the phase closure and any new license is a new decision. Supersedes the "default features" line of 001 for kube only.
