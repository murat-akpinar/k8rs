# 022 - The editor and the terminal: `stty`, `ps`, and Ctrl+C

_Date: 2026-12-29 · Status: taken by recommendation in an unattended run; the user has not reviewed it yet_

## Context
Edit (021) gives the terminal to another program. Three things go wrong without more than `hand_over`:
- Ctrl+C in an editor that leaves the terminal in normal mode goes to the whole process group, so it ended k8rs too, and the file with the real values stayed.
- An editor that dies in raw mode leaves the shell in raw mode after k8rs quits: crossterm takes the mode it finds on the way back for the one to restore.
- SIGTERM to k8rs has to end the editor, also when `EDITOR` is a script that waits for the real one.

std and crossterm can neither read and set the terminal mode, nor signal another process, nor set the foreground process group.

## Decision
- **Ctrl+C and Ctrl+\:** `signal_hook::flag::register_conditional_default` for SIGINT and SIGQUIT. While an editor has the terminal they do nothing to k8rs; at any other time they do what they did before. The helper of a login program (020) ignores both. This adds to 009, which left SIGINT alone.
- **Terminal mode:** the program `stty` (`stty -g` before, `stty <mode>` after), run with an argument vector and `/dev/tty` as its input.
- **Stop:** the processes the editor started are found with `ps -A -o pid= -o ppid= -o pgid=` and ended with `kill -KILL` through a fixed `sh -c` line that gets only process ids. Only those in the editor's own process group: a graphical editor puts its window in another one, and that may hold other files.

## Rationale
All of it is POSIX and on every system that has an editor. No new package.

## Alternatives
- `libc`, `nix` or `rustix` as a direct dependency: `tcsetattr`, `kill` and `tcsetpgrp` directly. Cleaner, and `rustix` is in the tree through crossterm, but a new direct dependency needs the user.
- Ending only the direct child: a wrapper script then leaves its editor in the user's shell.

## Consequences
- Without `stty` the mode is not put back; without `ps` only the direct child is ended. Edit works in both cases.
- An editor that is ended has no chance to save; the directory with its text goes too.
- A program that moved itself to another process group in the same terminal is not ended.
