pragma ComponentBehavior: Bound
import QtQuick
import Quickshell

// Envois en cours, d'un sens ou de l'autre. Une ligne survit aux mises à jour de l'état.
Repeater {
    id: root

    property var transfers: []

    model: ScriptModel { values: root.transfers.map(transfer => transfer.id) }

    TransferCard {
        required property int modelData
        readonly property var live: root.transfers.find(transfer => transfer.id === modelData)
        onLiveChanged: if (live) transfer = live
    }
}
