#!/bin/sh
# queue-proved.sh <sha> <job>: prints true when the merge queue's own ci run of <sha> passed <job>, so a
# push of that commit to main need not test it again. Prints false otherwise, and when it cannot tell.
# Only the queue makes a merge_group run, on a branch only it writes, so no pull request can pose as one.
sha=$1 job=$2
repo=repos/$GITHUB_REPOSITORY

runs=$(gh api "$repo/actions/workflows/ci.yml/runs?event=merge_group&head_sha=$sha&per_page=100" \
  -q ".workflow_runs[] | select(.event == \"merge_group\" and .head_sha == \"$sha\"
    and .path == \".github/workflows/ci.yml\" and .head_repository.full_name == \"$GITHUB_REPOSITORY\"
    and (.head_branch | startswith(\"gh-readonly-queue/main/\"))) | .id") || runs=''
answer=false
for run in $runs; do
  said=$(gh api "$repo/actions/runs/$run/jobs?per_page=100" \
    -q ".jobs[] | select(.name == \"$job\") | .conclusion") || said=''
  [ "$said" = success ] || { answer=false; break; }
  answer=true
done
echo "$answer"
