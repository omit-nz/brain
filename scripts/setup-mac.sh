#!/usr/bin/env bash
# Sets brain up on a Mac with Apple silicon from one line pasted into Terminal:
#
#   curl --proto '=https' -fsSL https://raw.githubusercontent.com/omit-nz/brain/main/scripts/setup-mac.sh | bash -s -- <version>
#
# For a person at home in Terminal, who finds this line in docs/install.md.
# Six steps, each said on one line before it starts: check this Mac; download brain.pkg for the
# named release and check it against SHA256SUMS, its Developer ID signature, Apple's notarisation
# and Gatekeeper's own assessment, as curl sets no quarantine flag and installer asks Gatekeeper
# nothing; install it for this person alone, with no admin password, and go on only if the brain
# it put in place says it is the version named; run `brain setup` over a new notes folder at
# ~/brain with past sessions and auto-memory off, and usage counts as brain sets them, which it
# says first, or `brain start` for a brain set up there before, whose daemon passes only when that
# start did; download the Claude Desktop extension, check it is the release's own, keep it in
# brain's data folder and open it in Claude Desktop, so Claude Desktop asks for the one click no
# script can make; and read `brain status` back as PASS or FAIL lines, then the notices brain gave
# as it was read, exiting non-zero on any FAIL. A daemon that is not running shows what brain said
# as it set up or started.
# When every line is PASS, and only then, it says so and opens https://brain.omit.nz/setup#ready
# in the browser, so the page knows: the part after # stays in the browser, and the address is
# the same for everyone, with no version, name or path in it. A page that does not open changes
# nothing: the PASS lines are the answer.
#
# Pasted again, it goes on from where it is. A brain whose config names ~/brain, in any spelling of
# that folder, is not set up again: the new brain.pkg is installed and `brain start` puts it to
# work, so its name and every choice made since stay as they are. Without a config, a notes folder
# brain made, or one an earlier run left holding only brain's own empty folders and Finder's
# .DS_Store files, is taken again, and the name is asked. A brain already here that is newer than
# the version named, or whose config names notes somewhere else, names a ~/brain that is gone, or
# cannot be read, is left as it is and nothing is downloaded. A name that reads as the setup line
# itself, which pasting the line twice leaves waiting, is asked again. A download that stalls for a
# minute is given up and said.
#
# It writes only to ~/brain, ~/.local, brain's data folder and a temp folder removed on exit.
# brain.pkg itself also adds a PATH line to ~/.zprofile (pkg/scripts/postinstall). A folder at
# ~/brain that brain did not make stops it before anything is downloaded. BRAIN_HOME is unset, so
# brain reads the config this script checks.
#
# Everything is in main, so bash has read the whole script before anything runs, and every
# command that could read stdin is given /dev/null: under `curl | bash` stdin is this script. The
# name is read from the terminal, /dev/tty, or from BRAIN_SETUP_TTY, which only its tests set.
set -euo pipefail
unset BRAIN_HOME

repo=omit-nz/brain
# The Apple team a release's brain.pkg is signed by (crates/brain/src/keys/team_id).
team=5BCNYRT23U
# The version every example names; the line that is pasted names its own.
example=0.14.0
one_line="curl --proto '=https' -fsSL https://raw.githubusercontent.com/$repo/main/scripts/setup-mac.sh | bash -s -- $example"
# Claude Desktop, by its bundle id, so the extension opens there or the open fails.
claude=com.anthropic.claudefordesktop
# The page that learns, in the browser alone, that every check passed.
ready=https://brain.omit.nz/setup#ready
again="paste the same line again in Terminal on this Mac"

