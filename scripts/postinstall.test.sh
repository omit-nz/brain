#!/bin/sh
# Tests for pkg/scripts/postinstall: it links a brain that runs and puts ~/.local/bin on the PATH
# in ~/.zprofile, once; with no brain that runs it changes neither and fails the install. Each case
# runs it with a home of its own.
# These live here and not in pkg/scripts/, which build-pkg.sh packs whole into brain.pkg.
#
# Usage: sh scripts/postinstall.test.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)
script="$here/../pkg/scripts/postinstall"
failed=0
marker='# added by brain.pkg'

check() {
  if [ "$2" = "$3" ]; then
    echo "ok: $1"
  else
    echo "FAIL: $1 (wanted '$3', got '$2')" >&2
    failed=1
  fi
}

# Runs the script in a fresh home; leaves its exit code in $code, its stdout in $home/out and its
# stderr in $home/err.
run() {
  code=0
  HOME="$home" sh "$script" >"$home/out" 2>"$home/err" || code=$?
}

# Puts a stand-in where the package puts brain: asked its version it answers, else it runs $1.
install_brain() {
  dir="$home/Library/Application Support/nz.omit.brain/bin/brain-current"
  mkdir -p "$dir"
  printf '#!/bin/sh\n[ "$*" != --version ] || exit 0\n%s\n' "$1" >"$dir/brain"
  chmod +x "$dir/brain"
}

# A home as the package leaves it: a brain in place that runs.
fresh_home() {
  home=$(mktemp -d)
  install_brain 'exit 0'
}

count() { grep -c -F "$marker" "$1" || true; }

fresh_home
run
check "fresh home: exits 0" "$code" 0
check "fresh home: one PATH line" "$(count "$home/.zprofile")" 1
# shellcheck disable=SC2016
check "fresh home: the line written" "$(cat "$home/.zprofile")" 'export PATH="$HOME/.local/bin:$PATH" # added by brain.pkg'
check "fresh home: brain is linked" "$(test -L "$home/.local/bin/brain" && echo yes)" yes
rm -rf "$home"

fresh_home
printf 'alias ll="ls -l"' >"$home/.zprofile"
run
check "no trailing newline: exits 0" "$code" 0
check "no trailing newline: the alias keeps its own line" "$(sed -n 1p "$home/.zprofile")" 'alias ll="ls -l"'
check "no trailing newline: the PATH line is its own line" "$(sed -n 2p "$home/.zprofile" | grep -c -F "$marker")" 1
rm -rf "$home"

fresh_home
# shellcheck disable=SC2016
printf '# export PATH="$HOME/.local/bin:$PATH"\n' >"$home/.zprofile"
run
check "a commented-out PATH line: the PATH line is added" "$(count "$home/.zprofile")" 1
rm -rf "$home"

fresh_home
: >"$home/.zprofile"
run
check "an empty profile: no blank line before the PATH line" "$(sed -n 1p "$home/.zprofile" | grep -c -F "$marker")" 1
rm -rf "$home"

fresh_home
printf 'export FOO=1\n' >"$home/.zprofile"
run
check "a profile ending in a newline: no blank line added" "$(sed -n 2p "$home/.zprofile" | grep -c -F "$marker")" 1
rm -rf "$home"

fresh_home
run
run
check "second run: still one PATH line" "$(count "$home/.zprofile")" 1
check "second run: exits 0" "$code" 0
rm -rf "$home"

fresh_home
printf 'alias lb="ls ~/.local/bin"\n' >"$home/.zprofile"
run
check "an alias that mentions .local/bin: the PATH line is added" "$(count "$home/.zprofile")" 1
rm -rf "$home"

fresh_home
# shellcheck disable=SC2016
printf 'export PATH="$HOME/.local/bin:$PATH"\n' >"$home/.zprofile"
run
check "a PATH line the person wrote: nothing is added" "$(count "$home/.zprofile")" 0
rm -rf "$home"

fresh_home
printf 'export FOO=1\n' >"$home/.zprofile"
chmod 444 "$home/.zprofile"
if [ "$(id -u)" -eq 0 ]; then
  echo "skip: unwritable ~/.zprofile (root writes it anyway)"
