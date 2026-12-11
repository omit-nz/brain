#!/usr/bin/env bash
# Writes a release's notes from the pull requests it holds, and refuses a release without notes.
#
#   release-notes.sh write <from> <to>  one section for each pull request merged in <from>..<to>,
#                                       oldest first: its title, and the first paragraph under
#                                       "What and why" (or of its body), with what that paragraph
#                                       leads into. A cherry-pick takes the pull request of the
#                                       squash commit it copies, when only one fits. A commit no
#                                       pull request merged is listed by its subject.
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

# merged <sha>: the merged pull requests that hold the commit. A lookup that fails is asked
# twice more: a release makes one for every commit, and GitHub drops a reply now and then. An
# empty reply is a failed one, or the commit would leave the notes unsaid.
merged() {
  local pulls try
  for try in 1 2 3; do
    if pulls=$(gh api "repos/$repo/commits/$1/pulls") && jq -e 'type == "array"' >/dev/null <<<"$pulls"; then
      jq 'map(select(.merged_at != null) | {number, title, body})' <<<"$pulls"
      return
    fi
    [ "$try" = 3 ] || sleep "$try"
  done
  return 1
}

# picked <commit> <subject>: for a cherry-pick, which GitHub links to no pull request, the one that made
# the squash commit it copies: the same subject with that pull request's number after it, the
# copy's own number when it has one. A copy never descends from what it copies. None when more
# than one fits, since the subject cannot say which.
picked() {
  local copy=$1 stem=$2 own='' numbered='^(.*) \(#([0-9]+)\)$' log sha subject number pulls found=''
  if [[ $stem =~ $numbered ]]; then stem=${BASH_REMATCH[1]} own=${BASH_REMATCH[2]}; fi
  # Only what was fetched or tagged: gh refuses a commit GitHub does not hold.
  log=$(git log --remotes --tags -F --grep="$stem (#" --format='%H %s') || return
  while read -r sha subject; do
    [[ $subject =~ $numbered && ${BASH_REMATCH[1]} == "$stem" ]] || continue
    number=${BASH_REMATCH[2]}
    [ "${own:-$number}" = "$number" ] || continue
    ! git merge-base --is-ancestor "$sha" "$copy" || continue
    pulls=$(merged "$sha") || return
    found+=$(jq --argjson n "$number" 'map(select(.number == $n))' <<<"$pulls")$'\n'
  done <<<"$log"
  jq -s '(add // []) | unique_by(.number) | if length == 1 then . else [] end' <<<"$found"
}

write() {
  local from=$1 to=$2 commits sha subject pulls entries=''
  commits=$(git rev-list --reverse --topo-order --no-merges "$from..$to") || die "no range $from..$to"
  [ -n "$commits" ] || die "no commits in $from..$to"
  for sha in $commits; do
    pulls=$(merged "$sha")
    if [ "$pulls" = '[]' ]; then
      subject=$(git log -1 --format=%s "$sha")
      pulls=$(picked "$sha" "$subject")
      [ "$pulls" != '[]' ] || pulls=$(jq -n --arg t "$subject" '[{number: null, title: $t, body: ""}]')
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
