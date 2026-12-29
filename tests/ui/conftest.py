"""Fenêtre réelle, dans un compositeur sans écran, devant le vrai service."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "e2e"))

from lab import PROGRAM, ROOT, Lab, Networks, Receiver, as_user, until  # noqa: E402

CAPTURES = Path(os.environ.get("CAPTURES", ROOT / "target/captures"))
MOUSE = ROOT / "target/e2e/souris"
ERRORS = re.compile(r"ERROR|TypeError|ReferenceError|Unable to assign|Binding loop|Cannot|is not a type")


def build_mouse():
    source = ROOT / "tests/ui/souris.c"
    if MOUSE.exists() and MOUSE.stat().st_mtime >= source.stat().st_mtime:
        return
    protocol = "/usr/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml"
    header = MOUSE.parent / "wlr-virtual-pointer-unstable-v1-client-protocol.h"
    code = MOUSE.parent / "wlr-virtual-pointer.c"
    MOUSE.parent.mkdir(parents=True, exist_ok=True)
    subprocess.check_call(["wayland-scanner", "client-header", protocol, header])
    subprocess.check_call(["wayland-scanner", "private-code", protocol, code])
    flags = subprocess.check_output(["pkg-config", "--cflags", "--libs", "wayland-client"], text=True).split()
    subprocess.check_call(["cc", "-std=gnu11", "-Wall", "-O1", "-o", MOUSE, source, code, f"-I{MOUSE.parent}", *flags])


class Desk:
    """Bureau sans écran : sway, la fenêtre, un clavier et une souris."""

    def __init__(self, lab, size=(860, 640)):
        self.lab = lab
        self.size = size
        run = lab.run_folder
        config = lab.folder / "sway.conf"
        config.write_text(
            "output HEADLESS-1 resolution 1800x1480 scale 2\ndefault_border none\nfocus_follows_mouse no\n"
            f'for_window [app_id="hdg-share"] floating enable, resize set {size[0]} {size[1]}, move position 0 0\n'
        )
        # Le paquet donne à sway une capacité que les conteneurs refusent ; une copie ne l'a pas.
        sway = shutil.copy(shutil.which("sway"), lab.folder / "sway")
        lab.env |= {
            "WLR_BACKENDS": "headless",
            "WLR_RENDERER": "pixman",
            "WLR_LIBINPUT_NO_DEVICES": "1",
            "LIBGL_ALWAYS_SOFTWARE": "1",
            "HDG_SHARE_UI": str(ROOT / "ui"),
            "QT_QPA_PLATFORM": "wayland",
            "TZ": "UTC",
        }
        lab.start("sway", [str(sway), "-c", str(config)])
        displays = lambda: [path for path in run.glob("wayland-*") if path.suffix != ".lock"]
        lab.env["WAYLAND_DISPLAY"] = until(displays, what="compositeur")[0].name
        lab.env["SWAYSOCK"] = str(until(lambda: list(run.glob("sway-ipc*")), what="commandes de sway")[0])
        # Clavier et souris restent branchés : leur départ retirerait le focus à la fenêtre.
        lab.start("clavier", ["wtype", "-s", "600000"])
        self.pointer = subprocess.Popen(
            as_user([str(MOUSE), "900", "740"]), env=lab.env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        assert self.pointer.stdout.readline() == "prête\n"
        self.log = lab.folder / "fenetre.log"
        self.window = None

    def tool(self, *command):
        return subprocess.run(
            self.lab.networks.inside("pc", as_user(list(command))),
            env=self.lab.env, check=True, capture_output=True, text=True,
        ).stdout

    def shown(self):
        return '"app_id": "hdg-share"' in self.tool("swaymsg", "-t", "get_tree")

    def open(self, *files):
        self.window = self.lab.start("fenetre", [PROGRAM, "ui", *files])
        # Une erreur de chargement se dit tout de suite.
        until(lambda: self.shown() or "Failed to load" in self.log.read_text(), within=30, what="fenêtre")
        self.check()
        time.sleep(1)

    def keys(self, *keys):
        """Touches, au format de wtype. « ^ » combine Ctrl, « + » Maj."""
        arguments = ["-s", "150"]
        for key in keys:
            modifier = {"^": "ctrl", "+": "shift"}.get(key[0]) if len(key) > 1 else None
            name = key[1:] if modifier else key
            arguments += (["-M", modifier] if modifier else []) + ["-k", name]
            arguments += (["-m", modifier] if modifier else []) + ["-s", "90"]
        self.tool("wtype", *arguments)

    def click(self, x, y):
        for order in (f"{x} {y}", "+", "-"):
            self.pointer.stdin.write(order + "\n")
            self.pointer.stdin.flush()
            time.sleep(0.06)

    def capture(self, name):
        time.sleep(0.5)
        CAPTURES.mkdir(parents=True, exist_ok=True)
        width, height = self.size
        picture = self.lab.folder / "capture.png"
        self.tool("grim", "-g", f"0,0 {width}x{height}", str(picture))
        shutil.copy(picture, CAPTURES / f"{name}.png")

    def close(self):
        self.pointer.kill()
        self.pointer.wait()

    def check(self):
        lines = self.log.read_text().splitlines()
        errors = "\n".join(line for line in lines if ERRORS.search(line))
        assert not errors, errors


@pytest.fixture(scope="session")
def networks():
    missing = [name for name in ("sway", "grim", "wtype", "quickshell") if not shutil.which(name)]
    assert not missing, f"programmes absents : {missing}"
    build_mouse()
    networks = Networks()
    yield networks
    networks.close()


@pytest.fixture
def lab(networks):
    folder = Path(tempfile.mkdtemp(prefix="hdg-fenetre-"))
    (folder / "config").mkdir()
    (folder / "config/hdg-share").mkdir()
    (folder / "config/hdg-share/config.toml").write_text('name = "Bureau"\n')
    lab = Lab(folder, networks, None)
    yield lab
    lab.close()
    shutil.rmtree(folder, ignore_errors=True)


@pytest.fixture
def desk(lab, request):
    desk = Desk(lab, getattr(request, "param", (860, 640)))
    yield desk
    desk.close()
    if desk.log.exists():
        desk.check()


@pytest.fixture
def scene(desk, lab, tmp_path):
    """Un téléphone approuvé, quelques fichiers reçus, un second réseau connu."""
    lab.start_agent()
    phone = Receiver(lab, tmp_path, "Pixel 9")
    phone.approve()
    lab.cli("files", "--clear")
    for name, size in {"Plan du jardin.pdf": 480_000, "IMG_20261228_141503.jpg": 3_400_000, "notes.txt": 900}.items():
        _, accepted = phone.prepare({name: {"size": size}})
        assert phone.upload(accepted, b"x" * size)[0] == 200
    lab.phone = phone
    lab.desk.events.clear()
    return lab
