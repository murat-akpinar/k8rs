# 026 - Several kubeconfig files

_Date: 2026-12-30 · Status: accepted (the choice was left to Claude, user, 2026-12-30) · adds to 014 and 015_

## Context
Someone who manages remote clusters from one PC often has a kubeconfig file per cluster. Today they must list the files in `$KUBECONFIG` before k8rs starts, and two files that use the same names clash there (decision 015). k8rs should take a file from inside and remember it, without becoming a second place where credentials are kept.

## Decision
The user adds kubeconfig files by their path in the context picker. k8rs remembers only the path, and reads each file alone, as `kubectl --kubeconfig <file>` does.

**Identity**
- A context is its file and its raw name. The same name in two added files is not a clash; the screen shows the file beside the name.
- `$KUBECONFIG`, or else `~/.kube/config`, keeps its merge and the clash rule of 015. That rule holds only there.

**Commands**
- For a context of an added file, the `$` line and the command in the audit log carry `--kubeconfig <path> --context <name>` right after each `kubectl`, with the absolute path. The audit log gets no new column.
- For a context of the user's own kubeconfig that was not its current-context when k8rs connected, they carry `--context <name>`.
- Commands inside a view (`Check it yourself: …`, `Next step to learn`) carry neither.

**Protection**
- A mark (014) stays by name only: a mark on `prod` protects every `prod`.
- A context of an added file is protected when its name is marked, or when it has no exception of its own. So it starts protected, and so does one that comes into the file later.
- An exception is one line `<path><tab><name>` in `unprotected-contexts`, beside `marked-contexts`. Taking the protection off such a context writes only its exception, never the name mark.
- Adding a file first drops old exceptions of its path. When that fails, the file is not added.
- When either file cannot be read, every context counts as protected.

**Credentials**
- The content of a file is never copied, cached or logged, and is read again on every connect. It is no new credential source: it is still the user's kubeconfig.
- A file that others can read gets a warning, not a refusal.
- A file can name a program that logs in (020), as `exec` or as the `cmd-path` of an old auth provider. Adding the file shows the programs, without arguments and environment, and asks once. A program written into the file later is not asked about, as with `~/.kube/config`.

**The list of files**
- `kubeconfigs`, beside `marked-contexts`: one path per line, mode 0600.
- A path is absolute, valid UTF-8, at most 400 characters, and hides no character.
- A file is read only when it is a regular file of at most 4 MiB, and k8rs waits 2 s for it.
- At most 50 files. Of a longer list, edited by hand, the first 50 by path are read and the picker says so.
- A file that is missing or broken is a row that says so. It never blocks the start or the other files.
- `A` adds and `D` removes a file, in the context picker only. `D` leaves the file itself alone, and refuses the file of the connected context.

**Start**
- `$KUBECONFIG` or `~/.kube/config`, as today. When neither exists, or they hold no context: the first added file, by path, that can be read and whose current-context is in it.
- `--context` looks only in the user's own kubeconfig.

One cluster is connected at a time, switched with `x`. The report on kubeconfig certificates reads the file of the connected context only.

## Rationale
Reading a file alone means that k8rs and a pasted command reach the same cluster, whatever the names in other files are. Both flags are needed: `--kubeconfig` alone would use the current-context of the file, not the picked one. They stand right after `kubectl` because the end of a command may belong to another program (`--`, `|`, `&&`).

A file from somebody else is the risky case: its names say nothing about which cluster it reaches, and it can start a program. One question when it is added, and typing the name once per context, cost little against that.

## Alternatives
- Merge added files into `$KUBECONFIG`: equal names would clash and turn writes off (015), which is common for files made by kubeadm.
- Copy the file, or its credentials, into k8rs's own directory: a second place to protect, and old as soon as the login is renewed.
- Marks by file and name instead of by name: every mark that exists would lose its meaning, and a `prod` could be missed.
- Tie an exception to the server address: k8rs would store content of the file.
- A `--kubeconfig` flag: `KUBECONFIG=<file> k8rs` does that today.
- Refuse a file that others can read: kubectl uses it, and the user may not be able to change its mode.
- Several clusters side by side: every view, watch and write would need to say which one it means.

## Consequences
- `kubeconfigs` and `unprotected-contexts` join the files k8rs writes (005, 014).
- A file replaced at the same path keeps its exceptions, although it may name another cluster.
- A file that is added and later also in `$KUBECONFIG` shows twice, and the `$KUBECONFIG` row follows the name marks only.
- At 80 columns the flags can push the verb of a command off the screen. `C` copies all of it.
- A command inside a view, pasted, goes to the default cluster. These commands only read.
- When the current-context is changed in another terminal while k8rs runs, a `$` line without `--context` follows that change.
- If the only added file is the connected one, it can be removed only after adding another, or by hand.
- The limits (4 MiB, 2 s, 50 files, 400 characters) are chosen, not measured.
