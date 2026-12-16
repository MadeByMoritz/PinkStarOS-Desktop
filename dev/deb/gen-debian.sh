#!/bin/sh
# SPDX-License-Identifier: LicenseRef-MOL-1.0
# Generates the debian/ directory of the PinkStarOS desktop from the data in
# packaging/deb/:
#
#   control/00-source       source stanza
#   control/NN-<name>       one binary package each; a line
#                           `# requires: bin:<cargo binary> path:<repo path> ...`
#                           names what must exist for the package to be built
#   debian/                 debhelper files, copied as they are (the files of
#                           packages that are left out are dropped)
#   copy-map                `<package> <repo path> <debian file name>`: files
#                           other parts of the repo own (packaging/login, ...),
#                           copied under the name debhelper expects
#
# A package whose requirements are missing is left out and listed in
# debian/missing-packages.txt as "noch nicht vorhanden"; no empty packages
# are built. The metapackage depends on every package that is built.
#
# Usage: gen-debian.sh [--control-only] <source tree> <debian dir>
#   --control-only  only debian/control with all stanzas, without cargo
#                   (enough for `apt-get build-dep`)
# Environment: PINKSTAR_DEB_VERSION (default: workspace version),
#              PINKSTAR_DEB_DATE (RFC 2822, default: now)
set -eu

control_only=false
if [ "${1:-}" = --control-only ]; then
    control_only=true
    shift
fi
[ $# -eq 2 ] || { echo "usage: $0 [--control-only] <source tree> <debian dir>" >&2; exit 2; }
src=$(CDPATH= cd -- "$1" && pwd)
deb=$2
data=$src/packaging/deb

mkdir -p "$deb"
deb=$(CDPATH= cd -- "$deb" && pwd)

# Stanza text without the comment lines.
stanza() { grep -v '^#' "$1"; }
package_of() { sed -n 's/^Package: *//p' "$1"; }

if $control_only; then
    {
        stanza "$data/control/00-source"
        for f in "$data"/control/[0-9]*-*; do
            [ "$f" = "$data/control/00-source" ] && continue
            echo
            stanza "$f" | sed '/@OWN_PACKAGES@/d; /@LOGIN_SESSION@/d'
        done
    } >"$deb/control"
    exit 0
fi

export PATH="$HOME/.cargo/bin:$PATH"
cp -a "$data/debian/." "$deb/"

# debian/copyright carries LICENSE word for word (DEP-5 continuation lines).
if ! awk '/^License: MOL-1.0$/ { n = NR } { l[NR] = $0 } END { for (i = n + 1; i <= NR; i++) print l[i] }' \
    "$deb/copyright" | sed 's/^ //; s/^\.$//' | cmp -s - "$src/LICENSE"; then
    echo "packaging/deb/debian/copyright: Lizenztext weicht von LICENSE ab" >&2
    exit 1
fi

# Binary targets of the workspace (no dependency resolution, no network).
cargo metadata --no-deps --format-version 1 --offline --manifest-path "$src/Cargo.toml" \
    | jq -r '.packages[].targets[] | select(.kind | index("bin")) | .name' \
    | sort >"$deb/pinkstar-bins"

workspace_version=$(cargo metadata --no-deps --format-version 1 --offline \
    --manifest-path "$src/Cargo.toml" | jq -r '.packages[0].version')
version=${PINKSTAR_DEB_VERSION:-$workspace_version}

missing_file=$deb/missing-packages.txt
: >"$missing_file"
built=""
stanzas=$(mktemp)
trap 'rm -f "$stanzas"' EXIT

for f in "$data"/control/[0-9]*-*; do
    [ "$f" = "$data/control/00-source" ] && continue
    pkg=$(package_of "$f")
    absent=""
    for req in $(sed -n 's/^# requires: *//p' "$f"); do
        case $req in
            bin:*) grep -qx "${req#bin:}" "$deb/pinkstar-bins" || absent="$absent $req" ;;
            path:*) [ -e "$src/${req#path:}" ] || absent="$absent $req" ;;
            *) echo "$f: unbekannte Anforderung $req" >&2; exit 1 ;;
        esac
    done
    if [ -n "$absent" ]; then
        echo "$pkg: noch nicht vorhanden (fehlt:$absent)" >>"$missing_file"
        # Drop the debhelper files of the package that is left out.
        find "$deb" -maxdepth 1 -name "$pkg.*" -exec rm -f {} +
        continue
    fi
    [ "$pkg" = pinkstaros-desktop ] || built="$built $pkg"
    { echo; stanza "$f"; } >>"$stanzas"
done

own=""
for pkg in $built; do
    own="$own $pkg (>= \${source:Version}),\n"
done

login_session=""
if [ -f "$deb/pinkstaros-session.install" ]; then
    login_session=' pinkstaros-session (= ${binary:Version}),'
