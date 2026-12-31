#!/bin/bash
# Run on a fresh GitHub-hosted macOS runner. Never run build or test code with secrets.
set -euo pipefail
umask 077
: "${MAC_CERT_P12_BASE64:?Missing Developer ID Application certificate}"
: "${MAC_CERT_PASSWORD:?Missing certificate password}"
: "${ASC_KEY_BASE64:?Missing App Store Connect team API key}"
: "${ASC_KEY_ID:?Missing key ID}"
: "${ASC_ISSUER_ID:?Missing issuer ID}"
arch=${1:?Missing target architecture}
app="$PWD/dist/RD.app"
lipo "$app/Contents/MacOS/RD" -verify_arch "$arch"
codesign --verify --deep --strict "$app"
work=$(mktemp -d "${RUNNER_TEMP:?}/rd-sign.XXXXXXXX")
chain="$work/signing.keychain-db"
original=()
while IFS= read -r item; do
  original+=("$item")
done < <(security list-keychains -d user | sed -E 's/^[[:space:]]*"(.+)"$/\1/')
: "${original[0]:?Unable to read user keychains}"
cleanup() {
  security list-keychains -d user -s "${original[@]}" || echo "Could not restore keychain search list" >&2
  security delete-keychain "$chain" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT
printf %s "$MAC_CERT_P12_BASE64" | base64 -D > "$work/id.p12"
printf %s "$ASC_KEY_BASE64" | base64 -D > "$work/key.p8"
unset MAC_CERT_P12_BASE64 ASC_KEY_BASE64
password=$(openssl rand -hex 32)
security create-keychain -p "$password" "$chain"
security list-keychains -d user -s "$chain" "${original[@]}"
security set-keychain-settings -lut 7200 "$chain"
security unlock-keychain -p "$password" "$chain"
security import "$work/id.p12" -P "$MAC_CERT_PASSWORD" -k "$chain" -T /usr/bin/codesign
unset MAC_CERT_PASSWORD
rm "$work/id.p12"
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$chain" >/dev/null
identity=$(security find-identity -v -p codesigning "$chain" | awk '/"Developer ID Application: / {print $2}')
[[ "$identity" =~ ^[A-Fa-f0-9]{40}$ ]] || { echo 'Expected one valid Developer ID Application identity' >&2; exit 1; }
sign() {
  codesign --force --timestamp --keychain "$chain" --sign "$identity" "$@"
  codesign --verify --strict --verbose=2 "${!#}"
}
sign --options runtime "$app"
image="$work/RD.dmg"
bash packaging/macos/image.sh "$app" "$image"
sign "$image"
auth=(--key "$work/key.p8" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID")
xcrun notarytool submit "$image" "${auth[@]}" --wait --timeout 40m --output-format json > "$work/result.json"
cat "$work/result.json"
if [[ "$(plutil -extract status raw "$work/result.json")" != Accepted ]]; then
  xcrun notarytool log "$(plutil -extract id raw "$work/result.json")" "${auth[@]}" || true
  exit 1
fi
xcrun stapler staple "$image"
xcrun stapler validate "$image"
codesign --verify --strict "$image"
spctl --assess --type open --context context:primary-signature --verbose=4 "$image"
mv "$image" "dist/RD-$arch.dmg"
