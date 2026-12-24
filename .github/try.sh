#!/bin/sh
set -eu

program=$1 version=$2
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
