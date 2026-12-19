#!/usr/bin/env bash
# Package the rugkit app for this Mac: ui-rugkit/bundle-macos.sh <output folder>
# It installs beside the Qt app: its own name and bundle id, same session.
# Fonts are copied from $SPINWAVE_FONTS when set, otherwise downloaded.
set -euo pipefail
out="${1:?usage: bundle-macos.sh <output folder>}"
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")/.."

cargo build --release --locked --manifest-path ui-rugkit/Cargo.toml

app="$out/Spinwave Rugkit.app"
contents="$app/Contents"
if [[ -e "$app" ]]; then
    echo "$app already exists; move it away first" >&2
    exit 1
fi
mkdir -p "$contents/MacOS" "$contents/Resources"
install -m755 ui-rugkit/target/release/spinwave-{rugkit,sign-in} "$contents/MacOS/"
cp LICENSE "$contents/Resources/Spinwave-LICENSE.txt"
sips -s format icns packaging/windows/spinwave.ico --out "$contents/Resources/Spinwave.icns" >/dev/null
if [[ -n "${SPINWAVE_FONTS:-}" ]]; then
    ditto "$SPINWAVE_FONTS" "$contents/Resources/fonts"
else
    bash packaging/fetch-fonts.sh "$contents/Resources/fonts"
fi

cp packaging/macos/Info.plist "$contents/Info.plist"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
plist() { /usr/libexec/PlistBuddy -c "$1" "$contents/Info.plist"; }
plist "Set :CFBundleDisplayName Spinwave Rugkit"
plist "Set :CFBundleName Spinwave Rugkit"
plist "Set :CFBundleExecutable spinwave-rugkit"
plist "Set :CFBundleIdentifier io.github.shadrous.Spinwave.rugkit"
plist "Add :CFBundleShortVersionString string $version"
plist "Add :CFBundleVersion string $version"

codesign --force --sign - "$contents/MacOS/spinwave-sign-in"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "$app"
