pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Dialogs
import QtQuick.Layouts
import Quickshell
import "../components"
import "../services"
import "../theme"

// Envoyer : ce que l'on choisit, puis à qui.
Page {
    id: root

    // Chemins absolus.
    property var files: []
    property bool clipboard: false
    readonly property bool chosen: clipboard || files.length > 0
    readonly property var transfers: Agent.transfers.filter(transfer => transfer.outgoing)
    // Un choix vient d'être fait : le clavier passe au premier appareil dès qu'il y en a un, et Entrée envoie.
    property bool aiming: false
    // Au-delà, la liste repousserait les appareils hors de la fenêtre.
    readonly property int shownFiles: 4
    readonly property url home: "file://" + Quickshell.env("HOME")

    signal asked(string view)

    function aim() {
        if (aiming && shown && devices.count > 0) {
            aiming = false;
            devices.itemAt(0).forceActiveFocus(Qt.TabFocusReason);
        }
    }

    onShownChanged: Qt.callLater(aim)
    onAimingChanged: Qt.callLater(aim)

    function add(paths) {
        clipboard = false;
        files = [...files, ...paths.filter(path => !files.includes(path))];
        aiming = true;
    }

    function addUrls(urls) {
        add(urls.map(url => url.toString()).filter(url => url.startsWith("file://"))
            .map(url => decodeURIComponent(url.slice(7)).replace(/(.)\/$/, "$1")));
    }

    function takeClipboard() {
        files = [];
        clipboard = true;
        aiming = true;
    }

    function clear() {
        files = [];
        clipboard = false;
        aiming = false;
    }

    function choose() {
        picker.open();
    }

    function send(device) {
        const content = clipboard ? "clipboard" : { files: files };
        Agent.request("send", { device: device, confirmed: true, content: content }, error => {
            if (!error) {
                root.clear();
            }
        });
    }

    FileDialog {
        id: picker
        title: qsTr("Fichiers à envoyer")
        fileMode: FileDialog.OpenFiles
        currentFolder: root.home
        onAccepted: root.addUrls(Array.from(selectedFiles))
    }
    FolderDialog {
        id: folderPicker
        title: qsTr("Dossier à envoyer")
        currentFolder: root.home
        onAccepted: root.addUrls([selectedFolder])
    }

    // Rien n'est cherché quand la page n'est pas à l'écran. Après une minute, une page laissée ouverte cherche moins.
    Timer {
        property int searches: 0

        interval: searches > 6 ? 30000 : 10000
        running: root.shown && Agent.receiving
        repeat: true
        triggeredOnStart: true
        onRunningChanged: searches = 0
        onTriggered: {
            searches++;
            Agent.request("announce");
        }
    }

    ScrollColumn {
        focus: true
        anchors.fill: parent

        PageTitle { title: qsTr("Envoi") }

        Section {
            title: qsTr("Quoi")
            spacing: 2

            Repeater {
                model: ScriptModel { values: root.files.slice(0, root.shownFiles) }

                ListRow {
                    id: file
                    required property string modelData
                    readonly property int cut: modelData.lastIndexOf("/")

                    active: false
                    glyph: Glyphs.file(text)
                    text: modelData.slice(cut + 1)
                    detail: (modelData.slice(0, cut) || "/").replace(Quickshell.env("HOME"), "~")
                    onRemoved: root.files = root.files.filter(path => path !== modelData)

                    IconButton {
                        glyph: Glyphs.close
                        text: qsTr("Ne pas envoyer (Suppr)")
                        onClicked: file.removed()
                    }
                }
            }
            UiText {
                visible: root.files.length > root.shownFiles
                Layout.fillWidth: true
                Layout.bottomMargin: Theme.spacingXs
                text: qsTr("et %1 de plus").arg(root.files.length - root.shownFiles)
                muted: true
            }
            ListRow {
                visible: root.clipboard
                active: false
                glyph: Glyphs.copy
                text: qsTr("Texte du presse-papiers")
                detail: qsTr("Lu au moment de l'envoi, et jamais affiché ici")
                onRemoved: root.clear()

                IconButton {
                    glyph: Glyphs.close
                    text: qsTr("Ne pas envoyer (Suppr)")
                    onClicked: root.clear()
                }
            }
            Flow {
                Layout.fillWidth: true
                Layout.topMargin: root.chosen ? Theme.spacingSm : 0
                spacing: Theme.spacingSm

                ActionButton {
                    readonly property bool navigable: true
                    primary: !root.chosen
                    text: qsTr("Fichiers (F)")
                    onClicked: root.choose()
                }
                ActionButton {
                    readonly property bool navigable: true
                    text: qsTr("Dossier")
                    onClicked: folderPicker.open()
                }
                ActionButton {
                    readonly property bool navigable: true
                    visible: !root.clipboard
                    text: qsTr("Presse-papiers (V)")
                    onClicked: root.takeClipboard()
                }
            }
            UiText {
                visible: !root.chosen
                Layout.fillWidth: true
                Layout.topMargin: Theme.spacingSm
                text: qsTr("Ou déposez des fichiers dans la fenêtre.")
                muted: true
                wrapMode: Text.Wrap
            }
        }

        Section {
            title: qsTr("À qui")
            spacing: 2

            Repeater {
                id: devices
                onCountChanged: Qt.callLater(root.aim)
                model: ScriptModel { values: Agent.nearby.map(device => device.fingerprint) }

                ListRow {
                    id: row
                    required property string modelData
                    readonly property var live: Agent.nearby.find(device => device.fingerprint === modelData)
                    property var device: ({ name: "", model: null, address: "", approved: false, impostor: false })
                    // Un appareil jamais approuvé demande deux pressions.
                    property bool sure: false

                    onLiveChanged: if (live) device = live
                    onActiveFocusChanged: if (!activeFocus) sure = false
                    onClicked: {
                        if (!root.chosen) {
                            Agent.tell(qsTr("Choisissez d'abord ce qu'il faut envoyer."));
                        } else if (device.approved || sure) {
                            sure = false;
                            root.send(modelData);
                        } else {
                            forceActiveFocus(Qt.TabFocusReason);
                            sure = true;
                        }
                    }
                    glyph: Glyphs.phone
                    tint: device.approved ? Theme.success : Theme.textSecondary
                    text: device.name
                    detailColor: sure || device.impostor ? Theme.warning : Theme.textMuted
                    detail: {
                        const mark = qsTr("empreinte %1").arg(Format.mark(modelData));
                        if (sure) {
                            return qsTr("Jamais approuvé, %1. Appuyez encore pour envoyer.").arg(mark);
                        }
                        if (device.impostor) {
                            return qsTr("Porte le nom d'un appareil approuvé, sans en être un · %1").arg(mark);
                        }
                        return [device.approved ? qsTr("Approuvé") : qsTr("Jamais approuvé · %1").arg(mark),
                            ...(device.model ? [device.model] : []), device.address].join(" · ");
                    }

                    Glyph {
                        visible: root.chosen
                        size: 16
                        text: Glyphs.send
                        color: Theme.textSecondary
                    }
                }
            }
            UiText {
                visible: Agent.nearby.length === 0
                Layout.fillWidth: true
                text: Agent.paused ? qsTr("En pause, cet ordinateur ne cherche personne.")
                    : Agent.receiving ? qsTr("Personne pour l'instant. Ouvrez LocalSend sur le téléphone et gardez-le à l'écran : il apparaît ici.")
                    : qsTr("Aucun réseau choisi : cet ordinateur ne cherche personne.")
                muted: true
                wrapMode: Text.Wrap
            }
            ActionButton {
                visible: Agent.paused || !Agent.receiving
                Layout.topMargin: Theme.spacingSm
                text: Agent.paused ? qsTr("Reprendre (P)") : qsTr("Choisir les réseaux")
                onClicked: {
                    if (Agent.paused) {
                        Agent.request("pause", { on: false });
                    } else {
                        root.asked("networks");
                    }
                }
            }
        }

        Section {
            visible: root.transfers.length > 0
            title: qsTr("En cours")
            spacing: Theme.spacingMd

            TransferList { transfers: root.transfers }
        }

        Section {
            visible: Agent.sent.length > 0
            title: qsTr("Derniers envois")
            spacing: 2

            Repeater {
                model: ScriptModel { values: Agent.sent.slice(0, 5).map(sent => sent.id) }

                ListRow {
                    required property int modelData
                    readonly property var live: Agent.sent.find(sent => sent.id === modelData)
                    property var sent: ({ device: "", summary: "", files: 0, files_done: 0, size: 0, date: "", error: null })

                    onLiveChanged: if (live) sent = live
                    active: false
                    glyph: sent.error ? Glyphs.warning : Glyphs.check
                    tint: sent.error ? Theme.warning : Theme.success
                    text: sent.summary === "un texte" ? qsTr("Un texte") : sent.summary
                    detail: [sent.device,
                        ...(sent.error && sent.files_done > 0 ? [qsTr("%1 sur %2 fichiers").arg(sent.files_done).arg(sent.files)] : []),
                        ...(sent.error ? [sent.error.replace(/\.$/, "")] : [Format.size(sent.size)]), Format.date(sent.date)].join(" · ")
                }
            }
        }
    }
}
