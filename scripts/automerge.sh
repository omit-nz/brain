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
# release and an update are checked against and the code that checks them and embeds the hooks,
# what decides which checks, tests and toolchain run, what the secret scan reads, and build scripts,
# which run at every build. Dependencies are not held: ci builds every pull request's anyway.
# Matched in any case, as macOS and Windows read them, and a folder by its name alone, so a link in
# its place is held too.
held='^(\.github|\.githooks|plugin|pkg|mcpb|scripts|crates/brain/src/keys|\.config)(/|$)|^crates/(brain/src/(update|plugin)|brain-platform/src/codesign)\.rs$|^\.gitleaks|(^|/)(\.cargo(/|$)|\.gitattributes$|build\.rs$|rust-toolchain(\.toml)?$)'

# A name outside these may be quoted or cut by whatever reads it, so it is never trusted.
plain='^[A-Za-z0-9._/-]+$'

die() { echo "automerge.sh: $*" >&2; exit 1; }

decide() {
  local author=$1 draft=$2 paths odd hit
  paths=$(cat)
  odd=$(grep -vE "$plain" <<<"$paths" || true)
  hit=$(grep -iE "$held" <<<"$paths" || true)
  [ "$author" = "$owner" ] || { echo "hold: opened by $author"; return; }
  [ "$draft" = false ] || { echo "hold: a draft"; return; }
  [ -n "$paths" ] || { echo "hold: no files"; return; }
  [ -z "$odd" ] || { echo "hold: an unusual file name"; return; }
  [ -z "$hit" ] || { echo "hold: touches $(head -1 <<<"$hit")"; return; }
  echo merge
}

# land <pr> <sha>: merges <pr> at <sha> if it may merge; fails when it does not.
land() {
  local pr=$1 sha=$2 view author draft base state status count head labelled labelled_at pushed compare files verdict tries=0
  # GitHub works out whether a pull request can merge after its checks finish, not with them.
  while :; do
    view=$(gh pr view "$pr" --json author,isDraft,baseRefName,state,mergeStateStatus,changedFiles,headRefOid,labels \
      --jq '[.author.login, .isDraft, .baseRefName, .state, .mergeStateStatus, .changedFiles, .headRefOid,
             (.labels | any(.name == "automerge"))] | @tsv') || die "#$pr could not be read"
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
  # The label says what it was reviewed against only if nothing changed that since: no push, reopen
  # or retarget after it. A push or a reopen starts a ci run for a pull request at the head (a rerun
  # keeps its run's time); a retarget or a force push must not follow the label either. All the
  # times are GitHub's. land runs as a condition, so a read that fails must stop the run itself.
  labelled_at=$(gh api --paginate "repos/{owner}/{repo}/issues/$pr/events" \
    --jq '.[] | select(.label.name == "automerge" or .event == "base_ref_changed" or .event == "head_ref_force_pushed")
          | "\(.event) \(.created_at)"' | tail -1) || die "#$pr: its events could not be read"
  [ "${labelled_at%% *}" = labeled ] || labelled_at=
  labelled_at=${labelled_at#* }
  pushed=$(gh api "repos/{owner}/{repo}/actions/workflows/ci.yml/runs?head_sha=$sha&event=pull_request" \
    --jq '[.workflow_runs[].created_at] | max // ""') || die "#$pr: the ci runs of ${sha:0:7} could not be read"
  [[ -n "$pushed" && "$labelled_at" > "$pushed" ]] ||
    { echo "#$pr: hold: not labelled since its last push, reopen or retarget"; return 1; }
  # Read at the commit, not the pull request, so the files are those of the head judged. Each file
  # comes with the name it had before a rename, so a move out of a held path is held too.
  compare=$(gh api "repos/{owner}/{repo}/compare/heads/main...$sha" \
    --jq '(.behind_by | tostring), (.files[] | [.filename, (.previous_filename // "")] | @tsv)') ||
    die "#$pr: ${sha:0:7} could not be compared with main"
  [ "$(head -1 <<<"$compare")" = 0 ] || { echo "#$pr: hold: behind main"; return 1; }
  files=$(tail -n +2 <<<"$compare")
  [ "$(grep -c . <<<"$files")" = "$count" ] || { echo "#$pr: hold: not every file listed"; return 1; }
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
