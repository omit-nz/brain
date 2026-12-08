#!/usr/bin/env bash
# Merges an open pull request labelled automerge once ci has passed on its head, when it is
# Robin's, ready, into main, up to date with main, and touches none of the code that builds,
# installs, signs or gates brain. It merges at that head or not at all: nothing is left armed for a
# later push to ride on.
#
#   automerge.sh decide <author> <draft>   reads the changed paths on stdin; prints "merge" or
#                                          "hold: <why>".
#   automerge.sh sweep                     merges the first labelled pull request that may merge,
#                                          and says so on it. Needs gh, with GH_REPO and GH_TOKEN.
set -euo pipefail

owner=robinslange

# Paths a person reads before they reach main: workflows, git and plugin hooks, the installer,
# the package and bundle, the scripts the release workflow runs with its secrets, the keys a
# release and an update are checked against, what decides which checks, tests and toolchain run,
# and what the secret scan lets through.
held='^(\.github/|\.githooks/|plugin/|pkg/|mcpb/|scripts/|crates/brain/src/keys/|\.config/|\.gitleaks|rust-toolchain(\.toml)?$)'

# A name outside these may be quoted or cut by whatever reads it, so it is never trusted.
plain='^[A-Za-z0-9._/-]+$'

die() { echo "automerge.sh: $*" >&2; exit 1; }

decide() {
  local author=$1 draft=$2 paths odd hit
  paths=$(cat)
  odd=$(grep -vE "$plain" <<<"$paths" || true)
  hit=$(grep -E "$held" <<<"$paths" || true)
  [ "$author" = "$owner" ] || { echo "hold: opened by $author"; return; }
  [ "$draft" = false ] || { echo "hold: a draft"; return; }
  [ -n "$paths" ] || { echo "hold: no files"; return; }
  [ -z "$odd" ] || { echo "hold: an unusual file name"; return; }
  [ -z "$hit" ] || { echo "hold: touches $(head -1 <<<"$hit")"; return; }
  echo merge
}

# land <pr> <sha>: merges <pr> at <sha> if it may merge; fails when it does not.
land() {
  local pr=$1 sha=$2 view author draft base state status count head labelled files verdict tries=0
  # GitHub works out whether a pull request can merge after its checks finish, not with them.
  while :; do
    view=$(gh pr view "$pr" --json author,isDraft,baseRefName,state,mergeStateStatus,changedFiles,headRefOid,labels \
      --jq '[.author.login, .isDraft, .baseRefName, .state, .mergeStateStatus, .changedFiles, .headRefOid,
             (.labels | any(.name == "automerge"))] | @tsv')
    IFS=$'\t' read -r author draft base state status count head labelled <<<"$view"
    [ "$status" = UNKNOWN ] || break
    [ $((tries += 1)) -lt 6 ] || break
    sleep "${AUTOMERGE_WAIT:-10}"
  done
  [ "$state" = OPEN ] || { echo "#$pr is $state"; return 1; }
  # The list comes from search, which can lag a label taken off or a push.
  [ "$labelled" = true ] || { echo "#$pr: hold: no longer labelled"; return 1; }
  [ "$head" = "$sha" ] || { echo "#$pr: hold: moved past ${sha:0:7}"; return 1; }
  [ "$base" = main ] || { echo "#$pr: hold: into $base"; return 1; }
  # Any other state waits: a check still running, or one that failed.
  [ "$status" = CLEAN ] || { echo "#$pr is $status"; return 1; }
  [ "$(gh api "repos/{owner}/{repo}/compare/main...$sha" --jq .behind_by)" = 0 ] ||
    { echo "#$pr: hold: behind main"; return 1; }
  # Each file with the name it had before a rename, so a move out of a held path is held too.
  files=$(gh api --paginate "repos/{owner}/{repo}/pulls/$pr/files" \
    --jq '.[] | [.filename, (.previous_filename // "")] | @tsv')
  [ "$(grep -c . <<<"$files")" = "$count" ] || { echo "#$pr: hold: not every file listed"; return 1; }
  # The files are read at whatever the head is now; they count only if it is still the one judged.
  [ "$(gh pr view "$pr" --json headRefOid --jq .headRefOid)" = "$sha" ] ||
    { echo "#$pr: hold: moved past ${sha:0:7}"; return 1; }
  verdict=$(tr '\t' '\n' <<<"$files" | decide "$author" "$draft")
  echo "#$pr: $verdict"
  [ "$verdict" = merge ] || return 1
  # Called as a condition, so a failure here would not stop the script: say it and move on.
  gh pr merge "$pr" --merge --match-head-commit "$sha" || { echo "#$pr: the merge was refused"; return 1; }
  gh pr comment "$pr" --body "Merged by automerge at ${sha:0:7}: labelled, ci passed on it, it was up to date with main, and it touches no workflow, hook, installer, key or release script." ||
    die "#$pr merged, but saying so on it failed"
}

# Only what its author has said is ready to land carries the label: a spec or a feature still
# awaiting its review or a ruling stays open however green it is. After one merge the rest are
# behind main, so one is enough.
sweep() {
  local list pr sha
  list=$(gh pr list --state open --label automerge --limit 100 --json number,headRefOid \
    --jq '.[] | [.number, .headRefOid] | @tsv')
  while IFS=$'\t' read -r pr sha; do
    [ -z "$pr" ] || ! land "$pr" "$sha" || return 0
  done <<<"$list"
}

case ${1:-} in
  decide) [ $# = 3 ] || die "usage: decide <author> <draft>"; decide "$2" "$3" ;;
  sweep) [ $# = 1 ] || die "usage: sweep"; sweep ;;
  *) die "usage: automerge.sh decide|sweep" ;;
esac
