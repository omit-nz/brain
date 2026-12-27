#!/usr/bin/env bash
# Drives gitleaks.sh over a throwaway repository: a range scan fails on a leak its own commits add,
# passes on a clean range, and passes on a clean range while another branch holds a leak. With no range,
# it fails on a leak on any branch, and on a merge of three or more parents only when origin/main holds it.
# A range git cannot read, or with nothing in it to scan, fails:
# gitleaks itself exits 0 on both.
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
# The whole history is read against origin/main, so each checkout it is read in has one.
git update-ref refs/remotes/origin/main "$base"

# check <name> <want: 0, nonzero, leak or unread> <gitleaks.sh args...>
# leak is a nonzero exit in the scanner's own words. A clean scan says "no leaks found", with no colon.
# unread is a merge of three refused, with no leak laid to it.
check() {
  local name=$1 want=$2 got=0 ok=1
  shift 2
  bash "$here/gitleaks.sh" "$@" >"$work/out" 2>&1 || got=$?
  case $want in
    0) [ "$got" = 0 ] || ok=0 ;;
    leak) { [ "$got" != 0 ] && grep -qE 'leaks found: [1-9]' "$work/out"; } || ok=0 ;;
    unread) { [ "$got" != 0 ] && grep -qF 'more than two parents' "$work/out" && ! grep -q 'leaks found: ' "$work/out"; } || ok=0 ;;
    *) [ "$got" != 0 ] || ok=0 ;;
  esac
  if [ "$ok" = 0 ]; then
    echo "FAIL $name: exit $got" >&2
    cat "$work/out" >&2
    failed=1
  else
    echo "ok $name"
  fi
}

# both <name> <want> <base> <head>: the range, then the whole history of a checkout that holds <head> alone,
# as main.
both() {
  check "$1, in a range" "$2" "$3" "$4"
  git branch -qf only "$4"
  git clone -q --single-branch --branch only "file://$repo" "$work/only"
  cd "$work/only"
  git update-ref refs/remotes/origin/main "$4"
  check "$1, in the whole history" "$2"
  cd "$repo"
  rm -rf "$work/only"
  git branch -qD only
}

git checkout -qb clean
echo more >>readme.txt
git commit -qam tidy
clean=$(git rev-parse HEAD)
both "clean commits pass" 0 "$base" "$clean"

git checkout -qb leaky "$base"
fake_key >id.pem
git add id.pem
git commit -qm leak
leak=$(git rev-parse HEAD)
check "a leak in the range fails" leak "$base" "$leak"
# The leaky branch is still in the repository, outside base..clean.
check "a leak on another branch is outside the range" 0 "$base" "$clean"
check "a leak on another branch is in the whole history" leak

# A pull request or a queue group of several commits: a leak a later commit takes out is still in the range.
git rm -q id.pem
git commit -qm "take the leak out"
echo last >>readme.txt
git commit -qam last
several=$(git rev-parse HEAD)
check "a leak in the first of several commits fails" leak "$base" "$several"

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
refuses "a base git reads as an option" "no commit --all" "--all" "$leak"
refuses "an empty base" usage "" "$leak"
refuses "an empty head" usage "$base" ""
refuses "an empty base and head" usage "" ""
refuses "a range with no commits" "nothing to scan" "$leak" "$leak"
refuses "a range the wrong way round" "nothing to scan" "$leak" "$base"

# A merge that changes nothing is still a scan: git reads it, and finds no leak.
git checkout -q --detach "$clean"
git merge -q --no-edit "$leak"
merged=$(git rev-parse HEAD)
again=$(git commit-tree -p "$merged" -p "$leak" -m "merge again" "$merged^{tree}")
check "a range of merges alone passes when they change nothing" 0 "$merged" "$again"

