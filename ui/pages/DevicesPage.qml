pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Quickshell
import "../components"
import "../services"

// Téléphones approuvés, et l'identité de cet ordinateur.
Page {
    ScrollColumn {
        focus: true
        anchors.fill: parent

        PageTitle { title: qsTr("Appareils") }

        Section {
            title: qsTr("Approuvés")
            spacing: 2

            Repeater {
                model: ScriptModel { values: Agent.devices.map(device => device.fingerprint) }

                ListRow {
                    id: row
                    required property string modelData
                    readonly property var live: Agent.devices.find(device => device.fingerprint === modelData)
                    property var device: ({ name: "", last: null })
                    // Retirer demande deux pressions.
                    property bool sure: false

                    function remove() {
                        if (sure) {
                            Agent.request("forget", { device: modelData });
                        }
                        sure = !sure;
                    }

                    onLiveChanged: if (live) device = live
                    onActiveFocusChanged: if (!activeFocus) hesitation.restart()
                    onRemoved: remove()
                    active: false
                    glyph: Glyphs.phone
                    text: device.name
                    detail: qsTr("Empreinte %1").arg(Format.mark(modelData))
                        + (device.last ? qsTr(" · dernier envoi %1").arg(Format.date(device.last)) : "")

                    Timer {
                        id: hesitation
                        interval: 4000
                        onTriggered: row.sure = false
                    }
                    IconButton {
                        visible: !row.sure
                        glyph: Glyphs.remove
                        text: qsTr("Retirer ce téléphone (Suppr)")
                        onClicked: {
                            row.forceActiveFocus(Qt.TabFocusReason);
                            row.remove();
                        }
                    }
                    ActionButton {
                        visible: row.sure
                        text: qsTr("Retirer ?")
                        onClicked: row.remove()
                    }
                }
            }
            UiText {
                visible: Agent.devices.length === 0
                Layout.fillWidth: true
                text: qsTr("Aucun. À la première demande d'un téléphone, « Approuver » permet de ne plus répondre aux suivantes.")
                muted: true
                wrapMode: Text.Wrap
            }
        }
        Section {
            title: qsTr("Cet ordinateur")
            spacing: 0

            InfoRow {
                label: qsTr("Nom")
                value: Agent.name
            }
            InfoRow {
                label: qsTr("Dossier")
                value: Agent.state?.folder ?? ""
            }
            InfoRow {
                label: qsTr("Empreinte")
                value: Agent.state?.fingerprint ?? ""
            }
            InfoRow {
                label: qsTr("Version")
                value: Agent.state?.version ?? ""
            }
        }
    }
}
