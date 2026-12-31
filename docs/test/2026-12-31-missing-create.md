# 2026-12-31: a refused shell or port-forward names the missing right

[Back to the index](README.md)

Finding 7 of [`docs/last-control-2.md`](../last-control-2.md).

Kubernetes v1.37.0 lets a user with only `get` in, then asks for `create` itself (`ensureAuthorizedForVerb` in `pkg/registry/core/pod/rest/authorize.go`). Its 403 holds only the reason of RBAC: nothing, or `RBAC: …` when a role could not be read.

## Tried in the running app

On `kind-k8rs` (v1.37.0): a ServiceAccount with `view` and a Role with only `get` on `pods/exec` and `pods/portforward`, in an own namespace `k8rs-getonly`, deleted afterwards. The same at 80×24 and 120×36.

| Step | Seen in the dialog and in the audit log |
|---|---|
| `e`, Enter | `Not allowed: your user needs create on pods/exec.` |
| `w`, `8080`, Enter | `Not allowed: your user needs create on pods/portforward.` |

`kubectl exec` and `kubectl port-forward` name the same right for this user.

## Tests

| Test | Checks | Before | After |
|---|---|---|---|
| `a_refusal_that_names_no_right_is_the_missing_create` | an empty reason and an `RBAC:` one, for both; the 403 of a policy keeps its own text | failed: `pods "web-1" is forbidden: ` | passed |
