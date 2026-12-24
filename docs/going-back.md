# Going back past the upgrade to brain.db

brain 0.13.2 and earlier keep their records in `store.db`, `hours.db`, `transcripts.db` and `activity.db`. The first start of a later release moves what they hold into `brain.db` and `cache.db`, keeps a copy of each file in `legacy-pre-brain-db/`, and leaves a stub under each old name that every earlier release refuses. So putting an earlier release back is not enough: the old files have to be put back first. These are the steps for that, on one machine. The normal way out of a bad release is still a newer one (`docs/release.md`, Rolling back).

## When the upgrade does not finish

Some damage stops the upgrade at every start, on purpose: a file that reads as whole and is missing a table its release wrote, or, with `brain.db` lost too, a kept copy damaged since it was checked. Nothing is lost. The daemon stays up, says why in its log (`brain did not start, and tries again`; on macOS the log is `~/Library/Logs/brain/daemon.log`), tries again every minute, and installs a newer release that mends it by itself.

To go back instead, take the steps below. They replace only what was stubbed, so a file the upgrade never reached stays as it is. With no `legacy-pre-brain-db` folder nothing was replaced, and the earlier release runs on the data folder as it is. If the earlier release cannot read a file the steps put back, older numbered copies of it are in `legacy-pre-brain-db`.

## What going back loses

