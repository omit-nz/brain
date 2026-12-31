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

home=$(mktemp -d)
run
check "fresh home: exits 0" "$code" 0
check "fresh home: one PATH line" "$(count "$home/.zprofile")" 1
# shellcheck disable=SC2016
check "fresh home: the line written" "$(cat "$home/.zprofile")" 'export PATH="$HOME/.local/bin:$PATH" # added by brain.pkg'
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

home=$(mktemp -d)
# shellcheck disable=SC2016
printf 'export PATH="$HOME/.local/bin:$PATH"\n' >"$home/.zprofile"
run
check "a PATH line the person wrote: nothing is added" "$(count "$home/.zprofile")" 0
rm -rf "$home"

# The folder in every way a PATH line ends it.
# shellcheck disable=SC2016
for line in 'export PATH="$PATH:$HOME/.local/bin"' 'PATH=~/.local/bin:$PATH' 'export PATH=$PATH:~/.local/bin' \
  'export PATH="$HOME/.local/bin/:$PATH"' 'export PATH="$PATH:${HOME}/.local/bin" # mine' \
  'export PATH="$HOME"/.local/bin:$PATH' 'export PATH=/opt/x:"$HOME/.local/bin":$PATH' \
  'PATH=$PATH:~/.local/bin; export PATH' 'PATH="$PATH:$HOME/.local/bin/"; export PATH'; do
  home=$(mktemp -d)
  printf '%s\n' "$line" >"$home/.zprofile"
  run
  check "$line: nothing is added" "$(count "$home/.zprofile")" 0
  rm -rf "$home"
done

# The home's own path, one a pattern would misread among them.
top=$(mktemp -d)
for name in plain 'a.b+c (d)'; do
  home="$top/$name"
  for line in "export PATH=\"$home/.local/bin:\$PATH\"" "export PATH=\$PATH:'$home/.local/bin'"; do
    mkdir -p "$home"
    printf '%s\n' "$line" >"$home/.zprofile"
    run
    check "the path of the home $name: nothing is added" "$(count "$home/.zprofile")" 0
    rm -rf "$home"
  done
done
home="$top/a.b"
mkdir -p "$home"
# shellcheck disable=SC2016
printf 'export PATH="%s/.local/bin:$PATH"\n' "$top/aXb" >"$home/.zprofile"
run
check "the path of a home that only looks like it: the PATH line is added" "$(count "$home/.zprofile")" 1
rm -rf "$top"

# A line that has the words and does not put the folder on the PATH.
# shellcheck disable=SC2016
for line in 'export PATH="$PATH:$HOME/.local/binaries"' 'export PATH="$PATH:$HOME/.local/bin-old"' \
  'export PATH="$PATH:$HOME/.local/bin/tools"' 'export PATH="/opt/x:$PATH" # not ~/.local/bin' \
  'export PATH="/opt/x:$PATH"; ls ~/.local/bin' 'export PATH="$PATH:$HOME/proj/.local/bin"' \
  'export PATH="$PATH:/usr/.local/bin"' 'export PATH="$PATH:/x$HOME/.local/bin"' 'PATH=~other/.local/bin:$PATH' \
  'export PATH="$PATH:$HOMEBREW/.local/bin"' 'export PATH="$PATH:$OTHER/.local/bin"' \
  'export PATH="$PATH:/Users/other/.local/bin"' 'export PATH="~/.local/bin:$PATH"' \
  "PATH='\$HOME/.local/bin':\$PATH" 'export PATH="$PATH:$HOME/.local/bin+old"' \
  'export PATH="$HOME/.local/bin~:$PATH"' 'export PATH="$HOME/.local/bin@2:$PATH"' \
  'export PATH="$HOME/.local/bin,x:$PATH"' 'export PATH="$HOME/.local/bin"/tools:$PATH' \
  'export PATH="$HOME/.local/bin"-old:$PATH'; do
  home=$(mktemp -d)
  printf '%s\n' "$line" >"$home/.zprofile"
  run
  check "$line: the PATH line is added" "$(count "$home/.zprofile")" 1
  rm -rf "$home"
done

