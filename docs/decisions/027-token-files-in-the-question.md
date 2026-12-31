# 027 - The question before a file is added names its token files too

_Date: 2026-12-31 · Status: by recommendation in an unattended run, user to review · adds to 026_

## Context
A kubeconfig user can have a `tokenFile`: a path of any file of this computer. Its content goes, as the token, to the server that the same kubeconfig names. A file from somebody else can so take `~/.ssh/id_rsa` to a server of its author, without starting a program. Decision 026 asks only about login programs (security review, 2026-12-30).

## Decision
- Before a file is added, the question also names every `tokenFile` in it, once each, by the path of the file that is read: of a link, its target. A file with a `tokenFile` and no program is asked about too.
- A path that leads to no file is told as such and is not shown: a token written into the wrong field reads as a path.
- At most 5 are named, then `+2 more`; with programs in the same file 2, and 3 programs, so the question fits at 80×24.
- As with programs, a `tokenFile` written into the file later is not asked about.

## Alternatives
- Only a `tokenFile` outside the directory of the added file (the recommendation of the box): a kubeconfig that lies in the home directory has `~/.ssh` inside its directory, and a link inside a directory can lead out of it.
- Refuse such a file: kubectl uses it, and some logins are made that way.
- Nothing, as kubectl: the user would not know what adding the file can send.

## Consequences
- A kubeconfig with a harmless `tokenFile` beside it needs a second `Enter`, once.
- Of a longer list the rest is only counted, and the author of the file chooses the order. A box in `docs/todo.md` makes all of it readable.
- `client-key` and the certificates are not named: they are used for TLS and are not sent.
