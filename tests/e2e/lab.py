"""Banc d'essai : de vrais réseaux séparés (espaces de noms du noyau), le vrai client de LocalSend dans le rôle du
téléphone, un vrai compositeur pour le presse-papiers. Seuls NetworkManager et le bureau sont simulés.

Demande les droits de root, dans une machine jetable ou un conteneur. hdg-share y tourne sans aucun droit.
"""

import contextlib
import hashlib
import http.client
import http.server
import json
import os
import pwd
import shutil
import signal
import socket
import ssl
import subprocess
import tempfile
import threading
import time
from pathlib import Path
from urllib.parse import parse_qsl, urlencode, urlsplit

ROOT = Path(__file__).resolve().parents[2]
PROGRAM = os.environ.get("HDG_SHARE", str(ROOT / "target/debug/hdg-share"))
PHONE = os.environ.get("LOCALSEND", "localsend-cli")
USER = 1000
PC, PC_ELSEWHERE = "10.77.1.1", "10.77.2.1"
PORT = 53317
HOME = {"uuid": "u-maison", "name": "Maison", "interface": "lan0", "address": PC}
CAFE = {"uuid": "u-cafe", "name": "Café", "interface": "lan1", "address": PC_ELSEWHERE}

BUS = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={path}</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"""


def until(condition, within=8.0, every=0.03, what="condition"):
    """Attend qu'une condition devienne vraie, et rend sa valeur."""
    end = time.monotonic() + within
    while True:
        value = condition()
        if value:
            return value
        if time.monotonic() > end:
            raise AssertionError(f"jamais obtenu en {within} s : {what}")
        time.sleep(every)


def run(*command):
    subprocess.run(command, check=True)


def as_user(command):
    """Sans aucun droit, comme dans une session."""
    return ["setpriv", f"--reuid={USER}", f"--regid={USER}", "--clear-groups", "--inh-caps=-all", *command]


def ensure_user():
    """D-Bus refuse un utilisateur inconnu du système, et l'image d'Arch n'en a aucun à ce numéro."""
    try:
        pwd.getpwuid(USER)
    except KeyError:
        run("useradd", f"--uid={USER}", "--user-group", "--no-create-home", "essai")


class Networks:
    """Deux réseaux locaux. L'ordinateur est relié aux deux, chaque téléphone à un seul."""

    def __init__(self):
        ensure_user()
        self.mark = f"hs{os.getpid()}"
        # Un disque monté par un essai doit être vu du service, déjà lancé.
        run("mount", "--make-rshared", "/")
        for name in ("pc", "tel1", "tel2", "cafe"):
            run("ip", "netns", "add", self.name(name))
            self.ip(name, "link", "set", "lo", "up")
        run("ip", "netns", "add", self.name("lan"))
        for bridge in ("br1", "br2"):
            self.ip("lan", "link", "add", bridge, "type", "bridge", "mcast_snooping", "0")
            self.ip("lan", "link", "set", bridge, "up")
        self.plug("pc", "lan0", PC, "br1")
        self.plug("pc", "lan1", PC_ELSEWHERE, "br2")
        self.plug("tel1", "wlan0", "10.77.1.11", "br1")
        self.plug("tel2", "wlan0", "10.77.1.12", "br1")
        self.plug("cafe", "wlan0", "10.77.2.11", "br2")

    def name(self, name):
        return f"{self.mark}-{name}"

    def ip(self, name, *arguments):
        run("ip", "-n", self.name(name), *arguments)

    def plug(self, name, interface, address, bridge):
        port = f"{name}-{bridge}"
        self.ip("lan", "link", "add", port, "type", "veth", "peer", "name", interface, "netns", self.name(name))
        self.ip("lan", "link", "set", port, "master", bridge)
        self.ip("lan", "link", "set", port, "up")
        self.ip(name, "address", "add", f"{address}/24", "broadcast", "+", "dev", interface)
        self.ip(name, "link", "set", interface, "up")
        if name != "pc":
            self.ip(name, "route", "add", "default", "dev", interface)

    def inside(self, name, command):
        return ["ip", "netns", "exec", self.name(name), *command]

    def socket(self, name, kind=socket.SOCK_STREAM):
        """Socket qui appartient à l'un des réseaux, quel que soit le fil qui s'en sert."""
        made = []

        def make():
            with open(f"/run/netns/{self.name(name)}") as space:
                os.setns(space.fileno(), os.CLONE_NEWNET)
            made.append(socket.socket(socket.AF_INET, kind))

        thread = threading.Thread(target=make)
        thread.start()
        thread.join()
        return made[0]

    def close(self):
        for name in ("pc", "tel1", "tel2", "cafe", "lan"):
            subprocess.run(["ip", "netns", "del", self.name(name)], check=False)


