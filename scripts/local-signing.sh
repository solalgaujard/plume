#!/bin/bash
# macOS, when you build Plume yourself: signs the built app with a signing identity of your own, created once
# in a keychain of its own. An unsigned (ad-hoc) app gets a new signature at every build, and macOS then asks
# again for the microphone and Accessibility permissions; with a stable identity they are kept.
#
#   scripts/local-signing.sh path/to/Plume.app
set -euo pipefail
APP="${1:?usage: scripts/local-signing.sh path/to/Plume.app}"
KEYCHAIN="$HOME/Library/Keychains/plume-signing.keychain-db"
PASSWORD="plume-local"
NAME="Plume Local Signing"

if ! { [ -f "$KEYCHAIN" ] && security find-certificate -c "$NAME" "$KEYCHAIN" >/dev/null 2>&1; }; then
  T=$(mktemp -d)
  openssl req -x509 -newkey rsa:2048 -sha256 -days 3650 -nodes -keyout "$T/key.pem" -out "$T/cert.pem" -subj "/CN=$NAME" \
    -addext "basicConstraints=critical,CA:false" -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" 2>/dev/null
  openssl pkcs12 -export -legacy -inkey "$T/key.pem" -in "$T/cert.pem" -out "$T/id.p12" -passout "pass:$PASSWORD" 2>/dev/null \
    || openssl pkcs12 -export -inkey "$T/key.pem" -in "$T/cert.pem" -out "$T/id.p12" -passout "pass:$PASSWORD"
  [ -f "$KEYCHAIN" ] || security create-keychain -p "$PASSWORD" "$KEYCHAIN"
  security set-keychain-settings "$KEYCHAIN"
  security unlock-keychain -p "$PASSWORD" "$KEYCHAIN"
  security import "$T/id.p12" -k "$KEYCHAIN" -P "$PASSWORD" -T /usr/bin/codesign >/dev/null
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$PASSWORD" "$KEYCHAIN" >/dev/null
  rm -rf "$T"
  echo "Signing identity created: $NAME"
fi

# codesign only looks in the keychains of the search list.
security unlock-keychain -p "$PASSWORD" "$KEYCHAIN"
if ! security list-keychains -d user | grep -q "plume-signing"; then
  security list-keychains -d user -s $(security list-keychains -d user | tr -d '"') "$KEYCHAIN"
fi
HASH=$(security find-identity -p codesigning "$KEYCHAIN" | awk -v name="$NAME" '$0 ~ name {print $2; exit}')
codesign --force --deep --sign "$HASH" "$APP"
codesign --verify --deep --strict "$APP" && echo "Signed and verified: $APP"
