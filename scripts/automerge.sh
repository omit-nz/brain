#!/usr/bin/env bash
# Merges a pull request the moment ci has passed on its head, when it is Robin's, ready, into
# main, up to date with main, and touches none of the code that builds, installs, signs or gates
# brain. It merges then or not at all: nothing is left armed for a later push to ride on.
#
#   automerge.sh decide <author> <draft>   reads the changed paths on stdin; prints "merge" or
#                                          "hold: <why>".
#   automerge.sh merge <sha>               merges the open pull request whose head is <sha> if
#                                          decide says merge, and says so on it. Needs gh, with
#                                          GH_REPO and GH_TOKEN.
set -euo pipefail

owner=robinslange

# Paths a person reads before they reach main: workflows, git and plugin hooks, the installer,
# the package and bundle, the scripts the release workflow runs with its secrets, the keys a
# release and an update are checked against, and what decides which checks and tests run.
held='^(\.github/|\.githooks/|plugin/|pkg/|mcpb/|scripts/|crates/brain/src/keys/|\.config/|\.gitleaksignore$)'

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

merge() {
  local sha=$1 pr view author draft base state status count files verdict tries=0
  pr=$(gh api "repos/{owner}/{repo}/commits/$sha/pulls" \
    --jq "[.[] | select(.state == \"open\" and .head.sha == \"$sha\")] | if length == 1 then .[0].number else empty end")
  [ -n "$pr" ] || { echo "no one open pull request at $sha"; return; }
  # GitHub works out whether a pull request can merge after its checks finish, not with them.
  while :; do
    view=$(gh pr view "$pr" --json author,isDraft,baseRefName,state,mergeStateStatus,changedFiles \
      --jq '[.author.login, .isDraft, .baseRefName, .state, .mergeStateStatus, .changedFiles] | @tsv')
    IFS=$'\t' read -r author draft base state status count <<<"$view"
    [ "$status" = UNKNOWN ] && [ $((tries += 1)) -lt 6 ] || break
    sleep "${AUTOMERGE_WAIT:-10}"
  done
  [ "$state" = OPEN ] || { echo "#$pr is $state"; return; }
  [ "$base" = main ] || { echo "#$pr: hold: into $base"; return; }
  # Any other state waits: on a check still running, the run that finishes last decides.
  [ "$status" = CLEAN ] || { echo "#$pr is $status"; return; }
  [ "$(gh api "repos/{owner}/{repo}/compare/main...$sha" --jq .behind_by)" = 0 ] ||
    { echo "#$pr: hold: behind main"; return; }
  # Each file with the name it had before a rename, so a move out of a held path is held too.
  files=$(gh api --paginate "repos/{owner}/{repo}/pulls/$pr/files" \
    --jq '.[] | [.filename, (.previous_filename // "")] | @tsv')
  [ "$(grep -c . <<<"$files")" = "$count" ] || { echo "#$pr: hold: not every file listed"; return; }
  verdict=$(tr '\t' '\n' <<<"$files" | { grep . || true; } | decide "$author" "$draft")
  echo "#$pr: $verdict"
  [ "$verdict" = merge ] || return 0
  gh pr merge "$pr" --merge --match-head-commit "$sha"
  gh pr comment "$pr" --body "Merged by automerge at ${sha:0:7}: ci passed on it, it was up to date with main, and it touches no workflow, hook, installer, key or release script."
}

case ${1:-} in
  decide) [ $# = 3 ] || die "usage: decide <author> <draft>"; decide "$2" "$3" ;;
  merge) [ $# = 2 ] || die "usage: merge <sha>"; merge "$2" ;;
  *) die "usage: automerge.sh decide|merge ..." ;;
esac
