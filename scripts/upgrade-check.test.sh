#!/usr/bin/env bash
# upgrade-check.sh with stub brains, and the two blocks of docs/going-back.md on a folder made by
# hand. The check passes only when the candidate keeps the release's record, the release refuses
# the upgraded folder, and the written steps take the folder back and forward again.
# The stub brains are written in single quotes, to expand when they run.
# shellcheck disable=SC2016
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0

# brain <name> <body>: a stub brain whose body sees the command as $1.
brain() {
  printf '#!/bin/sh\n%s\n' "$2" >"$work/$1"
  chmod +x "$work/$1"
}

# A release keeps a line a record under each old name. A candidate moves them into brain.db, leaves
# a copy of each file in the archive and a stub under its name, and reads them again when brain.db
# is gone. Each variable set in the stub's environment breaks one of those.
cat >"$work/fake" <<'EOF'
role=$1
shift
D=$BRAIN_HOME/data
mkdir -p "$D"
cd "$D" || exit 1
names='store.db hours.db transcripts.db activity.db verdicts.db index-2.db'
# Written in two halves, so that a record quoting this script does not hold a stub's bytes.
stub='triggermeta_insertedmeta''CREATE TRIGGER meta_inserted: brain has upgraded this record; update brain'

# refuse <name>: a release stops at a stub.
refuse() {
  grep -qs "$stub" "$1" || return 0
  [ -z "${LITTER:-}" ] || touch litter
  [ -z "${SCRIBBLE:-}" ] || echo scribble >>"$1"
  [ -z "${WALSCRIBBLE:-}" ] || echo scribble >>"$1-wal"
  [ -n "${OPENS:-}" ] && return 0
  [ -z "${STRANGE:-}" ] || { echo "segmentation fault" >&2 && exit 139; }
  echo "$1: this database has schema version 999, newer than this brain's 1; update brain" >&2
  exit 1
}

upgrade() {
  [ -f brain.db ] && return 0
  mkdir -p legacy-pre-brain-db
  : >brain.db
  for n in $names; do
    if [ -f "$n" ] && ! grep -qs "$stub" "$n"; then
      cat "$n" >>brain.db
      [ "$n" = "${NOCOPY:-}" ] || [ "$n" = index-2.db ] || {
        k=1
        while [ -e "legacy-pre-brain-db/$n.$k" ]; do k=$((k + 1)); done
        cp "$n" "legacy-pre-brain-db/$n.$k"
      }
    fi
    echo "$stub" >"$n"
  done
  # What was withdrawn since is read from the brain.db set aside.
  [ -n "${NOUNION:-}" ] || grep -h '^left out: ' brain.db.unreadable-* >>brain.db 2>/dev/null
  touch brain.made
}

case $role-$1-${2:-} in
old-index-*)
  refuse store.db
  [ -f store.db ] || echo 'note a1' >store.db
  [ -f activity.db ] || : >activity.db
  [ -f index-2.db ] || echo index >index-2.db
  echo "${HAD:-1 embedded, 0 failed, 0 pending}"
  ;;
old-search-*)
  refuse index-2.db
  [ -z "${LOST:-}" ] || exit 1
  if [ -n "${ANEW_BACK:-}" ] && ls -d legacy-pre-brain-db/before-going-back.* >/dev/null 2>&1; then
    echo '  "id": "b2",'
  elif [ -f index-2.db ]; then
    echo '  "id": "a1",'
  fi
  ;;
old-misses-*) refuse activity.db ;;
old-hours-*)
  refuse hours.db
  [ -z "${NOHOURS:-}" ]
  ;;
old-clients---help) [ -z "${NOCLIENTS:-}" ] ;;
old-clients-add)
  refuse hours.db
  echo "$4 ($3)" >>hours.db
  ;;
old-clients-list)
  refuse hours.db
  cat hours.db
  ;;
old-transcripts-status)
  refuse transcripts.db
  cat transcripts.db
  ;;
old-transcripts-skip)
  refuse transcripts.db
  echo "left out: $3" >>transcripts.db
  ;;