# What a merge commit changes itself, in none of the commits it merges.
git checkout -q -b side "$base"
echo side >>readme.txt
git commit -qam side
side=$(git rev-parse HEAD)
git checkout -q -b other "$base"
echo other >other.txt
git add other.txt
git commit -qm other
other=$(git rev-parse HEAD)
git merge -q --no-commit "$side"
fake_key >id.pem
git add id.pem
git commit -qm "merge, with a file of its own"
both "a leak only a merge commit adds fails" leak "$base" "$(git rev-parse HEAD)"

git checkout -q --detach "$clean"
if git merge -q "$side" >/dev/null 2>&1; then
  echo "FAIL the two sides do not conflict" >&2
  failed=1
fi
fake_key >readme.txt
git commit -qam "merge, with a conflict resolved"
both "a leak in a resolved conflict fails" leak "$base" "$(git rev-parse HEAD)"

git checkout -q --detach "$other"
fake_key >id.pem
git add id.pem
octopus=$(git commit-tree -p "$other" -p "$side" -p "$clean" -m "merge of three" "$(git write-tree)")
git reset -q --hard
both "a leak only a merge of three adds fails" unread "$base" "$octopus"
back=$(git commit-tree -p "$leak" -p "$several" -p "$clean" -m "merge of three" "$leak^{tree}")
check "a leak a merge of three puts back fails" unread "$several" "$back"
# One that only brings in the leak main holds is refused as a merge of three, and main's leak is not laid to it.
git checkout -q --detach "$clean"
git merge -q --no-edit "$leak"
git merge -q --no-edit "$other"
brings=$(git commit-tree -p "$clean" -p "$leak" -p "$other" -m "merge of three" "HEAD^{tree}")
check "a merge of three is not blamed for main's leak" unread "$leak" "$brings"
check "a leak beside a merge of three is still found" leak "$base" "$brings"

# In the whole history a merge of three on a side branch is named and passed over, and the rest of that
# branch is still read. Main holding it, here below its tip and by a second parent, is refused.
git checkout -q --detach "$other"
git merge -q --no-edit "$clean"
three=$(git commit-tree -p "$other" -p "$clean" -p "$base" -m "merge of three" "HEAD^{tree}")
git checkout -q --detach "$three"
fake_key >id.pem
git add id.pem
git commit -qm "leak beside a merge of three"
beside=$(git rev-parse HEAD)
git checkout -q --detach "$clean"
git merge -q --no-ff --no-edit "$three"
holds=$(git rev-parse HEAD)

# history <name> <want> <main> <side>: the whole history of a checkout of those two branches.
history() {
  git init -q "$work/history"
  cd "$work/history"
  git fetch -q "file://$repo" "$3:refs/remotes/origin/main" "$4:refs/remotes/origin/side"
  check "$1" "$2"
  cd "$repo"
  rm -rf "$work/history"
}
git config uploadpack.allowAnySHA1InWant true
history "a merge of three on a side branch passes when there is no leak" 0 "$clean" "$three"
if ! grep -qF "$three" "$work/out"; then
  echo "FAIL a merge of three passed over is not named" >&2
  failed=1
fi
history "a leak beside a merge of three on a side branch is found" leak "$clean" "$beside"
history "the same merge of three on main is refused" unread "$holds" "$clean"
if grep -qF "passed over" "$work/out"; then
  echo "FAIL a merge of three main holds is said to be passed over" >&2
  failed=1
fi
check "a merge of three outside main is refused in a range" unread "$base" "$three"

# A branch brought up to date with main: the leak main holds is not the branch's own.
git checkout -q --detach "$clean"
git merge -q --no-edit "$leak"
check "a leak main brought in by a clean merge is outside the range" 0 "$leak" "$(git rev-parse HEAD)"

# A finding in .gitleaksignore is named by its own commit, and a merge does not report it again.
git checkout -q --detach "$clean"
echo "$leak:id.pem:private-key:1" >.gitleaksignore
git add .gitleaksignore
git commit -qm "allow one finding"
git merge -q --no-edit "$leak"
both "an allowed finding stays allowed when a merge brings it in" 0 "$base" "$(git rev-parse HEAD)"
mkdir sub
cd sub
check "an allowed finding stays allowed from a subfolder" 0 "$base" "$(git rev-parse HEAD)"
cd "$repo"

