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

qt_libs=$("${QMAKE:-qmake}" -query QT_INSTALL_LIBS)
qt_plugins=$("${QMAKE:-qmake}" -query QT_INSTALL_PLUGINS)
deploy_args=("-qmldir=$PWD/qml" "-libpath=$qt_libs" -no-plugins -no-codesign)
for plugin in platforms/libqcocoa.dylib platforms/libqoffscreen.dylib \
    imageformats/libqgif.dylib imageformats/libqjpeg.dylib imageformats/libqsvg.dylib \
    tls/libqsecuretransportbackend.dylib; do
    install -d "$contents/PlugIns/${plugin%/*}"
    install -m755 "$qt_plugins/$plugin" "$contents/PlugIns/$plugin"
    deploy_args+=("-executable=$contents/PlugIns/$plugin")
done
cat > "$contents/Resources/qt.conf" <<'CONF'
[Paths]
Plugins = PlugIns
QmlImports = Resources/qml
CONF
macdeployqt "$app" "${deploy_args[@]}"

# The official Qt SDK contains both architectures. Keep only the one used
# by this package before signing each library and then the enclosing app.
mkdir "$stage/thin"
ditto --arch "$arch" "$app" "$stage/thin/Spinwave.app"
app="$stage/thin/Spinwave.app"
contents="$app/Contents"
find "$contents" -type f -name '*.dylib' -exec codesign --force --sign - {} +
find "$contents/Frameworks" -depth -type d -name '*.framework' -exec codesign --force --sign - {} +
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"

# Exercise QML from the bundle in a clean environment before archiving.
mkdir "$stage/smoke"
env -u SPINWAVE_QML_DIR -u QT_PLUGIN_PATH -u QML_IMPORT_PATH \
    XDG_CONFIG_HOME="$stage/smoke" XDG_CACHE_HOME="$stage/smoke" \
    QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software \
    "$contents/MacOS/spinwave" > "$stage/smoke.log" 2>&1 &
smoke_pid=$!
for ((attempt = 0; attempt < 20; attempt++)); do
    if grep -q '^session restore' "$stage/smoke.log" || ! kill -0 "$smoke_pid" 2>/dev/null; then
        break
    fi
    sleep 1
done
if ! kill -0 "$smoke_pid" 2>/dev/null; then
    cat "$stage/smoke.log"
    exit 1
fi
kill "$smoke_pid"
wait "$smoke_pid" 2>/dev/null || true
if ! grep -q '^session restore' "$stage/smoke.log" || grep -q 'failed to load component' "$stage/smoke.log"; then
    cat "$stage/smoke.log"
    exit 1
fi

mkdir -p "$out"
ditto -c -k --sequesterRsrc --keepParent "$app" "$out/Spinwave-macos-$arch.zip"
