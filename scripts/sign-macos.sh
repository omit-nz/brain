#!/usr/bin/env bash
# Signs a macOS release folder with omit's Developer ID and makes the two assets people install
# from: the update archive and brain.pkg. The folder gets Brain.app beside its root brain and
# lib/, which stay for an installed brain that knows no bundle: the bundle's brain carries the
# keychain entitlement and the provisioning profile, the root copy neither. The bundle's
# entitlements are first held to what the profile allows. Everything is then signed inside out
# with the hardened runtime and notarised, the bundle stapled and its brain run; the archive packs
# those bytes; brain.pkg holds the same folder, signed with the Developer ID Installer identity,
# notarised and stapled. Every identity must be omit's team (crates/brain/src/keys/team_id), and
# the files must meet what an installed brain asks of an update
# (the_release_checks_what_an_update_checks keeps the two the same).
#
# Usage: scripts/sign-macos.sh <release-folder> <version> <out-dir>
# The release folder is named brain-<version> and holds brain and lib/libonnxruntime.dylib, and
# brain-tray once there is one.
# The secrets come in the environment: MACOS_APP_CERT_P12 and MACOS_INSTALLER_CERT_P12 (base64
# .p12 files) with MACOS_APP_CERT_PASSWORD and MACOS_INSTALLER_CERT_PASSWORD, and the notary API
# key as NOTARY_KEY_P8 (PEM), NOTARY_KEY_ID and NOTARY_ISSUER_ID, and the Developer ID provisioning
# profile as MACOS_PROVISION_PROFILE (base64). A missing one fails the release, and so does a
# profile that lapses within 180 days: a lapsed one stops the bundle from launching, and with it
# the update that would replace it.
set -euo pipefail

