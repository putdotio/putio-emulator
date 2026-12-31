#!/bin/sh
# Build without publishing. Exercise the extracted archive through both installed names.
set -eu
system=$1
version=$2
work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/putilator-package-test.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/licenses"
cp tools/release/licenses/extra/compiler-rt.txt "$work/licenses/"
case $system in
  linux-*) cp tools/release/licenses/extra/libgcc.txt "$work/licenses/" ;;
esac
tools/package/package.sh build "$system" "$version" app putilator.main out "$work/licenses"
name="putemu-$version-$system"
tar -xzf "out/$name.tar.gz" -C "$work"
dir="$work/$name"
test "$("$dir/putilator" --version)" = "putilator $version"
test "$("$dir/putemu" --version)" = "putemu $version"
if [ "$system" = macos-arm64 ]; then codesign --verify --strict "$dir/putilator"; fi
(
  cd tools/package/scan
  "${BLOOD:-blood}" run archive.main --release --offline --frozen -- licenses "$system"
) >"$work/expected"
cmp "$work/expected" "$dir/LIBRARY-LICENSES.txt"
(
  cd tests/native
  unset PUTEMU
  export PUTILATOR_WIRE_FIXTURE="$work/wire-fixture" PUTEMU_WIRE_LEAK=1
  (cd ../wire_fixture && "${BLOOD:-blood}" build wire_fixture.main --release --offline --frozen -o "$PUTILATOR_WIRE_FIXTURE")
  PUTILATOR_VERSION="$version" PUTILATOR="$dir/putilator" "${BLOOD:-blood}" test --release --offline --frozen
)
PUTILATOR_VERSION="$version" PUTILATOR="$dir/putemu" node --test --test-concurrency=1 \
  tests/contracts/*.test.mjs
