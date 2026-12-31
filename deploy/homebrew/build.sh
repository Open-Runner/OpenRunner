#!/usr/bin/env bash
# Builds the archive that the Homebrew cask installs.
#
# Usage: deploy/homebrew/build.sh BINARY LICENSES OUT_DIR
# LICENSES is the file that `make licenses` writes.
set -euo pipefail

die() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

[[ "$#" -eq 3 ]] || die "usage: build.sh BINARY LICENSES OUT_DIR"
[[ -f "$1" ]] || die "no such binary: $1"
[[ -s "$2" ]] || die "no license texts: $2"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT

cp "$1" "$stage/openrunner"
cp "$here"/{cask,openrunner}.sh "$here"/../install-macos.sh "$stage/"
chmod 0755 "$stage"/openrunner "$stage"/*.sh
cp "$here"/../../LICENSE-{MIT,APACHE} "$stage/"
cp "$2" "$stage/THIRD_PARTY_LICENSES.txt"
mkdir -p "$3"
tar -czf "$3/openrunner-darwin-arm64.tar.gz" -C "$stage" \
    openrunner cask.sh openrunner.sh install-macos.sh LICENSE-MIT LICENSE-APACHE THIRD_PARTY_LICENSES.txt