new-index-*)
  upgrade
  echo '1 embedded, 0 failed, 0 pending'
  ;;
new-status-*) upgrade ;;
new-search-*)
  if [ -n "${ANEW_FORWARD:-}" ] && ls brain.db.unreadable-* >/dev/null 2>&1; then
    echo '  "id": "b2",'
  else
    echo '  "id": "a1",'
  fi
  ;;
new-clients-list) grep ' (' brain.db ;;
new-transcripts-status) grep '^left out: ' brain.db ;;
new-transcripts-skip) echo "left out: $3" >>brain.db ;;
*) echo "unrecognized: $*" >&2 && exit 2 ;;
esac
EOF
brain released "exec sh '$work/fake' old \"\$@\""
# candidate <name> <body>: the good candidate, with <body> run first.
candidate() {
  brain "$1" "$2
exec sh '$work/fake' new \"\$@\""
}
candidate good ''
candidate refuses '[ "$1" != index ] || { echo "awaits an upgrade" >&2; exit 1; }'
candidate unembedded '[ "$1" != index ] || { sh '"'$work/fake'"' new index >/dev/null; echo "embeddings skipped"; exit 0; }'
candidate no_status '[ "$1" != status ] || exit 1'
candidate anew '[ "$1" != search ] || { echo "  \"id\": \"b2\","; exit 0; }'
candidate forgets '[ "$1" != search ] || { echo "no notes"; exit 0; }'
candidate reembeds '[ "$1" != index ] || { sh '"'$work/fake'"' new index >/dev/null; echo "2 embedded, 0 failed, 0 pending"; exit 0; }'
candidate drops_clients '[ "$1-$2" != clients-list ] || exit 0'
candidate drops_fences '[ "$1-$2" != transcripts-status ] || exit 0'
candidate drops_beta '[ "$1-$2" != clients-list ] || { sh '"'$work/fake'"' new clients list | grep -v Beta; exit 0; }'
# Each goes wrong only once it has come forward again: brain.db has been set aside.
forward='ls "$BRAIN_HOME"/data/brain.db.unreadable-* >/dev/null 2>&1'
candidate status_after_forward '[ "$1" != status ] || ! '"$forward"' || exit 1'
candidate drops_acme_after_forward '[ "$1-$2" != clients-list ] || ! '"$forward"' || { sh '"'$work/fake'"' new clients list | grep -v Acme; exit 0; }'
candidate paused_after_forward '[ "$1-$2" != transcripts-status ] || ! '"$forward"' || { sh '"'$work/fake'"' new transcripts status; echo "reading sessions: paused"; exit 0; }'
# Its status after coming forward fails the one time the check asks whether reading is paused.
candidate status_fails_last '[ "$1-$2" != transcripts-status ] || ! '"$forward"' || { echo >>"$BRAIN_HOME/asked"; [ "$(wc -l <"$BRAIN_HOME/asked")" -lt 4 ] || exit 1; }'
brain crashes "\"$work/good\" \"\$@\" || exit 1; [ \"\$1\" != search ] || exit 139"

# A release since the upgrade: brain.db is its record, and it made no stub.
brain since 'case $1-${2:-} in
index-*) mkdir -p "$BRAIN_HOME/data" && : >>"$BRAIN_HOME/data/brain.db" && echo "1 embedded, 0 failed, 0 pending" ;;
clients---help) ;;
clients-add) echo "$4 ($3)" >>"$BRAIN_HOME/data/brain.db" ;;
*) exec sh '"'$work/fake'"' new "$@" ;;
esac'

# expect <exit> <what> <candidate> [the check], from the release named by OLD
expect() {
  local got=0
  bash "${4:-$here/upgrade-check.sh}" "$work/${OLD:-released}" "$work/$3" >"$work/out" 2>&1 || got=1
  if [ "$got" != "$1" ]; then
    echo "FAIL: $2 (exit $got)"
    sed 's/^/  /' "$work/out"
    failures=1
  fi
}

