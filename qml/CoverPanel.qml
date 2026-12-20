import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import spinwave

// Art pane (360px, radius 28): the current cover with the queue-position
// chip. Only shown while a song is loaded (main.qml slides it in); a plain
// tile fills in while the cover downloads. With lyrics on, the cover blurs
// under a dark tint and the song's lyrics scroll on top. Layout only.
Rectangle {
    id: pane
    radius: 28
    clip: true
    color: Theme.primaryContainer

    readonly property bool motion: Backend.isPlaying && !Backend.lowPerformance
    property bool lyricsOn: false
    // Parsed lyrics ({lines, times, source}); null while loading / off.
    property var lyrics: null
    readonly property bool timed: pane.lyrics !== null && pane.lyrics.times.length > 0
    // The line being sung.
    property int line: -1

    // Find the line being sung and sleep until the next one.
    function followSong() {
        lineClock.stop()
        if (!pane.timed) { pane.line = -1; return }
        var now = Backend.positionMs()
        var times = pane.lyrics.times
        var next = 0
        while (next < times.length && times[next] <= now) next++
        pane.line = next - 1
        if (next < times.length && Backend.isPlaying) {
            lineClock.interval = Math.max(10, Math.min(1000, times[next] - now + 1))
            lineClock.start()
        }
    }
    Timer { id: lineClock; onTriggered: pane.followSong() }

    function loadLyrics() {
        if (!pane.lyricsOn || Backend.videoId.length === 0) {
            lyricsPoll.stop()
            pane.lyrics = null
            return
        }
        var raw = Backend.lyricsJson()
        if (raw.length === 0) {
            pane.lyrics = null
            lyricsPoll.start()
            return
        }
        lyricsPoll.stop()
        pane.lyrics = JSON.parse(raw)
        pane.followSong()
    }
    Timer { id: lyricsPoll; interval: 300; repeat: true; onTriggered: pane.loadLyrics() }
    onLyricsOnChanged: loadLyrics()
    Connections {
        target: Backend
        function onVideoIdChanged() { pane.loadLyrics() }
        function onIsPlayingChanged() { pane.followSong() }
        function onPositionChanged() { pane.followSong() }
    }

    RoundImage {
        id: art
        anchors.fill: parent
        radius: pane.radius
        source: Backend.coverSource
    }

    // Lyrics: blurred cover (GPU only; software rendering gets a stronger
    // tint instead), dark tint, then the scrolling text. Built only while
    // lyrics are on, so the blur's offscreen buffers don't exist otherwise.
    Loader {
        anchors.fill: parent
        active: pane.lyricsOn
        sourceComponent: lyricsLayer
    }
    Component {
        id: lyricsLayer
        Item {
            Image {
                id: blurSource
                anchors.fill: parent
                source: Backend.coverSource
                // It's blurred to mush anyway: a tiny decode looks the same.
                sourceSize: Qt.size(96, 96)
                fillMode: Image.PreserveAspectCrop
                asynchronous: true
                visible: false
            }
            Rectangle {
                id: blurMask
                anchors.fill: parent
                radius: pane.radius
                layer.enabled: true
                visible: false
            }
            MultiEffect {
                id: blurFx
                anchors.fill: parent
                source: blurSource
                autoPaddingEnabled: false
                blurEnabled: true
                blur: 1.0
                blurMax: 64
                maskEnabled: true
                maskSource: blurMask
                maskThresholdMin: 0.5
                maskSpreadAtMin: 1.0
                visible: blurSource.status === Image.Ready && GraphicsInfo.api !== GraphicsInfo.Software
            }
            Rectangle {
                anchors.fill: parent
                radius: pane.radius
                color: Qt.rgba(0, 0, 0, blurFx.visible ? 0.55 : 0.85)
            }
            ListView {
                id: lyricsList
                anchors.fill: parent
                anchors.topMargin: 60
                anchors.bottomMargin: 12
                anchors.leftMargin: 28
                anchors.rightMargin: 28
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                spacing: pane.timed ? 14 : 6
                // Keep the line being sung in the upper half, unless someone is scrolling.
                function follow() {
                    if (!handsOff.running && !moving) currentIndex = pane.timed ? pane.line : -1
                }
                Connections {
                    target: pane
                    function onLineChanged() { lyricsList.follow() }
                }
                highlightRangeMode: ListView.ApplyRange
                preferredHighlightBegin: height * 0.3
                preferredHighlightEnd: height * 0.45
                highlightMoveDuration: Backend.lowPerformance ? 0 : 350
                onMovementEnded: handsOff.restart()
                Timer { id: handsOff; interval: 4000 }
                model: pane.lyrics ? pane.lyrics.lines : []
                onModelChanged: { handsOff.stop(); positionViewAtBeginning(); follow() }
                delegate: Text {
                    required property string modelData
                    required property int index
                    width: lyricsList.width
                    text: modelData.length > 0 ? modelData : " "
                    color: Qt.rgba(1, 1, 1, !pane.timed ? 0.92 : index === pane.line ? 1 : 0.45)
                    font.family: "Google Sans Flex"
                    font.pixelSize: 22
                    font.weight: Font.DemiBold
                    wrapMode: Text.WordWrap
                    TapHandler {
                        enabled: pane.timed
                        onTapped: {
                            handsOff.stop()
                            Backend.seekToMs(pane.lyrics.times[index])
                            pane.followSong()
                            lyricsList.follow()
                        }
                    }
                }
                footer: Text {
                    width: lyricsList.width
                    topPadding: 20
                    bottomPadding: 16
                    visible: pane.lyrics !== null && pane.lyrics.source.length > 0
                    text: pane.lyrics ? pane.lyrics.source : ""
                    color: Qt.rgba(1, 1, 1, 0.6)
                    font.family: "Roboto"
                    font.pixelSize: 12
                    wrapMode: Text.WordWrap
                }
            }
            Text {
                anchors.centerIn: parent
                width: parent.width - 56
                visible: pane.lyrics === null || pane.lyrics.lines.length === 0
                text: Backend.videoId.length === 0 ? qsTr("Play a song to see its lyrics")
                    : pane.lyrics === null ? qsTr("Loading lyrics…") : qsTr("No lyrics for this song")
                color: Qt.rgba(1, 1, 1, 0.8)
                font.family: "Google Sans Flex"
                font.pixelSize: 18
                font.weight: Font.Medium
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
            }
        }
    }

    // "Track N of M" chip (hidden until something is queued).
    Rectangle {
        x: 12; y: 12 // pane radius 28 - chip radius 16
        visible: Backend.queuePosition > 0
        height: 32
        width: chipRow.implicitWidth + 26
        radius: 16
        color: Theme.inverseSurface
        RowLayout {
            id: chipRow
            anchors.verticalCenter: parent.verticalCenter
            x: 12
            spacing: 8
            EqBars { barColor: Theme.inversePrimary; running: pane.motion }
            Text {
                text: qsTr("Track %1 of %2").arg(Backend.queuePosition).arg(Backend.queuePosition - 1 + Backend.queueCount)
                color: Theme.inverseOnSurface
                font.family: "Google Sans Flex"
                font.pixelSize: 13
                font.weight: Font.Medium
            }
        }
    }
}
