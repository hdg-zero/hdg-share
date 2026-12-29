pragma Singleton
import QtQuick

// Pictogrammes Material Design de la Nerd Font, par nom.
QtObject {
    readonly property string back: "\u{F0141}"
    readonly property string check: "\u{F012C}"
    readonly property string close: "\u{F0156}"
    readonly property string copy: "\u{F018F}"
    readonly property string error: "\u{F0159}"
    readonly property string folder: "\u{F0256}"
    readonly property string offline: "\u{F0425}"
    readonly property string pause: "\u{F03E4}"
    readonly property string phone: "\u{F011C}"
    readonly property string play: "\u{F040A}"
    readonly property string receive: "\u{F0120}"
    readonly property string remove: "\u{F0A7A}"
    readonly property string send: "\u{F048A}"
    readonly property string warning: "\u{F002A}"
    readonly property string wifi: "\u{F05A9}"
    readonly property string wifiOpen: "\u{F16B5}"
    readonly property string wired: "\u{F0200}"

    // Vues de la barre latérale.
    readonly property var views: ({
        receive: receive,
        send: send,
        devices: phone,
        networks: wifi,
        doctor: "\u{F04D9}"
    })

    readonly property var kinds: ({
        image: "\u{F0976}",
        video: "\u{F0E2C}",
        music: "\u{F0387}",
        archive: "\u{F05C4}",
        document: "\u{F09EE}",
        file: "\u{F0224}"
    })
    readonly property var extensions: ({
        image: "jpg jpeg png gif webp heic heif avif svg bmp tif tiff dng",
        video: "mp4 mov mkv webm avi m4v 3gp",
        music: "mp3 m4a flac ogg opus wav aac",
        archive: "zip 7z rar tar gz xz zst bz2",
        document: "pdf txt md doc docx odt xls xlsx ods csv ppt pptx odp epub"
    })

    function file(name) {
        const extension = name.slice(name.lastIndexOf(".") + 1).toLowerCase();
        const kind = Object.keys(extensions).find(kind => extensions[kind].split(" ").includes(extension));
        return kinds[kind ?? "file"];
    }
}
