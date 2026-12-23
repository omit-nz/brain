#!/bin/sh
# Refuses a commit message that credits an AI tool, or whose subject is no conventional commit.
# Run as a commit-msg hook with the message's file, whichever tool wrote it.
set -eu
export LC_ALL=C

# What git keeps: no comment lines, and nothing from the scissors line down.
message=$(sed -e '/^# -* >8 -*$/,$d' -e '/^#/d' "$1")

vendors='claude|gemini|antigravity|codex|chatgpt|openai|cursor|copilot|aider|windsurf'
# A "Generated with" line starts its line, behind a mark at most, so prose that says what a
# tool generated is left alone.
credit="^co-authored-by:"
credit="$credit|^[^[:alnum:]]*generated (with|by) +\[?($vendors)"
credit="$credit|claude\.ai/code|claude\.com/claude-code|chatgpt\.com/"
credit="$credit|^(claude|codex|gemini|antigravity|cursor|agent)-session:"

if found=$(printf '%s\n' "$message" | grep -iE "$credit"); then
  echo "commit-msg.sh: take out the attribution:" >&2
  printf '%s\n' "$found" >&2
  exit 1
fi

subject=$(printf '%s\n' "$message" | sed -n '/[^[:space:]]/{p;q;}')
types='feat|fix|test|refactor|docs|style|perf|chore|ci|build|revert|spec|plan'
if ! printf '%s\n' "$subject" |
  grep -qE "^(Merge |Revert |fixup! |squash! )|^($types)(\([^()]+\))?!?: +[^ ]"; then
  echo "commit-msg.sh: the subject is not type(scope): summary, with type one of $types:" >&2
  printf '%s\n' "$subject" >&2
  exit 1
fi
