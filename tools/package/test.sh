#!/bin/sh
# Tests the package driver with made-up tools and sysroots. Compiles nothing and works offline.
# With --blood it also runs the tests of the scanner, which compiles it.
set -eu
LC_ALL=C
export LC_ALL
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
root=$(CDPATH='' cd -- "$here/../.." && pwd -P)
case "$#:${1:-}" in
    0: | 1:--blood) ;;
    *) echo "usage: test.sh [--blood]" >&2; exit 2 ;;
esac

temp=$(mktemp -d "${TMPDIR:-/tmp}/putilator-package-test.XXXXXX")
trap 'rm -rf -- "$temp"' EXIT
tools=$temp/tools
mkdir "$tools" "$temp/tmp"
TMPDIR=$temp/tmp
FAKE_LOG=$temp/log
# The driver reads the first from the app and declares the second.
FAKE_PINNED=$(sed -n 's/^ *toolchain: "\([^"]*\)".*/\1/p' "$root/app/package.blood")
oldest=$(sed -n 's/^CLANG_OLDEST=//p' "$here/package.sh")
older=$((oldest - 1))
export TMPDIR FAKE_LOG FAKE_PINNED
compiler=${BLOOD:-blood}
unset BLOOD BLOOD_CC BLOOD_MUSL_SYSROOT BLOOD_MACOSX_SDK SOURCE_DATE_EPOCH
count=0
# The folder of the tools that stand in for a Mac, or nothing.
mac=

fail() {
    echo "FAIL: $*" >&2
    cat "$temp/output" >&2 || :
    exit 1
}

package() {
    PATH="${mac:+$mac:}$tools:$PATH" "$here/package.sh" "$@" >"$temp/output" 2>&1
}

passes() {
    what=$1
    shift
    package "$@" || fail "$what"
    count=$((count + 1))
}

refuses() {
    what=$1 expected=$2
    shift 2
    if package "$@"; then fail "$what passes"; fi
    grep -qF -- "$expected" "$temp/output" || fail "$what does not say: $expected"
    count=$((count + 1))
}

cat >"$tools/blood" <<'END'
#!/bin/sh
case $1 in
    --version) echo "blood ${FAKE_BLOOD:-$FAKE_PINNED} (#0000000, store vintage #0000000)" ;;
    run)
        echo "$*" >>"$FAKE_LOG"
        [ "$4" != "${FAKE_REFUSES:-}" ] ;;
    build)
        echo "$* sign=${BLOOD_CODESIGN:-} macos=${MACOSX_DEPLOYMENT_TARGET:-} cpu=$BLOOD_CPU sysroot=${BLOOD_MUSL_SYSROOT:-} keep=${BLOOD_KEEP_SYMS:-}" >>"$FAKE_LOG"
        while [ "$1" != -o ]; do shift; done
        echo built >"$2" ;;
    *) exit 9 ;;
esac
END
cat >"$tools/clang" <<'END'
#!/bin/sh
for last; do :; done
case $last in
    --version) echo "${FAKE_CLANG:-Ubuntu clang version 18.1.3 (1ubuntu1)}" ;;
    --print-targets) printf '  Registered Targets:\n    %s - A target\n' ${FAKE_TARGETS:-aarch64 x86-64} ;;
    --print-prog-name=ld.lld) echo "${FAKE_LLD:-ld.lld}" ;;
    *) exit 9 ;;
esac
END
printf '#!/bin/sh\n' >"$tools/ld.lld"
chmod +x "$tools/blood" "$tools/clang" "$tools/ld.lld"
echo 'A made-up license' >"$tools/LICENSE"
echo 'A made-up Unicode license' >"$tools/UNICODE-LICENSE.txt"
echo 'A made-up notice' >"$tools/THIRD-PARTY-NOTICES.md"

# The header of an ELF object. The second value is its machine in octal.
object() {
    {
        printf '\177ELF\002\001\001\000\000\000\000\000\000\000\000\000\001\000'
        # shellcheck disable=SC2059 # The machine is an escape.
        printf "\\$2\\000\\001\\000\\000\\000"
        head -c 28 /dev/zero
        printf '\000\000\000\000\100\000\000\000\000\000\100\000\000\000\000\000'
    } >"$1"
}

