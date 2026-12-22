#!/usr/bin/env bash
# A running daemon of an old release updates itself to a signed newer one, on Windows.
#   proof.sh <kit> <work> <old version> <new version> <hold brain mcp open: yes or no> <clean: yes or no>
# The kit holds old/ and new/, each one Windows archive as its release names it. clean says that
# this Windows has none of the Visual C++ runtime, and that the new release must need none.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
kit=$1 work=$2 from=$3 to=$4 hold=$5 clean=$6
target=${TARGET:-x86_64-pc-windows-msvc} exe=${EXE:-brain.exe}
bin="$work/home/data/bin" current="$work/home/data/bin/brain-current"
brain="$current/$exe" mcp="$work/mcp"
red=0
say() { printf '\n== %s\n' "$*"; }
pass() { echo "PASS: $*"; }
no() { echo "RED: $*"; red=1; }
fail() { echo "FAIL: $*" >&2; exit 1; }
ps1() { local f=$1; shift; powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$here/$f")" "$@"; }
runtime='msvcp140 msvcp140_1 vcruntime140 vcruntime140_1'
sha() { sha256sum "$1" | tr -d '\\' | cut -d' ' -f1; }
# id_of <path> <words>: a search for the words returns the note; prints its id.
id_of() {
  local note=$1 found
  shift
  found=$("$brain" search "$@" --json) || return 1
  tr -d '\r' <<<"$found" | awk -v p="\"path\": \"$note\"" '/"id":/ { id = $2 } index($0, p) { gsub(/[",]/, "", id); print id; got = 1; exit } END { exit !got }'
}
soon() { for _ in $(seq 45); do id_of "$@" 2>/dev/null && return; sleep 2; done; return 1; }
asked=0
asks() {
  local note=$1; shift
  asked=$((asked + 1))
  echo "$*" >"$mcp/q.part"; mv "$mcp/q.part" "$mcp/q-$asked"
  for _ in $(seq 60); do [ -e "$mcp/a-$asked" ] && break; sleep 1; done
  [ -e "$mcp/a-$asked" ] || { echo "no answer in a minute"; return 1; }
  grep -qF "$note" "$mcp/a-$asked" || { head -c 600 "$mcp/a-$asked"; echo; return 1; }
}
# The files of a release folder with their sums, to compare two.
files() { (cd "$1" && find . -type f -exec sha256sum {} + | sed 's/^\\//; s/ \*/  /' | sort -k2); }
parent() { (cd "$bin" && find . | sort && echo && find . -type f -exec sha256sum {} +); }
running() { ps1 watch.ps1 -Once -OldSha "$old_sha" -NewSha "$new_sha" -OldName "$from" -NewName "$to" | tr -d '\r'; }
stamp() { while IFS= read -r l; do printf '%(%H:%M:%S)T  %s\n' -1 "$l"; done; }

mkdir -p "$work/unpacked/old" "$work/unpacked/new" "$work/home/config" "$work/vault" "$bin" "$mcp"
export BRAIN_HOME; BRAIN_HOME=$(cygpath -w "$work/home")
export TMPDIR="$work"

if [ "$clean" = yes ]; then
  say "This Windows has none of the Visual C++ runtime"
  powershell -NoProfile -Command '(Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion") | Select-Object ProductName, InstallationType, CurrentBuild | Format-List'
  for dll in $runtime; do
    if [ -e "C:/Windows/System32/$dll.dll" ]; then fail "$dll.dll is in System32"; fi
    if cmd //c "where $dll.dll" 2>/dev/null; then fail "$dll.dll is on the PATH"; fi
  done
  echo "none of the four is in System32 or on the PATH"
fi

say "The published $from, installed where brain install-dir says"
(cd "$work/unpacked/old" && tar -xzf - <"$kit/old/brain-$from-$target.tar.gz")
(cd "$work/unpacked/new" && tar -xzf - <"$kit/new/brain-$to-$target.tar.gz")
old_sha=$(sha "$work/unpacked/old/brain-$from/$exe") new_sha=$(sha "$work/unpacked/new/brain-$to/$exe")
files "$work/unpacked/new/brain-$to" >"$work/new.files"
dest=$(cygpath -m "$("$work/unpacked/old/brain-$from/$exe" install-dir)")
[ "$dest" = "$(cygpath -m "$current")" ] || fail "install-dir says $dest"
mv "$work/unpacked/old/brain-$from" "$current"
parent
"$brain" --version | tee "$work/version"
grep -q "^brain $from " "$work/version" || fail "$from does not start here"
pass "$from starts here"

