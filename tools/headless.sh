# Sourced, not run: a KWin with no monitor, for measuring and screenshots without a window on
# the desktop. It runs in a session bus of its own, without the desktop's variables, and with
# config, data and state folders of its own: a KWin (or spectacle, or kscreen-doctor) given the
# real ones writes its outputs, tiling and last-saved paths into them.
#
#   . tools/headless.sh
#   headless_start NAME 2560x1600 1.25    # then $HEADLESS_SOCKET, $HEADLESS_KWIN (pid)
#   WAYLAND_DISPLAY=$HEADLESS_SOCKET some-client &
#   headless_env spectacle -b -n -a -o out.png
#   headless_stop

headless_start() { # name, physical WIDTHxHEIGHT, scale
    HEADLESS_SOCKET=$1
    HEADLESS_DIR=$(mktemp -d)
    mkdir -p "$HEADLESS_DIR/config" "$HEADLESS_DIR/data" "$HEADLESS_DIR/state"
    env -u WAYLAND_DISPLAY -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS \
        XDG_CONFIG_HOME="$HEADLESS_DIR/config" XDG_DATA_HOME="$HEADLESS_DIR/data" XDG_STATE_HOME="$HEADLESS_DIR/state" \
        setsid dbus-run-session -- sh -c 'printf "%s" "$DBUS_SESSION_BUS_ADDRESS" > "$0" && exec kwin_wayland --virtual --width "$1" --height "$2" --socket "$3" --no-lockscreen --no-global-shortcuts --no-kactivities' \
        "$HEADLESS_DIR/bus" "${2%x*}" "${2#*x}" "$HEADLESS_SOCKET" > "$HEADLESS_DIR/kwin.log" 2>&1 &
    for _ in $(seq 1 100); do [ -S "$XDG_RUNTIME_DIR/$HEADLESS_SOCKET" ] && [ -s "$HEADLESS_DIR/bus" ] && break; sleep 0.1; done
    HEADLESS_KWIN=$(pgrep -f "^kwin_wayland --virtual.*--socket $HEADLESS_SOCKET " | head -1)
    if [ -z "$HEADLESS_KWIN" ]; then
        echo "KWin didn't start:" >&2
        cat "$HEADLESS_DIR/kwin.log" >&2
        return 1
    fi
    # `--scale` is for KWin's windowed mode only; a virtual output takes its scale this way.
    if [ "$3" != 1 ]; then
        output=$(headless_env kscreen-doctor -o 2>/dev/null | sed 's/\x1b\[[0-9;]*m//g' | awk '/^Output:/ { print $3; exit }')
        headless_env kscreen-doctor "output.$output.scale.$3" > /dev/null 2>&1
    fi
}

headless_env() { # command...: run in the headless session
    env -u DISPLAY XDG_CONFIG_HOME="$HEADLESS_DIR/config" XDG_DATA_HOME="$HEADLESS_DIR/data" XDG_STATE_HOME="$HEADLESS_DIR/state" \
        DBUS_SESSION_BUS_ADDRESS="$(cat "$HEADLESS_DIR/bus")" WAYLAND_DISPLAY="$HEADLESS_SOCKET" QT_QPA_PLATFORM=wayland "$@"
}

headless_stop() {
    # KWin, not dbus-run-session: killing that alone leaves KWin running.
    [ -z "$HEADLESS_KWIN" ] || kill "$HEADLESS_KWIN" 2>/dev/null
    HEADLESS_KWIN=
    [ -z "$HEADLESS_DIR" ] || rm -rf "$HEADLESS_DIR"
    HEADLESS_DIR=
}