say() { printf '%s\n' "$*"; }
stop() {
  printf '%s\n' "$*" >&2
  exit 1
}
# A connection not answered in 30 seconds, or a transfer slower than 1 kB a second for a minute,
# as when the Wi-Fi drops, is given up, and not tried again: a retry starts only in the first 30
# seconds.
fetch() {
  curl --proto '=https' --proto-redir '=https' --tlsv1.2 --connect-timeout 30 --retry 3 \
    --retry-max-time 30 --speed-limit 1000 --speed-time 60 -fsSL "$@" </dev/null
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

# A name, and not the setup line, which a second paste leaves waiting where the name is read. A
# name of spaces alone is none, typed or in BRAIN_NAME.
named() {
  [ -n "${1//[[:space:]]/}" ] && ! pasted "$1"
}
pasted() {
  case "$1" in *"curl "* | *"|"* | *"://"*) return 0 ;; esac
  return 1
}

# Whether $1 and $2 name one folder: the same text, or one folder on disk, as ~/brain and ~/Brain
# are on a Mac's disk.
same_folder() {
  [ "$1" = "$2" ] || [ "$1" -ef "$2" ]
}

# Whether $1 is a version of three plain numbers.
plain() {
  [[ $1 =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
}

# The top-level vault of brain's config at $1, before any table; empty when it holds none that
# reads as a plain quoted path.
configured() {
  awk '/^[[:space:]]*\[/ { exit }
    /^vault = "[^"\\]*"$/ { sub(/^vault = "/, ""); sub(/"$/, ""); print; exit }' "$1" </dev/null
}

# Whether the JSON manifests $1 and $2 are the same once $2's version is set to $3, read by the
# JavaScript macOS ships in osascript, as no jq or node is on a new Mac.
same_manifest() {
  local js='function run(argv) {
  function sorted(v) {
    if (Array.isArray(v)) return v.map(sorted);
    if (v === null || typeof v !== "object") return v;
    var o = Object.create(null);
    Object.keys(v).sort().forEach(function (k) { o[k] = sorted(v[k]); });
    return o;
  }
  var packed = JSON.parse(argv[0]), tagged = JSON.parse(argv[1]);
  tagged.version = argv[2];
  return JSON.stringify(sorted(packed)) === JSON.stringify(sorted(tagged)) ? "same" : "other";
}'
  # After --, the manifests are only arguments: osascript reads options after -e, so a manifest
  # that starts with -e would otherwise run as code.
  [ "$(osascript -l JavaScript -e "$js" -- "$(cat "$1")" "$(cat "$2")" "$3" 2>/dev/null </dev/null)" = same ]
}

# The files a release packs in its extension: these, as main packs them, or these with the two
# licence lists that scripts/verify-mcpb.sh on the release line packs, which the release this
# line names is cut from.
packed=" LICENSE NOTICE icon.png manifest.json server/brain "
packed_release_line=" COPYRIGHT-library.html LICENSE NOTICE THIRD-PARTY-CRATES.txt icon.png manifest.json server/brain "

# Stops unless the extension at $1 is the release's own: its program the brain just installed,
# the files a release packs and no other, and the tag's manifest with only its version set.
check_extension() {
  local list files why=
  list=$(unzip -Z1 "$1" 2>/dev/null </dev/null) || list=
  files=" $(printf '%s\n' "$list" | grep -v '/$' | LC_ALL=C sort | tr '\n' ' ' || true)"
  if [ -z "$list" ]; then
    why="it cannot be read as one"
  elif [ "$files" != "$packed" ] && [ "$files" != "$packed_release_line" ]; then
    why="it holds other files than a release packs"
  elif ! unzip -p "$1" server/brain 2>/dev/null </dev/null | cmp -s - "$HOME/.local/bin/brain"; then
    why="its program is not the brain just installed"
  else
    unzip -p "$1" manifest.json >"$work/packed.json" 2>/dev/null </dev/null || true
    fetch -o "$work/tagged.json" "https://raw.githubusercontent.com/$repo/refs/tags/v$version/mcpb/manifest.json" ||
      stop "The manifest of brain $version could not be downloaded to check the extension; check this Mac is online, then $again."
    same_manifest "$work/packed.json" "$work/tagged.json" "$version" ||
      why="its manifest is not the one brain $version was tagged with"
  fi
  [ -z "$why" ] || stop "${1##*/} is not the extension brain $version releases, as $why, so it was not opened; $again."
}

