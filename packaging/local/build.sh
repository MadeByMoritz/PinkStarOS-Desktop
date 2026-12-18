#!/bin/sh
# SPDX-License-Identifier: LicenseRef-MOL-1.0
# Upgrade the original 1.0.0 system without replacing its login or services.
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)
out=${OUT:-dist}
bin=${CARGO_TARGET_DIR:-target}/release
export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_OPT_LEVEL=1 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_STRIP=symbols
cargo build --offline --locked --release --bins -p orbit-comp -p orbit-ipc -p orbit-settings-app -p orbit-shell -p orbit-osk -p komet
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
chmod 755 "$stage"
mkdir -p "$stage/DEBIAN" "$stage/usr/bin" "$stage/usr/share/orbit-local" "$stage/usr/share/doc/orbit-local-desktop" "$out"
install -m755 packaging/local/DEBIAN/* "$stage/DEBIAN"
cat > "$stage/DEBIAN/control" <<CONTROL
Package: orbit-local-desktop
Version: $version~local1
Architecture: amd64
Maintainer: Local Orbit Build <root@localhost>
Depends: orbit-desktop (>= 1.0.0), bash, xkb-data, libxkbcommon0
Description: Orbit $version desktop components and Komet Bash integration
 Upgrade for the original Orbit 1.0.0 desktop on Debian 13.
 Reversibly overrides seven desktop executables from the base installation.
CONTROL
for app in komet orbit-panel orbit-comp orbit-settings orbit-notifyd orbit-osk orbitctl; do
    install -m755 "$bin/$app" "$stage/usr/bin/$app"
    test "$("$stage/usr/bin/$app" --version)" = "$app $version"
done
install -m644 packaging/komet/shell/su.bash "$stage/usr/share/orbit-local/komet-su.bash"
install -m644 LICENSE CREDITS.md THIRD-PARTY-LICENSES "$stage/usr/share/doc/orbit-local-desktop/"
(cd "$stage" && md5sum usr/bin/* usr/share/orbit-local/* usr/share/doc/orbit-local-desktop/* > DEBIAN/md5sums)
dpkg-deb --root-owner-group -Zzstd -z3 --build "$stage" "$out/orbit-local-desktop_${version}-local1_amd64.deb"