if [ $# -ne 3 ]; then
  echo "usage: $0 <release-folder> <version> <out-dir>" >&2
  exit 2
fi
release=$1
version=$2
out=$3
test "$(basename "$release")" = "brain-$version" || { echo "the release folder must be named brain-$version" >&2; exit 2; }
test -x "$release/brain"
test -f "$release/lib/libonnxruntime.dylib"

for name in MACOS_APP_CERT_P12 MACOS_APP_CERT_PASSWORD MACOS_INSTALLER_CERT_P12 MACOS_INSTALLER_CERT_PASSWORD \
  NOTARY_KEY_P8 NOTARY_KEY_ID NOTARY_ISSUER_ID MACOS_PROVISION_PROFILE; do
  if [ -z "${!name:-}" ]; then
    echo "$name is not set, so this release cannot be signed" >&2
    exit 1
  fi
done

here=$(cd "$(dirname "$0")/.." && pwd)
team=$(cat "$here/crates/brain/src/keys/team_id")
developer_id="anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"$team\""

umask 077
work=$(mktemp -d "${TMPDIR:-/tmp}/brain-sign.XXXXXX")
kc="$work/sign.keychain-db"
keychains="$work/keychains"
cleanup() {
  if [ -s "$keychains" ]; then
    # shellcheck disable=SC2046
    security list-keychains -d user -s $(cat "$keychains")
  fi
  security delete-keychain "$kc" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

printf '%s' "$MACOS_PROVISION_PROFILE" | base64 -d >"$work/brain.provisionprofile"
security cms -D -i "$work/brain.provisionprofile" >"$work/profile.plist"
expires=$(plutil -extract ExpirationDate raw -o - "$work/profile.plist")
if ! [[ $expires > $(date -u -v+180d +%Y-%m-%dT%H:%M:%SZ) ]]; then
  echo "the provisioning profile expires $expires, within 180 days; make a new one" >&2
  exit 1
fi

# macOS kills a program whose entitlements its profile does not allow, which neither codesign nor
# notarisation asks. So the profile is compared with what the bundle is to be signed with, before
# anything is. A profile may allow a value by a trailing *, as a Developer ID profile does its
# keychain groups.
sed "s/__TEAM__/$team/g" "$here/pkg/brain.entitlements" >"$work/brain.entitlements"
allows() {
  local allowed
  allowed=$(plutil -extract "Entitlements.$1" raw -o - "$work/profile.plist" 2>/dev/null) || return 1
  # Unquoted, to match the *.
  # shellcheck disable=SC2053
  [[ $2 == $allowed ]]
}
allows_group() {
  local i=0
  while plutil -extract "Entitlements.keychain-access-groups.$i" raw -o - "$work/profile.plist" >/dev/null 2>&1; do
    if allows "keychain-access-groups.$i" "$1"; then return 0; fi
    i=$((i + 1))
  done
  return 1
}
entitled() { plutil -extract "$1" raw -o - "$work/brain.entitlements"; }
appid='com\.apple\.application-identifier'
teamid='com\.apple\.developer\.team-identifier'
if ! allows "$appid" "$(entitled "$appid")" || ! allows "$teamid" "$(entitled "$teamid")" ||
  ! allows_group "$(entitled keychain-access-groups.0)"; then
  echo "the provisioning profile does not allow the bundle's entitlements, so the bundle would not start: make one for App ID nz.omit.brain of team $team" >&2
  exit 1
fi

# A keychain of this run's own, holding the two identities and nothing else.
kcpw=$(uuidgen)
security list-keychains -d user | tr -d '" ' >"$keychains"
security create-keychain -p "$kcpw" "$kc"
security set-keychain-settings -lut 3600 "$kc"
security unlock-keychain -p "$kcpw" "$kc"
printf '%s' "$MACOS_APP_CERT_P12" | base64 -d >"$work/app.p12"
printf '%s' "$MACOS_INSTALLER_CERT_P12" | base64 -d >"$work/installer.p12"
security import "$work/app.p12" -k "$kc" -P "$MACOS_APP_CERT_PASSWORD" -T /usr/bin/codesign
security import "$work/installer.p12" -k "$kc" -P "$MACOS_INSTALLER_CERT_PASSWORD" -T /usr/bin/productsign
rm -f "$work/app.p12" "$work/installer.p12"
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$kcpw" "$kc" >/dev/null
# shellcheck disable=SC2046
security list-keychains -d user -s "$kc" $(cat "$keychains")

# The identity whose name is `<kind>: <anyone> (<team>)`; any other team fails the release.
identity() {
  security find-identity -v "$kc" | sed -n "s/^ *[0-9]*) [0-9A-F]* \"\($1: .* ($team)\)\"$/\1/p" | head -1
}
app=$(identity "Developer ID Application")
installer=$(identity "Developer ID Installer")
test -n "$app" || { echo "no Developer ID Application identity of team $team in MACOS_APP_CERT_P12" >&2; exit 1; }
test -n "$installer" || { echo "no Developer ID Installer identity of team $team in MACOS_INSTALLER_CERT_P12" >&2; exit 1; }

# A renewed certificate needs a new profile, so both are said in the release log.
security find-certificate -c "$app" -p "$kc" >"$work/app.pem"
echo "the signing certificate expires: $(openssl x509 -in "$work/app.pem" -noout -enddate | cut -d= -f2)"
echo "the provisioning profile expires: $expires"
der=$(openssl x509 -in "$work/app.pem" -outform DER | base64 | tr -d '\n')
named=no
i=0
while cert=$(plutil -extract "DeveloperCertificates.$i" raw -o - "$work/profile.plist" 2>/dev/null); do
  if [ "$cert" = "$der" ]; then named=yes; fi
  i=$((i + 1))
done
echo "the profile names this certificate: $named"
if [ "$named" != yes ]; then
  echo "the bundle would not start: make a provisioning profile that names this certificate" >&2
  exit 1
fi

notarise() {
  local key="$work/notary.p8"
  printf '%s\n' "$NOTARY_KEY_P8" >"$key"
  xcrun notarytool submit "$1" --key "$key" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER_ID" \
    --wait --timeout 30m --output-format json >"$work/notary.json"
  if [ "$(jq -r .status "$work/notary.json")" != Accepted ]; then
    xcrun notarytool log "$(jq -r .id "$work/notary.json")" --key "$key" --key-id "$NOTARY_KEY_ID" \
      --issuer "$NOTARY_ISSUER_ID" >&2 || true
    echo "notarisation of $(basename "$1"): $(jq -r .status "$work/notary.json")" >&2
    exit 1
  fi
}

# Inside out. The library first: the hardened runtime loads only libraries signed by the
# binary's own team. Fixed identifiers keep macOS's privacy grants to brain across updates.
sign() {
  codesign --force --options runtime --timestamp --keychain "$kc" --sign "$app" "$@"
}
lib="$release/lib/libonnxruntime.dylib"
bundle="$release/Brain.app"
contents="$bundle/Contents"
mkdir -p "$contents/MacOS" "$contents/Frameworks" "$contents/Resources"
sign "$lib"
cp "$lib" "$contents/Frameworks/libonnxruntime.dylib"
cp "$release/brain" "$contents/MacOS/brain"
sign -i nz.omit.brain "$release/brain"
sed "s/0\.0\.0/$version/g" "$here/pkg/Info.plist" >"$contents/Info.plist"
cp "$work/brain.provisionprofile" "$contents/embedded.provisionprofile"
printf '%s\n' "${expires%%T*}" >"$contents/Resources/profile-expires"
sign -i nz.omit.brain.runtime "$contents/Frameworks/libonnxruntime.dylib"
if [ -f "$release/brain-tray" ]; then
  mv "$release/brain-tray" "$contents/MacOS/brain-tray"
  sign -i nz.omit.brain.tray --entitlements "$here/pkg/brain-tray.entitlements" "$contents/MacOS/brain-tray"
  codesign --verify --strict "-R=identifier \"nz.omit.brain.tray\" and $developer_id" "$contents/MacOS/brain-tray"
fi
# Signing the bundle signs its main executable, brain.
sign --entitlements "$work/brain.entitlements" "$bundle"
codesign --verify --strict "-R=$developer_id" "$lib"
codesign --verify --strict "-R=identifier \"nz.omit.brain\" and $developer_id" "$release/brain"
codesign --verify --strict "-R=identifier \"nz.omit.brain.runtime\" and $developer_id" "$contents/Frameworks/libonnxruntime.dylib"
codesign --verify --strict --deep "-R=identifier \"nz.omit.brain\" and $developer_id" "$bundle"
ditto -c -k --keepParent "$release" "$work/notarise.zip"
notarise "$work/notarise.zip"
xcrun stapler staple "$bundle"
xcrun stapler validate "$bundle"
# The profile allows what was signed; only a run shows that macOS does.
"$contents/MacOS/brain" --version

# This ran under umask 077, and codesign and the stapler write new files: what ships is readable.
chmod -R u=rwX,go=rX "$release"

mkdir -p "$out"
COPYFILE_DISABLE=1 tar -czf "$out/brain-$version-aarch64-apple-darwin.tar.gz" -C "$(dirname "$release")" "brain-$version"

"$here/scripts/build-pkg.sh" "$release" "$version" "$work/unsigned.pkg"
productsign --timestamp --keychain "$kc" --sign "$installer" "$work/unsigned.pkg" "$out/brain.pkg"
notarise "$out/brain.pkg"
xcrun stapler staple "$out/brain.pkg"
xcrun stapler validate "$out/brain.pkg"
pkgutil --check-signature "$out/brain.pkg" | grep -q "Developer ID Installer: .* ($team)"
