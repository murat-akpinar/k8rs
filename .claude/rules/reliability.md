---
paths:
  - "**/*.rs"
---

# Reliability

## Calls to the API server
- Every call has an explicit timeout. Library defaults are often "wait forever".
- Retries only for idempotent reads, with a cap and exponential backoff plus jitter. Never retry in a tight loop.
- A failing API server produces a clear message on screen; the UI never hangs on it.
- Lists are watched (LIST once, then stream changes), not polled.

## Terminal
- No fixed frame rate: draw on events, block when idle.
- The terminal is restored on every exit path, including panic.
