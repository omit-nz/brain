#!/usr/bin/env bash
# Builds brain.pkg, unsigned, from a release folder (brain, lib/ and Brain.app, as in a macOS
# release archive).
# The package installs into the current person's home: the folder becomes brain-current in brain's
# data folder, and pkg/scripts/postinstall links ~/.local/bin/brain to it and puts ~/.local/bin on
# the PATH in ~/.zprofile (scripts/postinstall.test.sh). scripts/sign-macos.sh
# builds it this way for a release, then signs, notarises and staples it.
#
# Usage: scripts/build-pkg.sh <release-folder> <version> <out.pkg>
set -euo pipefail

if [ $# -ne 3 ]; then
  echo "usage: $0 <release-folder> <version> <out.pkg>" >&2
  exit 2
fi
release=$1
version=$2
out=$3
case $version in
  [0-9]*.[0-9]*.[0-9]*) ;;
  *) echo "a version looks like 1.2.3, got $version" >&2; exit 2 ;;
esac
test -x "$release/brain"
test -d "$release/Brain.app" || { echo "$release holds no Brain.app; run scripts/bundle-macos.sh first" >&2; exit 2; }

here=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/brain-pkg.XXXXXX")
trap 'rm -rf "$work"' EXIT

# Paths in the payload are relative to the home the package installs into.
payload="$work/payload/Library/Application Support/nz.omit.brain/bin/brain-current"
mkdir -p "$payload"
# No extended attributes, so the payload carries no ._ AppleDouble twins.
ditto --noextattr --noqtn "$release" "$payload"
# Made above under the caller's umask, which ditto leaves. The folders over it are the home's own,
# and are left as they are.
chmod 755 "$payload"
export COPYFILE_DISABLE=1
chmod 755 "$here/pkg/scripts/postinstall"

# Installer moves a bundle to wherever it finds another copy of it, and keeps a newer copy over an
# older package's, unless it is told not to. Either leaves the brain-current beside it without the
# Brain.app of its release.
pkgbuild --analyze --root "$work/payload" "$work/components.plist" >/dev/null
i=0
while plutil -extract "$i" xml1 -o /dev/null "$work/components.plist" 2>/dev/null; do
  plutil -replace "$i.BundleIsRelocatable" -bool NO "$work/components.plist"
  plutil -replace "$i.BundleIsVersionChecked" -bool NO "$work/components.plist"
  i=$((i + 1))
done
pkgbuild --quiet --root "$work/payload" --component-plist "$work/components.plist" \
  --identifier nz.omit.brain --version "$version" \
  --install-location / --scripts "$here/pkg/scripts" "$work/brain-component.pkg"
sed "s/version=\"0.0.0\"/version=\"$version\"/" "$here/pkg/distribution.xml" >"$work/distribution.xml"
productbuild --quiet --distribution "$work/distribution.xml" --package-path "$work" "$out"
