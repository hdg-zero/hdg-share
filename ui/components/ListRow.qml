import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import "../theme"

// Ligne d'une liste : un pictogramme, un nom, une précision, et des actions à droite.
AbstractButton {
    id: root

    property string glyph: ""
    property color tint: Theme.textSecondary
    property string detail: ""
    property color detailColor: Theme.textMuted
    // Un clic sur la ligne agit. Sinon, seules ses actions le font.
    property bool active: true
    // Les flèches passent d'une ligne à l'autre.
    readonly property bool navigable: true
    default property alias actions: actions.data

    // Suppr, ou Maj + Entrée : la seconde action de la ligne.
    signal removed()
    signal alternate()

    Layout.fillWidth: true
    Layout.leftMargin: -Theme.spacingMd
    Layout.rightMargin: -Theme.spacingMd
    leftPadding: Theme.spacingMd
    rightPadding: Theme.spacingMd
    topPadding: 9
    bottomPadding: 9
    focusPolicy: Qt.StrongFocus
    hoverEnabled: true
    Accessible.name: text
    Accessible.description: detail

    Keys.onDeletePressed: removed()
    Keys.onPressed: event => {
        if (event.modifiers & Qt.ShiftModifier && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)) {
            alternate();
            event.accepted = true;
        }
    }

    HoverHandler {
        id: pointer
        cursorShape: root.active ? Qt.PointingHandCursor : Qt.ArrowCursor
    }
    background: Rectangle {
        radius: Theme.radius
        color: pointer.hovered && root.active ? Theme.surface : "transparent"

        FocusRing { visible: root.visualFocus }
    }
    contentItem: RowLayout {
        spacing: Theme.spacingMd

        Glyph {
            size: 17
            text: root.glyph
            color: root.tint
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 3

            UiText {
                Layout.fillWidth: true
                text: root.text
                elide: Text.ElideMiddle
                font.pixelSize: Theme.fontSizeName
            }
            UiText {
                visible: text !== ""
                Layout.fillWidth: true
                text: root.detail
                color: root.detailColor
                wrapMode: Text.Wrap
                maximumLineCount: 3
                font.pixelSize: Theme.fontSizeSmall
                font.features: ({ tnum: 1 })
            }
        }
        RowLayout {
            id: actions
            spacing: Theme.spacingXs
        }
    }
}
