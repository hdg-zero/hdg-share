<div align="center">

<img src="data/hdg-share.svg" alt="Icône de hdg-share" width="96">

# hdg-share

**Ce que votre téléphone envoie avec [LocalSend](https://localsend.org) arrive sur votre bureau : les fichiers dans Téléchargements, les textes et les liens dans le presse-papiers. Pour Arch Linux et Hyprland.**

[![CI](https://github.com/hdg-zero/hdg-share/actions/workflows/ci.yml/badge.svg)](https://github.com/hdg-zero/hdg-share/actions/workflows/ci.yml)
[![Arch Linux](https://img.shields.io/badge/Arch_Linux-testé-8297a6?style=flat-square&logo=archlinux&logoColor=white)](https://archlinux.org)
[![Rust](https://img.shields.io/badge/Rust-1.95%2B-8297a6?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Licence MIT](https://img.shields.io/badge/licence-MIT-8297a6?style=flat-square)](LICENSE)

<img src="docs/img/demande.webp" width="100%" alt="Un téléphone inconnu demande à envoyer deux fichiers : accepter, approuver ou refuser">

<img src="docs/img/envoi.webp" width="49%" alt="Envoi en cours et derniers fichiers reçus"> <img src="docs/img/reseaux.webp" width="49%" alt="Réseaux sur lesquels recevoir">

**[Documentation interactive](https://hdg-zero.github.io/hdg-share/)** · [Utilisation](docs/utilisation.md) · [Architecture](docs/architecture.md) · [Limites](docs/limites.md) · [Contribuer](CONTRIBUTING.md)

</div>

## Ce que fait hdg-share

- **Fichiers** : dans Téléchargements, avec une notification qui propose de les ouvrir ou d'ouvrir leur dossier.
- **Textes et liens** : dans le presse-papiers. Un lien se propose à l'ouverture.
- **Téléphones** : approuvés une fois depuis une notification, puis reçus sans confirmation.
- **Réseaux** : rien n'écoute ailleurs que sur les réseaux que vous avez choisis.
- **Ligne de commande** complète, avec une sortie JSON.
- **Diagnostic** : `hdg-share doctor` dit ce qui empêche de recevoir et donne la commande qui corrige.

Sur le téléphone, l'application LocalSend officielle suffit, sur Android comme sur iPhone.

Trois règles guident le reste :

1. **Rien n'entre sans accord.** Un téléphone est reconnu par son certificat, jamais par son nom. Le mode sans chiffrement n'existe pas.
2. **Rien ne s'ouvre seul, rien n'est écrasé.** Un envoi interrompu ne laisse aucun fichier incomplet.
3. **Au repos, rien ne tourne.** Le service attend sans jamais réveiller le processeur.

## Installer

```sh
curl -LO https://github.com/hdg-zero/hdg-share/releases/latest/download/hdg-share-x86_64.pkg.tar.zst
sudo pacman -U hdg-share-x86_64.pkg.tar.zst
systemctl --user enable --now hdg-share-agent.service
hdg-share network allow           # recevoir sur le réseau actuel
```

Le service n'est pas activé d'office. Il démarre et s'arrête avec la session graphique.

<details>
<summary>Vérifier l'origine du paquet, ou le compiler</summary>

Chaque fichier publié a une attestation qui le relie au commit et au flux qui l'ont produit :

```sh
gh attestation verify hdg-share-x86_64.pkg.tar.zst --repo hdg-zero/hdg-share
```

Pour compiler le paquet : `makepkg -si` dans le dossier `packaging`.

</details>

## Démarrer

```sh
hdg-share                    # état : réseaux, demandes, envois en cours
hdg-share ui                 # fenêtre
hdg-share ui --toggle        # l'ouvre ou la ferme, pour un raccourci clavier
hdg-share approve            # approuve le téléphone qui attend une réponse
hdg-share open               # ouvre le dernier fichier reçu
hdg-share pause              # plus rien n'est reçu, jusqu'à « resume »
hdg-share doctor             # pourquoi le téléphone ne voit-il pas l'ordinateur ?
```

| Touche | Action | Touche | Action |
|:---:|:---|:---:|:---|
| <kbd>↑</kbd> <kbd>↓</kbd> | Changer de ligne | <kbd>⏎</kbd> | Ouvrir, répondre, activer |
| <kbd>1</kbd> à <kbd>4</kbd> | Changer de vue | <kbd>Maj</kbd> <kbd>⏎</kbd> | Ouvrir le dossier du fichier |
| <kbd>P</kbd> | Suspendre ou reprendre | <kbd>Suppr</kbd> | Retirer un téléphone |
| <kbd>O</kbd> | Ouvrir le dossier de réception | <kbd>Échap</kbd> | Fermer |

## Fonctionnement

```mermaid
flowchart LR
  T[Téléphone<br>LocalSend] -- "TLS, sur un réseau choisi" --> A[hdg-share agent]
  A --> D[(Téléchargements)] & P[Presse-papiers] & N[Notifications]
  F[Fenêtre] & C[hdg-share] <-- "socket de la session" --> A
```

| | hdg-share | localsend-cli |
| --- | --- | --- |
| Mémoire au repos (dont propre au programme) | **5,8 Mio** (4,1) | 10,8 Mio (8,3) |
| Réveils en 15 s de repos | **0** | 242 |
| Mémoire au plus pendant un fichier de 1 Gio | 7,8 Mio | non mesurée |

<sub>Programmes optimisés, sur la même machine virtuelle. La méthode, reproductible, est dans [docs/architecture.md](docs/architecture.md#mesures).</sub>

Les choix techniques et les schémas détaillés sont dans [docs/architecture.md](docs/architecture.md). Ce qui a été vérifié, et ce qui ne l'a pas encore été avec un vrai téléphone, est dans [docs/limites.md](docs/limites.md).

## Licence

[MIT](LICENSE). hdg-share n'est pas affilié à LocalSend, dont il parle le [protocole](https://github.com/localsend/protocol).
