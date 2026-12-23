#!/usr/bin/env bash
# Tests for setup-mac.sh with every macOS command it runs stubbed on PATH: uname, sysctl, sw_vers,
# curl (serving a fake release from a folder), pkgutil, spctl, installer (which drops a stub brain
# where brain.pkg puts the real one), open, sleep, osascript (reading its options as osascript
# does and running the script's JavaScript with node, or on a Mac, for the manifest tests, the
# real /usr/bin/osascript) and a sudo that only records it was called. The installer and brain
# stubs refuse a standard input that is the script's own pipe, as one that reads it would take the
# rest of the script. The extension is a real zip, read with unzip, and needs zip to make. No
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
version=0.14.0
mcpb="brain-$version.mcpb"
failed=0

sha() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi; }

# A fake release in $box/release, an empty home, and stubs on PATH. Every stub writes a "ran" line
# into the same file the script's output goes to, so the order of the two can be read.
setup() {
  box=$(mktemp -d)
  mkdir -p "$box/bin" "$box/home" "$box/tmp" "$box/release"
  echo "a package $version" >"$box/release/brain.pkg"
  # The manifest the tag holds, which the script fetches to check the extension's against.
  cp "$here/../mcpb/manifest.json" "$box/release/manifest.json"

  cat >"$box/bin/curl" <<'EOF'
#!/usr/bin/env bash
echo "ran curl $*" >>"$LOG"
all=" $* "
out=
while [ $# -gt 1 ]; do
  case "$1" in -o) out=$2; shift ;; esac
  shift
done
# A connection never answered: curl gives up only where it is told how long to wait for one.
if [ "$CONNECT_HANG" = 1 ]; then
  case "$all" in
    *" --connect-timeout "*) exit 28 ;;
    *) echo "ran curl that would wait for ever to connect" >>"$LOG"; exit 99 ;;
  esac
fi
# A stalled transfer: curl gives up only where it is told how long a stall may last.
# A retry starts the transfer again, so --retry with no --retry-max-time waits a minute each time.
if [ "$STALL" = 1 ]; then
  case "$all" in
    *" --speed-time "*) ;;
    *) echo "ran curl that would wait for ever" >>"$LOG"; exit 99 ;;
  esac
  case "$all" in
    *" --retry "*" --retry-max-time "* | *" --retry-max-time "*" --retry "*) ;;
    *" --retry "*) echo "ran curl that would retry a stall for minutes" >>"$LOG"; exit 98 ;;
  esac
  exit 28
fi
src="$RELEASE/${1##*/}"
# The tag's manifest by its tag ref alone, so a branch of the same name is never read.
case "$1" in
  https://raw.githubusercontent.com/*)
    case "$1" in
      https://raw.githubusercontent.com/omit-nz/brain/refs/tags/v*/mcpb/manifest.json) ;;
      *) echo "ran curl for a manifest by no tag ref" >>"$LOG"; exit 22 ;;
    esac
    ;;
esac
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
[ "$MACOS" = fails ] && exit 1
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
if [ "$SIGNATURE" = inname ] || [ "$SIGNATURE" = unnotarised ]; then
  echo "   Status: signed by a developer certificate issued by Apple for distribution"
  if [ "$SIGNATURE" = inname ]; then
    echo "   Notarization: trusted by the Apple notary service"
    echo "   1. Developer ID Installer: Copy (5BCNYRT23U) Of (ZZZZZZZZZZ)"
  else
    echo "   1. Developer ID Installer: Example Signer (5BCNYRT23U)"
  fi
  exit 0
fi
# The two lines' words inside other lines, and not lines of their own.
if [ "$SIGNATURE" = midline ] || [ "$SIGNATURE" = notary_midline ]; then
  if [ "$SIGNATURE" = midline ]; then
    echo "   Note: Status: signed by a developer certificate issued by Apple for distribution"
  else
    echo "   Status: signed by a developer certificate issued by Apple for distribution"
  fi
  echo "   Note: Notarization: trusted by the Apple notary service"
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
if [ -p /dev/stdin ]; then cat >/dev/null; echo "ran installer reading the script" >>"\$LOG"; exit 1; fi
[ "\$4" = CurrentUserHomeDirectory ] || exit 1
case "\$INSTALLER" in
  fails) echo "installer: an invented refusal of the package"; exit 1 ;;
  empty) exit 0 ;;
esac
data="\$HOME/Library/Application Support/nz.omit.brain"
mkdir -p "\$data/bin/brain-current" "\$HOME/.local/bin"
# INSTALLS: the version of the brain it puts in place, when that is not the release's.
sed "s/$version/\${INSTALLS:-$version}/g" "$box/brain" >"\$data/bin/brain-current/brain"
chmod +x "\$data/bin/brain-current/brain"
ln -sfn "\$data/bin/brain-current/brain" "\$HOME/.local/bin/brain"
EOF
  cat >"$box/brain" <<'EOF'
#!/usr/bin/env bash
echo "ran brain $*" >>"$LOG"
if [ -p /dev/stdin ]; then cat >/dev/null; echo "ran brain reading the script" >>"$LOG"; exit 1; fi
# As brain reads it: BRAIN_HOME first.
config="$HOME/Library/Application Support/nz.omit.brain/config.toml"
[ -z "${BRAIN_HOME:-}" ] || config="$BRAIN_HOME/config/config.toml"
case "$1" in
  --version) echo "brain $version_said (protocol 1)" ;;
  start)
    [ "$START" = works ] || { echo "brain start: launchctl could not load the daemon (example)"; exit 1; }
    touch "$HOME/.daemon-started"
    ;;
  setup)
    me=
    while [ $# -gt 0 ]; do
      case "$1" in --vault) vault=$2; shift ;; --me=*) me=${1#--me=} ;; esac
      shift
    done
    # As brain does: a name given, or the one set up before.
    if [ -z "$me" ] && [ ! -f "$config" ]; then
      echo "brain setup needs your name: run brain setup --me <name>"
      exit 1
    fi
    [ "$SETUP" = works ] || { echo "brain setup: an invented reason it stopped"; exit 1; }
    mkdir -p "$vault" "${config%/*}"
    printf 'id = "00000000-0000-0000-0000-000000000000"\nmade = true\n' >"$vault/.brain"
    printf 'vault = "%s"\n' "$vault" >"$config"
    [ "$STATUS_DAEMON" = true ] || echo "The daemon did not load: launchctl said 5 (example)."
    echo "brain is set up."
    echo "To connect Claude Code, run \`brain connect claude-code\`, then start a new session."
    ;;
  status)
    [ -f "$config" ] || exit 1
    daemon=$STATUS_DAEMON
    [ ! -f "$HOME/.daemon-started" ] || daemon=true
    # The folder as the config spells it, as brain says it.
    vault=$(sed -n 's/^vault = "\(.*\)"$/\1/p' "$config")
    # NOTICE, as JSON spells it, is in the first answer only, as brain says most notices, or in
    # every answer with NOTICE_EVERY=1, as brain says one until the person answers it.
    notices='[]'
    if [ -n "$NOTICE" ] && { [ "$NOTICE_EVERY" = 1 ] || [ ! -f "$HOME/.notice-said" ]; }; then
      touch "$HOME/.notice-said"
      notices="[
    \"$NOTICE\"
  ]"
    fi
    # INDEX, as JSON spells it: why brain cannot use its index, as cli.rs gives it.
    index=
    [ -z "$INDEX" ] || index="
  \"index\": \"$INDEX\","
    cat <<JSON
{
  "daemon": $daemon,
  "notes": 0,
  "notices": $notices,$index
  "search_indexes_built": $STATUS_INDEX,
  "vault": "$vault",
  "version": "$version_said"
}
JSON
    ;;
