# 011 - Restart a watch only when its reconnect fails

_Date: 2026-12-24 · Status: accepted (2026-12-24)_

## Context
kube-runtime resumes a dropped watch from its last resourceVersion and yields nothing when that works, so in a quiet cluster an error already on screen stayed there.

## Decision
`watch_kind` ignores a broken open stream (`WatchFailed` with `ReadEvents`) unless it breaks again within 10 s: the watcher reconnects by itself. When it cannot resume (a refused reconnect, a second quick break, an error inside the stream other than 410), the failure is reported and a new watcher starts after a backoff that outlives it; its LIST clears the error. An object that cannot be read is reported and the open stream goes on. A 403 or 404 still stops the watch. The watch client no longer uses kube's own silent retry of 429, 503 and 504, which would hide an outage for minutes. tokio's `time` feature is enabled for the wait; no new package.

## Rationale
The new LIST is proof that the server answers again, and it is paid once per outage, not once per dropped connection.

## Alternatives
- Restart after every drop: a full LIST every minute behind a load balancer that cuts idle connections.
- Clear the error after a quiet minute: no LIST, but the note goes late and on a guess.

## Consequences
A drop that reconnects at once is no longer shown. An outage costs one full LIST per watched kind. Two limits are accepted:
- A server that answers LIST but keeps refusing WATCH gets a full LIST at every backoff step (30 to 60 s apart at the cap), and the note comes and goes with it. kube-runtime does not say when a watch opened, so the watch alone cannot be retried until it does.
- A reconnect that is accepted and then never answered is not noticed until the 295 s read timeout.

A followed log uses the watch client too, so a 429, 503 or 504 when it opens is shown at once instead of being retried. Adds to 004.
