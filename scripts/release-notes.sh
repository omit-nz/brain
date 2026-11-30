#!/usr/bin/env bash
# Writes a release's notes from the pull requests it holds, and refuses a release without notes.
#
#   release-notes.sh write <from> <to>  one section for each pull request merged in <from>..<to>,
#                                       oldest first: its title, and the first paragraph under
#                                       "What and why" (or of its body), with what that paragraph
#                                       leads into. A commit no pull request merged is listed by
#                                       its subject.
#   release-notes.sh check <tag>        fails when the tag's GitHub release has an empty body.
#
# Needs gh, jq, and for write the history of the range. GITHUB_REPOSITORY names the repository.
set -euo pipefail

repo=${GITHUB_REPOSITORY:-omit-nz/brain}

die() { echo "release-notes.sh: $*" >&2; exit 1; }

# Reads [{number, title, body}] and writes the sections. A title loses its type and a version
# written beside it, which the release already names.
# shellcheck disable=SC2016 # the dollar signs are jq's
sections='
def heading:
  sub("^[a-z]+(\\([^)]*\\))?!?: "; "")
  | sub("^[0-9]+\\.[0-9]+\\.[0-9]+: "; "")
  | sub(" \\([0-9]+\\.[0-9]+\\.[0-9]+\\)"; "")
  | sub(" \\(#[0-9]+\\)$"; "")
  | if startswith("brain ") then . else (.[:1] | ascii_upcase) + .[1:] end;
# One pass over the lines, so a fence is never cut open, a comment never shows and a section with
# nothing under it stays empty. A paragraph ending in ":" takes what it leads into.
def first_paragraph:
  gsub("\r"; "")
  | split("\n")
  | (map(test("^#+ *what and why"; "i")) | index(true)) as $at
  | if $at then .[$at + 1:] else . end
  | reduce .[] as $line ({out: [], fence: null, comment: false, done: false};
      if .done then .
      elif .comment then .comment = ($line | contains("-->") | not)
      elif .fence then
        .fence as $fence
        | .out += [$line]
        | if $line | test("^ {0,3}" + $fence) then .fence = null else . end
      elif $line | test("^\\s*<!--") then .comment = ($line | contains("-->") | not)
      elif $line | test("^\\s*$") then
        if .out == [] then .
        elif .out[-1] | endswith(":") then .out += [""]
        else .done = true end
      elif $line | test("^#{1,6}(\\s|$)") then
        if .out == [] and ($at | not) then . else .done = true end
      else
        .out += [$line]
        | .fence = ([$line | match("^ {0,3}(```+|~~~+)").captures[0].string] | first)
      end)
  | if .fence then .out += [.fence] else . end
  | .out | join("\n") | sub("\\s+$"; "");
map("### " + (.title | heading)
    + (if .number then " (#\(.number))" else "" end)
    + ((.body // "" | first_paragraph) as $p | if $p == "" then "" else "\n\n" + $p end))
| join("\n\n")
'

write() {
  local from=$1 to=$2 commits sha pulls entries=''
  commits=$(git rev-list --reverse --topo-order --no-merges "$from..$to") || die "no range $from..$to"
  [ -n "$commits" ] || die "no commits in $from..$to"
  for sha in $commits; do
    pulls=$(gh api "repos/$repo/commits/$sha/pulls")
    pulls=$(jq 'map(select(.merged_at != null) | {number, title, body})' <<<"$pulls")
    if [ "$(jq length <<<"$pulls")" = 0 ]; then
      pulls=$(jq -n --arg t "$(git log -1 --format=%s "$sha")" '[{number: null, title: $t, body: ""}]')
    fi
    entries+=$pulls$'\n'
  done
  # On stdin, never as an argument: a few long bodies pass the length one argument may have.
  jq -s 'reduce add[] as $p ([]; if $p.number and any(.[]; .number == $p.number) then . else . + [$p] end)' \
    <<<"$entries" | jq -r "$sections"
}

check() {
  local body
  body=$(gh release view "$1" --repo "$repo" --json body --jq .body)
  [ -n "$(tr -d '[:space:]' <<<"$body")" ] || die "$1 has an empty body"
}

case ${1:-} in
  write) write "${2:?usage: release-notes.sh write <from> <to>}" "${3:?usage: release-notes.sh write <from> <to>}" ;;
  check) check "${2:?usage: release-notes.sh check <tag>}" ;;
  *) die "usage: release-notes.sh write <from> <to> | check <tag>" ;;
esac
