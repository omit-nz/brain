#!/bin/sh
# Tests for pkg/scripts/postinstall: it links brain and puts ~/.local/bin on the PATH in
# ~/.zprofile, once, and never fails the install. Each case runs it with a home of its own.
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

# Puts a stand-in that runs $1 where the package puts brain.
install_brain() {
  dir="$home/Library/Application Support/nz.omit.brain/bin/brain-current"
  mkdir -p "$dir"
  printf '#!/bin/sh\n%s\n' "$1" >"$dir/brain"
  chmod +x "$dir/brain"
}

count() { grep -c -F "$marker" "$1" || true; }

# How many times the person's own folder is on the PATH once a shell has read the profile.
on_path() {
  # shellcheck disable=SC2016
  env -i HOME="$home" PATH=/usr/bin:/bin sh -c '. "$HOME/.zprofile"; printf "%s\n" "$PATH"' |
    tr ':' '\n' | grep -c -F -x "$home/.local/bin" || true
}

home=$(mktemp -d)
run
check "fresh home: exits 0" "$code" 0
check "fresh home: one PATH line" "$(count "$home/.zprofile")" 1
# shellcheck disable=SC2016
check "fresh home: the line written" "$(cat "$home/.zprofile")" 'case ":$PATH:" in *":$HOME/.local/bin:"*) ;; *) export PATH="$HOME/.local/bin:$PATH" ;; esac # added by brain.pkg'
check "fresh home: brain is linked" "$(test -L "$home/.local/bin/brain" && echo yes)" yes
rm -rf "$home"

home=$(mktemp -d)
printf 'alias ll="ls -l"' >"$home/.zprofile"
run
check "no trailing newline: exits 0" "$code" 0
check "no trailing newline: the alias keeps its own line" "$(sed -n 1p "$home/.zprofile")" 'alias ll="ls -l"'
check "no trailing newline: the PATH line is its own line" "$(sed -n 2p "$home/.zprofile" | grep -c -F "$marker")" 1
rm -rf "$home"

home=$(mktemp -d)
# shellcheck disable=SC2016
printf '# export PATH="$HOME/.local/bin:$PATH"\n' >"$home/.zprofile"
run
check "a commented-out PATH line: the PATH line is added" "$(count "$home/.zprofile")" 1
rm -rf "$home"

home=$(mktemp -d)
: >"$home/.zprofile"
run
check "an empty profile: no blank line before the PATH line" "$(sed -n 1p "$home/.zprofile" | grep -c -F "$marker")" 1
rm -rf "$home"

home=$(mktemp -d)
printf 'export FOO=1\n' >"$home/.zprofile"
run
check "a profile ending in a newline: no blank line added" "$(sed -n 2p "$home/.zprofile" | grep -c -F "$marker")" 1
rm -rf "$home"

home=$(mktemp -d)
run
run
check "second run: still one PATH line" "$(count "$home/.zprofile")" 1
check "second run: exits 0" "$code" 0
rm -rf "$home"

home=$(mktemp -d)
printf 'alias lb="ls ~/.local/bin"\n' >"$home/.zprofile"
run
check "an alias that mentions .local/bin: the PATH line is added" "$(count "$home/.zprofile")" 1
rm -rf "$home"

# What the shell makes of the profile, whatever the person's own lines do.
# shellcheck disable=SC2016
for own in '' 'export PATH="$HOME/.local/bin:$PATH"' 'PATH=~/.local/bin:$PATH' \
  'if false; then\n  export PATH="$HOME/.local/bin:$PATH"\nfi' 'PATH="$HOME/.local/bin:$PATH" true' \
  'export PATH="$PATH:/Users/other/.local/bin"'; do
  for name in plain 'a b'; do
    top=$(mktemp -d)
    home="$top/$name"
    mkdir -p "$home"
    printf '%b\n' "$own" >"$home/.zprofile"
    run
    check "$name home, $own: the folder is on the PATH once" "$(on_path)" 1
    run
    check "$name home, $own: a second install adds nothing" "$(count "$home/.zprofile")" 1
    rm -rf "$top"
  done
done

home=$(mktemp -d)
# shellcheck disable=SC2016
printf 'export PATH="$HOME/.local/bin:$PATH" # added by brain.pkg\n' >"$home/.zprofile"
cp "$home/.zprofile" "$home/before"
run
check "the line an earlier install added: left as it is" "$(cmp -s "$home/before" "$home/.zprofile" && echo same)" same
rm -rf "$home"

home=$(mktemp -d)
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

home=$(mktemp -d)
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
run
check "no brain in place: says nothing" "$(cat "$home/out" "$home/err")" ''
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

home=$(mktemp -d)
printf '%s\n' "$marker" >"$home/.zprofile"
run
check "the marker alone: nothing is added" "$(wc -l <"$home/.zprofile" | tr -d ' ')" 1
rm -rf "$home"

exit "$failed"