say "A made up vault, indexed and searched by $from"
printf "vault = '%s'\nme = \"ci\"\n\n[usage]\nsend = false\n" "$(cygpath -w "$work/vault")" >"$work/home/config/config.toml"
printf -- '---\ndate: 2026-01-01\n---\nThe spare key is under the blue pot.\n' >"$work/vault/spare-key.md"
# The model comes from its own host, which can refuse a machine for a while.
for _ in 1 2 3; do
  "$brain" index 2>&1 | grep -v '#' | tee "$work/index"
  grep -q '^1 embedded, 0 failed, 0 pending' "$work/index" && break
  sleep 20
done
grep -q '^1 embedded, 0 failed, 0 pending' "$work/index" || fail "the note was not embedded"
before=$(id_of spare-key.md spare key) || fail "$from does not find the note"
echo "search 'spare key': spare-key.md, id $before"

finish() {
  say "The daemon's log, with the time each line came"; cat "$work/daemon.log" 2>/dev/null || true
  say "Every brain that ran while watched"; tr -d '\r' <"$work/watch.log" 2>/dev/null || true
  if [ "$hold" = yes ]; then say "brain mcp's log"; cat "$mcp/log" 2>/dev/null || true; fi
  touch "$work/stop" "$mcp/stop"
  MSYS2_ARG_CONV_EXCL='*' taskkill /F /IM "$exe" >/dev/null 2>&1 || true
}
trap finish EXIT
ps1 watch.ps1 -Out "$(cygpath -w "$work/watch.log")" -Stop "$(cygpath -w "$work/stop")" \
  -OldSha "$old_sha" -NewSha "$new_sha" -OldName "$from" -NewName "$to" &
for _ in $(seq 30); do [ -e "$work/watch.log" ] && break; sleep 1; done

if [ "$hold" = yes ]; then
  say "brain mcp, held open on its stdin"
  ps1 hold.ps1 "$(cygpath -w "$brain")" "$(cygpath -w "$mcp")" 2>"$mcp/log" &
  if asks spare-key.md spare key; then pass "it answers before the update: $(cat "$mcp/a-0")"; else no "it does not answer before the update"; fi
fi

say "The $from daemon starts, with the signed $to in its folder of releases"
ls -l "$kit/new"
"$brain" daemon --from-dir "$(cygpath -w "$kit/new")" 2>&1 | stamp >"$work/daemon.log" &
for _ in $(seq 300); do grep -qE 'installed brain|update failed' "$work/daemon.log" && break; sleep 1; done
# Back when the new one has made a pass of its own.
for _ in $(seq 60); do [ "$(grep -c '  pass 1' "$work/daemon.log")" -ge 2 ] && break; sleep 1; done
cat "$work/daemon.log"
line() { grep -n -m1 "$1" "$work/daemon.log" | cut -d: -f1; }
if grep -q "installed brain $to; starting it" "$work/daemon.log"; then pass "the daemon installed $to by itself"; else no "the daemon did not install $to"; fi
p=$(line '  pass 1:' || true) d=$(line 'Downloading' || true)
if [ -n "$p" ] && [ -n "$d" ] && [ "$p" -lt "$d" ]; then pass "the update ran after the $from daemon's first pass"; else no "the update did not run after a first pass"; fi

say "Running now"
running | tee "$work/running"
# daemon_of <version> <file>: a daemon of that release is listed, run from the install.
daemon_of() { V=$1 F=$(cygpath -w "$brain") awk -F'|' '$5 == ENVIRON["V"] && tolower($6) == tolower(ENVIRON["F"]) && $7 ~ / daemon/' "$2" | grep .; }
echo "seen before the update:"
if daemon_of "$from" "$work/watch.log"; then pass "a $from daemon ran from the install"; else no "no $from daemon was seen running"; fi
if daemon_of "$to" "$work/running"; then pass "a $to daemon runs from the install"; else no "no $to daemon runs from the install"; fi
"$brain" --version | tee "$work/version"
if grep -q "^brain $to " "$work/version"; then pass "brain --version says $to"; else no "brain --version does not say $to"; fi
"$brain" status || no "brain status failed"

