#!/bin/sh
set -eu

version=$1
uname -sm
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1
tap=$(brew --repository)/Library/Taps/putdotio/homebrew-rehearsal
mkdir -p "$tap/Formula"
cp release/putemu.rb "$tap/Formula/"
brew trust --tap putdotio/rehearsal
brew audit --strict --formula putdotio/rehearsal/putemu
sed "s|https://github.com/putdotio/homebrew-tap/releases/download/putemu-v$version|file://$PWD/release|" \
  release/putemu.rb >"$tap/Formula/putemu.rb"
brew install putdotio/rehearsal/putemu
brew test putdotio/rehearsal/putemu
