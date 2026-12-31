# 032 - "Check it yourself" asks the cluster on the screen

_Date: 2026-12-31 · Status: accepted (the choice was left to Claude, user, 2026-12-31) · adds to 026, supersedes one sentence of it for `Check it yourself` ("Commands inside a view carry neither.")_

## Context
Decision 026 left the flags of the cluster out of every command inside a view, because these commands only read. A `Check it yourself` line is there to prove a refusal. Pasted without the flags it asks the default cluster and its user, and can answer `yes` under a block that says 403.

## Decision
- A `Check it yourself` line carries `--kubeconfig <path> --context <name>`, or only `--context <name>`, exactly when the `$` line does, through the same function (`aim`).
- When it is too long for its row it goes on in the next one, after a `\`. No row starts with a name from the cluster or the kubeconfig, and a name longer than a row is broken inside quotes. A long name that needs an escape (`'` or `\`) is cut with `…` and the command ends there.
- `Next step to learn` stays without flags.

## Rationale
A proof about another user is worse than none. A `describe` that goes to the wrong cluster mostly says "not found", which does not mislead in the same way.

The rows are copied with the mouse, newlines included. A row that ends inside an escape, or starts with a name, would let a kubeconfig from somebody else run a command: a context called `ccc…';reboot;'`.

## Alternatives
- Keep 026 as it is: the line can say the opposite of the screen.
- Leave the line out for such a context: the `$` line of a view does not always hold the same command, so the user would lose the check.

## Consequences
- A long path takes rows: the notice over the Pods table grows, and the table gets fewer.
- A context whose name cannot be written in a command gets `kubectl config get-contexts` there, as in the `$` line.
