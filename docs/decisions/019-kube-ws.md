# 019 - WebSockets for exec and port-forward: kube `ws` and three tokio features

_Date: 2026-12-28 · Status: accepted (user, 2026-12-13)_

## Context
Exec and port-forward talk to the API server over a WebSocket. `Api::exec` and `Api::portforward` exist only with kube's `ws` feature (`kube-client-5.3.0/src/api/subresource.rs`), which is off by default.

## Decision
- kube gets `ws`, beside `runtime`.
- tokio gets `net` (the local listener of a port-forward), `io-util` (reading and writing the streams kube returns) and `io-std` (the terminal's output during exec), beside `rt-multi-thread`, `macros`, `signal` and `time`.

## Rationale
There is no other path to exec and port-forward that stays inside kube and its TLS and login handling.

## Alternatives
- Running `kubectl exec` and `kubectl port-forward`: a second program that must be installed; decision 001 rejected it.

## Consequences
- 12 new entries in `Cargo.lock`, among them `tokio-tungstenite` and `tungstenite` 0.30.0. `cargo deny check` passes with `deny.toml` unchanged: no new license.
- `clippy.toml` bans `attach`, `exec` and `portforward` outside `src/ops.rs` without the `allow-invalid` exception they carried while `ws` was off.
- `tokio::io::stdin` is not for exec: its read runs on a thread and cannot be cancelled, so it would take a key after the shell ends (`tokio-1.54.2/src/io/stdin.rs` says the same about interactive use).
