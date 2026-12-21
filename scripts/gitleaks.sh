#!/usr/bin/env bash
# Scans the git history of the checkout in the current directory for secrets.
#
# Usage: gitleaks.sh [<base> <head>]
# With no range, every commit the checkout holds, on every branch it fetched. With one, only the
# commits base..head: a pull request's own, so a leak pushed on another branch does not fail it.
#
# GITLEAKS names a gitleaks binary to use; without it the pinned release is fetched.
set -euo pipefail

range=()
if [ $# -gt 0 ]; then
  [ $# = 2 ] && [ -n "$1" ] && [ -n "$2" ] || { echo "usage: gitleaks.sh [<base> <head>]" >&2; exit 2; }
  range=("--log-opts=$1..$2")
fi

if [ -z "${GITLEAKS:-}" ]; then
  stage=$(mktemp -d)
  trap 'rm -rf "$stage"' EXIT
  GITLEAKS=$("$(dirname "$0")/fetch-gitleaks.sh" "$stage")
fi

"$GITLEAKS" git --redact --no-banner --ignore-gitleaks-allow "${range[@]}" .
