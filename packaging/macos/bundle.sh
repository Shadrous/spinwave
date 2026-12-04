#!/usr/bin/env bash
# Run from the repository root with the release executable and Qt SDK ready.
set -euo pipefail

exe="$1"
out="$2"
arch=$(uname -m)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

app="$stage/Spinwave.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
install -m755 "$exe" "$contents/MacOS/spinwave"
cp packaging/macos/Info.plist "$contents/Info.plist"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
/usr/libexec/PlistBuddy -c "Add :CFBundleShortVersionString string $version" "$contents/Info.plist"
/usr/libexec/PlistBuddy -c "Add :CFBundleVersion string $version" "$contents/Info.plist"
cp -R qml "$contents/Resources/qml"
cp LICENSE "$contents/Resources/Spinwave-LICENSE.txt"
sips -s format icns packaging/windows/spinwave.ico --out "$contents/Resources/Spinwave.icns"
bash packaging/fetch-fonts.sh "$contents/Resources/fonts"

macdeployqt "$app" "-qmldir=$PWD/qml"
codesign --verify --deep --strict "$app"
test -f "$contents/PlugIns/platforms/libqcocoa.dylib"
test -f "$contents/Resources/qml/QtQuick/Effects/qmldir" || test -f "$contents/Resources/qml/QtQuick/Effects/libeffectsplugin.dylib"
mkdir -p "$out"
ditto -c -k --sequesterRsrc --keepParent "$app" "$out/Spinwave-macos-$arch.zip"
