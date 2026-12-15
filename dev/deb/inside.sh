#!/bin/sh
# SPDX-License-Identifier: LicenseRef-MOL-1.0
# Build steps that run inside Debian 13 (the incus container of
# dev/deb/build.sh or the debian:trixie job of .github/workflows/packages.yml).
#
#   inside.sh deps                 apt: build dependencies and packaging tools (root)
#   inside.sh toolchain            rustup with the toolchain of rust-toolchain.toml,
#                                  cargo-deny and cargo-about (as the build user)
#   inside.sh check                release build, tests, clippy, fmt, cargo-deny
#   inside.sh fetch                download all crates of Cargo.lock (the only
#                                  network access of a build)
#   inside.sh package              generate debian/, build all .debs offline, lintian
#
# Environment:
#   SRC          source tree to build in (default: the repo this script is in)
#   OUT          where the .debs end up (default: $SRC/../debs)
#   JOBS         parallel jobs for cargo (default 3)
#   CARGO_TARGET_DIR  target directory (default: $SRC/target)
#   WORK         build directory of `package` (default: $HOME/deb-work)
#   PINKSTAR_DEB_VERSION  package version (default: workspace version)
set -eu

SRC=${SRC:-$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)}
OUT=${OUT:-$(dirname -- "$SRC")/debs}
JOBS=${JOBS:-3}
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TERM_COLOR=${CARGO_TERM_COLOR:-never}

# Pinned like in ci.yml.
CARGO_DENY_VERSION=0.22.3
CARGO_DENY_SHA256=f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c
CARGO_ABOUT_VERSION=0.9.3

log() { printf '\n==> %s\n' "$*"; }

# Everything apt has to provide. The library list mirrors Build-Depends in
# packaging/deb/control/source, which `apt-get build-dep` reads afterwards.
deps() {
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y --no-install-recommends \
        ca-certificates curl git rsync jq xz-utils \
        build-essential fakeroot dpkg-dev devscripts lintian
    "$SRC/dev/deb/gen-debian.sh" --control-only "$SRC" /tmp/pinkstar-control/debian
    apt-get build-dep -y /tmp/pinkstar-control
    rm -rf /tmp/pinkstar-control
}

toolchain() {
    if ! command -v rustup >/dev/null 2>&1; then
        log "rustup"
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
            | sh -s -- -y --profile minimal --default-toolchain none --no-modify-path
    fi
    log "Toolchain aus rust-toolchain.toml"
    (cd "$SRC" && rustup show active-toolchain >/dev/null 2>&1 || rustup toolchain install)
    (cd "$SRC" && rustup show active-toolchain)
    if ! cargo deny --version 2>/dev/null | grep -q "$CARGO_DENY_VERSION"; then
        log "cargo-deny $CARGO_DENY_VERSION"
        tmp=$(mktemp -d)
        curl -sSfL -o "$tmp/deny.tar.gz" \
            "https://github.com/EmbarkStudios/cargo-deny/releases/download/${CARGO_DENY_VERSION}/cargo-deny-${CARGO_DENY_VERSION}-x86_64-unknown-linux-musl.tar.gz"
        echo "${CARGO_DENY_SHA256}  $tmp/deny.tar.gz" | sha256sum -c -
        tar xzf "$tmp/deny.tar.gz" --strip-components=1 -C "$HOME/.cargo/bin" \
            "cargo-deny-${CARGO_DENY_VERSION}-x86_64-unknown-linux-musl/cargo-deny"
        rm -rf "$tmp"
    fi
    if ! cargo about --version 2>/dev/null | grep -q "$CARGO_ABOUT_VERSION"; then
        log "cargo-about $CARGO_ABOUT_VERSION"
        (cd "$SRC" && cargo install --locked --features cli "cargo-about@$CARGO_ABOUT_VERSION" -j "$JOBS")
        cargo about --version | grep -q "$CARGO_ABOUT_VERSION"
    fi
}

fetch() {
    log "cargo fetch"
    (cd "$SRC" && cargo fetch --locked)
}

# Each step runs even if an earlier one fails, so one run shows every
# problem; the exit status reports whether all passed.
check() {
    cd "$SRC"
    failed=""
    run() {
        name=$1
        shift
        log "$name: $*"
        if "$@"; then
            echo "[ok] $name"
        else
            echo "[FEHLER] $name"
            failed="$failed $name"
        fi
    }
    run fmt cargo fmt --all --check
    run build cargo build --release --workspace --locked -j "$JOBS"
    run test cargo test --workspace --locked --no-fail-fast -j "$JOBS"
    run clippy cargo clippy --workspace --all-targets --locked -j "$JOBS" -- -D warnings
    run deny cargo deny --locked check
    if [ -n "$failed" ]; then
        echo "Fehlgeschlagen:$failed"
        return 1
    fi
    echo "Alle Prüfungen bestanden."
}

package() {
    # A fixed path: cargo keys its cache on it, and xtask-assets finds the
    # repo through the path compiled into it (CARGO_MANIFEST_DIR).
    work=${WORK:-$HOME/deb-work}
    rm -rf "$work"
    mkdir -p "$work"
    log "Quellbaum nach $work/pinkstaros-desktop"
    rsync -a --delete --exclude /target --exclude /dist --exclude /.git \
        "$SRC/" "$work/pinkstaros-desktop/"
    "$SRC/dev/deb/gen-debian.sh" "$work/pinkstaros-desktop" "$work/pinkstaros-desktop/debian"
    log "dpkg-buildpackage"
    # The source tree has no .git; cargo needs no network (fetch ran
    # before, debian/rules builds with --offline).
    (cd "$work/pinkstaros-desktop" &&
        DEB_BUILD_OPTIONS="${DEB_BUILD_OPTIONS:-nocheck} parallel=$JOBS" \
            dpkg-buildpackage -us -uc -b)
    mkdir -p "$OUT"
    rm -f "$OUT"/*.deb "$OUT"/*.buildinfo "$OUT"/*.changes
    cp "$work"/*.deb "$work"/*.buildinfo "$work"/*.changes "$OUT/"
    cp "$work/pinkstaros-desktop/debian/missing-packages.txt" "$OUT/"
    log "lintian"
    # lintian fails on errors only (default --fail-on error); warnings,
    # infos and pedantic tags are listed and explained in docs/PACKAGING.md.
    status=0
    lintian --info --display-info --pedantic --tag-display-limit 0 \
        "$OUT"/*.changes >"$OUT/lintian.txt" 2>&1 || status=$?
    cat "$OUT/lintian.txt"
    [ "$status" -eq 0 ] || { echo "lintian meldet Fehler" >&2; return "$status"; }
    log "Pakete in $OUT"
    ls -l "$OUT"
}

[ $# -gt 0 ] || { sed -n '2,20p' "$0"; exit 2; }
for step in "$@"; do
    case $step in
        deps | toolchain | fetch | check | package) "$step" ;;
        *) echo "unbekannter Schritt: $step" >&2; exit 2 ;;
    esac
done
