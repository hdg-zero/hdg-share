# Changelog

Le format est basé sur [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/) et le projet suit le [versionnage sémantique](https://semver.org/lang/fr/).

## [Unreleased]

## [0.2.1] - 2026-12-29

### Corrigé
- Un téléphone reste introuvable quand le Wi-Fi ou son économie d'énergie retient les annonces, ou quand un pare-feu bloque sa réponse. Une recherche se présente maintenant aux adresses connues, puis à toutes celles des réseaux choisis, comme le fait LocalSend.
- Un téléphone toujours là, mais silencieux depuis 30 s, disparaissait de la liste.
- Choisir des fichiers ou un dossier ouvre le sélecteur du bureau, par le portail XDG, et non celui que Qt dessine à défaut.

### Modifié
- Un téléphone qui vient d'envoyer quelque chose est aussitôt proposé comme destinataire.
- `hdg-share nearby` cherche pendant 4 secondes.

## [0.2.0] - 2026-12-29

### Ajouté
- Envoi vers le téléphone : fichiers, dossiers et texte du presse-papiers, depuis la fenêtre (vue **Envoi**, touches `F` et `V`, ou glisser-déposer) et en ligne de commande (`hdg-share send`).
- `hdg-share nearby` : appareils visibles, à qui l'on peut envoyer. Chacun a prouvé son certificat.
- `hdg-share ui FICHIER…` : ouvre la fenêtre avec des fichiers prêts à partir, pour un gestionnaire de fichiers.
- `hdg-share cancel` interrompt aussi un envoi vers le téléphone, et l'en prévient.

### Modifié
- Les vues **Appareils**, **Réseaux** et **Diagnostic** passent aux touches `3`, `4` et `5`.
- Dans l'état JSON, un envoi en cours porte `outgoing` et `waiting`.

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

[Unreleased]: https://github.com/hdg-zero/hdg-share/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/hdg-zero/hdg-share/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/hdg-zero/hdg-share/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/hdg-zero/hdg-share/releases/tag/v0.1.0
