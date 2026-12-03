#!/bin/sh
# Try the Wayland side of Mimshel without leaving the X11 session: our
# compositor in a window (docs/compositor.md), inside it a second Mimshel
# service with only the menu bar, our terminal as a Wayland client and the
# same terminal as an X11 program through XWayland.
#
# Nothing of the real session is shared: the second service gets its own
# runtime, state and cache folders, its own copy of the config (dock,
# desktop, notifications and folder windows switched off) and its own D-Bus
# (dbus-run-session), so it does not compete with the running service for
# the tray, the global menu or notifications.
#
# Usage: tools/nested-session.sh [TARGET_DIR]   (default target/release)
# Close the compositor's window to end everything.
set -eu
R=${1:-$(dirname "$0")/../target/release}
R=$(cd "$R" && pwd)
# A fresh private folder each time: a fixed name in /tmp could be prepared
# by another user, and a second run deleted the first one's runtime folder.
N=$(mktemp -d "${TMPDIR:-/tmp}/mimshel-nested.XXXXXX")
mkdir -p "$N/rt" "$N/state" "$N/cache"
chmod 700 "$N/rt"
iso() {
    env XDG_RUNTIME_DIR="$N/rt" XDG_STATE_HOME="$N/state" XDG_CACHE_HOME="$N/cache" \
        MIMSHEL_CONFIG="$N/config.toml" "$@"
}
CONFIG=${MIMSHEL_CONFIG:-${SHELL_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/mimshel/config.toml}}
if [ -f "$CONFIG" ]; then
    cp -- "$CONFIG" "$N/config.toml"
fi
# The normal settings writer fills missing defaults and understands TOML.
iso "$R/mimshel" set --no-apply parts.desktop xfce
iso "$R/mimshel" set --no-apply parts.notify xfce
iso "$R/mimshel" set --no-apply parts.dock plank
iso "$R/mimshel" set --no-apply parts.folders thunar
# Hybrid laptops: only Mesa's EGL, so NVIDIA's driver is not loaded (and the
# dGPU not woken) for a compositor drawing on the integrated GPU.
MESA=/usr/share/glvnd/egl_vendor.d/50_mesa.json
[ -e "$MESA" ] && export __EGL_VENDOR_LIBRARY_FILENAMES="$MESA"
# dbus-run-session goes around the compositor, not between it and the
# shell: the compositor hands the shell's own connection (the one that may
# draw panels and lock the screen) to the command after --shell, and a
# wrapper there that starts other programs — as dbus-run-session starts the
# bus — would hand it to them too. `env` only sets variables and becomes
# the shell.
setsid dbus-run-session "$R/mimshel-compositor" --nested --shell \
    env -u DISPLAY XDG_RUNTIME_DIR="$N/rt" XDG_STATE_HOME="$N/state" \
    XDG_CACHE_HOME="$N/cache" MIMSHEL_CONFIG="$N/config.toml" \
    MIMSHEL_DEBUG_WAYLAND="${MIMSHEL_DEBUG_WAYLAND:-}" \
    "$R/mimshel" daemon --child > "$N/compositor.log" 2>&1 &
i=0
until grep -q '^WAYLAND_DISPLAY=' "$N/compositor.log" 2>/dev/null; do
    i=$((i + 1))
    [ "$i" -gt 50 ] && { echo "the compositor did not start:"; cat "$N/compositor.log"; exit 1; }
    sleep 0.1
done
WD=$(sed -n 's/^WAYLAND_DISPLAY=\([^ ]*\).*/\1/p' "$N/compositor.log")
XD=$(sed -n 's/.* DISPLAY=\(:[0-9]*\).*/\1/p' "$N/compositor.log")
RUNTIME=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
echo "inside: WAYLAND_DISPLAY=$WD DISPLAY=$XD; logs in $N"
sleep 2
iso env -u DISPLAY WAYLAND_DISPLAY="$RUNTIME/$WD" setsid "$R/mimshel" terminal \
    > "$N/term-wayland.log" 2>&1 &
if [ -n "$XD" ]; then
    iso env -u WAYLAND_DISPLAY DISPLAY="$XD" MIMSHEL_BACKEND=x11 setsid "$R/mimshel" terminal \
        > "$N/term-x11.log" 2>&1 &
fi
