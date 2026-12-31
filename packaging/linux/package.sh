#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
[[ $(uname -s) == Linux ]] || { echo "Build the Debian package on Linux" >&2; exit 1; }
cargo build --locked --release
mkdir -p dist
stage="$(mktemp -d dist/.rd-build.XXXXXXXX)"
trap 'rm -rf "$stage"' EXIT
root="$stage/debian/redis-desk"
binary="${CARGO_TARGET_DIR:-target}/release/redis-desk"
install -Dm755 "$binary" "$root/usr/bin/redis-desk"
install -Dm644 assets/redis-desk.png "$root/usr/share/icons/hicolor/256x256/apps/redis-desk.png"
install -Dm644 assets/RD.svg "$root/usr/share/icons/hicolor/scalable/apps/redis-desk.svg"
install -d "$root/usr/share/applications" "$root/DEBIAN"
cat > "$root/usr/share/applications/redis-desk.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=RD
GenericName=Redis Client
Exec=redis-desk
Icon=redis-desk
Categories=Development;Database;
Terminal=false
DESKTOP
arch="$(dpkg --print-architecture)"
version=$(awk '/^\[workspace.package\]/{section=1;next} section && /^version = / {gsub(/"/,"",$3);print $3;exit}' Cargo.toml)
test -n "$version"
# Let dpkg discover minimum versions for the libraries actually linked.
# GPUI also loads the graphics stack at runtime.
touch "$stage/debian/control"
deps=$(cd "$stage" && dpkg-shlibdeps -O -edebian/redis-desk/usr/bin/redis-desk | sed -n 's/^shlibs:Depends=//p')
test -n "$deps"
for lib in libxkbcommon-x11-0 libwayland-client0 libvulkan1 libegl1 libxcb1 libfontconfig1; do
    [[ ", $deps, " == *", $lib,"* || ", $deps, " == *", $lib ("* ]] || deps+=", $lib"
done
cat > "$root/DEBIAN/control" <<CONTROL
Package: redis-desk
Version: $version
Section: devel
Priority: optional
Architecture: $arch
Maintainer: RD contributors
Depends: $deps
Recommends: gnome-keyring, fonts-noto-cjk
Description: RD desktop client for Redis data and monitoring
CONTROL
chmod 755 "$root"
deb="$stage/RD-$arch.deb"
dpkg-deb -Zxz -z9 --threads-max=2 --root-owner-group --build "$root" "$deb"
test "$(dpkg-deb -f "$deb" Version)" = "$version"
test "$(dpkg-deb -f "$deb" Architecture)" = "$arch"
dpkg-deb --fsys-tarfile "$deb" | tar -xOf - ./usr/bin/redis-desk | cmp - "$binary"
mv -f "$deb" "dist/RD-$arch.deb"
