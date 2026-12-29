#!/usr/bin/env bash
# Stage gitleaks, the release pinned here by version and SHA-256, for Linux x64.
#
# Usage: fetch-gitleaks.sh <dir>
# Prints the path of the staged binary.
set -euo pipefail

sha256=a65b5253807a68ac0cafa4414031fd740aeb55f54fb7e55f386acb52e6a840eb
dir=${1:?usage: fetch-gitleaks.sh <dir>}

host="$(uname -s) $(uname -m)"
if [ "$host" != "Linux x86_64" ]; then
  echo "fetch-gitleaks.sh: the pinned gitleaks does not run on $host: set GITLEAKS to a gitleaks binary" >&2
  exit 1
fi

mkdir -p "$dir"
trap 'rm -f "$dir/gitleaks.tgz"' EXIT
curl --retry 5 --retry-all-errors --connect-timeout 30 --speed-limit 1000 --speed-time 60 --proto '=https' -fsSL -o "$dir/gitleaks.tgz" \
  https://github.com/gitleaks/gitleaks/releases/download/v8.28.0/gitleaks_8.28.0_linux_x64.tar.gz
if command -v sha256sum >/dev/null; then got=$(sha256sum "$dir/gitleaks.tgz" | cut -d' ' -f1); else got=$(shasum -a 256 "$dir/gitleaks.tgz" | cut -d' ' -f1); fi
if [ "$got" != "$sha256" ]; then
  echo "fetch-gitleaks.sh: gitleaks.tgz has SHA-256 $got, expected $sha256" >&2
  exit 1
fi
tar -xzf "$dir/gitleaks.tgz" -C "$dir" gitleaks
echo "$dir/gitleaks"
