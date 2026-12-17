#!/bin/sh
# changed.sh <base> <path>...: prints false when none of the paths differs from <base>, so a job that
# reads only those need not wait for a macOS runner. Prints true otherwise, and when it cannot tell.
base=$1
shift
if git diff --quiet "$base" HEAD -- "$@" 2>/dev/null; then
  echo false
else
  echo true
fi
