#!/usr/bin/env bash
# Tests for sign-macos.sh against stub security, codesign, xcrun, productsign and pkgutil: a run
# with every secret signs the library, then brain, notarises both, and ships a signed, notarised
# and stapled brain.pkg beside the archive; a missing secret, another team's identity or a refused
# notarisation fails the release, and the keychain never outlives the run. Needs macOS (ditto,
# pkgbuild and productbuild run for real) and jq.
#
# Usage: sign-macos.test.sh
#
# The tests are called from a list, which the linter reads as unused functions.
# shellcheck disable=SC2317,SC2329
set -euo pipefail
# The release folder comes from the build job as its runner makes it, whatever this shell's umask.
umask 022

here=$(cd "$(dirname "$0")" && pwd)
version=9.9.9
team=$(cat "$here/../crates/brain/src/keys/team_id")
# What an installed brain asks of an update (brain_platform::codesign::developer_id).
developer_id="anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"$team\""
failed=0

# Stubs log every call to $box/log and act on files the way the real tools do, closely enough
# for the script to go on.
setup() {
  box=$(mktemp -d "${TMPDIR:-/tmp}/sign-test.XXXXXX")
  mkdir -p "$box/bin" "$box/brain-$version/lib"
  stub_brain 'exit 0'
  printf 'runtime' >"$box/brain-$version/lib/libonnxruntime.dylib"
  identity_team=$team
  notary=Accepted
  refused_check=
  refused_staple=
  export MACOS_APP_CERT_P12=YXBw MACOS_APP_CERT_PASSWORD=app-pw MACOS_INSTALLER_CERT_P12=aW5z \
    MACOS_INSTALLER_CERT_PASSWORD=ins-pw NOTARY_KEY_P8=p8 NOTARY_KEY_ID=kid NOTARY_ISSUER_ID=iss
  # What a Developer ID profile allows: the app's own id, its team and the team's keychain groups.
  profile_app="$team.nz.omit.brain"
  profile_team=$team
  profile_group="$team.*"
  # A made-up signing certificate, and a profile that names it and lapses in 2044.
  openssl req -x509 -newkey rsa:2048 -nodes -days 400 -subj /CN=made-up \
    -keyout "$box/key.pem" -out "$box/cert.pem" 2>/dev/null
  profile 2044-12-13T00:00:00Z
}

# A brain that logs how it is run and then does $1.
stub_brain() {
  # The stub expands these when it runs.
  # shellcheck disable=SC2016
  printf '#!/bin/sh\necho "ran $0 $*" >>"%s/log"\n%s\n' "$box" "$1" >"$box/brain-$version/brain"
  chmod 755 "$box/brain-$version/brain"
}

# MACOS_PROVISION_PROFILE as a made-up profile lapsing at $1. `security cms -D` is stubbed, so
# the file is the plist itself, unsigned.
profile() {
  MACOS_PROVISION_PROFILE=$(printf '%s\n' '<?xml version="1.0" encoding="UTF-8"?>' '<plist version="1.0"><dict>' \
    "<key>ExpirationDate</key><date>$1</date>" '<key>DeveloperCertificates</key><array>' \
    "<data>$(openssl x509 -in "$box/cert.pem" -outform DER | base64 | tr -d '\n')</data>" \
    '</array><key>Entitlements</key><dict>' \
    "<key>com.apple.application-identifier</key><string>$profile_app</string>" \
    "<key>com.apple.developer.team-identifier</key><string>$profile_team</string>" \
    '<key>keychain-access-groups</key><array>' \
    "${profile_group:+<string>$profile_group</string>}" \
    '</array></dict></dict></plist>' | base64 | tr -d '\n')
  export MACOS_PROVISION_PROFILE
}

