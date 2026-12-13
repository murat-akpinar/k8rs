# Tasks

Rules:
- Every box is finished in one session and one commit. If it's big, split it.
- Every box has at least one measurable acceptance criterion.
- A box that builds on or is used by other boxes says so: `Uses:` names and signatures it relies on, `Produces:` the ones it creates. Each box starts in a fresh session, so this is how it learns its neighbours' names.
- **The last box of every phase is the security and test closure.** It cannot be skipped; the next phase doesn't start until it passes.
- Acceptance commands are bash; run them with the Bash tool (Git Bash on Windows).

## Phase 1: Infrastructure

- [ ] The binary builds and runs
  - Acceptance: `cargo build --locked` exits 0
  - Acceptance: `cargo run -- --help` prints usage and exits 0

- [ ] Phase closure: security and tests
  - Acceptance: tests pass → `<test command>`
  - Acceptance: line coverage ≥ 80% (on changed lines if the stack has a diff-coverage tool, otherwise total) → `<coverage command>`
  - Acceptance: format and lint clean → `<lint command>`
  - Acceptance: dependency scan clean → ``cargo deny check``
  - Acceptance: no secret leaks → empty output from (Phase 1 scans the whole history, later phases start at the last tag):
    `r=$(git describe --tags --abbrev=0 2>/dev/null) && r="$r..HEAD"; git log -p $r -- . | grep -nEi "^\+.*(password|secret|token|api[_-]?key)[a-z_]*[[:space:]]*[:=][[:space:]]*[\"']?[^\$\"'[:space:]<{][^[:space:]]{5,}" | grep -vE 'environ|getenv|process\.env'`
  - Acceptance: `security-reviewer` returns PASS on the files changed in this phase (all of `security.md`, including personal data and deletion); findings are fixed or written to a decision record. Files:
    `r=$(git describe --tags --abbrev=0 2>/dev/null) && r="$r..HEAD"; git log --name-only --format= $r | sort -u`
  - Acceptance: `docs/MAP.md` up to date
  - Acceptance: every `TODO` in code is done or turned into a box → `grep -rn "TODO" --exclude-dir=.git --exclude-dir=.claude --exclude-dir=tmp --exclude-dir=target --exclude-dir=docs --exclude="*.md" .`

## Phase 2: <name>

- [ ] <task>
  - Uses: <e.g. `get_current_user() -> User` from Phase 1>
  - Produces: <e.g. `POST /api/orders`, `create_order(user, items) -> Order`>
  - Acceptance: <measurable criterion>

- [ ] Phase closure: security and tests
  - <Same as the Phase 1 closure box>
