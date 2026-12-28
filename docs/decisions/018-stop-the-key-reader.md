# 018 - Stopping the key reader before the terminal is handed over: `signal-hook`

_Date: 2026-12-28 · Status: accepted (user chose `signal-hook`, 2026-12-28)_

## Context
Exec and edit give the terminal to another program. The thread that reads the keys blocks in crossterm's `event::read()` and would take keys meant for that program. crossterm 0.29.0 has no call that ends this read; its waker exists only with the `event-stream` feature (`src/event/source/unix/mio.rs`). The read does return on SIGWINCH, as a resize event. std cannot send a signal.

## Decision
`signal-hook` 0.3.18, without default features, becomes a direct dependency. k8rs sets a stop flag and sends itself SIGWINCH with `signal_hook::low_level::raise`; the reader returns, sees the flag and ends. It is started again when the terminal comes back.

## Rationale
The reader stops at once and costs nothing while idle. The crate is already in the tree through crossterm, so no new package is downloaded.

## Alternatives
- `event::poll` with a 100 ms timeout: no dependency, but 10 wake-ups a second while idle, against "block when idle".
- crossterm's `event-stream`: crossterm becomes a direct dependency and the whole key path is rewritten.

Decision 009 did not take `signal-hook` for SIGTERM and SIGHUP because tokio already did that job. tokio cannot send a signal, so 009 stands.

## Consequences
`Cargo.lock` gets one line, in the dependencies of k8rs. After half a key sequence (Alt+[ sends one) crossterm waits in a plain `read(2)` that no signal ends; then the hand-over does not happen, k8rs goes on, and it works after the next key. `tests/hand_over.rs` covers both.
