"""Mesure le coût du service : python3 tests/e2e/mesures.py [secondes de repos]

Mémoire : /proc/PID/smaps_rollup. Réveils : changements de contexte de tous ses fils, comptés par le noyau. Temps de
calcul : /proc/PID/schedstat, en nanosecondes. À lancer avec le programme optimisé (HDG_SHARE=target/release/hdg-share).
"""

import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from lab import PHONE, Lab, Networks, Receiver, memory, until


def activity(pid):
    """Réveils et temps de calcul depuis le lancement."""
    switches = nanoseconds = 0
    for task in Path(f"/proc/{pid}/task").iterdir():
        for row in (task / "status").read_text().splitlines():
            if row.startswith("voluntary_ctxt_switches"):
                switches += int(row.split()[1])
        nanoseconds += int((task / "schedstat").read_text().split()[0])
    return switches, nanoseconds


def rest(title, pid, seconds):
    before = activity(pid)
    time.sleep(seconds)
    after = activity(pid)
    rss, pss = memory(pid)
    threads = len(os.listdir(f"/proc/{pid}/task"))
    private = sum(
        int(row.split()[1])
        for row in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines()
        if row.startswith("Private_")
    )
    print(
        f"{title:<34} {rss / 1024:5.1f} Mio résidents, {private / 1024:5.1f} Mio propres, "
        f"{after[0] - before[0]} réveils et {(after[1] - before[1]) / 1e6:.2f} ms de calcul en {seconds} s, "
        f"{threads} fil(s)", flush=True,
    )


def main():
    seconds = int(sys.argv[1]) if len(sys.argv) > 1 else 20
    networks = Networks()
    folder = Path(tempfile.mkdtemp(prefix="hdg-mesure-"))
    lab = Lab(folder, networks, None)
    try:
        lab.start_agent()
        # Les annonces du démarrage durent 2,6 s.
        time.sleep(4)
        rest("hdg-share au repos", lab.pid(), seconds)
        phone = Receiver(lab, folder / "tel")
        phone.approve()
        size = 1 << 30
        _, accepted = phone.prepare({"gros": {"size": size}})
        connection = phone.open()
        query = f"sessionId={accepted['sessionId']}&fileId=f0&token={accepted['files']['f0']}"
        connection.putrequest("POST", f"/api/localsend/v2/upload?{query}")
        connection.putheader("Content-Length", str(size))
        connection.endheaders()
        block, peak, start = os.urandom(1 << 20), 0, time.monotonic()
        for index in range(1 << 10):
            connection.send(block)
            if index % 32 == 0:
                peak = max(peak, memory(lab.pid())[0])
        assert connection.getresponse().status == 200
        speed = size / (time.monotonic() - start) / 1e6
        print(f"{'hdg-share pendant 1 Gio':<34} {peak / 1024:5.1f} Mio résidents au plus, {speed:.0f} Mo/s")
        connection.close()
        time.sleep(4)
        rest("hdg-share après 1 Gio", lab.pid(), seconds)
        # Le même poids dans l'autre sens.
        big = folder / "gros"
        with open(big, "wb") as file:
            for _ in range(1 << 10):
                file.write(block)

        def store(handler, _query, length):
            while length:
                length -= len(handler.rfile.read(min(length, 1 << 20)))
            return 200

        phone.store = store
        phone.show()
        sending, peak, start = lab.outgoing(big), 0, time.monotonic()
        while sending.poll() is None:
            peak = max(peak, memory(lab.pid())[0])
            time.sleep(0.02)
        assert sending.returncode == 0, sending.stderr.read()
        speed = size / (time.monotonic() - start) / 1e6
        print(f"{'hdg-share en envoyant 1 Gio':<34} {peak / 1024:5.1f} Mio résidents au plus, {speed:.0f} Mo/s")
        time.sleep(4)
        rest("hdg-share après cet envoi", lab.pid(), seconds)
        # Le client de LocalSend, qui exige un terminal, sert de point de comparaison.
        env = {**lab.env, "XDG_CONFIG_HOME": str(folder / "config-reference"), "LOCALSEND_ALIAS": "reference"}
        command = networks.inside("tel2", ["script", "-qec", PHONE, "/dev/null"])
        terminal = subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL)
        children = lambda: subprocess.run(
            ["pgrep", "-f", "-x", PHONE], capture_output=True, text=True, check=False
        ).stdout.split()
        until(children, what="client de référence")
        time.sleep(4)
        rest("localsend-cli au repos", int(children()[0]), seconds)
        terminal.kill()
    finally:
        lab.close()
        networks.close()


main()
