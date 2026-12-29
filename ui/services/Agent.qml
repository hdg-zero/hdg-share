pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

// Lien avec le service : son état complet, reçu à chaque changement, et les demandes qu'on lui fait. L'interface
// affiche ce qu'il dit, sans rien décider elle-même.
Singleton {
    id: root

    // Vrai dès le premier état, ou dès que l'on sait le service arrêté.
    property bool ready: false
    property var state: null
    property string notice: ""

    readonly property bool available: state !== null
    readonly property string name: state?.name ?? ""
    readonly property bool paused: state?.paused ?? false
    readonly property bool receiving: state?.receiving ?? false
    readonly property var networks: state?.networks ?? []
    readonly property var requests: state?.requests ?? []
    readonly property var transfers: state?.transfers ?? []
    readonly property var devices: state?.devices ?? []
    readonly property var nearby: state?.nearby ?? []
    readonly property var sent: state?.sent ?? []
    readonly property var history: state?.history ?? []
    readonly property var problems: state?.problems ?? []

    readonly property string program: Quickshell.env("HDG_SHARE_PROGRAM") || "hdg-share"
    readonly property string unit: "hdg-share-agent.service"
    property int lastId: 0
    // Ce qu'il faut faire d'une réponse, par numéro de demande.
    property var waiting: ({})

    // `answered`, facultatif, reçoit l'erreur, ou `null` si la demande a abouti.
    function request(method, params, answered) {
        if (!socket.connected) {
            return;
        }
        socket.write(JSON.stringify({ id: ++lastId, method: method, params: params }) + "\n");
        if (answered) {
            waiting[lastId] = answered;
        }
        socket.flush();
    }

    function read(line) {
        const message = JSON.parse(line);
        if (message.type === "state") {
            state = message.state;
            ready = true;
            return;
        }
        if (message.error) {
            tell(message.error);
        }
        const answered = waiting[message.id];
        delete waiting[message.id];
        answered?.(message.error);
    }

    function tell(message) {
        notice = message;
        expiry.restart();
    }

    function dismiss() {
        expiry.stop();
        notice = "";
    }

    function start(always) {
        starter.command = ["systemctl", "--user", ...(always ? ["enable", "--now"] : ["start"]), unit];
        starter.running = true;
    }

    Timer {
        id: expiry
        interval: 6000
        onTriggered: root.notice = ""
    }

    Process {
        id: starter
        stderr: StdioCollector { id: complaint }
        onExited: code => {
            if (code !== 0) {
                root.tell(complaint.text.trim() || qsTr("Le service ne démarre pas"));
            }
        }
    }

    Socket {
        id: socket
        path: Quickshell.env("HDG_SHARE_SOCKET") || Quickshell.env("XDG_RUNTIME_DIR") + "/hdg-share.sock"
        connected: true
        parser: SplitParser { onRead: line => root.read(line) }

        onConnectedChanged: {
            if (connected) {
                root.request("subscribe");
            } else {
                root.state = null;
                root.waiting = {};
                retry.start();
            }
        }
        onError: retry.start()
    }

    Timer {
        id: retry
        interval: 1000
        onTriggered: {
            root.ready = root.ready || !socket.connected;
            socket.connected = true;
        }
    }
}
