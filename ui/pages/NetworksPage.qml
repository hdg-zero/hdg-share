pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Quickshell
import "../components"
import "../services"
import "../theme"

// Réseaux sur lesquels recevoir. Rien n'écoute sur les autres.
Page {
    id: root

    readonly property var connected: Agent.networks.filter(network => network.connected)
    readonly property var others: Agent.networks.filter(network => !network.connected)

    component NetworkRow: ListRow {
        id: row

        property string key: ""
        readonly property var live: Agent.networks.find(network => network.key === key)
        property var network: ({ name: "", wifi: true, open: false, allowed: null, connected: false, listening: false })
        // Un Wi-Fi sans mot de passe demande une confirmation.
        property bool warned: false

        function choose(on) {
            warned = on && network.open && !warned;
            if (!warned) {
                Agent.request("network", { key: key, allow: on });
            }
        }

        onLiveChanged: if (live) network = live
        onClicked: choose(network.allowed !== true)
        onRemoved: if (network.allowed !== null) Agent.request("network", { key: key, allow: null })
        glyph: !network.wifi ? Glyphs.wired : network.open ? Glyphs.wifiOpen : Glyphs.wifi
        tint: network.listening ? Theme.success : Theme.textSecondary
        text: network.name
        detailColor: warned || network.problem ? Theme.warning : Theme.textMuted
        detail: {
            if (warned) {
                return qsTr("Sans mot de passe, n'importe qui peut s'y trouver ou l'imiter. Appuyez encore pour confirmer.");
            }
            if (network.problem) {
                return network.problem;
            }
            const state = network.listening ? qsTr("Reçoit") : network.allowed === true ? qsTr("Choisi")
                : network.allowed === false ? qsTr("Jamais") : qsTr("À choisir");
            return [state, ...(network.connected ? [network.interface, network.address] : []),
                ...(network.open ? [qsTr("sans mot de passe")] : [])].join(" · ");
        }

        Toggle {
            checked: row.network.allowed === true
            text: qsTr("Recevoir sur « %1 »").arg(row.network.name)
            onAsked: on => row.choose(on)
        }
        IconButton {
            visible: !row.network.connected
            glyph: Glyphs.remove
            text: qsTr("Oublier ce réseau (Suppr)")
            onClicked: row.removed()
        }
    }

    ScrollColumn {
        focus: true
        anchors.fill: parent

        PageTitle { title: qsTr("Réseaux") }

        Section {
            title: qsTr("Connectés")
            spacing: 2

            Repeater {
                model: ScriptModel { values: root.connected.map(network => network.key) }

                NetworkRow {
                    required property string modelData
                    key: modelData
                }
            }
            UiText {
                visible: root.connected.length === 0
                Layout.fillWidth: true
                text: qsTr("Aucun réseau local.")
                muted: true
            }
        }
        Section {
            visible: root.others.length > 0
            title: qsTr("Connus")
            spacing: 2

            Repeater {
                model: ScriptModel { values: root.others.map(network => network.key) }

                NetworkRow {
                    required property string modelData
                    key: modelData
                }
            }
        }
        UiText {
            Layout.fillWidth: true
            text: qsTr("Sur les autres réseaux, l'ordinateur reste invisible et son port fermé.")
            muted: true
            wrapMode: Text.Wrap
            font.pixelSize: Theme.fontSizeSmall
        }
    }
}