elif [ -f "$deb/pinkstaros-compositor.install" ]; then
    # Older trees only ship a compositor-only desktop entry.
    echo 'packaging/deb/files/pinkstaros.desktop usr/share/wayland-sessions/' >>"$deb/pinkstaros-compositor.install"
fi

{
    stanza "$data/control/00-source"
    # The metapackage is arch:all; (>= source version) stays installable
    # after a binNMU of the arch:any packages.
    awk -v own="$own" -v session="$login_session" '
        $0 == " @OWN_PACKAGES@" { printf "%s", own; next }
        $0 == " @LOGIN_SESSION@" { if (session != "") print session; next }
        { print }
    ' "$stanzas"
} >"$deb/control"

# Older source trees only ship the daemon and the text client.
if grep -qx pinkstar-auth "$deb/pinkstar-bins" && [ -f "$deb/pinkstaros-login.install" ]; then
    echo 'usr/bin/pinkstar-auth' >>"$deb/pinkstaros-login.install"
fi

# Files owned by other parts of the repo, under debhelper names.
while read -r pkg path name; do
    case $pkg in '' | '#'*) continue ;; esac
    case " $built " in *" $pkg "*) ;; *) continue ;; esac
    [ -e "$src/$path" ] || { echo "copy-map: $path fehlt" >&2; exit 1; }
    cp "$src/$path" "$deb/$name"
done <"$data/copy-map"

# `# optional: <source glob> <target dir>` in a stanza: files that join the
# package once they exist (desktop entries, D-Bus services of the apps).
for f in "$data"/control/[0-9]*-*; do
    pkg=$(package_of "$f")
    case " $built " in *" $pkg "*) ;; *) continue ;; esac
    sed -n 's/^# optional: *//p' "$f" | while read -r pattern target; do
        for file in $src/$pattern; do
            if [ -e "$file" ]; then
                echo "${file#"$src"/} $target" >>"$deb/$pkg.install"
            fi
        done
    done
done

# packaging/themes/install.list ("<source> <absolute target>", a trailing
# slash copies a directory) becomes the .install file of the theme package.
# dh_install keeps file names, so source and target must share them.
themes_list=$src/packaging/themes/install.list
case " $built " in
    *" pinkstaros-theme-gtk-qt "*)
        grep -v '^[[:space:]]*\(#\|$\)' "$themes_list" | while read -r from to; do
            from=${from%/}
            to=${to%/}
            to=${to#/}
            if [ "$(basename "$from")" != "$(basename "$to")" ]; then
                echo "install.list: $from -> /$to benennt um, das kann dh_install nicht" >&2
                exit 1
            fi
            echo "$from $(dirname "$to")/"
        done >"$deb/pinkstaros-theme-gtk-qt.install"
        ;;
esac

# lintian reports every Rust program as hardening-no-fortify-functions:
# rustc does not emit the fortified glibc variants (*_chk) the check looks
# for. The override is written for each installed program.
for pkg in $built; do
    [ -f "$deb/$pkg.install" ] || continue
    sed -n 's|^usr/bin/\([^ ]*\)\( \(.*\)\)\{0,1\}$|\1 \3|p' "$deb/$pkg.install" | while read -r bin dir; do
        dir=${dir:-usr/bin/}
        echo "hardening-no-fortify-functions [${dir%/}/$bin]"
    done >"$deb/$pkg.rust-overrides"
    if [ -s "$deb/$pkg.rust-overrides" ]; then
        {
            echo "# Rust program: rustc does not emit the fortified glibc variants (*_chk)."
            cat "$deb/$pkg.rust-overrides"
            if [ -f "$deb/$pkg.lintian-overrides" ]; then cat "$deb/$pkg.lintian-overrides"; fi
        } >"$deb/$pkg.lintian-overrides.new"
        mv "$deb/$pkg.lintian-overrides.new" "$deb/$pkg.lintian-overrides"
    fi
    rm -f "$deb/$pkg.rust-overrides"
done

# Binaries that no built package installs.
for bin in $(cat "$deb/pinkstar-bins"); do
    [ "$bin" = xtask-assets ] && continue
    if ! cat "$deb"/*.install 2>/dev/null | grep -q "^usr/bin/$bin\( \|\$\)"; then
        echo "$bin: Programm ohne Paket (in packaging/deb/control eintragen)" >>"$missing_file"
    fi
done

date=${PINKSTAR_DEB_DATE:-$(date -R)}
cat >"$deb/changelog" <<EOF
pinkstaros-desktop ($version) trixie; urgency=medium

  * Build of the PinkStarOS desktop $workspace_version from the repository.

 -- $(sed -n 's/^Maintainer: *//p' "$data/control/00-source")  $date
EOF

echo "debian/ erzeugt: $(echo "$built pinkstaros-desktop" | wc -w) Pakete, Version $version"
if [ -s "$missing_file" ]; then
    echo "Nicht gebaut:"
    sed 's/^/  /' "$missing_file"
fi
