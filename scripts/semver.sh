#!/usr/bin/env bash
# Checks a version against the commits it releases.
#
#   semver.sh release <version>    <version> is the one bump that the commits since the last
#                                  release tag ask for. Prints a "Breaking:" line for each
#                                  breaking commit, for the release notes.
#   semver.sh previous             prints the release tag before the one on HEAD.
#   semver.sh pr <title> <base>    the title and every commit since <base> read "type: summary",
#                                  and the title, which a squash leaves as the only subject,
#                                  asks for no smaller a bump than the commits do.
#
# From 1.0 a breaking change bumps the major, a feature the minor and anything else the patch.
# Before 1.0 a breaking change bumps the minor, as a feature does. A change is breaking when
# its subject has "!" before the colon or its body has a "BREAKING CHANGE:" line. A subject
# with no known type counts as a feature, so it can never hide one under a patch.
#
# Needs the whole history and its tags.
set -euo pipefail

quiet_types='fix|test|refactor|docs|style|perf|chore|ci|build|revert|spec|plan'
scope='(\([^)]*\))?'

die() { echo "semver.sh: $*" >&2; exit 1; }

typed() { grep -qE "^(feat|$quiet_types)$scope!?: [^ ]|^Revert \"" <<<"$1"; }

# level <subject> <body>: 2 breaking, 1 feature, 0 anything else.
level() {
  if grep -qE "^[a-z]+$scope!:" <<<"$1" || grep -qE '^BREAKING[ -]CHANGE: ' <<<"$2"; then
    echo 2
  elif grep -qE "^($quiet_types)$scope: |^Revert \"" <<<"$1"; then
    echo 0
  else
    echo 1
  fi
}

# The highest level among the commits in <range>.
highest() {
  local commits sha top=0 l
  commits=$(git rev-list --no-merges "$1")
  for sha in $commits; do
    l=$(level "$(git log -1 --format=%s "$sha")" "$(git log -1 --format=%b "$sha")")
    if [ "$l" -gt "$top" ]; then top=$l; fi
  done
  echo "$top"
}

previous() {
  local here
  # The tag being released sits on HEAD, so it is not an earlier release.
  here=$(git tag --points-at HEAD)
  git tag --list 'v*' --sort=-v:refname |
    grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' |
    grep -vxF -e "${here:-none}" | head -n1 || die "no earlier release tag; fetch the whole history and its tags"
}

release() {
  local version=$1 previous major minor patch bump want sha subject body
  previous=$(previous)

  IFS=. read -r major minor patch <<<"${previous#v}"
  bump=$(highest "$previous..HEAD")
  if [ "$major" = 0 ] && [ "$bump" = 2 ]; then bump=1; fi
  case $bump in
    2) want="$((major + 1)).0.0" ;;
    1) want="$major.$((minor + 1)).0" ;;
    0) want="$major.$minor.$((patch + 1))" ;;
  esac
  if [ "$version" != "$want" ]; then
    git log --no-merges --format='  %h %s' "$previous..HEAD" >&2
    die "refusing $version: the commits since $previous make this $want"
  fi

  for sha in $(git rev-list --no-merges --reverse "$previous..HEAD"); do
    subject=$(git log -1 --format=%s "$sha")
    body=$(git log -1 --format=%b "$sha")
    [ "$(level "$subject" "$body")" = 2 ] || continue
    grep -E '^BREAKING[ -]CHANGE: ' <<<"$body" | sed -E 's/^BREAKING[ -]CHANGE: /Breaking: /' ||
      echo "Breaking: $subject"
  done
}

pr() {
  local title=$1 base=$2 failed=0 subject subjects
  subjects=$(git log --no-merges --format=%s "$base..HEAD")
  while IFS= read -r subject; do
    if ! typed "$subject"; then
      echo "semver.sh: no type: '$subject'" >&2
      failed=1
    fi
  done <<<"$title${subjects:+$'\n'$subjects}"
  [ "$failed" = 0 ] || die "write each as 'type: summary', type one of feat|$quiet_types"
  [ "$(level "$title" "")" -ge "$(highest "$base..HEAD")" ] ||
    die "the title '$title' asks for a smaller bump than its commits"
}

case ${1:-} in
  release) release "${2:?usage: semver.sh release <version>}" ;;
  previous) previous ;;
  pr) pr "${2:?usage: semver.sh pr <title> <base>}" "${3:?usage: semver.sh pr <title> <base>}" ;;
  *) die "usage: semver.sh release <version> | previous | pr <title> <base>" ;;
esac
