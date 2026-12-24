#!/bin/sh
set -eu

version=$1
uname -sm
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1
tap=$(brew --repository)/Library/Taps/putdotio/homebrew-rehearsal
mkdir -p "$tap/Formula"
cp release/putemu.rb "$tap/Formula/"
brew trust --tap putdotio/rehearsal
brew readall --os=all --arch=all putdotio/rehearsal
brew audit --strict --formula putdotio/rehearsal/putemu
sed "s|https://github.com/putdotio/homebrew-tap/releases/download/putemu-v$version|file://$PWD/release|" \
  release/putemu.rb >"$tap/Formula/putemu.rb"
brew install putdotio/rehearsal/putemu
brew test putdotio/rehearsal/putemu

program=$(brew --prefix)/bin/putemu
[ "$("$program" --version)" = "putemu $version" ]
out=$(mktemp -d)
"$program" start --port 0 >"$out/log" &
trap 'kill $!; rm -r "$out"' EXIT
tries=0
until grep -q '^Play a video' "$out/log"; do
  tries=$((tries + 1))
  [ "$tries" -lt 50 ]
  sleep 0.2
done
cat "$out/log"
curl -fsS -o "$out/video.mp4" "$(sed -n 's/^Play a video in your browser: //p' "$out/log")"
cmp "$out/video.mp4" crates/putemu/assets/counter.mp4
