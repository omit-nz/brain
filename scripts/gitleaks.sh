#!/usr/bin/env bash
# Scans the git history of the checkout in the current directory for secrets.
#
# Usage: gitleaks.sh [<base> <head> [<pushed>]]
# With no range, every commit the checkout holds, on every branch it fetched, but not a stash: it is on no
# branch, and one with untracked files is a commit of three parents. With one, only the
# commits base..head: a pull request's own, so a leak pushed on another branch does not fail it.
# <pushed> is the full id head must be: a merge checked out late can lack the newest commits.
#
# A merge of three or more parents cannot be read. In a range any such merge is refused. With no range only
# one that origin/main holds is, so a side branch does not fail every run: one outside main is named and
# passed over, so a leak it adds itself goes unseen until a range or main holds it. No origin/main fails.
#
# gitleaks exits 0 when git cannot read what it was asked for, and when there was nothing to scan. Here
# both fail, as does a checkout without its whole history, or one git can name no top folder for.
#
# GITLEAKS names a gitleaks binary to use; without it the pinned release is fetched.
set -euo pipefail

refuse() {
  echo "gitleaks.sh: $1" >&2
  exit 1
}

if [ $# -gt 0 ] && { [ $# -lt 2 ] || [ $# -gt 3 ] || [ -z "$1" ] || [ -z "$2" ] || [ -z "${3-unset}" ]; }; then
  echo "usage: gitleaks.sh [<base> <head> [<pushed>]]" >&2
  exit 2
fi
shallow=$(git rev-parse --is-shallow-repository) || refuse "not a git repository here"
[ "$shallow" = false ] || refuse "the checkout is shallow, so commits are missing from it"
top=$(git rev-parse --show-toplevel) || refuse "git cannot say the top folder of the checkout here"

# commit <revision>: its full id, since gitleaks splits what git log is asked for at each space. A base
# that was force pushed away is on no branch, so the checkout does not bring it.
commit() {
  git rev-parse --verify -q --end-of-options "$1^{commit}" || refuse "the checkout holds no commit $1"
}
commits=(--exclude=refs/stash --all)
if [ $# -gt 0 ]; then
  base=$(commit "$1")
  head=$(commit "$2")
  [ "${3:-$head}" = "$head" ] || refuse "the head checked out is $head, not $3 as pushed"
  commits=("$base..$head")
fi
count=$(git rev-list --count "${commits[@]}")
[ "$count" != 0 ] || refuse "nothing to scan in ${commits[*]}"
# Where a merge of three or more is refused. The full name, since a tag can be called origin/main too.
refused=("${commits[@]}")
if [ $# = 0 ]; then
  main=$(git rev-parse --verify -q "refs/remotes/origin/main^{commit}") \
    || refuse "the checkout holds no origin/main, so what main holds cannot be told"
  refused=("$main")
fi

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
if [ -z "${GITLEAKS:-}" ]; then
  GITLEAKS=$("$(dirname "$0")/fetch-gitleaks.sh" "$stage")
fi

# A merge commit is compared with git's own merge of its parents, so only what the merge itself changed is
# read, not again what it brings in. A conflict settled by keeping one side's lines shows nothing: a leak
# in them is reported at the commit that added it, which a range may leave out and the whole history does
# not.
# --topo-order guards older git alone (2.47 needs it, 2.49 does not): there git log forgets the parents of a
# commit it has shown, and a merge shown after one of its own ancestors, as dates alone can order them, would
# be compared without its merge base.
# --text reads a file git would call binary. The top folder is named because .gitleaksignore is read there.
found=0
"$GITLEAKS" git --redact --no-banner --no-color --ignore-gitleaks-allow \
  --log-opts="--diff-merges=remerge --topo-order --text --full-history ${commits[*]}" \
  "$top" 2>"$stage/log" || found=$?
cat "$stage/log" >&2
if grep -q ' ERR ' "$stage/log"; then
  refuse "git could not read every commit it was asked for"
fi
# git makes no such merge of three or more, so what one of those changes itself was not read.
if [ $# = 0 ]; then
  outside=$(git rev-list --min-parents=3 "${commits[@]}" --not "$main")
  if [ -n "$outside" ]; then
    echo "gitleaks.sh: passed over outside main, merges of more than two parents whose own changes were not read:" >&2
    echo "$outside" >&2
  fi
fi
[ "$(git rev-list --count --min-parents=3 "${refused[@]}")" = 0 ] \
  || refuse "a merge of more than two parents cannot be read: merge them two at a time"
exit "$found"
