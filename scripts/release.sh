#!/bin/bash
# Builds a signed and notarized Reviewer.dmg for a release (README: "Releasing").
#
# Needs, once per Mac:
#   - a "Developer ID Application" certificate (with its private key) in the login keychain;
#   - a notarytool profile in the Keychain, by default `reviewer-notary`:
#       xcrun notarytool store-credentials reviewer-notary --apple-id <Apple ID> --team-id <Team ID>
# No secret lives in this repository or in the environment: notarytool reads the profile from
# the Keychain.
#
# Steps: check that the third-party licenses Settings lists match the dependencies -> build
# Reviewer.app signed with the Developer ID (hardened runtime) -> notarize it and staple the
# ticket (so a first launch works offline) -> put it in a disk image with a link to
# /Applications -> sign, notarize and staple the image -> check both as Gatekeeper will. The
# result is target/release-dmg/<version>/Reviewer.dmg: that name, because the page's download
# link is .../releases/latest/download/Reviewer.dmg. The page's download buttons get the version.
#
# Usage: scripts/release.sh            (NOTARY_PROFILE=<name> to use another profile)
set -euo pipefail
cd "$(dirname "$0")/.."

PROFILE="${NOTARY_PROFILE:-reviewer-notary}"
VERSION=$(node -p "require('./src-tauri/tauri.conf.json').version")
OUT="target/release-dmg/$VERSION"
APP="target/release/bundle/macos/Reviewer.app"
LICENSES="src/generated/third-party-licenses.json"

step() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }

# Submits a file for notarization and waits; fails with Apple's log unless it was accepted.
notarize() {
  local file="$1" result id status
  result=$(xcrun notarytool submit "$file" --keychain-profile "$PROFILE" --wait --output-format json)
  id=$(printf '%s' "$result" | sed -n 's/.*"id" *: *"\([^"]*\)".*/\1/p')
  status=$(printf '%s' "$result" | sed -n 's/.*"status" *: *"\([^"]*\)".*/\1/p')
  echo "Submission $id: $status"
  if [ "$status" != "Accepted" ]; then
    [ -n "$id" ] && xcrun notarytool log "$id" --keychain-profile "$PROFILE" || true
    die "notarization of $(basename "$file") was not accepted"
  fi
}

step "Checks"
[ -z "$(git status --porcelain)" ] || die "commit or stash your changes first: a release is built from a commit"
# Settings › About lists the licenses of the third-party code that ships; they must match the
# dependencies this release is built from.
node scripts/third-party-licenses.mjs || die "couldn't list the third-party licenses (see above)"
[ -z "$(git status --porcelain -- "$LICENSES")" ] ||
  die "the dependencies changed since $LICENSES was generated: review and commit the regenerated file, then run the release again"
IDENTITY=$(security find-identity -v -p codesigning |
  sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -1)
[ -n "$IDENTITY" ] || die "no \"Developer ID Application\" certificate in the keychain"
xcrun notarytool history --keychain-profile "$PROFILE" >/dev/null ||
  die "the notarytool profile \"$PROFILE\" doesn't work (xcrun notarytool store-credentials …)"
echo "Version $VERSION, commit $(git rev-parse --short HEAD)"
echo "Signing as $IDENTITY"

step "Building Reviewer.app, signed"
rm -rf "$OUT" && mkdir -p "$OUT"
APPLE_SIGNING_IDENTITY="$IDENTITY" npm run tauri build -- --bundles app
codesign --verify --deep --strict --verbose=2 "$APP"
# Read into a variable: piping into `grep -q` would cut codesign off and fail under pipefail.
signature=$(codesign -dv "$APP" 2>&1)
[[ "$signature" == *"(runtime)"* ]] || die "the app isn't signed with the hardened runtime"

step "Notarizing Reviewer.app"
ditto -c -k --keepParent "$APP" "$OUT/Reviewer.zip"
notarize "$OUT/Reviewer.zip"
rm "$OUT/Reviewer.zip"
xcrun stapler staple "$APP"

step "Making Reviewer.dmg"
STAGING="$OUT/staging"
mkdir -p "$STAGING"
ditto "$APP" "$STAGING/Reviewer.app"
ln -s /Applications "$STAGING/Applications"
hdiutil create -volname "Reviewer" -srcfolder "$STAGING" -ov -format UDZO "$OUT/Reviewer.dmg" >/dev/null
rm -rf "$STAGING"
codesign --sign "$IDENTITY" --timestamp "$OUT/Reviewer.dmg"

step "Notarizing Reviewer.dmg"
notarize "$OUT/Reviewer.dmg"
xcrun stapler staple "$OUT/Reviewer.dmg"

step "Checking as Gatekeeper will"
spctl --assess --type execute --verbose=2 "$APP"
spctl --assess --type open --context context:primary-signature --verbose=2 "$OUT/Reviewer.dmg"
xcrun stapler validate "$APP"
xcrun stapler validate "$OUT/Reviewer.dmg"

step "The page's download buttons say $VERSION"
sed -i '' "s|<span data-version>[^<]*</span>|<span data-version>$VERSION</span>|g" docs/index.html
git diff --quiet docs/index.html || echo "docs/index.html changed: commit it with the release."

step "Done"
ls -lh "$OUT/Reviewer.dmg"
echo "Publish it (needs your go-ahead):"
echo "  gh release create v$VERSION $OUT/Reviewer.dmg --title \"Reviewer $VERSION\" --notes \"…\""
