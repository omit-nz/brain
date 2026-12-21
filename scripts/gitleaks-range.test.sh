#!/usr/bin/env bash
# Drives gitleaks.sh over a throwaway repository: a range scan fails on a leak its own commits add,
# passes on a clean range, and passes on a clean range while another branch holds a leak.
#
# GITLEAKS names a gitleaks binary to use; without it the pinned release is fetched once.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

if [ -z "${GITLEAKS:-}" ]; then
  GITLEAKS=$("$here/fetch-gitleaks.sh" "$work/bin")
fi
export GITLEAKS

# A private key's armour and body, put together here so no file in this repository holds one.
dashes=-----
kind="RSA PRIVATE"
word=KEY
body=$(printf 'MIIEowIBAAKCAQEAx%.0s' 1 2 3 4 5 6)
fake_key() {
  printf '%sBEGIN %s %s%s\n%s\n%sEND %s %s%s\n' \
    "$dashes" "$kind" "$word" "$dashes" "$body" "$dashes" "$kind" "$word" "$dashes"
}

repo=$work/repo
git init -q -b main "$repo"
cd "$repo"
git config user.name test
git config user.email test@example.invalid
git config commit.gpgsign false
echo clean >readme.txt
git add readme.txt
git commit -qm base
base=$(git rev-parse HEAD)

# check <name> <want exit: 0 or nonzero> <gitleaks.sh args...>
check() {
  local name=$1 want=$2 got=0
  shift 2
  bash "$here/gitleaks.sh" "$@" >"$work/out" 2>&1 || got=$?
  if { [ "$want" = 0 ] && [ "$got" != 0 ]; } || { [ "$want" != 0 ] && [ "$got" = 0 ]; }; then
    echo "FAIL $name: exit $got" >&2
    cat "$work/out" >&2
    failed=1
  else
    echo "ok $name"
  fi
}

git checkout -qb clean
echo more >>readme.txt
git commit -qam tidy
clean=$(git rev-parse HEAD)
check "a clean range passes" 0 "$base" "$clean"

git checkout -qb leaky "$base"
fake_key >id.pem
git add id.pem
git commit -qm leak
leak=$(git rev-parse HEAD)
check "a leak in the range fails" nonzero "$base" "$leak"
# The leaky branch is still in the repository, outside base..clean.
check "a leak on another branch is outside the range" 0 "$base" "$clean"

exit $failed