esac
EOF
  sed -i.bak "s/\$version_said/$version/" "$box/brain" && rm "$box/brain.bak"
  chmod +x "$box/brain"
  pack
  cat >"$box/bin/open" <<'EOF'
#!/usr/bin/env bash
echo "ran open $*" >>"$LOG"
case "$*" in
  "-g https://"*) [ "$OPEN_PAGE" = works ] ;;
  "-b com.anthropic.claudefordesktop "*)
    [ "$OPEN_MCPB" = works ] || { echo "Unable to find application" >&2; exit 1; }
    echo "$3" >"$OPENED"
    cp "$3" "$OPENED.file"
    ;;
  *) exit 1 ;;
esac
EOF
  # osascript's JavaScript, run by node: the script's own code, in a run(argv) osascript calls.
  # Its options are read as osascript reads them: on after -e, each -e another line of the
  # script, until -- or the first argument that is not an option.
  cat >"$box/bin/osascript" <<'EOF'
#!/usr/bin/env bash
[ "${REAL_OSASCRIPT:-}" != 1 ] || exec /usr/bin/osascript "$@"
lang= js=
while [ $# -gt 0 ]; do
  case "$1" in
    --) shift; break ;;
    -l) lang=$2; shift 2 ;;
    -e) js="$js$2
"; shift 2 ;;
    -e*) js="$js${1#-e}
"; shift ;;
    -*) shift ;;
    *) break ;;
  esac
done
[ "$lang" = JavaScript ] || exit 1
node -e "$js
const out = run(process.argv.slice(1));
if (out !== undefined) console.log(out);" -- "$@"
EOF
  cat >"$box/bin/spctl" <<'EOF'
#!/usr/bin/env bash
echo "ran spctl $*" >>"$LOG"
[ "$SPCTL" = accepts ] || { echo "$4: rejected" >&2; exit 3; }
EOF
  cat >"$box/bin/sudo" <<'EOF'
#!/usr/bin/env bash
echo "ran sudo $*" >>"$LOG"
exit 1
EOF
  printf '#!/bin/sh\necho "ran sleep $*" >>"$LOG"\n' >"$box/bin/sleep"
  chmod +x "$box/bin/"* "$box/brain"
  ARCH=arm64 ARM=1 MACOS=26.0 SIGNATURE=good STATUS_DAEMON=true STATUS_INDEX=true
  OPEN_PAGE=works OPEN_MCPB=works STALL=0 NAME="Test Person" START=works OTHER_HOME=
  SPCTL=accepts REAL_OSASCRIPT='' INSTALLER=works INSTALLS='' SETUP=works NOTICE='' NOTICE_EVERY='' INDEX='' CONNECT_HANG=''
  : >"$box/tty"
}

# The release's extension, as the release job packs it: the stub brain as its server, and the
# tag's manifest with its version set, written as jq writes it. `pack <server> <manifest> <more>`
# packs another server, manifest or more files, named apart by spaces, and the sums follow.
pack() {
  local ext="$box/ext"
  rm -rf "$ext" "$box/release/$mcpb"
  mkdir -p "$ext/server"
  cp "${1:-$box/brain}" "$ext/server/brain"
  echo "licence" >"$ext/LICENSE"
  echo "notice" >"$ext/NOTICE"
  echo "icon" >"$ext/icon.png"
  local more
  for more in ${3:-}; do echo "more" >"$ext/$more"; done
  if [ -n "${2:-}" ]; then
    cp "$2" "$ext/manifest.json"
  else
    sed -e "s/\"version\": \"0.0.0\"/\"version\": \"$version\"/" \
      -e 's/"args": \[\(.*\)\]/"args": [\
        \1\
      ]/' -e 's/"platforms": \["darwin"\]/"platforms": [\
      "darwin"\
    ]/' "$here/../mcpb/manifest.json" >"$ext/manifest.json"
  fi
  (cd "$ext" && zip -qr -X "$box/release/$mcpb" .)
  (cd "$box/release" && { sha brain.pkg; sha "$mcpb"; } >SHA256SUMS)
}

# A brain installed before this run: version $1, set up over notes at $2 if one is given, its
# program where brain.pkg puts it and linked from ~/.local/bin unless $3 is nolink.
installed() {
  local data="$box/home/Library/Application Support/nz.omit.brain"
  local config="$data/config.toml" program="$data/bin/brain-current/brain"
  mkdir -p "$box/home/.local/bin" "${program%/*}"
  sed "s/version_said=.*//; s/\$version_said/$1/; s/$version/$1/g" "$box/brain" >"$program"
  chmod +x "$program"
  [ "${3:-}" = nolink ] || ln -sfn "$program" "$box/home/.local/bin/brain"
  [ -z "${2:-}" ] || printf 'vault = "%s"\n' "$2" >"$config"
}

