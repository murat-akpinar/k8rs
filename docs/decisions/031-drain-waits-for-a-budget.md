# 031 - A drain waits for a budget that is full and tries again

_Date: 2026-12-31 · Status: by recommendation, user to review · supersedes one sentence of 014 ("A refused eviction is never sent again; only the wait for a pod to go away, a read, is repeated.")_

## Context
A budget with room for one pod is the normal case: the second pod of the same workload is refused until the first one's replacement is ready, seconds later. The drain stopped there, and the user had to press `i` again for each pod. `kubectl drain` tries again every 5 seconds without an end.

## Decision
- Only when the API server refuses with 429 and names a budget as the cause, and that budget can be read.
- k8rs then reads the budget of that pod every 5 s. Once it has room there is a new dry-run and, when that is allowed, one eviction.
- At most 5 minutes of waiting and 3 more tries for a pod. Then the drain stops as before.
- No wait for a budget that wants every pod it counts (`desiredHealthy` is not below `expectedPods`): it never has room. What counts is how the budget was before the first pod went: until the replacement of a pod that went is made, a budget with an integer `minAvailable` counts one pod too few and looks the same. The question of the drain says before that it will stop there.
- A budget that cannot be read any more: a missing right or login ends the drain at once, any other failed read is tried again within the 5 minutes. The drain then says that it could not be read, not that it was full.
- `Esc` ends the wait at once: nothing is on its way.
- Every try has its own dry-run and its own lines in the audit log.

## Rationale
Reading first keeps the writes few: the server is asked again only when the answer can be another one. The limits keep one stuck workload from holding the drain open.

## Alternatives
- Send the eviction again every 5 s, as kubectl does: many refused writes in the audit log of the cluster.
- No wait, only a better text: the user does the same by hand.

## Consequences
- Any other refusal, also a 429 without a budget, still ends the drain and is not sent again.
- A drain can take 5 minutes longer for each pod.
- A budget can change while the drain waits, for example when somebody scales the workload up; one that never had room when the drain began is not waited for.