else
  run
  check "unwritable profile: exits 0" "$code" 0
  check "unwritable profile: brain is still linked" "$(test -L "$home/.local/bin/brain" && echo yes)" yes
  check "unwritable profile: says what to do" "$(grep -c 'add ~/.local/bin to PATH manually' "$home/err")" 1
  check "unwritable profile: left as it was" "$(cat "$home/.zprofile")" 'export FOO=1'
fi
chmod 644 "$home/.zprofile"
rm -rf "$home"

fresh_home
printf 'export FOO=1\n' >"$home/.zprofile"
chmod 200 "$home/.zprofile"
if [ "$(id -u)" -eq 0 ]; then
  echo "skip: unreadable ~/.zprofile (root reads it anyway)"
else
  run
  run
  check "unreadable profile: exits 0" "$code" 0
  check "unreadable profile: says what to do" "$(grep -c 'add ~/.local/bin to PATH manually' "$home/err")" 1
  chmod 600 "$home/.zprofile"
  check "unreadable profile: left as it was" "$(cat "$home/.zprofile")" 'export FOO=1'
fi
chmod 600 "$home/.zprofile"
rm -rf "$home"

home=$(mktemp -d)
# shellcheck disable=SC2016
install_brain 'echo "$* in $(pwd)" >>"$HOME/asked"'
run
check "installed brain: exits 0" "$code" 0
check "installed brain: asked once to take over, from /" "$(cat "$home/asked" 2>/dev/null)" 'take-over in /'
check "installed brain with nothing to do: says nothing" "$(cat "$home/out" "$home/err")" ''
rm -rf "$home"

home=$(mktemp -d)
# shellcheck disable=SC2016
install_brain 'echo "${TMPDIR-none} ${BRAIN_HOME-none}" >"$HOME/handed"'
TMPDIR=/installer-only BRAIN_HOME=/another-brain run
check "installed brain: handed neither the installer's TMPDIR nor another BRAIN_HOME" "$(cat "$home/handed" 2>/dev/null)" 'none none'
rm -rf "$home"

home=$(mktemp -d)
install_brain 'echo "brain: no" >&2; exit 1'
run
check "failed take-over: exits 0" "$code" 0
check "failed take-over: said" "$(grep -c "brain.pkg: brain's daemon was not restarted" "$home/err" || true)" 1
check "failed take-over: brain is still linked" "$(test -L "$home/.local/bin/brain" && echo yes)" yes
rm -rf "$home"

# Puts a stand-in in the app bundle beside the root one, each saying which of them ran.
install_bundle() {
  # shellcheck disable=SC2016
  install_brain 'echo "root $*" >>"$HOME/ran"'
  inside="$1/Contents/MacOS/brain"
  mkdir -p "$1/Contents/MacOS"
  # shellcheck disable=SC2016
  printf '#!/bin/sh\n[ "$*" != --version ] || exit 0\necho "bundle $*" >>"$HOME/ran"\n' >"$inside"
  chmod +x "$inside"
}

# Leaves the brain at $1 unable to run, as $2 says.
spoil() {
  case $2 in
    missing) rm "$1" ;;
    not-executable) chmod -x "$1" ;;
    dies) printf '#!/bin/sh\nexit 137\n' >"$1" ;;
  esac
}

# A link from an earlier install.
earlier_link() {
  mkdir -p "$home/.local/bin"
  ln -s /earlier/brain "$home/.local/bin/brain"
}

home=$(mktemp -d)
current="$home/Library/Application Support/nz.omit.brain/bin/brain-current"
install_bundle "$current/Brain.app"
run
check "a bundle: its brain takes over" "$(cat "$home/ran" 2>/dev/null)" 'bundle take-over'
check "a bundle: the link names its brain" "$(readlink "$home/.local/bin/brain")" "$current/Brain.app/Contents/MacOS/brain"
check "a bundle: says nothing" "$(cat "$home/out" "$home/err")" ''
rm -rf "$home"

