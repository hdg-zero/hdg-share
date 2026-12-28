"""Coupures, pannes et changements : rien d'incomplet ne reste, et le service continue."""

import hashlib
import os
import signal
import socket
import struct
import subprocess
import threading
import time

import pytest
from lab import CAFE, HOME, PROGRAM, Phone, as_user, memory, until


def start_upload(phone, accepted, size, sent, file="f0"):
    """Commence un envoi, et le laisse en plan."""
    connection = phone.open()
    query = f"sessionId={accepted['sessionId']}&fileId={file}&token={accepted['files'][file]}"
    connection.putrequest("POST", f"/api/localsend/v2/upload?{query}")
    connection.putheader("Content-Length", str(size))
    connection.endheaders(b"x" * sent)
    return connection


def test_un_envoi_interrompu_ne_laisse_rien(lab, phone):
    _, accepted = phone.prepare({"entier": b"abc", "coupe": {"size": 10_000_000}})
    assert phone.upload(accepted, b"abc", "f0")[0] == 200
    connection = start_upload(phone, accepted, 10_000_000, 5_000_000, "f1")
    until(lambda: lab.state()["transfers"][0]["done"] > 1_000_000, what="envoi en cours")
    connection.sock.close()
    phone.post("cancel", sessionId=accepted["sessionId"])
    done = lab.desk.wait("notification")
    assert done["title"] == "Envoi interrompu" and "1 sur 2 fichiers" in done["body"]
    assert lab.files() == ["entier"]


def test_un_fichier_coupe_peut_etre_renvoye(lab, phone):
    _, accepted = phone.prepare({"a": {"size": 6}})
    connection = start_upload(phone, accepted, 6, 3)
    until(lambda: lab.state()["transfers"][0]["done"] == 3)
    connection.sock.close()
    until(lambda: lab.state()["transfers"][0]["done"] == 0, what="coupure vue")
    assert phone.upload(accepted, b"entier")[0] == 200
    assert (lab.downloads / "a").read_bytes() == b"entier"


def test_un_arret_brutal_ne_laisse_rien(lab, phone):
    _, accepted = phone.prepare({"a": {"size": 10_000_000}})
    connection = start_upload(phone, accepted, 10_000_000, 5_000_000)
    until(lambda: lab.state()["transfers"][0]["done"] > 1_000_000, what="envoi en cours")
    lab.stop("agent", signal.SIGKILL)
    connection.close()
    assert lab.files() == []
    lab.start_agent(allow=False)
    until(lambda: lab.state()["receiving"], what="reprise du service")
    assert len(lab.state()["devices"]) == 1


def test_un_contenu_abime_est_refuse(lab, phone):
    checksum = hashlib.sha256(b"bon").hexdigest()
    _, accepted = phone.prepare({"a": {"size": 3, "sha256": checksum}})
    assert phone.upload(accepted, b"mal")[0] == 422
    assert lab.files() == []
    assert phone.upload(accepted, b"bon")[0] == 200
    assert lab.desk.wait("notification")["title"] == "a"


def test_disque_plein(lab, phone):
    subprocess.run(["mkdir", "-p", lab.downloads], check=True)
    subprocess.run(["mount", "-t", "tmpfs", "-o", "size=4m,mode=1777", "tmpfs", lab.downloads], check=True)
    try:
        too_big = {"a": {"size": 50_000_000}}
        status, body = phone.prepare(too_big)
        assert status == 507 and "place" in body["message"]
        assert lab.desk.wait("notification")["title"] == "Pas assez de place"
        # Le disque se remplit après l'accord.
        _, accepted = phone.prepare({"a": {"size": 3_000_000}, "b": b"abc"})
        filler = lab.downloads / "autre"
        filler.write_bytes(b"x" * 2_500_000)
        try:
            assert phone.upload(accepted, b"x" * 3_000_000)[0] == 507
        except (BrokenPipeError, ConnectionError):
            pass
        assert phone.upload(accepted, b"abc", "f1")[0] == 200
        done = lab.desk.wait("notification", 2)
        assert done["title"] == "Envoi interrompu" and "plus de place" in done["body"]
        assert lab.files() == ["autre", "b"]
    finally:
        subprocess.run(["umount", "-l", lab.downloads], check=True)


def test_un_systeme_de_fichiers_sans_fichier_anonyme(lab, phone):
    """FAT ne connaît ni O_TMPFILE, ni les liens."""
    lab.downloads.mkdir(exist_ok=True)
    image = lab.folder / "cle.img"
    subprocess.run(["truncate", "-s", "20M", image], check=True)
    subprocess.run(["mkfs.vfat", image], check=True, capture_output=True)
    mounted = subprocess.run(["mount", "-o", "loop,umask=000", image, lab.downloads], check=False).returncode == 0
    if not mounted:
        pytest.skip("ce noyau ne monte pas FAT")
    try:
        _, accepted = phone.prepare({"a.txt": b"abc", "b": {"size": 9}})
        assert phone.upload(accepted, b"abc")[0] == 200
        connection = start_upload(phone, accepted, 9, 3, "f1")
        until(lambda: lab.state()["transfers"][0]["done"] == 6)
        connection.sock.close()
        until(lambda: lab.files() == ["a.txt"], what="fichier provisoire effacé")
    finally:
        subprocess.run(["umount", "-l", lab.downloads], check=True)


