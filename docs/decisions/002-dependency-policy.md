# 002 - Dependency policy

_Date: 2026-12-13 · Status: accepted (2026-12-13)_

## Context
The phase closure runs `cargo deny check`, which needs a `deny.toml`: which dependency licenses are allowed, and where crates may come from.

## Decision
`deny.toml` allows only the licenses today's dependency tree needs — MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, Unicode-3.0, Zlib — and only crates.io as a source; k8rs's own GPL-3.0-or-later is an exception for the `k8rs` crate alone.

## Rationale
A minimal allowlist turns every new license into a question instead of a silent acceptance. Unicode-DFS-2016 and WTFPL were approved too, but `cargo deny check` did not meet them in the resolved graph (warning `license-not-encountered`), so they are left out until a dependency needs them.

## Alternatives
- Allow common permissive licenses (BSD, ISC, BSL-1.0, MPL-2.0) ahead of time — fewer prompts, but licenses get accepted without anyone looking.

## Consequences
A dependency with any other license, or from git or another registry, fails the closure until it is approved here. Duplicate crate versions only warn.
