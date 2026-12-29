# 024 - Copy to the clipboard

_Date: 2026-12-29 · Status: accepted (2026-12-29)_

## Context
Phase 8 copies the `$` command or an object's name. k8rs often runs over ssh, where a clipboard library would reach the clipboard of the wrong computer.

## Decision
- The OSC 52 terminal sequence, through `CopyToClipboard` of crossterm. `crossterm` 0.29 becomes a direct dependency with the feature `osc52`.
- `C` copies the `$` command on the screen, `Y` the name of the selected object. Revealed values are never copied.

## Rationale
crossterm 0.29.0 is already in `Cargo.lock` through ratatui, which does not pass this feature on. The feature needs `base64` 0.22, which `k8s-openapi` already brings in, so no new package is added.

## Alternatives
- About 15 lines of our own base64: no direct dependency, but code to keep.
- `C` for the command only, or `C` with a question which of the two: fewer keys, but no quick way to the name.

## Consequences
- The terminal gives no answer, so k8rs can say that it sent the text, not that it arrived. Some terminals and tmux settings ignore OSC 52.
- When ratatui moves to another crossterm version, this line moves with it, or two versions are built.