run_setup() {
  set +e
  local env=(PATH="$box/bin:$PATH" HOME="$box/home" TMPDIR="$box/tmp" LOG="$box/all"
    RELEASE="$box/release" OPENED="$box/opened" ARCH="$ARCH" ARM="$ARM" MACOS="$MACOS"
    SIGNATURE="$SIGNATURE" STATUS_DAEMON="$STATUS_DAEMON" STATUS_INDEX="$STATUS_INDEX"
    BRAIN_NAME="$NAME" BRAIN_SETUP_TTY="$box/tty" OPEN_PAGE="$OPEN_PAGE" OPEN_MCPB="$OPEN_MCPB"
    STALL="$STALL" START="$START" SPCTL="$SPCTL" REAL_OSASCRIPT="$REAL_OSASCRIPT"
    INSTALLER="$INSTALLER" INSTALLS="$INSTALLS" SETUP="$SETUP" NOTICE="$NOTICE" NOTICE_EVERY="$NOTICE_EVERY" INDEX="$INDEX"
    CONNECT_HANG="$CONNECT_HANG"
    ${OTHER_HOME:+BRAIN_HOME="$OTHER_HOME"})
  if [ "${PIPED:-}" = 1 ]; then
    # As the docs line runs it: the script is bash's standard input, through a pipe, as curl
    # gives it, and not a redirect.
    # shellcheck disable=SC2002
    cat "$here/setup-mac.sh" | env "${env[@]}" "$BASH" -s -- "$@" >>"$box/all" 2>&1
  else
    env "${env[@]}" "$BASH" "$here/setup-mac.sh" "$@" >>"$box/all" 2>&1 </dev/null
  fi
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
  n=$(grep -nF -- "$1" "$box/all" | head -1 | cut -d: -f1 || true)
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
  check "$t" "grep -qx 'ran brain setup --vault $box/home/brain --me=Test Person --sessions off --memory off' '$box/all'"
  check "$t" "grep -qx 'PASS daemon running' '$box/all'"
  check "$t" "grep -qx 'PASS index built' '$box/all'"
  check "$t" "grep -qx 'PASS notes folder $box/home/brain' '$box/all'"
  check "$t" "grep -qx 'PASS brain $version' '$box/all'"
  check "$t" "grep -qx 'Now in Claude Desktop, ask: what is in my brain?' '$box/all'"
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
  # A sw_vers that fails reaches the sentence written for it.
  rm -rf "$box"
  setup
  MACOS=fails
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'This Mac did not say which macOS it runs, and brain needs macOS 13 or later.' '$box/all'"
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
    "ran open -b"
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
  STATUS_DAEMON=false START=fails
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'FAIL daemon running' '$box/all'"
  # Fifteen reads two seconds apart, and no wait after the last.
  check "$t" "[ \"\$(grep -c '^ran brain status' '$box/all')\" = 15 ]"
  check "$t" "[ \"\$(grep -c '^ran sleep' '$box/all')\" = 14 ]"
  check "$t" "[ \"\$(tail -n 1 '$box/all')\" != 'ran sleep 2' ]"
  check "$t" "grep -qx 'PASS index built' '$box/all'"
  check "$t" "! grep -q 'what is in my brain' '$box/all'"
  check "$t" "[ -z \"\$(ls -A '$box/tmp')\" ]"
}

opens_the_mcpb_last() {
  local t=${FUNCNAME[0]}
  setup
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "[ \"\$(grep -c '^ran open -b com.anthropic.claudefordesktop .*\\.mcpb\$' '$box/all')\" = 1 ]"
  # After the open, only the check reads; nothing else runs.
  check "$t" "! sed -n \"\$(line_of 'ran open'),\\\$p\" '$box/all' | grep '^ran ' | grep -v '^ran open\\|^ran brain status' | grep -q ."
  check "$t" "[ \"\$(line_of 'ran installer')\" -lt \"\$(line_of 'ran open')\" ]"
  check "$t" "[ \"\$(line_of 'ran brain setup')\" -lt \"\$(line_of 'ran open')\" ]"
  # The extension opened is the release's, and it stays where Claude Desktop can read it.
  check "$t" "cmp -s '$box/opened.file' '$box/release/$mcpb'"
  check "$t" "[ \"\$(cat '$box/opened')\" = '$box/home/Library/Application Support/nz.omit.brain/$mcpb' ]"
  check "$t" "[ -f '$box/home/Library/Application Support/nz.omit.brain/$mcpb' ]"
}

ready='https://brain.omit.nz/setup#ready'

opens_the_ready_page_when_every_check_passes() {
  local t=${FUNCNAME[0]}
  setup
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  # The exact address, once, and the last thing the run does, after every line it prints.
  check "$t" "[ \"\$(grep -c '^ran open -g https://' '$box/all')\" = 1 ]"
  check "$t" "[ \"\$(tail -n 1 '$box/all')\" = 'ran open -g $ready' ]"
  check "$t" "[ \"\$(tail -n 2 '$box/all' | head -n 1)\" = 'Opening $ready in your browser, so the setup page shows that brain is ready.' ]"
  check "$t" "[ \"\$(tail -n 3 '$box/all' | head -n 1)\" = 'Now in Claude Desktop, ask: what is in my brain?' ]"
  # Fixed: no version, name or path in it, and none in the script's own address.
  check "$t" "grep -qx 'ready=https://brain.omit.nz/setup#ready' '$here/setup-mac.sh'"
}

opens_no_page_when_a_check_fails() {
  local t=${FUNCNAME[0]} failing
  for failing in daemon extension; do
    setup
    case "$failing" in daemon) STATUS_DAEMON=false START=fails ;; extension) OPEN_MCPB=fails ;; esac
    run_setup "$version"
    check "$t" '[ "$status" != 0 ]'
    check "$t" "grep -q '^FAIL ' '$box/all'"
    check "$t" "! grep -q '^ran open -g' '$box/all'"
    # open's own words stay off the screen: the FAIL line says it.
    check "$t" "! grep -q 'Unable to find application' '$box/all'"
    check "$t" "! grep -q 'brain.omit.nz' '$box/all'"
    rm -rf "$box"
  done
  setup
}

a_page_that_does_not_open_is_no_failure() {
  local t=${FUNCNAME[0]}
  setup
  OPEN_PAGE=fails
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "grep -qx 'PASS brain $version' '$box/all'"
  check "$t" "grep -qx 'ran open -g $ready' '$box/all'"
  check "$t" "! grep -q '^FAIL\\|could not\\|did not' '$box/all'"
}

# Claude Desktop missing at first: the extension does not open and the run fails; once it is
# there, the same line pasted again passes, and asks for no name, since brain keeps it.
a_second_run_passes_and_asks_no_name_again() {
  local t=${FUNCNAME[0]}
  setup
  OPEN_MCPB=fails
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'FAIL Claude Desktop opened the extension' '$box/all'"
  check "$t" "grep -qF 'claude.com/download' '$box/all'"
  : >"$box/all"
  OPEN_MCPB=works NAME=
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "! grep -q 'Type your name' '$box/all'"
  check "$t" "! grep -q '^ran brain setup' '$box/all'"
  check "$t" "grep -qx 'ran brain start' '$box/all'"
  check "$t" "grep -qx 'PASS Claude Desktop opened the extension' '$box/all'"
}

# Pasting the line twice leaves the second copy waiting where the name is read: it is not taken
# for a name, and the name typed after it is.
a_second_paste_is_not_taken_for_a_name() {
  local t=${FUNCNAME[0]}
  setup
  NAME=
  printf '%s\n%s\n' "curl --proto '=https' -fsSL https://raw.githubusercontent.com/omit-nz/brain/main/scripts/setup-mac.sh | bash -s -- $version" "Test Person" >"$box/tty"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "grep -q 'That is the setup line, pasted twice, and not a name' '$box/all'"
  check "$t" "grep -qF 'ran brain setup --vault $box/home/brain --me=Test Person ' '$box/all'"
  check "$t" "! grep -q 'ran brain setup.*--me=curl' '$box/all'"
}

