import QtQuick
import QtQuick.Layouts
import "../components"
import "../services"
import "../theme"

// Envoi qui attend une réponse.
Rectangle {
    id: root

    property var request: ({ id: 0, name: "", fingerprint: "", address: "", summary: "", files: [], impostor: false })

    // Les flèches passent d'une réponse à l'autre.
    component Answer: ActionButton {
        readonly property bool navigable: true
    }

    function answer(decision) {
        Agent.request("answer", { request: root.request.id, decision: decision });
    }

    Layout.fillWidth: true
    implicitHeight: content.implicitHeight + 2 * Theme.spacingLg
    radius: Theme.radiusModal
    color: Theme.surface
    Accessible.role: Accessible.AlertMessage
    Accessible.name: qsTr("%1 veut envoyer %2").arg(request.name).arg(request.summary)

    ColumnLayout {
        id: content
        anchors.fill: parent
        anchors.margins: Theme.spacingLg
        spacing: Theme.spacingSm

        UiText {
            Layout.fillWidth: true
            text: root.request.name
            font.pixelSize: Theme.fontSizeHeading
            font.weight: Font.Medium
        }
        UiText {
            Layout.fillWidth: true
            text: qsTr("Veut envoyer %1").arg(root.request.summary)
            secondary: true
            wrapMode: Text.Wrap
        }
        UiText {
            visible: root.request.files.length > 0
            Layout.fillWidth: true
            text: root.request.files.join("\n")
            muted: true
            maximumLineCount: 4
            font.pixelSize: Theme.fontSizeSmall
        }
        UiText {
            Layout.fillWidth: true
            text: qsTr("%1 · empreinte %2").arg(root.request.address).arg(Format.mark(root.request.fingerprint))
            muted: true
            font.pixelSize: Theme.fontSizeSmall
        }
        UiText {
            visible: root.request.impostor
            Layout.fillWidth: true
            text: qsTr("Attention : un appareil approuvé porte déjà ce nom, et ce n'est pas lui.")
            color: Theme.danger
            wrapMode: Text.Wrap
        }
        Flow {
            Layout.fillWidth: true
            Layout.topMargin: Theme.spacingSm
            spacing: Theme.spacingSm

            Answer {
                primary: true
                text: qsTr("Accepter")
                onClicked: root.answer("accept")
            }
            Answer {
                text: qsTr("Approuver ce téléphone")
                onClicked: root.answer("approve")
            }
            Answer {
                text: qsTr("Refuser")
                onClicked: root.answer("refuse")
            }
        }
    }
}
