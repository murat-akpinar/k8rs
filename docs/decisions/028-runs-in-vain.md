# 028 - A login program that runs in vain is stopped, and a failed list waits longer each time

_Date: 2026-12-31 · Status: by recommendation, user to review · adds to 011 and 020_

## Context
kube asks for the login before it connects. A login that is over at once, or that comes after the limit of a call, is never kept, so every try of a watch, a drain or a port-forward runs the program, whatever the server answers. Tried with a server that answers 503, one that answers 401 without a `code` in the body, and one that closes the connection: about 230 runs in a minute, without an end. A login that is good for a while runs nothing in that time.

The rate came from another fault, which every user has: kube-runtime says `Init` before each LIST, and that resets its backoff, so a watch whose LIST fails asked again about every second for as long as the server was away.

## Decision
- A LIST that failed restarts the watch after the backoff of decision 011, which outlives it: 0.8 s at first, 30 to 60 s at the cap. A watch that held for more than 10 s after its first list begins with the short wait again.
- The helper of decision 020 notes each run as one byte in the file `runs` of the gate. After 5 failures in a row of one watch, or of the calls for writes, that each came after a run, the gate closes. For a watch this is the notice `Login needed. …` and `r`; for a write it is the next write key. A failure without a run, or one 10 minutes after the last, begins the count anew; so does a call for a write that goes well. Failures at the same moment count once. An answer of the server that is not about the login, such as a 409 or 422, does not count. The kinds of Resources share one count, because the watch of a kind ends at each failure and the timer starts another; `r` and another context begin it anew.

## Rationale
What counts is that the program runs, not that the server fails: with a usual login (EKS, GKE) k8rs still comes back by itself after a VPN or network gap, however long it was.

## Alternatives
- Stop after a few failures in a row with any login program: every EKS and GKE user has to press `r` after each gap.
- Only the longer waits: 5 to 11 watches still run the program every 30 to 60 s, without an end.

## Consequences
- After a long outage the lists may come back up to 60 s after the server does.
- The notice speaks of the login also when the server is what fails; the command in it shows the reason.
- One kind that always fails can close the gate for all watches, but only with a login that is over at once.
- Known limit: a proxy that answers each WATCH with an empty 200 makes kube-runtime connect again without an event or a wait, so nothing is counted. This is older and not only about logins.
- Known limit: when the byte cannot be written (full disk, without `$XDG_RUNTIME_DIR`), the runs are not counted. Refusing to run would block a login that works.
- A program that gives out a login in its last minute counts like one whose login is over; the cost is one `r`. So do logins of about 5 minutes when each try hangs until its limit of 295 s: the notice comes after about half an hour.
- The first load still runs the program every 30 s while the server is away, as decided before.