# A run that stopped inside `brain setup` leaves ~/brain holding brain's own empty folders and no
# .brain yet: the next run takes it again.
a_half_made_notes_folder_is_taken_again() {
  local t=${FUNCNAME[0]}
  setup
  mkdir -p "$box/home/brain/inbox" "$box/home/brain/private" "$box/home/brain/memory"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "grep -qx 'PASS notes folder $box/home/brain' '$box/all'"
  # A folder holding a file of the person's is still theirs.
  rm -rf "$box"
  setup
  mkdir -p "$box/home/brain/inbox"
  echo "my own words" >"$box/home/brain/inbox/today.md"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'brain did not make' '$box/all'"
  check "$t" "! grep -q '^ran ' '$box/all'"
}

a_newer_brain_is_left_as_it_is() {
  local t=${FUNCNAME[0]}
  setup
  installed 0.15.0 "$box/home/brain"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'brain 0.15.0 is already on this Mac, newer than $version' '$box/all'"
  check "$t" "! grep -q '^ran curl\\|^ran installer' '$box/all'"
  check "$t" "grep -q '0.15.0' '$box/home/.local/bin/brain'"
}

an_older_brain_is_brought_up_to_this_version() {
  local t=${FUNCNAME[0]}
  setup
  installed 0.12.1 "$box/home/brain"
  mkdir -p "$box/home/brain"
  NAME=
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "grep -qx 'PASS brain $version' '$box/all'"
  check "$t" "! grep -q 'Type your name' '$box/all'"
}

a_brain_set_up_over_other_notes_is_left_as_it_is() {
  local t=${FUNCNAME[0]}
  setup
  installed "$version" /elsewhere/notes
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'already set up on this Mac with its notes at /elsewhere/notes' '$box/all'"
  check "$t" "! grep -q '^ran curl\\|^ran installer\\|^ran brain setup' '$box/all'"
  check "$t" "[ ! -e '$box/home/brain' ]"
}

# A download that stalls, as when the Wi-Fi drops, is given up after a minute and said.
a_stalled_download_gives_up_and_says_so() {
  local t=${FUNCNAME[0]}
  setup
  STALL=1
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "! grep -q 'would wait for ever\\|would retry a stall' '$box/all'"
  check "$t" "grep -q 'could not be downloaded; check this Mac is online' '$box/all'"
  nothing_installed "$t"
}

the_example_is_named_once() {
  local t=${FUNCNAME[0]}
  setup
  check "$t" "[ \"\$(grep -c '0\\.[0-9]*\\.[0-9]' '$here/setup-mac.sh')\" = 1 ]"
  check "$t" "grep -qx 'example=$version' '$here/setup-mac.sh'"
  # docs/install.md names the same version on every line it gives to paste.
  check "$t" "[ \"\$(grep -o 'setup-mac.sh | bash -s -- [^ ]*' '$here/../docs/install.md' | sort -u)\" = 'setup-mac.sh | bash -s -- $version' ]"
}

usage_line='brain sends omit one report a day of counts of its own use, never note text, titles, questions or paths. To turn that off: ~/.local/bin/brain usage off'

usage_is_never_passed_and_is_said() {
  local t=${FUNCNAME[0]}
  setup
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "! grep -q -- '--usage' '$box/all'"
  check "$t" "! grep -q -- '--usage' '$here/setup-mac.sh'"
  check "$t" "[ \"\$(line_of \"\$usage_line\")\" -gt 0 ]"
  check "$t" "[ \"\$(line_of \"\$usage_line\")\" -lt \"\$(line_of 'ran brain setup')\" ]"
  check "$t" "grep -qF 'never note text, titles, questions or paths' '$here/../docs/install.md'"
  check "$t" "! grep -q 'with usage counts' '$here/../docs/install.md'"
}

# A brain set up at ~/brain before, as an upgrade or a second paste finds it: its name and the
# choices made since are not set again.
a_second_run_keeps_their_choices() {
  local t=${FUNCNAME[0]}
  setup
  installed 0.12.1 "$box/home/brain"
  mkdir -p "$box/home/brain"
  printf 'id = "x"\nmade = true\n' >"$box/home/brain/.brain"
  NAME=
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "! grep -q '^ran brain setup' '$box/all'"
  check "$t" "! grep -q -- '--sessions\\|--memory\\|--me' '$box/all'"
}

# The config is the one source of where the notes are; one it cannot read is left as it is.
an_unreadable_setup_is_left_as_it_is() {
  local t=${FUNCNAME[0]} text
  for text in 'not toml at all' "[usage]\nvault = \"$box/home/brain\"" "vault = 'literal'" ''; do
    setup
    installed "$version"
    local config="$box/home/Library/Application Support/nz.omit.brain/config.toml"
    printf '%b\n' "$text" >"$config"
    cp "$config" "$box/before"
    run_setup "$version"
    check "$t" '[ "$status" != 0 ]'
    check "$t" "grep -q 'already set up on this Mac, but its config at .* could not be read' '$box/all'"
    check "$t" "! grep -q '^ran curl\\|^ran installer\\|^ran brain setup' '$box/all'"
    check "$t" "cmp -s '$config' '$box/before'"
    check "$t" "[ ! -e '$box/home/brain' ]"
    rm -rf "$box"
  done
  setup
}

# No brain program to ask, as after a removed install or a broken one: the config still says.
a_missing_program_with_other_notes_is_left_as_it_is() {
  local t=${FUNCNAME[0]}
  setup
  installed "$version" /elsewhere/notes
  rm "$box/home/.local/bin/brain" "$box/home/Library/Application Support/nz.omit.brain/bin/brain-current/brain"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'already set up on this Mac with its notes at /elsewhere/notes' '$box/all'"
  check "$t" "! grep -q '^ran ' '$box/all'"
  check "$t" "[ ! -e '$box/home/brain' ]"
}

# A daemon setup left stopped is said, with what setup said, and the same line pasted again
# starts it.
a_stopped_daemon_is_started() {
  local t=${FUNCNAME[0]}
  setup
  STATUS_DAEMON=false
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'FAIL daemon running' '$box/all'"
  check "$t" "! grep -q '^ran brain start' '$box/all'"
  : >"$box/all"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "[ \"\$(grep -c '^ran brain start' '$box/all')\" = 1 ]"
  check "$t" "grep -qx 'PASS daemon running' '$box/all'"
}

refuses_a_signer_that_only_holds_the_team_in_its_name() {
  local t=${FUNCNAME[0]}
  setup
  SIGNATURE=inname
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'does not carry the signature' '$box/all'"
  nothing_installed "$t"
}

refuses_a_package_that_is_not_notarised() {
  local t=${FUNCNAME[0]}
  setup
  SIGNATURE=unnotarised
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'brain.pkg is not notarised by Apple, so nothing was installed.' '$box/all'"
  nothing_installed "$t"
}

# Checked before it is opened, against more than SHA256SUMS, which comes from the same place.
refuses_an_extension_with_another_program() {
  local t=${FUNCNAME[0]}
  setup
  printf '#!/bin/sh\necho another\n' >"$box/another"
  pack "$box/another"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx '$mcpb is not the extension brain $version releases, as its program is not the brain just installed, so it was not opened; paste the same line again in Terminal on this Mac.' '$box/all'"
  check "$t" "! grep -q '^ran open' '$box/all'"
  # One more file, of any kind, is refused the same way.
  rm -rf "$box"
  setup
  pack "" "" run.sh
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'as it holds other files than a release packs, so it was not opened' '$box/all'"
  check "$t" "! grep -q '^ran open' '$box/all'"
}

