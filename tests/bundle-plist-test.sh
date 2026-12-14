#!/bin/sh
# scripts/bundle-app.sh's plist() generator: valid XML for the main app and helper bundles,
# required TCC privacy usage descriptions (including NSBluetoothAlwaysUsageDescription for
# WebAuthn/passkey sign-in in browser tabs) present and non-empty on the main app, and omitted
# on LSUIElement helper bundles. Under a second; run by ./build.sh test.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
T=$(mktemp -d "${TMPDIR:-/tmp}/bundle-plist-test.XXXXXX")
trap 'rm -rf "$T"' EXIT

PLIST_FN=$(sed -n '/^plist() {/,/^}/p' "$ROOT/scripts/bundle-app.sh")
[ -n "$PLIST_FN" ] || { echo "bundle-plist-test: plist() not found in scripts/bundle-app.sh" >&2; exit 1; }
eval "$PLIST_FN"
# the bundle id since the flip (docs/DEVELOPING.md "The rename"; UPDATE_BUNDLE_ID)
grep -qx 'ID=dev.deckhand.app' "$ROOT/scripts/bundle-app.sh" ||
  { echo "bundle-plist-test: scripts/bundle-app.sh's ID is not dev.deckhand.app" >&2; exit 1; }

MIN=14.0
APP_PLIST="$T/Info.plist"
HELPER_PLIST="$T/Helper-Info.plist"

plist "$APP_PLIST" Deckhand dev.deckhand.app Deckhand
plist "$HELPER_PLIST" "Deckhand Helper" dev.deckhand.app.helper "Deckhand Helper" ui_element

plutil -lint -s "$APP_PLIST" || { echo "bundle-plist-test: invalid main Info.plist" >&2; exit 1; }
plutil -lint -s "$HELPER_PLIST" || { echo "bundle-plist-test: invalid helper Info.plist" >&2; exit 1; }

PB=/usr/libexec/PlistBuddy

for key in \
  NSCameraUsageDescription \
  NSMicrophoneUsageDescription \
  NSLocationUsageDescription \
  NSLocationWhenInUseUsageDescription \
  NSBluetoothAlwaysUsageDescription \
  NSDesktopFolderUsageDescription \
  NSDocumentsFolderUsageDescription \
  NSDownloadsFolderUsageDescription \
  NSRemovableVolumesUsageDescription \
  NSNetworkVolumesUsageDescription; do
  val=$($PB -c "Print :$key" "$APP_PLIST" 2>/dev/null || true)
  if [ -z "$val" ]; then
    echo "bundle-plist-test: main Info.plist missing or empty $key" >&2
    exit 1
  fi
done

if $PB -c "Print :NSBluetoothAlwaysUsageDescription" "$HELPER_PLIST" >/dev/null 2>&1; then
  echo "bundle-plist-test: helper Info.plist should not declare NSBluetoothAlwaysUsageDescription" >&2
  exit 1
fi
ui=$($PB -c "Print :LSUIElement" "$HELPER_PLIST" 2>/dev/null || true)
if [ "$ui" != "true" ]; then
  echo "bundle-plist-test: helper Info.plist missing LSUIElement=true (got '$ui')" >&2
  exit 1
fi

echo "bundle-plist-test: ok"
