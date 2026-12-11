#!/bin/sh
# Refuses an en or em dash in what is being added.
#
#   no-dashes.sh             the lines staged, or with none staged those changed and not staged
#   no-dashes.sh --staged    the lines staged alone, as a pre-commit hook asks
#   no-dashes.sh <file>...   every line of the files
set -eu
export LC_ALL=C

# The two dashes by their bytes, so neither sits in this file.
en=$(printf '\342\200\223')
em=$(printf '\342\200\224')

diff_of() {
  git diff --no-color --no-ext-diff --no-textconv --src-prefix=a/ --dst-prefix=b/ -U0 "$@"
}

# The added lines of a diff on stdin that hold a dash, each after its file. A line is a header
# only before its file's first hunk, so an added line starting "++ " is read as a line.
added() {
  awk -v en="$en" -v em="$em" '
    /^diff / { hunk = 0; next }
    !hunk && /^\+\+\+ / { file = substr($0, 7); next }
    /^@@/ { hunk = 1; next }
    hunk && /^\+/ && (index($0, en) || index($0, em)) { print file ": " substr($0, 2) }
  '
}

case "${1:-}" in
  "" | --staged)
    changes=$(diff_of --cached)
    if [ -z "$changes" ] && [ -z "${1:-}" ]; then
      changes=$(diff_of)
    fi
    found=$(printf '%s\n' "$changes" | added)
    ;;
  *)
    for file in "$@"; do
      [ -r "$file" ] || { echo "no-dashes.sh: cannot read $file" >&2; exit 1; }
    done
    found=$(grep -HnF -e "$en" -e "$em" -- "$@" || true)
    ;;
esac

if [ -n "$found" ]; then
  echo "no-dashes.sh: use a hyphen, a comma or two sentences, not an en or em dash:" >&2
  printf '%s\n' "$found" >&2
  exit 1
fi
