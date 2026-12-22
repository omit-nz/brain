#!/usr/bin/env bash
# Sets brain up on a Mac with Apple silicon from one line pasted into Terminal:
#
#   curl --proto '=https' -fsSL https://raw.githubusercontent.com/omit-nz/brain/main/scripts/setup-mac.sh | bash -s -- <version>
#
# Made for a person who has never used Terminal, following https://brain.omit.nz/setup alone.
# Six steps, each said on one line before it starts: check this Mac; download brain.pkg for the
# named release and check it against SHA256SUMS and its Developer ID signature; install it for this
# person alone, with no admin password; run `brain setup` over a new notes folder at ~/brain with
# usage counts, past sessions and auto-memory off; download and check the Claude Desktop extension,
# keep it in brain's data folder and open it, so Claude Desktop asks for the one click no script
# can make; and read `brain status` back as PASS or FAIL lines, exiting non-zero on any FAIL.
# When every line is PASS, and only then, it says so and opens https://brain.omit.nz/setup#ready
# in the browser, so the page knows: the part after # stays in the browser, and the address is
# the same for everyone, with no version, name or path in it. A page that does not open changes
# nothing: the PASS lines are the answer.
#
# Pasted again, it goes on from where it is: a notes folder brain made, or one an earlier run left
# holding only brain's own empty folders, is taken again, and a brain already set up keeps its
# name, so the name is asked only once. A brain already here that is newer than the version
# named, or set up over notes somewhere else, is left as it is and nothing is downloaded. A name
# that reads as the setup line itself, which pasting the line twice leaves waiting, is asked again.
# A download that stalls for a minute is given up and said.
#
# It writes only to ~/brain, ~/.local, brain's data folder and a temp folder removed on exit.
# brain.pkg itself also adds a PATH line to ~/.zprofile (pkg/scripts/postinstall). A folder at
# ~/brain that brain did not make stops it before anything is downloaded.
#
# Everything is in main, so bash has read the whole script before anything runs, and every
# command that could read stdin is given /dev/null: under `curl | bash` stdin is this script. The
# name is read from the terminal, /dev/tty, or from BRAIN_SETUP_TTY, which only its tests set.
set -euo pipefail

repo=omit-nz/brain
# The Apple team a release's brain.pkg is signed by (crates/brain/src/keys/team_id).
team=5BCNYRT23U
# The version every example names; the line that is pasted names its own.
example=0.13.2
one_line="curl --proto '=https' -fsSL https://raw.githubusercontent.com/$repo/main/scripts/setup-mac.sh | bash -s -- $example"
# The page that learns, in the browser alone, that every check passed.
ready=https://brain.omit.nz/setup#ready
again="paste the same line again in Terminal on this Mac"

say() { printf '%s\n' "$*"; }
stop() {
  printf '%s\n' "$*" >&2
  exit 1
}
# A transfer slower than 1 kB a second for a minute, as when the Wi-Fi drops, is given up.
fetch() {
  curl --proto '=https' --proto-redir '=https' --tlsv1.2 --retry 3 --speed-limit 1000 \
    --speed-time 60 -fsSL "$@" </dev/null
}
sha256() {
  if command -v shasum >/dev/null; then shasum -a 256 "$1"; else sha256sum "$1"; fi | cut -d' ' -f1
}

# The release's file $1, saved as $2 and checked against the release's SHA256SUMS in $3.
download() {
  fetch -o "$2" "$base/$1" ||
    stop "$1 for brain $version could not be downloaded; check this Mac is online, then $again."
  local expected
  expected=$(awk -v n="$1" '$2 == n || $2 == "*" n { print $1 }' "$3")
  if [ -z "$expected" ] || [ "$(sha256 "$2")" != "$expected" ]; then
    stop "$1 does not match SHA256SUMS for brain $version, so it was not used; $again."
  fi
}

# Whether version $1 is newer than $2, by their first three numbers.
newer() {
  local a b i
  IFS=. read -r -a a <<<"${1%%[-+]*}"
  IFS=. read -r -a b <<<"${2%%[-+]*}"
  for i in 0 1 2; do
    [ "${a[i]:-0}" -gt "${b[i]:-0}" ] && return 0
    [ "${a[i]:-0}" -lt "${b[i]:-0}" ] && return 1
  done
  return 1
}

