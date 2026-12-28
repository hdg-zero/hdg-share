# Limites

## Ce qui a été vérifié, et comment

Les [essais](../CONTRIBUTING.md#essais) font passer de vrais paquets entre de vraies piles réseau, dans des espaces de noms du noyau. Le téléphone est joué par `localsend-cli`, écrit par les auteurs de LocalSend, au commit `0ec50e5`. Le compositeur est sway, sans écran.

| Domaine | Vérifié |
| --- | --- |
| Réception | Fichier, dossier, texte, lien, plusieurs téléphones à la fois, découverte par le nom |
| Accord | Accepter, approuver, refuser, depuis une notification, la fenêtre et le terminal |
| Sécurité | Noms piégés, écrasement, homonyme, connexion en clair, envoi détourné, rafales, balisage |
| Pannes | Coupure, arrêt brutal, contenu abîmé, disque plein, changement de réseau, veille, port pris, notifications et presse-papiers absents |
| Coût | 1 Gio reçu avec moins de 3 Mio de mémoire en plus, aucun réveil au repos |
| Diagnostic | Service arrêté, pause, Mullvad, firewalld, isolation des appareils, Wi-Fi ouvert |
| Fenêtre | Clavier, souris, 360 pixels de large, service arrêté puis relancé |
| Service | Unité systemd avec toutes ses restrictions, de vrais systemd et NetworkManager, une fois et à la main |

NetworkManager, le serveur de notifications, le portail, Mullvad et les pare-feu sont simulés dans les essais automatiques.

## Ce qui n'a pas été vérifié

**Aucun essai n'a encore eu lieu avec un vrai téléphone.** En particulier :

- l'application Android et l'application iPhone, leurs messages d'erreur et leur comportement quand l'écran s'éteint ;
- un vrai Wi-Fi : multidiffusion filtrée par la borne, passage d'une borne à l'autre ;
- une vraie mise en veille ;
- Hyprland, le shell hdg-hyprland et cliphist ;
- Mullvad connecté, et de vraies règles ufw, firewalld ou nftables ;
- un disque FAT ou exFAT.

## Ce qui n'est pas pris en charge

| Absent | À la place |
| --- | --- |
| Envoyer vers le téléphone | L'application LocalSend. [L'architecture le permettra](architecture.md#ajouter-lenvoi-plus-tard) |
| Réseaux IPv6 seuls | LocalSend annonce en IPv4 |
| Réseaux non gérés par NetworkManager | Aucun : hdg-share ne sait pas les reconnaître |
| Reprise d'un fichier coupé | Le protocole ne la prévoit pas : renvoyer le fichier |
| Port différent de 53317 | Aucun : c'est celui que les téléphones cherchent |

## Particularités à connaître

- **La première approbation repose sur vous.** Le protocole n'a pas de code à comparer. Approuver au moment où l'on envoie, et seulement ce que l'on attend.
- **Réinstaller LocalSend change son certificat.** Le téléphone redevient inconnu, et la demande signale l'homonyme.
- **Un texte reçu entre dans l'historique du presse-papiers** si un gestionnaire comme cliphist tourne. hdg-share, lui, ne le garde pas.
- **Un réseau filaire sans passerelle est reconnu par son seul profil.** En créer un par usage : `nmcli connection add`.
- **L'application LocalSend ouverte sur l'ordinateur prend le même port.** hdg-share prévient, et reçoit de nouveau 30 s au plus après sa fermeture.
- **Le nom de l'ordinateur et l'empreinte de son certificat sont publics** sur les réseaux choisis, comme pour tout appareil LocalSend.