class Desk:
    """Un processus de bureau.py."""

    def __init__(self, kind, address, folder):
        script = Path(__file__).with_name("bureau.py")
        self.events = []
        journal = folder / f"{kind}.log"
        log = open(journal, "ab")
        self.process = subprocess.Popen(
            as_user(["python3", str(script), kind, address]),
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True,
        )
        threading.Thread(target=self._read, daemon=True).start()
        until(lambda: self.events or self.process.poll() is not None, what=f"bureau {kind}")
        assert self.events, f"bureau {kind} arrêté : {journal.read_text()}"

    def _read(self):
        for line in self.process.stdout:
            self.events.append(json.loads(line))

    def order(self, *order):
        self.process.stdin.write(json.dumps(order) + "\n")
        self.process.stdin.flush()

    def all(self, event):
        return [found for found in list(self.events) if found["event"] == event]

    def wait(self, event, number=1, within=8.0):
        """Le énième événement de ce genre."""
        until(lambda: len(self.all(event)) >= number, within, what=f"{event} n° {number} dans {self.events}")
        return self.all(event)[number - 1]


class Lab:
    def __init__(self, folder, networks, wayland):
        self.folder = folder
        self.networks = networks
        self.run_folder = Path(tempfile.mkdtemp(prefix="hdg-"))
        self.downloads = folder / "Téléchargements"
        self.processes = {}
        self.receivers = []
        config = folder / "config"
        config.mkdir(exist_ok=True)
        (config / "user-dirs.dirs").write_text('XDG_DOWNLOAD_DIR="$HOME/Téléchargements"\n')
        self.env = {
            "PATH": os.environ["PATH"],
            "HOME": str(folder),
            "XDG_RUNTIME_DIR": str(self.run_folder),
            "XDG_CONFIG_HOME": str(config),
            "XDG_STATE_HOME": str(folder / "state"),
            "LC_ALL": "C.UTF-8",
            "NO_COLOR": "1",
            "RUST_BACKTRACE": "1",
        }
        if wayland:
            self.env["WAYLAND_DISPLAY"] = str(wayland)
        os.chown(self.run_folder, USER, USER)
        run("chown", "-R", f"{USER}:{USER}", folder)
        for kind in ("session", "system"):
            path = self.run_folder / kind
            (folder / f"{kind}.conf").write_text(BUS.format(path=path))
            self.start(kind, ["dbus-daemon", "--nofork", f"--config-file={folder}/{kind}.conf"])
            until(path.exists, what=f"bus {kind}")
            self.env[f"DBUS_{kind.upper()}_BUS_ADDRESS"] = f"unix:path={path}"
            if kind == "system":
                self.env["DBUS_SYSTEM_BUS_ADDRESS"] = f"unix:path={path}"
        self.desk = Desk("session", self.env["DBUS_SESSION_BUS_ADDRESS"], folder)
        self.manager = Desk("systeme", self.env["DBUS_SYSTEM_BUS_ADDRESS"], folder)
        self.desk.order("serveur", True)
        self.connect(HOME)

    # --- Processus ---------------------------------------------------------------------

    def start(self, name, command):
        log = open(self.folder / f"{name}.log", "ab")
        inside = self.networks.inside("pc", as_user(command))
        self.processes[name] = subprocess.Popen(inside, env=self.env, stdout=log, stderr=log)
        return self.processes[name]

    def stop(self, name, how=signal.SIGTERM):
        process = self.processes.pop(name)
        process.send_signal(how)
        return process.wait(10)

    def start_agent(self, allow=True):
        self.start("agent", [PROGRAM, "agent"])
        until(lambda: self.cli("status", check=False).returncode == 0, what="service")
        if allow:
            self.allow("Maison")
            assert not self.network("Maison")["problem"], self.log()
            # La question posée à la connexion est refermée : les essais comptent à partir d'ici.
            self.desk.wait("fermeture")
            self.desk.events.clear()

    def allow(self, name):
        until(lambda: any(n["name"] == name for n in self.state()["networks"]), what=f"réseau {name}")
        self.cli("network", "allow", name)
        until(lambda: self.network(name)["listening"], what=f"écoute sur {name}")

    def pid(self):
        return self.processes["agent"].pid

    def close(self):
        for receiver in self.receivers:
            receiver.stop()
        for name in list(self.processes):
            self.stop(name, signal.SIGKILL)
        for desk in (self.desk, self.manager):
            desk.process.kill()
            desk.process.wait()
        shutil.rmtree(self.run_folder, ignore_errors=True)

    # --- hdg-share ---------------------------------------------------------------------

    def command(self, *arguments):
        return self.networks.inside("pc", as_user([PROGRAM, *map(str, arguments)]))

    def cli(self, *arguments, check=True, text=None):
        result = subprocess.run(
            self.command(*arguments), env=self.env, capture_output=True, text=True, timeout=30, check=False,
            input=text,
        )
        if check:
            assert result.returncode == 0, result.stderr + result.stdout
        return result

    def outgoing(self, *arguments):
        """Commence un envoi en ligne de commande, sans attendre sa fin."""
        return subprocess.Popen(
            self.command("--json", "send", *arguments), env=self.env, text=True,
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )

    def state(self):
        return json.loads(self.cli("--json", "status").stdout)

    def network(self, name):
        return next((n for n in self.state()["networks"] if n["name"] == name), {"listening": False})

    def connect(self, *networks):
        self.manager.order("reseaux", networks)

    def press(self, notification, key):
        self.desk.order("bouton", notification["id"], key)

    def decide(self, key, number=1):
        """Répond à la énième notification."""
        notification = self.desk.wait("notification", number)
        assert key in notification["actions"], notification
        self.press(notification, key)
        return notification

    def files(self):
        """Ce que contient le dossier de réception, fichiers cachés compris."""
        found = self.downloads.rglob("*") if self.downloads.exists() else []
        return sorted(str(path.relative_to(self.downloads)) for path in found if not path.is_dir())

    def log(self):
        return (self.folder / "agent.log").read_text()

    def clipboard(self):
        result = subprocess.run(as_user(["wl-paste", "--no-newline"]), env=self.env, capture_output=True, check=False)
        return result.stdout.decode()

    # --- Téléphones --------------------------------------------------------------------

    def send(self, *arguments, phone="tel1", to=PC, alias="Pixel de test", background=False):
        """Envoie avec le vrai client de LocalSend."""
        config = self.folder / f"config-{phone}"
        config.mkdir(exist_ok=True)
        env = {**self.env, "XDG_CONFIG_HOME": str(config), "LOCALSEND_ALIAS": alias, "HOME": str(config)}
        command = self.networks.inside(phone, [PHONE, "send", "--to", to, *map(str, arguments)])
        process = subprocess.Popen(
            command, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True
        )
        if background:
            return process
        process.output, _ = process.communicate(timeout=60)
        return process