# said <words>: the last check failed for this.
said() {
  grep -q "$1" "$work/out" || {
    echo "FAIL: '$1' is not said"
    sed 's/^/  /' "$work/out"
    failures=1
  }
}

expect 0 "a candidate that opens the folder passes" good
said "the way back works"
OLD=since expect 0 "a candidate after a release that already keeps brain.db passes" good
said "there is no way back to walk"
OLD=since expect 1 "and one that loses that release's clients still fails" drops_clients
said "the candidate lost the release's clients"
NOCLIENTS=1 expect 0 "a release with no clients passes" good
HAD='0 embedded, 0 failed, 1 pending' expect 1 "a release that did not embed its note fails" good
expect 0 "a candidate that embeds every note again passes" reembeds
expect 1 "a candidate whose search prints and then crashes fails" crashes
expect 1 "a candidate that refuses the folder fails" refuses
expect 1 "a candidate that cannot embed fails" unembedded
expect 1 "a candidate whose status fails fails" no_status
expect 1 "a candidate that reads the folder anew fails" anew
said "did not keep the release's record"
expect 1 "a candidate that loses the note fails" forgets
said "the candidate does not find the note"
LOST=1 expect 1 "a release that does not find its own note fails" good
said "the release does not find the note it indexed"
expect 1 "a candidate that loses the release's clients fails" drops_clients
said "the candidate lost the release's clients"
expect 1 "a candidate that loses the release's left out folder fails" drops_fences
said "the candidate lost a left out folder"
OPENS=1 expect 1 "a release that opens an upgraded record fails" good
said "the release opened an upgraded folder"
STRANGE=1 expect 1 "a release that fails on the upgraded folder for another reason fails" good
said "failed for another reason"
LITTER=1 expect 1 "a release that makes a file as it refuses fails" good
said "made a file"
SCRIBBLE=1 expect 1 "a release that changes a stub as it refuses fails" good
said "changed a stub"
WALSCRIBBLE=1 expect 1 "a release that writes into a stub's log as it refuses fails" good
said "changed a stub"
NOCOPY=transcripts.db expect 1 "a way back that loses what the release recorded fails" good
said "after going back"
ANEW_BACK=1 expect 1 "a way back that loses the note's id fails" good
said "after going back, the release does not find its note"
NOCOPY=hours.db expect 1 "a way back that loses the release's clients fails" good
said "after going back, the release's clients are gone"
NOHOURS=1 expect 1 "a way back the release cannot read its hours after fails" good
said "after going back, the release cannot read its hours"
NOUNION=1 expect 1 "a way forward that forgets what was withdrawn fails" good
said "after coming forward, left-by-candidate is read"
ANEW_FORWARD=1 expect 1 "a way forward that loses the note's id fails" good
said "after coming forward, the note is not found"
expect 1 "a way forward that loses what the release recorded fails" drops_beta
said "after coming forward, what the release recorded is gone"
expect 1 "a way forward whose status fails fails" status_after_forward
said "after coming forward, the candidate's status fails"
expect 1 "a way forward that loses the release's first clients fails" drops_acme_after_forward
said "after coming forward, the release's clients are gone"
expect 1 "a way forward that pauses sessions fails" paused_after_forward
said "after coming forward, reading sessions is paused"
expect 1 "a way forward that cannot say whether sessions are paused fails" status_fails_last
said "after coming forward, transcripts status fails"

block() {
  awk -v heading="## $1" '
    $0 == heading { under = 1; next }
    under && /^## / { exit }
    under && /^```sh$/ { code = 1; next }
    code && /^```$/ { exit }
    code' "$here/../docs/going-back.md"
}
# The doc is what is run: with its steps gone, the check fails.
mkdir -p "$work/copy/scripts" "$work/copy/docs"
cp "$here/upgrade-check.sh" "$work/copy/scripts/"
printf '## Going back\n\nNo steps.\n' >"$work/copy/docs/going-back.md"
expect 1 "a doc with no steps fails" good "$work/copy/scripts/upgrade-check.sh"
said "no steps under"