# Whether brain's index is built and can be used: an index brain cannot use is said in an
# "index" key, with search_indexes_built perhaps still true. Its words are read by said_in.
index_ready() {
  [ "$(field search_indexes_built)" = true ] && [ -z "$(field index)" ]
}

# The value of a top-level key in `brain status --json`, which prints one key a line.
field() {
  printf '%s\n' "$status_json" | sed -n "s/^  \"$1\": //p" | sed 's/,$//; s/^"//; s/"$//'
}

# What key $1 of the `brain status --json` in $2 says, one a line: each of its notices, or why
# its index cannot be used. Read as JSON, with every control character made a space. brain gives
# most notices in one answer only, so every poll is read, and some, as the fence that lost notes,
# in every answer until the person answers them, so each line is printed once.
said_in() {
  case "$2" in *"\"$1\": []"*) return 0 ;; *"\"$1\": "*) ;; *) return 0 ;; esac
  local js='function run(argv) {
    var said = JSON.parse(argv[1])[argv[0]];
    return [].concat(said == null ? [] : said).map(function (n) {
      return String(n).replace(/[\u0000-\u001f\u007f-\u009f]+/g, " ").trim();
    }).filter(function (n) { return n !== ""; }).join("\n");
  }'
  osascript -l JavaScript -e "$js" -- "$1" "$2" 2>/dev/null </dev/null || true
}

