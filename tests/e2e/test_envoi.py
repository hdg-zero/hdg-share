"""Envoyer depuis le PC : au vrai client de LocalSend, puis à des téléphones qui se comportent mal."""

import json
import os
import signal
import socket
import threading
import time

import pytest
from lab import CAFE, HOME, Receiver, Terminal, memory, until


def result(process):
    """Bilan JSON d'un envoi, et réussite de la commande."""
    output, errors = process.communicate(timeout=30)
    return json.loads(output), process.returncode, errors


@pytest.fixture
def sources(lab):
    folder = lab.folder / "à envoyer"
    folder.mkdir()
    (folder / "photo.jpg").write_bytes(os.urandom(3_000_000))
    (folder / "vide.txt").write_bytes(b"")
    (folder / "Vacances/jour 1").mkdir(parents=True)
    (folder / "Vacances/jour 1/été.png").write_bytes(b"png")
    (folder / "Vacances/b.txt").write_bytes(b"b")
    os.utime(folder / "photo.jpg", (1_700_000_000, 1_700_000_000))
    return folder


# --- Le vrai client de LocalSend -------------------------------------------------------


def test_fichiers_et_dossiers_au_vrai_client(lab, sources):
    # Le téléphone envoie d'abord : c'est ainsi qu'il est approuvé.
    sending = lab.send("--text", "bonjour", background=True)
    lab.decide("approve")
    assert sending.wait(20) == 0
    phone = Terminal(lab)
    sending = lab.outgoing(sources / "photo.jpg", sources / "vide.txt", sources / "Vacances")
    until(lambda: any(t["outgoing"] and t["waiting"] for t in lab.state()["transfers"]), what="attente")
    assert "vers Pixel de test : en attente" in lab.cli("status").stdout
    until(lambda: "Accept" in phone.screen(), what=phone.screen())
    phone.key("y")
    sent, code, errors = result(sending)
    assert code == 0, errors
    assert (sent["files"], sent["files_done"], sent["size"], sent["error"]) == (4, 4, 3_000_004, None)
    until(lambda: len(phone.files()) == 4, what=phone.files())
    # Ce client range tout au même endroit. L'application, elle, recrée les dossiers.
    assert phone.files() == ["b.txt", "photo.jpg", "vide.txt", "été.png"]
    photo = phone.folder / "photo.jpg"
    assert photo.read_bytes() == (sources / "photo.jpg").read_bytes()
    assert int(photo.stat().st_mtime) == 1_700_000_000, "la date de la photo suit"
    note = lab.desk.all("notification")[-1]
    assert note["title"] == "Envoyé à Pixel de test" and "4 fichiers" in note["body"] and not note["actions"]


def test_texte_au_vrai_client(lab):
    phone = Terminal(lab)
    mark = lab.state()["nearby"][0]["fingerprint"][:8]
    secret = "mot de passe : Tr0ub4dor é"
    done = []
    sending = threading.Thread(target=lambda: done.append(lab.cli("send", "--to", mark, "-", text=secret)))
    sending.start()
    until(lambda: "Tr0ub4dor" in phone.screen(), what=phone.screen())
    phone.key("y")
    sending.join(20)
    assert "un texte" in done[0].stdout
    lab.desk.wait("notification")
    everything = json.dumps(lab.desk.events) + lab.log() + json.dumps(lab.state()) + done[0].stdout
    assert "Tr0ub4dor" not in everything


def test_refus_du_vrai_client(lab, sources):
    phone = Terminal(lab)
    mark = lab.state()["nearby"][0]["fingerprint"][:8]
    sending = lab.outgoing("--to", mark, sources / "photo.jpg")
    until(lambda: "Accept" in phone.screen(), what=phone.screen())
    phone.key("n")
    sent, code, errors = result(sending)
    assert code == 1 and sent["error"] == "Refusé sur l'appareil." and "Refusé" in errors
    assert phone.files() == [] and lab.state()["transfers"] == []


# --- Ce qui part -----------------------------------------------------------------------


