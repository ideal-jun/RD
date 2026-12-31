#!/bin/bash
set -euo pipefail
app=${1:?Expected RD.app}
work=$(mktemp -d "${TMPDIR:-/tmp}/rd-image.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/volume"
ditto "$app" "$work/volume/RD.app"
ln -s /Applications "$work/volume/Applications"
# Leave room for disk metadata and build the new image before replacing the last one.
size_mb=$(( $(du -sk "$work/volume" | cut -f1) / 1024 + 64 ))
hdiutil create -fs HFS+ -size "${size_mb}m" -volname "RD" -srcfolder "$work/volume" -format ULMO "$2"
hdiutil verify "$2"
