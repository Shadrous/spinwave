#!/usr/bin/env bash
# Build and package the app for Windows, from Git Bash there:
# packaging/windows/bundle.sh <output folder>
# Makes the folder Spinwave and Spinwave-windows-x64.zip there.
# Downloads the shader compiler, and the fonts unless $SPINWAVE_FONTS has them.
set -euo pipefail
out="${1:?usage: bundle.sh <output folder>}"
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")/../.."

app="$out/Spinwave"
if [[ -e "$app" ]]; then
    echo "$app already exists; move it away first" >&2
    exit 1
fi
cargo build --release --locked

mkdir -p "$app"
cp "${CARGO_TARGET_DIR:-target}"/release/spinwave{,-sign-in}.exe "$app/"
cp LICENSE "$app/Spinwave-LICENSE.txt"
bash packaging/windows/fetch-dxc.sh "$app"
if [[ -n "${SPINWAVE_FONTS:-}" ]]; then
    cp -r "$SPINWAVE_FONTS" "$app/fonts"
else
    bash packaging/fetch-fonts.sh "$app/fonts"
fi
(cd "$out" && 7z a -bso0 Spinwave-windows-x64.zip Spinwave)
echo "$app"
