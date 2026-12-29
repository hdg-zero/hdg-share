"""La fenêtre au clavier et à la souris, large et étroite, et ce qu'il en reste une fois fermée."""

import os
import signal
import subprocess
import threading
import time

import pytest
from lab import CAFE, HOME, PROGRAM, Phone, Receiver, until


def ask(lab, folder, name="iPhone"):
    """Un téléphone inconnu propose un fichier."""
    phone = Phone(lab, folder / name, name)
    answers = []
    files = {"Billet de train.pdf": {"size": 182_000}, "IMG_0042.heic": {"size": 2_100_000}}
    thread = threading.Thread(target=lambda: answers.append(phone.prepare(files)))
    thread.start()
    until(lambda: lab.state()["requests"], what="demande")

    def answer():
        thread.join(15)
        return answers[0][0]

    return answer


def test_clavier(desk, scene, tmp_path):
    desk.open()
    desk.capture("reception")
    # Première ligne : le fichier s'ouvre, puis son dossier.
    desk.keys("Down", "Return")
    assert scene.desk.wait("ouverture")["command"][1].endswith("notes.txt")
    desk.keys("+Return")
    assert scene.desk.wait("dossier")["uris"][0].endswith("notes.txt")
    desk.keys("p")
    until(lambda: scene.state()["paused"], what="pause")
    desk.capture("pause")
    desk.keys("p")
    until(lambda: scene.state()["receiving"], what="reprise")
    desk.keys("Escape")
    assert desk.window.wait(5) == 0


def test_repondre_a_une_demande(desk, scene, tmp_path):
    desk.open()
    answer = ask(scene, tmp_path)
    desk.capture("demande")
    desk.keys("Down", "Down", "Return")
    assert answer() == 200
    assert len(scene.state()["devices"]) == 2, "second bouton : approuver"


def test_appareils_et_reseaux(desk, scene):
    desk.open()
    desk.keys("3")
    desk.capture("appareils")
    desk.keys("Down", "Delete")
    desk.capture("retirer")
    assert scene.state()["devices"], "la première pression demande confirmation"
    desk.keys("Delete")
    until(lambda: not scene.state()["devices"], what="appareil retiré")
    scene.connect(HOME, {**CAFE, "open": True})
    until(lambda: scene.network("Café").get("connected"), what="second réseau")
    desk.keys("4")
    desk.keys("Down", "Return")
    desk.capture("reseaux")
    assert scene.network("Café")["allowed"] is None, "un Wi-Fi ouvert demande confirmation"
    desk.keys("Return")
    until(lambda: scene.network("Café")["listening"], what="réseau autorisé")
    desk.keys("Return")
    until(lambda: not scene.network("Café")["listening"], what="réseau fermé")


def test_diagnostic(desk, scene):
    desk.open()
    desk.keys("5")
    until(lambda: not subprocess.run(["pgrep", "-f", f"{PROGRAM} --json doctor"], capture_output=True).stdout, 15)
    desk.capture("diagnostic")


@pytest.mark.parametrize("desk", [(360, 640)], indirect=True)
def test_fenetre_etroite(desk, scene, tmp_path):
    desk.open()
    desk.capture("etroit-reception")
    answer = ask(scene, tmp_path)
    desk.capture("etroit-demande")
    scene.cli("refuse")
    assert answer() == 403
    desk.keys("3")
    desk.capture("etroit-appareils")
    desk.keys("4")
    desk.capture("etroit-reseaux")
    desk.keys("5")
    until(lambda: not subprocess.run(["pgrep", "-f", f"{PROGRAM} --json doctor"], capture_output=True).stdout, 15)
    desk.capture("etroit-diagnostic")


def test_souris(desk, scene):
    desk.open()
    desk.click(80, 164)
    desk.capture("souris")
    desk.click(80, 204)
    # L'interrupteur du réseau « Maison », au bout de sa ligne.
    desk.click(805, 126)
    until(lambda: scene.network("Maison")["allowed"] is False, what="réseau refusé à la souris")
    desk.click(80, 84)
    desk.capture("ne-recoit-pas")


def test_un_envoi_se_suit_et_s_interrompt(desk, scene):
    desk.open()
    size = 50_000_000
    _, accepted = scene.phone.prepare({"Vidéo de vacances.mp4": {"size": size}})
    connection = scene.phone.open()
    query = f"sessionId={accepted['sessionId']}&fileId=f0&token={accepted['files']['f0']}"
    connection.putrequest("POST", f"/api/localsend/v2/upload?{query}")
    connection.putheader("Content-Length", str(size))
    connection.endheaders(b"x" * 31_000_000)
    until(lambda: scene.state()["transfers"][0]["done"] > 30_000_000, what="envoi en cours")
    desk.capture("envoi")
    desk.keys("Down", "Return")
    until(lambda: not scene.state()["transfers"], what="envoi interrompu")
    assert len(scene.files()) == 3


