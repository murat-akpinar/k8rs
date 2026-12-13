---
name: project-setup
description: Performs the initial setup of an empty project - discovery, infrastructure decisions, skeleton and todo list. Run while docs/PROJECT.md is not filled in. No application code is written.
---

# Project setup

This skill makes the project **ready to code**. It writes no application code, not even a hello-world. Code comes later, box by box from `docs/todo.md`.

Order: discovery → decisions → skeleton → todo → first commit. Get the user's approval at the end of every phase; don't move on without it.

## 0. Pre-check
- Files other than the template are expected only in `LICENSE` and `tmp/` (`tmp/reference/` holds notes from an earlier attempt). Anything else: stop and ask.
- Check that `git config user.name` and `git config user.email` are set. If not, stop and ask; never invent an identity.
- Check the tools: `git cliff --version` and `cargo --version`. If one fails, stop and give the install command (`cargo install git-cliff`, rustup for cargo).
- Work stays on `main`. Don't create or rename branches.
- Setup may be resumed after `/clear` or `/compact`: check which steps' outputs already exist (`docs/PROJECT.md` filled, `docs/decisions/`, `Cargo.toml`, `docs/todo.md`, a commit) and continue at the first missing one.

## 1. Discovery
Ask the user one at a time and collect the answers:
- Which language for `docs/`, commit descriptions and status summaries? (Default: English.) Write the answer into the **Language** section of `CLAUDE.md`, replacing the placeholder, translate the labels of the summary format in the **Workflow** section into it, and use that language from here on.
- What are we building, who will use it, what is the core flow?
- What is in v1 scope? More importantly: what is deliberately **not** in v1?
- For each core flow: what will we observe when it works? ("After login the user lands on the dashboard.") Keep asking until every flow has one; this is where acceptance criteria come from.
- Is there source material? If so, ask them to put it in `tmp/` and fill in `tmp/README.md` themselves. `tmp/` is read-only: you read files there but never change them.

Write the answers to `docs/PROJECT.md` and get it approved.

## 2. Decisions
Propose decisions one at a time, with reasoning, and get approval. Each approved decision is written to `docs/decisions/NNN-topic.md` (template: `docs/decisions/000-template.md`).

Order:
1. **Components.** Which modules/files the binary has and why. No component without a reason.
2. **Stack.** Rust toolchain version, crates and their versions. Prefer the simplest option the user knows that fits the project.
3. **Architecture pattern.** Layers, module boundaries, error format, how cluster access and any writes are guarded.
4. **Data.** What is read from the cluster, what is kept in memory, what (if anything) is written to disk.
5. **Dev loop.** Where builds and tests run (this machine or the `ssh ubuntu` test host), how a real cluster (kind) is used for testing, what the build, test and lint commands are.

Write the test, format and lint commands into the **Commands** section of `CLAUDE.md`; no `<filled in during setup>` placeholders may remain there. Fill in the **Components** table and the **Decisions** list in `docs/PROJECT.md`.

## 3. Skeleton
Generate according to the decisions, without application code:
- `Cargo.toml` with the approved crates pinned, and `src/main.rs` containing only an empty `fn main() {}`.

Verify: `cargo build --locked` (after a first `cargo generate-lockfile`) must return without errors.

## 4. todo.md
Have the `architect` agent draft the phases from `docs/PROJECT.md` and `docs/decisions/`, then send the draft to the `plan-reviewer` agent. If it returns FIX, send the findings back to `architect` once; if the revision still fails, show the user both. The draft must satisfy:
- Every box fits in one session and one commit, and has a measurable acceptance criterion derived from the flow's "works when" in `docs/PROJECT.md`.
- A box that depends on or feeds other boxes has `Uses:` and `Produces:` lines with exact names and signatures.
- The first box of Phase 1 is always: the binary builds and runs.
- **The last box of every phase is the security and test closure.** Copy the closure template in `docs/todo.md` and fill in the commands for this project's stack. This box cannot be skipped; the next phase doesn't start until the closure passes.

Show the reviewed draft to the user, take their corrections, then write it.

## 5. First commit
- Fill in `docs/MAP.md` according to the created directories.
- Commit. Commit first, then changelog, then amend.
  ```
  git add -A
  git commit -m "chore: project skeleton"
  git cliff -o CHANGELOG.md
  git add CHANGELOG.md
  git commit --amend --no-edit
  ```
- Identity check: `git log -1 --format='%an <%ae>'` must show the user's identity. (Claude attribution lines are blocked by the `check-commit.sh` hook.)
- Ask before pushing; then `git push`.

Then stop and say: decisions and skeleton are ready, you can `/clear` and start with the first box.
