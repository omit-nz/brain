#!/usr/bin/env bash
# Stage gitleaks, the release pinned here by version and SHA-256, for Linux x64.
#
# Usage: fetch-gitleaks.sh <dir>
# Prints the path of the staged binary.
set -euo pipefail

dir=${1:?usage: fetch-gitleaks.sh <dir>}

mkdir -p "$dir"
curl --retry 5 --retry-all-errors --proto '=https' -fsSL -o "$dir/gitleaks.tgz" \
  https://github.com/gitleaks/gitleaks/releases/download/v8.28.0/gitleaks_8.28.0_linux_x64.tar.gz
echo "a65b5253807a68ac0cafa4414031fd740aeb55f54fb7e55f386acb52e6a840eb  $dir/gitleaks.tgz" | sha256sum -c - >&2
tar -xzf "$dir/gitleaks.tgz" -C "$dir" gitleaks
echo "$dir/gitleaks"
