"""Bureau simulé : NetworkManager, notifications, systemd, portail et gestionnaire de fichiers.

Lancé une fois par bus. Il lit des ordres sur son entrée, une ligne JSON chacun, et écrit ce qu'on lui demande
sur sa sortie.
"""

import json
import os
import sys

import dbus
import dbus.lowlevel
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

NM = "org.freedesktop.NetworkManager"
PROPERTIES = "org.freedesktop.DBus.Properties"


def tell(**event):
    print(json.dumps(event), flush=True)


class NetworkManager(dbus.service.Object):
    def __init__(self, bus):
        super().__init__(bus, "/org/freedesktop")
        self.bus = bus
        self.name = dbus.service.BusName(NM, bus)
        self.networks = []

    @dbus.service.method("org.freedesktop.DBus.ObjectManager", out_signature="a{oa{sa{sv}}}")
    def GetManagedObjects(self):
        tell(event="lecture")
        objects = {}
        for index, network in enumerate(self.networks):
            path = lambda kind, index=index: dbus.ObjectPath(f"/org/freedesktop/{kind}/{index}")
            address = dbus.Dictionary(
                {"address": network["address"], "prefix": dbus.UInt32(24)}, signature="sv"
            )
            objects[path("Active")] = {
                f"{NM}.Connection.Active": {
                    "Type": network.get("type", "802-11-wireless"),
                    "Uuid": network["uuid"],
                    "Id": network["name"],
                    "State": dbus.UInt32(2),
                    "StateFlags": dbus.UInt32(0),
                    "Devices": dbus.Array([path("Device")], signature="o"),
                    "Ip4Config": path("IP4"),
                    "SpecificObject": path("AP"),
                }
            }
            objects[path("Device")] = {f"{NM}.Device": {"Interface": network["interface"]}}
            objects[path("IP4")] = {
                f"{NM}.IP4Config": {
                    "AddressData": dbus.Array([address], signature="a{sv}"),
                    "Gateway": network.get("gateway", ""),
                }
            }
            secured = 0 if network.get("open") else 0x188
            objects[path("AP")] = {f"{NM}.AccessPoint": {"RsnFlags": dbus.UInt32(secured)}}
        return dbus.Dictionary(
            {
                path: dbus.Dictionary(
                    {name: dbus.Dictionary(values, signature="sv") for name, values in interfaces.items()},
                    signature="sa{sv}",
                )
                for path, interfaces in objects.items()
            },
            signature="oa{sa{sv}}",
        )

    def set(self, networks):
        self.networks = networks
        # NetworkManager émet plusieurs signaux pour un seul changement.
        for interface in (NM, f"{NM}.Connection.Active", f"{NM}.IP4Config"):
            self.changed(interface, {"State": dbus.UInt32(2)})

    def changed(self, interface, values):
        message = dbus.lowlevel.SignalMessage("/org/freedesktop/NetworkManager", PROPERTIES, "PropertiesChanged")
        message.append(interface, dbus.Dictionary(values, signature="sv"), [], signature="sa{sv}as")
        self.bus.send_message(message)

    def wake(self):
        for asleep in (True, False):
            message = dbus.lowlevel.SignalMessage(
                "/org/freedesktop/login1", "org.freedesktop.login1.Manager", "PrepareForSleep"
            )
            message.append(asleep, signature="b")
            self.bus.send_message(message)


class Notifications(dbus.service.Object):
    NAME = "org.freedesktop.Notifications"

    def __init__(self, bus):
        super().__init__(bus, "/org/freedesktop/Notifications")
        self.bus = bus
        self.count = 0

    @dbus.service.method(NAME, out_signature="as")
    def GetCapabilities(self):
        return ["actions", "body", "body-markup"]

    @dbus.service.method(NAME, in_signature="susssasa{sv}i", out_signature="u")
    def Notify(self, _app, _replaces, _icon, title, body, actions, hints, _timeout):
        self.count += 1
        pairs = dict(zip(map(str, actions[::2]), map(str, actions[1::2])))
        tell(event="notification", id=self.count, title=str(title), body=str(body), actions=pairs,
             hints=sorted(map(str, hints)))
        return self.count

    @dbus.service.method(NAME, in_signature="u")
    def CloseNotification(self, number):
        tell(event="fermeture", id=int(number))
        self.NotificationClosed(number, 3)

    @dbus.service.signal(NAME, signature="us")
    def ActionInvoked(self, number, key):
        pass

    @dbus.service.signal(NAME, signature="uu")
    def NotificationClosed(self, number, reason):
        pass


