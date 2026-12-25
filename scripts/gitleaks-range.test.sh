#!/usr/bin/env bash
# Drives gitleaks.sh over a throwaway repository: a range scan fails on a leak its own commits add,
# passes on a clean range, and passes on a clean range while another branch holds a leak. A range git
# cannot read, or with nothing in it to scan, fails: gitleaks itself exits 0 on both.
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

# A pull request or a queue group of several commits: a leak a later commit takes out is still in the range.
git rm -q id.pem
git commit -qm "take the leak out"
echo last >>readme.txt
git commit -qam last
several=$(git rev-parse HEAD)
check "a leak in the first of several commits fails" nonzero "$base" "$several"

# refuses <name> <words> <gitleaks.sh args...>: fails, and for the reason those words name.
refuses() {
  local name=$1 words=$2
  shift 2
  check "$name" nonzero "$@"
  if ! grep -qF "$words" "$work/out"; then
    echo "FAIL $name: does not say: $words" >&2
    cat "$work/out" >&2
    failed=1
  fi
}

# What a force push of the base leaves behind, and what the push event would pass.
gone=1111111111111111111111111111111111111111
refuses "a base the checkout does not hold" "no commit $gone" "$gone" "$leak"
refuses "a head the checkout does not hold" "no commit $gone" "$base" "$gone"
refuses "a base of zeros" "no commit 0000" "${gone//1/0}" "$leak"
refuses "a git option for a base" "no commit --max-count=0" "--max-count=0 $base" "$leak"
refuses "an empty base" usage "" "$leak"
refuses "an empty head" usage "$base" ""
refuses "an empty base and head" usage "" ""
refuses "a range with no commits" "nothing to scan" "$leak" "$leak"
refuses "a range the wrong way round" "nothing to scan" "$leak" "$base"

# gitleaks reads no merge commit's own diff, so a range of merges alone is a scan of nothing.
git checkout -q --detach "$clean"
git merge -q --no-edit "$leak"
merged=$(git rev-parse HEAD)
again=$(git commit-tree -p "$merged" -p "$leak" -m "merge again" "$merged^{tree}")
refuses "a range of merges alone" "nothing to scan" "$merged" "$again"

# A base branch that was force pushed but is still here: the scan goes back to where the two part.
git checkout -q --orphan rewritten "$base"
git commit -qm "base, rewritten"
check "a leak on a head that parted from the base fails" nonzero "$(git rev-parse HEAD)" "$leak"

# A fork's head is on no branch: checkout brings it as a parent of the pull request's merge commit.
git checkout -q --detach "$base"
git merge -q --no-ff --no-edit "$leak"
git update-ref refs/pull/1/merge HEAD
git checkout -q main
git branch -qD leaky
git clone -q "file://$repo" "$work/fork"
cd "$work/fork"
git fetch -q origin +refs/pull/1/merge:refs/remotes/pull/1/merge
check "a leak in a fork's pull request fails" nonzero "$base" "$leak"

# A checkout without its history is not the whole of it.
git clone -q --depth 1 --branch clean "file://$repo" "$work/shallow"
cd "$work/shallow"
refuses "a shallow checkout, for the whole history" shallow
refuses "a shallow checkout, for a range" shallow "$clean" "$clean"

# git failing part way, whatever the reason, is not a pass.
cp -R "$repo" "$work/broken"
cd "$work/broken"
blob=$(git rev-parse "$several:readme.txt")
rm -f ".git/objects/${blob:0:2}/${blob:2}"
refuses "a commit whose file cannot be read" "git could not read" "$base" "$several"

# The download is checked: another archive under the pinned address is neither unpacked nor run.
mkdir "$work/stub" "$work/other"
printf '#!/bin/sh\necho ran >"%s"\n' "$work/ran" >"$work/other/gitleaks"
chmod +x "$work/other/gitleaks"
tar -czf "$work/other.tgz" -C "$work/other" gitleaks
cat >"$work/stub/curl" <<EOF
#!/bin/sh
while [ \$# -gt 0 ]; do
  if [ "\$1" = -o ]; then cp "$work/other.tgz" "\$2"; fi
  shift
done
EOF
chmod +x "$work/stub/curl"
cd "$repo"
(
  unset GITLEAKS
  PATH="$work/stub:$PATH"
  refuses "an archive that is not the pinned one" "did NOT match" "$base" "$clean"
  exit "$failed"
) || failed=1
if [ -e "$work/ran" ]; then
  echo "FAIL an archive that is not the pinned one was run" >&2
  failed=1
fi

exit $failed
