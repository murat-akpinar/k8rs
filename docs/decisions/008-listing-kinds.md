# 008 - Listing the other kinds: typed rows

_Date: 2026-12-19 · Status: accepted (user chose Typed, 2026-12-19)_

## Context
Phase 4 adds Deployments, StatefulSets, DaemonSets and Services; Phase 4b adds 19 more kinds, three of them Gateway API CRDs (about 23 in all). Two ways to list them: typed rows, or the server's Table (`Accept: application/json;as=Table;g=meta.k8s.io;v=v1,application/json`).

Checked in kube 5.3.0 (2026-12-19):
- `Request::list` and `Request::watch` set no Accept header (`kube-core-5.3.0/src/request.rs:61-82`), so a Table request is possible: build the request, set `Accept` on the returned `http::Request<Vec<u8>>`, send it with `Client::request` or `request_events` (`kube-client-5.3.0/src/client/mod.rs:281,344`).
- `watcher` and `metadata_watcher` need `K: Resource` (`kube-runtime-5.3.0/src/watcher.rs:847,925`). A Table is not a `Resource`, so a live Table list means our own list + watch loop (resourceVersion, 410 Gone, reconnect) on top of `request_events`.
- Not confirmed from the kube source: what a Table watch sends for bookmarks, and whether column definitions repeat after the first event. That is API-server behaviour.

## Decision
Typed rows. Each kind gets a `<Kind>Row::from(&<Kind>)` with hand-written columns, tested like `PodRow`, and is watched with the existing `watch_kind` (`src/k8s/watch.rs:39`). The three Gateway API kinds use `DynamicObject`, since they have no types. Describe, YAML and the rules use the same typed objects.

## Rationale
- The rules for Jobs and HPAs need typed, always-on watches under either option; with Table the same kind would be watched twice.
- Typed rows sort by value and reuse `watch_kind`, `apply_update` and the `Loaded<T>` state; Table needs a second watch loop.
- The cost is one small row type per kind, each checked against `kubectl get <kind> -A`.

## Alternatives
Server-side Table: kubectl's columns for free and CRDs could follow, but every cell is a string (no sort by value), it needs its own watch loop, and kinds with rules are watched twice. Rejected by the user.

## Consequences
A kind added later costs a row type and its test. Columns follow `kubectl get`; when kubectl changes them, the row changes by hand.
