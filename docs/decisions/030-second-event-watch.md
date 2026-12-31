# 030 - A second watch of events, for workloads that cannot create their pods

_Date: 2026-12-31 · Status: by recommendation, user to review_

## Context
When the API server refuses the pods of a workload (a missing service account, a quota, an admission policy), there is no pod and so no row in Problems. Only an event of the controller tells it: `Warning`, `FailedCreate`. The event watch that is always on asks for events of pods only.

## Decision
- A second watch that is always on, with the field selector `type=Warning,reason=FailedCreate`, in the namespaces of the first one and with a store of its own (the newest 1000).
- Read for ReplicaSet, StatefulSet, DaemonSet, Job and ReplicationController of Kubernetes itself. One error row for each kind and name, with its newest event. All lines of the message are kept (up to 400 characters), because a policy engine names its policy only in a later one.
- The row goes when a pod of the same owner, or of a version of the Deployment that had no pod before the first failure, was made at the time of the event or later; when the Job ended; or 20 minutes after the last event. An event that was answered this way is dropped, so it does not come back when that pod is deleted, unless the whole list is read again within the 20 minutes (a new connection, `r`).
- Until the pods are listed there is no such row.

## Rationale
- The API server keeps an event for an hour, so its presence alone does not say that the problem is still there.
- 20 minutes: the queue of the controllers waits 1000 s (16 min 40 s) at most between two tries (`DefaultTypedControllerRateLimiter` of client-go; the Job controller 1 minute), so one that still fails has said it again by then.
- The same second counts as made since: a new namespace often has its service account a moment later than its first workload. One that still fails tells it again within seconds.

## Alternatives
- One watch with a wider selector: a field selector has no "or", and the store of 1000 events would lose those of pods to a noisy workload.
- The status of the workloads (`ReplicaFailure`): three more lists that are always watched, and StatefulSet and DaemonSet do not have it.

## Consequences
- One more connection to the API server. It needs no new permission: `list` and `watch` on events. When it is denied, both are, and Problems says it once.
- Nothing says that a workload does not want its pods any more: one that was deleted or scaled to 0, or a new version that was rolled back, keeps its row for up to 20 minutes.
- An event does not name the Deployment of a ReplicaSet, so it is told by the name. When the only pod of the version before is made again, the row of the refused one goes until its next try.
- A workload that gets only a part of its pods (a quota) and has failed for long loses its row when one of its pods is made again, until its next try is told: up to 16 minutes.
- A CronJob that cannot create its Job gives the same reason and has no row.