# sysroot <folder> <libraries> <headers> <machine>
sysroot() {
    mkdir -p "$1/$2" "$1/$3/bits"
    echo '#define _FEATURES_H' >"$1/$3/features.h"
    : >"$1/$3/stdlib.h"
    : >"$1/$3/bits/alltypes.h"
    for part in crt1 crti crtn; do object "$1/$2/$part.o" "$4"; done
    object "$temp/__libc_start_main.o" "$4"
    object "$temp/printf.o" "$4"
    ar rc "$1/$2/libc.a" "$temp/__libc_start_main.o" "$temp/printf.o"
}

X64=076 ARM64=267
flat=$temp/flat
sysroot "$flat" usr/lib usr/include $X64
arm=$temp/arm
sysroot "$arm" usr/lib/aarch64-linux-musl usr/include/aarch64-linux-musl $ARM64

# What it needs to build.
refuses "no sysroot" "set BLOOD_MUSL_SYSROOT" preflight linux-x64
export BLOOD_MUSL_SYSROOT="$flat"
passes "a flat sysroot" preflight linux-x64
cp "$temp/__libc_start_main.o" "$temp/__libc_start_main.lo"
ar d "$arm/usr/lib/aarch64-linux-musl/libc.a" __libc_start_main.o
ar rc "$arm/usr/lib/aarch64-linux-musl/libc.a" "$temp/__libc_start_main.lo"
BLOOD_MUSL_SYSROOT=$arm passes "Ubuntu musl with .lo members" preflight linux-arm64
refuses "the sysroot of x64 for arm64" "not aarch64" preflight linux-arm64
BLOOD_MUSL_SYSROOT=$arm passes "a sysroot for many systems" preflight linux-arm64
BLOOD_MUSL_SYSROOT=$arm refuses "the sysroot of arm64 for x64" "has no" preflight linux-x64
BLOOD_MUSL_SYSROOT=$temp/none refuses "a missing sysroot" "does not exist" preflight linux-x64
refuses "another system" "no package for macos-x64" preflight macos-x64
refuses "a build for macOS elsewhere" "on a Mac with Apple silicon" preflight macos-arm64

FAKE_BLOOD=0.0.1 refuses "another Blood" "needs Blood $FAKE_PINNED" preflight linux-x64
FAKE_BLOOD=${FAKE_PINNED}0 refuses "a Blood that starts the same" "needs Blood $FAKE_PINNED" preflight linux-x64
FAKE_CLANG="clang version $older.0.7" refuses "an older Clang" "needs Clang $oldest" preflight linux-x64
FAKE_CLANG="clang version $oldest.0.0" passes "the oldest Clang" preflight linux-x64
FAKE_CLANG="clang version 9.0.1" refuses "Clang 9" "needs Clang $oldest" preflight linux-x64
FAKE_CLANG="gcc (Ubuntu) 13.3.0" refuses "GCC" "is not Clang" preflight linux-x64
FAKE_CLANG="clang version 23.1.7" refuses "Clang 23.1.7" "loops wrong" preflight linux-x64
FAKE_CLANG="clang version 23.1.8" passes "Clang 23.1.8" preflight linux-x64
FAKE_TARGETS="aarch64 aarch64_be" refuses "Clang without x64" "cannot build for x86_64" preflight linux-x64
FAKE_LLD=$temp/no-lld refuses "Clang without lld" "finds no ld.lld" preflight linux-x64

broken() {
    rm -rf "$temp/broken"
    cp -R "$flat" "$temp/broken"
}
for file in usr/lib/crt1.o usr/lib/crti.o usr/lib/crtn.o usr/lib/libc.a \
    usr/include/stdlib.h usr/include/bits/alltypes.h; do
    broken
    rm "$temp/broken/$file"
    BLOOD_MUSL_SYSROOT=$temp/broken refuses "a sysroot without $file" "has no" preflight linux-x64
done
broken
echo '#define __GLIBC__ 2' >>"$temp/broken/usr/include/features.h"
BLOOD_MUSL_SYSROOT=$temp/broken refuses "headers of glibc" "headers of glibc" preflight linux-x64
broken
rm "$temp/broken/usr/lib/libc.a"
ar rc "$temp/broken/usr/lib/libc.a" "$temp/broken/usr/lib/crt1.o"
BLOOD_MUSL_SYSROOT=$temp/broken refuses "libc.a of glibc" "is not musl" preflight linux-x64
broken
object "$temp/mixed.o" $ARM64
ar rc "$temp/broken/usr/lib/libc.a" "$temp/mixed.o"
BLOOD_MUSL_SYSROOT=$temp/broken refuses "libc.a for two machines" "not x86_64" preflight linux-x64

