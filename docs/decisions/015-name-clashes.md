# 015 - Writes are off where kubeconfig files clash

_Date: 2026-12-25 · Status: accepted (2026-12-25)_

## Context
With `$KUBECONFIG=a:b` the first file wins for every cluster, user and context name, and the other entry is dropped without a word. When both files call their cluster `kubernetes`, a context of the second file connects to the cluster of the first. Reading the wrong cluster confuses; writing to it does damage.

## Decision
The merge stays like kubectl's. A context counts as clashing when a file that defines it means another cluster, user or context content by the same name than the one that is used. k8rs warns about it in the context picker and in the header, and **writes are off in it, with no way to turn them on** inside k8rs. This holds beside marked contexts and `--read-only` of decision 014, which it extends: typing a context's name does not lift it.

## Rationale
The name on the screen is the very thing that is ambiguous here, so typing it proves nothing. The way out is in the user's hands: rename the entry or start with one file.

## Alternatives
- Writes on after typing the name, as in a marked context: see above.
- Only a warning, like nothing at all in kubectl: too easy to miss before a delete.
- Resolve each context inside its own file: k8rs would then connect to another cluster than kubectl for the same name.

## Consequences
- Someone who relies on the first file winning cannot write from that context.
- Any difference counts, also one in `extensions`, so two copies of a file that a tool stamped at different times clash (user, 2026-12-25): login plugins can read settings from there.
- Entries repeated inside one file, also in several YAML documents of one file, are not looked at.
- A context whose own file has no such cluster or user takes the one of another file without a warning, as long as the files that have it agree: that is how a split kubeconfig is meant to work.
