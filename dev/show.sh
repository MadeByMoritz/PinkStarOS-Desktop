#!/bin/sh
# Build the compositor, start it on VT 7 of the built-in screen and open a
# few test windows. Returns immediately; dev/stop.sh ends it again.
set -eu
. "$(dirname -- "$0")/env.sh"

cd "$REPO"
cargo build --release --bin pinkstar-comp --bin pinkstarctl --bin pinkstar-panel --bin pinkstar-notifyd --bin pinkstar-files --bin pinkstar-settings --bin komet

install_dev_fonts
install_dev_desktop_files
sudo_auth
"$REPO/dev/stop.sh" --keep-vt
mkdir -p "$RUN_DIR"
: >"$LOG_FILE"

# openvt switches to VT 7 before the compositor starts, so seatd hands that
# VT to it. runuser drops back to the calling user with its groups (video
# and render, see dev/README.md). The wrapper shell stores its PID and
# replaces itself with the compositor, so the PID file names the compositor.
sudo openvt -c "$DEV_VT" -s -f -- runuser -u "$(id -un)" -- env -i \
    HOME="$HOME" USER="$(id -un)" LOGNAME="$(id -un)" \
    PATH="$REPO/target/release:/usr/local/bin:/usr/bin:/bin" LANG="${LANG:-C.UTF-8}" \
    XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" XDG_SESSION_TYPE=wayland \
    DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus" \
    XDG_CURRENT_DESKTOP=PinkStarOS XDG_SESSION_DESKTOP=PinkStarOS \
    XCURSOR_THEME=PinkStarOS XCURSOR_SIZE=24 \
    LIBSEAT_BACKEND=seatd RUST_LOG="${RUST_LOG:-info}" \
    sh -c 'echo $$ >"$1"; exec "$2" >>"$3" 2>&1' sh "$PID_FILE" "$COMP" "$LOG_FILE"

# Wait for the IPC socket.
i=0
until PINKSTAR_SOCKET="$RUN_DIR/comp.sock" "$CTL" state >/dev/null 2>&1; do
    i=$((i + 1))
    pid=$(cat "$PID_FILE" 2>/dev/null || true)
    if [ $i -gt 150 ] || { [ -n "$pid" ] && [ ! -d "/proc/$pid" ]; }; then
        echo "Compositor startet nicht, siehe $LOG_FILE" >&2
        tail -n 20 "$LOG_FILE" >&2
        exit 1
    fi
    sleep 0.1
done

ctl() { PINKSTAR_SOCKET="$RUN_DIR/comp.sock" "$CTL" "$@"; }
# The shell: panel with start menu. Each part is restarted when it ends, so
# a crash of the shell never takes the windows with it.
# The notification and on-screen display service is kept alive the same way.
for part in pinkstar-notifyd pinkstar-panel; do
    bin="$REPO/target/release/$part"
    if [ -x "$bin" ]; then
        # The loop ends with the compositor, so nothing is left behind.
        ctl action spawn sh -c "while kill -0 $(dev_pid) 2>/dev/null; do '$bin'; sleep 1; done"
    fi
done
# Test windows in Komet, the desktop's own terminal; foot only stands in
# when Komet was not built.
KOMET="$REPO/target/release/komet"
term() {
    title=$1
    shift
    if [ -x "$KOMET" ]; then
        ctl action spawn "$KOMET" --title "$title" -e "$@"
    else
        ctl action spawn foot -c "$FOOT_CONFIG" --title "$title" -e "$@"
    fi
}
term "Willkommen" sh -c "printf '\n  PinkStarOS Desktop\n\n  Super+Enter  Terminal\n  Super+T      Kacheln an/aus\n  Super+Pfeile Fokus\n  Titelleiste ziehen: verschieben\n  Strg+Alt+F1  Textkonsole\n\n'; exec sh"
sleep 0.3
term "System" sh -c "uname -sr; echo; date; echo; exec sh"
sleep 0.3
term "Speicher" sh -c "free -h; echo; df -h /; exec sh"
echo "pinkstar-comp läuft auf VT $DEV_VT (PID $(dev_pid)), Log: $LOG_FILE"
