import QtQuick
import QtQuick.Controls.Basic
import "../theme"

// Bouton. `primary` : l'action attendue.
AbstractButton {
    id: root

    property bool primary: false
    readonly property bool lit: hovered || pressed
    readonly property color ink: primary ? Theme.accentInk : Theme.textPrimary

    focusPolicy: Qt.StrongFocus
    hoverEnabled: true
    leftPadding: 13
    rightPadding: 13
    implicitHeight: 30
    opacity: enabled ? 1 : 0.4
    Accessible.name: text

    HoverHandler { cursorShape: Qt.PointingHandCursor }

    background: Rectangle {
        radius: Theme.radius
        color: root.primary ? (root.lit ? Theme.accentHover : Theme.accent)
            : root.lit ? Theme.controlHover : Theme.control

        Behavior on color { ColorAnimation { duration: Theme.animDuration } }

        FocusRing {
            anchors.margins: root.primary ? -3 : 0
            radius: Theme.radius - anchors.margins
            visible: root.visualFocus
        }
    }

    contentItem: UiText {
        text: root.text
        color: root.ink
        font.weight: root.primary ? Font.Medium : Font.Normal
        verticalAlignment: Text.AlignVCenter
    }
}
