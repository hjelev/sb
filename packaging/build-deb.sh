#!/bin/sh
# Repackage a released Linux tarball as a .deb.
# Usage: build-deb.sh <tarball> <version> <amd64|arm64|armhf> <output-dir>
set -eu
umask 022

tarball=$1 version=$2 arch=$3 out=$4

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/src" "$work/pkg"
tar -xJf "$tarball" -C "$work/src" --strip-components=1

pkg=$work/pkg
install -Dm755 "$work/src/sb" "$pkg/usr/bin/sb"
install -Dm644 "$work/src/LICENSE" "$pkg/usr/share/doc/shell-buddy/copyright"
install -Dm644 "$work/src/README.md" "$pkg/usr/share/doc/shell-buddy/README.md"

# The targets are built on different systems, so each needs its own minimum glibc.
glibc=$(readelf -V "$pkg/usr/bin/sb" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -n 1)
[ -n "$glibc" ] || { echo "No glibc version found in $tarball" >&2; exit 1; }

mkdir "$pkg/DEBIAN"
# Debian orders "~" before everything, so 1.0.0-rc.1 sorts below 1.0.0.
# lrzsz also installs /usr/bin/sb.
cat > "$pkg/DEBIAN/control" <<CONTROL
Package: shell-buddy
Version: $(echo "$version" | sed 's/-/~/')
Architecture: $arch
Maintainer: Hristo Jelev <jeleff@gmail.com>
Installed-Size: $(du -sk "$pkg/usr" | cut -f1)
Depends: libc6 (>= $glibc), libgcc-s1, less
Conflicts: lrzsz
Section: utils
Priority: optional
Homepage: https://sb.masoko.net
Description: keyboard-driven terminal file manager
 Shell Buddy (sb) browses, previews and manages files in the terminal, with
 image previews, dual panels, search, Git support, themes and Lua plugins.
CONTROL

mkdir -p "$out"
# No version in the file name, so releases/latest/download/ links stay valid.
# xz, because older dpkg cannot read Ubuntu's default zstd.
dpkg-deb --root-owner-group -Zxz --build "$pkg" "$out/shell-buddy-$arch.deb"
