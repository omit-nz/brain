#!/usr/bin/env bash
# Tests for setup-mac.sh with every macOS command it runs stubbed on PATH: uname, sysctl, sw_vers,
# curl (serving a fake release from a folder), pkgutil, installer (which drops a stub brain where
# brain.pkg puts the real one), open and sleep, and a sudo that only records it was called. No
# network, and it runs on Linux as well as on a Mac. The script runs under the bash running this
# test, so `/bin/bash setup-mac.test.sh` on a Mac tries the bash 3.2 that `curl | bash` gets there.
#
# Usage: setup-mac.test.sh
#
# Each check is a string evaluated after the run, and the tests are called from a list, which
# the linter reads as unused functions (SC2317 or SC2329 by version), unexpanded quotes and an
# unused $status. The stubs append to the file the run's output goes to, on purpose (SC2094).
# shellcheck disable=SC2016,SC2034,SC2094,SC2317,SC2329
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
version=0.13.0
mcpb="brain-$version.mcpb"
failed=0

sha() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi; }

# A fake release in $box/release, an empty home, and stubs on PATH. Every stub writes a "ran" line
# into the same file the script's output goes to, so the order of the two can be read.
setup() {
  box=$(mktemp -d)
  mkdir -p "$box/bin" "$box/home" "$box/tmp" "$box/release"
  echo "a package $version" >"$box/release/brain.pkg"
  echo "an extension $version" >"$box/release/$mcpb"
  (cd "$box/release" && { sha brain.pkg; sha "$mcpb"; } >SHA256SUMS)

  cat >"$box/bin/curl" <<'EOF'
#!/usr/bin/env bash
echo "ran curl $*" >>"$LOG"
out=
while [ $# -gt 1 ]; do
  case "$1" in -o) out=$2; shift ;; esac
  shift
done
src="$RELEASE/${1##*/}"
[ -f "$src" ] || exit 22
cp "$src" "$out"
EOF
  cat >"$box/bin/uname" <<'EOF'
#!/usr/bin/env bash
case "$1" in -s) echo Darwin ;; -m) echo "$ARCH" ;; *) echo Darwin ;; esac
EOF
  cat >"$box/bin/sysctl" <<'EOF'
#!/usr/bin/env bash
[ "$ARM" = none ] && exit 1
echo "$ARM"
EOF
  cat >"$box/bin/sw_vers" <<'EOF'
#!/usr/bin/env bash
echo "$MACOS"
EOF
  cat >"$box/bin/pkgutil" <<'EOF'
#!/usr/bin/env bash
echo "ran pkgutil $*" >>"$LOG"
if [ "$SIGNATURE" = good ]; then
  echo "Package \"brain.pkg\":"
  echo "   Status: signed by a developer certificate issued by Apple for distribution"
  echo "   Notarization: trusted by the Apple notary service"
  echo "   1. Developer ID Installer: Example Signer (5BCNYRT23U)"
  exit 0
fi
if [ "$SIGNATURE" = other ]; then
  echo "   Status: signed by a developer certificate issued by Apple for distribution"
  echo "   1. Developer ID Installer: Someone Else (ZZZZZZZZZZ)"
  exit 0
fi
echo "   Status: no signature"
exit 1
EOF
  # What brain.pkg does, with a stub for the brain it installs.
  cat >"$box/bin/installer" <<EOF
#!/usr/bin/env bash
echo "ran installer \$*" >>"\$LOG"
[ "\$4" = CurrentUserHomeDirectory ] || exit 1
data="\$HOME/Library/Application Support/nz.omit.brain"
mkdir -p "\$data/bin/brain-current" "\$HOME/.local/bin"
cp "$box/brain" "\$data/bin/brain-current/brain"
ln -sfn "\$data/bin/brain-current/brain" "\$HOME/.local/bin/brain"
EOF
  cat >"$box/brain" <<'EOF'
#!/usr/bin/env bash
echo "ran brain $*" >>"$LOG"
case "$1" in
  setup)
    while [ $# -gt 0 ]; do
      case "$1" in --vault) vault=$2; shift ;; esac
      shift
    done
    mkdir -p "$vault"
    printf 'id = "00000000-0000-0000-0000-000000000000"\nmade = true\n' >"$vault/.brain"
    echo "brain is set up."
    echo "To connect Claude Code, run \`brain connect claude-code\`, then start a new session."
    ;;
  status)
    cat <<JSON
{
  "daemon": $STATUS_DAEMON,
  "notes": 0,
  "search_indexes_built": $STATUS_INDEX,
  "vault": "$HOME/brain",
  "version": "$version_said"
}
JSON
    ;;
esac
EOF
  sed -i.bak "s/\$version_said/$version/" "$box/brain" && rm "$box/brain.bak"
  cat >"$box/bin/open" <<'EOF'
#!/usr/bin/env bash
echo "ran open $*" >>"$LOG"
echo "$1" >"$OPENED"
cp "$1" "$OPENED.file"
EOF
  cat >"$box/bin/sudo" <<'EOF'
