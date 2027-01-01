#!/bin/sh
# Point the PKGBUILD at a published release.
# Usage: update.sh <version>, e.g. update.sh 0.15.4
set -eu

version=${1#v}
pkgbuild=$(dirname "$0")/PKGBUILD
sums=$(curl -fsSL "https://github.com/hjelev/sb/releases/download/v$version/sha256.sum")

set_sum() {
    sum=$(echo "$sums" | sed -n "s/^\([0-9a-f]\{64\}\) \*shell-buddy-$2\.tar\.xz\$/\1/p")
    [ -n "$sum" ] || { echo "No checksum for $2 in release $version" >&2; exit 1; }
    sed -i "s/^sha256sums_$1=.*/sha256sums_$1=('$sum')/" "$pkgbuild"
}

set_sum x86_64 x86_64-unknown-linux-gnu
set_sum aarch64 aarch64-unknown-linux-gnu
set_sum armv7h armv7-unknown-linux-gnueabihf
sed -i "s/^pkgver=.*/pkgver=$version/; s/^pkgrel=.*/pkgrel=1/" "$pkgbuild"
