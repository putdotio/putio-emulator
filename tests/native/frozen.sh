#!/bin/sh
# Runs these tests against the frozen 0.12.0, which has the names of `putemu`.
# usage: frozen.sh /absolute/path/to/putemu [option of blood test]...
set -eu
program=$1
shift
root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/putilator-frozen.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir "$work/tests"
cp -R "$root/tests/native" "$root/tests/wire_fixture" "$work/tests/"
ln -s "$root/assets" "$work/assets"
errors='RESET|FAULT|TOO_LARGE|UNKNOWN_REQUEST|FOREIGN_REQUEST'
for file in "$work"/tests/*/*.blood; do
    sed -E "s/putilator/putemu/g; s/PUTILATOR_($errors)/PUTEMU_\\1/g" "$file" >"$work/renamed"
    cp "$work/renamed" "$file"
done
export PUTILATOR="$program" PUTILATOR_VERSION=0.12.0 PUTILATOR_WIRE_LEAK=1 PUTILATOR_WIRE_FIXTURE="$work/wire-fixture"
(cd "$work/tests/wire_fixture" && "${BLOOD:-blood}" build wire_fixture.main --release --offline --frozen -o "$PUTILATOR_WIRE_FIXTURE")
cd "$work/tests/native"
"${BLOOD:-blood}" test --release --offline --frozen "$@"
