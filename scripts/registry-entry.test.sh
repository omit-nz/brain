#!/usr/bin/env bash
# Tests for registry-entry.sh, with real zip files and a stub gh that answers from files.
#
# Usage: registry-entry.test.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export GITHUB_REPOSITORY=example/repo FIXTURES=$work/fixtures
failed=0

mkdir -p "$work/bin"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
case "$1 $2" in
  "api repos/example/repo/releases/latest") cat "$FIXTURES/latest.json" ;;
  "api repos/example/repo/actions/workflows/release.yml/runs?branch=v1.2.3&event=push&per_page=1")
    cat "$FIXTURES/runs.json"
    ;;
  "api repos/example/repo/commits/tags/v1.2.3") echo c0ffee ;;
  "attestation verify")
    [[ "$3" == */brain-1.2.3.mcpb && "${*:4}" == "--repo example/repo --signer-workflow example/repo/.github/workflows/release.yml --source-ref refs/tags/v1.2.3 --source-digest c0ffee" ]] &&
      [ ! -f "$FIXTURES/unattested" ]
    ;;
  "release download")
    names=()
    while [ $# -gt 0 ]; do
      case $1 in
        --pattern) names+=("$2") ;;
        --dir) dir=$2 ;;
      esac
      shift
    done
    for name in "${names[@]}"; do cp "$FIXTURES/assets/$name" "$dir/" 2>/dev/null || true; done
    ;;
  *) echo "gh stub: $*" >&2; exit 1 ;;
esac
EOF
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH"

sha() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

# A release v1.2.3 whose bundle, checksum file and API digest agree.
release() {
  rm -rf "$FIXTURES" "$work/pack"
  mkdir -p "$FIXTURES/assets" "$work/pack"
  echo '{"version":"1.2.3"}' >"$work/pack/manifest.json"
  (cd "$work/pack" && zip -q "$FIXTURES/assets/brain-1.2.3.mcpb" manifest.json)
  sum=$(sha "$FIXTURES/assets/brain-1.2.3.mcpb")
  echo "$sum  brain-1.2.3.mcpb" >"$FIXTURES/assets/SHA256SUMS"
  jq -n --arg d "sha256:$sum" '{tag_name: "v1.2.3", assets: [{name: "brain-1.2.3.mcpb",
    browser_download_url: "https://example.invalid/v1.2.3/brain-1.2.3.mcpb", digest: $d}]}' \
    >"$FIXTURES/latest.json"
  echo '{"workflow_runs":[{"conclusion":"success","head_sha":"c0ffee","head_branch":"v1.2.3"}]}' >"$FIXTURES/runs.json"
}

edit() { jq "$1" "$FIXTURES/latest.json" >"$work/edited" && mv "$work/edited" "$FIXTURES/latest.json"; }

refuses() {
  local name=$1 tag=$2 says=$3
  rm -f "$work/server.json"
  if bash "$here/registry-entry.sh" "$tag" "$work/server.json" >"$work/out" 2>&1; then
    echo "FAIL $name: it wrote an entry"
    failed=1
  elif ! grep -q "$says" "$work/out" || [ -e "$work/server.json" ]; then
    echo "FAIL $name:"
    cat "$work/out"
    failed=1
  else
    echo "ok $name"
  fi
}

release
if bash "$here/registry-entry.sh" v1.2.3 "$work/server.json" >"$work/out" 2>&1 &&
  jq -e --arg sum "$(sha "$FIXTURES/assets/brain-1.2.3.mcpb")" '
    .name == "io.github.omit-nz/brain" and .version == "1.2.3"
    and (.description | length <= 100)
    and .packages == [{registryType: "mcpb",
      identifier: "https://example.invalid/v1.2.3/brain-1.2.3.mcpb",
      fileSha256: $sum, transport: {type: "stdio"}}]' "$work/server.json" >/dev/null; then
  echo "ok the entry takes version, link and checksum from the release"
else
  echo "FAIL the entry takes version, link and checksum from the release"
  cat "$work/out"
  failed=1
