#!/bin/sh
# Builds, packs and checks the archives of putilator. Works offline.
set -eu
LC_ALL=C
export LC_ALL

CLANG_OLDEST=16
# The scanner refuses a program that needs a newer macOS.
MACOS_OLDEST=26.0
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
root=$(CDPATH='' cd -- "$here/../.." && pwd -P)
BLOOD_VERSION=$(sed -n 's/^ *toolchain: "\([^"]*\)".*/\1/p' "$root/app/package.blood")
work=

usage() {
    cat >&2 <<'END'
usage: package.sh preflight <system>
           Check Blood, Clang and the musl sysroot or the macOS SDK. Compiles nothing
       package.sh build <system> <version> <project> <entry> <folder> [<licenses>]
           Build the program, then pack and check it
       package.sh pack <system> <version> <program> <folder> [<licenses>]
           Check a program that is built already, pack it and check the archive
       package.sh scan <system> <version> <archive> [<licenses>]
           Check an archive

  <system>    linux-x64, linux-arm64 or macos-arm64. Build each one on its own system.
              scan checks an archive for any of them
  <licenses>  a folder with one <library>.txt for each library in the program,
              besides Blood and, on Linux, musl

  BLOOD               the compiler (default: blood)
  BLOOD_CC            Clang (default: clang)
  BLOOD_MUSL_SYSROOT  the musl sysroot of <system>. preflight and build need it on Linux
  BLOOD_MACOSX_SDK    the macOS SDK (default: the one of xcrun)
END
    exit 2
}

die() {
    echo "package: $*" >&2
    exit 1
}

cleanup() {
    if [ -n "$work" ]; then rm -rf -- "$work"; fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

start_work() {
    work=$(mktemp -d "${TMPDIR:-/tmp}/putilator-package.XXXXXX")
}

need() {
    command -v "$1" >/dev/null 2>&1 || die "$1 is missing"
}

absolute() {
    # The realpath of macOS has no -e.
    if [ ! -e "$1" ] || ! realpath -- "$1" 2>/dev/null; then die "$1 does not exist"; fi
}

select_system() {
    case $1 in
        linux-x64)
            os=linux arch=x86_64 backend=x86-64 machine='Advanced Micro Devices X86-64' ;;
        linux-arm64)
            os=linux arch=aarch64 backend=aarch64 machine=AArch64 ;;
        macos-arm64)
            os=macos arch=aarch64 ;;
        *) die "no package for $1. Use linux-x64, linux-arm64 or macos-arm64" ;;
    esac
    system=$1
    case $os in
        linux) triple=$arch-unknown-linux-musl ;;
        macos) triple=$arch-apple-darwin ;;
    esac
}

select_version() {
    case $1 in *[!0-9.]*) die "$1 is not a version such as 1.2.3" ;; esac
    printf '%s\n' "$1" | grep -Eqx '(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}' ||
        die "$1 is not a version such as 1.2.3"
    version=$1
    # Clients download it by this name.
    name=putemu-$version-$system
}

check_blood() {
    blood=${BLOOD:-blood}
    need "$blood"
    found=$("$blood" --version) || die "$blood does not run"
    case $found in
        "blood $BLOOD_VERSION" | "blood $BLOOD_VERSION "*) ;;
        *) die "this needs Blood $BLOOD_VERSION, not: $found" ;;
    esac
}

