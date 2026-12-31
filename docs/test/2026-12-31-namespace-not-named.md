# 2026-12-31: a user of one namespace is told how to name it

[Back to the index](README.md)

A user with a role in one namespace, whose kubeconfig context does not name it, saw `You may not read this cluster` and the advice to ask for a role they already had. Now the block names the namespace that was tried and gives the command that helps.

## Tried in the running app

On `kind-k8rs`, at 80×24 and 120×36: a ServiceAccount with only a RoleBinding to `view` in a namespace of its own, one pod there, and a kubeconfig whose context has no namespace.

| Step | Screen |
|---|---|
| start | `You may not list pods here (403 Forbidden)`, `then namespace default`, the command, `× access denied` |
| the command run in a shell, with `<namespace>` replaced | `Context "onens" modified.` |
| `r` | `● connected`, `scope: ns k8rs-onens`, the pod is in the list |

`C` was pressed in a test only.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `pods_denied_in_the_namespace_too_name_the_one_that_was_tried` | a load with both pod lists denied; a 403 of another read stays as it was | failed: `Denied` | passed |
| `a_user_whose_context_names_no_namespace_is_told_the_line_that_helps` | the block, the header, the `$` line, what `C` copies, no promise of a retry, both sizes | failed: the old block | passed |
| `the_line_that_names_the_namespace_goes_to_the_open_context` | quotes, a name that starts with `-`, no name, a hidden character, an added file | failed: `kubectl cluster-info` | passed |
| `a_long_line_that_names_the_namespace_is_never_cut_in_the_block` | a path of about 100 and a context of 50 characters at 80×24 | failed: the old block | passed |