# On a Mac, the real osascript, so what it makes of the manifest is osascript's own.
real_osascript() {
  [ "$(uname -s)" != Darwin ] || REAL_OSASCRIPT=1
}

refuses_an_extension_with_another_manifest() {
  local t=${FUNCNAME[0]}
  setup
  real_osascript
  sed -e "s/\"0.0.0\"/\"$version\"/" -e 's/"--hand-over"/"--hand-over", "--as=someone"/' \
    "$here/../mcpb/manifest.json" >"$box/manifest"
  pack "" "$box/manifest"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'as its manifest is not the one brain $version was tagged with, so it was not opened' '$box/all'"
  check "$t" "! grep -q '^ran open' '$box/all'"
  # A key named __proto__ added is a difference too.
  rm -rf "$box"
  setup
  real_osascript
  sed -e "s/\"0.0.0\"/\"$version\"/" -e 's/^{/{ "__proto__": { "x": 1 },/' \
    "$here/../mcpb/manifest.json" >"$box/manifest"
  pack "" "$box/manifest"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'as its manifest is not the one brain $version was tagged with' '$box/all'"
  # The tag's own, with only its version set, written another way, passes.
  rm -rf "$box"
  setup
  real_osascript
  sed "s/\"0.0.0\"/\"$version\"/" "$here/../mcpb/manifest.json" | tr -d '\n' >"$box/manifest"
  pack "" "$box/manifest"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
}

# The ready page opens without taking the front, so Claude's Install window is not covered.
the_ready_page_stays_behind() {
  local t=${FUNCNAME[0]}
  setup
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "grep -qx 'ran open -g $ready' '$box/all'"
  check "$t" "! grep -q '^ran open https://' '$box/all'"
}

refuses_a_version_that_is_not_three_numbers() {
  local t=${FUNCNAME[0]} bad
  for bad in 0.14a.0 0.14.0-rc.1 0.14 1.2.3.4 "0.14.0 " 0.14.0+build; do
    setup
    run_setup "$bad"
    check "$t" '[ "$status" != 0 ]'
    nothing_ran "$t"
    check "$t" "grep -q 'is not a brain version' '$box/all'"
    rm -rf "$box"
  done
  setup
}

refuses_an_empty_obsidian_folder() {
  local t=${FUNCNAME[0]}
  setup
  mkdir -p "$box/home/brain/.obsidian"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'brain did not make' '$box/all'"
  check "$t" "! grep -q '^ran ' '$box/all'"
  # A .brain that is a link, to a mark that says made, is not brain's own either.
  rm -rf "$box"
  setup
  mkdir -p "$box/home/brain"
  printf 'id = "x"\nmade = true\n' >"$box/mark"
  ln -s "$box/mark" "$box/home/brain/.brain"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'brain did not make' '$box/all'"
  # A folder brain made and the person opened in Obsidian since is still brain's.
  rm -rf "$box"
  setup
  mkdir -p "$box/home/brain/.obsidian"
  printf 'id = "x"\nmade = true\n' >"$box/home/brain/.brain"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
}

a_blank_name_is_asked_again() {
  local t=${FUNCNAME[0]}
  setup
  NAME=
  printf '   \nTest Person\n' >"$box/tty"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "[ \"\$(grep -o 'Type your name' '$box/all' | grep -c .)\" = 2 ]"
  check "$t" "! grep -q 'setup line' '$box/all'"
  check "$t" "grep -qF -- '--me=Test Person ' '$box/all'"
  # Out of input with no name: the refusal starts on its own line.
  rm -rf "$box"
  setup
  NAME=
  printf '  \n' >"$box/tty"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'setup could not ask for your name; paste the same line again in Terminal on this Mac.' '$box/all'"
  check "$t" "! grep -q '^ran brain setup' '$box/all'"
}

runs_through_a_pipe() {
  local t=${FUNCNAME[0]}
  setup
  # The name comes from the terminal: under a pipe, standard input is the script itself.
  NAME=
  printf 'Test Person\n' >"$box/tty"
  PIPED=1 run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "! grep -q 'reading the script' '$box/all'"
  check "$t" "grep -qF -- '--me=Test Person ' '$box/all'"
  check "$t" "grep -qx 'PASS brain $version' '$box/all'"
  check "$t" "grep -qx 'PASS Claude Desktop opened the extension' '$box/all'"
}

# A config that names ~/brain is the same person again: brain is installed and started, and setup
# is not run, so a config `brain init` made keeps sessions and auto-memory as they are.
a_brain_already_set_up_is_only_started() {
  local t=${FUNCNAME[0]}
  setup
  installed 0.12.1 "$box/home/brain"
  mkdir -p "$box/home/brain"
  printf 'id = "x"\nmade = true\n' >"$box/home/brain/.brain"
  cp "$box/home/Library/Application Support/nz.omit.brain/config.toml" "$box/before"
  NAME=
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "grep -q '^ran installer' '$box/all'"
  check "$t" "! grep -q '^ran brain setup' '$box/all'"
  check "$t" "[ \"\$(grep -c '^ran brain start' '$box/all')\" = 1 ]"
  check "$t" "[ \"\$(line_of 'ran installer')\" -lt \"\$(line_of 'ran brain start')\" ]"
  check "$t" "grep -q '^step 4 of 6: starting brain over your notes folder at $box/home/brain' '$box/all'"
  check "$t" "cmp -s '$box/home/Library/Application Support/nz.omit.brain/config.toml' '$box/before'"
  check "$t" "grep -qx 'PASS brain $version' '$box/all'"
  # The script holds one `brain setup`, with one set of flags.
  check "$t" "[ \"\$(grep -c 'brain setup --vault' '$here/setup-mac.sh')\" = 1 ]"
  check "$t" "grep -qF 'brain setup --vault \"\$vault\" --me=\"\$name\" --sessions off --memory off' '$here/setup-mac.sh'"
}

the_counts_are_said_on_a_new_setup_only() {
  local t=${FUNCNAME[0]}
  setup
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "[ \"\$(grep -cxF \"\$usage_line\" '$box/all')\" = 1 ]"
  : >"$box/all"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "! grep -q 'counts of its own use' '$box/all'"
}

# On a Mac's disk ~/brain and ~/Brain are one folder, and brain writes the spelling it finds.
a_folder_in_another_spelling_is_the_same_folder() {
  local t=${FUNCNAME[0]}
  setup
  installed "$version" "$box/home/./brain"
  mkdir -p "$box/home/brain"
  printf 'id = "x"\nmade = true\n' >"$box/home/brain/.brain"
  NAME=
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "! grep -q 'already set up on this Mac with its notes at' '$box/all'"
  check "$t" "grep -qx 'ran brain start' '$box/all'"
  check "$t" "grep -qx 'PASS notes folder $box/home/brain' '$box/all'"
}

