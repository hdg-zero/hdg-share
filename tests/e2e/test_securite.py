"""Ce qu'un téléphone hostile, ou un imposteur, ne doit pas obtenir."""

import json
import threading
import time

from lab import PC, PORT, Phone, until


def ask(phone, files, **info):
    """Propose des fichiers sans attendre la réponse."""
    answers = []
    thread = threading.Thread(target=lambda: answers.append(phone.prepare(files, **info)))
    thread.start()

    def answer():
        thread.join(15)
        return answers[0]

    return answer


def test_un_nom_ne_sort_pas_du_dossier(lab, phone):
    names = {
        "../../echappe": "_/_/echappe",
        "/etc/passwd": "etc/passwd",
        "..": "_ (1)",
        ".bashrc": "_bashrc",
        "a\u202egpj.exe": "agpj.exe",
        "x\n\x1b[31m.txt": "x[31m.txt",
    }
    status, accepted = phone.prepare(dict.fromkeys(names, b"x"))
    assert status == 200
    for index in range(len(names)):
        assert phone.upload(accepted, b"x", f"f{index}")[0] == 200
    assert lab.files() == sorted(names.values())
    assert not (lab.folder / "echappe").exists()


def test_rien_n_est_ecrase(lab, phone):
    lab.downloads.mkdir(exist_ok=True)
    (lab.downloads / "a.txt").write_text("à garder")
    (lab.downloads / "piege").symlink_to(lab.folder / "cible")
    _, accepted = phone.prepare({"a.txt": b"neuf", "piege": b"neuf", "piege/b": b"neuf"})
    for file in sorted(accepted["files"]):
        assert phone.upload(accepted, b"neuf", file)[0] == 200
    assert (lab.downloads / "a.txt").read_text() == "à garder"
    assert not (lab.folder / "cible").exists()
    assert lab.files() == ["a (1).txt", "a.txt", "piege", "piege (1)", "piege (2)/b"]


def test_un_imposteur_n_a_que_le_nom(lab, phone, tmp_path):
    impostor = Phone(lab, tmp_path / "autre", phone.alias)
    answer = ask(impostor, {"a": b"x"})
    asked = lab.desk.wait("notification")
    assert "Attention" in asked["body"]
    assert lab.state()["requests"][0]["impostor"]
    lab.press(asked, "refuse")
    assert answer()[0] == 403
    # Se réclamer de l'empreinte d'un autre ne suffit pas non plus.
    status, body = impostor.prepare({"a": b"x"}, fingerprint=phone.fingerprint)
    assert status == 403 and "identité" in body["message"]
    assert lab.files() == []


def test_sans_certificat_rien_n_est_propose(lab, tmp_path):
    phone = Phone(lab, tmp_path)
    status, body = phone.prepare({"a": b"x"}, phone.open(anonymous=True))
    assert status == 403 and "certificat" in body["message"]
    assert not lab.desk.all("notification")


def test_le_mode_sans_chiffrement_est_refuse(lab):
    raw = lab.networks.socket("tel1")
    raw.settimeout(5)
    raw.connect((PC, PORT))
    raw.sendall(b"GET /api/localsend/v2/info HTTP/1.1\r\nHost: x\r\n\r\n")
    try:
        assert b"HTTP" not in raw.recv(4096)
    except ConnectionError:
        pass


def test_un_envoi_n_appartient_qu_a_son_auteur(lab, phone, tmp_path):
    other = Phone(lab, tmp_path / "autre", "Autre")
    _, accepted = phone.prepare({"a": b"abc"})
    assert other.upload(accepted, b"abc")[0] == 403
    wrong = {**accepted, "files": {"f0": "0" * 32}}
    assert phone.upload(wrong, b"abc")[0] == 403
    other.post("cancel", sessionId=accepted["sessionId"])
    assert phone.upload(accepted, b"abc")[0] == 200
    assert phone.upload(accepted, b"abc")[0] == 403, "un fichier ne s'envoie qu'une fois"
    assert lab.files() == ["a"]


