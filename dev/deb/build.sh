#!/bin/sh
# SPDX-License-Identifier: LicenseRef-MOL-1.0
# Debian 13 build environment of the PinkStarOS desktop in an incus container.
# Sets everything up from nothing and builds; every step can run again.
#
#   dev/deb/build.sh [step ...]      (default: setup check package)
#
#   setup     container pinkstar-trixie (images:debian/13), read-only mount of
#             the repo at /src, user builder, build dependencies, rustup
#             toolchain of rust-toolchain.toml, cargo-deny, cargo-about
#   check     copy the repo to /build/src, cargo fetch, then release build,
#             tests, clippy, fmt and cargo-deny (target: /build/target)
#   package   all .debs (target: /build/target-deb), lintian; the packages
#             land in dist/deb/ of the repo
#   shell     interactive shell as builder in /build/src
#
# Environment: JOBS (default 3), PINKSTAR_DEB_VERSION, PINKSTAR_DEB_DATE,
# CONTAINER (default pinkstar-trixie).
#
# The host is not changed: incus has to be initialised already (storage pool
# and a managed bridge in the default profile).
set -eu

REPO=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
CT=${CONTAINER:-pinkstar-trixie}
IMAGE=images:debian/13
JOBS=${JOBS:-3}
BUILDER_UID=1000

log() { printf '\n=== %s\n' "$*"; }
as_root() { incus exec "$CT" -- "$@"; }
as_builder() {
    incus exec "$CT" --user "$BUILDER_UID" --group "$BUILDER_UID" \
        --env HOME=/home/builder --env JOBS="$JOBS" \
        --env PINKSTAR_DEB_VERSION="${PINKSTAR_DEB_VERSION:-}" \
        --env PINKSTAR_DEB_DATE="${PINKSTAR_DEB_DATE:-}" \
        --cwd /build/src -- "$@"
}

container() {
    if ! incus info "$CT" >/dev/null 2>&1; then
        log "Container $CT aus $IMAGE"
        incus launch "$IMAGE" "$CT"
    fi
    if ! incus info "$CT" | grep -q '^Status: RUNNING'; then
        incus start "$CT"
    fi
    # Wait for the network of the container (DHCP from the incus bridge).
    i=0
    until as_root getent hosts deb.debian.org >/dev/null 2>&1; do
        i=$((i + 1))
        [ $i -lt 60 ] || { echo "kein Netz im Container $CT" >&2; exit 1; }
        sleep 1
    done
    if ! incus config device get "$CT" src source >/dev/null 2>&1; then
        incus config device add "$CT" src disk source="$REPO" path=/src readonly=true
    fi
}

sync_src() {
    # A writable copy: build scripts and xtask-assets write into the tree.
    as_root sh -c 'mkdir -p /build && chown builder:builder /build'
    as_root rsync -a --delete --chown=builder:builder \
        --exclude /target --exclude /dist --exclude /.git /src/ /build/src/
}

setup() {
    container
    as_root sh -c 'command -v rsync >/dev/null || { apt-get update && apt-get install -y rsync; }'
    if ! as_root id builder >/dev/null 2>&1; then
        as_root useradd -m -u "$BUILDER_UID" -s /bin/bash builder
    fi
    sync_src
    log "Build-Abhängigkeiten"
    as_root env SRC=/build/src sh /build/src/dev/deb/inside.sh deps
    log "Toolchain"
    as_builder env SRC=/build/src sh /build/src/dev/deb/inside.sh toolchain
}

check() {
    container
    sync_src
    as_builder env SRC=/build/src CARGO_TARGET_DIR=/build/target \
        sh /build/src/dev/deb/inside.sh fetch check
}

package() {
    container
    sync_src
    as_builder env SRC=/build/src OUT=/build/debs CARGO_TARGET_DIR=/build/target-deb \
        sh /build/src/dev/deb/inside.sh fetch package
    rm -rf "$REPO/dist/deb"
    mkdir -p "$REPO/dist/deb"
    for f in $(as_root sh -c 'ls /build/debs'); do
        incus file pull "$CT/build/debs/$f" "$REPO/dist/deb/"
    done
    log "Pakete in $REPO/dist/deb"
    ls -l "$REPO/dist/deb"
}

shell() {
    container
    as_builder bash -l
}

[ $# -gt 0 ] || set -- setup check package
for step in "$@"; do
    case $step in
        setup | check | package | shell) "$step" ;;
        *) echo "unbekannter Schritt: $step" >&2; exit 2 ;;
    esac
done
