# 005 - Saved theme

_Date: 2026-12-17 · Status: accepted (2026-12-17)_

## Context
`--theme` has to be typed on every start. The user wants to choose a theme once and have every later `k8rs` open with it. This is the first file k8rs writes, so it is a decision.

## Decision
`k8rs --theme <name>` runs with that theme and writes the name to `$XDG_CONFIG_HOME/k8rs/theme` (an absolute `XDG_CONFIG_HOME`, else `~/.config/k8rs/theme`). `k8rs` without `--theme` reads that file; a missing, unreadable or unknown value means Mocha.

## Rationale
One word in a plain file needs no new package and no parser. Reusing `--theme` adds no flag.

## Alternatives
- `--save-theme <name>` as a second flag — more explicit, but one more flag for the same intent.
- Read-only file edited by hand — does not meet "choose once".
- `config.toml` — only worth it once a second setting exists; it would need a TOML parser.

## Consequences
The only file k8rs writes is this one, under the user's own config directory. A failed write prints one line to stderr and the run continues with the chosen theme. Reading is capped at 32 bytes so a wrong file cannot be held whole in memory. There is no way back to "unset" except deleting the file or choosing `mocha`.
