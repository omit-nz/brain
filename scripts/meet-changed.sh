#!/bin/sh
# meet-changed.sh <base>: prints false when nothing the meet job reads differs from <base>, so the job
# need not wait for a macOS 26 runner. Prints true otherwise, and when it cannot tell.
if git diff --quiet "$1" HEAD -- plugins/meet .github/workflows/ci.yml scripts/meet-changed.sh 2>/dev/null; then
  echo false
else
  echo true
fi
