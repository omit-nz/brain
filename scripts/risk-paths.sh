#!/usr/bin/env bash
# Says whether a change needs the owner's label: it does unless every path it touches is listed in
# safe-paths.txt, beside this script.
#
#   risk-paths.sh <base> <head>   what <head> changed since it left <base>
#   risk-paths.sh < paths         one path a line; for a rename give the old path and the new
#
# Prints "no label needed" and exits 0, or "label needed" with the paths that need it and exits 1.
# No paths, or anything it cannot tell, is "label needed" too, with why on stderr, and exits 2.
#
# Run main's copy, never the pull request's: a change could bring a script and a list of its own.
set -uo pipefail
export LC_ALL=C

cannot_tell() {
  echo "label needed"
  echo "risk-paths.sh: $1" >&2
  exit 2
}

here=$(cd "$(dirname "$0")" && pwd) || cannot_tell "cannot find its own folder"
list=$here/safe-paths.txt
if [ ! -f "$list" ] || [ ! -r "$list" ]; then cannot_tell "cannot read $list"; fi

# Only these two shapes, so no line can take in a whole tree.
name='[A-Za-z0-9_.-]+'
full="^$name(/$name)*\$"
dated="^$name(/$name)*/20\\*\\.md\$"
safe=()
while IFS= read -r line || [ -n "$line" ]; do
  case $line in '' | '#'*) continue ;; esac
  [[ $line =~ $full || $line =~ $dated ]] || cannot_tell "safe-paths.txt has a line it does not know: $line"
  safe+=("$line")
done <"$list"
[ "${#safe[@]}" -gt 0 ] || cannot_tell "safe-paths.txt lists nothing"

is_safe() {
  local entry file
  # The check never clears a change to itself, whatever the list says.
  case $1 in scripts/risk-paths.* | scripts/safe-paths.txt) return 1 ;; esac
  for entry in "${safe[@]}"; do
    [ "$1" = "$entry" ] && return 0
    case $entry in *'/20*.md') ;; *) continue ;; esac
    file=${1#"${entry%'20*.md'}"}
    [ "$file" != "$1" ] || continue
    case $file in */*) ;; 20*.md) return 0 ;; esac
  done
  return 1
}

paths=$(mktemp) || cannot_tell "cannot make a temporary file"
trap 'rm -f "$paths"' EXIT
case $# in
  0)
    [ ! -t 0 ] || cannot_tell "give a base and a head, or paths on stdin"
    # A NUL ends each path below, as git ends them.
    tr '\n' '\0' >"$paths" || cannot_tell "cannot read the paths"
    ;;
  2)
    base=$(git rev-parse --verify --quiet --end-of-options "$1^{commit}") || cannot_tell "no commit $1"
    head=$(git rev-parse --verify --quiet --end-of-options "$2^{commit}") || cannot_tell "no commit $2"
    # With renames off a rename is a delete and an add, so both its paths are here.
    git diff --name-only -z --no-renames --no-relative --no-ext-diff --ignore-submodules=none \
      "$base...$head" -- >"$paths" || cannot_tell "git cannot compare $1 and $2"
    ;;
  *) cannot_tell "give a base and a head, or paths on stdin" ;;
esac

seen=0
risky=()
while IFS= read -r -d '' path || [ -n "$path" ]; do
  [ -n "$path" ] || continue
  seen=$((seen + 1))
  is_safe "$path" || risky+=("$path")
done <"$paths"
[ "$seen" -gt 0 ] || cannot_tell "no paths"

if [ "${#risky[@]}" -gt 0 ]; then
  echo "label needed"
  printf '  %q\n' "${risky[@]}"
  exit 1
fi
echo "no label needed"