def test_description_de_l_envoi(lab, receiver, sources):
    sent, code, errors = result(lab.outgoing(sources / "photo.jpg", sources / "Vacances"))
    assert code == 0, errors
    names = receiver.names()
    assert sorted(names) == ["Vacances/b.txt", "Vacances/jour 1/été.png", "photo.jpg"]
    assert names["photo.jpg"]["fileType"] == "image/jpeg", "une photo doit rejoindre la galerie"
    assert names["photo.jpg"]["metadata"]["modified"].startswith("2023-11-14T22:13:20")
    assert all(key == file["id"] for key, file in receiver.offers[-1]["files"].items())
    assert receiver.offers[-1]["info"]["fingerprint"] == lab.state()["fingerprint"]
    assert receiver.received[names["photo.jpg"]["id"]] == (sources / "photo.jpg").read_bytes()
    assert receiver.routes() == ["prepare-upload", *["upload"] * 3]


def test_presse_papiers(lab, receiver):
    receiver.accept = lambda offer: (204, None)
    refused = lab.cli("send", "--clipboard", check=False)
    assert refused.returncode == 1 and "ne contient pas de texte" in refused.stderr
    lab.start("copie", ["wl-copy", "--foreground", "https://example.org/é"])
    until(lambda: lab.clipboard(), what="copie")
    lab.cli("send", "--clipboard")
    (file,) = receiver.offers[-1]["files"].values()
    assert file["preview"] == "https://example.org/é" and file["fileType"] == "text/plain"
    assert file["size"] == len(file["preview"].encode())


def test_long_texte(lab, receiver):
    text = "é" * 20_000
    lab.cli("send", "-", text=text)
    (file,) = receiver.offers[-1]["files"].values()
    assert "preview" not in file, "au-delà de 16 Kio, LocalSend attend un fichier"
    assert receiver.received["0"].decode() == text
    assert "vide" in lab.cli("send", "-", text=" \n", check=False).stderr
    assert "trop long" in lab.cli("send", "-", text="a" * 1_100_000, check=False).stderr


def test_fichiers_impossibles(lab, receiver, sources):
    (sources / "dossier vide").mkdir()
    for path, reason in {"absent": "absent", "/dev/null": "ni un fichier", "dossier vide": "aucun fichier"}.items():
        refused = lab.cli("send", sources / path, check=False)
        assert refused.returncode == 1 and reason in refused.stderr, refused.stderr
    assert receiver.offers == []


def test_une_partie_acceptee(lab, receiver, sources):
    receiver.accept = lambda offer: (200, {"sessionId": "s1", "files": {"1": "j"}})
    sent, code, _ = result(lab.outgoing(sources / "photo.jpg", sources / "vide.txt"))
    assert code == 0 and (sent["files"], sent["files_done"]) == (1, 1)
    assert receiver.received == {"1": b""}


def test_deux_envois_se_suivent(lab, receiver, sources):
    """Un téléphone répond « occupé » à un second envoi : hdg-share attend son tour."""
    go = threading.Event()
    accept = receiver.accept
    receiver.accept = lambda offer: go.wait(20) and accept(offer)
    first, second = lab.outgoing(sources / "photo.jpg"), lab.outgoing(sources / "vide.txt")
    until(lambda: len(lab.state()["transfers"]) == 2, what="deux envois")
    time.sleep(0.5)
    assert len(receiver.offers) == 1
    go.set()
    assert result(first)[1] == 0 and result(second)[1] == 0
    assert len(receiver.offers) == 2


def test_un_gros_fichier_sans_remplir_la_memoire(lab, receiver, sources):
    size = 1 << 30
    with open(sources / "gros.bin", "wb") as file:
        file.truncate(size)

    def store(handler, query, length):
        left = length
        while left:
            left -= len(handler.rfile.read(min(left, 1 << 20)))
        return 200

    receiver.store = store
    sending, peak = lab.outgoing(sources / "gros.bin"), 0
    while sending.poll() is None:
        peak = max(peak, memory(lab.pid())[0])
        time.sleep(0.05)
    sent, code, errors = result(sending)
    assert code == 0 and sent["size"] == size, errors
    assert peak < 60 * 1024, f"{peak} Kio"


