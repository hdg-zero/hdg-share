"""Le diagnostic nomme la cause et donne la commande qui corrige."""

import json
import subprocess

import pytest
from lab import CAFE, until


def checks(lab, *arguments):
    result = lab.cli("--json", "doctor", *arguments, check=False)
    found = {check["name"]: check for check in json.loads(result.stdout)}
    failed = any(check["verdict"] == "error" for check in found.values())
    assert (result.returncode != 0) == failed
    return found


@pytest.fixture
def tools(bare):
    """Commandes simulées, placées avant celles du système."""
    folder = bare.folder / "bin"
    folder.mkdir()
    bare.env["PATH"] = f"{folder}:{bare.env['PATH']}"

    def add(name, script):
        (folder / name).write_text(f"#!/bin/sh\n{script}\n")
        (folder / name).chmod(0o755)

    return add


def test_tout_va_bien(lab):
    found = checks(lab)
    assert found["Service"]["verdict"] == found["Port 53317"]["verdict"] == "ok"
    assert "Maison" in found["Réseau"]["detail"]
    for name in ("Notifications", "Presse-papiers", "Liens", "Dossier"):
        assert found[name]["verdict"] == "ok", found[name]


def test_service_arrete(bare):
    found = checks(bare)
    assert found["Service"]["verdict"] == "error"
    assert found["Service"]["fix"] == "systemctl --user enable --now hdg-share-agent.service"


def test_pause_et_reseau_a_choisir(bare):
    bare.start_agent(allow=False)
    until(lambda: bare.network("Maison").get("connected"), what="réseau")
    assert checks(bare)["Réseau"]["fix"] == "hdg-share network allow 'u-maison'"
    bare.cli("pause")
    assert checks(bare)["Service"]["fix"] == "hdg-share resume"


def test_mullvad_bloque_le_reseau_local(bare, tools):
    tools("mullvad", 'case "$1" in lan) echo "Local network sharing setting: block";; *) echo Connected;; esac')
    found = checks(bare)["Mullvad"]
    assert found["verdict"] == "error" and found["fix"] == "mullvad lan set allow"
    tools("mullvad", 'case "$1" in lan) echo "Local network sharing setting: allow";; *) echo Connected;; esac')
    assert checks(bare)["Mullvad"]["verdict"] == "ok"


def test_pare_feu_firewalld(bare, tools):
    tools("systemctl", '[ "$2" = firewalld.service ] || [ "$1$2" = is-activefirewalld.service ]')
    tools("firewall-cmd", 'case "$*" in *query*) exit 1;; *) echo home;; esac')
    found = checks(bare)["Pare-feu"]
    assert found["verdict"] == "error" and "--zone=home --add-port=53317/tcp" in found["fix"]


def test_wifi_qui_isole_les_appareils(lab):
    """Le routeur jette ce que les appareils s'envoient entre eux : l'ordinateur ne voit pas le téléphone."""
    networks = lab.networks
    ports = ("pc-br1", "tel1-br1")
    isolate = lambda state: [
        subprocess.run(["bridge", "-n", networks.name("lan"), "link", "set", "dev", port, "isolated", state], check=True)
        for port in ports
    ]
    # L'adresse d'un téléphone déjà vu resterait connue un moment.
    networks.ip("pc", "neigh", "flush", "all")
    isolate("on")
    try:
        found = checks(lab, "--phone", "10.77.1.11")["Téléphone"]
        assert found["verdict"] == "error" and "isolation" in found["detail"], found
    finally:
        isolate("off")
    # Le réseau laisse passer, mais LocalSend est fermé.
    found = checks(lab, "--phone", "10.77.1.11")["Téléphone"]
    assert found["verdict"] == "warning" and "ouvrez-le" in found["detail"], found
    listener = networks.socket("tel1")
    listener.bind(("", 53317))
    listener.listen()
    assert checks(lab, "--phone", "10.77.1.11")["Téléphone"]["verdict"] == "ok"


def test_wifi_ouvert(bare):
    bare.connect({**CAFE, "open": True})
    bare.start_agent(allow=False)
    until(lambda: bare.network("Café").get("open"), what="Wi-Fi ouvert")
    assert "mot de passe" in checks(bare)["Réseau"]["detail"]
