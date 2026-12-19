# 009 - SIGTERM and SIGHUP restore the terminal: tokio `signal`

_Date: 2026-12-19 · Status: accepted (user chose tokio `signal`, SIGTERM and SIGHUP only, 2026-12-19)_

## Context
SIGTERM leaves the terminal in raw mode; only `q` restores it. `run_in_terminal` (`src/main.rs:465-482`) restores on the normal and error returns and the panic hook covers a panic, but nothing catches a signal. std has no signal API, and crossterm and ratatui expose none.

Checked 2026-12-19:
- tokio's `signal` feature needs `libc`, `mio` and `signal-hook-registry` (`tokio-1.54.2/Cargo.toml:122-130`); the lock already lists all three.
- With `"signal"` added to tokio's features: `cargo build --locked` passes, `git diff Cargo.lock` is empty, `cargo deny check` passes.

## Decision
Enable tokio's `signal` feature. A task on the existing runtime waits for SIGTERM and SIGHUP and sends a stop message; the event loop ends and the normal restore path runs. SIGINT is not covered: in raw mode Ctrl+C arrives as a key, so SIGINT only comes from `kill -INT`.

## Alternatives
`signal-hook` 0.3.18 as a direct dependency: already in the tree through crossterm, but a new direct dependency for the same job. Rejected by the user.

## Consequences
No new package. A signal ends the app through the same path as `q`, so the terminal is restored by one code path.
