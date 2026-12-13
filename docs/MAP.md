# Project Map

Bookmarks. Updated in the same commit whenever a file is added, moved or deleted, or a new feature marker is opened. Kept short.

## Directories
- `src/` → Rust sources; `main.rs` parses `--help` / `--version`
- `docs/screens.md` → TUI layout, palette, keys and every state as 120×36 / 80×24 mockups; binding for `src/` screens
- `scripts/cluster.sh` → local kind test cluster: `up`, `down`, `seed` (context `kind-k8rs`)

## Feature index
Counterparts of the `--- START FEATURE: <name> ---` markers in the code. To search:
`grep -rn "FEATURE: <name>" --exclude-dir=.git --exclude-dir=.claude --exclude-dir=tmp --exclude-dir=target --exclude-dir=docs --exclude=CLAUDE.md .`

| Feature | Where |
|---|---|
| <feature-name> | <src/file.rs> |

## Shared helpers
Look here before writing something new. If something already does the job, don't write it again.

| What it does | Where |
|---|---|
| <helper> | <src/file.rs> |
