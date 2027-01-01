#!/bin/sh
# Run from the checkout after blood pkg fetch in app/ and tools/compare/ask/. Keep the locks unchanged.
# A pull request runs the parts units and programs. Without a part it also runs the rest.
set -eu
part=${1:-all}
case $part in
    all | units | programs) ;;
    *) echo 'usage: tools/verify.sh [units|programs|all]' >&2; exit 2 ;;
esac
runs() { [ "$part" = all ] || [ "$part" = "$1" ]; }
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
if runs units; then
    # A release packs the texts of the compiler and refuses them when these copies differ.
    compiler=$(dirname "$(realpath "$(command -v "$BLOOD")")")
    while read -r ours theirs; do
        cmp "tools/release/licenses/$ours" "$compiler/$theirs" || {
            echo "Copy $theirs of this Blood release to tools/release/licenses/$ours" >&2
            exit 1
        }
    done <<'END'
Blood.txt LICENSE
extra/Blood-third-party.txt THIRD-PARTY-NOTICES.md
extra/Unicode.txt UNICODE-LICENSE.txt
END
    for project in tools/embed app tools/compare tools/package/scan tools/release/gate tools/clips; do
        (
            cd "$project"
            "$BLOOD" check --offline --frozen
            "$BLOOD" lint --frozen
            "$BLOOD" test --release --offline --frozen
        )
    done
    for project in tests/mutations tools/compare/ask; do
        (
            cd "$project"
            "$BLOOD" check --offline --frozen
            "$BLOOD" lint --frozen
        )
    done
    tools/package/test.sh
    export PUTILATOR_ARCHIVE="$work/archive" PUTILATOR_ARCHIVE_FIXTURE="$work/archive-fixture"
    (
        cd tools/package/scan
        "$BLOOD" build archive.main --release --offline --frozen -o "$PUTILATOR_ARCHIVE"
        "$BLOOD" build archive.fixture.main --release --offline --frozen -o "$PUTILATOR_ARCHIVE_FIXTURE"
    )
    node --test npm/pack/verify.mjs
fi
if runs programs; then
    (
        cd app
        "$BLOOD" build putilator.main --release --offline --frozen -o "$PUTILATOR"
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
    npm --prefix npm ci --ignore-scripts --no-audit --no-fund
    npm --prefix npm run check
    npm --prefix npm run build
    npm --prefix npm test
fi
if [ "$part" = all ]; then
    (
        cd tools/compare
        "$BLOOD" build compare.main --release --offline --frozen -o "$work/compare"
        "$work/compare" examples/live.json examples/putilator.json
    )
    (
        cd tools/compare/ask
        "$BLOOD" test --release --offline --frozen
        # Nothing here starts the two programs.
        "$BLOOD" build local.main --release --offline --frozen -o "$work/ask-local"
        "$BLOOD" build live.main --release --offline --frozen -o "$work/ask-live"
    )
fi
