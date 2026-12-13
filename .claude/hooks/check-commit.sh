#!/usr/bin/env bash
# PreToolUse hook: blocks a git commit whose message carries Claude attribution
# or whose title is not Conventional Commits. Reads the tool call JSON on stdin.
# Works on the raw JSON with grep/sed so it needs no jq (Git Bash on Windows).
# Exit 2 blocks the call and sends stderr back to Claude; exit 0 lets it through.

input=$(cat)
commit_re='git([[:space:]]+-[cC][[:space:]]+[^[:space:]]+)*[[:space:]]+commit'

printf '%s' "$input" | grep -qE "$commit_re" || exit 0

if printf '%s' "$input" | grep -qiE 'co-authored-by|generated with \[?claude|claude-session|noreply@anthropic\.com'; then
  echo "Blocked: the commit message contains Claude attribution (Co-Authored-By / Generated with Claude / Claude-Session). Commits go out under the user's git identity only; remove those lines." >&2
  exit 2
fi

# Title: the first line of the message, looked for only after "git ... commit".
# In the JSON a newline arrives as \n and a double quote as \", so a title runs
# until a quote or a backslash. Forms tried in order: heredoc, PowerShell
# here-string, then -m / -am / -m"..." / --message=... / --message "...".
q="'"
bs='\\'
title_chars="[^\"${q}${bs}]*"
pat_heredoc="<<-?${q}?[A-Za-z_]+${q}?${bs}n"
pat_herestring="@(${q}|${bs}\")${bs}n"
pat_m="(-[a-zA-Z]*m[[:space:]]*|--message[=[:space:]]+)(${bs}\"|${q})"

rest=$(printf '%s' "$input" | sed -E "s/.*${commit_re}//")
title_after() { printf '%s' "$rest" | grep -oE "$1$title_chars" | head -n 1 | sed -E "s/^$1//"; }

title=$(title_after "$pat_heredoc")
[ -z "$title" ] && title=$(title_after "$pat_herestring")
[ -z "$title" ] && title=$(title_after "$pat_m")

# No inline message (--amend --no-edit, -F file) or a variable: nothing to check.
[ -z "$title" ] && exit 0
case "$title" in '$'*) exit 0 ;; esac

if ! printf '%s' "$title" | grep -qE '^(feat|fix|docs|chore|refactor|test|perf)(\([a-z0-9._-]+\))?!?: [^[:space:]]'; then
  echo "Blocked: commit title \"$title\" is not Conventional Commits. Use <type>: <description> with type one of feat, fix, docs, chore, refactor, test, perf." >&2
  exit 2
fi

exit 0
