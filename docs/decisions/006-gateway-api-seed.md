# 006 - Gateway API seed

_Date: 2026-12-17 · Status: accepted (2026-12-17)_

## Context
The Resources screen, the listing decision and Phase 4b all count three Gateway API kinds (GatewayClasses, Gateways, HTTPRoutes). A kind cluster has none of their CRDs, so a test needs them installed, and the YAML lives on github.com.

## Decision
`scripts/cluster.sh seed-extra` installs the standard-install YAML of one Gateway API release, fetched from the kubernetes-sigs/gateway-api releases on github.com. `unseed-extra` removes it. The release version and the sha256 of the file are pinned in `scripts/cluster.sh`; a download that does not match the sha256 is refused. Only these two commands fetch it, and only for the `kind-k8rs` context. k8rs itself never fetches anything.

## Rationale
The kinds can only be tested and screenshot against real CRDs. A pinned version with a checked hash keeps the seed reproducible and a changed upstream file from being applied unseen.

## Alternatives
- Hand-written CRDs in the repo — drift from the real ones and a long file to keep up.
- Drop the Gateway API kinds — rejected: the three kinds stay in the Resources screen and Phase 4b.

## Consequences
`seed-extra` needs network access to github.com. Raising the version is one edit of the version and the sha256 in `scripts/cluster.sh`. The "not installed" state is tested on a cluster where `unseed-extra` has run.