class Desktop(dbus.service.Object):
    """systemd, portail et gestionnaire de fichiers : ce qu'on leur demande est noté, jamais fait."""

    def __init__(self, bus):
        super().__init__()
        self.bus = bus
        self.names = []
        # Ce que l'utilisateur choisira dans le sélecteur de fichiers. Rien : il annule.
        self.choice = []
        for path in ("/org/freedesktop/systemd1", "/org/freedesktop/portal/desktop", "/org/freedesktop/FileManager1"):
            self.add_to_connection(bus, path)
        for name in ("org.freedesktop.systemd1", "org.freedesktop.portal.Desktop", "org.freedesktop.FileManager1"):
            self.names.append(dbus.service.BusName(name, bus))

    SUPPORTS_MULTIPLE_OBJECT_PATHS = True

    @dbus.service.method(
        "org.freedesktop.systemd1.Manager", in_signature="ssa(sv)a(sa(sv))", out_signature="o"
    )
    def StartTransientUnit(self, name, _mode, properties, _auxiliary):
        values = {str(key): value for key, value in properties}
        command = [str(word) for word in values["ExecStart"][0][1]]
        tell(event="ouverture", command=command, unit=str(name))
        return dbus.ObjectPath("/org/freedesktop/systemd1/job/1")

    @dbus.service.method("org.freedesktop.portal.OpenURI", in_signature="ssa{sv}", out_signature="o")
    def OpenURI(self, _parent, uri, _options):
        tell(event="lien", uri=str(uri))
        return dbus.ObjectPath("/org/freedesktop/portal/desktop/request/1")

    @dbus.service.method(PROPERTIES, in_signature="ss", out_signature="v")
    def Get(self, _interface, _name):
        return dbus.UInt32(4)

    @dbus.service.method("org.freedesktop.portal.FileChooser", in_signature="ssa{sv}", out_signature="o")
    def OpenFile(self, _parent, title, options):
        request = "/org/freedesktop/portal/desktop/request/2"
        tell(event="sélecteur", title=str(title), directory=bool(options.get("directory")),
             multiple=bool(options.get("multiple")))
        GLib.timeout_add(100, self.chosen, request)
        return dbus.ObjectPath(request)

    def chosen(self, request):
        message = dbus.lowlevel.SignalMessage(request, "org.freedesktop.portal.Request", "Response")
        uris = dbus.Array([dbus.String(uri) for uri in self.choice], signature="s")
        message.append(dbus.UInt32(0 if self.choice else 1), {"uris": uris}, signature="ua{sv}")
        self.bus.send_message(message)

    @dbus.service.method("org.freedesktop.FileManager1", in_signature="ass")
    def ShowItems(self, uris, _startup):
        tell(event="dossier", uris=[str(uri) for uri in uris])


def main():
    DBusGMainLoop(set_as_default=True)
    bus = dbus.bus.BusConnection(sys.argv[2])
    system = sys.argv[1] == "systeme"
    network = NetworkManager(bus) if system else None
    notifications = None if system else Notifications(bus)
    desktop = None if system else Desktop(bus)

    def orders(source, _condition):
        # Lecture directe : deux ordres rapprochés arrivent ensemble, et un tampon cacherait le second.
        data = os.read(source, 1 << 16)
        for line in data.splitlines():
            order(json.loads(line))
        if not data:
            loop.quit()
        return bool(data)

    def order(content):
        match content:
            case ["reseaux", networks]:
                network.set(networks)
            case ["reveil"]:
                network.wake()
            case ["signal-wifi"]:
                # Ce que NetworkManager émet sans cesse, et qui ne doit réveiller personne.
                network.changed(f"{NM}.AccessPoint", {"Strength": dbus.Byte(50)})
            case ["bouton", number, key]:
                notifications.ActionInvoked(number, key)
            case ["choix", uris]:
                desktop.choice = uris
            case ["serveur", True]:
                notifications.owned = dbus.service.BusName(Notifications.NAME, bus)
            case ["serveur", False]:
                bus.release_name(Notifications.NAME)
                notifications.owned = None
                tell(event="absent")

    GLib.io_add_watch(sys.stdin.fileno(), GLib.IO_IN | GLib.IO_HUP, orders)
    loop = GLib.MainLoop()
    tell(event="prêt")
    assert desktop or network
    loop.run()


main()