# The archive.
echo program >"$temp/program"
name=putemu-1.2.3-linux-x64
archive=$temp/out/$name.tar.gz
: >"$FAKE_LOG"
passes "a pack" pack linux-x64 1.2.3 "$temp/program" "$temp/out"
grep -q 'putilator_scan.main -- program linux-x64 ' "$FAKE_LOG" || fail "the program is not checked"
grep -q "putilator_scan.main -- archive linux-x64 $name " "$FAKE_LOG" || fail "the archive is not checked"
tar -tvzf "$archive" >"$temp/output"
sed 's/^\([^ ]*\) \([^ ]*\) .*[0-9][0-9]:[0-9][0-9] /\1 \2 /' "$temp/output" >"$temp/list"
cat >"$temp/expected" <<END
drwxr-xr-x root/root $name/
-rw-r--r-- root/root $name/LIBRARY-LICENSES.txt
-rw-r--r-- root/root $name/LICENSE
-rwxr-xr-x root/root $name/putilator
lrwxrwxrwx root/root $name/putemu -> putilator
END
sort "$temp/list" >"$temp/list.sorted"
sort "$temp/expected" | cmp - "$temp/list.sorted" || fail "the archive holds something else"
mkdir "$temp/open"
tar -xzf "$archive" -C "$temp/open"
cmp "$temp/program" "$temp/open/$name/putemu" || fail "putemu is not the program"
cmp "$root/LICENSE" "$temp/open/$name/LICENSE" || fail "the license differs"
for part in '- Blood' 'A made-up license' 'A made-up Unicode license' 'A made-up notice' '- musl' 'Rich Felker'; do
    grep -qF -- "$part" "$temp/open/$name/LIBRARY-LICENSES.txt" || fail "the licenses miss $part"
done
grep '^- ' "$temp/open/$name/LIBRARY-LICENSES.txt" | tr -d '\n' >"$temp/output"
[ "$(cat "$temp/output")" = '- Blood- musl- Blood-third-party- Unicode' ] || fail "the licenses have another order"
for file in LICENSE UNICODE-LICENSE.txt THIRD-PARTY-NOTICES.md; do
    mv "$tools/$file" "$temp/away"
    refuses "Blood without $file" "Blood has no $file" pack linux-x64 1.2.3 "$temp/program" "$temp/bad"
    mv "$temp/away" "$tools/$file"
done
refuses "a second pack" "exists already" pack linux-x64 1.2.3 "$temp/program" "$temp/out"
passes "a pack elsewhere" pack linux-x64 1.2.3 "$temp/program" "$temp/again"
cmp "$archive" "$temp/again/$name.tar.gz" || fail "two packs differ"
: >"$FAKE_LOG"
passes "a scan" scan linux-x64 1.2.3 "$archive"
grep -qF -- "-- archive linux-x64 $name $archive $root/LICENSE " "$FAKE_LOG" || fail "a scan reads another file"
cp "$archive" "$temp/putilator-1.2.3-linux-x64.tar.gz"
refuses "the new name for an archive" "is not named" scan linux-x64 1.2.3 "$temp/putilator-1.2.3-linux-x64.tar.gz"
refuses "the name of another system" "is not named" scan linux-arm64 1.2.3 "$archive"
for version in 1.2 01.2.3 1.2.3-rc.1 ../1.2.3 "1.2.3
1.2.3"; do
    refuses "version $version" "is not a version" pack linux-x64 "$version" "$temp/program" "$temp/bad"
done
for step in program archive; do
    if FAKE_REFUSES=$step package pack linux-x64 1.2.3 "$temp/program" "$temp/refused"; then
        fail "a refused $step passes"
    fi
    [ -z "$(ls -A "$temp/refused")" ] || fail "a refused $step leaves an archive"
    count=$((count + 1))
