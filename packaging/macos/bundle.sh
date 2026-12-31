#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
export PATH="$HOME/.cargo/bin:$PATH"
profile=${1:-release}
arch=${3:-$(uname -m)}
mkdir -p target/packaging.noindex dist
work="$(mktemp -d target/packaging.noindex/rd-bundle.XXXXXXXX)"
trap 'rm -rf "$work"' EXIT
app="$work/RD.app"
binary="${CARGO_TARGET_DIR:-target}/$profile/redis-desk"
build_args=(--locked)
case "$profile" in
debug) ;;
release) build_args+=(--release) ;;
*) exit 2 ;;
esac
if [[ "$arch" != "$(uname -m)" ]]; then
  # Never replace the local default RD.app with a foreign-architecture build.
  [[ ${2:-} == dmg ]] || { echo 'Cross builds require dmg' >&2; exit 2; }
  case "$arch" in
    arm64) target=aarch64-apple-darwin ;;
    x86_64) target=x86_64-apple-darwin ;;
    *) exit 2 ;;
  esac
  build_args+=(--target "$target")
  binary="${CARGO_TARGET_DIR:-target}/$target/$profile/redis-desk"
fi
cargo build "${build_args[@]}"
lipo "$binary" -verify_arch "$arch"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m644 assets/RD.icns "$app/Contents/Resources/RD.icns"
cp packaging/macos/Info.plist "$app/Contents/"
install -m755 "$binary" "$app/Contents/MacOS/RD"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
if [[ ${2:-} == dmg ]]; then
  mkdir "$work/volume"
  ditto "$app" "$work/volume/RD.app"
  ln -s /Applications "$work/volume/Applications"
  # Leave room for disk metadata and build the new image before replacing the last one.
  size_mb=$(( $(du -sk "$work/volume" | cut -f1) / 1024 + 64 ))
  hdiutil create -fs HFS+ -size "${size_mb}m" -volname "RD" -srcfolder "$work/volume" -format ULMO "$work/RD.dmg"
  hdiutil verify "$work/RD.dmg"
  mv -f "$work/RD.dmg" "dist/RD-$arch.dmg"
fi
if [[ "$arch" == "$(uname -m)" ]]; then
  # Avoid writing through an executable that is still mapped by a running RD.
  if [[ -d dist/RD.app ]]; then mv dist/RD.app "$work/previous"; fi
  if ! mv "$app" dist/RD.app; then
    if [[ -d "$work/previous" ]]; then mv "$work/previous" dist/RD.app; fi
    exit 1
  fi
fi