class Terminal:
    """Le vrai client de LocalSend en attente d'un envoi. Il exige un terminal, et y répond par une touche."""

    def __init__(self, lab, phone="tel1", alias="Pixel de test"):
        self.folder = lab.folder / f"recu-{phone}"
        self.folder.mkdir(exist_ok=True)
        config = lab.folder / f"config-{phone}"
        config.mkdir(exist_ok=True)
        self.journal = lab.folder / f"terminal-{phone}.log"
        env = {
            **lab.env, "XDG_CONFIG_HOME": str(config), "LOCALSEND_ALIAS": alias, "HOME": str(config),
            "LOCALSEND_DESTINATION": str(self.folder), "TERM": "xterm", "COLUMNS": "200",
        }
        command = lab.networks.inside(phone, ["script", "-qefc", PHONE, "/dev/null"])
        self.process = subprocess.Popen(
            command, env=env, stdin=subprocess.PIPE, stdout=open(self.journal, "wb"), stderr=subprocess.STDOUT
        )
        lab.processes[f"terminal-{phone}"] = self.process
        until(lambda: any(device["name"] == alias for device in lab.state()["nearby"]), what=f"{alias} visible")

    def key(self, key):
        self.process.stdin.write(key.encode())
        self.process.stdin.flush()

    def screen(self):
        return self.journal.read_text(errors="replace")

    def files(self):
        return sorted(str(path.relative_to(self.folder)) for path in self.folder.rglob("*") if path.is_file())


