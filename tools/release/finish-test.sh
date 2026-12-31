#!/bin/sh
# Exercise the same commands as the workflow using synthetic programs.
set -eu
work=$(mktemp -d "${TMPDIR:-/tmp}/putilator-finish.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
version=1.2.3
folder="$work/release"
formula="$folder/putemu.rb"
"$PUTILATOR_ARCHIVE_FIXTURE" "$work/checkout" "$version" "$folder"
planner() (
  cd tools/release/planner
  "${BLOOD:-blood}" run planner.main --release --offline --frozen -- "$@"
)
# Runs a command that must exit with this code and say this on stderr.
exits() {
  code=$1 text=$2
  shift 2
  got=0
  "$@" >"$work/out" 2>"$work/log" || got=$?
  if test "$got" -ne "$code" || test -s "$work/out" || ! grep -F "$text" "$work/log" >/dev/null; then
    echo "expected exit $code with '$text', got $got: $*" >&2
    cat "$work/out" "$work/log" >&2
    exit 1
  fi
}
exits 2 'Usage: ' planner nothing
exits 2 'Usage: ' "$PUTILATOR_ARCHIVE" nothing
exits 1 'no release for windows-x64' "$PUTILATOR_ARCHIVE" licenses windows-x64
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
planner formula "$version" "$folder" >"$work/expected"
cmp "$formula" "$work/expected"
