#!/usr/bin/env bash
# Download Microsoft's shader compiler and its licenses into $1. The app starts
# faster with it, and without it crashes on PCs that have no graphics card (a
# bug in Windows' software renderer).
set -euo pipefail
out="$1"
version=1.10.2611.19
sum=df55c8830e00dbda9b43331bc9fded0c48f9429f5ca1a5349d8b5aac4bb22a9d
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL --retry 5 --retry-all-errors -o "$tmp/dxc.zip" \
    "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.dxc/$version/microsoft.direct3d.dxc.$version.nupkg"
echo "$sum *$tmp/dxc.zip" | sha256sum -c -
# Git Bash has no unzip.
(cd "$tmp" && 7z e -bso0 dxc.zip build/native/bin/x64/dxcompiler.dll 'LICEN*-*.txt')
cp "$tmp/dxcompiler.dll" "$out/"
for text in "$tmp"/LICEN*-*.txt; do
    cp "$text" "$out/dxcompiler-$(basename "$text")"
done