class Phone:
    """Téléphone écrit à la main, pour ce que le vrai client refuse de faire."""

    def __init__(self, lab, folder, name="Pixel", space="tel1", kind="ec"):
        self.lab, self.space, self.alias = lab, space, name
        folder.mkdir(parents=True, exist_ok=True)
        self.key, self.certificate = folder / f"{name}.key", folder / f"{name}.crt"
        new = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256"] if kind == "ec" else ["-newkey", "rsa:2048"]
        subprocess.run(
            ["openssl", "req", "-x509", *new, "-nodes", "-days", "3650", "-subj", "/CN=LocalSend User",
             "-keyout", self.key, "-out", self.certificate],
            check=True, capture_output=True,
        )
        der = ssl.PEM_cert_to_DER_cert(self.certificate.read_text())
        self.fingerprint = hashlib.sha256(der).hexdigest().upper()

    def open(self, to=PC, anonymous=False, within=10):
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.check_hostname = False
        context.verify_mode = ssl.CERT_NONE
        if not anonymous:
            context.load_cert_chain(self.certificate, self.key)
        raw = self.lab.networks.socket(self.space)
        raw.settimeout(within)
        raw.connect((to, PORT))
        connection = http.client.HTTPSConnection(to, PORT, context=context, timeout=within)
        connection.sock = context.wrap_socket(raw)
        return connection

    def info(self, **changes):
        return {
            "alias": self.alias, "version": "2.1", "deviceModel": "Pixel", "deviceType": "mobile",
            "fingerprint": self.fingerprint, "port": PORT, "protocol": "https", "download": False, **changes,
        }

    def post(self, route, body=None, connection=None, **query):
        connection = connection or self.open()
        path = f"/api/localsend/v2/{route}" + (f"?{urlencode(query)}" if query else "")
        data = body if isinstance(body, bytes) else json.dumps(body or {}).encode()
        connection.request("POST", path, data, {"Content-Type": "application/json"})
        response = connection.getresponse()
        content = response.read()
        return response.status, json.loads(content) if content else None

    def prepare(self, files, connection=None, **info):
        """Propose des fichiers, donnés par nom et contenu ou par description complète."""
        described = {}
        for index, (name, content) in enumerate(files.items()):
            extra = content if isinstance(content, dict) else {"size": len(content)}
            described[f"f{index}"] = {
                "id": f"f{index}", "fileName": name, "fileType": "application/octet-stream", **extra
            }
        return self.post("prepare-upload", {"info": self.info(**info), "files": described}, connection)

    def upload(self, accepted, content, file="f0", connection=None):
        query = {"sessionId": accepted["sessionId"], "fileId": file, "token": accepted["files"][file]}
        return self.post("upload", content, connection, **query)

    def approve(self):
        """Se fait approuver, sans rien envoyer de plus qu'un fichier vide."""
        number = len(self.lab.desk.all("notification")) + 1
        done = []
        thread = threading.Thread(target=lambda: done.append(self.prepare({"approbation": b""})))
        thread.start()
        self.lab.decide("approve", number)
        thread.join()
        status, accepted = done[0]
        assert status == 200, accepted
        assert self.upload(accepted, b"")[0] == 200
        self.lab.desk.wait("notification", number + 1)
        (self.lab.downloads / "approbation").unlink()


