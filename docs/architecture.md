# Architecture

Un programme et une fenêtre, dans un seul paquet.

| Élément | Rôle | Vie |
| --- | --- | --- |
| `hdg-share agent` | Reçoit et envoie. Seul à parler au réseau, au bureau et au disque | Celle de la session graphique, si `hdg-share-agent.service` est activé |
| `hdg-share` | Ligne de commande et diagnostic | Le temps d'une commande |
| Fenêtre (`ui/`) | Quickshell, simple vue de l'état envoyé par le service | À la demande |

## Vue d'ensemble

```mermaid
flowchart TB
  phone["Téléphone · LocalSend"]
  subgraph service["hdg-share agent"]
    station["station · un port ouvert par réseau choisi"]
    protocol["protocol · TLS, découverte, requêtes"]
    inbox["inbox · demandes et réception"]
    outbox["nearby, outbox, parcel · envoi"]
    disk["disk · fichiers"]
    store["store · téléphones, réseaux, historique"]
    messages["notify, open, clipboard"]
    socket["server · socket de la session"]
    station --> protocol
    protocol --> inbox
    outbox --> protocol
    inbox --> disk & store & messages
    outbox --> store & messages
    socket --- inbox & outbox & store
  end
  phone <-->|"UDP et TCP 53317"| station
  nm[("NetworkManager")] -->|"signaux"| station
  disk --> downloads[("Téléchargements")]
  messages <--> desk["Bureau · notifications, portail, compositeur"]
  ui["Fenêtre"] & cli["Ligne de commande"] <-->|"une ligne JSON par message"| socket
```

| Module | Ce qu'il sait |
| --- | --- |
| `protocol` | LocalSend v2 : identité, chiffrement, annonces, routes. Rien du bureau |
| `agent/station` | Ouvre et ferme les ports selon les réseaux et la pause |
| `agent/inbox` | Qui peut envoyer quoi : demandes, sessions, limites |
| `agent/nearby` | Appareils visibles, dont le certificat est prouvé |
| `agent/outbox`, `parcel` | Envoi : à qui, dans quel ordre, et lecture des fichiers |
| `agent/disk` | Écrit sans écraser, sans sortir du dossier, sans rien laisser d'incomplet |
| `agent/notify`, `open`, `clipboard` | Dialogue avec le bureau |
| `store` | Ce qui survit à un redémarrage |
| `model`, `ipc` | L'état publié et les demandes des clients |
| `doctor` | Diagnostic, y compris sans le service |

## Choix techniques

