import QtQuick
import QtQuick.Layouts
import "../components"
import "../services"
import "../theme"

// Raison d'un refus, en bas de la page.
Rectangle {
    id: root

    // Dernier message : il reste lisible pendant qu'il s'efface.
    property string last: ""
    readonly property bool shown: Agent.notice !== "" || (hover.hovered && last !== "")

    anchors.horizontalCenter: parent.horizontalCenter
    anchors.bottom: parent.bottom
    anchors.bottomMargin: Theme.spacingLg
    visible: opacity > 0
    opacity: shown ? 1 : 0
    width: Math.min(parent.width - 2 * Theme.spacingLg, content.implicitWidth + 32)
    height: content.height + 20
    radius: Theme.radius
    color: Theme.control
    Accessible.role: Accessible.AlertMessage
    Accessible.name: last

    Behavior on opacity { NumberAnimation { duration: Theme.animDuration } }

    Connections {
        target: Agent
        function onNoticeChanged() {
            if (Agent.notice !== "") {
                root.last = Agent.notice;
            }
        }
    }
    HoverHandler { id: hover }
    TapHandler { onTapped: Agent.dismiss() }

    RowLayout {
        id: content
        anchors.centerIn: parent
        width: parent.width - 32
        spacing: Theme.spacingSm

        Glyph {
            size: 14
            text: Glyphs.warning
            color: Theme.danger
        }
        UiText {
            Layout.fillWidth: true
            text: root.last
            wrapMode: Text.Wrap
            maximumLineCount: 5
        }
    }
}