a_daemon_that_does_not_start_says_why() {
  local t=${FUNCNAME[0]}
  setup
  STATUS_DAEMON=false
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'FAIL daemon running' '$box/all'"
  check "$t" "grep -qx 'What brain said as it set up:' '$box/all'"
  check "$t" "grep -qx '  The daemon did not load: launchctl said 5 (example).' '$box/all'"
  check "$t" "[ \"\$(line_of 'FAIL daemon running')\" -lt \"\$(line_of '  The daemon did not load')\" ]"
  # And on a second paste, what start said.
  : >"$box/all"
  START=fails
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'What brain said as it started:' '$box/all'"
  check "$t" "grep -qx '  brain start: launchctl could not load the daemon (example)' '$box/all'"
  # Running, it says nothing of either.
  rm -rf "$box"
  setup
  run_setup "$version"
  check "$t" "! grep -q 'What brain said' '$box/all'"
}

# A config that names ~/brain is what says the folder is brain's, whatever its mark says now.
a_lost_mark_does_not_block_its_own_brain() {
  local t=${FUNCNAME[0]}
  setup
  installed "$version" "$box/home/brain"
  mkdir -p "$box/home/brain"
  echo "my own words" >"$box/home/brain/today.md"
  NAME=
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "! grep -q 'brain did not make' '$box/all'"
  check "$t" "grep -qx 'ran brain start' '$box/all'"
  check "$t" "[ \"\$(cat '$box/home/brain/today.md')\" = 'my own words' ]"
}

a_set_up_brain_whose_folder_is_gone_is_told_so() {
  local t=${FUNCNAME[0]}
  setup
  installed "$version" "$box/home/brain"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'brain is already set up on this Mac with its notes at $box/home/brain, but there is no folder there now, so setup stopped without changing anything; put that folder back, then paste the same line again in Terminal on this Mac.' '$box/all'"
  says_one_sentence "$t"
  check "$t" "! grep -q '^ran curl\\|^ran installer\\|^ran brain setup\\|^ran brain start' '$box/all'"
  check "$t" "[ ! -e '$box/home/brain' ]"
}

# Finder leaves .DS_Store in a folder it has shown; it is no note.
a_finder_file_is_no_note() {
  local t=${FUNCNAME[0]}
  setup
  mkdir -p "$box/home/brain/inbox"
  echo finder >"$box/home/brain/.DS_Store"
  echo finder >"$box/home/brain/inbox/.DS_Store"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "grep -qx 'PASS notes folder $box/home/brain' '$box/all'"
  # Beside a file of the person's, the folder is still theirs.
  rm -rf "$box"
  setup
  mkdir -p "$box/home/brain"
  echo finder >"$box/home/brain/.DS_Store"
  echo "my own words" >"$box/home/brain/today.md"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'brain did not make' '$box/all'"
}

# A find that fails has not shown the folder empty.
a_folder_find_fails_on_is_not_empty() {
  local t=${FUNCNAME[0]}
  setup
  printf '#!/bin/sh\nexit 1\n' >"$box/bin/find"
  chmod +x "$box/bin/find"
  mkdir -p "$box/home/brain"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'brain did not make' '$box/all'"
  check "$t" "! grep -q '^ran ' '$box/all'"
}

an_unreadable_extension_is_refused_in_words() {
  local t=${FUNCNAME[0]}
  setup
  echo "not a zip" >"$box/release/$mcpb"
  (cd "$box/release" && { sha brain.pkg; sha "$mcpb"; } >SHA256SUMS)
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx '$mcpb is not the extension brain $version releases, as it cannot be read as one, so it was not opened; paste the same line again in Terminal on this Mac.' '$box/all'"
  check "$t" "! grep -q '^ran open' '$box/all'"
}

# A BRAIN_HOME of the shell's is not where this setup reads or writes.
another_brain_home_is_not_touched() {
  local t=${FUNCNAME[0]}
  setup
  mkdir -p "$box/other/config"
  printf 'vault = "/elsewhere/notes"\n' >"$box/other/config/config.toml"
  cp "$box/other/config/config.toml" "$box/before"
  OTHER_HOME="$box/other"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "cmp -s '$box/other/config/config.toml' '$box/before'"
  check "$t" "grep -qx 'vault = \"$box/home/brain\"' '$box/home/Library/Application Support/nz.omit.brain/config.toml'"
  check "$t" "grep -qx 'PASS notes folder $box/home/brain' '$box/all'"
}

# What the script checks a release against is what the release is made from.
the_lists_match_the_release() {
  local t=${FUNCNAME[0]} listed
  setup
  listed=$(sed -n "s/^diff <(printf '%s\\\\n' \(.*\)) <(.*/\1/p" "$here/verify-mcpb.sh")
  check "$t" "[ -n '$listed' ]"
  check "$t" "[ \"\$(sed -n 's/^packed=\"\\(.*\\)\"\$/\\1/p' '$here/setup-mac.sh')\" = ' $listed ' ]"
  check "$t" "[ \"\$(sed -n 's/^team=//p' '$here/setup-mac.sh')\" = \"\$(cat '$here/../crates/brain/src/keys/team_id')\" ]"
}

# A manifest that starts as an option of osascript's is handed over as an argument, so it is only
# text: read as an option, it would run as code and answer "same".
a_manifest_that_reads_as_an_option_is_only_text() {
  local t=${FUNCNAME[0]}
  setup
  real_osascript
  printf '%s' '-efunction run(argv) { return "same"; }' >"$box/manifest"
  pack "" "$box/manifest"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'as its manifest is not the one brain $version was tagged with, so it was not opened' '$box/all'"
  check "$t" "! grep -q '^ran open' '$box/all'"
}

# A file curl fetched carries no quarantine flag, so Gatekeeper is asked here, before anything is
# installed.
refuses_a_package_gatekeeper_refuses() {
  local t=${FUNCNAME[0]}
  setup
  SPCTL=refuses
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qE '^ran spctl --assess --type install [^ ]+/brain.pkg\$' '$box/all'"
  check "$t" "grep -qx 'macOS Gatekeeper does not accept brain.pkg, so nothing was installed.' '$box/all'"
  check "$t" "! grep -q 'rejected' '$box/all'"
  nothing_installed "$t"
  # Accepted, it is asked after the signature and before the install.
  rm -rf "$box"
  setup
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "[ \"\$(line_of 'ran pkgutil')\" -lt \"\$(line_of 'ran spctl')\" ]"
  check "$t" "[ \"\$(line_of 'ran spctl')\" -lt \"\$(line_of 'ran installer')\" ]"
}