for broken in missing not-executable dies; do
  home=$(mktemp -d)
  current="$home/Library/Application Support/nz.omit.brain/bin/brain-current"
  install_bundle "$current/Brain.app"
  spoil "$current/Brain.app/Contents/MacOS/brain" "$broken"
  run
  check "a bundle's brain $broken: exits 0" "$code" 0
  check "a bundle's brain $broken: the link names the root brain" "$(readlink "$home/.local/bin/brain")" "$current/brain"
  check "a bundle's brain $broken: the root brain takes over" "$(cat "$home/ran" 2>/dev/null)" 'root take-over'
  check "a bundle's brain $broken: said" "$(grep -c "brain.pkg: the brain in $current/Brain.app did not run, so the app was removed and brain runs from $current/brain" "$home/err" || true)" 1
  check "a bundle's brain $broken: the app is removed" "$(test -e "$current/Brain.app" && echo there)" ''
  rm -rf "$home"

  home=$(mktemp -d)
  current="$home/Library/Application Support/nz.omit.brain/bin/brain-current"
  install_bundle "$current/Brain.app"
  spoil "$current/Brain.app/Contents/MacOS/brain" "$broken"
  spoil "$current/brain" "$broken"
  earlier_link
  run
  check "neither brain runs ($broken): fails the install" "$code" 1
  check "neither brain runs ($broken): the link is as it was" "$(readlink "$home/.local/bin/brain")" /earlier/brain
  check "neither brain runs ($broken): nothing takes over" "$(cat "$home/ran" 2>/dev/null)" ''
  check "neither brain runs ($broken): said" "$(grep -c 'brain.pkg: the brain just installed does not run' "$home/err" || true)" 1
  check "neither brain runs ($broken): the profile is as it was" "$(test -e "$home/.zprofile" && echo there)" ''
  check "neither brain runs ($broken): the app is left" "$(test -d "$current/Brain.app" && echo there)" there
  rm -rf "$home"
done

# An app that cannot be removed would still be the one picked, so nothing is linked or restarted.
home=$(mktemp -d)
current="$home/Library/Application Support/nz.omit.brain/bin/brain-current"
install_bundle "$current/Brain.app"
spoil "$current/Brain.app/Contents/MacOS/brain" dies
earlier_link
mkdir "$home/no-rm"
printf '#!/bin/sh\nexit 1\n' >"$home/no-rm/rm"
chmod +x "$home/no-rm/rm"
# Not on the call's own line: a shell may keep that PATH afterwards, and rm with it.
usual=$PATH
PATH="$home/no-rm:$PATH"
run
PATH=$usual
check "an app that cannot be removed: fails the install" "$code" 1
check "an app that cannot be removed: the link is as it was" "$(readlink "$home/.local/bin/brain")" /earlier/brain
check "an app that cannot be removed: nothing takes over" "$(cat "$home/ran" 2>/dev/null)" ''
check "an app that cannot be removed: said" "$(grep -c "brain.pkg: could not remove $current/Brain.app" "$home/err" || true)" 1
rm -rf "$home"

home=$(mktemp -d)
run
check "no brain in place: fails the install" "$code" 1
check "no brain in place: links nothing" "$(test -L "$home/.local/bin/brain" && echo there)" ''
rm -rf "$home"

home=$(mktemp -d)
current="$home/Library/Application Support/nz.omit.brain/bin/brain-current"
install_bundle "$home/elsewhere.app"
ln -s "$home/elsewhere.app" "$current/Brain.app"
run
check "a Brain.app that is a link: the root brain takes over" "$(cat "$home/ran" 2>/dev/null)" 'root take-over'
check "a Brain.app that is a link: the link names the root brain" "$(readlink "$home/.local/bin/brain")" "$current/brain"
rm -rf "$home"

home=$(mktemp -d)
printf '%s\n' "$marker" >"$home/.zprofile"
run
check "the marker alone: nothing is added" "$(wc -l <"$home/.zprofile" | tr -d ' ')" 1
rm -rf "$home"

exit "$failed"
