# Project Map

Bookmarks. Updated in the same commit whenever a file is added, moved or deleted, or a new feature marker is opened. Kept short.

## Directories
- `src/` → Rust sources: `main.rs` (arguments, terminal setup, event loop), `app.rs` (`App` state, `handle_key`), `ui.rs` (`draw`), `theme.rs` (the only place colours live)
- `docs/screens.md` → TUI layout, palette, keys and every state as 120×36 / 80×24 mockups; binding for `src/` screens
- `deny.toml` → `cargo deny check` policy: license allowlist, crates.io only (decision 002)
- `scripts/cluster.sh` → local kind test cluster: `up`, `down`, `seed` (context `kind-k8rs`)

## Feature index
Counterparts of the `--- START FEATURE: <name> ---` markers in the code. To search:
`grep -rn "FEATURE: <name>" --exclude-dir=.git --exclude-dir=.claude --exclude-dir=tmp --exclude-dir=target --exclude-dir=docs --exclude=CLAUDE.md .`

| Feature | Where |
|---|---|
| terminal-lifecycle | src/main.rs |
| key-map | src/app.rs |
| too-small-screen | src/ui.rs |

## Shared helpers
Look here before writing something new. If something already does the job, don't write it again.

| What it does | Where |
|---|---|
| role styles for every flavour, 16-colour fallback (`theme`, `truecolor`) | src/theme.rs |
| rounded block with a `─ name` title (`titled_block`) | src/ui.rs |