#!/usr/bin/env bash
echo "ran sudo $*" >>"$LOG"
exit 1
EOF
  printf '#!/bin/sh\n' >"$box/bin/sleep"
  chmod +x "$box/bin/"* "$box/brain"
  ARCH=arm64 ARM=1 MACOS=26.0 SIGNATURE=good STATUS_DAEMON=true STATUS_INDEX=true
}

run_setup() {
  set +e
  PATH="$box/bin:$PATH" HOME="$box/home" TMPDIR="$box/tmp" LOG="$box/all" RELEASE="$box/release" \
    OPENED="$box/opened" ARCH="$ARCH" ARM="$ARM" MACOS="$MACOS" SIGNATURE="$SIGNATURE" \
    STATUS_DAEMON="$STATUS_DAEMON" STATUS_INDEX="$STATUS_INDEX" BRAIN_NAME="Test Person" \
    "$BASH" "$here/setup-mac.sh" "$@" >>"$box/all" 2>&1 </dev/null
  status=$?
  set -e
}

check() {
  if ! eval "$2"; then
    echo "FAIL $1: $2"
    sed 's/^/  | /' "$box/all"
    failed=1
    this_failed=1
  fi
}

# The first line of the run holding $1, or 0 when none does.
line_of() {
  local n
  n=$(grep -nF -- "$1" "$box/all" | head -1 | cut -d: -f1)
  echo "${n:-0}"
}

nothing_ran() {
  check "$1" "! grep -q '^ran ' '$box/all'"
  check "$1" "[ -z \"\$(ls -A '$box/home')\" ]"
}
nothing_installed() {
  check "$1" "! grep -q '^ran installer' '$box/all'"
  check "$1" "[ ! -e '$box/home/.local/bin/brain' ]"
  check "$1" "[ -z \"\$(ls -A '$box/tmp')\" ]"
}
# One plain sentence: a single line that ends in a full stop.
says_one_sentence() {
  check "$1" "[ \"\$(grep -v '^ran \\|^step ' '$box/all' | grep -c .)\" = 1 ]"
  check "$1" "grep -v '^ran \\|^step ' '$box/all' | grep -q '\\.\$'"
}

sets_up_a_new_mac() {
  local t=${FUNCNAME[0]}
  setup
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "grep -qF 'ran brain setup --me Test Person --vault $box/home/brain --usage off --sessions off --memory off' '$box/all'"
  check "$t" "grep -qx 'PASS daemon running' '$box/all'"
  check "$t" "grep -qx 'PASS index built' '$box/all'"
  check "$t" "grep -qx 'PASS notes folder $box/home/brain' '$box/all'"
  check "$t" "grep -qx 'PASS brain $version' '$box/all'"
  check "$t" "[ \"\$(tail -n 1 '$box/all')\" = 'Now in Claude Desktop, ask: what is in my brain?' ]"
  check "$t" "grep -qF 'claude.com/download' '$box/all'"
  check "$t" "! grep -qi 'chatgpt\\|tunnel\\|brain connect' '$box/all'"
  # Nothing written outside ~/brain, ~/.local, the data folder and the temp dir, which is gone.
  check "$t" "[ \"\$(LC_ALL=C ls -A '$box/home' | tr '\\n' ' ')\" = '.local Library brain ' ]"
  check "$t" "[ \"\$(ls -A '$box/home/Library')\" = 'Application Support' ]"
  check "$t" "[ \"\$(ls -A '$box/home/Library/Application Support')\" = nz.omit.brain ]"
  check "$t" "[ -z \"\$(ls -A '$box/tmp')\" ]"
}

refuses_without_a_version() {
  local t=${FUNCNAME[0]} bad
  setup
  run_setup
  check "$t" '[ "$status" != 0 ]'
  nothing_ran "$t"
  says_one_sentence "$t"
  check "$t" "grep -q 'in Terminal on this Mac' '$box/all'"
  for bad in "1.0.0/../x" "latest" "v"; do
    rm -rf "$box"
    setup
    run_setup "$bad"
    check "$t" '[ "$status" != 0 ]'
    nothing_ran "$t"
  done
}

refuses_intel_mac() {
  local t=${FUNCNAME[0]}
  setup
  ARCH=x86_64 ARM=none
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  nothing_ran "$t"
  says_one_sentence "$t"
  check "$t" "grep -q 'Apple silicon' '$box/all'"
  rm -rf "$box"
  setup
  MACOS=12.7.4
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  nothing_ran "$t"
  says_one_sentence "$t"
}

refuses_a_bad_checksum() {
  local t=${FUNCNAME[0]}
  setup
  echo "changed on the way" >>"$box/release/brain.pkg"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q '^ran curl.*/brain.pkg\$' '$box/all'"
  check "$t" "grep -q 'does not match SHA256SUMS' '$box/all'"
  check "$t" "! grep -q '^ran pkgutil' '$box/all'"
  nothing_installed "$t"
  # The extension is checked the same way, and a bad one is never opened.
  rm -rf "$box"
  setup
  echo "changed on the way" >>"$box/release/$mcpb"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q '$mcpb does not match SHA256SUMS' '$box/all'"
  check "$t" "! grep -q '^ran open' '$box/all'"
  check "$t" "[ -z \"\$(ls -A '$box/tmp')\" ]"
}

