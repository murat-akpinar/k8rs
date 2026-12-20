# 010 - `#[allow(dead_code)]` is allowed when a `// TODO` names an open box

_Date: 2026-12-20 · Status: accepted (user chose this at the Phase 4 closure, 2026-12-20)_

## Context
`security.md` says "No dead or commented-out code". `CLAUDE.md` (Code style) allows `// TODO: <note>` where something must be revisited and has the phase closure list them. The Phase 4 closure `security-reviewer` found the two places where the two rules meet and left the choice to the user:
- `loaded_from` (`src/k8s/failure.rs`): moved ahead of Phase 5 "Report data", which will call it; it has its own test.
- `KindGroup::{Storage, Config, Access, Events}` (`src/k8s/kinds.rs`): the group list of `docs/screens.md`; the kind boxes for Storage, ConfigMaps, Access and Events will use them.

## Decision
An item that nothing calls yet may keep `#[allow(dead_code)]` when all of these hold:
- a `// TODO:` line directly above names the box that will use it;
- that box exists, unchecked, in `docs/todo.md`;
- the phase closure's `grep -rn "TODO" src` lists it, and a closure that finds a TODO whose box is done or missing fails.

Every other unused item is deleted; history is in git.

## Alternatives
Delete both now and let the later boxes add them back. Rejected: it removes the test of `loaded_from` and changes the `KindGroup` plan in `docs/todo.md`, for code the next phases need.

## Consequences
`security.md` carries the exception. `security-reviewer` reports such an item as covered by decision 010 instead of as a violation. Two sites use it today: `src/k8s/failure.rs:76` and `src/k8s/kinds.rs:21`.
