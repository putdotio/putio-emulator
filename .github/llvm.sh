#!/bin/sh
# Extract the distribution's signed packages into this job's temporary directory.
set -eu
if command -v clang >/dev/null && command -v ld.lld >/dev/null; then
  clang --version
  ld.lld --version
  exit 0
fi
root=$(mktemp -d "$RUNNER_TEMP/llvm.XXXXXXXX")
cd "$root"
case "$(dpkg --print-architecture)" in
  amd64) arch=x86_64-linux-gnu ;;
  arm64) arch=aarch64-linux-gnu ;;
  *) echo 'Expected a Linux x64 or ARM64 runner' >&2; exit 1 ;;
esac
select_toolchain() {
  for version in 21 20 19 18 17 16; do
    if apt-get -s --no-install-recommends install "clang-$version" "lld-$version" >plan 2>diagnostic; then
      return 0
    fi
  done
  return 1
}
if ! select_toolchain; then
  mkdir -p lists/partial
  echo "Dir::State::lists \"$root/lists\";" >apt.conf
  export APT_CONFIG="$root/apt.conf"
  apt-get update
  select_toolchain || { cat plan diagnostic >&2; exit 1; }
fi
awk '/^Inst / {print $2}' plan >packages
printf '%s\n' "clang-$version" "lld-$version" "libclang-common-$version-dev" >>packages
sort -u packages | xargs apt-get download
for file in ./*.deb; do dpkg-deb -x "$file" .; done
bin="$root/usr/lib/llvm-$version/bin"
export LD_LIBRARY_PATH="$root/usr/lib/$arch${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
"$bin/clang" --version
"$bin/ld.lld" --version
echo "$bin" >>"$GITHUB_PATH"
echo "LD_LIBRARY_PATH=$LD_LIBRARY_PATH" >>"$GITHUB_ENV"
