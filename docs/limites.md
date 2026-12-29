# Limites

## Ce qui a été vérifié, et comment

Les [essais](../CONTRIBUTING.md#essais) font passer de vrais paquets entre de vraies piles réseau, dans des espaces de noms du noyau. Le téléphone est joué par `localsend-cli`, écrit par les auteurs de LocalSend, au commit `0ec50e5`. Le compositeur est sway, sans écran.

| Domaine | Vérifié |
| --- | --- |
| Réception | Fichier, dossier, texte, lien, plusieurs téléphones à la fois, découverte par le nom |
| Envoi | Fichiers, dossier, texte et refus avec `localsend-cli` ; presse-papiers, choix de l'appareil, file d'attente et refus avec un téléphone écrit pour les essais |
| Accord | Accepter, approuver, refuser, depuis une notification, la fenêtre et le terminal |
| Sécurité | Noms piégés, écrasement, homonyme, connexion en clair, envoi détourné, rafales, balisage. À l'envoi : homonyme, certificat emprunté, annulation par un tiers |
| Pannes | Coupure, arrêt brutal, contenu abîmé, disque plein, changement de réseau, veille, port pris, notifications et presse-papiers absents. À l'envoi : coupure, téléphone disparu ou sans place, fichier modifié ou supprimé, changement de réseau |
| Coût | 1 Gio reçu ou envoyé avec moins de 3 Mio de mémoire en plus, aucun réveil au repos |
| Diagnostic | Service arrêté, pause, Mullvad, firewalld, isolation des appareils, Wi-Fi ouvert |
| Fenêtre | Clavier, souris, 360 pixels de large, service arrêté puis relancé |
| Service | Unité systemd avec toutes ses restrictions, de vrais systemd et NetworkManager, une fois et à la main |

NetworkManager, le serveur de notifications, le portail, Mullvad et les pare-feu sont simulés dans les essais automatiques.

## Ce qui n'a pas été vérifié

**Aucun essai n'a encore eu lieu avec un vrai téléphone.** En particulier :

- l'application Android et l'application iPhone, leurs messages d'erreur et leur comportement quand l'écran s'éteint ;
- dans l'autre sens : la place d'une photo dans la galerie, l'arrivée d'un dossier, un lien ouvert depuis LocalSend ;
- un vrai Wi-Fi : multidiffusion filtrée par la borne, passage d'une borne à l'autre ;
- une vraie mise en veille ;
- Hyprland, le shell hdg-hyprland et cliphist ;
- Mullvad connecté, et de vraies règles ufw, firewalld ou nftables ;
- un disque FAT ou exFAT ;
- le glisser-déposer vers la fenêtre ;
- le sélecteur de fichiers de hdg-files : le portail est simulé dans les essais.

## Ce qui n'est pas pris en charge

| Absent | À la place |
| --- | --- |
| Envoyer à un téléphone protégé par un code PIN | L'erreur le dit. Le réglage est dans LocalSend, et l'accord sur le téléphone reste demandé sans lui |
| Envoyer à un téléphone dont LocalSend est fermé | L'ouvrir : rien ne le réveille à distance |
| Envoyer une image du presse-papiers | L'enregistrer, puis envoyer le fichier |
| Réseaux IPv6 seuls | LocalSend annonce en IPv4 |
| Réseaux non gérés par NetworkManager | Aucun : hdg-share ne sait pas les reconnaître |
| Reprise d'un fichier coupé | Le protocole ne la prévoit pas : renvoyer le fichier |
| Trouver un téléphone au-delà des 254 adresses voisines, si la multidiffusion est filtrée | Ouvrir LocalSend sur le téléphone, qui cherche aussi l'ordinateur |
| Port différent de 53317 | Aucun : c'est celui que les téléphones cherchent |

## Particularités à connaître

- **La première approbation repose sur vous.** Le protocole n'a pas de code à comparer. Approuver au moment où l'on envoie, et seulement ce que l'on attend.
- **Réinstaller LocalSend change son certificat.** Le téléphone redevient inconnu, et la demande signale l'homonyme.
- **Un texte reçu entre dans l'historique du presse-papiers** si un gestionnaire comme cliphist tourne. hdg-share, lui, ne le garde pas.
- **Un réseau filaire sans passerelle est reconnu par son seul profil.** En créer un par usage : `nmcli connection add`.
- **L'application LocalSend ouverte sur l'ordinateur prend le même port.** hdg-share prévient, et reçoit de nouveau 30 s au plus après sa fermeture.
- **Le nom de l'ordinateur et l'empreinte de son certificat sont publics** sur les réseaux choisis, comme pour tout appareil LocalSend.