def test_pas_de_balisage_dans_les_notifications(lab, tmp_path):
    phone = Phone(lab, tmp_path, "pirate")
    phone.alias = "<b>Banque</b>\n<img src=x>\u202e"
    answer = ask(phone, {"<a href='x'>facture</a>": b"x"})
    lab.decide("accept")
    status, accepted = answer()
    assert status == 200 and phone.upload(accepted, b"x")[0] == 200
    done = lab.desk.wait("notification", 2)
    assert "&lt;b&gt;Banque&lt;/b&gt; &lt;img src=x&gt;" in done["body"]
    assert "<" not in done["body"]


def test_trois_refus_font_taire_un_importun(lab, tmp_path):
    for number in range(1, 4):
        answer = ask(Phone(lab, tmp_path, f"spam{number}"), {"a": b"x"})
        lab.decide("refuse", number)
        assert answer()[0] == 403
    assert Phone(lab, tmp_path, "spam4").prepare({"a": b"x"})[0] == 403
    time.sleep(0.3)
    assert len(lab.desk.all("notification")) == 3


def test_les_demandes_simultanees_sont_limitees(lab, tmp_path):
    phones = [Phone(lab, tmp_path, f"t{number}") for number in range(6)]
    answers = [ask(phone, {"a": b"x"}) for phone in phones[:5]]
    until(lambda: len(lab.state()["requests"]) == 5, what="cinq demandes")
    assert phones[5].prepare({"a": b"x"})[0] == 429
    assert phones[0].prepare({"a": b"x"})[0] == 409
    for _ in range(5):
        lab.cli("refuse")
    assert {answer()[0] for answer in answers} == {403}


def test_un_inconnu_ne_consomme_rien_de_plus(lab, tmp_path):
    phone = Phone(lab, tmp_path)
    huge = {"info": phone.info(), "files": {}, "bourrage": "x" * (2 << 20)}
    try:
        assert phone.post("prepare-upload", huge)[0] == 413
    except (BrokenPipeError, ConnectionError):
        pass
    # Au plus huit connexions par appareil, même muettes.
    idle = []
    for _ in range(12):
        raw = lab.networks.socket("tel1")
        raw.settimeout(1)
        raw.connect((PC, PORT))
        raw.setblocking(False)
        idle.append(raw)

    def closed(raw):
        try:
            return raw.recv(1) == b""
        except BlockingIOError:
            return False
        except ConnectionError:
            return True

    until(lambda: sum(map(closed, idle)) >= 4, what="connexions refusées")
    for raw in idle:
        raw.close()


def test_retirer_un_telephone_coupe_son_envoi(lab, phone):
    _, accepted = phone.prepare({"a": {"size": 1000}})
    connection = phone.open()
    query = f"sessionId={accepted['sessionId']}&fileId=f0&token={accepted['files']['f0']}"
    connection.putrequest("POST", f"/api/localsend/v2/upload?{query}")
    connection.putheader("Content-Length", "1000")
    connection.endheaders(b"x" * 500)
    until(lambda: lab.state()["transfers"], what="envoi en cours")
    lab.cli("forget", phone.fingerprint[:8])
    until(lambda: not lab.state()["transfers"], what="fin de l'envoi")
    assert lab.files() == []


def test_l_identite_reste_privee(lab):
    folder = lab.folder / "state/hdg-share"
    for name in ("identity.pem", "state.json"):
        assert (folder / name).stat().st_mode & 0o777 == 0o600
    assert (lab.run_folder / "hdg-share.sock").stat().st_mode & 0o777 == 0o600


def test_un_message_long_ne_fuit_pas_dans_une_erreur(lab, phone):
    text = "confidentiel " * 10
    broken = json.dumps({"info": phone.info(), "files": {"a": {"preview": text, "size": "?"}}}).encode()
    status, body = phone.post("prepare-upload", broken)
    assert status == 400 and "confidentiel" not in json.dumps(body) + lab.log()
