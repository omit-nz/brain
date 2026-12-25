#!/usr/bin/env bash
# Scans the git history of the checkout in the current directory for secrets.
#
# Usage: gitleaks.sh [<base> <head>]
# With no range, every commit the checkout holds, on every branch it fetched. With one, only the
# commits base..head: a pull request's own, so a leak pushed on another branch does not fail it.
#
# gitleaks exits 0 when git cannot read what it was asked for, and when there was nothing to scan. Here
# both fail, as does a checkout without its whole history.
#
# GITLEAKS names a gitleaks binary to use; without it the pinned release is fetched.
set -euo pipefail

refuse() {
  echo "gitleaks.sh: $1" >&2
  exit 1
}

# What git log shows of each commit. A merge commit is compared with its first parent, so what the merge
# itself changed is read, however many parents it has. --text reads a file git would call binary.
shown="--diff-merges=first-parent --text"
commits="--full-history --all"
if [ $# -gt 0 ]; then
  if [ $# != 2 ] || [ -z "$1" ] || [ -z "$2" ]; then
    echo "usage: gitleaks.sh [<base> <head>]" >&2
    exit 2
  fi
  commits="$1..$2"
fi

[ "$(git rev-parse --is-shallow-repository)" = false ] || refuse "the checkout is shallow, so commits are missing from it"
if [ $# -gt 0 ]; then
  # A base that was force pushed away is on no branch, so the checkout does not bring it.
  for commit in "$1" "$2"; do
    git cat-file -e "$commit^{commit}" 2>/dev/null || refuse "the checkout holds no commit $commit"
  done
  count=$(git rev-list --count "$1..$2")
  [ "$count" != 0 ] || refuse "nothing to scan in $1..$2"
fi

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
if [ -z "${GITLEAKS:-}" ]; then
  GITLEAKS=$("$(dirname "$0")/fetch-gitleaks.sh" "$stage")
fi

found=0
"$GITLEAKS" git --redact --no-banner --no-color --ignore-gitleaks-allow --log-opts="$shown $commits" . 2>"$stage/log" || found=$?
cat "$stage/log" >&2
if grep -q ' ERR ' "$stage/log"; then
  refuse "git could not read every commit it was asked for"
fi
exit "$found"