check_clang() {
    cc=${BLOOD_CC:-clang}
    need "$cc"
    found=$("$cc" --version) || die "$cc does not run"
    clang=$(printf '%s\n' "$found" |
        sed -n 's/^.*clang version \([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\).*$/\1/p' | head -n 1)
    [ -n "$clang" ] || die "$cc is not Clang"
    major=${clang%%.*}
    patch=${clang##*.}
    minor=${clang#*.}
    minor=${minor%.*}
    [ "$major" -ge "$CLANG_OLDEST" ] ||
        die "Blood needs Clang $CLANG_OLDEST or newer, and $cc is $clang"
    # Apple counts its own versions, and Xcode brings the linker.
    case $found in *'Apple clang version '*) return ;; esac
    # Blood warns that earlier releases compile some loops wrong.
    if [ "$major" -eq 23 ] &&
        { [ "$minor" -lt 1 ] || { [ "$minor" -eq 1 ] && [ "$patch" -lt 8 ]; }; }; then
        die "Clang $clang compiles some loops wrong. Use 23.1.8 or newer, or another major version"
    fi
    [ "$os" = linux ] || return 0
    "$cc" --print-targets | grep -Eq "^ *$backend +-" || die "$cc cannot build for $arch"
    linker=$("$cc" --target="$triple" --print-prog-name=ld.lld)
    command -v "$linker" >/dev/null 2>&1 || die "$cc finds no ld.lld"
}

check_machine() {
    # An archive prints one line for each object in it.
    machines=$(readelf -h "$1" 2>/dev/null | sed -n 's/^ *Machine: *//p' | sort -u)
    [ "$machines" = "$machine" ] || die "$1 is for '${machines:-no known machine}', not $arch"
}

check_sysroot() {
    [ -n "${BLOOD_MUSL_SYSROOT:-}" ] || die "set BLOOD_MUSL_SYSROOT to the musl sysroot of $system"
    sysroot=$(absolute "$BLOOD_MUSL_SYSROOT")
    libraries=$sysroot/usr/lib/$arch-linux-musl
    headers=$sysroot/usr/include/$arch-linux-musl
    if [ ! -d "$libraries" ] && [ ! -d "$headers" ]; then
        libraries=$sysroot/usr/lib
        headers=$sysroot/usr/include
    fi
    for file in "$headers/stdlib.h" "$headers/features.h" "$headers/bits/alltypes.h" \
        "$libraries/crt1.o" "$libraries/crti.o" "$libraries/crtn.o" "$libraries/libc.a"; do
        [ -f "$file" ] || die "the sysroot of $system has no $file"
    done
    if grep -q '__GLIBC__' "$headers/features.h"; then
        die "$headers has the headers of glibc, not of musl"
    fi
    for file in crt1.o crti.o crtn.o libc.a; do check_machine "$libraries/$file"; done
    if grep -aq 'GNU C Library' "$libraries/libc.a" ||
        ! grep -aqE '__libc_start_main\.l?o' "$libraries/libc.a"; then
        die "$libraries/libc.a is not musl"
    fi
}

check_sdk() {
    sdk=${BLOOD_MACOSX_SDK:-}
    if [ -z "$sdk" ]; then
        need xcrun
        sdk=$(xcrun --sdk macosx --show-sdk-path 2>/dev/null) ||
            die "no macOS SDK. Run xcode-select --install"
    fi
    [ -f "$sdk/usr/lib/libSystem.tbd" ] || die "the macOS SDK has no $sdk/usr/lib/libSystem.tbd"
}

preflight() {
    need realpath
    case $os in
        linux)
            [ "$(uname -s)" = Linux ] || die "build the Linux packages on Linux"
            need readelf
            check_blood
            check_clang
            check_sysroot
            echo "$system: Blood $BLOOD_VERSION, Clang $clang and the musl sysroot are fine"
            ;;
        macos)
            [ "$(uname -s) $(uname -m)" = 'Darwin arm64' ] ||
                die "build the macOS package on a Mac with Apple silicon"
            check_blood
            check_clang
            check_sdk
            echo "$system: Blood $BLOOD_VERSION, Clang $clang and the macOS SDK are fine"
            ;;
    esac
}

section() {
    printf '\n%s\n\n- %s\n\n' \
        '===============================================================================' "$1"
    cat -- "$2"
}

