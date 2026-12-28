# 021 - Edit: the diff, the editor file and hidden values

_Date: 2026-12-29 · Status: accepted (diff: user, 2026-12-13; the rest was left to Claude, user, 2026-12-28)_

## Context
Edit (`m`, decision 014) writes an object to a file, opens it in `$EDITOR`, reads it back and shows what would change before anything is sent. The file holds what k8rs hides elsewhere: env values, commands and arguments. Reading the YAML back is settled in 007.

## Decision
- **Diff:** a line diff written by hand (longest common subsequence), a pure function with tests. No crate.
- **Temp directory:** one per edit, made with `std::fs::DirBuilder`, mode 0700, under `$XDG_RUNTIME_DIR`, else under `std::env::temp_dir()`. Its name holds the process id and the time. It is made without `recursive`, so one that already exists is an error and is never used. The file in it has mode 0600.
- **Hidden values:** the file holds the real values, as with `kubectl edit`. Pressing `m` is the explicit reveal, and the help text of the key says so. The diff keeps them hidden until `v`.
- **Kinds:** Deployments, StatefulSets and DaemonSets only. On a pod, `m` edits its owner.

## Rationale
The objects are small, so a simple diff is fast enough, and neither a diff crate nor `tempfile` is among the normal dependencies today. Someone who edits an env value has to see it.

## Alternatives
- The `similar` crate: a new package for one function. Looked at again only if the hand-written diff is measurably slow on a large object.
- The `tempfile` crate: std does the same in a few lines.
- Placeholders in the file, put back when it is read: a wrong match would write a wrong value to the cluster.
- Every kind: most fields of a running pod cannot be changed, and a ConfigMap or a Secret would need a reveal rule of its own.

## Consequences
- Real values are in a file while the editor is open. `$XDG_RUNTIME_DIR` is normally in memory; the fallback may be on disk.
- The directory is removed on every way out that k8rs controls. After SIGKILL or a power cut it stays, readable only by the user.
- Copies the editor makes elsewhere (swap, backup and undo files) are not covered.
- The fallback is the shared temporary directory, which 020 rules out for the login gate. The gate can be made again under the same name later; this directory is made once, and 0700 keeps other users out of it.
- Not verified: that a Deployment, StatefulSet and DaemonSet come back from YAML unchanged. 007 checked a `Pod`; the box that reads the file back tests these.
