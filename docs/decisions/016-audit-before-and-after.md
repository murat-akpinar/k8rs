# 016 - A write leaves an audit line before and after the call

_Date: 2026-12-26 · Status: accepted (2026-12-26)_

## Context
Decision 014 refuses a write when its audit line cannot be written, but does not say when the line is written. With one line after the answer, a full disk, a crash or Ctrl+C while the call is on its way leaves a change in the cluster that no line tells of.

## Decision
Every call that can change the cluster writes two lines: `sending`, synced to disk before the call, and the result after it. When the first cannot be written, the call is not made. When only the second cannot, the message to the user says so. A dry-run changes nothing: k8rs checks before it that the log can be opened, and writes one line after it. A cancel is one line. This extends 014.

## Alternatives
- One line after the answer, with a check that the file opens before the call: shorter log, but the gap above stays.

## Consequences
- A confirmed operation is three lines: the dry-run, `sending`, the result.
- `sending` without a result after it means that nobody knows whether the write happened.
