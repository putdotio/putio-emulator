#!/bin/sh
# Cache only the download. Verify it before every extraction.
# app/package.blood has the version. A new one needs new checksums here.
set -eu
version=$(sed -n 's/^ *toolchain: "\([^"]*\)".*/\1/p' "$(dirname "$0")/../app/package.blood")
[ -n "$version" ] || { echo 'app/package.blood names no toolchain' >&2; exit 1; }
case "$(uname -s)-$(uname -m)" in
  Linux-aarch64)
    system=linux-arm64
    sha=7d89c373b932ae318c022644e7101fa9a2cd792ff293e76012c19abcc5b51025 ;;
  Linux-x86_64)
    system=linux-x86_64
    sha=9b79537d6096747979ea1d63d92a14aacd4a041ab8e1b4c6e8e74329ab421083 ;;
  Darwin-arm64)
    system=macos-arm64
    sha=f9d08c66232ecf20ac9b57653e9556fd1f21e956e72cae2ba7cf829e303e7e86 ;;
  *) echo 'Unsupported Blood host' >&2; exit 1 ;;
esac
dir=$(mktemp -d "$RUNNER_TEMP/blood.XXXXXXXX")
archive=${BLOOD_ARCHIVE:-"$dir/blood.tar.gz"}
if [ ! -f "$archive" ]; then
  curl --proto '=https' -fsSL --retry 3 \
    "https://github.com/anomalyco/blood/releases/download/v$version/blood-$version-$system.tar.gz" \
    -o "$archive"
fi
echo "$sha  $archive" | shasum -a 256 -c -
tar -xzf "$archive" -C "$dir"
"$dir/blood" --version
echo "$dir" >>"$GITHUB_PATH"