# steps <going back> <coming forward>: the check, over a doc holding these.
steps() {
  printf '## Going back\n\n```sh\n%s\n```\n\n## Coming forward again\n\n```sh\n%s\n```\n' "$1" "$2" >"$work/copy/docs/going-back.md"
}
steps 'exit 1' true
expect 1 "steps for going back that stop fail" good "$work/copy/scripts/upgrade-check.sh"
said "the steps for going back stopped"
block "Going back" >"$work/real-going-back.sh"
steps "$(cat "$work/real-going-back.sh")" 'exit 1'
expect 1 "steps for coming forward that stop fail" good "$work/copy/scripts/upgrade-check.sh"
said "the steps for coming forward stopped"
block "Coming forward again" >"$work/real-coming-forward.sh"
steps "$(sed 's/ verdicts\.db / /' "$work/real-going-back.sh")" "$(cat "$work/real-coming-forward.sh")"
expect 1 "steps for going back that leave a stub fail" good "$work/copy/scripts/upgrade-check.sh"
said "after going back, verdicts.db is still a stub"

# The two blocks on a folder made by hand.
block "Going back" >"$work/going-back.sh"
block "Coming forward again" >"$work/coming-forward.sh"

# is <file> <text>: the file holds exactly this line, or is not there when the text is "-".
is() {
  local got=-
  [ ! -e "$d/$1" ] || got=$(cat "$d/$1")
  [ "$got" = "$2" ] || {
    echo "FAIL: $1 holds '$got', not '$2'"
    failures=1
  }
}

stub='triggermeta_insertedmeta''CREATE TRIGGER meta_inserted: brain has upgraded this record; update brain'
# A session that read the page of steps or this script keeps the whole of it.
quoting=$(
  echo 'a session that quotes CREATE TRIGGER meta_inserted and "brain has upgraded this record"'
  cat "$here/../docs/going-back.md" "$here/upgrade-check.test.sh"
)

# layout <name>: a data folder as the upgrade leaves it, in $d, its archive in $a.
layout() {
  d=$work/$1
  a=$d/legacy-pre-brain-db
  mkdir -p "$a/store-copies" "$a/store-copies.2" "$a/hours-copies"
  # A stub with a log, and three copies of which the tenth is the newest.
  echo "$stub" >"$d/store.db"
  echo log >"$d/store.db-wal"
  echo log >"$d/store.db-shm"
  echo one >"$a/store.db.1"
  echo two >"$a/store.db.2"
  echo ten >"$a/store.db.10"
  # A record the upgrade never reached, with a copy from a run that was cut.
  echo "$quoting" >"$d/hours.db"
  echo "its log" >"$d/hours.db-wal"
  echo older >"$a/hours.db.1"
  # A stub not yet written back: it is only in the log.
  echo "old pages" >"$d/activity.db"
  echo "$stub" >"$d/activity.db-wal"
  echo activity >"$a/activity.db.1"
  # A stub not yet shrunk: larger than 64 KiB, the pages it dropped still there.
  {
    echo "$stub"
    head -c 100000 /dev/zero
  } >"$d/transcripts.db"
  echo sessions >"$a/transcripts.db.1"
  # A stub with nothing to restore.
  echo "$stub" >"$d/index-2.db"
  echo "$stub" >"$d/verdicts.db"
  echo verdicts >"$a/verdicts.db.1"
  echo first >"$a/store-copies/day"
  echo second >"$a/store-copies.2/day"
  echo hours-day >"$a/hours-copies/day"
  echo a >"$a/store.made"
  echo b >"$a/store.made.2"
  echo new >"$d/brain.db"
  echo log >"$d/brain.db-wal"
  touch "$d/brain.made"
  echo words >"$d/cache.db"
  echo log >"$d/cache.db-wal"
  echo log >"$d/cache.db-shm"
  mkdir "$d/brain-copies"
  echo day >"$d/brain-copies/day"
}

