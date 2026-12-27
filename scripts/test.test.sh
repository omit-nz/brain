#!/usr/bin/env bash
# Tests for test.sh and .githooks/pre-commit, with cargo stubbed on PATH.
# Runs on Linux and macOS.
#
# Usage: test.test.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT
box=$(cd "$box" && pwd -P)
failed=0

mkdir -p "$box/bin" "$box/repo/scripts" "$box/repo/.githooks" "$box/home" "$box/elsewhere"
cp "$here/test.sh" "$here/no-dashes.sh" "$here/no-waits.sh" "$box/repo/scripts/"
cp "$here/../.githooks/pre-commit" "$box/repo/.githooks/"

# Each call is a line of where it ran, the runtime it was given and its arguments.
cat >"$box/bin/cargo" <<'EOF'
#!/bin/sh
printf '%s|%s|%s\n' "$(pwd -P)" "${ORT_DYLIB_PATH:-}" "$*" >>"$CARGO_LOG"
if [ "$1" = "${CARGO_FAIL:-}" ]; then exit 3; fi
EOF
chmod +x "$box/bin/cargo"
export PATH="$box/bin:$PATH" CARGO_LOG="$box/cargo.log" HOME="$box/home"
unset ORT_DYLIB_PATH

# check <what> <wanted> <got>
check() {
  if [ "$2" = "$3" ]; then
    echo "ok: $1"
  else
    printf 'FAIL: %s\n  wanted: %s\n  got:    %s\n' "$1" "$2" "$3"
    failed=1
  fi
}

ran() {
  cat "$CARGO_LOG" 2>/dev/null || true
  : >"$CARGO_LOG"
}

(cd "$box/elsewhere" && sh "$box/repo/scripts/test.sh" -E 'test(a b)')
check "tests its own checkout, passing arguments on" \
  "$box/repo||nextest run -E test(a b)" "$(ran)"

lib="$HOME/Library/Application Support/nz.omit.brain/bin/brain-current/lib"
mkdir -p "$lib"
: >"$lib/libonnxruntime.dylib"
sh "$box/repo/scripts/test.sh"
check "names the installed runtime" "$box/repo|$lib/libonnxruntime.dylib|nextest run" "$(ran)"
ORT_DYLIB_PATH=/other sh "$box/repo/scripts/test.sh"
check "keeps a runtime already named" "$box/repo|/other|nextest run" "$(ran)"

if CARGO_FAIL=nextest sh "$box/repo/scripts/test.sh"; then status=passed; else status=$?; fi
check "fails as the tests do" 3 "$status"
ran >/dev/null

cd "$box/repo"
git init -q
git config user.name test
git config user.email test@example.com
git config commit.gpgsign false
git config core.hooksPath .githooks
chmod +x .githooks/pre-commit

commit() {
  git add -- "$1"
  if git commit -qm "$1" >/dev/null 2>&1; then echo committed; else echo refused; fi
}

echo a >notes.md
check "a commit of no Rust is made" committed "$(commit notes.md)"
check "and nothing is run for it" "" "$(ran)"

linted="$box/repo||fmt --all --check
$box/repo||clippy --workspace --all-targets --locked -- -D warnings"
waits="$box/repo||test --quiet --locked -p brain-repo-rules --test source waits::"
for file in Cargo.toml Cargo.lock clippy.toml; do
  echo a >"$file"
  check "$file is committed once it passes" committed "$(commit "$file")"
  check "$file runs fmt and clippy" "$linted" "$(ran)"
done
echo a >a.rs
check "a.rs is committed once it passes" committed "$(commit a.rs)"
check "a.rs runs fmt, clippy and the wait check" "$linted
$waits" "$(ran)"
echo a >a.test.py
check "a test of no Rust is committed once it passes" committed "$(commit a.test.py)"
check "a test of no Rust runs the wait check alone" "$waits" "$(ran)"

for failing in fmt clippy test; do
  echo "$failing" >a.rs
  check "a failing $failing refuses the commit" refused "$(CARGO_FAIL=$failing commit a.rs)"
done

exit "$failed"