stubs() {
  cat >"$box/bin/security" <<EOF
#!/usr/bin/env bash
echo "security \$*" >>"$box/log"
case \$1 in
  list-keychains) [ "\${3:-}" = -s ] || echo '"/Users/runner/Library/Keychains/login.keychain-db"' ;;
  create-keychain) touch "\${@: -1}" ;;
  delete-keychain) rm -f "\$2" ;;
  cms) cat "\${@: -1}" ;;
  find-certificate) cat "$box/cert.pem" ;;
  find-identity)
    echo '  1) AAAA "Developer ID Application: Someone ($identity_team)"'
    echo '  2) BBBB "Developer ID Installer: Someone ($identity_team)"'
    echo '     2 valid identities found' ;;
esac
EOF
  cat >"$box/bin/codesign" <<EOF
#!/usr/bin/env bash
echo "codesign \$*" >>"$box/log"
# A check named in refused_check fails, as on a file that is signed wrong.
if [ "\$1" = --verify ]; then case "\${@: -1}" in ${refused_check:-none}) exit 1 ;; esac; fi
# Signing a bundle writes its seal, under the caller's umask as codesign does.
for last; do :; done
if [ "\$1" = --force ] && [ -d "\$last" ]; then
  mkdir -p "\$last/Contents/_CodeSignature" && echo sealed >"\$last/Contents/_CodeSignature/CodeResources"
fi
# What was handed to --entitlements is read before the run's folder is gone.
while [ \$# -gt 1 ]; do
  if [ "\$1" = --entitlements ]; then cp "\$2" "$box/entitlements-\$(basename "\${@: -1}")"; fi
  shift
done
EOF
  cat >"$box/bin/xcrun" <<EOF
#!/usr/bin/env bash
echo "xcrun \$*" >>"$box/log"
case "\$1 \$2" in
  "notarytool submit") echo '{"id":"n1","status":"$notary"}' ;;
  "stapler validate") case "\$3" in ${refused_staple:-none}) exit 1 ;; esac ;;
  "stapler staple") if [ -d "\$3" ]; then echo stapled >"\$3/Contents/CodeResources"; else echo stapled >>"\$3"; fi ;;
esac
EOF
  cat >"$box/bin/productsign" <<EOF
#!/usr/bin/env bash
echo "productsign \$*" >>"$box/log"
cp "\${@: -2:1}" "\${@: -1}"
EOF
  cat >"$box/bin/pkgutil" <<EOF
#!/usr/bin/env bash
echo "pkgutil \$*" >>"$box/log"
echo "   1. Developer ID Installer: Someone ($identity_team)"
EOF
  # The real pkgbuild; what it is told about bundles is kept, since macOS 27 relocates none
  # unasked and an older one does.
  cat >"$box/bin/pkgbuild" <<EOF
#!/usr/bin/env bash
echo "pkgbuild \$*" >>"$box/log"
previous=
for argument; do
  if [ "\$previous" = --component-plist ]; then cp "\$argument" "$box/components.plist"; fi
  previous=\$argument
done
exec /usr/bin/pkgbuild "\$@"
EOF
  chmod 755 "$box/bin/"*
}

sign() {
  stubs
  PATH="$box/bin:$PATH" "$here/sign-macos.sh" "$box/brain-$version" "$version" "$box/out" >"$box/out.txt" 2>&1
}

fail() {
  echo "FAIL $1: $2"
  cat "$box/out.txt"
  failed=1
}

# The line number of the first log line matching $1, or nothing.
at() {
  { grep -n -m1 -- "$1" "$box/log" || true; } | cut -d: -f1
}

# The release archive's entries, sorted, on one line.
listing() {
  tar -tzf "$box/out/brain-$version-aarch64-apple-darwin.tar.gz" | LC_ALL=C sort | tr '\n' ' '
}