# A line that sets the PATH only sometimes: inside an `if`, or for one command.
# shellcheck disable=SC2016
for line in '  export PATH="$HOME/.local/bin:$PATH"' '	PATH=~/.local/bin:$PATH' "  export PATH=\"@HOME@/.local/bin:\$PATH\""; do
  home=$(mktemp -d)
  line=$(printf '%s' "$line" | sed "s|@HOME@|$home|")
  printf 'if [ "$(uname)" = none ]; then\n%s\nfi\n' "$line" >"$home/.zprofile"
  run
  check "in an if, $line: the PATH line is added" "$(count "$home/.zprofile")" 1
  rm -rf "$home"
done
# After a line that could open a block, a function, a string, a heredoc or a continuation, no line counts,
# whatever seems to close it. The line the installer then adds is still found by the next install.
# shellcheck disable=SC2016
own='export PATH="$HOME/.local/bin:$PATH"'
# shellcheck disable=SC1003,SC2016
for above in 'if false; then' 'if false\nthen' 'if false; then # fi\nif true; then :; fi' \
  'if false; then if true; then\n:\nfi' 'case x in\ny)' 'for x in; do' 'while false\ndo' \
  'if false; then\necho "wi fi"' 'if false; then\necho ${done}' 'if false; then\necho "(done)"' \
  'if false; then\ncase x in\ndone) : ;;\nesac' 'if false; then\ncat <<END\nfi\nEND' 'if false; then\nx="\nfi\n"' \
  '[ "$x" = " #" ] || if false; then' 'f() {' 'f()\n{' 'function f\n{' 'false && {' 'false &&' 'false && \\' \
  'false && # why' 'false ||' 'cat <<END' 'x="' "x='" "x='\"' y=\"''" 'x=$(' 'x=`' 'echo \\' '(' \
  'while read -r x; do :; done<"$f"' 'alias a="x; if y"'; do
  home=$(mktemp -d)
  printf '%b\n%s\n' "$above" "$own" >"$home/.zprofile"
  run
  check "after a line that could open more, $above: the PATH line is added" "$(count "$home/.zprofile")" 1
  run
  check "and a second install adds no other" "$(count "$home/.zprofile")" 1
  rm -rf "$home"
done
# shellcheck disable=SC1003,SC2016
for above in '# if this, then (that) \\' 'eval "$(/opt/homebrew/bin/brew shellenv)"' '. "$HOME/.cargo/env"' \
  'export FOO="a b"' "alias ll='ls -l'" 'x=${FOO}/y' 'fi_x=1; format=2' '' '  export BAR=1 '; do
  home=$(mktemp -d)
  printf '%b\n%s\n' "$above" "$own" >"$home/.zprofile"
  run
  check "a PATH line after plain lines, $above: nothing is added" "$(count "$home/.zprofile")" 0
  rm -rf "$home"
done

# shellcheck disable=SC2016
for line in 'PATH="$HOME/.local/bin:$PATH" some-command' 'PATH=~/.local/bin:$PATH some-command "a;b"' \
  'PATH="$PATH:$HOME/.local/bin" some-command "a b"' 'PATH=$PATH:"$HOME/.local/bin" ./run; ls' \
  'PATH="/Applications/My App/bin:$HOME/.local/bin" some-command' "PATH='@HOME@/.local/bin' some-command" \
  'PATH=/My\ App:~/.local/bin some-command'; do
  home=$(mktemp -d)
  line=$(printf '%s' "$line" | sed "s|@HOME@|$home|")
  printf '%s\n' "$line" >"$home/.zprofile"
  run
  check "$line: the PATH line is added" "$(count "$home/.zprofile")" 1
  rm -rf "$home"
done

# One command with a PATH of its own does not hide a line that sets it, nor does a space in a value.
# shellcheck disable=SC2016
for line in 'PATH="$HOME/.local/bin:$PATH" some-command\nexport PATH="$HOME/.local/bin:$PATH"' \
  'PATH="$HOME/.local/bin:/Applications/My App/bin:$PATH"' 'PATH=/My\\ App:~/.local/bin:$PATH' \
  'PATH="$HOME/.local/bin:$PATH" # mine' 'PATH="$HOME/.local/bin:$PATH" && export PATH'; do
  home=$(mktemp -d)
  # shellcheck disable=SC2059
  printf "$line\n" >"$home/.zprofile"
  run
  check "$line: nothing is added" "$(count "$home/.zprofile")" 0
  rm -rf "$home"
done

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
