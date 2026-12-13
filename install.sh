#!/bin/sh
# Install a checksummed binary from a tagged GitHub release without a Rust toolchain.
set -eu

fail() { printf 'batchx install: %s\n' "$*" >&2; exit 1; }
repo=https://github.com/LuuKhoaHoc/batchx/releases
version=${1:-latest}
bindir=${BATCHX_BIN_DIR:-"${HOME:?HOME is not set}/.local/bin"}
[ "$#" -le 1 ] || fail 'usage: sh install.sh [vX.Y.Z]'
case "$(uname -s):$(uname -m)" in
    Linux:x86_64) target=x86_64-unknown-linux-gnu ;;
    Linux:aarch64|Linux:arm64) target=aarch64-unknown-linux-gnu ;;
    Darwin:x86_64) target=x86_64-apple-darwin ;;
    Darwin:arm64) target=aarch64-apple-darwin ;;
    *) fail 'unsupported platform; see the GitHub Releases page' ;;
esac

if [ "$version" = latest ]; then
    url=$(curl -fsSL --proto '=https' --max-time 60 -o /dev/null -w '%{url_effective}' "$repo/latest")
    case "$url" in "$repo"/tag/*) version=${url##*/} ;; *) fail 'no tagged release found' ;; esac
fi
printf '%s\n' "$version" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.-]+)?$' || fail 'expected vX.Y.Z'
name=batchx-$version-$target
archive=$name.tar.gz
work=$(mktemp -d "${TMPDIR:-/tmp}/batchx-install.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM

curl -fsSL --proto '=https' --max-time 120 "$repo/download/$version/$archive" -o "$work/$archive"
curl -fsSL --proto '=https' --max-time 60 "$repo/download/$version/$archive.sha256" -o "$work/checksum"
expected=$(awk 'NR == 1 {print $1}' "$work/checksum")
if command -v sha256sum >/dev/null 2>&1; then
    checked=$(sha256sum "$work/$archive")
else
    checked=$(shasum -a 256 "$work/$archive")
fi
[ "${checked%% *}" = "$expected" ] || fail 'archive checksum mismatch'
tar -xzf "$work/$archive" -C "$work" "$name/batchx"
[ -f "$work/$name/batchx" ] && [ ! -L "$work/$name/batchx" ] || fail 'archive did not contain a regular binary'
actual=$("$work/$name/batchx" --version) || fail 'binary could not start'
[ "$actual" = "batchx ${version#v}" ] || fail 'binary version does not match release'
mkdir -p "$bindir"
install -m 0755 "$work/$name/batchx" "$bindir/batchx"
printf 'Installed %s to %s/batchx\n' "$version" "$bindir"
