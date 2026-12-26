#!/bin/sh
# queue-proved.sh <sha> <job>: prints true when the merge queue's own ci run of <sha> passed <job>, so a
# push of that commit to main need not test it again. Prints false otherwise, and when it cannot tell.
# Only the queue makes a merge_group run, on a branch only it writes, so no pull request can pose as one.
set -uf
SHA=${1-} JOB=${2-} GITHUB_REPOSITORY=${GITHUB_REPOSITORY-}
# Each character by name: what a range such as a-f holds depends on the locale.
case $SHA in *[!0123456789abcdef]*) SHA='' ;; esac
case $GITHUB_REPOSITORY in
  /* | */ | */*/* | ./* | ../* | */. | */..) GITHUB_REPOSITORY='' ;;
  *[!ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._/-]*) GITHUB_REPOSITORY='' ;;
  */*) ;;
  *) GITHUB_REPOSITORY='' ;;
esac
if [ "${#SHA}" != 40 ] || [ -z "$JOB" ] || [ -z "$GITHUB_REPOSITORY" ]; then
  echo false
  exit 0
fi
# The filters read these from the environment, so no value is ever read as part of a filter.
export SHA JOB GITHUB_REPOSITORY
repo=repos/$GITHUB_REPOSITORY

# A list that goes on past its first page is not read in part: "cut" is no run's id.
# shellcheck disable=SC2016  # $ENV is the filter's
runs=$(gh api "$repo/actions/workflows/ci.yml/runs?event=merge_group&head_sha=$SHA&per_page=100" \
  -q 'if .total_count != (.workflow_runs | length) then "cut" else .workflow_runs[]
    | select(.event == "merge_group" and .head_sha == $ENV.SHA
    and .path == ".github/workflows/ci.yml" and .head_repository.full_name == $ENV.GITHUB_REPOSITORY
    and ((.head_branch // "") | startswith("gh-readonly-queue/main/"))) | .id end') || runs=''
answer=false
for run in $runs; do
  case $run in *[!0123456789]*) answer=false; break ;; esac
  # Every attempt of the job counts, so a failure that a rerun turned green is no proof. An attempt that
  # GitHub never gave a runner tested nothing: it is left out, and a rerun after it still proves the commit.
  # Such an attempt has no runner's name and an empty list of steps. One with either counts.
  # shellcheck disable=SC2016
  said=$(gh api "$repo/actions/runs/$run/jobs?filter=all&per_page=100" \
    -q '.total_count == (.jobs | length) and ([.jobs[] | select(.name == $ENV.JOB)
      | select(((.conclusion == "cancelled" or .conclusion == "failure") and (.runner_name // "") == ""
        and .steps == []) | not)
      | .conclusion] | length > 0 and all(. == "success"))') || said=''
  [ "$said" = true ] || { answer=false; break; }
  answer=true
done
echo "$answer"
