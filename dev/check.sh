#!/bin/sh
# SPDX-License-Identifier: LicenseRef-MOL-1.0
# Run the four CI checks in sequence, even if an earlier check fails.
set -eu
cd "$(dirname "$0")/.."
runtime=$(mktemp -d /tmp/orbit-check.XXXXXXXX)
trap 'rm -rf -- "$runtime"' EXIT
trap 'exit 1' HUP INT TERM
export XDG_RUNTIME_DIR="$runtime"
unset WAYLAND_DISPLAY WAYLAND_SOCKET DISPLAY ORBIT_SOCKET DBUS_SESSION_BUS_ADDRESS SSH_AUTH_SOCK

status=0
check() {
    printf '\n+ %s\n' "$*"
    "$@" || status=1
}

check cargo fmt --all --check
check cargo clippy --workspace --all-targets --locked -- -D warnings
check cargo test --workspace --locked --no-fail-fast
check cargo deny --locked check
exit "$status"
