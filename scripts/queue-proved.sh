#!/bin/sh
# queue-proved.sh <sha> <job>: prints true when the merge queue's own ci run of <sha> passed <job>, so a
# push of that commit to main need not test it again. Prints false otherwise, and when it cannot tell.
# Only the queue makes a merge_group run, on a branch only it writes, so no pull request can pose as one.
set -uf
SHA=${1-} JOB=${2-} GITHUB_REPOSITORY=${GITHUB_REPOSITORY-}
case $SHA in *[!0-9a-f]*) SHA='' ;; esac
if [ "${#SHA}" != 40 ] || [ -z "$JOB" ] || [ -z "$GITHUB_REPOSITORY" ]; then
  echo false
  exit 0
fi
# The filters read these from the environment, so no value is ever read as part of a filter.
export SHA JOB GITHUB_REPOSITORY
repo=repos/$GITHUB_REPOSITORY

# shellcheck disable=SC2016  # $ENV is the filter's
runs=$(gh api "$repo/actions/workflows/ci.yml/runs?event=merge_group&head_sha=$SHA&per_page=100" \
  -q '.workflow_runs[] | select(.event == "merge_group" and .head_sha == $ENV.SHA
    and .path == ".github/workflows/ci.yml" and .head_repository.full_name == $ENV.GITHUB_REPOSITORY
    and ((.head_branch // "") | startswith("gh-readonly-queue/main/"))) | .id') || runs=''
answer=false
for run in $runs; do
  # shellcheck disable=SC2016
  said=$(gh api "$repo/actions/runs/$run/jobs?per_page=100" \
    -q '.jobs[] | select(.name == $ENV.JOB) | .conclusion') || said=''
  [ "$said" = success ] || { answer=false; break; }
  answer=true
done
echo "$answer"
