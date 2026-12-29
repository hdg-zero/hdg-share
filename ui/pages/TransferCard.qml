import QtQuick
import QtQuick.Layouts
import "../components"
import "../services"
import "../theme"

// Envoi en cours, reçu ou émis.
ColumnLayout {
    id: root

    property var transfer: ({ id: 0, outgoing: false, waiting: false, device: "", file: "", files: 0, files_done: 0, size: 0, done: 0 })
    readonly property real progress: transfer.size > 0 ? Math.min(1, transfer.done / transfer.size) : transfer.waiting ? 0 : 1

    Layout.fillWidth: true
    spacing: Theme.spacingSm

    RowLayout {
        spacing: Theme.spacingMd

        Glyph {
            size: 17
            text: Glyphs.file(root.transfer.file)
            color: Theme.accent
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 3

            UiText {
                Layout.fillWidth: true
                text: root.transfer.file || (root.transfer.outgoing ? qsTr("Un texte") : qsTr("En attente du premier fichier"))
                elide: Text.ElideMiddle
                font.pixelSize: Theme.fontSizeName
            }
            UiText {
                Layout.fillWidth: true
                text: [
                    root.transfer.device,
                    root.transfer.waiting ? qsTr("en attente d'une réponse")
                        : qsTr("%1 sur %2").arg(Format.size(root.transfer.done)).arg(Format.size(root.transfer.size)),
                    ...(root.transfer.files > 1 && !root.transfer.waiting ? [qsTr("%1/%2 fichiers").arg(root.transfer.files_done).arg(root.transfer.files)] : [])
                ].join(" · ")
                muted: true
                font.pixelSize: Theme.fontSizeSmall
                font.features: ({ tnum: 1 })
            }
        }
        IconButton {
            readonly property bool navigable: true

            glyph: Glyphs.close
            text: qsTr("Interrompre cet envoi")
            onClicked: Agent.request("cancel", { transfer: root.transfer.id })
        }
    }
    Rectangle {
        Layout.fillWidth: true
        implicitHeight: 4
        radius: 2
        color: Theme.control
        Accessible.role: Accessible.ProgressBar
        Accessible.name: qsTr("%1 %").arg(Math.round(root.progress * 100))

        Rectangle {
            width: parent.width * root.progress
            height: parent.height
            radius: 2
            color: Theme.accent
        }
    }
}
