#!/bin/sh
# Refuses a commit that adds an arbitrary wait to test code: runs the check brain-repo-rules holds
# unless every staged file is data. A test in a language the check does not read is refused too.
# It reads the files as they are in the checkout.
set -eu

data='\.(csv|json|jsonl|lock|md|plist|png|sql|toml|txt|xml)$'
rules='^crates/brain-repo-rules/'
staged=$(git diff --cached --name-only --no-renames)
[ -n "$staged" ] || exit 0
if printf '%s\n' "$staged" | grep -qE "$rules" || printf '%s\n' "$staged" | grep -qvE "$data"; then
  cargo test --quiet --locked -p brain-repo-rules --test source waits::
fi