Everything the new release recorded after the upgrade, including what you took back with it: a deleted session, a left out folder, sharing off, sessions off, hours off, a declined person. The old files hold those as they were before. All of it stays in `brain.db`, which an earlier release cannot read, and what past sessions said since the upgrade stays in `cache.db`, which no step below deletes (a `brain transcripts reset` made on the earlier release takes words out of it at the next start of the new one, as [Coming forward again](#coming-forward-again) says). Your notes are never written by these steps.

## Before you start

Nothing may write while files are moved.

1. Quit every AI session, and open none until you are done.
2. Stop the daemon and keep it from starting at login: `brain stop` on macOS; on Linux and Windows end `brain daemon` and remove whatever starts it at login.
3. Take brain's hooks and MCP server out of each AI tool, or disable them. Leave them out for as long as you stay on the earlier release: they run the installed brain, which is still the new one.
4. Download the earlier release for your computer from the releases page and unpack it anywhere outside brain's install folder (`brain install-dir`). Run it from there. A brain run from the install updates itself at its daemon's first turn, which brings you forward again at once.

## Going back

The data folder is `~/Library/Application Support/nz.omit.brain` on macOS, `$XDG_DATA_HOME/brain` on Linux (`~/.local/share/brain` when that is not set) and `%LOCALAPPDATA%\omit\brain\data` on Windows, or `data` under `BRAIN_HOME` when that is set. Save this as `going-back.sh` and run `sh going-back.sh "<data folder>"`. It deletes nothing: the stubs it takes out are moved into a `before-going-back` folder in `legacy-pre-brain-db/`, where a later delete still reaches them. If it stops, mend what it says and run it again: it takes up what it did not finish.

```sh
set -eu
cd "$1"
[ -d legacy-pre-brain-db ] || { echo "no legacy-pre-brain-db here: the upgrade replaced nothing" >&2; exit 1; }
# Made at the first file set aside, in the archive, so a later delete still reaches what it holds.
aside=
set_aside() {
  [ -n "$aside" ] || aside=$(mktemp -d legacy-pre-brain-db/before-going-back.XXXXXX)
  mv "$1" "$aside/"
}
# A stub is told by its trigger as SQLite keeps it, in the file or in its log, whatever its size.
# A record that quotes the trigger, its words or this page does not hold these bytes: the
# brackets keep the pattern from matching itself.
stubbed() {
  LC_ALL=C grep -qs 'triggermeta_insertedmeta[C]REATE TRIGGER meta_inserted' "$1" "$1-wal"
}
# The newest copy of a name is the one with the highest number. The name's dots are only dots.
newest() {
  ls legacy-pre-brain-db | grep -E "^$(printf %s "$1" | sed 's/\./\\./g')(\.[0-9]+)?$" | awk -F. '{ print $NF + 0, $0 }' | sort -n | tail -n 1 | cut -d' ' -f2-
}
for name in store.db hours.db transcripts.db activity.db verdicts.db index-2.db; do
  # Only a stub is replaced, or a name a cut run left empty: a file the upgrade never reached is
  # still the old release's own.
  [ ! -e "$name" ] || stubbed "$name" || continue
  for end in '' -wal -shm; do
    if [ -e "$name$end" ]; then set_aside "$name$end"; fi
  done
  copy=$(newest "$name")
  [ -n "$copy" ] || continue
  # Copied beside and then renamed, so a copy cut short is never taken for the file.
  cp "legacy-pre-brain-db/$copy" "$name.part"
  mv "$name.part" "$name"
done
# The old release's daily copies and markers, so it carries them on.
for name in store-copies hours-copies store.made hours.made; do
  copy=$(newest "$name")
  [ -n "$copy" ] && [ ! -e "$name" ] || continue
  if [ -e "$name.part" ]; then set_aside "$name.part"; fi
  cp -R "legacy-pre-brain-db/$copy" "$name.part"
  mv "$name.part" "$name"
done
```

Then run `brain index` with the earlier release, from where you unpacked it. It builds its search index again from your notes; until then a search finds nothing.

`scripts/upgrade-check.sh` runs both blocks of steps on this page. The release runs it on Linux before it is drafted, whenever the release before it keeps no `brain.db`. They have not been run on Windows, where they need a POSIX shell such as Git Bash.

## Coming forward again

If you only start the new release again, it keeps what the earlier one wrote in `legacy-pre-brain-db/`, takes from it only what keeps things from being read or recorded, turns sharing off and says so. A `brain transcripts reset` made on the earlier release is honoured then too, as below.

To take in what the earlier release wrote instead, run this after the steps above, before the new release first starts, with the earlier one stopped. Save it as `coming-forward.sh` and run `sh coming-forward.sh "<data folder>"`; pasted into zsh, which reads `#` as a comment only in a script, its comments are read as commands and `$1` is empty. It refuses a folder those steps have not finished on: a stub left, or a record, a copy folder or a marker not yet put back. If it stops, run it again before the new release starts. Records only the new release could hold then leave the live record. What keeps things from being read or recorded, such as a left out folder or a deleted session, is read back from the record set aside, and sharing is off. What past sessions said since the upgrade is only in `cache.db`, which the steps keep: the new release adds what the earlier one recorded beside it, and leaves out a session either one deleted, what agents said once you unticked them, and what was said before a `brain transcripts reset`. The earlier release records its reset nowhere, so the `transcripts-set-aside-<day>.db` it left in the data folder is what says so: coming forward, or starting the new release again, leaves out every word `cache.db` holds up to the end of the day after that one. Those words are removed from `cache.db`, not moved aside, so no store holds the ones said on the new release afterwards. Each such file counts once, a copy of it in a moved or restored data folder too: brain writes a mark of its own into it, and what was said since is kept at a later start and at a later coming forward. A reset made on the new release leaves a file of the same name, which is told apart and leaves out nothing more. If you removed the earlier release's file, or brain says it cannot read it, run `brain transcripts reset` again once the new release has started.

```sh
set -eu
cd "$1"
[ -d legacy-pre-brain-db ] && [ -e brain.db ] || { echo "no upgraded record here" >&2; exit 1; }
stubbed() {
  LC_ALL=C grep -qs 'triggermeta_insertedmeta[C]REATE TRIGGER meta_inserted' "$1" "$1-wal"
}
# Only after going back: a stub left, or a name not yet given its copy, means the folder is still
# the new release's.
for name in store.db hours.db transcripts.db activity.db verdicts.db index-2.db store-copies hours-copies store.made hours.made; do
  if stubbed "$name" || { [ ! -e "$name" ] && ls legacy-pre-brain-db | grep -qE "^$(printf %s "$name" | sed 's/\./\\./g')(\.[0-9]+)?$"; }; then
    echo "going back has not finished: $name is not the earlier release's own" >&2
    exit 1
  fi
done
# The record's own date names what is set aside; a second any record or log already has, in the
# folder or the archive, is passed over. The second is noted before anything moves, so a run
# after a cut one keeps the files of one record together.
at=$(date -r brain.db +%s)
sec=
if [ -f coming-forward.sec ]; then
  read -r noted sec <coming-forward.sec || true
  [ "$noted" = "$at" ] || sec=
fi
if [ -z "$sec" ]; then
  sec=$at
  taken() {
    for held in "brain.db.unreadable-$sec"* "legacy-pre-brain-db/brain.db.unreadable-$sec"*; do
      if [ -e "$held" ]; then return 0; fi
    done
    return 1
  }
  while taken ||
    { [ -d brain-copies ] && [ -e "legacy-pre-brain-db/brain-copies.$sec" ]; }; do
    sec=$((sec + 1))
  done
  echo "$at $sec" >coming-forward.sec
fi
# In the archive, a later delete still reaches them.
if [ -d brain-copies ]; then mv brain-copies "legacy-pre-brain-db/brain-copies.$sec"; fi
# A record set aside before, whose fences brain.db took in, is kept in the archive too: without
# brain.made, which says it was taken, the new release would hold it lost and pause sessions.
if [ -f brain.made ]; then
  # The last name has no newline after it.
  while IFS= read -r taken || [ -n "$taken" ]; do
    case $taken in brain.db.unreadable-*[0-9]) ;; *) continue ;; esac
    for end in '' -wal -shm; do
      if [ -e "$taken$end" ]; then mv "$taken$end" legacy-pre-brain-db/; fi
    done
  done <brain.made
fi
# cache.db stays: what past sessions said since the upgrade is in it alone.
rm -f brain.made
# The database last: until it has moved, these steps run again.
for end in -shm -wal ''; do
  if [ -e "brain.db$end" ]; then mv "brain.db$end" "brain.db.unreadable-$sec$end"; fi
done
rm -f coming-forward.sec
```

The new release then says it could not read its record and set it aside: that is the file the step above renamed. A record brain had set aside before and already taken in is moved into `legacy-pre-brain-db/` with it.

Then undo what "Before you start" did: start the daemon again and let it start at login (`brain start` on macOS; on Linux and Windows start `brain daemon` as you did before), and put brain's hooks and MCP server back into each AI tool.