# restored: what going back leaves of the layout.
restored() {
  is store.db ten
  is store.db-wal -
  is store.db-shm -
  is hours.db "$quoting"
  is hours.db-wal "its log"
  is activity.db activity
  is activity.db-wal -
  is transcripts.db sessions
  is index-2.db -
  is verdicts.db verdicts
  is store-copies/day second
  is hours-copies/day hours-day
  is store.made b
  is hours.made -
  is brain.db new
}

# refused <steps> <what> <words>: the block stops, and says so in these words.
refused() {
  if sh "$work/$1.sh" "$d" >"$work/out" 2>&1; then
    echo "FAIL: $2"
    failures=1
  fi
  said "$3"
}

# Commands that fail once, the first time FAIL is what they are given: a copy that is cut leaves
# a part of what it was writing. Each runs the real one wherever this system keeps it.
real_cp=$(command -v cp)
real_mv=$(command -v mv)
mkdir "$work/shim"
cat >"$work/shim/cp" <<'EOF'
#!/bin/sh
for to; do :; done
from=$1
[ "$from" != -R ] || from=$2
if [ "$from" = "${FAIL:-}" ] && [ ! -e "$FAILED" ]; then
  : >"$FAILED"
  if [ -d "$from" ]; then mkdir "$to" && echo sec >"$to/day"; else printf sec >"$to"; fi
  exit 1
fi
exec "$REAL_CP" "$@"
EOF
cat >"$work/shim/mv" <<'EOF'
#!/bin/sh
if [ "$1" = "${FAIL:-}" ] && [ ! -e "$FAILED" ]; then
  : >"$FAILED"
  exit 1
fi
exec "$REAL_MV" "$@"
EOF
chmod +x "$work/shim/cp" "$work/shim/mv"

# cut <steps> <argument>: the block, with the command given that argument failing.
cut() {
  rm -f "$work/failed"
  if PATH="$work/shim:$PATH" REAL_CP=$real_cp REAL_MV=$real_mv FAIL=$2 FAILED=$work/failed sh "$work/$1.sh" "$d" >/dev/null 2>&1; then
    echo "FAIL: $1 did not stop when $2 failed"
    failures=1
  fi
  [ -e "$work/failed" ] || {
    echo "FAIL: $1 never came to $2"
    failures=1
  }
}

# again <steps>: the block run once more goes through.
again() {
  sh "$work/$1.sh" "$d" || {
    echo "FAIL: $1 stopped"
    failures=1
  }
}

layout once
refused coming-forward "coming forward ran on a folder that never went back" "going back has not finished"
is brain.db new
is brain.made ""
is cache.db words
again going-back
restored
# In the archive, where a later delete reaches them.
[ -z "$(ls -d "$d"/before-going-back.* 2>/dev/null)" ] || {
  echo "FAIL: the stubs are set aside outside the archive"
  failures=1
}
aside=$({ find "$a"/before-going-back.* -type f 2>/dev/null || true; } | wc -l | tr -d ' ')
[ "$aside" = 8 ] || {
  echo "FAIL: $aside files set aside, not the 8 of the five stubs"
  failures=1
}
again going-back
restored
# A run with nothing to set aside makes no folder for it.
folders=$({ ls -d "$a"/before-going-back.* 2>/dev/null || true; } | wc -l | tr -d ' ')
[ "$folders" = 1 ] || {
  echo "FAIL: $folders folders set aside, not one"
  failures=1
}

# A copy cut part way, of a file and then of a folder: the next run finishes.
layout cut-file
cut going-back legacy-pre-brain-db/transcripts.db.1
is transcripts.db -
refused coming-forward "coming forward ran when going back stopped half way" "going back has not finished"
is brain.db new
again going-back
restored
layout cut-folder
cut going-back legacy-pre-brain-db/store-copies.2
refused coming-forward "coming forward ran when a copy folder was cut" "going back has not finished: store-copies"
again going-back
restored
# The part a cut copy left is a copy of records: it goes where a later delete reaches it.
[ "$(cat "$a"/before-going-back.*/store-copies.part/day 2>/dev/null)" = sec ] || {
  echo "FAIL: the part of a cut copy is not in the archive"
  failures=1
}

