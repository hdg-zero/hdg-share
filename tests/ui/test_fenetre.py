"""La fenêtre au clavier et à la souris, large et étroite, et ce qu'il en reste une fois fermée."""

import os
import signal
import subprocess
import threading
import time

import pytest
from lab import CAFE, HOME, PROGRAM, Phone, until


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
    desk.keys("2")
    desk.capture("appareils")
    desk.keys("Down", "Delete")
    desk.capture("retirer")
    assert scene.state()["devices"], "la première pression demande confirmation"
    desk.keys("Delete")
    until(lambda: not scene.state()["devices"], what="appareil retiré")
    scene.connect(HOME, {**CAFE, "open": True})
    until(lambda: scene.network("Café").get("connected"), what="second réseau")
    desk.keys("3")
    desk.keys("Down", "Return")
    desk.capture("reseaux")
    assert scene.network("Café")["allowed"] is None, "un Wi-Fi ouvert demande confirmation"
    desk.keys("Return")
    until(lambda: scene.network("Café")["listening"], what="réseau autorisé")
    desk.keys("Return")
    until(lambda: not scene.network("Café")["listening"], what="réseau fermé")


def test_diagnostic(desk, scene):
    desk.open()
    desk.keys("4")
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
    desk.keys("2")
    desk.capture("etroit-appareils")
    desk.keys("3")
    desk.capture("etroit-reseaux")
    desk.keys("4")
    until(lambda: not subprocess.run(["pgrep", "-f", f"{PROGRAM} --json doctor"], capture_output=True).stdout, 15)
    desk.capture("etroit-diagnostic")


def test_souris(desk, scene):
    desk.open()
    desk.click(80, 124)
    desk.capture("souris")
    desk.click(80, 164)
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
