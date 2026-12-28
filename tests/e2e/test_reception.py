"""Recevoir, avec le vrai client de LocalSend dans le rôle du téléphone."""

import json
import os
import threading

from lab import CAFE, HOME, PC_ELSEWHERE, Phone, until


def test_accepter_un_fichier_une_fois(lab, tmp_path):
    photo = tmp_path / "photo.jpg"
    photo.write_bytes(os.urandom(3_000_000))
    sending = lab.send(photo, background=True)
    asked = lab.decide("accept")
    assert asked["title"] == "Pixel de test"
    assert "1 fichier, 2,9 Mio" in asked["body"] and "10.77.1.11" in asked["body"]
    assert list(asked["actions"].values()) == ["Accepter", "Approuver", "Refuser"]
    assert sending.wait(20) == 0
    done = lab.desk.wait("notification", 2)
    assert done["title"] == "photo.jpg"
    assert list(done["actions"].values()) == ["Ouvrir", "Ouvrir le dossier"]
    assert "image-path" not in done["hints"], "une image reçue ne doit pas être décodée d'office"
    assert (lab.downloads / "photo.jpg").read_bytes() == photo.read_bytes()
    assert not lab.desk.all("ouverture"), "rien ne s'ouvre tout seul"
    lab.press(done, "default")
    assert lab.desk.wait("ouverture")["command"] == ["xdg-open", str(lab.downloads / "photo.jpg")]
    state = lab.state()
    assert state["devices"] == [], "accepter n'est pas approuver"
    assert [file["name"] for file in state["history"]] == ["photo.jpg"]


def test_ouvrir_le_dossier(lab, phone):
    _, accepted = phone.prepare({"a b.pdf": b"abc"})
    phone.upload(accepted, b"abc")
    lab.press(lab.desk.wait("notification"), "folder")
    assert lab.desk.wait("dossier")["uris"][0].endswith("/a%20b.pdf")


def test_approuver_puis_recevoir_sans_question(lab, tmp_path):
    for name in ("un.txt", "deux.txt"):
        (tmp_path / name).write_text(name)
    sending = lab.send(tmp_path / "un.txt", background=True)
    lab.decide("approve")
    assert sending.wait(20) == 0
    lab.desk.wait("notification", 2)
    # Le nom peut changer : seul le certificat compte.
    assert lab.send(tmp_path / "deux.txt", alias="Autre nom").returncode == 0
    assert lab.desk.wait("notification", 3)["title"] == "deux.txt"
    assert lab.files() == ["deux.txt", "un.txt"]
    devices = json.loads(lab.cli("--json", "devices").stdout)
    assert [device["name"] for device in devices] == ["Autre nom"]
    lab.cli("forget", "Autre nom")
    sending = lab.send(tmp_path / "un.txt", background=True)
    lab.decide("refuse", 4)
    assert sending.wait(20) != 0
    assert lab.files() == ["deux.txt", "un.txt"]


def test_repondre_en_ligne_de_commande(lab, tmp_path):
    (tmp_path / "a.txt").write_text("a")
    sending = lab.send(tmp_path / "a.txt", background=True)
    until(lambda: lab.state()["requests"], what="demande")
    assert "Pixel de test : 1 fichier" in lab.cli("status").stdout
    lab.cli("approve")
    assert sending.wait(20) == 0
    until(lambda: lab.files() == ["a.txt"])
    # La question disparaît de l'écran.
    assert lab.desk.wait("fermeture")["id"] == lab.desk.wait("notification")["id"]
    assert "a.txt" in lab.cli("files").stdout
    lab.cli("open", "--folder")
    lab.desk.wait("dossier")
    lab.cli("files", "--clear")
    assert lab.state()["history"] == [] and lab.files() == ["a.txt"]


def test_un_texte_va_dans_le_presse_papiers(lab):
    secret = "mot de passe : Tr0ub4dor & <b>gras</b> é\nligne 2"
    sending = lab.send("--text", secret, background=True)
    asked = lab.decide("approve")
    assert "un texte" in asked["body"] and "Tr0ub4dor" not in json.dumps(asked)
    assert sending.wait(20) == 0
    done = lab.desk.wait("notification", 2)
    assert done["title"] == "Texte copié" and "caractères" in done["body"] and not done["actions"]
    assert lab.clipboard() == secret
    # Ni notification, ni journal, ni état, ni historique, ni fichier.
    everything = json.dumps(lab.desk.events) + lab.log() + json.dumps(lab.state())
    everything += (lab.folder / "state/hdg-share/state.json").read_text()
    assert "Tr0ub4dor" not in everything
    assert lab.files() == []


