import QtQuick
import QtQuick.Controls.Basic
import "../theme"

// Interrupteur. `checked` suit l'état du service et ne change pas au clic : lui seul dit ce qui est vrai.
AbstractButton {
    id: root

    signal asked(bool on)

    checkable: false
    onClicked: asked(!checked)
    focusPolicy: Qt.StrongFocus
    hoverEnabled: true
    implicitWidth: 40
    implicitHeight: 22
    padding: 0
    Accessible.role: Accessible.CheckBox
    Accessible.name: text
    Accessible.checked: checked

    HoverHandler { cursorShape: Qt.PointingHandCursor }

    background: Rectangle {
        radius: height / 2
        color: root.checked ? (root.hovered ? Theme.accentHover : Theme.accent)
            : root.hovered ? Theme.controlHover : Theme.control

        Behavior on color { ColorAnimation { duration: Theme.animDuration } }

        FocusRing {
            anchors.margins: -3
            radius: height / 2
            visible: root.visualFocus
        }
    }
    contentItem: Item {
        Rectangle {
            width: 14
            height: 14
            y: 4
            x: root.checked ? root.width - 4 - width : 4
            radius: height / 2
            color: root.checked ? Theme.accentInk : Theme.textSecondary

            Behavior on x { NumberAnimation { duration: Theme.animDuration } }
        }
    }
}