# --- À qui -----------------------------------------------------------------------------


def test_un_inconnu_se_designe_par_son_empreinte(lab, tmp_path, sources):
    phone = Receiver(lab, tmp_path / "tel", "Inconnu")
    phone.show()
    listed = json.loads(lab.cli("--json", "nearby").stdout)
    assert [(d["name"], d["approved"], d["fingerprint"]) for d in listed] == [("Inconnu", False, phone.fingerprint)]
    assert "non approuvé" in lab.cli("nearby").stdout
    refused = lab.cli("send", "--to", "inconnu", sources / "vide.txt", check=False)
    assert refused.returncode == 1 and phone.fingerprint[:8] in refused.stderr
    assert "aucun appareil approuvé" in lab.cli("send", sources / "vide.txt", check=False).stderr
    assert phone.offers == []
    lab.cli("send", "--to", phone.fingerprint[:8], sources / "vide.txt")
    assert len(phone.offers) == 1 and lab.state()["devices"] == [], "envoyer n'approuve pas"


def test_trouve_sans_annonce(lab, tmp_path, sources):
    """La borne retient la multidiffusion, et le pare-feu ce qui vient du téléphone : il faut aller le chercher."""
    phone = Receiver(lab, tmp_path / "tel", shown="AB" * 32)
    elsewhere = Receiver(lab, tmp_path / "ailleurs", "Ailleurs", "cafe")
    lab.connect(HOME, CAFE)
    until(lambda: len(lab.state()["networks"]) == 2, what="deux réseaux")
    time.sleep(3)
    assert phone.requests == [], "au repos, le service ne cherche personne"
    (device,) = json.loads(lab.cli("--json", "nearby").stdout)
    assert device["fingerprint"] == phone.fingerprint, "l'empreinte est celle du certificat, quoi qu'il annonce"
    assert (device["name"], device["address"], device["model"]) == ("Pixel", "10.77.1.11", "Pixel")
    lab.cli("send", "--to", phone.fingerprint[:8], sources / "vide.txt")
    assert len(phone.offers) == 1
    assert elsewhere.requests == [], "rien ne part sur un réseau qui n'est pas choisi"


def test_un_telephone_silencieux_reste_visible(lab, tmp_path):
    """Muet depuis plus de 30 s mais toujours là, il est retrouvé à son adresse, même sur un autre port."""
    phone = Receiver(lab, tmp_path / "tel", port=53400)
    phone.show()
    time.sleep(31)
    assert len(json.loads(lab.cli("--json", "nearby").stdout)) == 1
    phone.stop()
    time.sleep(27)
    assert json.loads(lab.cli("--json", "nearby").stdout) == [], "parti, il est oublié"


def test_qui_envoie_devient_visible(lab, phone):
    assert [device["name"] for device in lab.state()["nearby"]] == [phone.alias]


def test_un_homonyme_ne_recoit_rien(lab, receiver, tmp_path, sources):
    double = Receiver(lab, tmp_path / "double", "PIXEL", "tel2")
    double.show()
    nearby = {device["name"]: device for device in lab.state()["nearby"]}
    assert nearby["PIXEL"]["impostor"] and not nearby["Pixel"]["impostor"]
    lab.cli("send", "--to", "pixel", sources / "vide.txt")
    assert len(receiver.offers) == 1 and double.offers == []
    # Le vrai s'en va : l'autre ne prend pas sa place.
    receiver.stop()
    refused = lab.cli("send", "--to", "Pixel", sources / "vide.txt", check=False)
    assert refused.returncode == 1 and double.offers == []


