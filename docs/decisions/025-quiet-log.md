# 025 - A quiet log is opened again

_Date: 2026-12-29 · Status: accepted (2026-12-29)_

## Context
A followed log uses the watch client, whose read timeout is 295 s. A container that wrote nothing for that long ended the view with "the connection to the API server dropped", and with all containers it ended the others too.

## Decision
- When a followed stream reaches the read timeout, `stream_logs` opens it again without a word, from the time of its newest line (`sinceTime`). `sinceTime` has whole seconds, so lines up to that newest time are skipped.
- Without a line yet, the first request is sent again; its `sinceSeconds` grows by the time that passed.
- Before that, the pod is listed by its name. Another container ID, or no pod, ends the read, so that a new run never passes for the old one. When the pods may not be listed (403), the log is opened without this check.
- A line without a time stamp ends the read at the timeout as before: which lines are old could not be told.
- A refusal while opening again (403, 401, 429, 5xx) is shown with its own reason; every other failure as a dropped connection.

## Rationale
The new request is the proof that the server is still there. It costs two requests per container and 295 s of silence.

## Alternatives
- A client of its own with TCP keepalive and no read timeout: notices a dead server sooner, but kube 5.3.0 has no setting for it. The client would have to be built by hand, with kube's proxy handling copied and `hyper-util` and `hyper-timeout` as direct dependencies.

## Consequences
- A dead connection is still noticed only after 295 s, and up to 10 s more for the answer about the pod.
- The last lines of a run that ended while the connection was dead are not read; the closing line says that it restarted.
- The run compared with is the one of the pod on screen when the read began. If that was a moment behind a restart, a quiet log ends after 295 s with "the container restarted"; `r` goes on.
- If the node's clock was set back, lines older than the newest one shown are left out after the log is opened again.

Adds to 011.