main() {
  say "step 1 of 6: checking this Mac"
  version=${1:-}
  [ -n "$version" ] ||
    stop "Put the brain version at the end of the line you paste in Terminal on this Mac, as in: $one_line."
  version=${version#v}
  plain "$version" || stop "$1 is not a brain version; $again with one such as $example."
  local arm macos
  arm=$(sysctl -n hw.optional.arm64 2>/dev/null || true)
  if [ "$(uname -s)" != Darwin ] || [ "$arm" != 1 ]; then
    stop "brain runs only on a Mac with Apple silicon (M1 or later), and this computer has another processor."
  fi
  macos=$(sw_vers -productVersion 2>/dev/null </dev/null || true)
  case "${macos%%.*}" in
    *[!0-9]* | "") stop "This Mac did not say which macOS it runs, and brain needs macOS 13 or later." ;;
  esac
  [ "${macos%%.*}" -ge 13 ] ||
    stop "brain needs macOS 13 or later and this Mac has macOS $macos; update macOS in System Settings, then $again."
  vault="$HOME/brain"
  # A brain already here: one newer than this version is not replaced by it.
  local data="$HOME/Library/Application Support/nz.omit.brain"
  local config="$data/config.toml"
  # The program brain.pkg puts in place, read where it is and not through the link to it.
  local current="$data/bin/brain-current/brain"
  if [ -x "$current" ]; then
    local had
    had=$("$current" --version 2>/dev/null </dev/null | awk '{ print $2 }' || true)
    if plain "${had%%[-+]*}" && newer "${had%%[-+]*}" "$version"; then
      stop "brain $had is already on this Mac, newer than $version, so setup stopped without changing it; $again with ${had%%[-+]*} or a later version."
    fi
  fi
  # Its config is the one source of where its notes are: none is a new setup, one at $vault the
  # same person again, whose brain is only started, and anything else, one that cannot be read
  # included, is left.
  set_up=
  if [ -e "$config" ] || [ -L "$config" ]; then
    local named_in folder
    named_in=$(configured "$config" 2>/dev/null || true)
    [ -n "$named_in" ] ||
      stop "brain is already set up on this Mac, but its config at $config could not be read, so setup stopped without changing it."
    # Trailing slashes aside, so ~/brain/ is ~/brain; the folder test then holds for whichever
    # spelling is the same place, ~/Brain on a Mac's disk too.
    folder=${named_in%"${named_in##*[!/]}"}
    same_folder "$folder" "$vault" ||
      stop "brain is already set up on this Mac with its notes at $named_in, so setup stopped without changing it."
    [ -d "$vault" ] ||
      stop "brain is already set up on this Mac with its notes at $vault, but there is no folder there now, so setup stopped without changing anything; put that folder back, then $again."
    set_up=1
  elif [ -e "$vault" ] || [ -L "$vault" ]; then
    # brain's own: marked as made by brain, or holding no file but Finder's .DS_Store, as a setup
    # that stopped before its first index leaves it. brain's own setup refuses a .brain that is a
    # link, and an Obsidian vault that is not yet brain's, even an empty one; a folder find cannot
    # read all of is not known to be empty.
    local found
    if [ -L "$vault" ] || [ ! -d "$vault" ] || [ ! -r "$vault" ] || [ ! -x "$vault" ] ||
      [ -L "$vault/.brain" ] ||
      ! { grep -qx 'made = true' "$vault/.brain" 2>/dev/null ||
        { [ ! -e "$vault/.obsidian" ] && [ ! -L "$vault/.obsidian" ] &&
          found=$(find "$vault" ! -type d ! -name .DS_Store 2>&1 </dev/null) && [ -z "$found" ]; }; }; then
      stop "There is already a folder at $vault that brain did not make, so setup stopped without touching it; rename or move it, then $again."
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
  # The signer's line whole, so a name that only holds the team id in it does not pass.
  if ! signature=$(pkgutil --check-signature "$work/brain.pkg" 2>&1 </dev/null) ||
    ! grep -Eq '^[[:space:]]*Status: signed by a developer certificate issued by Apple for distribution' <<<"$signature" ||
    ! grep -Eq "^[[:space:]]*1\. Developer ID Installer: [^()]+ \($team\)$" <<<"$signature"; then
    stop "brain.pkg does not carry the signature of omit's Apple developer account (team $team), so nothing was installed."
  fi
  grep -Eq '^[[:space:]]*Notarization: trusted by the Apple notary service' <<<"$signature" ||
    stop "brain.pkg is not notarised by Apple, so nothing was installed."
  # Gatekeeper's own assessment, revocation included, which a file curl fetched never gets. The
  # pkgutil checks above stay, as Gatekeeper can be switched off.
  spctl --assess --type install "$work/brain.pkg" >/dev/null 2>&1 </dev/null ||
    stop "macOS Gatekeeper does not accept brain.pkg, so nothing was installed."

  say "step 3 of 6: installing brain for you alone, with no password, about 30 seconds"
  installer -pkg "$work/brain.pkg" -target CurrentUserHomeDirectory >"$work/installer.log" 2>&1 </dev/null || {
    sed 's/^/  /' "$work/installer.log" >&2
    stop "macOS did not install brain.pkg; what it said is above."
  }
  # The PATH line brain.pkg adds reaches a new Terminal window only, so this one is told here.
  export PATH="$HOME/.local/bin:$PATH"
  [ -x "$HOME/.local/bin/brain" ] || stop "brain.pkg installed, but brain is not in $HOME/.local/bin; $again."
  # A package of another version under this release's name would run an older brain over a newer
  # store: nothing is set up or started with it.
  [ "$(brain --version 2>/dev/null </dev/null | awk '{ print $2 }' || true)" = "$version" ] ||
    stop "brain.pkg installed a brain that does not say it is $version, so setup stopped before setting brain up or starting it."

  # What brain said as it set up or started, shown if its daemon is not running at the end.
  # A start that failed leaves the old daemon up, so the daemon line passes only with it.
  local said did started=1
  if [ -n "$set_up" ]; then
    # Set up before: started on the new program, with its name and every choice kept as it is.
    say "step 4 of 6: starting brain over your notes folder at $vault, up to a minute"
    said="$work/start.log" did=started
    brain start >"$said" 2>&1 </dev/null || started=0
  else
    say "step 4 of 6: setting up your notes folder at $vault, up to a minute"
    local name=${BRAIN_NAME:-} tty=${BRAIN_SETUP_TTY:-/dev/tty}
    if ! named "$name"; then
      (: <"$tty") 2>/dev/null || stop "setup could not ask for your name; $again."
      exec 3<"$tty"
      while ! named "$name"; do
        ! pasted "$name" ||
          say "That is the setup line, pasted twice, and not a name; it was not run again."
        printf 'Type your name, as brain writes it on your notes, then press Return: '
        read -r name <&3 || {
          echo
          stop "setup could not ask for your name; $again."
        }
      done
      exec 3<&-
    fi
    say "brain sends omit one report a day of counts of its own use, never note text, titles, questions or paths. To turn that off: ~/.local/bin/brain usage off"
    said="$work/setup.log" did="set up"
    brain setup --vault "$vault" --me="$name" --sessions off --memory off >"$said" 2>&1 </dev/null || {
      sed 's/^/  /' "$said" >&2
      stop "brain setup did not finish; what it said is above."
    }
  fi

  local mcpb="brain-$version.mcpb"
  say "step 5 of 6: connecting Claude Desktop, about 27 MB, shows nothing for up to two minutes"
  download "$mcpb" "$work/$mcpb" "$work/SHA256SUMS"
  check_extension "$work/$mcpb"
  # Kept where Claude Desktop can still read it once the temp folder is gone.
  mkdir -p "$data"
  mv -f "$work/$mcpb" "$data/$mcpb"
  say "If Claude Desktop is not installed, get it from claude.com/download first, then $again."
  local opened=PASS
  open -b "$claude" "$data/$mcpb" </dev/null >/dev/null 2>&1 || opened=FAIL
  if [ "$opened" = PASS ]; then
    say "Claude Desktop now shows a window for brain. Click Install in that window. This one click is yours: no script can make it."
    say "If no window appears, open Claude Desktop, sign in, and paste the same line again."
  fi

  say "step 6 of 6: checking brain, up to 30 seconds"
  status_json=
  local tries=0 notices='' new
  while :; do
    status_json=$(brain status --json 2>/dev/null </dev/null || true)
    new=$(said_in notices "$status_json")
    [ -z "$new" ] || notices="$notices$new
"
    [ "$(field daemon)" = true ] && index_ready && break
    tries=$((tries + 1))
    [ "$tries" -lt 15 ] || break
    sleep 2
  done
  local failed=0 line
  for line in \
    "$([ "$(field daemon)" = true ] && [ "$started" = 1 ] && echo PASS || echo FAIL) daemon running" \
    "$(index_ready && echo PASS || echo FAIL) index built" \
    "$(same_folder "$(field vault)" "$vault" && echo PASS || echo FAIL) notes folder $vault" \
    "$([ "$(field version)" = "$version" ] && echo PASS || echo FAIL) brain $version" \
    "$opened Claude Desktop opened the extension"; do
    say "$line"
    case "$line" in FAIL*) failed=1 ;; esac
  done
  [ -z "$(field index)" ] || say "brain says of its index: $(said_in index "$status_json")"
  # Each once, in the order first seen.
  [ -z "$notices" ] || printf '%s' "$notices" | awk '!seen[$0]++'
  if [ "$(field daemon)" != true ] || [ "$started" != 1 ]; then
    say "What brain said as it $did:"
    sed 's/^/  /' "$said"
  fi
  [ "$failed" = 0 ] ||
    stop "brain is not ready yet: each FAIL line above says what did not work; $again."
  say "Now in Claude Desktop, ask: what is in my brain?"
  say "Opening $ready in your browser, so the setup page shows that brain is ready."
  open -g "$ready" </dev/null >/dev/null 2>&1 || true
}

main "$@"
