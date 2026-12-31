# 2026-12-31: eight texts that were not quite true

[Back to the index](README.md)

From finding 17 of the last control. An agent on Fable read all nine again; the ninth, `it was killed; the code does not say by whom`, is true and stays.

| Where | Before | Now |
|---|---|---|
| owner of a pod without a controller | none · nothing starts it again | none · nothing replaces it |
| after a delete | lab/web-1 was deleted | lab/web-1 is being deleted |
| check step of a scale | no word of the HPA | the line of the first step |
| Ingress without an address | No address yet: no controller has taken it. | No address yet. |
| NetworkPolicy | not limited · nothing allowed | not limited by this policy · this policy allows nothing |
| Waste, a Service without pods | Correct its selector, or remove the Service if nothing uses it. | Nothing if scaled to 0. Else fix its selector, or remove it. |
| restart of a DaemonSet | a few nodes at a time | one node at a time, unless `maxUnavailable` allows more |
| scale, the number changed | has 1 pods set now | has 1 pod set now |

## Tried in the running app

On `kind-k8rs` (v1.37.0), at 80×24 and 120×36, without a write: the owner in the popup of a pod, the NetworkPolicy, the Ingress, the restart of `kindnet` and the check step of a scale of `lab/web` (dry-run, then `Esc`; its number and generation stayed the same). The texts after a delete, of a number that changed and of an orphan Service in Waste are only tested.

## Tests

The expectations of the tests that had the old words were changed on purpose; each failed with the old text first.

| Test | Checks | Before | After |
|---|---|---|---|
| `the_check_of_a_scale_repeats_what_the_hpa_does` | the line of the HPA in the check step, at 80×24 and 120×36, and where it fits only without the empty rows (found by the review) | failed | passed |
| `waste_has_a_row_per_object_with_its_command_and_what_to_do` | the advice is whole at 80 columns too (found by the review: the first new text was cut) | failed | passed |
| `a_number_that_is_one_now_is_told_in_the_singular` | one pod | failed | passed |
| `a_strategy_that_stops_many_pods_at_once_says_so` | one or a few nodes, by number and by percent | failed | passed |
| `a_scale_and_its_number_show_a_name_whole_that_the_title_cuts` | now also with the longest HPA line in the check step: name, sentence and input stay in sight at 80×24 | new part; the first form of the change failed it: the line cut the start of the name, so now it gives way | passed |
| `the_confirmation_of_a_scale_names_its_own_keys` | its `web` has an HPA, so its line is in the picture now | changed on purpose | passed |
