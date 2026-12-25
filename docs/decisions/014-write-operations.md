# 014 - Write operations

_Date: 2026-12-25 · Status: accepted (2026-12-25)_

## Context
Until now k8rs only reads. Phase 6 lets it change the cluster, so what it may change, what stands in front of each change, and how to keep it from changing anything are settled before the first write call.

## Decision
**Operations, built in this order:** rollout restart, scale, delete pod, cordon and uncordon, drain, rollout undo, exec, port-forward, edit, approve CSR. Bulk delete and namespace delete stay out.

**On by default.** Writes are on unless `--read-only` is given. With it no write handle (`Ops`) is ever built, so a write is unreachable, not just unbound.

**Guard on each operation:**
- An explicitly selected object, a keypress, and a confirmation that says the consequence in plain words.
- A server-side dry-run before every call that supports it. A rejected dry-run never proceeds. Exec and port-forward have none.
- Delete, drain and CSR approval also ask for the object's name to be typed.

**Drain** is the one exception to "no bulk mutation": one typed confirmation for one node, one audit line per eviction. A refused eviction is never sent again; only the wait for a pod to go away, a read, is repeated.

**Marked contexts (production guard).** The user marks a context in the context picker. A marked context starts with writes off. Typing the context's name turns them on, for that context only, until the context is left or k8rs ends. `--read-only` always wins: under it they cannot be turned on. The marks are kept in `$XDG_CONFIG_HOME/k8rs/marked-contexts` (else `~/.config/k8rs/marked-contexts`), one context name per line. No file means no marks. A file that cannot be read is reported, and every context then counts as marked.

**Audit log:** `$XDG_STATE_HOME/k8rs/audit.log` (else `~/.local/state/k8rs/audit.log`), mode 0600, append-only. Success, failure, refusal and cancel are all written. When the line cannot be written, the write is refused.

**Where writes live:** only in `src/ops.rs`. `disallowed-methods` in `clippy.toml` bans kube's write calls everywhere else.

**Keys, final:** `e` exec, `m` edit, `t` restart, `s` scale, `Delete` delete pod, `u` rollout undo, `o` cordon / uncordon, `i` drain, `w` port-forward, `a` approve CSR.

## Rationale
Every operation already asks before it acts, and the clusters where a mistake is expensive can be marked. A flag needed on every start would soon be typed without thinking. Typing the context's name makes the user read which cluster they are about to change.

## Alternatives
- Writes off by default, turned on by a flag: safer for a first run, but one more step every time.
- One key or a yes/no question to turn writes on in a marked context: too easy to press out of habit.
- Marks inside the kubeconfig: k8rs would have to write a file that holds credentials.

## Consequences
- A context nobody has marked has only the per-operation guard.
- The marks go by context name, so a renamed context loses its mark.
- `marked-contexts` and the audit log join the theme file as files k8rs writes; 005 said the theme file was the only one.
- Not verified: that the API server honours a dry-run on an eviction. The Drain box tries it on kind first.
