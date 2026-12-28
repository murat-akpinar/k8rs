# 020 - A login program runs behind k8rs, not directly under kube

_Date: 2026-12-29 · Status: accepted (the choice was left to Claude, user, 2026-12-28)_

## Context
A kubeconfig user can be a program (`exec:`). kube runs it itself: up to three times per client when the client is built, and again inside a request when the token is about to expire (`kube-client-5.3.0/src/client/auth/mod.rs`). It gives the program k8rs's stdin and stderr unless `interactiveMode` is `Never`, waits for it without a limit, and has no setting for either. A renewal keeps the settings the client was built with. So a program that may ask its questions at start would also get the terminal later, under the open TUI.

## Decision
kube is given k8rs as the program: `k8rs --login-program <gate> <program> <arguments>`. The gate is a private directory per connection, under `$XDG_RUNTIME_DIR` or else k8rs's own state directory; never the shared temporary directory, where another user could put files into place. What is in it is what the helper may do:
- `terminal` exists only while k8rs connects at start. Then the helper becomes the program (`exec`), with the terminal.
- `open`: the program may run, with no stdin and no stderr, in a process group of its own, for 60 s at most. A run that gives no login removes `open`, so the watches that wait for the same login do not each open a browser. k8rs removes it too when kube refuses what the program printed. `r` puts it back, and so does a key that asks for a write.
- Without the directory nothing runs, and what runs is ended. It goes when k8rs ends, and when a context is left before it was connected.

## Rationale
It is the only place that covers connecting and renewing alike, without a new package. No token passes through a file or an argument.

## Alternatives
- `interactiveMode: Never` for everything: a program that asks for an MFA code fails at every start.
- An authentication layer of our own in the client: needs `tower` as a direct dependency.
- Building the clients anew when a token runs out: every watch would list again, and a drain or a port-forward would lose its client.

## Consequences
- The arguments of the program are visible in the process list twice, as they are once today. Its `env` stays in the environment.
- The 60 s are for one run. kube runs the program up to nine times to build the three clients, so a slow one without a cache takes longer in all; the screen stays usable, and another context ends it.
- The clients renew their logins separately, so at one moment two runs can fail side by side.
- A program that opens `/dev/tty` by itself can still write there. Reading there stops it, because it is in the background, and it then ends at the limit.
- Only the program itself is killed, not what it started.
- When k8rs is killed (SIGKILL, or Ctrl+C during the login at start) the directory with its empty files stays behind.
- A renewal that only a write asked for closes the gate without the notice on screen; the next write opens it again, and the notice comes with the next failure of a watch.
- When the directory is gone and cannot be made again (`$XDG_RUNTIME_DIR` is removed at the last logout, while k8rs goes on in tmux), `r` connects to the context anew.
- The old `gcp` provider's `cmd-path` is not covered. kube gives it no stdin; it has no limit.
