# 023 - CronJob writes: suspend, resume, run now

_Date: 2026-12-29 · Status: accepted (2026-12-29)_

## Context
Decision 014 lists the writes k8rs may make, and a write it does not list needs a decision. Phase 8 adds two on a CronJob, which were left out of Phase 6.

## Decision
Added to the operations of 014, under all of its rules (selected object, server-side dry-run, confirmation in plain words, `--read-only`, marked contexts) and the audit lines of 016:

- **Suspend / resume**, key `z`: a patch of `spec.suspend`. The dialog says which of the two it does.
- **Run now**, key `h`: creates one Job from the CronJob's Job template, as `kubectl create job --from=cronjob/<name>` does. The Job has the annotation `cronjob.kubernetes.io/instantiate: manual` and an owner reference to the CronJob with `controller: true`.

`Enter` confirms both; no name is typed, because neither deletes anything.

## Rationale
The owner reference and the annotation are what kubectl v1.37.4 prints with `--dry-run=client -o yaml` (tried on `kind-k8rs`, 2026-12-29). Without `controller: true` the CronJob never cleans the Job up (https://github.com/derailed/k9s/issues/2767).

## Alternatives
- Type the name for run now: it starts real work that cannot be taken back, but it deletes nothing, and the dialog says what starts.
- Suspend and resume only: k8rs would never create an object.
- `R`, or `S` and `R`: easy to mistake for `r` (try again) and `s` (scale).

## Consequences
- k8rs creates an object for the first time. The call stays in `src/ops.rs`.
- No lower-case letter is left for a new key.
- Run now needs the right to `create` `jobs`, suspend and resume the right to `patch` `cronjobs`.