done
mkdir "$temp/licenses"
refuses "no licenses" "has no license" pack linux-x64 1.2.4 "$temp/program" "$temp/out" "$temp/licenses"
echo 'Text of a library' >"$temp/licenses/library.txt"
passes "more licenses" pack linux-x64 1.2.4 "$temp/program" "$temp/out" "$temp/licenses"
: >"$FAKE_LOG"
passes "a scan with more licenses" scan linux-x64 1.2.4 "$temp/out/putemu-1.2.4-linux-x64.tar.gz" "$temp/licenses"
grep -qF -- " $temp/out/putemu-1.2.4-linux-x64.tar.gz " "$FAKE_LOG" || fail "a scan with licenses reads another file"
tar -xOzf "$temp/out/putemu-1.2.4-linux-x64.tar.gz" putemu-1.2.4-linux-x64/LIBRARY-LICENSES.txt |
    grep -qF 'Text of a library' || fail "the license of a library is missing"

# The build.
mkdir "$temp/project"
refuses "a folder without a package" "no package.blood" build linux-x64 1.2.3 "$temp/project" app.main "$temp/built"
echo 'Package { name: "app" }' >"$temp/project/package.blood"
: >"$FAKE_LOG"
BLOOD_CODESIGN=robin BLOOD_KEEP_SYMS=1 passes "a build" build linux-x64 1.2.3 "$temp/project" app.main "$temp/built"
grep -q "^build app.main --release --strip-blame --offline --frozen --target x86_64-unknown-linux-musl .* sign= macos= cpu=generic sysroot=$flat keep=\$" \
    "$FAKE_LOG" || fail "the build has other options"
[ -f "$temp/built/$name.tar.gz" ] || fail "the build has no archive"
: >"$FAKE_LOG"
passes "a versioned Putilator build" build linux-x64 1.2.6 "$root/app" putilator.main "$temp/built" "$temp/licenses"
[ "$(head -n 1 "$FAKE_LOG")" = 'run embed.main --release --offline --frozen -- 1.2.6' ] ||
    fail "the build did not embed the requested version offline before compiling"
: >"$temp/project/package.lock"
refuses "packages without licenses" "uses packages" build linux-x64 1.2.3 "$temp/project" app.main "$temp/built"
: >"$FAKE_LOG"
FAKE_CLANG="clang version $older.0.7" refuses "a build with an older Clang" "needs Clang $oldest" \
    build linux-x64 1.2.5 "$temp/project" app.main "$temp/built" "$temp/licenses"
[ ! -s "$FAKE_LOG" ] || fail "a build starts without its tools"

# macOS. These tools know only what those of a Mac know.
rm "$temp/project/package.lock"
unset BLOOD_MUSL_SYSROOT
mac=$temp/mac
mkdir -p "$mac" "$temp/sdk/usr/lib"
: >"$temp/sdk/usr/lib/libSystem.tbd"
cat >"$mac/uname" <<'END'
#!/bin/sh
case $1 in
    -s) echo "${FAKE_OS:-Darwin}" ;;
    -m) echo "${FAKE_CPU:-arm64}" ;;
    -n) echo robins-mac.example.com ;;
    *) exit 9 ;;
esac
END
cat >"$mac/clang" <<'END'
#!/bin/sh
[ "$*" = --version ] || exit 9
echo "${FAKE_CLANG:-Apple clang version 17.0.0 (clang-1700.0.13.5)}"
END
cat >"$mac/xcrun" <<END
#!/bin/sh
[ "\$*" = '--sdk macosx --show-sdk-path' ] || exit 9
[ -z "\${FAKE_NO_SDK:-}" ] || exit 1
echo '$temp/sdk'
END
cat >"$mac/realpath" <<END
#!/bin/sh
case \$1 in --) ;; -*) exit 1 ;; esac
exec '$(command -v realpath)' "\$@"
END
cat >"$mac/date" <<END
#!/bin/sh
[ "\$1 \$2" = '-u -r' ] || exit 9
exec '$(command -v date)' -u -d "@\$3" "\$4"
END
cat >"$mac/readelf" <<'END'
#!/bin/sh
exit 9
END
cat >"$mac/tar" <<END
#!/bin/sh
[ "\$1" != --version ] || { echo 'bsdtar 3.5.3 - libarchive 3.7.4 zlib/1.2.12'; exit; }
[ "\${COPYFILE_DISABLE:-}" = 1 ] || exit 9
for word; do
    shift
    case \$word in
        --no-xattrs | --uid=0 | --gid=0) ;;
        --uname=root) set -- "\$@" --owner=root:0 ;;
        --gname=root) set -- "\$@" --group=root:0 ;;
        -n) set -- "\$@" --no-recursion ;;
        --format=ustar | -cf | [!-]*) set -- "\$@" "\$word" ;;
        *) echo "tar: Option \$word is not supported" >&2; exit 1 ;;
    esac