@pytest.fixture
def sources(lab):
    folder = lab.folder / "Images"
    folder.mkdir()
    for name in ("Plan d'accès n° 3 & 4.pdf", "IMG_20261227_101512.jpg", "Facture 100 %.pdf"):
        (folder / name).write_bytes(b"x" * 2_400_000)
    return folder


def test_envoyer(desk, scene, sources):
    """Des fichiers donnés en ligne de commande, puis le presse-papiers, au clavier."""
    paths = [str(path) for path in sorted(sources.iterdir())]
    desk.open(*paths[:2])
    # La fenêtre est déjà ouverte : le dernier fichier la rejoint.
    scene.cli("ui", paths[2])
    scene.phone.show()
    go = threading.Event()
    accept = scene.phone.accept
    scene.phone.accept = lambda offer: go.wait(20) and accept(offer)
    time.sleep(1)
    desk.capture("envoyer")
    # Le choix fait, Entrée envoie au premier appareil.
    desk.keys("Return")
    until(lambda: scene.phone.offers, what="demande")
    desk.capture("envoyer-attente")
    go.set()
    until(lambda: scene.state()["sent"], what="bilan")
    assert sorted(scene.phone.names()) == sorted(path.rsplit("/", 1)[1] for path in paths)
    scene.start("copie", ["wl-copy", "--foreground", "à lire"])
    scene.phone.accept = lambda offer: (204, None)
    desk.keys("1", "v")
    desk.capture("envoyer-texte")
    desk.keys("Return")
    until(lambda: len(scene.state()["sent"]) == 2, what="texte envoyé")
    assert scene.phone.offers[-1]["files"]["0"]["preview"] == "à lire"
    scene.phone.accept = lambda offer: (403, None)
    desk.keys("v", "Return")
    until(lambda: len(scene.state()["sent"]) == 3, what="refus")
    desk.capture("envoyer-bilan")


@pytest.mark.parametrize("desk", [(360, 640)], indirect=True)
def test_envoyer_a_un_inconnu_fenetre_etroite(desk, scene, sources, tmp_path):
    double = Receiver(scene, tmp_path / "double", "Pixel 9", "tel2")
    scene.phone.show()
    double.show()
    desk.open(str(sources / "IMG_20261227_101512.jpg"))
    desk.capture("etroit-envoyer")
    # L'approuvé vient en premier, l'inconnu ensuite.
    desk.keys("Down", "Return")
    desk.capture("etroit-envoyer-confirmer")
    assert double.offers == [], "un appareil jamais approuvé demande confirmation"
    desk.keys("Return")
    until(lambda: double.offers, what="envoi confirmé")
    assert scene.phone.offers == []


def test_choisir_des_fichiers(desk, scene):
    """Le sélecteur est celui du bureau, demandé au portail, et non celui que Qt dessine à défaut."""
    chosen = [scene.folder / "été & co.txt", scene.folder / "b.txt"]
    for path in chosen:
        path.write_text("bonjour")
    phone = Receiver(scene, scene.folder / "choix", "Tablette", "tel2")
    scene.desk.order("choix", [path.as_uri() for path in chosen])
    desk.open()
    desk.keys("f")
    asked = scene.desk.wait("sélecteur")
    assert asked["multiple"] and not asked["directory"]
    until(lambda: any(d["name"] == "Tablette" for d in scene.state()["nearby"]), what="tablette visible")
    time.sleep(0.5)
    desk.capture("choisir")


def test_fenetre_unique_qui_ne_laisse_rien(desk, scene):
    desk.open()
    scene.cli("ui")
    until(desk.shown)
    windows = lambda: subprocess.run(["pgrep", "-c", "-x", "quickshell"], capture_output=True, text=True).stdout.strip()
    assert windows() == "1"
    scene.cli("ui", "--toggle")
    assert desk.window.wait(5) == 0
    assert windows() == "0"
    os.kill(scene.pid(), 0)


def test_service_arrete(desk, scene):
    desk.open()
    scene.stop("agent", signal.SIGKILL)
    until(lambda: "agent" not in scene.processes)
    desk.capture("arrete")
    scene.start_agent(allow=False)
    # La fenêtre se rebranche seule, dans la seconde.
    time.sleep(2)
    desk.keys("p")
    until(lambda: scene.state()["paused"], what="fenêtre rebranchée")


def test_premiere_fois(desk, lab):
    lab.start_agent()
    desk.open()
    desk.capture("premiere-fois")
