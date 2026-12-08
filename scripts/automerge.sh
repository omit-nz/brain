#!/usr/bin/env bash
# Arms GitHub auto-merge on a pull request whose CI has passed, when it is Robin's, ready, and
# touches none of the code that builds, installs, signs or gates brain. The main ruleset's
# required checks still decide when it merges.
#
#   automerge.sh decide <author> <draft>   reads the changed paths on stdin; prints "arm" or
#                                          "hold: <why>".
#   automerge.sh arm <pr> <sha>            arms <pr> if <sha> is still its head and decide says
#                                          arm, and says so on the PR. Needs gh and GH_TOKEN.
set -euo pipefail

owner=robinslange

# Paths a person reads before they reach main: workflows, git and plugin hooks, the installer,
# the package and bundle, and the scripts the release workflow runs with its secrets.
held='^(\.github/|\.githooks/|plugin/|pkg/|mcpb/|scripts/)'

die() { echo "automerge.sh: $*" >&2; exit 1; }

decide() {
  local author=$1 draft=$2 paths
  paths=$(grep -E "$held" || true)
  [ "$author" = "$owner" ] || { echo "hold: opened by $author"; return; }
  [ "$draft" = false ] || { echo "hold: a draft"; return; }
  [ -z "$paths" ] || { echo "hold: touches $(head -1 <<<"$paths")"; return; }
  echo arm
}

arm() {
  local pr=$1 sha=$2 view verdict
  view=$(gh pr view "$pr" --json author,isDraft,headRefOid,autoMergeRequest,state \
    --jq '[.author.login, .isDraft, .headRefOid, (.autoMergeRequest != null), .state] | @tsv')
  IFS=$'\t' read -r author draft head armed state <<<"$view"
  [ "$state" = OPEN ] || { echo "#$pr is $state"; return; }
  [ "$head" = "$sha" ] || { echo "#$pr moved past $sha; its own run decides"; return; }
  [ "$armed" = false ] || { echo "#$pr is already armed"; return; }
  verdict=$(gh pr diff "$pr" --name-only | decide "$author" "$draft")
  echo "#$pr: $verdict"
  [ "$verdict" = arm ] || return 0
  gh pr merge "$pr" --auto --merge
  gh pr comment "$pr" --body "Auto-merge armed at ${sha:0:7}: CI passed, and this touches no workflow, hook, installer or release script. It merges once the required checks pass on main's rules. Turn it off with \`gh pr merge --disable-auto $pr\`."
}

case ${1:-} in
  decide) [ $# = 3 ] || die "usage: decide <author> <draft>"; decide "$2" "$3" ;;
  arm) [ $# = 3 ] || die "usage: arm <pr> <sha>"; arm "$2" "$3" ;;
  *) die "usage: automerge.sh decide|arm ..." ;;
esac
