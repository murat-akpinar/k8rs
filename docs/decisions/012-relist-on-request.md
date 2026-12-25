# 012 - A new LIST beside the running watch, on request

_Date: 2026-12-25 · Status: accepted (2026-12-25)_

## Context
After one object that cannot be read, the open stream goes on (011) and only a new LIST can tell whether the object is still missing. A LIST with one such object fails as a whole: against a stub server, 6 of 6 tries in 6 seconds failed. Restarting the watch would therefore stop the updates of every other object until the bad one is fixed.

## Decision
`r` opens a second watcher beside the running one, only for a store that could not read an object. When its LIST is complete it replaces the old watcher; when it fails it is dropped and the old one goes on. Nothing asks for it on its own.

## Rationale
Pressing `r` can clear the note but never makes the screen worse.

## Alternatives
- Restart the watch: least code, but the rows freeze while the object stays unreadable.
- A new LIST after every unreadable object: a full LIST per event of a broken object, and each one fails.
- No key: the note stays until the watch happens to list again.

## Consequences
While the new LIST runs, a store holds its rows twice. It is given up after 60 s, and until then another `r` does nothing. A change that the old watch delivered during the LIST can be undone on screen until the new watch repeats it; if that watch cannot start, until the next LIST. A LIST that fails says nothing; the header stays `◌ data incomplete`. Only the five stores that are always watched have this; the Analysis lists and the Resources table still start over. Uses tokio's `sync::watch`, already compiled in; no new package. Adds to 011.