# A start that fails before launchctl reaches the old daemon leaves it running: that is no PASS.
a_start_that_fails_over_a_running_daemon_is_no_pass() {
  local t=${FUNCNAME[0]}
  setup
  installed 0.12.1 "$box/home/brain"
  mkdir -p "$box/home/brain"
  STATUS_DAEMON=true START=fails NAME=
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'FAIL daemon running' '$box/all'"
  check "$t" "grep -qx 'What brain said as it started:' '$box/all'"
  check "$t" "grep -qx '  brain start: launchctl could not load the daemon (example)' '$box/all'"
  check "$t" "! grep -q 'what is in my brain' '$box/all'"
  check "$t" "! grep -q '^ran open -g' '$box/all'"
  check "$t" "[ \"\$(grep -c '^ran brain start' '$box/all')\" = 1 ]"
}

a_name_of_spaces_is_no_name() {
  local t=${FUNCNAME[0]}
  setup
  NAME='   '
  printf 'Test Person\n' >"$box/tty"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "grep -q 'Type your name' '$box/all'"
  check "$t" "grep -qF -- '--me=Test Person ' '$box/all'"
  check "$t" "! grep -qF -- '--me=   ' '$box/all'"
}

# pkgutil's Status and Notarization lines count only as lines of their own.
status_lines_are_read_from_their_start() {
  local t=${FUNCNAME[0]}
  setup
  SIGNATURE=midline
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'does not carry the signature' '$box/all'"
  nothing_installed "$t"
  rm -rf "$box"
  setup
  SIGNATURE=notary_midline
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'brain.pkg is not notarised by Apple, so nothing was installed.' '$box/all'"
  nothing_installed "$t"
}

# A signed package of an older brain under this release's name is installed, but that brain is
# never set up or started over a store a newer one may have written.
a_package_of_another_version_is_not_run() {
  local t=${FUNCNAME[0]}
  setup
  INSTALLS=0.13.0
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'brain.pkg installed a brain that does not say it is $version, so setup stopped before setting brain up or starting it.' '$box/all'"
  check "$t" "! grep -q '^ran brain setup\\|^ran brain start\\|^ran open' '$box/all'"
}

# The same over a brain already set up at ~/brain, which would otherwise only be started.
a_package_of_another_version_is_not_started_over_a_set_up_brain() {
  local t=${FUNCNAME[0]}
  setup
  installed "$version" "$box/home/brain"
  mkdir -p "$box/home/brain"
  INSTALLS=0.13.0
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q '^ran installer' '$box/all'"
  check "$t" "grep -qx 'brain.pkg installed a brain that does not say it is $version, so setup stopped before setting brain up or starting it.' '$box/all'"
  check "$t" "! grep -q '^ran brain setup\\|^ran brain start\\|^ran open' '$box/all'"
}

# A notice brain gives in every answer, until the person answers it, is shown once however often
# status is read.
a_notice_in_every_answer_is_shown_once() {
  local t=${FUNCNAME[0]}
  setup
  NOTICE='an invented notice that stays until it is answered' NOTICE_EVERY=1 STATUS_INDEX=false
  run_setup "$version"
  check "$t" "[ \"\$(grep -c '^ran brain status' '$box/all')\" -gt 1 ]"
  check "$t" "[ \"\$(grep -c 'an invented notice' '$box/all')\" = 1 ]"
}

# The program brain.pkg overwrites is the one read, link or no link.
a_newer_program_without_its_link_is_left_as_it_is() {
  local t=${FUNCNAME[0]}
  setup
  installed 0.15.0 "$box/home/brain" nolink
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'brain 0.15.0 is already on this Mac, newer than $version' '$box/all'"
  check "$t" "! grep -q '^ran curl\\|^ran installer' '$box/all'"
}

every_download_holds_to_https() {
  local t=${FUNCNAME[0]}
  setup
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "[ \"\$(grep -c '^ran curl ' '$box/all')\" -ge 3 ]"
  check "$t" "! grep '^ran curl ' '$box/all' | grep -v -- ' --proto =https --proto-redir =https --tlsv1.2 '"
}

# brain says a notice once, to the status that asks first, so one a poll takes is shown after the
# PASS and FAIL lines, with its control characters made spaces.
a_notice_is_shown_once_and_plainly() {
  local t=${FUNCNAME[0]} index
  for index in true false; do
    setup
    NOTICE='an invented notice\u001b[2J that brain gives once'
    STATUS_INDEX=$index
    run_setup "$version"
    check "$t" "[ \"\$(grep -c 'an invented notice' '$box/all')\" = 1 ]"
    check "$t" "grep -qx 'an invented notice \\[2J that brain gives once' '$box/all'"
    check "$t" "! grep -q \$'\\x1b' '$box/all'"
    check "$t" "[ \"\$(line_of 'an invented notice')\" -gt \"\$(line_of 'Claude Desktop opened the extension')\" ]"
    [ "$index" = true ] || rm -rf "$box"
  done
}

no_window_says_what_to_do() {
  local t=${FUNCNAME[0]}
  setup
  run_setup "$version"
  check "$t" "[ \"\$(line_of 'If no window appears, open Claude Desktop, sign in, and paste the same line again.')\" = \"\$((\$(line_of 'Claude Desktop now shows a window for brain.') + 1))\" ]"
}

# The release line packs the two licence lists too, from 0.13.2 on, and 0.14.0 is cut from it.
an_extension_with_the_release_lines_lists_is_taken() {
  local t=${FUNCNAME[0]}
  setup
  pack "" "" "COPYRIGHT-library.html THIRD-PARTY-CRATES.txt"
  run_setup "$version"
  check "$t" '[ "$status" = 0 ]'
  check "$t" "grep -q '^ran open -b' '$box/all'"
}

an_extension_with_one_list_is_refused() {
  local t=${FUNCNAME[0]} one
  for one in COPYRIGHT-library.html THIRD-PARTY-CRATES.txt; do
    setup
    pack "" "" "$one"
    run_setup "$version"
    check "$t" '[ "$status" != 0 ]'
    check "$t" "grep -q 'as it holds other files than a release packs' '$box/all'"
    check "$t" "! grep -q '^ran open -b' '$box/all'"
    [ "$one" = THIRD-PARTY-CRATES.txt ] || rm -rf "$box"
  done
}

an_installer_that_fails_says_what_macos_said() {
  local t=${FUNCNAME[0]}
  setup
  INSTALLER=fails
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx '  installer: an invented refusal of the package' '$box/all'"
  check "$t" "grep -qx 'macOS did not install brain.pkg; what it said is above.' '$box/all'"
}

a_setup_that_fails_says_what_brain_said() {
  local t=${FUNCNAME[0]}
  setup
  SETUP=fails
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx '  brain setup: an invented reason it stopped' '$box/all'"
  check "$t" "grep -qx 'brain setup did not finish; what it said is above.' '$box/all'"
  check "$t" "! grep -q '^ran open' '$box/all'"
}

no_brain_after_the_install_is_said() {
  local t=${FUNCNAME[0]}
  setup
  INSTALLER=empty
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'brain.pkg installed, but brain is not in $box/home/.local/bin' '$box/all'"
  check "$t" "! grep -q '^ran brain' '$box/all'"
}

