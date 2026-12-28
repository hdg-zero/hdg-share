# Utilisation

## Première fois

1. Démarrer le service, une fois pour toutes : `systemctl --user enable --now hdg-share-agent.service`.
2. Une notification demande s'il faut recevoir sur le réseau actuel : **Recevoir ici**. Ou `hdg-share network allow`.
3. Sur le téléphone, ouvrir LocalSend, onglet **Envoyer**, choisir une photo, puis l'ordinateur dans la liste.
4. Une notification s'affiche sur l'ordinateur :

| Réponse | Effet |
| --- | --- |
| **Accepter** | Reçoit cet envoi seulement |
| **Approuver** | Reçoit cet envoi et tous les suivants de ce téléphone |
| **Refuser** | Rien n'est reçu. Trois refus font taire l'appareil dix minutes |

Sans réponse après deux minutes, la demande expire. Fermer la notification n'est pas répondre : la demande attend dans la fenêtre.

> N'approuver que le téléphone que l'on tient en main, au moment où il envoie. C'est cette première fois qui lie son certificat à votre accord.

## Ce qui arrive

| Envoi | Destination | Notification |
| --- | --- | --- |
| Un fichier | Téléchargements | Ouvrir, ouvrir le dossier |
| Plusieurs fichiers | Téléchargements | Ouvrir le dossier |
| Un dossier | Téléchargements, avec ses sous-dossiers | Ouvrir le dossier |
| Un programme ou un script | Téléchargements, sans droit d'exécution | Ouvrir le dossier seulement |
| Un texte | Presse-papiers | Nombre de caractères |
| Un lien | Presse-papiers | Nom du site, ouvrir le lien |

Un fichier du même nom n'est jamais remplacé : le nouveau devient `photo (1).jpg`. Un texte de plus de 16 Kio est envoyé par l'application comme un fichier `.txt`.

Sous hdg-hyprland, cliphist garde l'historique du presse-papiers : un texte reçu y entre comme un texte copié à la main.

## Fenêtre

`hdg-share ui` l'ouvre ou la ramène au premier plan. `hdg-share ui --toggle` la ferme si elle est ouverte. Sa classe est `hdg-share`. Fenêtre fermée, seul le service tourne.

| Vue | Contenu |
| --- | --- |
| **1 · Réception** | Demandes, envois en cours, derniers fichiers |
| **2 · Appareils** | Téléphones approuvés, nom et empreinte de cet ordinateur |
| **3 · Réseaux** | Où recevoir |
| **4 · Diagnostic** | Ce qui empêche de recevoir, et la commande à copier |

### Clavier

| Touche | Action |
| --- | --- |
| `↑` `↓` `Début` `Fin` | Changer de ligne |
| `Tab` `Maj+Tab` | Passer d'un élément à l'autre |
| `Entrée` | Ouvrir un fichier, répondre, activer un bouton |
| `Maj+Entrée` | Ouvrir le dossier du fichier |
| `Suppr` | Retirer un téléphone. Une seconde pression confirme |
| `1` à `4` | Changer de vue, sur un clavier QWERTY comme AZERTY |
| `P` | Suspendre ou reprendre la réception |
| `O` | Ouvrir le dossier de réception |
| `Échap` `Ctrl+W` `Ctrl+Q` | Fermer |

## Ligne de commande

| Commande | Effet |
| --- | --- |
| `hdg-share` | État : réseaux, demandes et envois en cours |
| `hdg-share accept` `approve` `refuse` `[DEMANDE]` | Répond à une demande, la plus ancienne par défaut |
| `hdg-share cancel ENVOI` | Interrompt un envoi en cours |
| `hdg-share devices` | Téléphones approuvés |
| `hdg-share forget APPAREIL` | Retire un téléphone, par son nom ou le début de son empreinte |
| `hdg-share files [--clear]` | Derniers fichiers reçus, ou vide la liste sans toucher aux fichiers |
| `hdg-share open [N] [--folder]` | Ouvre un fichier reçu, ou son dossier. Le dernier par défaut |
| `hdg-share pause` `resume` | Suspend ou reprend la réception. La pause survit à un redémarrage |
| `hdg-share network [list]` | Réseaux connectés et choix retenus |
| `hdg-share network allow` `deny` `[RÉSEAU]` | Reçoit, ou jamais, sur ce réseau. L'actuel par défaut |
| `hdg-share network forget RÉSEAU` | La question sera posée à nouveau |
| `hdg-share doctor [--phone IP]` | Diagnostic |

Une commande sort avec 0 en cas de succès, 1 en cas d'échec et 2 pour une syntaxe refusée. `doctor` sort avec 1 s'il trouve une erreur.

### JSON

`--json` fonctionne avec toutes les commandes. Une action rend le nouvel état.

```sh
hdg-share --json | jq '.receiving'                          # peut-on recevoir en ce moment ?
hdg-share --json | jq '.requests[] | {id, name, summary}'   # demandes en attente
hdg-share files --json | jq -r '.[0].path'                  # dernier fichier reçu
hdg-share doctor --json | jq -r '.[] | select(.verdict == "error") | .fix'
```

## Réseaux

Rien n'est reçu sur un réseau que vous n'avez pas choisi : l'ordinateur y est invisible, et son port fermé. La question est posée une fois par nouveau réseau protégé. Sur un Wi-Fi sans mot de passe, elle ne l'est jamais : l'autoriser demande `hdg-share network allow`, ou une double confirmation dans la fenêtre.

Le partage de connexion du téléphone est un Wi-Fi comme un autre : il s'autorise de la même façon.

## Réglages

`~/.config/hdg-share/config.toml`, facultatif. hdg-share n'y écrit jamais.

```toml
name = "Bureau"            # nom affiché sur le téléphone, celui de la machine par défaut
folder = "~/Téléphone"     # dossier de réception, celui des téléchargements par défaut
```

Puis `systemctl --user restart hdg-share-agent.service`. Un fichier invalide empêche le service de démarrer, avec la raison dans son journal, plutôt que d'envoyer les fichiers ailleurs.

## Le téléphone ne voit pas l'ordinateur ?

`hdg-share doctor` vérifie, dans l'ordre où une panne se propage :

```mermaid
flowchart LR
  A[Service] --> B[Réseau choisi] --> C[Port 53317] --> D[Pare-feu] --> E[Mullvad] --> F[Téléphone]
  F -.- G[Dossier · Presse-papiers · Notifications · Liens]
```

| Vérification | Pannes reconnues |
| --- | --- |
| Service | Arrêté, tombé en erreur, en pause |
| Réseau | Aucun, pas encore choisi, refusé, sans mot de passe |
| Port 53317 | TCP ou UDP déjà pris, et par quel programme |
| Pare-feu | ufw, firewalld, ou `/etc/nftables.conf` |
| Mullvad | Réseau local bloqué |
| Téléphone | Wi-Fi qui isole les appareils, LocalSend fermé, téléphone sur un autre réseau |
| Dossier | Absent, protégé, presque plein |
| Bureau | Presse-papiers, notifications ou portail absents |

Pour un Wi-Fi qui isole les appareils, donner l'adresse du téléphone, que LocalSend affiche dans l'onglet **Recevoir** : `hdg-share doctor --phone 192.168.1.20`. Le réglage se trouve dans la box ou la borne, sous le nom « isolation des clients » ou « réseau invité ». Aucune commande ne peut le changer depuis l'ordinateur.