# One stub left is enough to stop coming forward.
layout stub-left
again going-back
echo "$stub" >"$d/verdicts.db"
refused coming-forward "coming forward ran with a stub left" "going back has not finished: verdicts.db"

# A name only like a record's is not taken for its copy.
layout dots
echo stray >"$a/storeXdb.11"
again going-back
is store.db ten

# set_aside: coming forward went through, on $d.
set_aside() {
  is brain.db -
  is brain.db-wal -
  is brain.made -
  # Past sessions' words are in it alone.
  is cache.db words
  is cache.db-wal log
  is cache.db-shm log
  is store.db ten
  set -- "$d"/brain.db.unreadable-*[0-9]
  if [ $# != 1 ] || [ "$(cat "$1" 2>/dev/null)" != new ] || [ "$(cat "$1-wal" 2>/dev/null)" != log ]; then
    echo "FAIL: brain.db is not set aside with its log"
    failures=1
  fi
  set -- "$a"/brain-copies.*/day
  [ -e "$1" ] || {
    echo "FAIL: brain-copies is not in the archive"
    failures=1
  }
}

d=$work/once
a=$d/legacy-pre-brain-db
again coming-forward
set_aside
refused coming-forward "coming forward ran twice" "no upgraded record here"
# A folder that never had an earlier release's files has nothing to come forward from.
d=$work/fresh
mkdir "$d"
echo new >"$d/brain.db"
refused coming-forward "coming forward ran on a folder with no earlier files" "no upgraded record here"
is brain.db new

# Stopped at the first move, at the log's and at the database's: the next run finishes, the log
# beside its database.
for stop in brain-copies brain.db-wal brain.db; do
  layout "forward-$stop"
  again going-back
  cut coming-forward "$stop"
  is brain.db new
  sleep 1.1
  again coming-forward
  set_aside
done

# A record set aside in the same second as the one coming forward sets aside keeps its name.
layout same-second
again going-back
touch -t 203001010000.00 "$d/brain.db"
sec=$(date -r "$d/brain.db" +%s)
echo older >"$d/brain.db.unreadable-$sec"
again coming-forward
is "brain.db.unreadable-$sec" older
[ "$(cat "$d/brain.db.unreadable-$((sec + 1))" 2>/dev/null)" = new ] || {
  echo "FAIL: brain.db is not set aside beside the one already there"
  failures=1
}

# One brain had set aside and taken in before is kept in the archive: the record coming forward
# no longer says it was taken, and the new release would hold it lost. brain writes their names
# with no newline after the last.
layout taken-before
again going-back
for n in 1 2; do
  echo "older $n" >"$d/brain.db.unreadable-$n"
  echo "older log $n" >"$d/brain.db.unreadable-$n-wal"
done
printf 'brain.db.unreadable-1\nbrain.db.unreadable-2' >"$d/brain.made"
again coming-forward
for n in 1 2; do
  is "brain.db.unreadable-$n" -
  is "brain.db.unreadable-$n-wal" -
  if [ "$(cat "$a/brain.db.unreadable-$n" 2>/dev/null)" != "older $n" ] ||
    [ "$(cat "$a/brain.db.unreadable-$n-wal" 2>/dev/null)" != "older log $n" ]; then
    echo "FAIL: record $n, taken in before, is not kept in the archive"
    failures=1
  fi
done
set_aside

# Neither touches a folder it was not written for.
mkdir "$work/elsewhere"
for steps in going-back coming-forward; do
  if sh "$work/$steps.sh" "$work/elsewhere" >/dev/null 2>&1; then
    echo "FAIL: $steps ran on a folder with no upgrade"
    failures=1
  fi
  [ -z "$(ls -A "$work/elsewhere")" ] || {
    echo "FAIL: $steps wrote into a folder with no upgrade"
    failures=1
  }
done

[ "$failures" = 0 ] && echo "upgrade-check.test.sh: ok"
exit "$failures"
