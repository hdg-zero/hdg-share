# Contribuer

## Mise en place

Sur Arch :

```sh
sudo pacman -S --needed gcc git rust
# Essais de bout en bout
sudo pacman -S --needed dbus dosfstools iproute2 openssl procps-ng python-dbus python-gobject python-pytest sway wl-clipboard
# Fenêtre
sudo pacman -S --needed grim pkgconf qt6-declarative qt6-wayland quickshell wayland wlr-protocols wtype
```

```sh
cargo run -- status
HDG_SHARE_UI=ui cargo run -- ui      # fenêtre ; se recharge à chaque sauvegarde du QML
cargo test                           # règles, sans réseau
cargo clippy --all-targets
scripts/qmllint.sh                   # contrôle statique du QML
```

## Essais

Les essais de bout en bout créent des réseaux et des montages : ils demandent root. **À lancer dans un conteneur privilégié ou une machine jetable, pas sur son poste.**

```sh
cargo build
scripts/localsend.sh                 # compile une fois le client qui joue le téléphone
export LOCALSEND=$PWD/target/localsend/localsend-cli
scripts/essais.sh                    # réception, envoi, sécurité, pannes, diagnostic : environ 3 minutes
scripts/essais.sh e2e -k veille      # une partie seulement
scripts/essais.sh ui                 # fenêtre, captures dans target/captures
```

| Fichier | Rôle |
| --- | --- |
| `tests/e2e/lab.py` | Deux réseaux locaux, l'ordinateur et ses téléphones, dans des espaces de noms du noyau |
| `tests/e2e/bureau.py` | Simule NetworkManager, le serveur de notifications, le portail et le gestionnaire de fichiers |
| `tests/e2e/test_*.py` | Réception, envoi, sécurité, robustesse, diagnostic |
| `tests/e2e/mesures.py` | Mémoire et réveils |
| `tests/ui/` | La fenêtre dans sway sans écran, avec un clavier et une souris virtuels |

Deux téléphones servent aux essais : le client en ligne de commande de LocalSend, à un commit épinglé dans `scripts/localsend.sh`, et un autre écrit à la main, `Phone` et `Receiver`, pour ce que le vrai refuse de faire.

## Règles

- `protocol` ne sait rien du bureau. `agent` ne connaît LocalSend qu'à travers lui.
- Une règle s'écrit en Rust, jamais dans le QML : la ligne de commande en profite et elle se teste sans écran.
- Tout texte venu du réseau passe par `text::clean` avant d'entrer dans l'état. Un texte reçu n'entre ni dans l'état, ni dans un message d'erreur.
- Au repos, aucune minuterie. `test_repos` échoue au premier réveil.
- `ui/theme/Theme.qml` et les composants communs suivent ceux de hdg-nm. `data/hdg-share.svg` sert au menu et au README ; `ui/components/Logo.qml` en reprend le dessin.
- Un défaut corrigé s'accompagne d'un essai qui l'aurait détecté.
- Interface, commentaires et documentation sont en français.
- Messages de commit au format [Conventional Commits](https://www.conventionalcommits.org/fr/) ; un changement visible par l'utilisateur est noté dans [CHANGELOG.md](CHANGELOG.md).
- Aucune donnée réelle dans les essais et les captures : ni nom, ni adresse, ni nom de réseau.

Les captures de `docs/img` viennent de `scripts/essais.sh ui`, converties avec `cwebp -q 88`.

## CI

| Flux | Déclenchement | Contenu |
|:---|:---|:---|
| `ci.yml` | PR et `main`, si le programme change | Format, clippy, tests, essais de bout en bout |
| `fenetre.yml` | PR et `main`, si la fenêtre change | qmllint, entrée de menu, unité systemd, essais de la fenêtre |
| `paquet.yml` | PR et `main`, si `packaging` ou `data` change | Construction et installation du paquet |
| `audit.yml` | PR qui change les dépendances, et chaque lundi | Vulnérabilités, licences et provenance |
| `pages.yml` | `main`, si `docs` change | Publication de la documentation |
| `release.yml` | étiquette `v*` | Paquet Arch, sommes de contrôle, attestations |

Un nouveau commit annule l'exécution précédente de la même branche. Seule `main` écrit dans le cache de compilation, partagé par les PR. Le client LocalSend n'est recompilé que si son commit change. Les essais tournent dans un conteneur Arch, avec les versions que les utilisateurs ont.

## Publier une version

1. Mettre à jour `version` dans `Cargo.toml` et `pkgver` dans `packaging/PKGBUILD`, puis dater la section du CHANGELOG. Le flux refuse une étiquette qui ne correspond pas aux trois.
2. Essayer le paquet : `packaging/build.sh dist` le construit et l'installe dans un conteneur Arch, à partir du dernier commit.
3. Fusionner, attendre que `paquet.yml` soit vert, puis étiqueter `main` : `git tag v0.1.0 && git push origin v0.1.0`.
