#!/usr/bin/env bash
# Writes the MCP Registry entry for a release from registry/server.json: version, link and
# checksum come from the release itself. Only the release marked latest is listed, and only when
# the release run of the tag's commit passed, the bundle, its SHA256SUMS line, GitHub's digest and
# its manifest version agree, and the release workflow attested the bundle from that commit.
#
# Usage: registry-entry.sh <tag> <out>
set -euo pipefail

tag=$1 out=$2
template=$(cd "$(dirname "$0")/.." && pwd)/registry/server.json
die() { echo "registry-entry: $*" >&2; exit 1; }

[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "$tag is not a release tag"
version=${tag#v}
bundle=brain-$version.mcpb

latest=$(gh api "repos/$GITHUB_REPOSITORY/releases/latest")
[ "$(jq -r .tag_name <<<"$latest")" = "$tag" ] || die "$tag is not the latest release"
asset=$(jq -e --arg n "$bundle" '.assets[] | select(.name == $n)' <<<"$latest") ||
  die "$tag has no $bundle"
# release.yml attests before it verifies, so only a passed run says the bundle was checked: the
# tag's newest, on the commit the tag names now, since a tag made again has older ones.
commit=$(gh api "repos/$GITHUB_REPOSITORY/commits/tags/$tag" --jq .sha)
runs=$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/release.yml/runs?branch=$tag&event=push&per_page=1")
jq -es --arg c "$commit" --arg t "$tag" \
  '.[0].workflow_runs[0] | .conclusion == "success" and .head_sha == $c and .head_branch == $t' \
  <<<"$runs" >/dev/null 2>&1 ||
  die "the release run of $tag did not pass"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
gh release download "$tag" --repo "$GITHUB_REPOSITORY" --pattern "$bundle" --pattern SHA256SUMS \
  --dir "$work"
[ -f "$work/SHA256SUMS" ] || die "$tag has no SHA256SUMS"
[ -f "$work/$bundle" ] || die "$bundle was not downloaded"

if command -v sha256sum >/dev/null; then hash=(sha256sum); else hash=(shasum -a 256); fi
sum=$("${hash[@]}" "$work/$bundle" | cut -d' ' -f1)
listed=$(awk -v n="$bundle" '$2 == n { print $1 }' "$work/SHA256SUMS")
digest=$(jq -r .digest <<<"$asset")
[[ $listed = "$sum" && $digest = "sha256:$sum" ]] ||
  die "$bundle disagrees: file $sum, SHA256SUMS $listed, GitHub $digest"
gh attestation verify "$work/$bundle" --repo "$GITHUB_REPOSITORY" \
  --signer-workflow "$GITHUB_REPOSITORY/.github/workflows/release.yml" --source-ref "refs/tags/$tag" \
  --source-digest "$commit" ||
  die "$bundle is not attested as built by the release of $tag"
# Opened only now: this job may sign in to the registry, so it parses no file it has not proved.
inside=$(unzip -p "$work/$bundle" manifest.json | jq -r .version) || die "$bundle has no manifest"
[ "$inside" = "$version" ] || die "$bundle disagrees: its manifest says $inside"

url=$(jq -er '.browser_download_url | select(type == "string" and startswith("https://"))' \
  <<<"$asset") || die "$bundle has no download link"
jq --arg v "$version" --arg url "$url" --arg sum "$sum" '
  .version = $v
  | .packages = [{ registryType: "mcpb", identifier: $url, fileSha256: $sum,
      transport: { type: "stdio" } }]' "$template" >"$out"