def test_un_certificat_emprunte_n_est_jamais_liste(lab, receiver, tmp_path, sources):
    """Annoncer l'empreinte d'un autre ne suffit pas, ni par le réseau, ni en HTTPS, ni sans certificat."""
    thief = Receiver(lab, tmp_path / "voleur", "Pixel", "tel2", shown=receiver.fingerprint)
    announce = json.dumps({**thief.info(fingerprint=receiver.fingerprint), "announce": True}).encode()
    udp = lab.networks.socket("tel2", socket.SOCK_DGRAM)
    udp.sendto(announce, ("224.0.0.167", 53317))
    thief.show()
    time.sleep(3.1)
    connection = thief.open(anonymous=True)
    thief.post("register", thief.info(fingerprint=receiver.fingerprint), connection)
    time.sleep(1)
    (device,) = lab.state()["nearby"]
    assert device["address"] == "10.77.1.11"
    lab.cli("send", sources / "vide.txt")
    assert len(receiver.offers) == 1 and thief.offers == [] and "prepare-upload" not in thief.routes()


def test_sans_chiffrement_jamais(lab, tmp_path):
    phone = Receiver(lab, tmp_path / "tel")
    phone.show(protocol="http")
    assert lab.state()["nearby"] == []


def test_une_ancienne_version_est_rappelee(lab, tmp_path):
    """Sans certificat à la présentation, l'identité se vérifie en l'appelant."""
    phone = Receiver(lab, tmp_path / "tel")
    phone.post("register", phone.info(), phone.open(anonymous=True))
    until(lambda: lab.state()["nearby"], what="appareil visible")
    assert [route for route, _ in phone.requests] == ["register"]


def test_personne_en_pause_ni_ailleurs(lab, receiver, sources):
    lab.cli("pause")
    until(lambda: lab.state()["nearby"] == [], what="liste vidée")
    assert "en pause" in lab.cli("send", sources / "vide.txt", check=False).stderr
    lab.cli("resume")
    until(lambda: lab.network("Maison")["listening"], what="reprise")
    receiver.show()
    assert len(lab.state()["nearby"]) == 1
    lab.connect(CAFE)
    until(lambda: lab.state()["nearby"] == [], what="liste vidée")


# --- Ce qui tourne mal -----------------------------------------------------------------


@pytest.mark.parametrize(
    ("status", "expected"),
    [(401, "code PIN"), (403, "Refusé"), (409, "occupé"), (429, "trop de demandes"), (500, "erreur (500)")],
)
def test_le_telephone_dit_non(lab, receiver, sources, status, expected):
    receiver.accept = lambda offer: (status, {"message": "<b>non</b>"})
    sent, code, _ = result(lab.outgoing(sources / "photo.jpg"))
    assert code == 1 and expected in sent["error"]
    note = lab.desk.wait("notification")
    assert note["title"] == "Rien n'a été envoyé à Pixel" and expected in note["body"]
    assert receiver.received == {}


def test_reponse_illisible(lab, receiver, sources):
    receiver.accept = lambda offer: (200, ["rien"])
    assert "coupée" in result(lab.outgoing(sources / "photo.jpg"))[0]["error"]


def test_interrompre_ici(lab, receiver, sources):
    """Par « cancel » comme par Ctrl + C, avant l'accord comme pendant l'envoi."""
    accept, go = receiver.accept, threading.Event()
    receiver.accept = lambda offer: go.wait(20) and (403, None)
    sending = lab.outgoing(sources / "photo.jpg")
    until(lambda: receiver.offers, what="demande")
    lab.cli("cancel", lab.state()["transfers"][0]["id"])
    sent, code, _ = result(sending)
    assert code == 1 and sent["error"] == "Interrompu."
    until(lambda: ("cancel", {}) in receiver.requests, what="téléphone prévenu")
    go.set()
    receiver.accept = accept
    receiver.store = lambda handler, query, length: handler.rfile.read(1000) and time.sleep(5)
    sending = lab.outgoing(sources / "photo.jpg")
    until(lambda: "upload" in receiver.routes(), what="envoi")
    # setpriv et ip s'effacent devant hdg-share : c'est bien lui qui reçoit le signal.
    sending.send_signal(signal.SIGINT)
    assert result(sending)[0]["error"] == "Interrompu."
    until(lambda: ("cancel", {"sessionId": "s1"}) in receiver.requests, what="téléphone prévenu")
    assert lab.desk.all("notification") == [], "inutile de dire à quelqu'un ce qu'il vient de faire"


