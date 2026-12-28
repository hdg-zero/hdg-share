pragma Singleton
import QtQuick

// Tailles, dates et empreintes, telles qu'on les lit.
QtObject {
    id: root

    // Change chaque minute, pour les dates relatives.
    property date now: new Date()
    readonly property Timer clock: Timer {
        interval: 60000
        running: true
        repeat: true
        onTriggered: root.now = new Date()
    }

    function size(bytes) {
        const units = [qsTr("o"), qsTr("Kio"), qsTr("Mio"), qsTr("Gio"), qsTr("Tio")];
        let value = bytes;
        let unit = 0;
        while (value >= 999.5 && unit < units.length - 1) {
            value /= 1024;
            unit++;
        }
        return value.toFixed(unit > 0 && value < 10 ? 1 : 0).replace(".", ",") + " " + units[unit];
    }

    function date(text) {
        const date = new Date(text);
        const minutes = Math.floor((now - date) / 60000);
        if (isNaN(minutes)) {
            return "";
        }
        if (minutes < 1) {
            return qsTr("à l'instant");
        }
        if (minutes < 60) {
            return qsTr("il y a %1 min").arg(minutes);
        }
        const time = Qt.formatTime(date, "HH:mm");
        const day = value => new Date(value.getFullYear(), value.getMonth(), value.getDate()).getTime();
        const days = Math.round((day(now) - day(date)) / 86400000);
        return days === 0 ? qsTr("aujourd'hui à %1").arg(time) : days === 1 ? qsTr("hier à %1").arg(time)
            : Qt.formatDate(date, "dd/MM/yyyy");
    }

    function mark(fingerprint) {
        return fingerprint.slice(0, 4) + " " + fingerprint.slice(4, 8);
    }
}