def test_un_lien_se_propose_a_l_ouverture(lab):
    link = "https://example.org/a?jeton=secret"
    sending = lab.send("--text", link, background=True)
    lab.decide("accept")
    assert sending.wait(20) == 0
    done = lab.desk.wait("notification", 2)
    assert done["title"] == "Lien copié" and "example.org" in done["body"] and "secret" not in done["body"]
    assert lab.clipboard() == link
    assert not lab.desk.all("lien")
    lab.press(done, "default")
    assert lab.desk.wait("lien")["uri"] == link


def test_un_dossier_garde_sa_forme(lab, tmp_path):
    folder = tmp_path / "Vacances"
    (folder / "jour 1").mkdir(parents=True)
    (folder / "jour 1/a.jpg").write_text("a")
    (folder / "b.jpg").write_text("b")
    sending = lab.send(folder, background=True)
    lab.decide("accept")
    assert sending.wait(20) == 0
    assert lab.desk.wait("notification", 2)["title"] == "2 fichiers reçus"
    assert lab.files() == ["Vacances/b.jpg", "Vacances/jour 1/a.jpg"]


def test_plusieurs_telephones_a_la_fois(lab, tmp_path):
    size = 40_000_000
    for name in ("un", "deux"):
        (tmp_path / name).write_bytes(os.urandom(size))
    first = lab.send(tmp_path / "un", phone="tel1", background=True)
    second = lab.send(tmp_path / "deux", phone="tel2", alias="iPhone", background=True)
    until(lambda: len(lab.state()["requests"]) == 2, what="deux demandes")
    lab.cli("accept")
    lab.cli("accept")
    assert first.wait(30) == 0 and second.wait(30) == 0
    lab.desk.wait("notification", 4)
    for name in ("un", "deux"):
        assert (lab.downloads / name).read_bytes() == (tmp_path / name).read_bytes()


def test_le_telephone_decouvre_l_ordinateur(lab):
    """Le vrai client trouve l'ordinateur par son nom, sans connaître son adresse."""
    name = lab.state()["name"]
    sending = lab.send("--text", "bonjour", to=name, background=True)
    lab.decide("accept")
    assert sending.wait(20) == 0
    assert lab.network("Maison")["contact"]


def test_pause(lab, tmp_path):
    (tmp_path / "a.txt").write_text("a")
    lab.cli("pause")
    until(lambda: not lab.state()["receiving"])
    assert "en pause" in lab.cli("status").stdout
    assert lab.send(tmp_path / "a.txt").returncode != 0
    lab.stop("agent")
    lab.start_agent(allow=False)
    assert lab.state()["paused"], "la pause survit au redémarrage"
    lab.cli("resume")
    until(lambda: lab.state()["receiving"], what="reprise")


def test_rien_n_ecoute_sur_un_reseau_inconnu(bare, tmp_path):
    lab = bare
    lab.start_agent(allow=False)
    asked = lab.desk.wait("notification")
    assert "Maison" in asked["title"]
    phone = Phone(lab, tmp_path)

    def refused(phone, to):
        try:
            phone.open(to, within=1).close()
        except OSError:
            return True
        return False

    assert refused(phone, "10.77.1.1")
    lab.press(asked, "allow")
    until(lambda: lab.state()["receiving"], what="réseau autorisé")
    assert not refused(phone, "10.77.1.1")
    # L'autre interface reste fermée : le noyau n'y répond pas.
    stranger = Phone(lab, tmp_path, "Inconnu", "cafe")
    lab.connect(HOME, CAFE)
    lab.desk.wait("notification", 2)
    assert refused(stranger, PC_ELSEWHERE)
    lab.cli("network", "deny", "Café")
    assert refused(stranger, PC_ELSEWHERE)
    lab.cli("network", "deny", "Maison")
    until(lambda: refused(phone, "10.77.1.1"), what="réseau fermé")


def test_un_wifi_ouvert_n_est_jamais_propose(bare):
    bare.connect({**CAFE, "open": True})
    bare.start_agent(allow=False)
    until(lambda: bare.network("Café").get("open"), what="Wi-Fi ouvert")
    assert not bare.desk.all("notification") and not bare.state()["receiving"]


def test_un_certificat_rsa_ou_ec(lab, tmp_path):
    """L'application crée une clé RSA, d'autres clients une clé elliptique."""
    for index, kind in enumerate(("rsa", "ec")):
        phone = Phone(lab, tmp_path, f"tel-{kind}", kind=kind)
        thread = threading.Thread(target=phone.prepare, args=({"a": b""},))
        thread.start()
        lab.decide("refuse", index + 1)
        thread.join()
