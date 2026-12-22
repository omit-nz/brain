#!/usr/bin/env bash
# Writes THIRD-PARTY-CRATES.txt, the notices of the crates compiled into brain: what cargo-about
# collects (about.toml, about.hbs), then what it leaves out (scripts/check-notices.py add).
# `check` fails when the committed file is not what it would write. Run it after a change to
# Cargo.lock.
#
# Usage: crate-notices.sh [check]
set -euo pipefail

version=0.9.3
cd "$(dirname "$0")/.."
tool=target/cargo-about-$version
if ! [ -x "$tool/bin/cargo-about" ]; then
  cargo install cargo-about --version "$version" --locked --features cli --root "$tool"
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
made=$work/made
# Offline, it reads the crates alone, so the same lockfile always makes the same file.
cargo fetch --locked
"$tool/bin/cargo-about" about generate --offline --locked --fail --manifest-path crates/brain/Cargo.toml \
  --config about.toml --output-file "$made" about.hbs
python3 -I scripts/check-notices.py add "$made"
# Some crates end their lines as Windows does, which .gitattributes would change on commit, and one
# parts its licence with a long dash, which scripts/no-dashes.sh refuses: it is written as a hyphen.
en=$(printf '\342\200\223')
em=$(printf '\342\200\224')
tr -d '\r' <"$made" | LC_ALL=C sed "s/$en/-/g; s/$em/-/g" >"$work/plain"

case ${1:-write} in
  write) cp "$work/plain" THIRD-PARTY-CRATES.txt ;;
  check)
    diff -u THIRD-PARTY-CRATES.txt "$work/plain" || {
      echo "crate-notices.sh: THIRD-PARTY-CRATES.txt is out of date; run scripts/crate-notices.sh" >&2
      exit 1
    } ;;
  *) echo "usage: crate-notices.sh [check]" >&2; exit 2 ;;
esac
