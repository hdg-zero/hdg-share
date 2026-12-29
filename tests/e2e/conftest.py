"""Un banc neuf pour chaque essai. Les réseaux et le compositeur, longs à créer, servent à tous."""

import os
import shutil
import subprocess
import tempfile
from pathlib import Path

import pytest
from lab import PHONE, USER, Lab, Networks, Phone, Receiver, as_user, until


@pytest.fixture(scope="session")
def networks():
    assert os.geteuid() == 0, "ces essais demandent root, dans un conteneur : scripts/essais.sh"
    needed = ("ip", "setpriv", "dbus-daemon", "sway", "wl-paste", "openssl", PHONE)
    missing = [name for name in needed if not shutil.which(name)]
    assert not missing, f"programmes absents : {missing}"
    networks = Networks()
    yield networks
    networks.close()


@pytest.fixture(scope="session")
def wayland():
    """Compositeur sans écran."""
    folder = Path(tempfile.mkdtemp(prefix="hdg-"))
    os.chown(folder, USER, USER)
    env = {
        "PATH": os.environ["PATH"], "HOME": str(folder), "XDG_RUNTIME_DIR": str(folder),
        "WLR_BACKENDS": "headless", "WLR_LIBINPUT_NO_DEVICES": "1", "WLR_RENDERER": "pixman",
    }
    config = folder / "config"
    config.write_text("xwayland disable\n")
    log = open(folder / "sway.log", "wb")
    process = subprocess.Popen(as_user(["sway", "-c", str(config)]), env=env, stdout=log, stderr=log)
    sockets = lambda: [path for path in folder.glob("wayland-*") if path.suffix != ".lock"]
    until(sockets, what="compositeur")
    yield sockets()[0]
    process.terminate()
    process.wait()
    shutil.rmtree(folder, ignore_errors=True)


@pytest.fixture
def bare(networks, wayland):
    """Session où hdg-share n'est pas encore lancé."""
    # pytest réserve ses dossiers à root.
    folder = Path(tempfile.mkdtemp(prefix="hdg-essai-"))
    lab = Lab(folder, networks, wayland)
    yield lab
    lab.close()
    shutil.rmtree(folder, ignore_errors=True)


@pytest.fixture
def lab(bare):
    """hdg-share reçoit sur le réseau « Maison », et ne connaît aucun téléphone."""
    bare.start_agent()
    return bare


@pytest.fixture
def phone(lab, tmp_path):
    """Téléphone écrit à la main, déjà approuvé."""
    phone = Phone(lab, tmp_path)
    phone.approve()
    lab.desk.events.clear()
    return phone


@pytest.fixture
def receiver(lab, tmp_path):
    """Téléphone approuvé et visible, qui accepte tout ce qu'on lui envoie."""
    receiver = Receiver(lab, tmp_path / "tel")
    receiver.approve()
    receiver.show()
    receiver.requests.clear()
    lab.desk.events.clear()
    return receiver
