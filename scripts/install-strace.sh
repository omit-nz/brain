#!/bin/sh
# Installs strace with apt, for the check of the daemon's loop (crates/brain/tests/it/loop_work.rs).
# A package mirror fails now and then, and one failure would put a pull request out of the merge
# queue, so it is tried five times.
set -eu

command -v strace && exit 0
for try in 1 2 3 4 5; do
  if sudo apt-get update -qq && sudo apt-get install -y -qq strace; then
    exit 0
  fi
  echo "install-strace.sh: try $try failed" >&2
  [ "$try" = 5 ] || sleep $((try * 5))
done
exit 1
