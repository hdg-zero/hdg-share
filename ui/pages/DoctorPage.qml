pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import "../components"
import "../services"
import "../theme"

// Ce qui empêche de recevoir, et la commande qui corrige : le résultat de `hdg-share doctor`.
Page {
    id: root

    property var checks: []
    readonly property int problems: checks.filter(check => check.verdict !== "ok").length

    function run() {
        if (!process.running) {
            const phone = address.text.trim();
            process.command = [Agent.program, "--json", "doctor", ...(phone ? ["--phone", phone] : [])];
            process.running = true;
        }
    }

    onShownChanged: if (shown) run()

    Process {
        id: process
        stdout: StdioCollector { id: report }
        stderr: StdioCollector { id: complaint }
        // Le code de sortie dit s'il reste une erreur, pas si le diagnostic a échoué.
        onExited: {
            if (report.text === "") {
                Agent.tell(complaint.text.split("\n")[0] || qsTr("Le diagnostic a échoué"));
            } else {
                root.checks = JSON.parse(report.text);
            }
        }
    }

    ScrollColumn {
        focus: true
        anchors.fill: parent

        PageTitle {
            title: qsTr("Diagnostic")
            status: process.running ? qsTr("Vérification…") : root.checks.length === 0 ? ""
                : root.problems === 0 ? qsTr("Tout va bien") : qsTr("À corriger : %1").arg(root.problems)
            tint: process.running ? Theme.textSecondary : root.problems === 0 ? Theme.success : Theme.warning

            ActionButton {
                enabled: !process.running
                text: qsTr("Relancer")
                onClicked: root.run()
            }
        }
        ColumnLayout {
            visible: root.checks.length > 0
            Layout.fillWidth: true
            spacing: 2

            Repeater {
                model: root.checks

                ListRow {
                    id: row
                    required property var modelData
                    readonly property string fix: modelData.fix ?? ""

                    active: fix !== ""
                    glyph: copied.running ? Glyphs.copy : modelData.verdict === "ok" ? Glyphs.check
                        : modelData.verdict === "warning" ? Glyphs.warning : Glyphs.error
                    tint: modelData.verdict === "ok" ? Theme.success
                        : modelData.verdict === "warning" ? Theme.warning : Theme.danger
                    text: modelData.name
                    detail: modelData.detail + (copied.running ? qsTr("\nCommande copiée.") : fix ? "\n" + fix : "")
                    detailColor: modelData.verdict === "ok" ? Theme.textMuted : Theme.textSecondary
                    onClicked: {
                        if (fix) {
                            Quickshell.clipboardText = fix;
                            copied.restart();
                        }
                    }

                    Timer {
                        id: copied
                        interval: 1500
                    }
                    IconButton {
                        visible: row.fix !== ""
                        glyph: Glyphs.copy
                        text: qsTr("Copier la commande (Entrée)")
                        onClicked: row.clicked()
                    }
                }
            }
        }
        Section {
            title: qsTr("Le téléphone ne voit pas l'ordinateur ?")

            UiText {
                Layout.fillWidth: true
                text: qsTr("Avec l'adresse IP du téléphone, visible dans ses réglages Wi-Fi, le diagnostic dit si le réseau isole les appareils.")
                muted: true
                wrapMode: Text.Wrap
            }
            RowLayout {
                spacing: Theme.spacingSm

                InputField {
                    id: address
                    Layout.preferredWidth: 180
                    placeholderText: qsTr("192.168.1.20")
                    Accessible.name: qsTr("Adresse IP du téléphone")
                    onAccepted: root.run()
                }
                ActionButton {
                    enabled: address.text.trim() !== "" && !process.running
                    text: qsTr("Vérifier")
                    onClicked: root.run()
                }
            }
        }
    }
}
