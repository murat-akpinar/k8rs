---
paths:
  - "**/*.rs"
---

# Security and Code Quality

Followed while writing code; `security-reviewer` checks it per sensitive box and over the whole phase at closure.

## Credentials
- Credentials come only from the user's kubeconfig. No in-cluster ServiceAccount path, no other credential source.
- TLS verification is never turned off by our code.
- No `Debug` derive on a type that can hold a token or kubeconfig. A token is never logged, rendered, or put in an error message; the panic path leaks none.
- No secrets in code, tests, logs or fixtures.

## Writes to the cluster
- Every mutation needs an explicitly selected object, a keypress, and a confirmation that states the consequence in plain language. Destructive ones also require typing the object name.
- No bulk mutation. A read-only mode, if offered, makes writes unreachable, not just unbound.
- Every write attempt (success, failure, refusal) is recorded.

## Untrusted input from the API
- Every free-text field (names, messages, annotations, log lines) has control characters stripped before it reaches the terminal.
- No API string is ever passed to a shell; spawn with an argument vector, never a command string.
- Object names are sanitised before building a file path (`../` must not escape).
- Sizes are bounded: a huge annotation or an endless log line is never held whole in memory.
- Environment variable values and Secret data are never displayed without an explicit reveal.

## Errors
- A 403 degrades that one feature and names the missing verb and resource; it never crashes and never retries in a loop.
- No swallowed errors: handled, or returned with context.

## Code quality
- Function ≤ 50 lines, ≤ 5 parameters, ≤ 3 levels of nesting. If exceeded, split.
- If the same block is about to be written a third time, extract a shared function and list it under `docs/MAP.md` → Shared helpers.
- No dead or commented-out code; history is in git. No magic numbers; use named constants.
- Every function with branching or computation comes with at least one test.
