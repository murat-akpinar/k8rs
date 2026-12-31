# 2026-12-31: a certificate file that cannot be read to its end

[Back to the index](README.md)

A pipe or an endless file as `certificate-authority`, `client-certificate`, `client-key` or `tokenFile` left the header at `loading`, or filled the memory. Now k8rs looks at the files of the chosen context first and says which field is wrong.

## Tried in the running app

A kubeconfig with a pipe as client certificate and key. No request left the computer for it.

| Step | Result |
|---|---|
| start with it as the only added file | exit 1, `Added files: … (the file of client-certificate in the kubeconfig is not a regular file)` |
| start with it as `$KUBECONFIG` | exit 1, the same sentence |
| pick its context with `kind-k8rs` open, 80×24 and 120×36 | `× error`, the sentence in the block, `Retrying every 30 s` |

## Tests

All in `src/k8s.rs`.

| Test | Checks | Before | After |
|---|---|---|---|
| `a_pipe_in_the_place_of_a_credential_file_does_not_hold_up_a_connection` | a pipe in each of the four fields | failed: no answer in 3 s | passed |
| `a_credential_file_of_more_than_4_mib_is_refused` | 4 MiB + 1 byte is refused, 4 MiB is not | failed: a client was made | passed |
| `a_pipe_in_the_first_added_file_does_not_hold_up_the_start` | the second added file starts | failed: no answer in 3 s | passed |
| `a_pipe_that_the_chosen_context_does_not_use_changes_nothing` | the entry of another context, and a token file beside a token, a password or an `auth-provider` | passed; the `auth-provider` case failed with the first version of the fix (both reviews) | passed |
| `a_token_file_beside_a_login_program_does_not_hold_up_the_start` | the start does not read a token file that the login program stands in for | failed: no answer in 3 s | passed |

## Not tested

| What | Why |
|---|---|
| a network mount that is gone | none here; it takes the path of `gave no answer in 2 s`, whose limit has a test of its own (`a_read_that_never_ends_is_given_up_at_its_limit`) |
| a token file that stops answering while k8rs is open | kube reads it again by itself each minute; the check runs only when k8rs connects |
