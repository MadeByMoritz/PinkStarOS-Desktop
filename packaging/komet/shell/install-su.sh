#!/bin/sh
# SPDX-License-Identifier: LicenseRef-MOL-1.0
# Run as root on Debian. No shell is restarted.
set -eu
[ "$(id -u)" = 0 ] || exit 1
rc=/etc/bash.bashrc
hook=/usr/local/share/orbit/komet-su.bash
line='if [ -n "${BASH_VERSION:-}" ] && [ -r /usr/local/share/orbit/komet-su.bash ]; then . /usr/local/share/orbit/komet-su.bash; fi # orbit-komet-su'
case "${1-install}" in
install)
    src=$(dirname "$0")/su.bash
    bash -n "$src"
    install -D -o root -g root -m 0644 "$src" "$hook"
    if ! grep -Fxq "$line" "$rc"; then
        cp -an "$rc" /etc/bash.bashrc.before-orbit-komet
        printf '\n%s\n' "$line" >> "$rc"
    fi
    ;;
remove)
    sed -i '/ # orbit-komet-su$/d' "$rc"
    rm -f "$hook"
    ;;
*) exit 2;;
esac
bash -n "$rc"
