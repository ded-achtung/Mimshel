#!/usr/bin/env bash
# Run a transfer-window test on a display allocated by Xvfb itself.
set -eu

dir=$(mktemp -d)
server=
cleanup() {
    if [[ -n $server ]]; then
        kill "$server" 2>/dev/null || true
        wait "$server" 2>/dev/null || true
    fi
    rm -rf -- "$dir"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

export XAUTHORITY="$dir/Xauthority"
touch "$XAUTHORITY"
cookie=$(mcookie)
# Xvfb reads the cookie at startup. Clients need it under the chosen display.
xauth add :0 . "$cookie"
coproc XVFB { exec "${MIMSHEL_TEST_XVFB:-Xvfb}" -displayfd 1 -screen 0 1024x768x24 -nolisten tcp -auth "$XAUTHORITY"; }
server=$!
if ! IFS= read -r -t 10 display <&"${XVFB[0]}" || [[ ! $display =~ ^[0-9]+$ ]]; then
    echo "Xvfb did not report a ready display" >&2
    exit 1
fi
export DISPLAY=":$display"
xauth add "$DISPLAY" . "$cookie"
timeout 30s "$@"
