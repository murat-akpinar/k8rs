# A ready Linux binary on the release

_2027-01-01 · decision 033 · v2.0.0_

| What | How | Result |
|---|---|---|
| Build | `release-binary` started by hand for `v2.0.0` ([run](https://github.com/murat-akpinar/k8rs/actions/runs/53050473891)) | passed; the workflow checks that the file is static and says `k8rs 2.0.0` |
| Download | `releases/latest/download/k8rs-x86_64-unknown-linux-musl.tar.gz`, 10.7 MB | about 2 seconds |
| SHA-256 | `sha256sum -c` | `OK`, `4a1691affcc7de363627f2c1986184785690a461429c30944d0b387ba2b8a6ee` |
| Start | `k8rs --read-only --context kind-k8rs` in tmux, 120×36, Arch Linux | Overview and Pods drawn, connected |
| Install text | the block of `README.md` run as it is in an empty home; the block of `README_TR.md` is the same | exit 0, `k8rs 2.0.0` |

Not tested: the start of the workflow by a newly published release (only by hand), another distribution, and `cargo binstall`.