fi

release
refuses "a tag that is not the latest release" v1.2.2 "not the latest release"

release
refuses "a branch name" main "not a release tag"

release
echo "$(printf '%064d' 0)  brain-1.2.3.mcpb" >"$FIXTURES/assets/SHA256SUMS"
refuses "SHA256SUMS disagrees with the file" v1.2.3 "disagree"

release
edit '.assets[0].digest = "sha256:0"'
refuses "GitHub's digest disagrees with the file" v1.2.3 "disagree"

release
echo '{"version":"1.2.2"}' >"$work/pack/manifest.json"
(cd "$work/pack" && zip -q "$FIXTURES/assets/brain-1.2.3.mcpb" manifest.json)
sum=$(sha "$FIXTURES/assets/brain-1.2.3.mcpb")
echo "$sum  brain-1.2.3.mcpb" >"$FIXTURES/assets/SHA256SUMS"
edit ".assets[0].digest = \"sha256:$sum\""
refuses "the bundle holds another version" v1.2.3 "disagree"

release
touch "$FIXTURES/unattested"
refuses "a bundle the release workflow did not build" v1.2.3 "not attested"

release
echo '{"workflow_runs":[{"conclusion":"failure","head_sha":"c0ffee","head_branch":"v1.2.3"},{"conclusion":"success","head_sha":"c0ffee","head_branch":"v1.2.3"}]}' >"$FIXTURES/runs.json"
refuses "a newest release run that failed after an older pass" v1.2.3 "did not pass"

release
echo '{"workflow_runs":[{"conclusion":"success","head_sha":"0ld","head_branch":"v1.2.3"}]}' >"$FIXTURES/runs.json"
refuses "a passed run of the tag before it was made again" v1.2.3 "did not pass"

release
echo '{"workflow_runs":[{"conclusion":"success","head_sha":"c0ffee","head_branch":"other"}]}' >"$FIXTURES/runs.json"
refuses "a passed run of another ref on the same commit" v1.2.3 "did not pass"

release
edit 'del(.assets[0].browser_download_url)'
refuses "a bundle with no download link" v1.2.3 "no download link"

release
rm "$FIXTURES/assets/SHA256SUMS"
refuses "a release with no SHA256SUMS" v1.2.3 "no SHA256SUMS"

for answer in '' '{}' 'not json' '{"workflow_runs":[]}'; do
  release
  echo "$answer" >"$FIXTURES/runs.json"
  refuses "a run list answered '$answer'" v1.2.3 "did not pass"
done

release
echo 'not a zip' >"$FIXTURES/assets/brain-1.2.3.mcpb"
sum=$(sha "$FIXTURES/assets/brain-1.2.3.mcpb")
echo "$sum  brain-1.2.3.mcpb" >"$FIXTURES/assets/SHA256SUMS"
edit ".assets[0].digest = \"sha256:$sum\""
touch "$FIXTURES/unattested"
refuses "an unattested bundle is never opened" v1.2.3 "not attested"

release
echo x >"$work/pack/other"
rm "$FIXTURES/assets/brain-1.2.3.mcpb"
(cd "$work/pack" && zip -q "$FIXTURES/assets/brain-1.2.3.mcpb" other)
sum=$(sha "$FIXTURES/assets/brain-1.2.3.mcpb")
echo "$sum  brain-1.2.3.mcpb" >"$FIXTURES/assets/SHA256SUMS"
edit ".assets[0].digest = \"sha256:$sum\""
refuses "a bundle with no manifest" v1.2.3 "has no manifest"

for link in '' 'http://example.invalid/brain.mcpb'; do
  release
  edit ".assets[0].browser_download_url = \"$link\""
  refuses "a download link of '$link'" v1.2.3 "no download link"
done

release
rm "$FIXTURES/assets/brain-1.2.3.mcpb"
refuses "a download that left the bundle out" v1.2.3 "was not downloaded"

release
edit '.assets = []'
refuses "a release with no bundle" v1.2.3 "no brain-1.2.3.mcpb"

exit "$failed"
