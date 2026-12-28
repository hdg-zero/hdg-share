import QtQuick
import QtQuick.Layouts
import "../components"
import "../services"
import "../theme"

// Service arrêté : comment le lancer. La page s'efface d'elle-même dès qu'il répond.
Page {
    ScrollColumn {
        focus: true
        anchors.fill: parent

        Notice {
            glyph: Glyphs.offline
            heading: qsTr("Le service est arrêté")
            detail: qsTr("Aucun téléphone ne peut trouver cet ordinateur.")
            command: "systemctl --user enable --now " + Agent.unit
        }
        ColumnLayout {
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: -Theme.spacingLg
            spacing: Theme.spacingSm

            ActionButton {
                readonly property bool navigable: true

                Layout.alignment: Qt.AlignHCenter
                focus: true
                primary: true
                text: qsTr("Démarrer à chaque session")
                onClicked: Agent.start(true)
            }
            ActionButton {
                readonly property bool navigable: true

                Layout.alignment: Qt.AlignHCenter
                text: qsTr("Cette fois seulement")
                onClicked: Agent.start(false)
            }
        }
    }
}
