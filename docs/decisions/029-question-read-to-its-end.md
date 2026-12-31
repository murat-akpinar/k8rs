# 029 - The question before a file is added is read to its end

_Date: 2026-12-31 · Status: by recommendation, user to review · supersedes the third point of the decision in 027 (at most 5 names)_

## Context
Of a longer list only 5 names were shown (2 token files and 3 programs with both), then `+2 more`. The author of the file chooses the names and so what is hidden: two harmless `tokenFile` entries hid `~/.ssh/id_rsa`.

## Decision
- The question names every program and every `tokenFile`. When it is higher than the window, `j/k` or `↓/↑` moves through all of it, the warning at its end included.
- `⏎ add it` is offered, and works, only once every row was on the screen, and then after the second of decision 027. Until then the border says `j/k read to the end`.
- A row counts as read when it was drawn. Keys that come between two draws never move past the last drawn row, and nothing counts in a window that is too small.

## Alternatives
- `g/G` to jump to the end: the rows between would not have been on the screen.
- Name the ones outside the directory of the file first: a directory can be the home directory, and a program has no such order.
- Refuse a file with many of them: a kubeconfig for many clusters is made that way.

## Consequences
- A file with hundreds of programs takes as many key presses, or one that is held down. `Esc` leaves at any time.
- That a row was on the screen does not say that it was read.
