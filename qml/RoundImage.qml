import QtQuick
import spinwave

// Async cover art clipped to a rounded rectangle. `ready` is true once the
// image loaded, so callers can show their fallback underneath until then.
// One shader pass samples the Image's own texture and fades the corners, so
// a card costs one texture: no offscreen layer, no mask texture per image.
// Set `sourceSize` to the drawn size (2x for Retina) so the decode is small.
Item {
    id: round
    property alias source: img.source
    property alias sourceSize: img.sourceSize
    property real radius: 16
    readonly property bool ready: img.status === Image.Ready && String(img.source).length > 0
    readonly property bool software: GraphicsInfo.api === GraphicsInfo.Software

    Image {
        id: img
        anchors.fill: parent
        asynchronous: true
        cache: true
        fillMode: Image.PreserveAspectCrop
        // The software scenegraph can't run shaders: square corners there.
        visible: round.software && round.ready
    }

    ShaderEffect {
        anchors.fill: parent
        visible: round.ready && !round.software
        property variant source: img
        property size size: Qt.size(width, height)
        property real radius: Math.min(round.radius, width / 2, height / 2)
        // PreserveAspectCrop by hand: the texture is the whole image, so
        // sample the centred window that matches the item's aspect.
        readonly property real imageAspect: img.implicitHeight > 0 ? img.implicitWidth / img.implicitHeight : 1
        readonly property real itemAspect: height > 0 ? width / height : 1
        property rect crop: imageAspect > itemAspect
            ? Qt.rect((1 - itemAspect / imageAspect) / 2, 0, itemAspect / imageAspect, 1)
            : Qt.rect(0, (1 - imageAspect / itemAspect) / 2, 1, imageAspect / itemAspect)
        fragmentShader: "shaders/roundimage.frag.qsb"
    }
}
