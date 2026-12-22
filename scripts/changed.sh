#!/bin/sh
# changed.sh <base> meet|pkg: prints false when nothing that job reads differs from <base>, so it need
# not wait for a macOS runner. Prints true otherwise, and when it cannot tell. A change to brain's own
# code is not in pkg's list: the queue's run, which always builds it, is where that shows.
# changed.sh <base> test: prints the nextest filterset for the tests the change since <base> can reach,
# and all() when it cannot tell. A path this names nowhere is one it cannot tell, so a new kind of file
# runs everything until it is placed here. The queue's run asks nothing of it and runs every test.
base=$1

# What the change to one file reaches, beside the tests that always run.
reaches() {
  case $1 in
    # A manifest can change what any crate is built with.
    */Cargo.toml) echo 'all()' ;;
    crates/*/*)
      krate=${1#crates/}
      krate=${krate%%/*}
      case $krate in *[!a-z-]*) echo 'all()'; return ;; esac
      git cat-file -e "HEAD:crates/$krate/Cargo.toml" 2>/dev/null || { echo 'all()'; return; }
      echo "rdeps($krate)"
      # brain-index's tests read these crates' migrations and do not build on them.
      case $krate in brain-hours | brain-reflex) echo 'package(brain-index)' ;; esac
      ;;
    # Compiled into brain, or read by its tests.
    plugin/* | plugin-agy/* | mcpb/manifest.json) echo 'rdeps(brain)' ;;
    # The test job runs one, and the other decides this.
    scripts/changed.sh | scripts/fetch-ort.sh) echo 'all()' ;;
    # The scripts job tests these, and the test job reads the others that are Python.
    scripts/eval-search*.py | scripts/miss-e2e*.py | scripts/perf-bench*.py) ;;
    # Read by the tests that always run, or by none.
    docs/* | plugins/meet/* | pkg/* | scripts/*.sh | scripts/*.ps1 | .githooks/*) ;;
    */*) echo 'all()' ;;
    *.md | LICENSE | NOTICE) ;;
    *) echo 'all()' ;;
  esac
}

tests() {
  # Without --no-renames a moved file is named only where it went.
  files=$(git diff --name-only --no-renames "$base" HEAD 2>/dev/null) && [ -n "$files" ] || { echo 'all()'; return; }
  reached=$(printf '%s\n' "$files" | while IFS= read -r file; do reaches "$file"; done | sort -u)
  case $reached in *'all()'*) echo 'all()'; return ;; esac
  # The tests that read the tree beyond their own crate: the repo's rules, one scan of every crate's
  # source, and the check of the docs' commands against the real ones.
  printf '%s' 'package(brain-repo-rules)' \
    ' | (package(brain-index) & test(=floor_view::no_source_file_names_the_notes_table_outside_the_files_that_own_it))' \
    ' | (package(brain) & test(/^cli::tests::/))'
  [ -z "$reached" ] || printf '%s\n' "$reached" | while IFS= read -r part; do printf ' | %s' "$part"; done
  echo
}

case $2 in
  meet) set -- plugins/meet ;;
  pkg)
    set -- pkg scripts/build-pkg.sh scripts/sign-macos.sh scripts/sign-macos.test.sh crates/brain/src/keys/team_id \
      Cargo.lock ':(glob)**/Cargo.toml' rust-toolchain.toml rust-toolchain .cargo .gitattributes
    ;;
  test)
    tests
    exit 0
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