def test_changer_de_wifi(lab, phone):
    _, accepted = phone.prepare({"a": {"size": 1000}})
    connection = start_upload(phone, accepted, 1000, 500)
    until(lambda: lab.state()["transfers"], what="envoi en cours")
    lab.connect(CAFE)
    until(lambda: not lab.state()["receiving"], what="ancien réseau fermé")
    connection.close()
    lab.connect()
    until(lambda: not any(network["connected"] for network in lab.state()["networks"]))
    lab.connect(HOME)
    until(lambda: lab.state()["receiving"], what="retour à la maison")
    _, accepted = phone.prepare({"b": b"abc"})
    assert phone.upload(accepted, b"abc")[0] == 200
    assert lab.files() == ["b"]


def test_mise_en_veille(lab):
    """Au réveil, l'ordinateur se présente à nouveau, même si la connexion n'a pas changé."""
    listener = lab.networks.socket("tel1", socket.SOCK_DGRAM)
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind(("", 53317))
    group = struct.pack("4s4s", socket.inet_aton("224.0.0.167"), socket.inet_aton("10.77.1.11"))
    listener.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, group)
    # Les annonces du démarrage.
    time.sleep(3)
    listener.settimeout(0.1)
    try:
        while listener.recv(4096):
            pass
    except TimeoutError:
        pass
    lab.manager.order("reveil")
    listener.settimeout(3)
    assert b'"announce":true' in listener.recv(4096)


def test_sans_serveur_de_notifications(lab, tmp_path):
    lab.desk.order("serveur", False)
    lab.desk.wait("absent")
    phone = Phone(lab, tmp_path)
    answers = []
    thread = threading.Thread(target=lambda: answers.append(phone.prepare({"a": b"abc"})))
    thread.start()
    until(lambda: lab.state()["requests"], what="demande")
    until(lambda: lab.state()["problems"], what="problème signalé")
    # Le serveur démarre : la question l'attendait.
    lab.desk.order("serveur", True)
    lab.decide("accept")
    thread.join()
    assert phone.upload(answers[0][1], b"abc")[0] == 200
    assert lab.desk.wait("notification", 2)["title"] == "a"
    assert not lab.state()["problems"]


def test_sans_presse_papiers(bare, tmp_path):
    bare.env["WAYLAND_DISPLAY"] = "absent"
    bare.start_agent()
    phone = Phone(bare, tmp_path)
    phone.approve()
    message = {"size": 3, "fileType": "text/plain", "preview": "abc"}
    status, body = phone.prepare({"m.txt": message})
    assert status == 500 and "presse-papiers" in body["message"]
    assert bare.desk.wait("notification", 3)["title"] == "Texte non copié"
    # Les fichiers arrivent toujours.
    _, accepted = phone.prepare({"a": b"abc"})
    assert phone.upload(accepted, b"abc")[0] == 200


def test_port_deja_pris(bare):
    """Une autre application LocalSend est ouverte sur l'ordinateur."""
    code = "import socket,time;s=socket.create_server(('',53317));print('prêt',flush=True);time.sleep(60)"
    bare.start("autre", ["python3", "-c", code])
    until(lambda: "prêt" in (bare.folder / "autre.log").read_text(), what="port pris")
    bare.start("agent", [PROGRAM, "agent"])
    until((bare.run_folder / "hdg-share.sock").exists)
    until(lambda: bare.network("Maison").get("connected"))
    bare.cli("network", "allow", "Maison")
    until(lambda: bare.network("Maison").get("problem"), what="problème signalé")
    assert any("ne reçoit pas" in n["title"] for n in bare.desk.all("notification"))
    report = bare.cli("doctor", check=False)
    assert report.returncode == 1 and "TCP déjà pris par « python3 »" in report.stdout
    assert f"kill {bare.processes['autre'].pid}" in report.stdout


def test_un_tres_gros_fichier_ne_remplit_pas_la_memoire(lab, phone):
    size = int(os.environ.get("HDG_GROS", "1024")) << 20
    _, accepted = phone.prepare({"gros": {"size": size}})
    before = memory(lab.pid())[0]
    connection = start_upload(phone, accepted, size, 0)
    block, peak = os.urandom(1 << 20), 0
    start = time.monotonic()
    for index in range(size >> 20):
        connection.send(block)
        if index % 64 == 0:
            peak = max(peak, memory(lab.pid())[0])
    assert connection.getresponse().status == 200
    speed = size / (time.monotonic() - start) / 1e6
    print(f"\n{size >> 20} Mio à {speed:.0f} Mo/s, mémoire {before} Kio avant, {peak} Kio au plus")
    assert (lab.downloads / "gros").stat().st_size == size
    assert peak - before < 12_000, "la mémoire ne doit pas suivre la taille du fichier"


def test_deux_services_ne_se_genent_pas(lab):
    second = subprocess.run(
        lab.networks.inside("pc", as_user([PROGRAM, "agent"])), env=lab.env, capture_output=True, text=True, check=False
    )
    assert second.returncode == 1 and "déjà lancé" in second.stderr
    assert lab.state()["receiving"]


def test_repos(lab):
    """Au repos, le service ne se réveille pas : ni minuterie, ni signal du Wi-Fi."""
    time.sleep(4)

    def switches():
        total = 0
        for task in os.listdir(f"/proc/{lab.pid()}/task"):
            rows = open(f"/proc/{lab.pid()}/task/{task}/status").read().splitlines()
            total += sum(int(row.split()[1]) for row in rows if "ctxt_switches" in row)
        return total

    before = switches()
    for _ in range(20):
        lab.manager.order("signal-wifi")
        time.sleep(0.25)
    assert switches() - before <= 1
    rss, pss = memory(lab.pid())
    print(f"\nmémoire au repos : {rss} Kio résidents, {pss} Kio proportionnels")
