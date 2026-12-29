//@ pragma AppId hdg-share
//@ pragma UseQApplication
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import "components"
import "pages"
import "services"
import "theme"

// Fenêtre de hdg-share. Son processus s'arrête quand elle se ferme : seul le service continue.
ShellRoot {
    id: shell

    FloatingWindow {
        id: window

        readonly property var views: [
            { name: "receive", title: qsTr("Réception") },
            { name: "send", title: qsTr("Envoi") },
            { name: "devices", title: qsTr("Appareils") },
            { name: "networks", title: qsTr("Réseaux") },
            { name: "doctor", title: qsTr("Diagnostic") }
        ]
        property string view: "receive"

        // Fichiers donnés à « hdg-share ui », en JSON.
        function offer(text) {
            const files = JSON.parse(text || "{}").files ?? [];
            if (files.length > 0) {
                send.add(files);
                view = "send";
            }
        }

        Component.onCompleted: offer(Quickshell.env("HDG_SHARE_FILES"))
        // Le diagnostic sait aussi parler d'un service arrêté.
        readonly property bool out: Agent.ready && !Agent.available && view !== "doctor"

        title: "hdg-share"
        implicitWidth: 860
        implicitHeight: 640
        minimumSize: Qt.size(360, 400)
        color: Theme.canvas
        onClosed: Qt.quit()

        Item {
            anchors.fill: parent

            Keys.onEscapePressed: Qt.quit()
            // Entrée active le bouton qui a le clavier, comme Espace.
            Keys.onReturnPressed: press()
            Keys.onEnterPressed: press()
            Keys.onPressed: event => {
                const control = event.modifiers & Qt.ControlModifier;
                if (control && (event.key === Qt.Key_W || event.key === Qt.Key_Q)) {
                    Qt.quit();
                } else if (event.key === Qt.Key_P && !control && Agent.available) {
                    receive.pause();
                } else if (event.key === Qt.Key_O && !control && Agent.available) {
                    Agent.request("open-folder");
                } else if (event.key === Qt.Key_F && !control && Agent.available) {
                    window.view = "send";
                    send.choose();
                } else if (event.key === Qt.Key_V && Agent.available) {
                    window.view = "send";
                    send.takeClipboard();
                } else if (window.views[rank(event.text)]) {
                    window.view = window.views[rank(event.text)].name;
                } else {
                    return;
                }
                event.accepted = true;
            }

            // Rangée des chiffres, en QWERTY comme en AZERTY.
            function rank(text) {
                return text === "" ? -1 : Math.max("12345".indexOf(text), "&é\"'(".indexOf(text));
            }

            function press() {
                const target = Window.activeFocusItem;
                if (target instanceof AbstractButton && target.enabled) {
                    target.click();
                }
            }

            RowLayout {
                anchors.fill: parent
                spacing: 0

                Sidebar {
                    Layout.fillHeight: true
                    views: window.views
                    view: window.view
                    compact: window.width < 760
                    onSelected: name => window.view = name
                }
                FocusScope {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    focus: true

                    ReceivePage {
                        id: receive
                        focus: true
                        shown: Agent.available && window.view === "receive"
                        onAsked: view => window.view = view
                    }
                    SendPage {
                        id: send
                        shown: Agent.available && window.view === "send"
                        onAsked: view => window.view = view
                    }
                    DevicesPage {
                        shown: Agent.available && window.view === "devices"
                    }
                    NetworksPage {
                        shown: Agent.available && window.view === "networks"
                    }
                    DoctorPage {
                        shown: window.view === "doctor"
                    }
                    OutagePage {
                        shown: window.out
                    }

                    Toast {}
                }
            }
            DropArea {
                id: drop
                anchors.fill: parent
                enabled: Agent.available
                keys: ["text/uri-list"]
                onDropped: event => {
                    window.view = "send";
                    send.addUrls(Array.from(event.urls));
                }

                Rectangle {
                    anchors.fill: parent
                    visible: drop.containsDrag
                    color: Theme.scrim

                    UiText {
                        anchors.centerIn: parent
                        text: qsTr("Déposer pour envoyer")
                        font.pixelSize: Theme.fontSizeHeading
                    }
                }
            }
        }
    }

    // Commandes de `hdg-share ui`.
    IpcHandler {
        target: "window"

        // Refermer puis rouvrir ramène la fenêtre sur le bureau courant, au premier plan.
        function show(): void {
            window.visible = false;
            window.visible = true;
        }

        function send(files: string): void {
            window.offer(files);
            show();
        }

        function toggle(): void {
            Qt.quit();
        }
    }
}
