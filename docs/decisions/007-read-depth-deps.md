# 007 - Dependencies for the read-depth views: futures and serde-saphyr

_Date: 2026-12-17 · Status: accepted (user decided 2026-12-13; checked 2026-12-17)_

## Context
The log view reads `Api::log_stream`, which returns a `futures::AsyncBufRead` (`kube-client-5.3.0/src/api/subresource.rs`). The YAML view prints an object as `kubectl get -o yaml` does, and Phase 6 edit reads the file back, so the serializer must also parse.

## Decision
- `futures` stays a direct dependency. 004 already added it (0.3.34); nothing new.
- Add `serde-saphyr` 2.2.0 as a direct dependency, with its default features (`serialize` and `deserialize`). It is already in `Cargo.lock` through kube-client, so the same version is used and nothing new is downloaded.

## Rationale
Checked on 2026-12-17: a `Pod` read from `tests/fixtures/pods/crash.json` goes through `serde_saphyr::to_string` and back through `serde_saphyr::from_str` and compares equal (scratch crate with `k8s-openapi` 0.29.0 and `serde-saphyr` 2.2.0, outside the repo).

## Alternatives
- Pretty JSON through `serde_json` - no new direct dependency, but the view would not match `kubectl get -o yaml`.
- A second YAML crate - rejected by the user; one crate is enough.

## Consequences
The YAML view and Phase 6 edit use one crate. If a later object does not round-trip, that is a bug in the box that finds it, not a reason for a second crate.
