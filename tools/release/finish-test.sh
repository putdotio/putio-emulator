#!/bin/sh
# Exercise the same commands as the workflow using synthetic programs.
set -eu
work=$(mktemp -d "${TMPDIR:-/tmp}/putilator-finish.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
version=1.2.3
folder="$work/release"
formula="$folder/putemu.rb"
"$PUTILATOR_ARCHIVE_FIXTURE" "$work/checkout" "$version" "$folder"
refuse() {
  if sh tools/release/finish.sh "$version" "$folder" >"$work/log" 2>&1; then
    echo "finish accepted $1" >&2
    exit 1
  fi
  grep -F "$1" "$work/log" >/dev/null || { cat "$work/log" >&2; exit 1; }
  if test -e "$formula"; then
    echo "finish wrote the formula before it refused: $1" >&2
    exit 1
  fi
}
echo 'Play in putio-secret' >"$folder/notes.md"
refuse 'the notes has the name of a private repository'
echo 'Play a video' >"$folder/notes.md"
arm="$folder/putemu-$version-linux-arm64.tar.gz"
x64="$folder/putemu-$version-linux-x64.tar.gz"
mv "$arm" "$work/arm"
refuse 'linux-arm64'
cp "$x64" "$arm"
refuse 'linux-arm64'
mv "$work/arm" "$arm"
sh tools/release/finish.sh "$version" "$folder"
if grep -E '<(url|sha256|version)' "$formula"; then exit 1; fi
for archive in "$folder"/*.tar.gz; do
  hash=$(openssl dgst -sha256 -r "$archive" | cut -d ' ' -f 1)
  grep -F "sha256 \"$hash\"" "$formula" >/dev/null
done
(
  cd tools/release/planner
  "${BLOOD:-blood}" run planner.main --release --offline --frozen -- formula "$version" "$folder"
) >"$work/expected"
cmp "$formula" "$work/expected"
