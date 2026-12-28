pragma ComponentBehavior: Bound
import QtQuick
import "../theme"

// Même dessin que data/hdg-share.svg, dans un repère de 512, sans son cadre.
Item {
    id: root

    readonly property real unit: width / 512

    component Bar: Rectangle {
        property rect area

        x: area.x * root.unit
        y: area.y * root.unit
        width: area.width * root.unit
        height: area.height * root.unit
    }

    implicitWidth: 32
    implicitHeight: 32
    Accessible.ignored: true

    // Un point tombe dans un bac ouvert.
    Bar { area: Qt.rect(101, 276, 50, 140); color: Theme.dim }
    Bar { area: Qt.rect(361, 276, 50, 140); color: Theme.dim }
    Bar { area: Qt.rect(101, 366, 310, 50); color: Theme.dim }
    Bar { area: Qt.rect(231, 196, 50, 130); color: Theme.accent }
    Rectangle {
        x: 256 * root.unit - width / 2
        y: 128 * root.unit - height / 2
        width: 64 * root.unit
        height: width
        radius: width / 2
        color: Theme.textPrimary
    }
}
