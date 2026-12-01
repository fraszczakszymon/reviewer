#!/bin/bash
# Makes the key that signs Reviewer's updates. Run it once, ever (README: "Releasing").
#
# The private key and its password (random) go into the login Keychain, as two passwords of the
# service `reviewer-updater`: accounts `private-key` and `password`. scripts/release.sh reads them
# from there. The public key goes into src-tauri/tauri.conf.json: every build carries it, and
# installs only updates that it verifies. Nothing secret is printed or left on disk.
#
# Keep a copy of both somewhere safe, like a password manager. The login Keychain doesn't sync
# through iCloud, and without the key, no installed Reviewer accepts another update (each would
# need the next version installed by hand).
#
# Usage: scripts/updater-key.sh        (UPDATER_KEY=<service> for another Keychain service)
set -euo pipefail
cd "$(dirname "$0")/.."

SERVICE="${UPDATER_KEY:-reviewer-updater}"
CONFIG="src-tauri/tauri.conf.json"

die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }

if security find-generic-password -s "$SERVICE" -a private-key >/dev/null 2>&1; then
  die "the Keychain already has an update key ($SERVICE). A new one would stop installed copies from accepting updates. If you really mean to replace it, delete both first:
  security delete-generic-password -s $SERVICE -a private-key
  security delete-generic-password -s $SERVICE -a password"
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

PASSWORD=$(openssl rand -base64 32)
npx --no-install tauri signer generate --ci --password "$PASSWORD" --write-keys "$TMP/reviewer.key" >/dev/null
security add-generic-password -s "$SERVICE" -a private-key -l "Reviewer update signing key" \
  -w "$(cat "$TMP/reviewer.key")"
security add-generic-password -s "$SERVICE" -a password -l "Reviewer update signing key password" \
  -w "$PASSWORD"

# Only the value changes, so the file keeps its formatting.
node -e '
  const fs = require("fs");
  const [file, pubkey] = process.argv.slice(1);
  const text = fs.readFileSync(file, "utf8");
  const next = text.replace(/("pubkey":\s*)"[^"]*"/, (_, key) => key + JSON.stringify(pubkey));
  if (next === text) throw new Error(`no "pubkey" in ${file}`);
  fs.writeFileSync(file, next);
' "$CONFIG" "$(cat "$TMP/reviewer.key.pub")"

cat <<EOF
The update key is in the Keychain ($SERVICE), and its public key in $CONFIG: commit it.

Now keep a copy of the key and its password somewhere safe, like a password manager. Each of these
copies one to the clipboard:
  security find-generic-password -s $SERVICE -a private-key -w | pbcopy
  security find-generic-password -s $SERVICE -a password -w | pbcopy
On another Mac, put them back with:
  security add-generic-password -s $SERVICE -a private-key -w '<key>'
  security add-generic-password -s $SERVICE -a password -w '<password>'
EOF
