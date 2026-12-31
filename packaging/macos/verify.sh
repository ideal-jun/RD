#!/bin/bash
# Mount read-only and test the installed copy outside the build tree.
set -euo pipefail
cd "$(dirname "$0")/../.."
app="$PWD/dist/RD.app"
image="$PWD/dist/RD-$(uname -m).dmg"
version=$(awk '/^\[workspace.package\]/{section=1;next} section && /^version = / {gsub(/"/,"",$3);print $3;exit}' Cargo.toml)
actual=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist")
if [[ -z "$version" || "$actual" != "$version" ]]; then
  echo "RD.app version mismatch: expected $version, found $actual" >&2
  exit 1
fi
mkdir -p target/packaging.noindex
work=$(mktemp -d "$PWD/target/packaging.noindex/rd-test.XXXXXXXX")
mounted=0
cleanup() {
  if (( mounted )); then hdiutil detach "$work/volume" || return 1; fi
  rm -rf "$work"
}
trap cleanup EXIT
mkdir "$work/volume"
hdiutil verify "$image"
hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$work/volume" "$image"
mounted=1
diff -qr "$app" "$work/volume/RD.app"
test "$(readlink "$work/volume/Applications")" = /Applications
if [[ $# -gt 0 ]]; then
  ditto "$1" "$work/RD.app"
  codesign --verify --deep --strict "$work/RD.app"
  python3 tests/installed.py "$work/RD.app/Contents/MacOS/RD" --seed "$work/home"
  mv "$work/RD.app" "$work/previous"
fi
ditto "$work/volume/RD.app" "$work/RD.app"
codesign --verify --deep --strict "$work/RD.app"
cmp "$work/RD.app/Contents/Resources/RD.icns" assets/RD.icns
if [[ -d "$work/home" ]]; then
  python3 tests/installed.py "$work/RD.app/Contents/MacOS/RD" --upgrade "$work/home" --reconnect
else
  python3 tests/installed.py "$work/RD.app/Contents/MacOS/RD" --reconnect
fi
echo "Verified RD $version for $(uname -m)"