class Receiver(Phone):
    """Téléphone écrit à la main qui reçoit, bien ou mal. `accept` et `store` se remplacent pour le faire mal."""

    def __init__(self, lab, folder, name="Pixel", space="tel1", shown=None, port=PORT):
        super().__init__(lab, folder, name, space)
        self.port = port
        self.requests, self.offers, self.received = [], [], {}
        # Ce qu'il annonce, si ce n'est pas son vrai certificat.
        self.shown = shown or self.fingerprint
        self.accept = lambda offer: (200, {"sessionId": "s1", "files": {key: f"jeton {key}" for key in offer["files"]}})
        self.store = None
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(self.certificate, self.key)
        self.listener = lab.networks.socket(space)
        self.listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.listener.bind(("0.0.0.0", port))
        self.listener.listen(16)
        receiver = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_POST(self):
                url = urlsplit(self.path)
                route, query = url.path.rsplit("/", 1)[1], dict(parse_qsl(url.query))
                receiver.requests.append((route, query))
                length = int(self.headers["Content-Length"])
                if route == "upload" and receiver.store:
                    status, answer = receiver.store(self, query, length), None
                    if status is None:
                        self.close_connection = True
                        return
                elif route == "upload":
                    content = self.rfile.read(length)
                    if len(content) < length:
                        self.close_connection = True
                        return
                    receiver.received[query["fileId"]] = content
                    status, answer = 200, None
                else:
                    body = self.rfile.read(length)
                    status, answer = 200, receiver.info(fingerprint=receiver.shown)
                    if route == "prepare-upload":
                        receiver.offers.append(json.loads(body))
                        status, answer = receiver.accept(receiver.offers[-1])
                data = json.dumps(answer).encode() if answer is not None else b""
                self.send_response(status)
                if status != 204:
                    self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *_):
                pass

        def serve(raw, address):
            try:
                raw.settimeout(30)
                Handler(context.wrap_socket(raw, server_side=True), address, None)
            except OSError:
                pass
            finally:
                raw.close()

        def accept():
            while True:
                try:
                    raw, address = self.listener.accept()
                except OSError:
                    return
                threading.Thread(target=serve, args=(raw, address), daemon=True).start()

        threading.Thread(target=accept, daemon=True).start()
        lab.receivers.append(self)

    def show(self, to=PC, **changes):
        """Se montre, comme LocalSend en réponse à une recherche."""
        info = {"fingerprint": self.shown, "port": self.port, **changes}
        return self.post("register", self.info(**info), self.open(to))

    def routes(self):
        """Ce qui lui a été demandé, hors présentations : une recherche en fait à tout moment."""
        return [route for route, _ in self.requests if route != "register"]

    def names(self):
        return {file["fileName"]: file for file in self.offers[-1]["files"].values()}

    def stop(self):
        # Fermer ne suffit pas : le fil qui attend une connexion garderait le port ouvert.
        with contextlib.suppress(OSError):
            self.listener.shutdown(socket.SHUT_RDWR)
        self.listener.close()


def memory(pid):
    """Mémoire résidente et proportionnelle, en Kio."""
    rows = Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines()[1:]
    values = {row.split(":")[0]: int(row.split()[1]) for row in rows}
    return values["Rss"], values["Pss"]