# A branch that parted while main held a leak, and keeps it in a merge with the main that took it out.
git checkout -q --detach "$leak"
git merge -q -s ours --no-edit "$several"
check "a leak a merge puts back fails" leak "$several" "$(git rev-parse HEAD)"

# The same, when a clock ahead of the others puts the merge after its own parent in the order of dates.
git checkout -q --detach "$leak"
GIT_COMMITTER_DATE="2099-01-01T00:00:00Z" git commit -q --allow-empty -m ahead
ahead=$(git rev-parse HEAD)
git merge -q -s ours --no-edit "$several"
later=$(git commit-tree -p HEAD -p "$ahead" -m "merge again" "HEAD^{tree}")
check "a leak a merge puts back fails, whatever the dates" leak "$several" "$later"

# A file git shows no diff of, by its attributes or by its bytes, is read all the same.
git checkout -q --detach "$base"
echo '*.pem -diff' >.gitattributes
fake_key >id.pem
git add .gitattributes id.pem
git commit -qm attributes
both "a leak in a file marked -diff fails" leak "$base" "$(git rev-parse HEAD)"
git checkout -q --detach "$base"
{
  printf 'a\0b\n'
  fake_key
} >id.dat
git add id.dat
git commit -qm bytes
both "a leak in a binary file fails" leak "$base" "$(git rev-parse HEAD)"

# A comment beside a leak does not excuse it.
git checkout -q --detach "$base"
fake_key | sed 's/$/ # gitleaks:allow/' >id.pem
git add id.pem
git commit -qm allowed
both "a leak with an allow comment fails" leak "$base" "$(git rev-parse HEAD)"

# What is found is never printed: a run's log on a public repository is public. The scanner says what it
# found only when asked to, so it is asked to here.
cat >"$work/verbose" <<EOF
#!/bin/sh
exec "$GITLEAKS" "\$@" --verbose
EOF
chmod +x "$work/verbose"
GITLEAKS=$work/verbose check "a leak said in full fails" leak "$base" "$leak"
if ! grep -q REDACTED "$work/out" || grep -qF "${body:0:16}" "$work/out"; then
  echo "FAIL a leak is printed unredacted" >&2
  failed=1
fi

# A base branch that was force pushed but is still here: the scan goes back to where the two part.
git checkout -q --orphan rewritten "$base"
git commit -qm "base, rewritten"
check "a leak on a head that parted from the base fails" leak "$(git rev-parse HEAD)" "$leak"

# A revision git takes as one commit reaches git log as that commit, never as a commit and an option.
check "a head with an option in its name is scanned" leak "$base" "$leak^{/leak|leak} --grep=none}"

# A fork's head is on no branch: checkout brings it as a parent of the pull request's merge commit.
git checkout -q --detach "$base"
git merge -q --no-ff --no-edit "$leak"
git update-ref refs/pull/1/merge HEAD
git checkout -q main
cp -R "$repo" "$work/broken"
git branch -qD leaky
git clone -q "file://$repo" "$work/fork"
cd "$work/fork"
git fetch -q origin +refs/pull/1/merge:refs/remotes/pull/1/merge
check "a leak in a fork's pull request fails" leak "$base" "$leak"

# The merge checked out can be older than the push it is scanned for: the head it holds must be the one named.
check "the head the event names passes" 0 "$base" "$clean" "$clean"
refuses "a merge older than the head pushed" "not $several" "$base" "$leak" "$several"
refuses "an empty head to compare with" usage "$base" "$clean" ""
refuses "a fourth argument" usage "$base" "$clean" "$clean" "$clean"

