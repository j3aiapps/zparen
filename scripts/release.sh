#!/bin/bash
# Builds ZParen.app and its disk image signed with a Developer ID, checks the
# signatures, and notarizes when given a notarytool profile. The files go to
# target/gpui.
#
#   ZPAREN_SIGN_IDENTITY   "Developer ID Application: …" or its SHA-1 (required)
#   NOTARY_PROFILE         a profile saved with `xcrun notarytool store-credentials` (optional)
#
# Updates (all optional, all or none): the app checks ZPAREN_UPDATE_URL for a
# latest.json, and installs only archives signed with the key whose public half
# is ZPAREN_UPDATE_PUBKEY (from `npx tauri signer generate`).
#   ZPAREN_UPDATE_URL            where latest.json will be published (https)
#   ZPAREN_UPDATE_PUBKEY         the update key's public half
#   ZPAREN_UPDATE_DOWNLOAD       the URL the update archive will be published at
#   TAURI_SIGNING_PRIVATE_KEY    the private half (and TAURI_SIGNING_PRIVATE_KEY_PASSWORD)
set -euo pipefail
cd "$(dirname "$0")/.."

# The names from when ZParen was ZenLisp still work.
for v in SIGN_IDENTITY UPDATE_URL UPDATE_PUBKEY UPDATE_DOWNLOAD; do
  old=ZENLISP_$v new=ZPAREN_$v
  if [ -z "${!new:-}" ] && [ -n "${!old:-}" ]; then export "$new=${!old}"; fi
done

: "${ZPAREN_SIGN_IDENTITY:?set ZPAREN_SIGN_IDENTITY to a Developer ID Application identity (security find-identity -v -p codesigning)}"
export ZPAREN_SIGN_IDENTITY
if [ -n "${ZPAREN_UPDATE_URL:-}" ]; then
  : "${ZPAREN_UPDATE_PUBKEY:?updates need ZPAREN_UPDATE_PUBKEY}" "${ZPAREN_UPDATE_DOWNLOAD:?updates need ZPAREN_UPDATE_DOWNLOAD}"
  : "${TAURI_SIGNING_PRIVATE_KEY:?updates need TAURI_SIGNING_PRIVATE_KEY to sign the archive}"
fi

# The build gets no private key.
env -u TAURI_SIGNING_PRIVATE_KEY -u TAURI_SIGNING_PRIVATE_KEY_PASSWORD scripts/bundle-gpui.sh

app=target/gpui/ZParen.app
version=$(/usr/libexec/PlistBuddy -c "Print CFBundleShortVersionString" "$app/Contents/Info.plist")
dmg=target/gpui/ZParen_${version}_aarch64.dmg
scripts/sign.sh "$app" "$dmg"

echo "== checking signatures"
codesign -dv --verbose=2 "$app/Contents/Resources/sbcl/bin/sbcl" 2>&1 | grep -E "Authority=Developer ID|flags=.*runtime" || {
  echo "the bundled sbcl is not signed for distribution" >&2
  exit 1
}

if [ -n "${NOTARY_PROFILE:-}" ]; then
  echo "== notarizing $dmg"
  xcrun notarytool submit "$dmg" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$dmg"
  xcrun stapler staple "$app"
  spctl --assess --type execute --verbose=2 "$app"
  echo "== notarized: $dmg"
else
  echo "== signed, not notarized: set NOTARY_PROFILE to notarize"
  echo "   $app"
  echo "   $dmg"
fi

# After the ticket is on the app, so the archive has it too.
if [ -n "${ZPAREN_UPDATE_URL:-}" ]; then
  scripts/update-archive.sh "$app" "$version" "$ZPAREN_UPDATE_DOWNLOAD"
  echo "== update: publish target/gpui/ZParen.app.tar.gz at $ZPAREN_UPDATE_DOWNLOAD and target/gpui/latest.json at $ZPAREN_UPDATE_URL"
fi
