#!/usr/bin/env bash
# Tests for automerge.sh, with gh stood in for by a script that answers only the calls it expects,
# in GitHub's JSON for the pull request or commit each names, applies --jq to it as gh does, and
# logs what it was asked.
#
# Usage: automerge.test.sh
set -euo pipefail

automerge=$(cd "$(dirname "$0")" && pwd)/automerge.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

mkdir "$work/bin"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
asked="$*"
echo "$asked" >>"$GH/log"
filter=.
while [ $# -gt 0 ]; do
  [ "$1" = --jq ] && filter=$2
  shift
done
case "$asked" in
  "pr list --state open --label automerge --limit 100 --json number,headRefOid --jq "*) [ ! -f "$GH/listfail" ] || exit 1; answer=list ;;
  "pr view "[0-9]*" --json author,isDraft,baseRefName,state,mergeStateStatus,changedFiles,headRefOid,labels --jq "*)
    [ ! -f "$GH/viewfail" ] || exit 1
    pr=${asked#pr view }
    pr=${pr%% *}
    n=$(($(cat "$GH/views.$pr" 2>/dev/null || echo 0) + 1))
    echo "$n" >"$GH/views.$pr"
    answer=view.$pr.$n
    [ -f "$GH/$answer" ] || answer=view.$pr
    ;;
  "api --paginate repos/{owner}/{repo}/issues/"*"/events --jq "*)
    pr=${asked#api --paginate repos/\{owner\}/\{repo\}/issues/}
    answer=events.${pr%%/*}
    # A later page that fails after the first was printed.
    [ ! -f "$GH/eventsfail" ] || { jq -r "$filter" "$GH/$answer"; exit 1; }
    ;;
  "api repos/{owner}/{repo}/actions/workflows/ci.yml/runs?head_sha="*"&event=pull_request --jq "*)
    sha=${asked#api repos/\{owner\}/\{repo\}/actions/workflows/ci.yml/runs?head_sha=}
    answer=runs.${sha%%&*}
    [ ! -f "$GH/runsfail" ] || exit 1
    ;;
  "api repos/{owner}/{repo}/compare/heads/main..."*" --jq "*)
    sha=${asked#api repos/\{owner\}/\{repo\}/compare/heads/main...}
    sha=${sha%% *}
    [ ! -f "$GH/comparefail" ] || exit 1
    # The commit's files are the pull request's that has it as its head.
    jq -s '.[0] + {files: .[1]}' "$GH/compare.$sha" "$GH/files.${sha#sha}" >"$GH/answer.$sha"
    answer=answer.$sha
    ;;
  "pr merge "*) [ ! -f "$GH/refuse" ] || exit 1; exit 0 ;;
  "pr comment "*) [ ! -f "$GH/commentfail" ] || exit 1; exit 0 ;;
  *) echo "gh stand-in: not expected: $asked" >&2; exit 1 ;;
esac
[ -f "$GH/$answer" ] || { echo "gh stand-in: nothing for $asked" >&2; exit 1; }
jq -r "$filter" "$GH/$answer"
EOF
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH" GH="$work" AUTOMERGE_WAIT=0

check() {
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1: wanted [$3], got [$2]" >&2
    failed=1
  fi
}

# fresh: no pull request labelled.
fresh() {
  rm -f "$work"/list "$work"/view.* "$work"/views.* "$work"/events.* "$work"/runs.* "$work"/answer.* "$work"/compare.* "$work"/files.* "$work"/refuse "$work"/listfail "$work"/commentfail "$work"/eventsfail "$work"/runsfail "$work"/comparefail "$work"/viewfail
  echo '[]' >"$work/list"
  : >"$work/log"
}

# pr <number> <author> <draft> <files...>: a pull request labelled automerge, open into main, up to
# date and ready to merge, at head sha<number>. A file "new<TAB>old" was renamed from old.
pr() {
  local n=$1 author=$2 draft=$3
  shift 3
  jq --argjson n "$n" '. + [{number: $n, headRefOid: "sha\($n)"}]' "$work/list" >"$work/l"
  mv "$work/l" "$work/list"
  echo '{"behind_by": 0}' >"$work/compare.sha$n"
  echo '{"workflow_runs": [{"created_at": "2026-12-08T01:00:00Z"}, {"created_at": "2026-12-08T01:30:00Z"}]}' >"$work/runs.sha$n"
  echo '[{"event": "labeled", "label": {"name": "automerge"}, "created_at": "2026-12-08T02:00:00Z"}]' >"$work/events.$n"
  printf '%s\n' "$@" |
    jq -R 'select(. != "") | split("\t") | {filename: .[0]} + (if .[1] then {previous_filename: .[1]} else {} end)' |
    jq -s . >"$work/files.$n"
  jq -n --arg a "$author" --argjson d "$draft" --argjson n "$n" --argjson c "$(jq length "$work/files.$n")" \
    '{author: {login: $a}, isDraft: $d, baseRefName: "main", state: "OPEN",
      mergeStateStatus: "CLEAN", changedFiles: $c,
      headRefOid: "sha\($n)", labels: [{name: "automerge"}]}' >"$work/view.$n"
}

# view <number> <field> <value>: what gh pr view says of that pull request, one field changed.
view() {
  jq --arg k "$2" --arg v "$3" '.[$k] = ($v | tonumber? // $v)' "$work/view.$1" >"$work/v"
  mv "$work/v" "$work/view.$1"
}

run() { "$automerge" sweep; }
merged() { grep -c "^pr merge $1 --merge --match-head-commit sha$1\$" "$work/log" || true; }
commented() { grep -c "^pr comment $1 " "$work/log" || true; }

fresh
pr 7 robinslange false README.md docs/rooms.md
run >/dev/null
check "a labelled docs pull request is merged at its head" "$(merged 7)" 1
check "and says so on it" "$(commented 7)" 1

fresh
pr 7 robinslange false crates/brain/src/cli.rs crates/brain/tests/it/hook.rs
run >/dev/null
check "a labelled code pull request is merged" "$(merged 7)" 1

fresh
run >/dev/null
check "with nothing labelled, nothing but the list is asked" "$(wc -l <"$work/log" | tr -d ' ')" 1

for path in .github/workflows/ci.yml .githooks/pre-commit plugin/hooks.json scripts/install.sh \
  scripts/sign-macos.sh pkg/scripts/postinstall mcpb/manifest.json crates/brain/src/keys/release.pub \
  crates/brain/src/keys/team_id .config/nextest.toml .gitleaksignore .gitleaks.toml rust-toolchain.toml rust-toolchain \
  crates/brain/src/update.rs crates/brain/src/plugin.rs crates/brain-platform/src/codesign.rs .gitattributes docs/.gitattributes \
  .cargo/config.toml crates/brain/.cargo/config.toml build.rs crates/brain-index/build.rs crates/brain/rust-toolchain.toml \
  scripts .cargo crates/brain/.cargo .CARGO/config.toml Rust-Toolchain Scripts/x.sh .GitHub/workflows/x.yml; do
  fresh
  pr 7 robinslange false docs/rooms.md "$path"
  out=$(run)
  check "a pull request touching $path is held" "$(merged 7)" 0
  check "and says why" "$out" "#7: hold: touches $path"
  check "and comments nothing" "$(commented 7)" 0
done

fresh
pr 7 robinslange false "$(printf 'docs/sign-macos.sh\tscripts/sign-macos.sh')"
check "a rename out of a held path is held" "$(run)" "#7: hold: touches scripts/sign-macos.sh"

for name in '".github/workflows/r\303\251lease.yml"' '.github/workflows/rélease.yml' \
  'scripts/a b/c.sh' 'docs/a"b.md' 'docs/a\b.md'; do
  fresh
  pr 7 robinslange false docs/rooms.md "$name"
  check "an unusual file name is held: $name" "$(run)" "#7: hold: an unusual file name"
done

# A tab or a newline in a name, which @tsv writes out as \t or \n.
for c in '\t' '\n'; do
  fresh
  pr 7 robinslange false docs/rooms.md
  jq -n --arg n "$(printf 'docs/a%bb.md' "$c")" '[{filename: $n}]' >"$work/files.7"
  check "a name holding $c is held" "$(run)" "#7: hold: an unusual file name"
done

fresh
pr 7 robinslange false docs/rooms.md docs/sessions.md
view 7 changedFiles 3
check "a list missing a file is held" "$(run)" "#7: hold: not every file listed"

fresh
pr 7 robinslange false
check "a pull request with no files is held" "$(run)" "#7: hold: no files"

fresh
pr 7 someone-else false docs/rooms.md
check "another author's pull request is held" "$(run)" "#7: hold: opened by someone-else"

fresh
pr 7 robinslange true docs/rooms.md
check "a draft is held" "$(run)" "#7: hold: a draft"

fresh
pr 7 robinslange false docs/rooms.md
view 7 baseRefName feat/x
check "a pull request into another branch is held" "$(run)" "#7: hold: into feat/x"

fresh
pr 7 robinslange false docs/rooms.md
echo '{"behind_by": 2}' >"$work/compare.sha7"
check "a pull request behind main is held" "$(run)" "#7: hold: behind main"

fresh
pr 7 robinslange false docs/rooms.md
view 7 mergeStateStatus BLOCKED
check "a pull request with a check running or failed waits" "$(run)" "#7 is BLOCKED"

fresh
pr 7 robinslange false docs/rooms.md
view 7 state MERGED
check "a merged pull request is left alone" "$(run)" "#7 is MERGED"

fresh
pr 7 robinslange false docs/rooms.md
touch "$work/refuse"
out=$(run)
check "a merge GitHub refuses, say for a head that moved, is said" "$out" "#7: merge
#7: the merge was refused"
check "and claims nothing on the pull request" "$(commented 7)" 0

# GitHub says UNKNOWN until it has worked out the merge; then the same run merges.
fresh
pr 7 robinslange false docs/rooms.md
cp "$work/view.7" "$work/view.7.2"
view 7 mergeStateStatus UNKNOWN
cp "$work/view.7" "$work/view.7.1"
run >/dev/null
check "a pull request GitHub has not yet worked out is merged once it has" "$(merged 7)" 1

fresh
pr 7 robinslange false docs/rooms.md
view 7 mergeStateStatus UNKNOWN
check "one GitHub never works out is left" "$(run)" "#7 is UNKNOWN"
check "after six looks" "$(cat "$work/views.7")" 6

# Each pull request is judged at its own head; the first that may merge does, and the rest wait
# for a later run, since they are now behind main.
fresh
pr 7 robinslange false .github/workflows/ci.yml
pr 8 robinslange false docs/rooms.md
pr 9 robinslange false docs/sessions.md
run >/dev/null
check "a held pull request does not stop the next" "$(merged 8)" 1
check "and one merge is all a run makes" "$(merged 9)" 0
check "nor is the one after it asked about" "$(grep -c ' 9 \|sha9\|pulls/9/' "$work/log" || true)" 0

# Search can still list a pull request whose label was just taken off, or at its old head.
fresh
pr 7 robinslange false docs/rooms.md
jq '.labels = [{name: "spec"}]' "$work/view.7" >"$work/v" && mv "$work/v" "$work/view.7"
check "a pull request no longer labelled is held" "$(run)" "#7: hold: no longer labelled"

fresh
pr 7 robinslange false docs/rooms.md
view 7 headRefOid sha9
check "a pull request that has moved past its listed head is held" "$(run)" "#7: hold: moved past sha7"

# The label says the head was reviewed only if it came after the head: a push after it is held.
fresh
pr 7 robinslange false docs/rooms.md
echo '{"workflow_runs": [{"created_at": "2026-12-08T03:00:00Z"}]}' >"$work/runs.sha7"
check "a pull request pushed after it was labelled is held" "$(run)" "#7: hold: not labelled since its last push, reopen or retarget"
check "and is not merged" "$(merged 7)" 0

# GitHub's times are to the second: a push in the label's second may have come after it.
fresh
pr 7 robinslange false docs/rooms.md
echo '{"workflow_runs": [{"created_at": "2026-12-08T02:00:00Z"}]}' >"$work/runs.sha7"
check "a pull request pushed in its label's second is held" "$(run)" "#7: hold: not labelled since its last push, reopen or retarget"

# Labelled, unlabelled, pushed, labelled again: the last label counts, not the first.
fresh
pr 7 robinslange false docs/rooms.md
echo '{"workflow_runs": [{"created_at": "2026-12-08T03:00:00Z"}]}' >"$work/runs.sha7"
jq '. + [{event: "unlabeled", label: {name: "automerge"}, created_at: "2026-12-08T02:30:00Z"},
         {event: "labeled", label: {name: "spec"}, created_at: "2026-12-08T04:00:00Z"},
         {event: "labeled", label: {name: "automerge"}, created_at: "2026-12-08T05:00:00Z"}]' \
  "$work/events.7" >"$work/e" && mv "$work/e" "$work/events.7"
run >/dev/null
check "one labelled again after its last push is merged" "$(merged 7)" 1

# Pushed, pushed off, labelled, pushed back: the latest time the head reached a pull request counts.
fresh
pr 7 robinslange false docs/rooms.md
echo '{"workflow_runs": [{"created_at": "2026-12-08T03:00:00Z"}, {"created_at": "2026-12-08T01:00:00Z"}]}' >"$work/runs.sha7"
check "a head pushed back after the label is held" "$(run)" "#7: hold: not labelled since its last push, reopen or retarget"

# Only the automerge label's own labelling counts.
fresh
pr 7 robinslange false docs/rooms.md
echo '{"workflow_runs": [{"created_at": "2026-12-08T03:00:00Z"}]}' >"$work/runs.sha7"
jq '. + [{event: "labeled", label: {name: "docs"}, created_at: "2026-12-08T04:00:00Z"}]' \
  "$work/events.7" >"$work/e" && mv "$work/e" "$work/events.7"
check "another label after the push is no review" "$(run)" "#7: hold: not labelled since its last push, reopen or retarget"

fresh
pr 7 robinslange false docs/rooms.md
jq '. + [{event: "unlabeled", label: {name: "automerge"}, created_at: "2026-12-08T04:00:00Z"}]' \
  "$work/events.7" >"$work/e" && mv "$work/e" "$work/events.7"
check "nor is taking the label off while the view still lists it" "$(run)" "#7: hold: not labelled since its last push, reopen or retarget"

# A retarget starts no ci run, so its event after the label holds it: reviewed against a spec branch,
# then moved onto main, it would take that branch's commits with it.
fresh
pr 7 robinslange false docs/rooms.md
jq '. + [{event: "base_ref_changed", created_at: "2026-12-08T03:00:00Z"}]' \
  "$work/events.7" >"$work/e" && mv "$work/e" "$work/events.7"
check "a pull request retargeted after its label is held" "$(run)" "#7: hold: not labelled since its last push, reopen or retarget"

fresh
pr 7 robinslange false docs/rooms.md
jq '. + [{event: "head_ref_force_pushed", created_at: "2026-12-08T03:00:00Z"}]' \
  "$work/events.7" >"$work/e" && mv "$work/e" "$work/events.7"
check "a pull request force pushed after its label is held" "$(run)" "#7: hold: not labelled since its last push, reopen or retarget"

# land runs as a condition, so each read that fails must fail the run itself, not read as a hold.
for read in view events runs compare; do
  fresh
  pr 7 robinslange false docs/rooms.md
  # Read whole, these events would hold it; a failed read must not lose that.
  if [ "$read" = events ]; then
    jq '. + [{event: "base_ref_changed", created_at: "2026-12-08T03:00:00Z"}]' "$work/events.7" >"$work/e"
    mv "$work/e" "$work/events.7"
  fi
  touch "$work/${read}fail"
  check "a $read read that fails fails the run" "$(run >/dev/null 2>&1 && echo passed || echo failed)" failed
  check "and merges nothing" "$(merged 7)" 0
done

fresh
pr 7 robinslange false docs/rooms.md
jq '[{event: "base_ref_changed", created_at: "2026-12-08T00:30:00Z"}] + .' \
  "$work/events.7" >"$work/e" && mv "$work/e" "$work/events.7"
run >/dev/null
check "one labelled after its retarget is merged" "$(merged 7)" 1

fresh
pr 7 robinslange false docs/rooms.md
echo '{"workflow_runs": []}' >"$work/runs.sha7"
check "a head ci never ran on is held" "$(run)" "#7: hold: not labelled since its last push, reopen or retarget"

fresh
pr 7 robinslange-x false docs/rooms.md
check "an author whose name only starts like Robin's is held" "$(run)" "#7: hold: opened by robinslange-x"

fresh
pr 7 robinslange false docs/rooms.md
touch "$work/listfail"
check "a list that fails fails the run" "$(run >/dev/null 2>&1 && echo passed || echo failed)" failed

fresh
pr 7 robinslange false docs/rooms.md
pr 8 robinslange false docs/sessions.md
touch "$work/commentfail"
check "a merge it cannot say so on fails the run" "$(run >/dev/null 2>&1 && echo passed || echo failed)" failed
check "and stops there" "$(merged 8)" 0

# Five times UNKNOWN is waited out; the sixth is not.
fresh
pr 7 robinslange false docs/rooms.md
cp "$work/view.7" "$work/view.7.6"
view 7 mergeStateStatus UNKNOWN
for n in 1 2 3 4 5; do cp "$work/view.7" "$work/view.7.$n"; done
cp "$work/view.7.6" "$work/view.7"
run >/dev/null
check "a merge GitHub works out on the sixth look is merged" "$(merged 7)" 1

# A path that only looks like a held one is not held.
for path in docs/scripts/x.md plugins/meet/Sources/x.swift .configure/x scriptsx crates/brain/src/rebuild.rs \
  crates/brain/src/update.rs.md docs/x.cargo/y .cargox/config.toml \
  docs/my-rust-toolchain.toml docs/rust-toolchain-notes.md docs/x.gitattributes docs/.gitattributes.md docs/build.rs.md \
  docs/.gitleaks.md docs/crates/brain/src/update.rs xgithub/x xgithooks/x xconfig/x crates/brain/src/update_rs \
  xgitleaks xcargo/x docs/xgitattributes docs/build_rs docs/rust-toolchain_toml \
  docs/crates/brain-platform/src/codesign.rs crates/brain-platform/src/codesign_rs \
  crates/brain-platform/src/process.rs crates/brain-platform/src/codesign2.rs crates/brain-platform-x/src/codesign.rs; do
  check "a look-alike path $path is merged" "$(printf '%s\n' "$path" | "$automerge" decide robinslange false)" merge
done

exit $failed
