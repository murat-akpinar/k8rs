# 2027-01-01: three normal states are not red any more

[Back to the index](README.md)

| State | Before | Now |
|---|---|---|
| a Service that no pod matches, in Resources and Waste | `×` | `◷`, because its workload may be at 0 on purpose |
| an Ingress path to such a Service | `×` | `◷`; to a Service that does not exist it stays `×` |
| a pod in the first 5 minutes, or being deleted, that no rule finds a problem with | `× Ready` | `· Ready  False · …` |
| a claim that no pod uses | `× Unused` | `· Unused  True · …` |

## Red, then green

The states were first added to [the normal cluster](2027-01-01-normal-states.md).

| Test | Before the fix |
|---|---|
| `no_normal_state_has_a_red_mark` | red rows for `created`, `starting`, `stopping` and `at-zero` |
| `only_a_pod_that_starts_without_a_problem_is_allowed_to_be_unready` | `['×', '×', '×']` in place of `['×', '·', '×']`; later `·` for `Unknown`, which has to stay `×` |
| the same, with a failing readiness probe (found by the review) | `·`, though Problems has a row for the pod |
| `an_unready_pod_wakes_the_screen_when_it_is_no_longer_new` (found by the review) | `None`: in a quiet cluster the mark would stay `·` after the 5 minutes |
| the tests of Waste, Services and claims | `Error` in place of `Warn`, `× Unused` |

## What stays red

A young pod whose container restarted or cannot start, one older than 5 minutes, one that failed, a pod without a node, a Service whose pods are all unready.

## A trap of the build

`cargo publish --dry-run` builds the copy in `target/package/`, and cargo 1.101 takes that program for the one of the working tree afterwards: `cargo build` said `Fresh` for changed sources, and the end-to-end tests ran the old program. After a dry-run, delete `target/package` and that build output, or run `cargo clean -p k8rs`.