refuses_a_bad_signature() {
  local t=${FUNCNAME[0]} sig
  for sig in bad other; do
    setup
    SIGNATURE=$sig
    run_setup "$version"
    check "$t" '[ "$status" != 0 ]'
    check "$t" "grep -qF 'ran pkgutil --check-signature' '$box/all'"
    check "$t" "grep -q 'signature' '$box/all'"
    nothing_installed "$t"
    rm -rf "$box"
  done
  setup
}

never_uses_sudo() {
  local t=${FUNCNAME[0]}
  setup
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "! grep -q '^ran sudo' '$box/all'"
  check "$t" "! grep -qw sudo '$here/setup-mac.sh'"
  check "$t" "grep -qE '^ran installer -pkg [^ ]+/brain.pkg -target CurrentUserHomeDirectory\$' '$box/all'"
}

stops_on_a_notes_folder_brain_did_not_make() {
  local t=${FUNCNAME[0]} mark
  for mark in none 'made = false'; do
    setup
    mkdir -p "$box/home/brain"
    echo "my own words" >"$box/home/brain/today.md"
    [ "$mark" = none ] || printf 'id = "x"\n%s\n' "$mark" >"$box/home/brain/.brain"
    run_setup "$version"
    check "$t" '[ "$status" != 0 ]'
    check "$t" "! grep -q '^ran ' '$box/all'"
    check "$t" "[ \"\$(cat '$box/home/brain/today.md')\" = 'my own words' ]"
    check "$t" "grep -q 'brain did not make' '$box/all'"
    rm -rf "$box"
  done
  # A folder an earlier run made is brain's own, so a second run goes on.
  setup
  mkdir -p "$box/home/brain"
  printf 'id = "x"\nmade = true\n' >"$box/home/brain/.brain"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
}

says_each_step_before_it_starts() {
  local t=${FUNCNAME[0]} n
  setup
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "[ \"\$(grep -c '^step [1-6] of 6: ' '$box/all')\" = 6 ]"
  # The download says its size and its silence before it starts.
  check "$t" "grep -q '^step 2 of 6: .*about 36 MB, shows nothing for up to three minutes' '$box/all'"
  local order=(
    "step 1 of 6: "
    "step 2 of 6: "
    "ran curl"
    "ran pkgutil"
    "step 3 of 6: "
    "ran installer"
    "step 4 of 6: "
    "ran brain setup"
    "step 5 of 6: "
    "ran curl --proto =https"
    "ran open"
    "step 6 of 6: "
    "ran brain status"
  )
  local last=0
  for n in "${order[@]}"; do
    # Each mark after the one before it; the mcpb's download is the first curl after step 5.
    local at
    at=$(awk -v after="$last" -v want="$n" 'NR > after && index($0, want) { print NR; exit }' "$box/all")
    check "$t" "[ -n '$at' ] # '$n' after line $last"
    last=${at:-$last}
  done
}

exits_nonzero_when_status_fails() {
  local t=${FUNCNAME[0]}
  setup
  STATUS_DAEMON=false
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'FAIL daemon running' '$box/all'"
  check "$t" "grep -qx 'PASS index built' '$box/all'"
  check "$t" "! grep -q 'what is in my brain' '$box/all'"
  check "$t" "[ -z \"\$(ls -A '$box/tmp')\" ]"
}

opens_the_mcpb_last() {
  local t=${FUNCNAME[0]}
  setup
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "[ \"\$(grep -c '^ran open' '$box/all')\" = 1 ]"
  # After the open, only the check reads; nothing else runs.
  check "$t" "! sed -n \"\$(line_of 'ran open'),\\\$p\" '$box/all' | grep '^ran ' | grep -v '^ran open\\|^ran brain status' | grep -q ."
  check "$t" "[ \"\$(line_of 'ran installer')\" -lt \"\$(line_of 'ran open')\" ]"
  check "$t" "[ \"\$(line_of 'ran brain setup')\" -lt \"\$(line_of 'ran open')\" ]"
  # The extension opened is the release's, and it stays where Claude Desktop can read it.
  check "$t" "cmp -s '$box/opened.file' '$box/release/$mcpb'"
  check "$t" "[ \"\$(cat '$box/opened')\" = '$box/home/Library/Application Support/nz.omit.brain/$mcpb' ]"
  check "$t" "[ -f '$box/home/Library/Application Support/nz.omit.brain/$mcpb' ]"
}

for t in sets_up_a_new_mac refuses_without_a_version refuses_intel_mac refuses_a_bad_checksum \
  refuses_a_bad_signature never_uses_sudo stops_on_a_notes_folder_brain_did_not_make \
  says_each_step_before_it_starts exits_nonzero_when_status_fails opens_the_mcpb_last; do
  this_failed=0
  "$t"
  [ "$this_failed" = 0 ] && echo "ok $t"
  rm -rf "$box"
done
exit "$failed"
