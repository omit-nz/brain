#!/bin/sh
# changed.sh <base> meet: prints false when nothing that job reads differs from <base>, so it need
# not wait for a macOS runner. Prints true otherwise, and when it cannot tell.
base=$1
case $2 in
  meet) set -- plugins/meet ;;
  *)
    echo true
    exit 0
    ;;
esac
# A pull request passes HEAD^1, its base only on a merge commit.
if [ "$base" = 'HEAD^1' ] && ! git rev-parse -q --verify 'HEAD^2' >/dev/null; then
  echo true
  exit 0
fi
if git diff --quiet "$base" HEAD -- "$@" .github/workflows/ci.yml scripts/changed.sh 2>/dev/null; then
  echo false
else
  echo true
fi
