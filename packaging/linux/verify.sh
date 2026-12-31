#!/usr/bin/env bash
# Run on a clean, disposable Ubuntu runner. Never replace an existing install.
set -euo pipefail
cd "$(dirname "$0")/../.."
previous=${1:-}
deb="./dist/RD-$(dpkg --print-architecture).deb"
if dpkg-query -W -f='${Status}' redis-desk 2>/dev/null | grep -q 'ok installed'; then
    echo "Please test in a clean VM" >&2
    exit 1
fi
version=$(dpkg-deb --field "$deb" Version)
test "$(dpkg-deb --field "$deb" Package)" = redis-desk
mkdir -p target
runtime=$(mktemp -d)
trap 'rm -rf "$runtime"' EXIT
export XDG_RUNTIME_DIR="$runtime"
unset WAYLAND_DISPLAY WAYLAND_SOCKET
upgrade_args=()
if [[ -n "$previous" ]]; then
    previous=$(realpath "$previous")
    test "$(dpkg-deb -f "$previous" Package)" = redis-desk
    old_version=$(dpkg-deb -f "$previous" Version)
    dpkg --compare-versions "$old_version" lt "$version"
    sudo apt-get install -y --no-install-recommends "$previous"
    test "$(dpkg-query -W -f='${Version}' redis-desk)" = "$old_version"
    dbus-run-session -- xvfb-run -a -s '-screen 0 1440x900x24' python3 tests/installed.py /usr/bin/redis-desk --seed "$runtime/profile"
    upgrade_args=(--upgrade "$runtime/profile")
fi
for pass in install reinstall; do
    sudo apt-get install -y --no-install-recommends --reinstall "$deb"
    test "$(dpkg-query -W -f='${Version}' redis-desk)" = "$version"
    cmp "${CARGO_TARGET_DIR:-target}/release/redis-desk" /usr/bin/redis-desk
    desktop-file-validate /usr/share/applications/redis-desk.desktop
    test -s /usr/share/icons/hicolor/scalable/apps/redis-desk.svg
    test -s /usr/share/icons/hicolor/256x256/apps/redis-desk.png
    ldd /usr/bin/redis-desk > target/rd-libs.log
    if grep -q 'not found' target/rd-libs.log; then cat target/rd-libs.log; exit 1; fi
    if [[ "$pass" == install ]]; then
        dbus-run-session -- xvfb-run -a -s '-screen 0 1440x900x24' python3 tests/installed.py /usr/bin/redis-desk --reconnect "${upgrade_args[@]}"
        if [[ -n "$previous" ]]; then echo "Verified upgrade from $old_version with existing profile"; fi
        echo "Verified install of RD $version on X11"
    else
        # A nested compositor provides input devices. Hide DISPLAY from RD so
        # it cannot silently fall back to X11 if the Wayland connection fails.
        dbus-run-session -- xvfb-run -a -s '-screen 0 1600x1000x24' bash packaging/linux/wayland.sh
        echo "Verified reinstall of RD $version on Wayland"
    fi
done
sudo dpkg --remove redis-desk
test ! -e /usr/bin/redis-desk
test ! -e /usr/share/applications/redis-desk.desktop
