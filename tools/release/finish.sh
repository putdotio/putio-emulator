#!/bin/sh
# Run from the checkout. Only write the formula after every archive passes.
set -eu
version=$1
folder=$2
case "$folder" in
  /*) ;;
  *) folder="$PWD/$folder" ;;
esac
(
  cd tools/package/scan
  "${BLOOD:-blood}" run archive.main --release --offline --frozen -- check "$version" "$folder"
)
(
  cd tools/release/planner
  "${BLOOD:-blood}" run planner.main --release --offline --frozen -- check-text "$version" "$folder"
)
