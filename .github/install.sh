#!/bin/sh
set -eu

version=$1
uname -sm
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1
if [ "$(uname)" = Linux ]; then
  # Homebrew's own image is a download of 1.8 GB, mostly compilers we never run.
  apt-get update -qq
  apt-get install -qq --no-install-recommends ca-certificates curl g++ git make >/dev/null
  mkdir -p /home/linuxbrew/.linuxbrew
  curl -fsSL --retry 5 https://github.com/Homebrew/brew/tarball/main | tar xz --strip-components 1 -C /home/linuxbrew/.linuxbrew
  PATH=/home/linuxbrew/.linuxbrew/bin:$PATH
fi
tap=$(brew --repository)/Library/Taps/putdotio/homebrew-rehearsal
mkdir -p "$tap/Formula"
cp release/putemu.rb "$tap/Formula/"
brew trust --tap putdotio/rehearsal
if [ "$(uname)" = Darwin ]; then
  brew audit --strict --os=all --arch=all --formula putdotio/rehearsal/putemu
fi
sed "s|https://github.com/putdotio/homebrew-tap/releases/download/putemu-v$version|file://$PWD/release|" \
  release/putemu.rb >"$tap/Formula/putemu.rb"
brew install putdotio/rehearsal/putemu
brew test putdotio/rehearsal/putemu