# A stash is on no branch. One with untracked files is a commit of three parents.
git clone -q --single-branch --branch clean "file://$repo" "$work/stashed"
cd "$work/stashed"
git update-ref refs/remotes/origin/main HEAD
echo edit >>readme.txt
fake_key >id.pem
git -c user.name=test -c user.email=test@example.invalid stash push -q --include-untracked
check "a stash is outside the whole history" 0

# With no origin/main there is no telling what main holds. A local main or a tag of that name is not it.
git clone -q --single-branch --branch clean "file://$repo" "$work/mainless"
cd "$work/mainless"
git branch main
git tag origin/main
refuses "a whole history with no origin/main" "no origin/main"
check "a range needs no origin/main" 0 "$base" "$clean"

# A checkout without its history is not the whole of it.
git clone -q --depth 1 --branch clean "file://$repo" "$work/shallow"
cd "$work/shallow"
refuses "a shallow checkout, for the whole history" shallow
refuses "a shallow checkout, for a range" shallow "$clean" "$clean"

# Inside .git there is no top folder to name to gitleaks.
cd "$work/fork/.git"
refuses "a folder git can name no top folder for" "top folder" "$base" "$clean"

# Nor is a folder with no repository, or a repository with no commit, the whole of it.
mkdir "$work/plain"
cd "$work/plain"
refuses "a folder that is no repository" "not a git repository here"
git init -q "$work/empty"
cd "$work/empty"
refuses "a repository with no commits" "nothing to scan"

# git failing part way, whatever the reason, is not a pass.
cd "$work/broken"
blob=$(git rev-parse "$several:readme.txt")
rm -f ".git/objects/${blob:0:2}/${blob:2}"
refuses "a commit whose file cannot be read" "git could not read" "$base" "$several"

# The download is checked: another archive under the pinned address is neither unpacked nor run, nor left
# behind. A host the pinned release does not run on is told so before anything is fetched.
mkdir "$work/stub" "$work/other"
printf '#!/bin/sh\necho ran >"%s"\n' "$work/ran" >"$work/other/gitleaks"
chmod +x "$work/other/gitleaks"
tar -czf "$work/other.tgz" -C "$work/other" gitleaks
cat >"$work/stub/curl" <<EOF
#!/bin/sh
echo "\$*" >"$work/asked"
while [ \$# -gt 0 ]; do
  if [ "\$1" = -o ]; then cp "$work/other.tgz" "\$2"; fi
  shift
done
EOF
cat >"$work/stub/uname" <<'EOF'
#!/bin/sh
if [ "$1" = -s ]; then echo "${HOST% *}"; else echo "${HOST#* }"; fi
EOF
chmod +x "$work/stub/curl" "$work/stub/uname"
cd "$repo"
(
  unset GITLEAKS
  export HOST
  PATH="$work/stub:$PATH"
  for HOST in "Darwin arm64" "Linux aarch64"; do
    refuses "a host the pinned release does not run on, $HOST" "set GITLEAKS" "$base" "$clean"
  done
  if [ -e "$work/asked" ]; then
    echo "FAIL a release the host cannot run is fetched" >&2
    failed=1
  fi
  HOST="Linux x86_64"
  refuses "an archive that is not the pinned one" "gitleaks.tgz has SHA-256" "$base" "$clean"
  "$here/fetch-gitleaks.sh" "$work/kept" >/dev/null 2>&1 || true
  if [ -e "$work/kept/gitleaks.tgz" ]; then
    echo "FAIL an archive that is not the pinned one is left behind" >&2
    failed=1
  fi
  for flag in '--connect-timeout 30' '--speed-limit 1000' '--speed-time 60'; do
    if ! grep -qF -- "$flag" "$work/asked"; then
      echo "FAIL a stalled download is not given up: no $flag" >&2
      failed=1
    fi
  done
  exit "$failed"
) || failed=1
if [ -e "$work/ran" ]; then
  echo "FAIL an archive that is not the pinned one was run" >&2
  failed=1
fi

exit $failed
