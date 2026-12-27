#!/bin/sh
# Refuses a commit that adds an arbitrary wait to test code: runs the check brain-repo-rules holds
# when a staged file could hold one, or is its list. It reads the files as they are in the checkout.
set -eu

code='\.(rs|swift|py|[cm]?[jt]sx?|sh|bash|zsh|bats|psm?1|ya?ml)$'
script='(^|/)[^./]+$'
list='^crates/brain-repo-rules/'
if git diff --cached --name-only --no-renames | grep -qE "$code|$script|$list"; then
  cargo test --quiet --locked -p brain-repo-rules --test source waits::
fi
