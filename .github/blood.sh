#!/bin/sh
# Cache only the download. Verify it before every extraction.
# app/package.blood has the version. A new one needs new checksums here.
set -eu
version=$(sed -n 's/^ *toolchain: "\([^"]*\)".*/\1/p' "$(dirname "$0")/../app/package.blood")
[ -n "$version" ] || { echo 'app/package.blood names no toolchain' >&2; exit 1; }
case "$(uname -s)-$(uname -m)" in
  Linux-aarch64)
    system=linux-arm64
    sha=db755c912a1de54152ba1cb7bebcc0cf7266356416df4f29e650df3bae96a387 ;;
  Linux-x86_64)
    system=linux-x86_64
    sha=634709a5df3dcea0b6922ad6d48c426cfe92987f1457c4a13e678ab4915cf1ab ;;
  Darwin-arm64)
    system=macos-arm64
    sha=302e8fa1c7cdf15822870f8c4577eb7fd1f4796f06beedba6f545f2ac55007ed ;;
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
