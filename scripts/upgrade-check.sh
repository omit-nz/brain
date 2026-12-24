#!/usr/bin/env bash
# Starts a candidate on a data folder the last release made, and fails when it does not: a release
# that cannot open what installs already hold stops every one of them when they update. From a
# release that keeps no brain.db, it then takes the folder back by the steps written in
# docs/going-back.md, and forward again.
#   upgrade-check.sh <released brain> <candidate brain>
# Writes only under a temporary folder. It writes the config itself, so no login item is made.
set -euo pipefail

old=${1:?usage: upgrade-check.sh <released brain> <candidate brain>}
new=${2:?usage: upgrade-check.sh <released brain> <candidate brain>}
doc=$(cd "$(dirname "$0")" && pwd)/../docs/going-back.md
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$work"' EXIT
data=$work/brain/data
mkdir -p "$work/brain/config" "$work/vault" "$work/home"
printf 'vault = "%s"\nme = "ci"\n' "$work/vault" >"$work/brain/config/config.toml"
printf -- '---\ndate: 2026-01-01\n---\nThe spare key is under the blue pot.\n' >"$work/vault/spare-key.md"

run() { HOME="$work/home" BRAIN_HOME="$work/brain" "$@"; }

fail() {
  echo "$*" >&2
  exit 1
}

# The id brain gave the note: a brain that drops the release's record and reads the folder anew
# still finds the note, under another id.
note_id() {
  local found
  found=$(run "$1" search "spare key" --json) || return
  grep -o '"id": *"[^"]*"' <<<"$found" | head -n1
}

# says <brain> <words> <command>...: the command succeeds and prints the words.
says() {
  local found brain=$1 words=$2
  shift 2
  found=$(run "$brain" "$@") || return
  grep -qF -- "$words" <<<"$found"
}

# steps <heading>: the sh block under that heading of the doc, which is what is run.
steps() {
  awk -v heading="## $1" '
    $0 == heading { under = 1; next }
    under && /^## / { exit }
    under && /^```sh$/ { code = 1; next }
    code && /^```$/ { exit }
    code' "$doc"
}

steps "Going back" >"$work/going-back.sh"
steps "Coming forward again" >"$work/coming-forward.sh"
for file in going-back coming-forward; do
  [ -s "$work/$file.sh" ] || fail "$doc: no steps under the heading for $file"
done

had=$(run "$old" index)
echo "$had"
# Without a vector from the release there is nothing for the candidate to carry over.
grep -q '^1 embedded, 0 failed, 0 pending$' <<<"$had" || fail "the release did not embed its note: run the job again"
# A release that keeps brain.db made no old files, so there is no way back to them from here.
since_upgrade=
[ ! -e "$data/brain.db" ] || since_upgrade=1
before=$(note_id "$old") || fail "the release does not find the note it indexed"

# What a release records beside its notes. One before 0.9.0 has no clients or hours.
clients=
if run "$old" clients --help >/dev/null 2>&1; then
  clients=1
  run "$old" clients add acme "Acme Ltd"
fi
run "$old" transcripts skip "$work/left-by-release"

# A second note for the candidate to embed: one that cannot load its model still exits 0.
printf 'The boiler manual is in the hall drawer.\n' >"$work/vault/boiler.md"
made=$(run "$new" index)
echo "$made"
grep -q '^[1-9][0-9]* embedded, 0 failed, 0 pending$' <<<"$made" || fail "the candidate does not embed"
run "$new" status
after=$(note_id "$new") || fail "the candidate does not find the note the release indexed"
[ "$after" = "$before" ] || fail "the candidate did not keep the release's record"
says "$new" "left out: $work/left-by-release" transcripts status || fail "the candidate lost a left out folder"
[ -z "$clients" ] || says "$new" "Acme Ltd" clients list || fail "the candidate lost the release's clients"
if [ -n "$since_upgrade" ]; then
  echo "upgrade check: the candidate opens the last release's data folder; that release keeps brain.db, so there is no way back to walk"
  exit 0
fi

# Withdrawn on the candidate alone.
run "$new" transcripts skip "$work/left-by-candidate"

# Before any step is taken, the release refuses the upgraded folder: it opens no stub, changes
# none and makes no file.
names() {
  local file
  for file in "$data"/*; do
    case $file in *-wal | *-shm) ;; *) echo "${file##*/}" ;; esac
  done
}
# A stub's log too, once it holds anything: a write there changes the stub, though not its file.
stubs() {
  local f
  (
    cd "$data" || exit 1
    for f in store.db hours.db transcripts.db activity.db verdicts.db index-2.db; do
      cksum "$f"
      [ ! -s "$f-wal" ] || cksum "$f-wal"
    done
  )
}
refused() {
  local out
  out=$(run "$old" "$@" 2>&1) && fail "the release opened an upgraded folder: $*"
  grep -q "newer than this brain's" <<<"$out" || fail "the release failed for another reason: $*: $out"
}
had_names=$(names)
had_stubs=$(stubs)
refused search "spare key"
refused index
refused misses
refused transcripts status
[ -z "$clients" ] || refused clients list
# 0.9.0's `index` writes its marker before it meets the stub; the next upgrade files it away.
[ "$(names | grep -vxF store.made)" = "$had_names" ] || fail "the release made a file in an upgraded folder"
[ "$(stubs)" = "$had_stubs" ] || fail "the release changed a stub"

sh "$work/going-back.sh" "$data" || fail "the steps for going back stopped"
# Every name is the release's own again, or gone where it had no copy.
for f in store.db hours.db transcripts.db activity.db verdicts.db index-2.db; do
  ! LC_ALL=C grep -qs 'triggermeta_insertedmeta[C]REATE TRIGGER meta_inserted' "$data/$f" "$data/$f-wal" ||
    fail "after going back, $f is still a stub"
done
run "$old" index
[ "$(note_id "$old")" = "$before" ] || fail "after going back, the release does not find its note"
says "$old" "left out: $work/left-by-release" transcripts status || fail "after going back, a left out folder is read"
if [ -n "$clients" ]; then
  says "$old" "Acme Ltd" clients list || fail "after going back, the release's clients are gone"
  run "$old" hours || fail "after going back, the release cannot read its hours"
fi

# Something only the release records now, then forward again as written.
run "$old" transcripts skip "$work/left-after-going-back"
[ -z "$clients" ] || run "$old" clients add beta "Beta Ltd"
sh "$work/coming-forward.sh" "$data" || fail "the steps for coming forward stopped"
run "$new" index
[ "$(note_id "$new")" = "$before" ] || fail "after coming forward, the note is not found"
for folder in left-by-release left-by-candidate left-after-going-back; do
  says "$new" "left out: $work/$folder" transcripts status || fail "after coming forward, $folder is read"
done
[ -z "$clients" ] || says "$new" "Beta Ltd" clients list || fail "after coming forward, what the release recorded is gone"
run "$new" status || fail "after coming forward, the candidate's status fails"
[ -z "$clients" ] || says "$new" "Acme Ltd" clients list || fail "after coming forward, the release's clients are gone"
sessions=$(run "$new" transcripts status) || fail "after coming forward, transcripts status fails"
! grep -qF paused <<<"$sessions" || fail "after coming forward, reading sessions is paused"
echo "upgrade check: the candidate opens the last release's data folder, and the way back works"
