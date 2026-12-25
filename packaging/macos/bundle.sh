#!/usr/bin/env bash
# Build and package the app for this Mac: packaging/macos/bundle.sh <output folder>
# Makes Spinwave.app and Spinwave-macos-<arch>.zip there.
# Fonts are copied from $SPINWAVE_FONTS when set, otherwise downloaded.
set -euo pipefail
out="${1:?usage: bundle.sh <output folder>}"
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")/../.."

app="$out/Spinwave.app"
contents="$app/Contents"
if [[ -e "$app" ]]; then
    echo "$app already exists; move it away first" >&2
    exit 1
fi
cargo build --release --locked

mkdir -p "$contents/MacOS" "$contents/Resources"
install -m755 "${CARGO_TARGET_DIR:-target}"/release/spinwave{,-sign-in} "$contents/MacOS/"
cp LICENSE "$contents/Resources/Spinwave-LICENSE.txt"
cp packaging/macos/Spinwave.icns "$contents/Resources/Spinwave.icns"
if [[ -n "${SPINWAVE_FONTS:-}" ]]; then
    ditto "$SPINWAVE_FONTS" "$contents/Resources/fonts"
else
    bash packaging/fetch-fonts.sh "$contents/Resources/fonts"
fi

cp packaging/macos/Info.plist "$contents/Info.plist"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
plist() { /usr/libexec/PlistBuddy -c "$1" "$contents/Info.plist"; }
plist "Add :CFBundleShortVersionString string $version"
plist "Add :CFBundleVersion string $version"

codesign --force --sign - "$contents/MacOS/spinwave-sign-in"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
ditto -c -k --sequesterRsrc --keepParent "$app" "$out/Spinwave-macos-$(uname -m).zip"
echo "$app"
