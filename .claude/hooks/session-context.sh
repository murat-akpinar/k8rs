#!/usr/bin/env bash
# SessionStart hook: prints where the work stands, so a session started fresh,
# after /clear or after /compact begins at the right box. A SessionStart hook's
# stdout is added to Claude's context.

cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0
[ -f docs/todo.md ] || exit 0

# Setup is finished only with the first commit; PROJECT.md is filled in at step 1 already.
if grep -q '<What we are building' docs/PROJECT.md 2>/dev/null || ! git rev-parse -q --verify HEAD >/dev/null 2>&1; then
  echo "Setup not finished (docs/PROJECT.md empty or no commit yet). Run the project-setup skill and continue at its first step whose output is missing; write no code."
  exit 0
fi

box_line=$(grep -n -m1 '^- \[ \]' docs/todo.md | cut -d: -f1)
if [ -z "$box_line" ]; then
  echo "Every box in docs/todo.md is checked. If a later phase is wanted, have architect -> plan-reviewer plan it; otherwise ask what comes next."
  exit 0
fi

if sed -n "${box_line}p" docs/todo.md | grep -q '^- \[ \] <'; then
  echo "The next box in docs/todo.md is still a placeholder: this phase is not planned yet. Have architect -> plan-reviewer plan it before writing code."
  exit 0
fi

echo "Current position (docs/todo.md):"
head -n "$box_line" docs/todo.md | grep '^## ' | tail -n 1
# The box line and its indented acceptance lines.
awk -v n="$box_line" 'NR == n { print; next } NR > n { if ($0 ~ /^  /) print; else exit }' docs/todo.md

changes=$(git status --short 2>/dev/null | head -n 10)
if [ -n "$changes" ]; then
  echo "Uncommitted changes (this box may be in progress):"
  echo "$changes"
fi
exit 0