write_licenses() {
    musl=$here/../release/licenses/musl.txt
    [ "$os" != linux ] || [ -f "$musl" ] || die "$musl is missing"
    program=$(command -v "$blood")
    toolchain=$(dirname -- "$(absolute "$program")")
    for file in LICENSE UNICODE-LICENSE.txt THIRD-PARTY-NOTICES.md; do
        [ -s "$toolchain/$file" ] || die "Blood has no $file next to its program"
    done
    {
        echo 'putilator contains these libraries.'
        section Blood "$toolchain/LICENSE"
        # A program for macOS uses the C library of the system.
        if [ "$os" = linux ]; then section musl "$musl"; fi
        section Blood-third-party "$toolchain/THIRD-PARTY-NOTICES.md"
        section Unicode "$toolchain/UNICODE-LICENSE.txt"
        if [ -n "$1" ]; then
            [ -d "$1" ] || die "$1 is not a folder"
            for file in "$1"/*.txt; do
                [ -s "$file" ] || die "$1 has no license, or an empty one"
                section "$(basename -- "$file" .txt)" "$file"
            done
        fi
    } >"$work/LIBRARY-LICENSES.txt"
}

# Runs the scanner with the names of this machine, which no package may show.
scanner() {
    set -- "$@" --traces "$root" "${HOME:-}" "$(uname -n | cut -d . -f 1)" "${RUNNER_NAME:-}" \
        "${sysroot:-}" "${project:-}" "$work"
    (
        cd -- "$here/scan"
        BLOOD_OFFLINE=1 "$blood" run putilator_scan.main -- "$@"
    )
}

scan_archive() {
    scanner archive "$system" "$name" "$1" "$root/LICENSE" "$work/LIBRARY-LICENSES.txt"
}

# Writes $work/$name.tar with the same bytes for the same files.
write_tar() {
    epoch=${SOURCE_DATE_EPOCH:-0}
    if [ "$tar" = gnu ]; then
        tar -C "$work" --format=ustar --sort=name --mtime="@$epoch" \
            --owner=root:0 --group=root:0 -cf "$work/$name.tar" "$name"
        return
    fi
    # The tar of macOS sorts nothing, sets no time and would add the attributes of macOS.
    stamp=$(date -u -r "$epoch" +%Y%m%d%H%M.%S)
    set -- "$name/LIBRARY-LICENSES.txt" "$name/LICENSE" "$name/putemu" "$name/putilator"
    (
        cd -- "$work"
        TZ=UTC0 touch -h -t "$stamp" "$@" "$name"
        COPYFILE_DISABLE=1 tar --format=ustar --no-xattrs --uid=0 --gid=0 --uname=root --gname=root \
            -n -cf "$name.tar" "$name" "$@"
    )
}

pack() {
    program=$1
    folder=$2
    case $os:$(tar --version) in
        *'GNU tar'*) tar=gnu ;;
        macos:bsdtar*) tar=bsd ;;
        *) die "this needs GNU tar" ;;
    esac
    if [ ! -f "$program" ] || [ -L "$program" ]; then die "$program is not a file"; fi
    mkdir -p -- "$folder"
    folder=$(absolute "$folder")
    archive=$name.tar.gz
    if [ -e "$folder/$archive" ] || [ -L "$folder/$archive" ]; then
        die "$folder/$archive exists already"
    fi
    content=$work/$name
    mkdir "$content"
    cp -- "$program" "$content/putilator"
    # One program. It answers to its old name too.
    ln -s putilator "$content/putemu"
    cp -- "$root/LICENSE" "$content/LICENSE"
    cp -- "$work/LIBRARY-LICENSES.txt" "$content/LIBRARY-LICENSES.txt"
    chmod 755 "$content" "$content/putilator"
    chmod 644 "$content/LICENSE" "$content/LIBRARY-LICENSES.txt"
    scanner program "$system" "$content/putilator"
    write_tar
    gzip -n -9 "$work/$name.tar"
    scan_archive "$work/$archive"
    # Only a checked archive gets here.
    cp -- "$work/$archive" "$folder/.$archive.$$"
    mv -- "$folder/.$archive.$$" "$folder/$archive"
    echo "$folder/$archive"
}

build() {
    project=$(absolute "$1")
    [ -f "$project/package.blood" ] || die "$project has no package.blood"
    if [ -e "$project/package.lock" ] && [ -z "$licenses" ]; then
        die "$project uses packages. Give the folder with their licenses"
    fi
    preflight
    if [ "$project" = "$(absolute "$here/../../app")" ]; then
        (cd "$here/../embed" && "$blood" run embed.main --release --offline --frozen -- "$version")
    fi
    (
        # These keep symbols, paths or test code in a program, or sign it with a name.
        unset BLOOD_KEEP_SYMS BLOOD_KEEP_STAGE BLOOD_EMIT_RELOCS BLOOD_LD BLOOD_RT_GUARD \
            BLOOD_RT_SCRUB BLOOD_PGO_GENERATE BLOOD_PGO_USE BLOOD_CODESIGN
        case $os in
            linux) export BLOOD_MUSL_SYSROOT="$sysroot" ;;
            macos) export MACOSX_DEPLOYMENT_TARGET=$MACOS_OLDEST ;;
        esac
        cd -- "$project"
        # The default CPU of x64 needs AVX2.
        BLOOD_OFFLINE=1 BLOOD_CPU=generic BLOOD_CC=$cc \
            "$blood" build "$2" --release --strip-blame --offline --frozen --target "$triple" -o "$work/built"
    )
    pack "$work/built" "$3"
}

[ $# -ge 2 ] || usage
task=$1
select_system "$2"
shift 2
licenses=
case $task in
    preflight)
        [ $# -eq 0 ] || usage
        preflight
        ;;
    build)
        if [ $# -lt 4 ] || [ $# -gt 5 ]; then usage; fi
        select_version "$1"
        if [ -n "${5:-}" ]; then licenses=$(absolute "$5"); fi
        check_blood
        start_work
        write_licenses "$licenses"
        build "$2" "$3" "$4"
        ;;
    pack)
        if [ $# -lt 3 ] || [ $# -gt 4 ]; then usage; fi
        select_version "$1"
        check_blood
        start_work
        write_licenses "${4:-}"
        pack "$2" "$3"
        ;;
    scan)
        if [ $# -lt 2 ] || [ $# -gt 3 ]; then usage; fi
        select_version "$1"
        check_blood
        archive=$(absolute "$2")
        [ "$(basename -- "$archive")" = "$name.tar.gz" ] || die "$archive is not named $name.tar.gz"
        start_work
        write_licenses "${3:-}"
        scan_archive "$archive"
        ;;
    *) usage ;;
esac
