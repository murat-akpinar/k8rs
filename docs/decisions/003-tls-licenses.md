# 003 - Licenses of the TLS stack

_Date: 2026-12-13 · Status: accepted (2026-12-13) · extends 002_

## Context
Adding kube 5.3.0 with its default features (001: client, rustls-tls, ring) pulls in licenses that the 002 allowlist does not have, so `cargo deny check` fails:
- ISC: ring, rustls-webpki, untrusted
- BSD-3-Clause: subtle, encoding_rs
- CDLA-Permissive-2.0: webpki-root-certs (Mozilla root certificate data)

## Decision
`deny.toml` allows ISC, BSD-3-Clause and CDLA-Permissive-2.0 as well, for every crate.

## Rationale
All three are permissive and come with the TLS stack that 001 already approved. kube's TLS cannot be dropped, and the other backend (openssl) brings its own licenses and a system library.

## Alternatives
- A per-crate exception for webpki-root-certs only — less to allow, but it has to be kept in step as the tree changes.
- kube with openssl-tls — another license set, and a link to the system's OpenSSL.

## Consequences
`cargo deny check` passes with kube in the tree. Any license beyond these is still a question, as in 002.