# Everything a release with no tray holds, as `listing` gives it: the root brain and lib/ that an
# installed brain knowing no bundle reads, and Brain.app beside them. CodeResources is the stub
# stapler's ticket, _CodeSignature the stub codesign's seal.
released() {
  local v="brain-$version" c="brain-$version/Brain.app/Contents"
  printf '%s\n' "$v/" "$v/brain" "$v/lib/" "$v/lib/libonnxruntime.dylib" "$v/Brain.app/" "$c/" \
    "$c/CodeResources" "$c/Info.plist" "$c/embedded.provisionprofile" "$c/Frameworks/" \
    "$c/Frameworks/libonnxruntime.dylib" "$c/MacOS/" "$c/MacOS/brain" "$c/Resources/" \
    "$c/Resources/profile-expires" "$c/_CodeSignature/" "$c/_CodeSignature/CodeResources" |
    LC_ALL=C sort | tr '\n' ' '
}

archive_holds_the_release() {
  [ "$(listing)" = "$(released)" ]
}

a_run_with_every_secret_signs_notarises_and_staples() {
  setup
  if ! sign; then
    fail "${FUNCNAME[0]}" "refused"
    return
  fi
  local lib brain zip pkg staple
  lib=$(at "codesign --force --options runtime --timestamp .*--sign Developer ID Application: Someone ($team) .*/lib/libonnxruntime.dylib$")
  brain=$(at "codesign --force --options runtime --timestamp .*--sign Developer ID Application: Someone ($team) -i nz.omit.brain .*/brain-$version/brain$")
  zip=$(at "xcrun notarytool submit .*notarise.zip ")
  pkg=$(at "xcrun notarytool submit $box/out/brain.pkg ")
  staple=$(at "xcrun stapler staple $box/out/brain.pkg")
  if [ -z "$lib" ] || [ -z "$brain" ] || [ -z "$zip" ] || [ -z "$pkg" ] || [ -z "$staple" ]; then
    fail "${FUNCNAME[0]}" "a step is missing (lib=$lib brain=$brain zip=$zip pkg=$pkg staple=$staple)"
  elif ! [ "$lib" -lt "$brain" ] || ! [ "$brain" -lt "$zip" ] || ! [ "$zip" -lt "$pkg" ] || ! [ "$pkg" -lt "$staple" ]; then
    fail "${FUNCNAME[0]}" "steps out of order (lib=$lib brain=$brain zip=$zip pkg=$pkg staple=$staple)"
  elif ! grep -qxF "codesign --verify --strict -R=identifier \"nz.omit.brain\" and $developer_id $box/brain-$version/brain" "$box/log" \
    || ! grep -qxF "codesign --verify --strict -R=$developer_id $box/brain-$version/lib/libonnxruntime.dylib" "$box/log"; then
    fail "${FUNCNAME[0]}" "the signatures were not checked against the team"
  elif ! grep -q "^productsign --timestamp --keychain .* --sign Developer ID Installer: Someone ($team) " "$box/log"; then
    fail "${FUNCNAME[0]}" "brain.pkg was not signed with the Installer identity"
  elif ! archive_holds_the_release; then
    fail "${FUNCNAME[0]}" "the archive holds $(listing)"
  elif ! pkgutil --expand "$box/out/brain.pkg" "$box/expanded" 2>/dev/null; then
    fail "${FUNCNAME[0]}" "brain.pkg is not a package"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

the_keychain_is_gone_and_the_search_list_restored() {
  setup
  sign || true
  local kc
  kc=$(sed -n 's/^security create-keychain -p [^ ]* //p' "$box/log" 2>/dev/null || true)
  if [ -z "$kc" ] || [ -e "$kc" ]; then
    fail "${FUNCNAME[0]}" "the keychain ${kc:-?} is still there"
  elif [ "$(tail -2 "$box/log" | head -1)" != "security list-keychains -d user -s /Users/runner/Library/Keychains/login.keychain-db" ]; then
    fail "${FUNCNAME[0]}" "the search list was not restored: $(tail -2 "$box/log" | head -1)"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

each_missing_secret_fails_before_anything_is_signed() {
  local name
  for name in MACOS_APP_CERT_P12 MACOS_APP_CERT_PASSWORD MACOS_INSTALLER_CERT_P12 MACOS_INSTALLER_CERT_PASSWORD \
    NOTARY_KEY_P8 NOTARY_KEY_ID NOTARY_ISSUER_ID MACOS_PROVISION_PROFILE; do
    setup
    unset "$name"
    if sign; then
      fail "${FUNCNAME[0]}" "signed without $name"
    elif ! grep -q "$name is not set" "$box/out.txt"; then
      fail "${FUNCNAME[0]}" "the refusal does not name $name"
    elif [ -e "$box/log" ]; then
      fail "${FUNCNAME[0]}" "a tool ran without $name"
    else
      echo "ok   ${FUNCNAME[0]} $name"
    fi
  done
}

another_teams_identity_fails_the_release() {
  setup
  identity_team=AAAAAAAAAA
  if sign; then
    fail "${FUNCNAME[0]}" "signed with team $identity_team"
  elif grep -q "^codesign --force" "$box/log"; then
    fail "${FUNCNAME[0]}" "signed something first"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

a_refused_notarisation_fails_the_release() {
  setup
  notary=Invalid
  if sign; then
    fail "${FUNCNAME[0]}" "an Invalid notarisation passed"
  elif ! grep -q "notarisation of notarise.zip: Invalid" "$box/out.txt"; then
    fail "${FUNCNAME[0]}" "the refusal does not say why"
  elif [ -e "$box/out/brain.pkg" ] || [ -e "$box/out/brain-$version-aarch64-apple-darwin.tar.gz" ]; then
    fail "${FUNCNAME[0]}" "an asset was made after the refusal"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

signing_is_inside_out_and_stapled() {
  setup
  printf 'tray' >"$box/brain-$version/brain-tray"
  chmod 755 "$box/brain-$version/brain-tray"
  if ! sign; then
    fail "${FUNCNAME[0]}" "refused"
    return
  fi
  local app="$box/brain-$version/Brain.app" signed="codesign --force --options runtime --timestamp .*--sign .*"
  local lib tray bundle zip staple root
  lib=$(at "$signed -i nz.omit.brain.runtime $app/Contents/Frameworks/libonnxruntime.dylib$")
  tray=$(at "$signed -i nz.omit.brain.tray --entitlements .* $app/Contents/MacOS/brain-tray$")
  bundle=$(at "$signed --entitlements .* $app$")
  zip=$(at "xcrun notarytool submit .*notarise.zip ")
  staple=$(at "xcrun stapler staple $app$")
  root=$(grep -- "$signed $box/brain-$version/brain$" "$box/log" || true)
  local archive="$box/out/brain-$version-aarch64-apple-darwin.tar.gz" inside="brain-$version/Brain.app/Contents"
  if [ -z "$lib" ] || [ -z "$tray" ] || [ -z "$bundle" ] || [ -z "$zip" ] || [ -z "$staple" ]; then
    fail "${FUNCNAME[0]}" "a step is missing (lib=$lib tray=$tray bundle=$bundle zip=$zip staple=$staple)"
  elif ! [ "$lib" -lt "$tray" ] || ! [ "$tray" -lt "$bundle" ] || ! [ "$bundle" -lt "$zip" ] || ! [ "$zip" -lt "$staple" ]; then
    fail "${FUNCNAME[0]}" "out of order (lib=$lib tray=$tray bundle=$bundle zip=$zip staple=$staple)"
  elif [ -z "$root" ] || grep -q -- --entitlements <<<"$root"; then
    fail "${FUNCNAME[0]}" "the root brain must be signed with no entitlements: $root"
  elif ! grep -q "<string>$team.nz.omit.brain</string>" "$box/entitlements-Brain.app" \
    || ! grep -q keychain-access-groups "$box/entitlements-Brain.app"; then
    fail "${FUNCNAME[0]}" "the bundle's entitlements do not name the keychain group"
  elif ! grep -A1 com.apple.security.automation.apple-events "$box/entitlements-Brain.app" | grep -q "<true/>" \
    || ! tar -xzOf "$archive" "$inside/Info.plist" | grep -q "<key>NSAppleEventsUsageDescription</key>"; then
    fail "${FUNCNAME[0]}" "the bundle cannot ask to automate a browser"
  elif grep -q keychain-access-groups "$box/entitlements-brain-tray"; then
    fail "${FUNCNAME[0]}" "the tray was given the keychain group"
  elif ! grep -q "codesign --verify --strict --deep -R=identifier \"nz.omit.brain\" and .* $app$" "$box/log"; then
    fail "${FUNCNAME[0]}" "the bundle was not checked"
  elif [ "$(tar -xzOf "$archive" "$inside/Resources/profile-expires")" != 2044-12-13 ]; then
    fail "${FUNCNAME[0]}" "profile-expires is not the profile's date"
  elif ! tar -tzf "$archive" | grep -qx "$inside/embedded.provisionprofile"; then
    fail "${FUNCNAME[0]}" "the bundle has no profile"
  elif ! tar -xzOf "$archive" "$inside/Info.plist" | grep -q "<string>$version</string>"; then
    fail "${FUNCNAME[0]}" "Info.plist does not carry the version"
  elif ! grep -q "signing certificate expires" "$box/out.txt" || ! grep -q "profile names this certificate: yes" "$box/out.txt"; then
    fail "${FUNCNAME[0]}" "the certificate is not reported"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

a_nested_file_that_fails_its_check_fails_the_release() {
  local inside
  for inside in Frameworks/libonnxruntime.dylib MacOS/brain-tray; do
    setup
    printf 'tray' >"$box/brain-$version/brain-tray"
    chmod 755 "$box/brain-$version/brain-tray"
    refused_check="*/Contents/$inside"
    if sign; then
      fail "${FUNCNAME[0]}" "signed with $inside failing its check"
    elif grep -q "notarytool" "$box/log"; then
      fail "${FUNCNAME[0]}" "notarised with $inside failing its check"
    else
      echo "ok   ${FUNCNAME[0]} $inside"
    fi
  done
}

a_bundle_that_fails_stapler_validate_fails_the_release() {
  setup
  refused_staple="*/Brain.app"
  if sign; then
    fail "${FUNCNAME[0]}" "released an unstapled bundle"
  elif [ -e "$box/out/brain-$version-aarch64-apple-darwin.tar.gz" ]; then
    fail "${FUNCNAME[0]}" "an asset was made after the refusal"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

# A file left in the release folder ships in the archive, so the archive check must catch it.
a_stray_file_in_the_release_folder_fails_the_archive_check() {
  setup
  printf 'stray' >"$box/brain-$version/stray"
  if ! sign; then
    fail "${FUNCNAME[0]}" "refused"
  elif ! grep -q " brain-$version/stray " <<<" $(listing)"; then
    fail "${FUNCNAME[0]}" "the stray file did not reach the archive: $(listing)"
  elif archive_holds_the_release; then
    fail "${FUNCNAME[0]}" "the archive check passed an archive holding a stray file"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

a_profile_that_does_not_name_the_certificate_fails_the_release() {
  setup
  openssl req -x509 -newkey rsa:2048 -nodes -days 400 -subj /CN=another \
    -keyout "$box/key.pem" -out "$box/cert.pem" 2>/dev/null
  if sign; then
    fail "${FUNCNAME[0]}" "released a bundle that would not start"
  elif grep -q "^codesign --force" "$box/log"; then
    fail "${FUNCNAME[0]}" "signed something first"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

a_profile_expiring_after_180_days_signs() {
  setup
  profile "$(date -u -v+181d +%Y-%m-%dT%H:%M:%SZ)"
  if sign; then
    echo "ok   ${FUNCNAME[0]}"
  else
    fail "${FUNCNAME[0]}" "refused a profile with 181 days left"
  fi
}

the_root_copy_carries_no_restricted_entitlement() {
  setup
  if ! sign; then
    fail "${FUNCNAME[0]}" "refused"
  elif grep -- "codesign .*--entitlements .* $box/brain-$version/brain$" "$box/log" \
    || ! grep -q keychain-access-groups "$box/entitlements-Brain.app" || [ -e "$box/entitlements-brain" ]; then
    fail "${FUNCNAME[0]}" "keychain-access-groups belongs to the bundle's binaries alone"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

a_profile_expiring_within_180_days_is_refused() {
  setup
  profile "$(date -u -v+179d +%Y-%m-%dT%H:%M:%SZ)"
  if sign; then
    fail "${FUNCNAME[0]}" "signed with a profile about to lapse"
  elif ! grep -q "provisioning profile expires" "$box/out.txt"; then
    fail "${FUNCNAME[0]}" "the refusal does not say why"
  elif grep -q "^codesign --force" "$box/log"; then
    fail "${FUNCNAME[0]}" "signed something first"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

# Installer must put Brain.app where the package says: not over another copy it finds, and not
# leaving a newer one in place under an older brain beside it.
the_package_installs_the_bundle_where_it_says() {
  setup
  local info="$box/expanded/brain-component.pkg/PackageInfo"
  if ! sign; then
    fail "${FUNCNAME[0]}" "refused"
  elif ! pkgutil --expand "$box/out/brain.pkg" "$box/expanded" 2>/dev/null; then
    fail "${FUNCNAME[0]}" "brain.pkg is not a package"
  elif ! grep -q '<bundle .*id="nz.omit.brain"' "$info"; then
    fail "${FUNCNAME[0]}" "the package knows of no Brain.app"
  elif grep -q '<bundle .*id=' <<<"$(sed -n '/<relocate>/,/<\/relocate>/p' "$info")"; then
    fail "${FUNCNAME[0]}" "Installer may move Brain.app to wherever it finds another copy"
  elif grep -q '<bundle .*id=' <<<"$(sed -n '/<bundle-version>/,/<\/bundle-version>/p' "$info")"; then
    fail "${FUNCNAME[0]}" "Installer may keep a newer Brain.app over this package's"
  elif [ "$(plutil -extract 0.BundleIsRelocatable raw -o - "$box/components.plist" 2>/dev/null)" != false ]; then
    fail "${FUNCNAME[0]}" "pkgbuild was not told to keep Brain.app in place, and macOS 15's moves it"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

# The script runs under umask 077, so what codesign and the stapler write comes out private.
everything_that_ships_is_readable() {
  setup
  printf 'tray' >"$box/brain-$version/brain-tray"
  chmod 700 "$box/brain-$version/brain-tray"
  if ! sign; then
    fail "${FUNCNAME[0]}" "refused"
    return
  fi
  local private payload
  private=$(tar -tvzf "$box/out/brain-$version-aarch64-apple-darwin.tar.gz" |
    grep -Ev '^(drwxr-xr-x|-rw-r--r--|-rwxr-xr-x) ' || true)
  pkgutil --expand "$box/out/brain.pkg" "$box/expanded" 2>/dev/null
  payload=$(lsbom -p fm "$box/expanded/brain-component.pkg/Bom" | grep '/brain-current' || true)
  if [ -n "$private" ]; then
    fail "${FUNCNAME[0]}" "the archive holds what others cannot read: $private"
  elif [ -z "$payload" ]; then
    fail "${FUNCNAME[0]}" "the package's payload could not be listed"
  elif grep -Evq $'\t(40755|100644|100755)$' <<<"$payload"; then
    fail "${FUNCNAME[0]}" "the package installs what others cannot read: $payload"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

# A signature, notarisation and stapling all pass a bundle macOS kills at launch, so it is run.
the_bundle_brain_is_run_once_stapled() {
  setup
  if ! sign; then
    fail "${FUNCNAME[0]}" "refused"
    return
  fi
  local app="$box/brain-$version/Brain.app" staple ran
  staple=$(at "xcrun stapler staple $app$")
  ran=$(at "ran $app/Contents/MacOS/brain --version$")
  if [ -z "$staple" ] || [ -z "$ran" ] || ! [ "$staple" -lt "$ran" ]; then
    fail "${FUNCNAME[0]}" "the bundle's brain was not run after stapling (staple=$staple ran=$ran)"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

# No asset may be left where a release could take it from.
no_asset() {
  [ ! -e "$box/out/brain.pkg" ] && [ ! -e "$box/out/brain-$version-aarch64-apple-darwin.tar.gz" ]
}

a_bundle_brain_that_does_not_run_fails_the_release() {
  setup
  # shellcheck disable=SC2016
  stub_brain 'case $0 in */Contents/MacOS/brain) exit 137 ;; esac'
  if sign; then
    fail "${FUNCNAME[0]}" "released a bundle whose brain does not run"
  elif ! no_asset; then
    fail "${FUNCNAME[0]}" "an asset was made after the refusal"
  else
    echo "ok   ${FUNCNAME[0]}"
  fi
}

a_profile_that_does_not_allow_the_entitlements_fails_the_release() {
  local wrong
  for wrong in app team group no-group; do
    setup
    case $wrong in
      app) profile_app="$team.nz.omit.other" ;;
      team) profile_team=AAAAAAAAAA ;;
      group) profile_group="$team.nz.omit.other" ;;
      no-group) profile_group= ;;
    esac
    profile 2044-12-13T00:00:00Z
    if sign; then
      fail "${FUNCNAME[0]}" "released with the profile's $wrong wrong"
    elif ! grep -q "the provisioning profile does not allow" "$box/out.txt"; then
      fail "${FUNCNAME[0]}" "the refusal for $wrong does not say why"
    elif grep -Eq "^codesign --force|^xcrun notarytool" "$box/log"; then
      fail "${FUNCNAME[0]}" "signed or notarised first ($wrong)"
    elif ! no_asset; then
      fail "${FUNCNAME[0]}" "an asset was made after the refusal ($wrong)"
    else
      echo "ok   ${FUNCNAME[0]} $wrong"
    fi
  done
}

a_profile_naming_the_keychain_group_itself_signs() {
  setup
  profile_group="$team.nz.omit.brain"
  profile 2044-12-13T00:00:00Z
  if sign; then
    echo "ok   ${FUNCNAME[0]}"
  else
    fail "${FUNCNAME[0]}" "refused a profile that names the group"
  fi
}

for t in the_package_installs_the_bundle_where_it_says \
  everything_that_ships_is_readable the_bundle_brain_is_run_once_stapled \
  a_bundle_brain_that_does_not_run_fails_the_release \
  a_profile_that_does_not_allow_the_entitlements_fails_the_release \
  a_profile_naming_the_keychain_group_itself_signs signing_is_inside_out_and_stapled the_root_copy_carries_no_restricted_entitlement a_stray_file_in_the_release_folder_fails_the_archive_check a_nested_file_that_fails_its_check_fails_the_release a_bundle_that_fails_stapler_validate_fails_the_release a_profile_that_does_not_name_the_certificate_fails_the_release a_profile_expiring_after_180_days_signs a_profile_expiring_within_180_days_is_refused a_run_with_every_secret_signs_notarises_and_staples the_keychain_is_gone_and_the_search_list_restored \
  each_missing_secret_fails_before_anything_is_signed another_teams_identity_fails_the_release \
  a_refused_notarisation_fails_the_release; do
  "$t"
done
if [ "$failed" -ne 0 ]; then
  exit 1
fi
echo "all passed"
