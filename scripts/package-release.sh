#!/bin/sh
# Create the same checksummed tarball consumed by install.sh for native and cross builds.
set -eu
[ "$#" -eq 4 ] || { printf 'usage: %s TAG TARGET BINARY OUTPUT_DIR\n' "$0" >&2; exit 1; }
tag=$1 target=$2 binary=$3 output=$4
name=batchx-$tag-$target
work=$(mktemp -d "${TMPDIR:-/tmp}/batchx-release.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$work/$name" "$output"
cp "$binary" LICENSE README.md "$work/$name/"
archive=$name.tar.gz
tar -C "$work" -czf "$output/$archive" "$name"
(cd "$output" && {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$archive"
    else
        shasum -a 256 "$archive"
    fi
} > "$archive.sha256")
