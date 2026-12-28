import QtQuick
import QtQuick.Controls.Basic
import "../theme"

// Champ de saisie.
TextField {
    id: root

    implicitHeight: 30
    leftPadding: 10
    rightPadding: 10
    color: Theme.textPrimary
    placeholderTextColor: Theme.textMuted
    selectionColor: Theme.accent
    selectedTextColor: Theme.accentInk
    font.family: Theme.fontFamily
    font.pixelSize: Theme.fontSizeBody
    verticalAlignment: TextInput.AlignVCenter
    Accessible.name: placeholderText

    background: Rectangle {
        radius: Theme.radius
        color: Theme.control

        FocusRing { visible: root.activeFocus }
    }
}
