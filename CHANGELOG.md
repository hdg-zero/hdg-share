# Changelog

Le format est basé sur [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/) et le projet suit le [versionnage sémantique](https://semver.org/lang/fr/).

## [Unreleased]

## [0.1.0] - 2026-12-28

### Ajouté
- Réception de ce qu'un téléphone envoie avec l'application LocalSend : fichiers et dossiers dans Téléchargements, textes et liens dans le presse-papiers.
- Notifications à boutons : accepter, approuver ou refuser un téléphone, ouvrir un fichier, son dossier ou un lien.
- Téléphones approuvés, reconnus par leur certificat.
- Choix des réseaux sur lesquels recevoir. Un Wi-Fi sans mot de passe n'est jamais proposé.
- Fenêtre `hdg-share ui`, entièrement au clavier ou à la souris, à partir de 360 pixels de large.
- Les mêmes réglages en ligne de commande, avec `--json`.
- `hdg-share doctor` : service, port, pare-feu, Mullvad, isolation du Wi-Fi, et la commande qui corrige.
- Service systemd utilisateur, lié à la session graphique et non activé d'office.
- Paquet Arch, pages de manuel et complétions bash, zsh et fish.

[Unreleased]: https://github.com/hdg-zero/hdg-share/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/hdg-zero/hdg-share/releases/tag/v0.1.0