| Choix | Raison | Écarté |
| --- | --- | --- |
| Rust, sans `unsafe` dans le projet | Analyse des données venues du réseau : ni débordement, ni pause d'un ramasse-miettes. Langage des autres outils hdg | Go : exécutable et mémoire au repos plus gros. Python : interpréteur à garder en mémoire |
| Protocole réécrit, avec hyper et rustls | Le cœur de LocalSend ne permet pas ce que le projet exige : [comparaison](#réutiliser-le-cœur-de-localsend) | `packages/core` à un commit épinglé |
| tokio à un seul fil | Le réseau et le disque attendent, ils ne calculent pas. Aucun verrou, et un seul fil au repos | Réserve de fils par défaut : un fil par cœur, qui dort |
| aws-lc-rs pour la cryptographie | Choix par défaut de rustls, tenu à jour, avec échange de clés post-quantique si le téléphone le propose | ring, que rustls déprécie pour cet usage |
| Signaux de NetworkManager | Un changement de réseau est annoncé, jamais attendu par scrutation | Netlink : ne connaît ni les profils, ni les mots de passe |
| Presse-papiers par `ext-data-control` (`wl-clipboard-rs`) | Le texte reste en mémoire | Lancer `wl-copy` : un processus de plus, qui reste en vie |
| Fichiers ouverts par systemd, liens par le portail du bureau | Le service ne lance aucun programme : il peut être enfermé, et ce qu'il ouvre lui survit | `xdg-open` lancé par le service : hériterait de ses restrictions, et mourrait avec lui |
| Quickshell pour la fenêtre | Déjà présent avec hdg-hyprland, même thème que hdg-nm et hdg-audio | GTK 4 : seconde charte graphique |
| Un fichier JSON pour la mémoire | Quelques téléphones, quelques réseaux, 50 fichiers. Remplacé d'un coup, donc jamais à moitié écrit | SQLite : une bibliothèque pour cinquante lignes |

### Réutiliser le cœur de LocalSend

Comparaison avec [`packages/core`](https://github.com/localsend/localsend/tree/0ec50e5829e8cdb3e8b53379b25edccbdb42f47d/packages/core), version 0.1.0, au commit `0ec50e5`.

| Exigence | `packages/core` | hdg-share |
| --- | --- | --- |
| Ne recevoir que sur les réseaux choisis | Écoute sur toutes les interfaces, sans réglage | Un port par réseau, attaché à son interface |
| Plusieurs envois à la fois | Un seul, les autres reçoivent « occupé » | Un par téléphone |
| Un inconnu ne coûte rien | Accepte 64 Mio de description avant toute question | 1 Mio pour un inconnu, 16 Mio pour un téléphone approuvé |
| Aucun fichier incomplet, aucun écrasement | À écrire : le fichier visé est vidé dès l'ouverture | Fichier sans nom jusqu'à la fin |
| Un envoi n'appartient qu'à son auteur | Lié à l'adresse IP | Lié au certificat |
| Envoi abandonné | Aucun délai | Abandonné après 60 s de silence |
| Stabilité | Non publié, interface instable | Protocole v2, documenté et stable |

Le réutiliser demandait d'en réécrire le serveur, donc de maintenir une variante. Il reste l'identité, la découverte, les messages et le client : environ 1 000 lignes ici, tests compris. Le client officiel sert en revanche de téléphone dans les essais, ce qui garantit l'accord avec LocalSend.

## Recevoir

```mermaid
sequenceDiagram
  actor U as Utilisateur
  participant T as Téléphone
  participant S as hdg-share
  participant D as Disque
  T->>S: annonce UDP
  S->>T: je suis « Bureau »
  T->>S: connexion TLS, certificat du téléphone
  T->>S: prepare-upload : noms, tailles, types
  alt certificat inconnu
    S->>U: Accepter, approuver ou refuser ?
    U-->>S: Approuver
  end
  S->>S: assez de place ?
  S-->>T: un jeton par fichier
  par chaque fichier
    T->>S: upload
    S->>D: fichier sans nom, écrit au fil de l'eau
    S->>D: taille et somme vérifiées, puis nom libre
  end
  S->>U: « photo.jpg » · Ouvrir · Ouvrir le dossier
```

Un message est un envoi d'un seul texte, contenu dans la demande elle-même. Il va au presse-papiers et rien n'est écrit sur le disque.

## Envoyer

```mermaid
sequenceDiagram
  actor U as Utilisateur
  participant S as hdg-share
  participant T as Téléphone
  U->>S: vue Envoi, « send » ou « nearby »
  par ceux qui entendent
    S->>T: annonce UDP
    T->>S: je suis « Pixel », en TLS
  and les autres
    S->>T: je suis « Bureau », en TLS, à chaque adresse
    T-->>S: « Pixel »
  end
  Note over S: seul un appareil qui prouve<br>son certificat est listé
  U->>S: ces fichiers, à cette empreinte
  S->>T: connexion TLS, coupée si le certificat est un autre
  S->>T: prepare-upload : noms, tailles, types
  T-->>S: un jeton par fichier accepté
  loop chaque fichier, sur la même connexion
    S->>T: upload, lu au rythme du réseau
  end
  S->>U: Envoyé, refusé ou interrompu
```

- **Le service envoie, pas la fenêtre.** Elle peut se fermer pendant l'envoi. Il a déjà l'identité, les réseaux choisis et la liste des appareils.
- **La liste ne se rafraîchit que si on la regarde.** Aucune minuterie au repos : la fenêtre cherche toutes les 10 s quand la vue est à l'écran, puis toutes les 30 s après une minute ; `send` et `nearby` une fois. Un appareil muet depuis 30 s, et qui ne répond pas à son adresse, est oublié.
- **L'annonce ne suffit pas.** Des bornes Wi-Fi et des téléphones retiennent la multidiffusion. Une recherche se présente donc aussi aux adresses déjà connues, puis aux 254 du réseau : quand personne ne répond, et au plus une fois par minute sinon. C'est ce que fait LocalSend. Seuls les réseaux choisis sont parcourus, et ces connexions sortantes traversent un pare-feu qui bloque l'entrée.
- **Une ancienne version de LocalSend** ne montre pas son certificat en se présentant. Le service l'appelle alors, et ne la retient que si elle le prouve.
- **La lecture suit le réseau** : morceaux de 256 Kio, quatre en mémoire au plus.
- **Un fichier part tel qu'il était au moment du choix.** S'il raccourcit ou disparaît, la requête est rompue, pour que le téléphone ne garde pas un début de fichier, et les autres partent quand même.
- **Un appareil ne prend qu'un envoi à la fois**, et répond « occupé » au suivant : les envois vers le même attendent leur tour ici.
- **La pause ferme le port**, donc la découverte. Un envoi commencé se termine.

## Où écoute-t-il ?

```mermaid
stateDiagram-v2
  [*] --> Inconnu: nouveau réseau
  Inconnu --> Choisi: « Recevoir ici »
  Inconnu --> Refusé: « Jamais ici »
  Choisi --> Refusé: network deny
  Refusé --> Choisi: network allow
  Choisi --> Suspendu: pause
  Suspendu --> Choisi: resume
  note right of Choisi
    Port ouvert sur cette interface.
    Annonce à la connexion et au réveil.
  end note
  note left of Inconnu
    Port fermé, aucune annonce.
    Un Wi-Fi sans mot de passe n'est pas proposé.
  end note
```

- **Un Wi-Fi est reconnu par son profil NetworkManager**, donc par son mot de passe. Un réseau du même nom ne suffit pas.
- **Un réseau filaire est reconnu par son profil et l'adresse matérielle de sa passerelle** : le même profil sert à toutes les prises.
- **Le port est attaché à l'interface** (`SO_BINDTODEVICE`). Sur les autres, dont les tunnels d'un VPN, il est fermé.

## Un fichier

1. Il est créé sans nom (`O_TMPFILE`) dans le dossier de réception. Si le service meurt, le noyau le supprime.
2. La place est réservée avant le premier octet. Un disque plein se sait donc avant l'envoi, pas à la fin.
3. Il est écrit par blocs de 512 Kio, huit en attente au plus. Au-delà, le téléphone ralentit : la mémoire ne dépend pas de la taille.
4. Sa taille est vérifiée, ainsi que sa somme SHA-256 si le téléphone la donne.
5. Il reçoit un nom libre, de façon atomique : `photo.jpg`, puis `photo (1).jpg`.

Un disque sans `O_TMPFILE`, comme FAT, passe par un fichier caché `.hdg-share-*.part`, supprimé en cas d'échec et nettoyé au démarrage suivant.

## Pannes

| Panne | Comportement |
| --- | --- |
| Envoi interrompu | Fichier incomplet supprimé, notification. Un silence de 60 s vaut une coupure |
| Disque plein | Refusé avant l'envoi. S'il se remplit en route, l'envoi s'arrête et rien d'incomplet ne reste |
| Le téléphone disparaît pendant un envoi vers lui | Un nouvel essai, puis « La connexion a été coupée ». Le noyau s'en aperçoit en 30 s au plus |
| Il ne peut pas enregistrer un fichier | Les autres partent, et le bilan nomme le premier en cause |
| Personne n'accepte sur le téléphone | L'envoi expire après 5 minutes |
| Changement de Wi-Fi | Les envois s'arrêtent. L'ancien port se ferme, le nouveau s'ouvre si le réseau est choisi |
| Veille | Nouvelle annonce au réveil |
| Serveur de notifications absent | Demandes dans la fenêtre et en ligne de commande. Les notifications en attente paraissent à son retour |
| Presse-papiers absent | Le texte est refusé : le téléphone affiche une erreur, au lieu de croire l'envoi réussi |
| Port déjà pris | Notification, puis nouvel essai toutes les 30 s |
| NetworkManager arrêté | Ports fermés, réouverts à son retour |

## Sécurité

**Hypothèse.** Le réseau est hostile, même choisi. La session de l'utilisateur est de confiance.

| Menace | Réponse |
| --- | --- |
| Un inconnu dépose un fichier | Aucun octet de fichier n'est lu sans accord |
| Un appareil prend le nom d'un téléphone approuvé | L'approbation porte sur l'empreinte SHA-256 du certificat, et TLS prouve que l'appareil en a la clé. La demande signale l'homonyme |
| Un appareil se fait passer pour le téléphone à qui l'on envoie | La connexion échoue avant le premier octet : le certificat doit avoir l'empreinte choisie. Emprunter celle d'un autre ne suffit pas à entrer dans la liste |
| Envoi à un homonyme par erreur | Un nom ne désigne qu'un appareil approuvé. Un autre demande une confirmation, ou son empreinte |
| Un tiers interrompt un envoi | Seul le certificat du destinataire le peut |
| Écoute du réseau | TLS 1.2 ou 1.3 obligatoire. Une connexion en clair est fermée |
| Nom de fichier piégé | Chaque élément est nettoyé, `..` et les chemins absolus sont neutralisés, rien de caché n'apparaît à la racine de Téléchargements. L'écriture part d'un descripteur du dossier et ne suit aucun lien symbolique |
| Programme reçu | Écrit sans droit d'exécution, sans bouton « Ouvrir » |
| Lien piégé | Seuls `http` et `https` se proposent. Le site s'affiche avant de l'ouvrir. Un nom qui imite des lettres latines paraît sous sa forme encodée, `xn--…` |
| Balisage dans une notification | Nom et texte échappés, caractères de contrôle et marques de sens de lecture retirés |
| Demandes en rafale | 5 en attente au plus, une par téléphone. Trois refus font taire une adresse 10 minutes |
| Épuisement des ressources | 64 connexions, 8 par adresse. 10 s pour TLS, 30 s pour une requête. Mémoire limitée à 512 Mo par systemd |
| Fuite d'un texte | Ni journal, ni argument, ni historique, ni notification : elle dit « 42 caractères », ou le site d'un lien |
| Faille dans le service | Aucun privilège, ni nouveau droit, ni espace de noms ; appels système filtrés ; mémoire jamais exécutable |

La clé privée est dans `~/.local/state/hdg-share`, lisible par l'utilisateur seul. Le socket de commande aussi.

## Dialogue avec le service

Socket `$XDG_RUNTIME_DIR/hdg-share.sock`, une ligne JSON par message.

| Demande | Paramètres |
| --- | --- |
| `status`, `subscribe` | État une fois, ou à chaque changement |
| `answer` | `request`, `decision` : `accept`, `approve` ou `refuse` |
| `cancel` | `transfer` |
| `forget` | `device`, l'empreinte |
| `network` | `key`, `allow` : `true`, `false`, ou `null` pour oublier |
| `open`, `open-folder` | `file`, `folder` |
| `pause` | `on` |
| `announce` | Cherche les appareils : ils paraissent dans `nearby` |
| `send` | `device`, l'empreinte ; `content` : `{"files": […]}`, `{"text": "…"}` ou `"clipboard"` ; `confirmed` si l'appareil n'est pas approuvé. La réponse donne le numéro `transfer`, le bilan paraît dans `sent` |
| `clear-history` | |

```sh
echo '{"id":1,"method":"pause","params":{"on":true}}' | socat - UNIX-CONNECT:$XDG_RUNTIME_DIR/hdg-share.sock
```

## Mesures

```sh
cargo build --release
HDG_SHARE=target/release/hdg-share python3 tests/e2e/mesures.py 15     # dans le banc d'essai, en root
```

| Situation | Mémoire résidente | Propre au programme | Réveils en 15 s | Calcul en 15 s |
| --- | --- | --- | --- | --- |
| hdg-share au repos, 1 fil | 6,3 Mio | 4,5 Mio | 0 | 0 ms |
| En recevant un fichier de 1 Gio, 356 Mo/s | 8,1 Mio au plus | | | |
| Après ce fichier | 7,4 Mio | 5,4 Mio | 0 | 0 ms |
| En envoyant un fichier de 1 Gio, 574 Mo/s | 8,4 Mio au plus | | | |
| Après cet envoi | 7,3 Mio | 5,3 Mio | 0 | 0 ms |
| localsend-cli 1.19.2 au repos, 6 fils | 11,0 Mio | 8,4 Mio | 244 | 11,7 ms |

Relevé du 29 décembre 2026, sur une machine virtuelle à 4 cœurs. Le débit y varie d'un essai à l'autre, de 220 à 360 Mo/s en réception : il dit seulement que le Wi-Fi, et non hdg-share, est la limite.

- **Mémoire** : `/proc/PID/smaps_rollup`. La part propre exclut les bibliothèques partagées avec les autres programmes.
- **Réveils** : somme des `voluntary_ctxt_switches` de tous les fils. Le noyau en compte un chaque fois qu'un fil se rendort.
- **Calcul** : premier champ de `schedstat`, en nanosecondes.

Sur un poste installé :

```sh
P=$(systemctl --user show -p MainPID --value hdg-share-agent)
grep -E '^(Rss|Private)' /proc/$P/smaps_rollup
grep -h voluntary_ctxt /proc/$P/task/*/status; sleep 60; grep -h voluntary_ctxt /proc/$P/task/*/status
```

Une annonce reçue réveille le service. Un réseau où d'autres appareils ouvrent LocalSend donnera donc quelques réveils.