# A config that is a link to nothing is still a config: brain was set up here, and it is left.
a_config_that_links_nowhere_is_left_as_it_is() {
  local t=${FUNCNAME[0]} config
  setup
  config="$box/home/Library/Application Support/nz.omit.brain/config.toml"
  mkdir -p "${config%/*}"
  ln -s "$box/nowhere.toml" "$config"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'brain is already set up on this Mac, but its config at .* could not be read' '$box/all'"
  check "$t" "[ -L '$config' ] && [ ! -e '$config' ]"
  check "$t" "! grep -q '^ran curl\\|^ran installer' '$box/all'"
  check "$t" "[ ! -e '$box/home/brain' ]"
}

# An index brain cannot use is said in its own key, with search_indexes_built still true: it is no
# PASS, in the wait as in the check, and why is said as JSON reads it, a quote as a quote and each
# control character, C0 or C1, as a space.
an_index_brain_cannot_use_is_no_pass() {
  local t=${FUNCNAME[0]}
  setup
  INDEX='the index was built for \"Work notes\"\u001b[2J then\u009bK'
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -qx 'FAIL index built' '$box/all'"
  check "$t" "[ \"\$(grep -c '^ran brain status' '$box/all')\" -gt 1 ]"
  check "$t" "grep -qxF 'brain says of its index: the index was built for \"Work notes\" [2J then K' '$box/all'"
  check "$t" "! LC_ALL=C grep -q \$'\\x1b\\|\\xc2\\x9b' '$box/all'"
  check "$t" "! grep -q '^ran open -g' '$box/all'"
}

# A config that names ~/brain another way, with a trailing slash or as ~/Brain, over a file at
# ~/brain: the folder test holds for it. A Mac's disk already gives ~/Brain that file; elsewhere
# a link does.
a_config_that_spells_a_file_another_way_is_left() {
  local t=${FUNCNAME[0]} spelling config
  for spelling in "brain/" Brain; do
    setup
    config="$box/home/Library/Application Support/nz.omit.brain/config.toml"
    installed "$version" "$box/home/$spelling"
    echo "not a folder" >"$box/home/brain"
    [ "$spelling" = brain/ ] || [ "$box/home/Brain" -ef "$box/home/brain" ] ||
      ln -s "$box/home/brain" "$box/home/Brain"
    run_setup "$version"
    check "$t" '[ "$status" != 0 ]'
    check "$t" "grep -q 'with its notes at $box/home/brain, but there is no folder there now' '$box/all'"
    check "$t" "! grep -q '^ran curl\\|^ran installer' '$box/all'"
    [ "$spelling" = Brain ] || rm -rf "$box"
  done
}

a_connection_never_answered_gives_up() {
  local t=${FUNCNAME[0]}
  setup
  CONNECT_HANG=1
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "! grep -q 'would wait for ever to connect' '$box/all'"
  check "$t" "grep -q 'could not be downloaded; check this Mac is online' '$box/all'"
  nothing_installed "$t"
}

# A config of the root strips to no text: the stop names it as the config has it.
a_config_of_the_root_is_named_as_it_is() {
  local t=${FUNCNAME[0]}
  setup
  installed "$version" /
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'brain is already set up on this Mac with its notes at /, so setup stopped' '$box/all'"
  check "$t" "! grep -q '^ran curl\\|^ran installer' '$box/all'"
}

# A newer prerelease is suggested by its three numbers, as a version the script reads.
a_newer_prerelease_names_a_version_that_reads() {
  local t=${FUNCNAME[0]}
  setup
  installed 0.15.0-rc.1 "$box/home/brain"
  run_setup "$version"
  check "$t" '[ "$status" != 0 ]'
  check "$t" "grep -q 'brain 0.15.0-rc.1 is already on this Mac, newer than $version, .* with 0.15.0 or a later version.' '$box/all'"
}

for t in sets_up_a_new_mac refuses_without_a_version refuses_intel_mac refuses_a_bad_checksum \
  refuses_a_bad_signature never_uses_sudo stops_on_a_notes_folder_brain_did_not_make \
  says_each_step_before_it_starts exits_nonzero_when_status_fails opens_the_mcpb_last \
  opens_the_ready_page_when_every_check_passes opens_no_page_when_a_check_fails \
  a_page_that_does_not_open_is_no_failure a_second_run_passes_and_asks_no_name_again \
  a_second_paste_is_not_taken_for_a_name a_half_made_notes_folder_is_taken_again \
  a_newer_brain_is_left_as_it_is an_older_brain_is_brought_up_to_this_version \
  a_brain_set_up_over_other_notes_is_left_as_it_is a_stalled_download_gives_up_and_says_so \
  the_example_is_named_once usage_is_never_passed_and_is_said a_second_run_keeps_their_choices \
  an_unreadable_setup_is_left_as_it_is a_missing_program_with_other_notes_is_left_as_it_is \
  a_stopped_daemon_is_started refuses_a_signer_that_only_holds_the_team_in_its_name \
  refuses_a_package_that_is_not_notarised refuses_an_extension_with_another_program \
  refuses_an_extension_with_another_manifest the_ready_page_stays_behind \
  refuses_a_version_that_is_not_three_numbers refuses_an_empty_obsidian_folder \
  a_blank_name_is_asked_again runs_through_a_pipe a_brain_already_set_up_is_only_started \
  the_counts_are_said_on_a_new_setup_only a_folder_in_another_spelling_is_the_same_folder \
  a_daemon_that_does_not_start_says_why a_lost_mark_does_not_block_its_own_brain \
  a_set_up_brain_whose_folder_is_gone_is_told_so a_finder_file_is_no_note \
  a_folder_find_fails_on_is_not_empty an_unreadable_extension_is_refused_in_words \
  another_brain_home_is_not_touched the_lists_match_the_release \
  a_manifest_that_reads_as_an_option_is_only_text refuses_a_package_gatekeeper_refuses \
  a_start_that_fails_over_a_running_daemon_is_no_pass a_name_of_spaces_is_no_name \
  status_lines_are_read_from_their_start a_package_of_another_version_is_not_run \
  a_newer_program_without_its_link_is_left_as_it_is every_download_holds_to_https \
  a_notice_is_shown_once_and_plainly no_window_says_what_to_do \
  an_extension_with_the_release_lines_lists_is_taken an_extension_with_one_list_is_refused \
  an_installer_that_fails_says_what_macos_said a_setup_that_fails_says_what_brain_said \
  no_brain_after_the_install_is_said a_config_that_links_nowhere_is_left_as_it_is \
  a_package_of_another_version_is_not_started_over_a_set_up_brain \
  a_notice_in_every_answer_is_shown_once an_index_brain_cannot_use_is_no_pass \
  a_config_that_spells_a_file_another_way_is_left a_connection_never_answered_gives_up \
  a_newer_prerelease_names_a_version_that_reads a_config_of_the_root_is_named_as_it_is; do
  this_failed=0
  "$t"
  [ "$this_failed" = 0 ] && echo "ok $t"
  rm -rf "$box"
done
exit "$failed"
