#!/bin/bash
# Stage the Linux x64 minimal runtime from the already reviewed exact archive.
set -euo pipefail
umask 077
archive=$1
destination=$2
name='cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_linux64_minimal'
sha256=c0bac72cf0bc15e49940d5e59768c6c83f5a0b883e7ae01b025bf3bb6963db07
printf '%s  %s\n' "$sha256" "$archive" | sha256sum --strict --check
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
tar -xjf "$archive" -C "$scratch" --no-same-owner --no-same-permissions
mkdir -m 700 "$destination"
cp -R -- "$scratch/$name/Release/." "$scratch/$name/Resources/." "$destination/"
cp -- "$scratch/$name/LICENSE.txt" "$scratch/$name/CREDITS.html" "$destination/"
cp -R -- "$scratch/$name/include" "$scratch/$name/cmake" "$scratch/$name/libcef_dll" "$scratch/$name/CMakeLists.txt" "$destination/"
printf '{"type":"minimal","name":"%s.tar.bz2","sha1":"ec558d6b418d5e31c8ee630f53c3983128d1cbe0"}\n' "$name" > "$destination/archive.json"