done
exec '$(command -v tar)' "\$@"
END
chmod +x "$mac"/*

passes "a Mac" preflight macos-arm64
FAKE_CPU=x86_64 refuses "a Mac with Intel" "with Apple silicon" preflight macos-arm64
FAKE_OS=Linux refuses "Linux on arm64" "on a Mac" preflight macos-arm64
refuses "a build for Linux on a Mac" "on Linux" preflight linux-arm64
FAKE_BLOOD=0.0.1 refuses "another Blood on a Mac" "needs Blood $FAKE_PINNED" preflight macos-arm64
FAKE_CLANG="Apple clang version $older.0.0" refuses "an older Apple Clang" "needs Clang $oldest" preflight macos-arm64
FAKE_CLANG="Apple clang version 23.1.0" passes "Apple Clang 23" preflight macos-arm64
FAKE_CLANG="Homebrew clang version 23.1.7" refuses "Clang 23.1.7 on a Mac" "loops wrong" preflight macos-arm64
FAKE_NO_SDK=1 refuses "a Mac without an SDK" "no macOS SDK" preflight macos-arm64
BLOOD_MACOSX_SDK=$temp/sdk FAKE_NO_SDK=1 passes "a chosen SDK" preflight macos-arm64
BLOOD_MACOSX_SDK=$temp/none refuses "a missing SDK" "the macOS SDK has no" preflight macos-arm64

name=putemu-1.2.3-macos-arm64
: >"$FAKE_LOG"
BLOOD_CODESIGN=robin MACOSX_DEPLOYMENT_TARGET=15.0 passes "a build for macOS" \
    build macos-arm64 1.2.3 "$temp/project" app.main "$temp/built"
grep -q "^build app.main --release --strip-blame --offline --frozen --target aarch64-apple-darwin .* sign= macos=26.0 cpu=generic sysroot= keep=\$" \
    "$FAKE_LOG" || fail "the build for macOS has other options"
grep -q 'putilator_scan.main -- program macos-arm64 ' "$FAKE_LOG" || fail "the program for macOS is not checked"
grep -q "putilator_scan.main -- archive macos-arm64 $name .* robins-mac " "$FAKE_LOG" ||
    fail "the archive for macOS is not checked"
SOURCE_DATE_EPOCH=1700000000 passes "a pack for macOS" pack macos-arm64 1.2.3 "$temp/program" "$temp/mac-out"
sleep 1
SOURCE_DATE_EPOCH=1700000000 passes "the same pack" pack macos-arm64 1.2.3 "$temp/program" "$temp/mac-again"
cmp "$temp/mac-out/$name.tar.gz" "$temp/mac-again/$name.tar.gz" || fail "two packs for macOS differ"
refuses "a pack for Linux with the tar of macOS" "needs GNU tar" pack linux-x64 1.2.6 "$temp/program" "$temp/bad"

# Linux checks and packs it too.
mac=
passes "a scan of macOS on Linux" scan macos-arm64 1.2.3 "$temp/mac-out/$name.tar.gz"
SOURCE_DATE_EPOCH=1700000000 passes "a pack for macOS on Linux" pack macos-arm64 1.2.3 "$temp/program" "$temp/mac-gnu"
cmp "$temp/mac-out/$name.tar.gz" "$temp/mac-gnu/$name.tar.gz" || fail "the two kinds of tar differ"
tar -xOzf "$temp/mac-out/$name.tar.gz" "$name/LIBRARY-LICENSES.txt" >"$temp/output"
grep -qF 'A made-up license' "$temp/output" || fail "the licenses for macOS miss Blood"
if grep -qF -- '- musl' "$temp/output"; then fail "the package for macOS names musl"; fi
[ -z "$(ls -A "$TMPDIR")" ] || fail "temporary files stay"

echo "driver: $count checks passed"
if [ "${1:-}" = --blood ]; then
    cd -- "$here/scan"
    BLOOD_OFFLINE=1 "$compiler" test
else
    echo "scanner: not tested. Run test.sh --blood, which compiles it"
fi