# A name, and not the setup line, which a second paste leaves waiting where the name is read.
named() {
  case "$1" in "" | *"curl "* | *"|"* | *"://"*) return 1 ;; esac
}

# The value of a top-level key in `brain status --json`, which prints one key a line.
field() {
  printf '%s\n' "$status_json" | sed -n "s/^  \"$1\": //p" | sed 's/,$//; s/^"//; s/"$//'
}

main() {
  say "step 1 of 6: checking this Mac"
  version=${1:-}
  [ -n "$version" ] ||
    stop "Put the brain version at the end of the line you paste in Terminal on this Mac, as in: $one_line."
  version=${version#v}
  case "$version" in
    *[!0-9A-Za-z.+-]* | "" | [!0-9]*) stop "$1 is not a brain version; $again with one such as $example." ;;
    [0-9]*.[0-9]*.[0-9]*) ;;
    *) stop "$1 is not a brain version; $again with one such as $example." ;;
  esac
  local arm macos
  arm=$(sysctl -n hw.optional.arm64 2>/dev/null || true)
  if [ "$(uname -s)" != Darwin ] || [ "$arm" != 1 ]; then
    stop "brain runs only on a Mac with Apple silicon (M1 or later), and this computer has another processor."
  fi
  macos=$(sw_vers -productVersion)
  case "${macos%%.*}" in
    *[!0-9]* | "") stop "This Mac did not say which macOS it runs, and brain needs macOS 13 or later." ;;
  esac
  [ "${macos%%.*}" -ge 13 ] ||
    stop "brain needs macOS 13 or later and this Mac has macOS $macos; update macOS in System Settings, then $again."
  vault="$HOME/brain"
  if [ -e "$vault" ] || [ -L "$vault" ]; then
    # brain's own: marked as made by brain, or holding no file at all, as a setup that stopped
    # before its first index leaves it.
    if [ -L "$vault" ] || [ ! -d "$vault" ] || [ ! -r "$vault" ] || [ ! -x "$vault" ] ||
      ! { grep -qx 'made = true' "$vault/.brain" 2>/dev/null ||
        [ -z "$(find "$vault" ! -type d 2>/dev/null | head -n 1)" ]; }; then
      stop "There is already a folder at $vault that brain did not make, so setup stopped without touching it; rename or move it, then $again."
    fi
  fi
  # A brain already here: one newer than this version is not replaced by it, and one set up over
  # notes elsewhere is not pointed at a new folder. One set up at $vault keeps its name.
  status_json=
  set_up=
  if [ -x "$HOME/.local/bin/brain" ]; then
    local had
    had=$("$HOME/.local/bin/brain" --version 2>/dev/null </dev/null | awk '{ print $2 }' || true)
    case "$had" in
      [0-9]*.[0-9]*.[0-9]*)
        if newer "$had" "$version"; then
          stop "brain $had is already on this Mac, newer than $version, so setup stopped without changing it; $again with $had or a later version."
        fi
        ;;
    esac
    status_json=$("$HOME/.local/bin/brain" status --json 2>/dev/null </dev/null || true)
    set_up=$(field vault)
    if [ -n "$set_up" ] && [ "$set_up" != null ] && [ "$set_up" != "$vault" ]; then
      stop "brain is already set up on this Mac with its notes at $set_up, so setup stopped without changing it."
    fi
  fi

  base="https://github.com/$repo/releases/download/v$version"
  work=$(mktemp -d "${TMPDIR:-/tmp}/brain-setup.XXXXXX")
  trap 'rm -rf "$work"' EXIT

  say "step 2 of 6: downloading brain $version, about 36 MB, shows nothing for up to three minutes"
  fetch -o "$work/SHA256SUMS" "$base/SHA256SUMS" ||
    stop "brain $version could not be downloaded; check this Mac is online and the version is right, then $again."
  download brain.pkg "$work/brain.pkg" "$work/SHA256SUMS"
  local signature
  if ! signature=$(pkgutil --check-signature "$work/brain.pkg" 2>&1 </dev/null) ||
    ! grep -q 'Status: signed by a developer certificate issued by Apple for distribution' <<<"$signature" ||
    ! grep -q "Developer ID Installer: .* ($team)" <<<"$signature"; then
    stop "brain.pkg does not carry the signature of omit's Apple developer account (team $team), so nothing was installed."
  fi

  say "step 3 of 6: installing brain for you alone, with no password, about 30 seconds"
  installer -pkg "$work/brain.pkg" -target CurrentUserHomeDirectory >"$work/installer.log" 2>&1 </dev/null || {
    sed 's/^/  /' "$work/installer.log" >&2
    stop "macOS did not install brain.pkg; what it said is above."
  }
  # The PATH line brain.pkg adds reaches a new Terminal window only, so this one is told here.
  export PATH="$HOME/.local/bin:$PATH"
  [ -x "$HOME/.local/bin/brain" ] || stop "brain.pkg installed, but brain is not in $HOME/.local/bin; $again."

  say "step 4 of 6: setting up your notes folder at $vault, up to a minute"
  local name=${BRAIN_NAME:-} tty=${BRAIN_SETUP_TTY:-/dev/tty} me=()
  # A brain set up here before keeps the name it was given, so it is not asked again.
  if [ "$set_up" != "$vault" ]; then
    if ! named "$name"; then
      (: <"$tty") 2>/dev/null || stop "setup could not ask for your name; $again."
      exec 3<"$tty"
    fi
    while ! named "$name"; do
      [ -z "$name" ] ||
        say "That is the setup line, pasted twice, and not a name; it was not run again."
      printf 'Type your name, as brain writes it on your notes, then press Return: '
      read -r name <&3 || stop "setup could not ask for your name; $again."
    done
    me=(--me "$name")
  fi
  brain setup ${me[@]+"${me[@]}"} --vault "$vault" --usage off --sessions off --memory off \
    >"$work/setup.log" 2>&1 </dev/null || {
    sed 's/^/  /' "$work/setup.log" >&2
    stop "brain setup did not finish; what it said is above."
  }

  local data="$HOME/Library/Application Support/nz.omit.brain"
  local mcpb="brain-$version.mcpb"
  say "step 5 of 6: connecting Claude Desktop, about 27 MB, shows nothing for up to two minutes"
  download "$mcpb" "$work/$mcpb" "$work/SHA256SUMS"
  # Kept where Claude Desktop can still read it once the temp folder is gone.
  mkdir -p "$data"
  mv -f "$work/$mcpb" "$data/$mcpb"
  say "If Claude Desktop is not installed, get it from claude.com/download first, then $again."
  local opened=PASS
  open "$data/$mcpb" </dev/null || opened=FAIL
  if [ "$opened" = PASS ]; then
    say "Claude Desktop now shows a window for brain. Click Install in that window. This one click is yours: no script can make it."
  fi

  say "step 6 of 6: checking brain, up to 30 seconds"
  status_json=
  local tries=0
  while [ "$tries" -lt 15 ]; do
    status_json=$(brain status --json 2>/dev/null </dev/null || true)
    [ "$(field daemon)" = true ] && [ "$(field search_indexes_built)" = true ] && break
    tries=$((tries + 1))
    sleep 2
  done
  local failed=0 line
  for line in \
    "$([ "$(field daemon)" = true ] && echo PASS || echo FAIL) daemon running" \
    "$([ "$(field search_indexes_built)" = true ] && echo PASS || echo FAIL) index built" \
    "$([ "$(field vault)" = "$vault" ] && echo PASS || echo FAIL) notes folder $vault" \
    "$([ "$(field version)" = "$version" ] && echo PASS || echo FAIL) brain $version" \
    "$opened Claude Desktop opened the extension"; do
    say "$line"
    case "$line" in FAIL*) failed=1 ;; esac
  done
  [ "$failed" = 0 ] ||
    stop "brain is not ready yet: each FAIL line above says what did not work; $again."
  say "Now in Claude Desktop, ask: what is in my brain?"
  say "Opening $ready in your browser, so the setup page shows that brain is ready."
  open "$ready" </dev/null >/dev/null 2>&1 || true
}

main "$@"
