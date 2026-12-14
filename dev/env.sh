# shellcheck shell=sh
# Shared settings of the dev scripts. Sourced, not executed.

REPO=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
export PATH="$HOME/.cargo/bin:$PATH"

# Link with mold when it is installed; the flags must match between
# builds, otherwise cargo rebuilds everything.
if command -v mold >/dev/null 2>&1 && command -v clang >/dev/null 2>&1; then
    export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=clang
    export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C link-arg=-fuse-ld=mold"
fi

: "${XDG_RUNTIME_DIR:=/run/user/$(id -u)}"
export XDG_RUNTIME_DIR
RUN_DIR="$XDG_RUNTIME_DIR/pinkstaros"
PID_FILE="$RUN_DIR/dev.pid"
LOG_FILE="$RUN_DIR/dev.log"
COMP="$REPO/target/release/pinkstar-comp"
CTL="$REPO/target/release/pinkstarctl"
DEV_VT=7

# Ask for the sudo password once. Without a terminal it is read from stdin.
sudo_auth() {
    if [ -t 0 ]; then
        sudo -v
    else
        sudo -S -p '' -v
    fi
}

# PID of the running dev instance, if the PID file points to a live
# pinkstar-comp process (never matched by name, only by the saved PID).
dev_pid() {
    [ -f "$PID_FILE" ] || return 1
    pid=$(cat "$PID_FILE")
    [ -n "$pid" ] && [ -r "/proc/$pid/comm" ] || return 1
    [ "$(cat "/proc/$pid/comm")" = "pinkstar-comp" ] || return 1
    echo "$pid"
}

FOOT_CONFIG="$REPO/dev/foot.ini"

# Make the Moritz fonts known to fontconfig for the dev session, so that
# foot and other clients use them. Only the user's font directory and a
# conf.d entry are touched.
install_dev_fonts() {
    fonts="${XDG_DATA_HOME:-$HOME/.local/share}/fonts/pinkstaros"
    confd="${XDG_CONFIG_HOME:-$HOME/.config}/fontconfig/conf.d"
    mkdir -p "$fonts" "$confd"
    changed=0
    for f in "$REPO"/assets/fonts/*.ttf "$REPO/assets/fonts/MOL1.0.txt"; do
        if ! cmp -s "$f" "$fonts/$(basename "$f")"; then
            cp "$f" "$fonts/"
            changed=1
        fi
    done
    if ! cmp -s "$REPO/assets/fonts/60-moritz-fonts.conf" "$confd/60-moritz-fonts.conf"; then
        cp "$REPO/assets/fonts/60-moritz-fonts.conf" "$confd/"
        changed=1
    fi
    if [ $changed -eq 1 ] && command -v fc-cache >/dev/null 2>&1; then
        fc-cache -f "$fonts" >/dev/null 2>&1 || true
    fi
}
