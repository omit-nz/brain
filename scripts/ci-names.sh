#!/bin/sh
# ci_name <job> [skipped]: the name GitHub reports a job of ci.yml under, for the stand-ins of the script
# tests to source, so that none writes one by hand. GitHub adds a matrix job's value to its name, even to
# a name written out: mac-first (macos-15). A job skipped by its condition never opened its matrix and
# keeps the bare name. One with a name or a matrix this cannot read is refused.
ci_name() {
  awk -v job="  $1:" -v base="$1" -v how="${2:-}" '
    {sub(/(^| +)#.*/, "")}
    /^ ? ?[^ ]/ {on = $0 == job; if (on) found = 1; matrix = 0; next}
    !on {next}
    /^    name: / {base = substr($0, 11)}
    /^ ? ? ? ? ? ?[^ ]/ {matrix = $0 == "      matrix:"; if (matrix) wide = 1; next}
    matrix && /^        [^ ]/ {keys++; value = /^        [a-z]+: \[[^],]+\]$/ ? $0 : ""}
    END {
      gsub(/^.*\[|\]$/, "", value)
      if (!found || base ~ /\$\{\{/ || (wide && (keys != 1 || value == ""))) {
        print "ci.yml has no job this can name: " job >"/dev/stderr"
        exit 1
      }
      print base (wide && how != "skipped" ? " (" value ")" : "")
    }' "${CI_YML:-$(dirname "$0")/../.github/workflows/ci.yml}"
}