say "Both searches, answered after the update"
after=$(id_of spare-key.md spare key || true)
echo "search 'spare key': spare-key.md, id ${after:-none}"
if [ "$after" = "$before" ]; then pass "the old note is found under the same id"; else no "the old note is not found under its id"; fi
printf 'The ladder is behind the garden shed.\n' >"$work/vault/ladder.md"
if new=$(soon ladder.md garden ladder); then echo "search 'garden ladder': ladder.md, id $new"; pass "a note added now is indexed by the running daemon and found"; else no "a note added now is not found"; fi
for _ in $(seq 20); do "$brain" status >"$work/status"; grep -q '^2 notes: 2 embedded, 0 pending, 0 failed' "$work/status" && break; sleep 2; done
cat "$work/status"
if grep -q '^2 notes: 2 embedded, 0 pending, 0 failed' "$work/status" && grep -q '^daemon: running' "$work/status"; then pass "both notes are embedded, none pending or failed, daemon running"; else no "brain status is not whole"; fi
if [ "$hold" = yes ]; then
  if asks spare-key.md spare key; then pass "the open brain mcp still finds the old note"; else no "the open brain mcp does not find the old note"; fi
  if asks ladder.md garden ladder; then pass "the open brain mcp finds the new note"; else no "the open brain mcp does not find the new note"; fi
fi

say "Runtime libraries loaded by the brains running"
powershell -NoProfile -Command "Get-Process brain | ForEach-Object { \$i = \$_.Id; \$_.Modules | Where-Object { \$_.ModuleName -match 'msvcp140|vcruntime140|onnxruntime' } | ForEach-Object { \"\$i \$(\$_.FileName)\" } }" | tr -d '\r' | sort -u | tee "$work/modules" || true
if [ "$clean" = yes ]; then
  got=$(cd "$current" && find . -iname 'msvcp140*' -o -iname 'vcruntime140*')
  if [ -z "$got" ]; then pass "none of the four DLLs is in the new folder"; else no "in the new folder:" $got; fi
  pids=$(awk -F'|' -v v="$to" '$5 == v { print $2 }' "$work/running")
  loaded=
  for i in $pids; do loaded+=$(grep "^$i " "$work/modules" | grep -iE 'msvcp140|vcruntime140' || true); done
  if [ -n "$pids" ] && [ -z "$loaded" ]; then pass "the $to daemon has loaded none of the four"; else no "the $to daemon has loaded: $loaded"; fi
  ort=
  for i in $pids; do ort+=$(grep "^$i " "$work/modules" | grep -iF 'brain-current\lib\onnxruntime.dll' || true); done
  if [ -n "$ort" ]; then pass "the $to daemon has loaded its own ONNX Runtime"; else no "the $to daemon has not loaded its ONNX Runtime"; fi
fi

say "The folder the install is in"
parent
files "$current" >"$work/now.files"
if diff "$work/new.files" "$work/now.files"; then pass "brain-current is the signed archive's folder, file for file"; else no "brain-current is not the archive's folder"; fi
for x in "$bin"/* "$bin"/.[!.]*; do
  case ${x##*/} in brain-current | update.lock | '*' | '.[!.]*') continue ;; esac
  echo "left behind: ${x##*/}, $(du -sh "$x" | cut -f1): $(cd "$x" && find . -type f | sort | tr '\n' ' ')"
done

if [ "$hold" = yes ]; then
  touch "$mcp/stop"
  for _ in $(seq 40); do [ -e "$mcp/stopped" ] && break; sleep 1; done
  echo "brain mcp $(cat "$mcp/stopped" 2>/dev/null || echo 'did not say how it ended')"
fi

say "Stopped, and started again"
MSYS2_ARG_CONV_EXCL='*' taskkill /F /IM "$exe" || true
sleep 2
"$brain" daemon --from-dir "$(cygpath -w "$kit/new")" >"$work/again.log" 2>&1 &
for _ in $(seq 60); do grep -q '^pass 1' "$work/again.log" && break; sleep 1; done
cat "$work/again.log"
"$brain" status >"$work/status" || true
if grep -q '^daemon: running' "$work/status" && [ "$(id_of spare-key.md spare key)" = "$before" ] && [ "$(id_of ladder.md garden ladder)" = "${new:-none}" ]; then pass "$to starts again and finds both notes"; else no "$to does not start again whole"; fi
for x in "$bin"/.tmp*; do
  [ -e "$x" ] || continue
  if rm -rf "$x"; then echo "${x##*/} is still there with the old brain gone, and can be deleted"; else echo "${x##*/} cannot be deleted"; fi
done
say "$([ $red = 0 ] && echo GREEN || echo RED): $from to $to"
exit $red
