#!/bin/sh
# Run from the checkout after blood pkg fetch in app/ and tools/compare/ask/. Keep the locks unchanged.
set -eu
cd "$(dirname "$0")/.."
export BLOOD="${BLOOD:-blood}" BLOOD_TOOLCHAIN_AUTO=0 BLOOD_TOOLCHAIN=local
# The other packages use the version that the app pins.
pinned=$(sed -n 's/^ *toolchain: "\([^"]*\)".*/\1/p' app/package.blood)
case $("$BLOOD" --version) in
    "blood $pinned"|"blood $pinned "*) ;;
    *) echo "Set BLOOD to Blood $pinned" >&2; exit 1 ;;
esac
for tool in node npm; do
    command -v "$tool" >/dev/null || { echo "Install Node.js: this gate needs $tool" >&2; exit 1; }
done
export BLOOD_OFFLINE=1
unset PUTILATOR_VERSION
work=$(mktemp -d "${TMPDIR:-/tmp}/putilator-verify.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
export PUTILATOR="$work/putilator" PUTILATOR_WIRE_FIXTURE="$work/wire-fixture"
# No started program may see this.
export PUTILATOR_WIRE_LEAK=1
(cd tools/embed && "$BLOOD" run embed.main --release --offline --frozen -- 0.0.0)
for project in tools/embed app tools/compare tools/package/scan tools/release/gate tools/release/planner tools/clips; do
    (
        cd "$project"
        "$BLOOD" check --offline --frozen
        "$BLOOD" lint --frozen
        "$BLOOD" test --release --offline --frozen
    )
done
(
    cd app
    "$BLOOD" build putilator.main --release --offline --frozen -o "$PUTILATOR"
)
(
    cd tests/mutations
    "$BLOOD" check --offline --frozen
    "$BLOOD" lint --frozen
)
(
    cd tests/wire_fixture
    "$BLOOD" check --offline --frozen
    "$BLOOD" lint --frozen
    "$BLOOD" build wire_fixture.main --release --offline --frozen -o "$PUTILATOR_WIRE_FIXTURE"
)
(
    cd tests/native
    "$BLOOD" check --offline --frozen
    "$BLOOD" lint --frozen
    "$BLOOD" test --release --offline --frozen
)
(
    cd tools/compare
    "$BLOOD" build compare.main --release --offline --frozen -o "$work/compare"
    "$work/compare" examples/live.json examples/putemu.json
)
(
    cd tools/compare/ask
    "$BLOOD" check --offline --frozen
    "$BLOOD" lint --frozen
    "$BLOOD" test --release --offline --frozen
    # Nothing here starts the two programs.
    "$BLOOD" build local.main --release --offline --frozen -o "$work/ask-local"
    "$BLOOD" build live.main --release --offline --frozen -o "$work/ask-live"
)
# The Node.js version that ask replaces. Both go together.
COMPARE="$work/compare" node --test --test-concurrency=1 tools/compare/capture/*.test.mjs
tools/package/test.sh
export PUTILATOR_ARCHIVE="$work/archive" PUTILATOR_ARCHIVE_FIXTURE="$work/archive-fixture"
(
    cd tools/package/scan
    "$BLOOD" build archive.main --release --offline --frozen -o "$PUTILATOR_ARCHIVE"
    "$BLOOD" build archive.fixture.main --release --offline --frozen -o "$PUTILATOR_ARCHIVE_FIXTURE"
)
sh tools/release/finish-test.sh
node --test npm/pack/verify.mjs
npm --prefix npm ci --ignore-scripts --no-audit --no-fund
npm --prefix npm run check
npm --prefix npm run build
npm --prefix npm test
