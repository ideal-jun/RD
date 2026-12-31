#!/usr/bin/env bash
set -euo pipefail
weston --backend=x11-backend.so --socket=rd-test --width=1440 --height=900 \
    --idle-time=0 --no-config --renderer=pixman --log=target/weston.log &
compositor=$!
trap 'kill "$compositor" 2>/dev/null || true; wait "$compositor" || true' EXIT
for _ in {1..100}; do
    [[ -S "$XDG_RUNTIME_DIR/rd-test" ]] && break
    kill -0 "$compositor" 2>/dev/null || { cat target/weston.log; exit 1; }
    sleep .1
done
test -S "$XDG_RUNTIME_DIR/rd-test"
unset DISPLAY
export WAYLAND_DISPLAY=rd-test XDG_SESSION_TYPE=wayland
python3 tests/installed.py /usr/bin/redis-desk --reconnect
