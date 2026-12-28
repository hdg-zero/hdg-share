pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Quickshell
import "../components"
import "../services"
import "../theme"

// Ce qui arrive : demandes, envois en cours et derniers fichiers.
Page {
    id: root

    readonly property bool quiet: Agent.requests.length + Agent.transfers.length + Agent.history.length === 0

    signal asked(string view)

    function pause() {
        Agent.request("pause", { on: !Agent.paused });
    }

    ScrollColumn {
        focus: true
        anchors.fill: parent

        PageTitle {
            title: qsTr("Réception")
            status: Agent.paused ? qsTr("En pause") : Agent.receiving ? qsTr("Prêt") : qsTr("Ne reçoit pas")
            tint: Agent.paused ? Theme.warning : Agent.receiving ? Theme.success : Theme.danger
            detail: Agent.receiving && !Agent.paused ? qsTr("visible sous le nom « %1 »").arg(Agent.name) : ""

            IconButton {
                glyph: Glyphs.folder
                text: qsTr("Ouvrir le dossier de réception (O)")
                onClicked: Agent.request("open-folder")
            }
            IconButton {
                glyph: Agent.paused ? Glyphs.play : Glyphs.pause
                tint: Agent.paused ? Theme.warning : Theme.textSecondary
                text: Agent.paused ? qsTr("Reprendre la réception (P)") : qsTr("Mettre en pause (P)")
                onClicked: root.pause()
            }
        }

        // Une panne se règle ailleurs : dire où.
        Section {
            visible: Agent.problems.length > 0 || (!Agent.receiving && !Agent.paused)

            UiText {
                visible: !Agent.receiving && !Agent.paused
                Layout.fillWidth: true
                text: Agent.networks.some(network => network.connected && network.allowed !== true)
                    ? qsTr("Rien n'est reçu sur ce réseau tant que vous ne l'avez pas choisi.")
                    : qsTr("Aucun réseau ne permet de recevoir en ce moment.")
                secondary: true
                wrapMode: Text.Wrap
            }
            Repeater {
                model: Agent.problems

                UiText {
                    required property string modelData
                    Layout.fillWidth: true
                    text: modelData
                    color: Theme.warning
                    wrapMode: Text.Wrap
                }
            }
            Flow {
                Layout.fillWidth: true
                spacing: Theme.spacingSm

                ActionButton {
                    visible: !Agent.receiving && !Agent.paused
                    primary: true
                    text: qsTr("Choisir les réseaux")
                    onClicked: root.asked("networks")
                }
                ActionButton {
                    text: qsTr("Chercher la cause")
                    onClicked: root.asked("doctor")
                }
            }
        }

        Section {
            visible: Agent.requests.length > 0
            title: qsTr("Demandes")

            Repeater {
                model: ScriptModel { values: Agent.requests.map(request => request.id) }

                RequestCard {
                    required property int modelData
                    readonly property var live: Agent.requests.find(request => request.id === modelData)
                    onLiveChanged: if (live) request = live
                }
            }
        }

        Section {
            visible: Agent.transfers.length > 0
            title: qsTr("En cours")
            spacing: Theme.spacingMd

            Repeater {
                model: ScriptModel { values: Agent.transfers.map(transfer => transfer.id) }

                TransferCard {
                    required property int modelData
                    readonly property var live: Agent.transfers.find(transfer => transfer.id === modelData)
                    onLiveChanged: if (live) transfer = live
                }
            }
        }

        Section {
            visible: Agent.history.length > 0
            title: qsTr("Derniers fichiers")
            spacing: 2

            Repeater {
                model: ScriptModel { values: Agent.history.map(file => file.id) }

                ListRow {
                    id: row
                    required property int modelData
                    readonly property var live: Agent.history.find(file => file.id === modelData)
                    property var file: ({ name: "", device: "", size: 0, date: "" })

                    function open(folder) {
                        Agent.request("open", { file: modelData, folder: folder });
                    }

                    onLiveChanged: if (live) file = live
                    glyph: Glyphs.file(file.name)
                    text: file.name
                    detail: [file.device, Format.size(file.size), Format.date(file.date)].join(" · ")
                    onClicked: open(false)
                    onAlternate: open(true)

                    IconButton {
                        glyph: Glyphs.folder
                        text: qsTr("Montrer dans son dossier (Maj + Entrée)")
                        onClicked: row.open(true)
                    }
                }
            }
            ActionButton {
                Layout.topMargin: Theme.spacingSm
                text: qsTr("Vider la liste")
                onClicked: Agent.request("clear-history")
            }
        }

        Notice {
            visible: root.quiet && Agent.receiving
            glyph: Glyphs.phone
            heading: qsTr("Ouvrez LocalSend sur le téléphone")
            detail: qsTr("Choisissez ce qu'il faut envoyer, puis « %1 ». La première fois, une question s'affiche ici et dans une notification.").arg(Agent.name)
        }
    }
}