def test_interrompre_sur_le_telephone(lab, receiver, tmp_path, sources):
    receiver.store = lambda handler, query, length: handler.rfile.read(1000) and time.sleep(5)
    sending = lab.outgoing(sources / "photo.jpg")
    until(lambda: "upload" in receiver.routes(), what="envoi")
    # Un autre appareil ne peut pas interrompre à sa place.
    stranger = Receiver(lab, tmp_path / "autre", "Autre", "tel2")
    stranger.post("cancel", {}, sessionId="s1")
    time.sleep(0.3)
    assert sending.poll() is None
    receiver.post("cancel", {}, sessionId="s1")
    assert result(sending)[0]["error"] == "Interrompu sur l'appareil."


def test_une_coupure_breve_se_rattrape(lab, receiver, sources):
    cut = []

    def store(handler, query, length):
        if not cut:
            cut.append(handler.rfile.read(500_000))
            handler.connection.close()
            return None
        receiver.received[query["fileId"]] = handler.rfile.read(length)
        return 200

    receiver.store = store
    sent, code, errors = result(lab.outgoing(sources / "photo.jpg", sources / "vide.txt"))
    assert code == 0 and sent["size"] == 3_000_000, errors
    assert receiver.received["0"] == (sources / "photo.jpg").read_bytes()


def test_un_telephone_disparait(lab, receiver, sources):
    def store(handler, query, length):
        receiver.stop()
        handler.rfile.read(min(length, 500_000))
        handler.connection.close()

    receiver.store = store
    sent, code, _ = result(lab.outgoing(sources / "vide.txt", sources / "photo.jpg"))
    assert code == 1 and sent["files_done"] == 0 and "coupée" in sent["error"]
    refused = result(lab.outgoing(sources / "vide.txt"))[0]
    assert "ne répond pas" in refused["error"] and lab.state()["nearby"] == []


def test_le_telephone_ne_peut_pas_tout_ranger(lab, receiver, sources):
    def store(handler, query, length):
        handler.rfile.read(length)
        return 500 if query["fileId"] == "0" else 200

    receiver.store = store
    sent, code, _ = result(lab.outgoing(sources / "photo.jpg", sources / "vide.txt"))
    assert code == 1 and sent["files_done"] == 1 and "photo.jpg" in sent["error"]
    note = lab.desk.wait("notification")
    assert note["title"] == "Envoi incomplet à Pixel" and "1 sur 2 fichiers" in note["body"]


def test_un_fichier_change_pendant_l_attente(lab, receiver, sources):
    accept = receiver.accept

    def change(offer):
        (sources / "photo.jpg").write_bytes(b"court")
        (sources / "Vacances/jour 1/été.png").unlink()
        return accept(offer)

    receiver.accept = change
    sent, code, _ = result(lab.outgoing(sources / "photo.jpg", sources / "Vacances"))
    assert code == 1 and "a changé" in sent["error"] and sent["files_done"] == 1
    assert receiver.received == {"1": b"b"}
    until(lambda: "cancel" in receiver.routes(), what="téléphone prévenu")


def test_un_changement_de_reseau(lab, receiver, sources):
    receiver.store = lambda handler, query, length: handler.rfile.read(1000) and time.sleep(5)
    sending = lab.outgoing(sources / "photo.jpg")
    until(lambda: "upload" in receiver.routes(), what="envoi")
    lab.connect(CAFE)
    assert result(sending)[0]["error"] == "Le réseau a changé."
    lab.connect(HOME)


def test_la_pause_laisse_finir(lab, receiver, sources):
    def store(handler, query, length):
        time.sleep(1)
        handler.rfile.read(length)
        return 200

    receiver.store = store
    sending = lab.outgoing(sources / "photo.jpg")
    until(lambda: "upload" in receiver.routes(), what="envoi")
    lab.cli("pause")
    assert result(sending)[1] == 0
