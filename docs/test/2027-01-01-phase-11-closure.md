# 2027-01-01: the closure of Phase 11

[Back to the index](README.md)

The phase has only test code: [users with different rights](2027-01-01-limited-rights.md) and [normal states](2027-01-01-normal-states.md). The two helpers found no fault in the screens of today, so there is no `fix` commit and no screen to compare again.

## Checks

| Check | Result |
|---|---|
| tests | 2185 + 62 + 4 + 3 passed, 2 ignored (they need a cluster) |
| both helpers three times, `tests/hand_over.rs` beside them | passed each time |
| line coverage | 98.74 %, lowest file `src/tty.rs` 91.43 % |
| format, clippy, `cargo deny check` | exit 0 |
| `src/` outside test modules, `Cargo.toml`, `Cargo.lock` since the last closure | unchanged |
| secret scan, `TODO` in `src/`, markers without a row in `docs/MAP.md` | none |
| `disallowed_methods` and `Method::` | only `src/ops.rs` |
| `security-reviewer` over the phase | PASS |
| `code-review` over the phase | no important findings; over the second helper alone it had found one, fixed before the commit: the captured CronJob is suspended, so two of its three states were not tried |

## Not checked

The helpers give the later lists by hand. Whether the watches of `src/main.rs` ask in the right namespace is not part of them; the running app was not tried in this phase.
