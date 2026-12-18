# Going back past the upgrade to brain.db

brain 0.12.0 and earlier keep their records in `store.db`, `hours.db`, `transcripts.db` and `activity.db`. The first start of a later release moves what they hold into `brain.db` and `cache.db`, keeps a copy of each file in `legacy-pre-brain-db/`, and leaves a stub under each old name that every earlier release refuses. So putting an earlier release back is not enough: the old files have to be put back first. These are the steps for that, on one machine. The normal way out of a bad release is still a newer one (`docs/release.md`, Rolling back).

## When the upgrade does not finish

Some damage stops the upgrade at every start, on purpose: a file that reads as whole and is missing a table its release wrote, or, with `brain.db` lost too, a kept copy damaged since it was checked. Nothing is lost. The daemon stays up, says why in its log (`brain did not start, and tries again`; on macOS the log is `~/Library/Logs/brain/daemon.log`), tries again every minute, and installs a newer release that mends it by itself.

To go back instead, take the steps below. They replace only what was stubbed, so a file the upgrade never reached stays as it is. With no `legacy-pre-brain-db` folder nothing was replaced, and the earlier release runs on the data folder as it is. If the earlier release cannot read a file the steps put back, older numbered copies of it are in `legacy-pre-brain-db`.

## What going back loses

Everything the new release recorded after the upgrade, including what you took back with it: a deleted session, a left out folder, sharing off, sessions off, hours off, a declined person. The old files hold those as they were before. All of it stays in `brain.db`, which an earlier release cannot read. Your notes are never written by these steps.

## Before you start

Nothing may write while files are moved.

1. Quit every AI session, and open none until you are done.
2. Stop the daemon and keep it from starting at login: `brain stop` on macOS; on Linux and Windows end `brain daemon` and remove whatever starts it at login.
3. Take brain's hooks and MCP server out of each AI tool, or disable them.
4. Download the earlier release for your computer from the releases page and unpack it anywhere outside brain's install folder (`brain install-dir`). Run it from there. A brain run from the install updates itself at its daemon's first turn, which brings you forward again at once.

## Going back

The data folder is `~/Library/Application Support/nz.omit.brain` on macOS, `~/.local/share/brain` on Linux and `%LOCALAPPDATA%\omit\brain\data` on Windows, or `data` under `BRAIN_HOME` when that is set. Save this as `going-back.sh` and run `sh going-back.sh "<data folder>"`. It deletes nothing: the stubs it takes out are moved into a `before-going-back` folder.

```sh
set -eu
cd "$1"
[ -d legacy-pre-brain-db ] || { echo "no legacy-pre-brain-db here: the upgrade replaced nothing" >&2; exit 1; }
aside=$(mktemp -d before-going-back.XXXXXX)
# The newest copy of a name is the one with the highest number.
newest() {
  ls legacy-pre-brain-db | grep -E "^$1(\.[0-9]+)?$" | awk -F. '{ print $NF + 0, $0 }' | sort -n | tail -n 1 | cut -d' ' -f2-
}
for name in store.db hours.db transcripts.db activity.db verdicts.db index-2.db; do
  # Only a stub is replaced: a file the upgrade never reached is still the old release's own.
  grep -qs "brain has upgraded this record" "$name" "$name-wal" || continue
  for end in '' -wal -shm; do
    if [ -e "$name$end" ]; then mv "$name$end" "$aside/"; fi
  done
  copy=$(newest "$name")
  if [ -n "$copy" ]; then cp "legacy-pre-brain-db/$copy" "$name"; fi
done
# The old release's daily copies and markers, so it carries them on.
for name in store-copies hours-copies store.made hours.made; do
  copy=$(newest "$name")
  if [ -n "$copy" ] && [ ! -e "$name" ]; then cp -R "legacy-pre-brain-db/$copy" "$name"; fi
done
```

Then run `brain index` with the earlier release, from where you unpacked it. It builds its search index again from your notes; until then a search finds nothing.

These steps are run on every release, on Linux, by `scripts/upgrade-check.sh`. They have not been run on Windows, where they need a POSIX shell such as Git Bash.

## Coming forward again

If you only start the new release again, it keeps what the earlier one wrote in `legacy-pre-brain-db/`, takes from it only what keeps things from being read or recorded, turns sharing off and says so.

To take in what the earlier release wrote instead, run this before the new release first starts, with the earlier one stopped. Records only the new release could hold then leave the live record. What keeps things from being read or recorded, such as a left out folder or a deleted session, is read back from the record set aside, and sharing is off.

```sh
set -eu
cd "$1"
[ -d legacy-pre-brain-db ] && [ -e brain.db ] || { echo "no upgraded record here" >&2; exit 1; }
sec=$(date +%s)
for end in '' -wal -shm; do
  if [ -e "brain.db$end" ]; then mv "brain.db$end" "brain.db.unreadable-$sec$end"; fi
done
rm -f brain.made cache.db cache.db-wal cache.db-shm
# In the archive, a later delete still reaches them.
if [ -d brain-copies ]; then mv brain-copies "legacy-pre-brain-db/brain-copies.$sec"; fi
```

The new release then says it could not read its record and set it aside: that is the file the step above renamed.
