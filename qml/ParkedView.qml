import QtQuick

// Builds its view the first time it's shown and frees it once it has been
// hidden for `keepMs`, so screens you aren't using hold no rows, images or
// delegates. Quick back-and-forth keeps the view (and its scroll) alive;
// after that it rebuilds from Rust's caches.
Loader {
    id: park
    property bool shown: false
    property int keepMs: 30000

    visible: shown
    // Not a binding: hiding must not unload at once, only after `keepMs`.
    active: false
    Component.onCompleted: if (shown) active = true
    onShownChanged: {
        if (shown) {
            release.stop()
            active = true
        } else {
            release.restart()
        }
    }
    Timer {
        id: release
        interval: park.keepMs
        onTriggered: park.active = false
    }
}
