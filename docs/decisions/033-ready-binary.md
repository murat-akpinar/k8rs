# 033 - A ready Linux binary on the GitHub release

_Date: 2027-01-01 · Status: accepted (user, 2027-01-01) · adds to 001_

## Context
`cargo install k8rs` compiles about 300 crates on the computer of every user, and needs a Rust toolchain.

## Decision
- GitHub Actions (`.github/workflows/release-binary.yml`) builds the tag of a published release and adds `k8rs-x86_64-unknown-linux-musl.tar.gz` and its SHA-256 to it. It can be started by hand for a release that exists; that is how v2.0.0 gets its file.
- Linux x86_64 only, for the baseline CPU, linked statically with musl.
- Actions are pinned by commit. A file on a release is never replaced.

## Rationale
A static binary does not depend on the glibc of the distribution. The name has no version, so `releases/latest/download/` always has the newest one.

## Alternatives
- Link with glibc: does not start on a distribution older than the build machine.
- Build on the developer's computer: not repeatable, and easy to forget.

## Consequences
- `cargo install` stays, for other platforms and for those who want to compile it.
- The SHA-256 is on the same page as the file: it finds a broken download, not a taken-over account.
