#!/bin/sh
# changed.sh <base> meet|pkg: prints false when nothing that job reads differs from <base>, so it need
# not wait for a macOS runner. Prints true otherwise, and when it cannot tell. A change to brain's own
# code is not in pkg's list: the queue's run, which always builds it, is where that shows.
base=$1
case $2 in
  meet) set -- plugins/meet ;;
  pkg)
    set -- pkg scripts/build-pkg.sh scripts/sign-macos.sh scripts/sign-macos.test.sh crates/brain/src/keys/team_id \
      scripts/pack-release.sh scripts/fetch-ort.sh scripts/check-notices.py NOTICE LICENSE THIRD-PARTY-CRATES.txt \
      Cargo.lock ':(glob)**/Cargo.toml' rust-toolchain.toml rust-toolchain .cargo .gitattributes
    ;;
  *)
    echo true
    exit 0
    ;;
esac
if git diff --quiet "$base" HEAD -- "$@" .github/workflows/ci.yml scripts/changed.sh 2>/dev/null; then
  echo false
else
  echo true
fi
