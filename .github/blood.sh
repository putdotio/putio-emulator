#!/bin/sh
# Cache only the download. Verify it before every extraction.
set -eu
version=0.0.28
case "$(uname -s)-$(uname -m)" in
  Linux-aarch64)
    system=linux-arm64
    sha=657610f36a2c0b04148a651f2f1308f58ef304e11f2991a4b7e0ad2207db1bce ;;
  Linux-x86_64)
    system=linux-x86_64
    sha=6722f48ec0407017595c0539682077132385607710f1657e3766884a6483365b ;;
  Darwin-arm64)
    system=macos-arm64
    sha=67037f4b13d6e8eacfd9f320dac2a02f9f6fe393263bed06d02ba281db2d9ee1 ;;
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
