#!/usr/bin/env bash
# Run in a Windows Server Core container, which has no Visual C++ runtime. C:\proof holds:
#   old       the published v0.13.0 folder
#   new       the folder this branch packs
#   updater   the v0.13.0 folder with a debug build of v0.13.0 in it, which takes a test's release key
#   releases  the new folder as a release archive, signed with that key
set -euo pipefail
export TMPDIR=C:/proof/tmp
mkdir -p "$TMPDIR"
cd C:/proof
key=$(cat releases/key.hex)

say() { printf '\n== %s\n' "$*"; }
fail() { echo "FAIL: $*" >&2; exit 1; }
# The exit code Windows gives, in hex: C0000135 is a DLL that was not found.
code() {
  powershell -NoProfile -Command "\$p = Start-Process -FilePath '$1' -ArgumentList '--version' -PassThru -Wait -NoNewWindow; '{0:X8}' -f \$p.ExitCode" | tr -d '\r' | tail -n1
}
# home <folder>: a brain home over a made up vault.
home() {
  mkdir -p "$1/config" "$1/vault" "$1/data/bin"
  printf 'vault = "C:/proof/%s/vault"\nme = "ci"\n\n[usage]\nsend = false\n' "$1" >"$1/config/config.toml"
  printf -- '---\ndate: 2026-01-01\n---\nThe spare key is under the blue pot.\n' >"$1/vault/spare-key.md"
  printf 'The boiler manual is in the hall drawer.\n' >"$1/vault/boiler.md"
  printf 'Tomato seedlings go out after the last frost.\n' >"$1/vault/tomatoes.md"
  export BRAIN_HOME="C:/proof/$1"
}
finds() {
  local said
  said=$("$1" search "where is the spare key" --json)
  echo "$said"
  grep -q '"path": "spare-key.md"' <<<"$said" || fail "$1 does not find the note"
}
note_id() { "$1" search "where is the spare key" --json | grep -o '"id": *"[^"]*"' | head -n1; }

say "This Windows has no Visual C++ runtime"
powershell -NoProfile -Command '(Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion") | Select-Object ProductName, InstallationType, CurrentBuild | Format-List'
for dll in msvcp140 msvcp140_1 vcruntime140 vcruntime140_1; do
  if [ -e "C:/Windows/System32/$dll.dll" ]; then fail "$dll.dll is in System32"; fi
  if cmd //c "where $dll.dll" 2>/dev/null; then fail "$dll.dll is on the PATH"; fi
done
echo "none of the four is in System32 or on the PATH"

say "v0.13.0's brain.exe without its DLLs does not start"
cp -r old bare
rm bare/msvcp140.dll bare/msvcp140_1.dll bare/vcruntime140.dll bare/vcruntime140_1.dll
got=$(code 'C:\proof\bare\brain.exe')
echo "exit code $got"
[ "$got" = C0000135 ] || fail "it was to fail with C0000135"
got=$(code 'C:\proof\old\brain.exe')
echo "with its DLLs: exit code $got"
[ "$got" = 00000000 ] || fail "v0.13.0 as published does not start here"

say "The new folder starts, indexes and answers"
ls -lR new
got=$(code 'C:\proof\new\brain.exe')
echo "exit code $got"
[ "$got" = 00000000 ] || fail "the new brain.exe does not start"
home fresh
said=$(new/brain.exe index)
echo "$said"
grep -q '^3 embedded, 0 failed, 0 pending$' <<<"$said" || fail "the three notes are not embedded"
finds new/brain.exe

say "The library a running brain has loaded"
new/brain.exe daemon >daemon.log 2>&1 &
modules=
for _ in $(seq 30); do
  sleep 2
  finds new/brain.exe >/dev/null
  modules=$(powershell -NoProfile -Command "Get-Process brain | ForEach-Object { \$_.Modules } | ForEach-Object { \$_.FileName }" | tr -d '\r' | sort -u)
  if grep -qi onnxruntime <<<"$modules"; then break; fi
done
grep -iE 'proof|onnxruntime|140' <<<"$modules"
grep -qix 'C:\\proof\\new\\lib\\onnxruntime.dll' <<<"$modules" || fail "no brain loaded the new library"
if grep -qiE '(msvcp|vcruntime)140' <<<"$modules"; then fail "a Visual C++ DLL is loaded"; fi
powershell -NoProfile -Command 'Stop-Process -Name brain -Force'
wait || true

say "The new folder over an installed v0.13.0, by the updater's own renames"
home swapped
cp -r old swapped/data/bin/brain-current
at=swapped/data/bin/brain-current/brain.exe
"$at" index
before=$(note_id "$at")
cp -r new swapped/data/bin/staged
mkdir swapped/data/bin/stash
mv "$at" swapped/data/bin/stash/exe-aside
mv swapped/data/bin/brain-current swapped/data/bin/stash/old
mv swapped/data/bin/staged swapped/data/bin/brain-current
"$at" --version
"$at" index
finds "$at"
[ -n "$before" ] && [ "$(note_id "$at")" = "$before" ] || fail "the note has another id"
echo "the note kept its id"

say "The release's own upgrade check"
bash upgrade-check.sh old/brain.exe new/brain.exe

say "v0.13.0 as published refuses the archive signed with the test's key"
home refused
cp -r old refused/data/bin/brain-current
if refused/data/bin/brain-current/brain.exe update --from-dir 'C:\proof\releases' 2>&1; then fail "it installed it"; fi

say "v0.13.0's own updater installs the new folder"
home updated
cp -r updater updated/data/bin/brain-current
at=updated/data/bin/brain-current/brain.exe
"$at" --version
"$at" index
before=$(note_id "$at")
BRAIN_TEST_RELEASE_KEY=$key "$at" update --from-dir 'C:\proof\releases' 2>&1 || fail "the update failed"
find updated/data/bin -type f
"$at" --version | grep -F "$(new/brain.exe --version)" || fail "the new brain is not in place"
[ "$(cd updated/data/bin/brain-current && find . -type f | sort)" = "$(cd new && find . -type f | sort)" ] || fail "the install is not the new folder"
"$at" index
finds "$at"
[ -n "$before" ] && [ "$(note_id "$at")" = "$before" ] || fail "the note has another id"
echo "the note kept its id"

say "All of it holds"
