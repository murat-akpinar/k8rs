# 034 - k8rs finds kubeconfig files by itself

_Date: 2027-01-02 · Status: accepted (user, 2027-01-02) · adds to 014, 020, 026, 027 and 029; supersedes the sentences of 026 listed at the end_

## Context
k8rs reads `$KUBECONFIG` or `~/.kube/config`, and the files the user added by path (026). Someone whose `$KUBECONFIG` names a file without a context, and who keeps working files in `~/.kube`, sees none of them. The user asked that plain `k8rs` finds these files and lets them pick, that a directory elsewhere can be named once, and that all contexts can be listed.

## Decision
**What is found**
- The regular files that lie directly in `~/.kube`, and in each directory the user added. Not in directories below them. No extension is needed. A link to a file counts.
- A file is listed when it holds a context. One that cannot be used is listed with its reason only when it looks like a kubeconfig (its text names `clusters` and `contexts`) or when its content cannot be seen (no permission, no answer). Every other file is left out without a word.
- The limits of 026 hold: 4 MiB, 2 s, usable path. At most 200 found files are looked at, and the list says so when there are more.
- A file shows once: as the user's own, else as added, else as found.

**Start**
- `$KUBECONFIG`, or `~/.kube/config`, stays first. When its current-context is in it, k8rs connects to it.
- Otherwise the list of all contexts opens, and nothing is chosen for the user. An own kubeconfig that is broken or cannot be reached is an error, as before.

**Trust**
- A found file is an added file in all else: read alone, its contexts protected, named in every command.
- Before the first connection through a found file that names a login program or a `tokenFile`, the question of 027 and 029 is asked. Yes puts the path on the list of added files, so it is asked once. No connection, retry or flag goes past this.
- A file that others can read gets the warning of 026. One that others can write gets no further rule.
- This goes beyond `.claude/rules/kubernetes.md`, which allows only files the user added inside k8rs. That rule got a line for found files, approved by the user on 2027-01-02.

**`--cluster`**
- A value that starts with `/`, `~` or `.` is a path, everything else a name.
- A path is a file or a directory. It is put on the list of 026 and the list of contexts opens on it. A directory is looked at again at every start; its files are not remembered one by one.
- A name is the same as `--context <name>`. Both look in the own kubeconfig first, then in all other files. When several of those have the name, the list opens and the user picks.

**`D`**
- On a file of an added directory it takes the directory off. On a file found in `~/.kube` it is not offered. On one that was accepted there it takes the answer back.

**`--cluster-list`**
- Prints the number of contexts and files, then for each context its name, type, server and file, and `*` for the one plain `k8rs` connects to. No network call, no login program, no credential; names and addresses are cleaned as on the screen.
- Without any context the exit code is 1.
- The type (`aws eks`, `local kind`, `private`, …) is a guess from the address, the login program and the name. It is for reading only: it never changes the protection or which context is picked.

## Rationale
The list decides less than k8rs did before: no cluster opens that nobody chose. A file is not trusted because it lies in a directory, so what it can start or send is asked about, and the answer is kept in the list that exists already.

## Alternatives
- A value with a `/` is a path: the context names of EKS and OpenShift have one.
- Look into directories below: `~/.kube/cache` can hold very many files.
- Only `*.yaml`, `*.yml` and `config`: the user's file has no extension.
- Remember the files of a directory instead of the directory: a new file would be missed and a deleted one stay as a broken row.
- A file of its own for the answers: a second list to keep in step with the first.
- Merge found files into `$KUBECONFIG`: equal names would clash and turn writes off (015).
- Ask which one is meant also when the own kubeconfig has the name: a backup copy in `~/.kube` would stop every `--context`.
- A key that hides a found file: one more list; moving the file does it.

## Consequences
- A user with only added files gets the list at start, not the first file.
- `~/.kube/config` is the own kubeconfig when `$KUBECONFIG` is not set, and a found, protected file when it is. Its exceptions then count only as a found file.
- A backup of a kubeconfig in `~/.kube` shows its contexts a second time.
- Accepting a file closes contexts of it that were opened before (026, adding drops old exceptions), and takes one of the 50 lines. Adding a directory does the same for every file under it, also for one that was added by itself.
- A login program of a context picked from the list at start has no terminal (020). `--cluster <name>` gives it one, but only once the file was accepted: the first time the list opens with the question, and the connection after it has none.
- A program written later into an accepted file is not asked about, as in 026; one written into a found file is.
- A cluster behind a tunnel on this computer reads as `local`, and a private one behind a name as `remote`: no name is looked up.
- An older k8rs shows an added directory as `is not a regular file`.
- 200 files is chosen, not measured.

## Superseded in 026
- "When neither exists, or they hold no context: the first added file, by path, that can be read and whose current-context is in it."
- "`--context` looks only in the user's own kubeconfig."
- "A file that is added and later also in `$KUBECONFIG` shows twice, and the `$KUBECONFIG` row follows the name marks only." It shows once; the second half stays.
- "The user adds kubeconfig files by their path in the context picker.", "one path per line" and "`A` adds and `D` removes a file, in the context picker only.": also directories, and also with `--cluster`.
- "At most 50 files.": at most 50 lines; a directory is one line, whatever it holds. The texts on the screen keep the word "files".
