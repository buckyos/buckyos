<!-- source: doc/zh_CN/architecture-layers.md blob: f3995bcd0cf1567b7a938c2314305fe09d373cb8 -->
# Conception en couches

Cet article explique de quelles couches se compose BuckyOS, ce que contient chaque couche, comment les couches dépendent les unes des autres, et les principes de conception qui sous-tendent ce découpage. Il s’adresse aux développeurs qui veulent contribuer au code de BuckyOS ou comprendre la structure interne du système. Après l’avoir lu, vous saurez placer un composant dans la bonne couche, savoir où se trouve son code source et qui le démarre à l’exécution, et trouver, en suivant les liens, l’article détaillé de chaque composant du noyau.

## Quatre couches et le sens des dépendances

De bas en haut, BuckyOS se divise en couche protocolaire, noyau, services de cadre et couche applicative. Les dépendances ne vont que vers le bas : une couche supérieure peut appeler une couche inférieure (et peut aussi sauter des couches, par exemple une application qui lit et écrit directement ses propres paramètres dans system-config), et une couche inférieure ne dépend pas d’une couche supérieure.

```mermaid
flowchart TB
  A["Couche applicative : applications web, dapp, Agent, model, etc., et paquets d’extension aiws, compétences, outils d’extension, etc."]
  F["Services de cadre : AICC, msg-center, nfs-server, repo-service, aiworkspace, control-panel, etc."]
  K["Noyau : node-daemon, cyfs-gateway, system-config, ordonnanceur, verify-hub, stockage, kRPC / kevent / kmsg"]
  P["Couche protocolaire : DID, BNS, rtcp, CYFS"]
  A --> F
  F --> K
  K --> P
```

| Couche | Question à laquelle elle répond | Code source | Forme à l’exécution |
| --- | --- | --- | --- |
| Couche protocolaire | Comment les identités, les noms, les connexions et le contenu sont exprimés et vérifiés entre Zones | Quatre dépôts voisins : buckyos-base (DID, résolution de noms, kRPC), BNS, cyfs-gateway (rtcp, passerelle), cyfs-ndn (CYFS, NamedStore) | Liée sous forme de bibliothèques dans le noyau et la passerelle ; des services comme SN et BNS tournent hors de la Zone |
| Noyau | Comment une Zone démarre, conserve son état, ordonnance et authentifie | `src/kernel/` ; la passerelle est dans le dépôt cyfs-gateway | node-daemon et cyfs-gateway sur chaque nœud ; system-config, l’ordonnanceur, verify-hub, etc. sur l’OOD |
| Services de cadre | Des capacités générales partagées par de nombreuses applications et de nombreux utilisateurs | `src/frame/` | Processus hôtes démarrés par node-daemon, un exemplaire par Zone |
| Couche applicative | Ce que l’utilisateur a installé | `src/apps/` (paquets intégrés) ; les applications tierces sont dans leurs propres dépôts | Conteneurs, processus hôtes, fichiers statiques servis par la passerelle, ou paquets d’extension installés dans un service |

`src/readme.md` décrit le sens des dépendances du code source comme « dapp → frame (services) → kernel services → kernel modules ». On retrouve ce sens dans les dépendances Cargo : les services de `src/frame/` dépendent de `src/kernel/buckyos-api`, certains aussi de bibliothèques du noyau comme `config_feed` et `kmsg` ; les services centraux du noyau `system_config`, `scheduler` et `verify_hub` ne dépendent que de `buckyos-api`.

Bien qu’il se trouve sous `src/kernel/`, `buckyos-api` est une bibliothèque partagée par toutes les couches : il contient le runtime des services (connexion, découverte de services, renouvellement des jetons), les types partagés entre services, et le client de chaque service système, y compris ceux des services de cadre (par exemple `aicc_client.rs` et `msg_center_client.rs`). « Une couche inférieure ne dépend pas d’une couche supérieure » décrit donc la relation entre services et processus : le démarrage, la connexion et l’ordonnancement de la Zone ne dépendent d’aucun service de cadre (quelques fonctions annexes du noyau appellent des services de cadre, par exemple node-daemon qui récupère des paquets auprès de repo-service quand il installe des outils d’extension) ; les définitions d’interfaces sont regroupées dans une bibliothèque partagée pour que toutes les couches puissent s’en servir.

Il existe aujourd’hui deux exceptions, toutes deux des modules utilitaires du répertoire du noyau qui dépendent de bibliothèques de `src/frame/` :

- Le Node Executor intégré à node-daemon (`src/kernel/node_executor/`) exécute sur le nœud des commandes d’Agent autorisées, et réutilise `agent_tool`, `llm_context` et `libopendan`.
- node-updater (`src/kernel/node_updater/`) doit lire les données conservées par chaque service et en vérifier le format avant les mises à niveau, les sauvegardes et les restaurations ; il lie donc le code de lecture des données de services comme aicc, nfs-server et homestation.

## Couche protocolaire

La couche protocolaire est l’ensemble des conventions qui doivent valoir aussi entre Zones, et entre une Zone et le monde extérieur. Elle n’appartient à aucune Zone ; des services comme SN et BNS, ainsi que les autres Zones, fonctionnent tous selon ces protocoles. L’implémentation se trouve dans quatre dépôts voisins, que BuckyOS utilise comme bibliothèques.

### Les protocoles de l’Internet libre

L’« Internet libre » signifie que les personnes ordinaires peuvent posséder leur identité, leurs services et leurs données sans dépendre d’une plateforme. Il faut pour cela trois choses :

- DID : identifiant décentralisé. Les propriétaires, les appareils, les Zones, les Agents et les applications ont tous un DID, le plus souvent de la forme `did:web:…` ou `did:bns:…`. La résolution d’un DID donne un document DID, qui contient des clés publiques et les informations nécessaires à l’amorçage. Dans le code, la plupart des `UserConfig` et `DeviceConfig` sont des documents DID. Implémenté dans `src/name-lib/` et `src/name-client/` du dépôt buckyos-base.
- BNS : le système de noms décentralisé de BuckyOS. Les noms et les clés publiques sont enregistrés dans un contrat sur chaîne, et les DID de la forme `did:bns:` sont résolus par son intermédiaire. Implémenté dans les composants `bns-*` du dépôt BNS.
- rtcp : un protocole de tunnel authentifié par les DID des appareils. Les deux extrémités établissent une connexion chiffrée avec leur propre DID et leur clé privée, et peuvent traverser les NAT grâce à un relais. Les services peuvent donc parler du simple HTTP et laisser au tunnel la vérification d’identité et le chiffrement. Implémenté dans `src/components/cyfs-gateway-lib/src/rtcp/` du dépôt cyfs-gateway.

Voir [Couche protocolaire : l’Internet libre](protocol-open-internet.md) et [rtcp : TLS fondé sur les DID](rtcp.md).

### Content Network : CYFS

CYFS est le protocole de réseau de contenu de BuckyOS. Le contenu est représenté par des objets nommés ; l’identifiant d’objet est calculé à partir du contenu, de sorte que celui qui possède un objet peut vérifier, sans être en ligne, qu’il n’a pas été modifié. Le stockage qui conserve les objets par identifiant d’objet s’appelle NamedStore. La distribution des paquets de BuckyOS repose sur lui : l’AppDoc d’une application et chacun de ses sous-paquets sont identifiés par leur identifiant d’objet, et l’installation récupère le contenu par identifiant d’objet et le vérifie bloc par bloc. Implémenté dans le dépôt cyfs-ndn (`src/ndn-lib/`, `src/named_store/`, `src/cyfs/`).

Voir [Couche protocolaire : (Agent) Content Network](protocol-content-network.md) et [Protocole CYFS : le nouveau Content Network](cyfs-protocol.md).

## Noyau

Le noyau est ce qui doit fonctionner avant qu’une Zone puisse tourner ; tout le reste repose sur lui. Le critère de `src/readme.md` est le suivant : tout service qui doit fonctionner avant le démarrage de la Zone va dans `src/kernel/`. Les services du noyau sont des processus que node-daemon démarre directement sur l’hôte ; dans la politique d’autorisations, ils appartiennent au groupe `kernel` et ont toutes les autorisations, à l’exception de quelques éléments interdits un par un.

Au cœur du noyau se trouve une boucle de contrôle :

```mermaid
flowchart LR
  SC[("system-config")]
  S["ordonnanceur"]
  ND["node-daemon (chaque nœud)"]
  GW["cyfs-gateway (chaque nœud)"]
  RUN["instances de services et d’applications"]
  SC -- "lit l’état actuel" --> S
  S -- "réécrit les résultats déduits" --> SC
  SC -- "node_config de ce nœud" --> ND
  ND -- "déploie, démarre, arrête" --> RUN
  ND -- "applique la configuration de passerelle" --> GW
  RUN -- "signale les informations d’instance" --> SC
```

Il n’y a pas de canal de commande direct entre l’ordonnanceur et node-daemon ; ils coopèrent uniquement à travers l’état conservé dans system-config. Les sections suivantes décrivent le rôle de chaque composant et leurs relations.

### node-daemon

Le premier processus de chaque nœud, démarré comme service système de l’hôte. Tant que le nœud n’est pas activé, il fournit le service d’activation (port `3182`, avec la page `node_active`) ; après l’activation, il démarre d’abord le cyfs-gateway local, puis system-config s’il est sur un OOD, et entre dans sa boucle principale : il lit `nodes/<node>/config` et déploie, démarre et arrête les services système et les applications sur la machine locale jusqu’à ce que l’état réel corresponde à cette configuration, tout en signalant les informations de l’appareil local.

node-daemon fournit aussi le service kevent sur la machine locale et intègre le Node Executor, qui exécute sur ce nœud des commandes d’Agent autorisées. Pour le déroulement du démarrage, voir [Flux du noyau : amorçage](flow-boot.md).

### cyfs-gateway

Le noyau réseau de chaque nœud, dans un dépôt séparé. Sur chaque nœud, il joue le rôle de NodeGateway et fournit le point d’entrée unique `http://127.0.0.1:3180` : l’appelant accède à `/kapi/<service_name>`, et la passerelle, d’après les informations de service, envoie la requête directement à une instance locale ou la transmet à un autre nœud par un tunnel rtcp. Sur l’OOD (ou sur un nœud dédié à la passerelle), il joue aussi le rôle de ZoneGateway et assure l’accès public, la terminaison TLS et le routage par sous-domaine.

La configuration de la passerelle n’est pas écrite à la main : l’ordonnanceur déduit des configurations comme `nodes/<node>/gateway_config` et `nodes/<node>/gateway_info` et les écrit dans system-config ; node-daemon les récupère et les transmet à la passerelle locale. Voir [Noyau : cyfs-gateway](kernel-gateway.md).

### system-config

La source de vérité KV de la Zone, qui tourne sur l’OOD, sur le port `3200`. Utilisateurs, appareils, specs de services, specs d’applications, politiques d’autorisations et résultats d’ordonnancement y sont tous conservés sous forme de paires clé-valeur ; c’est la base de données centrale du système, pas seulement un centre de configuration. Les données se répartissent en quatre catégories : Info, signalée à l’exécution ; Settings, réglable par les utilisateurs ; Config, construite par le système ; et Doc, qui a un émetteur et peut être vérifié.

L’implémentation actuelle est un processus unique avec un stockage local (sled). Voir [Noyau : system-config](kernel-system-config.md).

> **Prévu :** Avec plusieurs OOD, system-config est répliqué sur 2n+1 OOD, ce qui assure la cohérence entre nœuds et la bascule en cas de panne. Ce n’est pas encore implémenté.

### Ordonnanceur

Un déducteur d’état déterministe (`scheduler`). Il lit l’état actuel du système dans system-config, en déduit les instances que chaque nœud doit exécuter (`nodes/<node>/config`), comment joindre chaque service (`services/<service>/info`), la politique d’autorisations (`system/rbac/policy`) et la configuration des passerelles, puis réécrit le tout dans system-config en une seule transaction. Avant chaque tour de déduction, il compare avec l’instantané enregistré au tour précédent (`system/scheduler/snapshot`) et n’écrit rien si rien n’a changé.

Au premier démarrage d’une Zone, l’ordonnanceur s’exécute une fois en mode d’amorçage et écrit `boot/config`, la `services/<service>/spec` de chaque service système et la politique d’autorisations initiale. Voir [Noyau : ordonnanceur](kernel-scheduler.md) et [Flux du noyau : ce qui fait tourner l’ordonnanceur](flow-scheduler-loop.md).

### verify-hub

Le service de connexion unifiée et d’émission des jetons de session. Les utilisateurs se connectent avec un mot de passe ou une signature ; quand des services système et des applications démarrent, node-daemon signe un justificatif de connexion avec la clé privée de l’appareil local et le remet au processus, qui l’échange auprès de verify-hub contre un jeton de session et renouvelle ce jeton avant son expiration.

Les vérifications d’autorisations ne se font pas dans verify-hub. La politique d’autorisations générée par l’ordonnanceur est conservée dans `system/rbac/policy` ; chaque service charge la politique avec `buckyos-api` et vérifie lui-même chaque requête. Voir [Autorisations et confidentialité](permission-and-privacy.md).

### Stockage

Le noyau fournit trois sortes de stockage :

- Les instances RDB : des instances de base de données relationnelle (SQLite ou PostgreSQL) que les services et les applications déclarent dans leur spec. À l’exécution, l’emplacement du fichier de base est calculé à partir de la partition déclarée ; le service ne décide pas lui-même où se trouve sa base.
- NamedStore : conserve les objets nommés par identifiant d’objet, sous `$BUCKYOS_ROOT/storage/` ; les paquets et le contenu des buckets y sont stockés.
- DFS : une arborescence de fichiers pour les données qui ont besoin d’une sémantique de dossiers (fichiers des utilisateurs, répertoires de travail des Agents, applications traditionnelles), fournie par le service de cadre nfs-server.

> **Prévu :** Un système de fichiers distribué entre nœuds et une RDB distribuée ne sont pas encore implémentés. Aujourd’hui, DFS est le répertoire `data/` du nœud où tourne nfs-server, et toutes les instances RDB sont des fichiers SQLite locaux.

Voir [Noyau : RDB, DFS et NamedStore](kernel-storage.md).

### kRPC, kevent et kmsg

- kRPC : le protocole RPC entre services système. Une requête est du JSON envoyé par HTTP POST, avec le nom de la méthode, les paramètres, un numéro de séquence et un jeton de session ; les services sont généralement montés sous `/kapi/<service_name>`. Implémenté dans `src/kRPC/` du dépôt buckyos-base.
- kevent : la notification d’événements. node-daemon fournit sur chaque nœud le service kevent, sur lequel les services et les applications publient des événements et s’y abonnent.
- kmsg : une file de messages fiable, qui est un service à part.

Voir [Flux du noyau : kRPC de bout en bout](flow-krpc.md) et [Flux du noyau : kevent et kmsg](flow-kevent-kmsg.md).

### Autres modules de `src/kernel/`

| Module | Ce que c’est |
| --- | --- |
| `buckyos-api` | Le runtime, les types partagés et les clients de services utilisés par toutes les couches |
| `task_manager`, `workflow` | Gestion des tâches persistantes et service de workflow. Ce sont des services de base dont dépendent d’autres services, et ils tournent de la même façon que les services de cadre |
| `node_updater` | Un outil pour vérifier, migrer, sauvegarder et restaurer les données de la machine locale |
| `node_active` | La page d’activation |
| `node_executor`, `buckyos_agent_daemon` | Exécutent des commandes d’Agent sur un nœud, ou sur un appareil indépendant |
| `computer_driver` | Pilote de contrôle du bureau (macOS, Windows), partagé par les deux exécutants de la ligne précédente |
| `config_feed` | Bibliothèque d’abonnement de configuration signé |
| `sqlite_schema` | Initialisation des bases SQLite et marquage de la version de leur format |

Le code source contient aussi deux groupes de modules, `klog` et `klog_daemon` (réplication de journaux fondée sur Raft) et `slog` et `slog_daemon` (collecte de journaux), mais ils ne figurent pas dans le manifeste de construction `src/bucky_project.yaml` et ne sont pas livrés avec le système.

## Services de cadre

Les services de cadre sont des capacités générales situées au-dessus du noyau et partagées par de nombreuses applications et de nombreux utilisateurs : AICC, le point d’entrée unique des appels d’IA ; msg-center, le centre de messages ; nfs-server, le service de fichiers et de buckets ; repo-service, le dépôt d’applications ; aiworkspace, le backend d’AiWorkspace ; control-panel, le backend du panneau de configuration ; etc. Une Zone peut démarrer sans eux, mais les applications en ont besoin pour être vraiment utiles. Le code source se trouve dans `src/frame/`.

À l’exécution, les services de cadre et les services du noyau sont ordonnancés par le même chemin : au premier démarrage de la Zone, l’ordonnanceur enregistre leur `services/<service>/spec` et place leurs instances dans la section `kernel` de la configuration de nœud, puis node-daemon démarre les processus sur l’hôte ; la politique d’autorisations générée par l’ordonnanceur les range aussi dans le groupe `kernel`, comme les services du noyau. Ce qui les distingue, c’est leur rôle : le démarrage, la connexion et l’ordonnancement de la Zone ne dépendent pas des services de cadre. Pour les frontières des services de cadre, la façon dont ils sont démarrés, leurs identités et leurs conventions d’appel, voir [Services de cadre](frame-services.md) ; pour la liste des services, voir [Services système par défaut](system-services.md).

## Couche applicative

La couche applicative est ce que les utilisateurs installent. Elle est livrée sous forme de paquets PIKG (fichiers `.pikg`), à l’exception des modèles locaux (`model`), dont les métadonnées sont publiées par abonnement de configuration ; chaque type de paquet aboutit à un endroit différent :

- Les types qui produisent des instances d’application : les applications web statiques `web`, les applications avec backend `dapp` et les modèles locaux `model`. Ils sont mis en place conjointement par l’installateur de control-panel, l’ordonnanceur et node-daemon ; `web` et `dapp` ont une instance par utilisateur, `model` une instance par Zone.
- Les types installés dans un service ou un nœud : les modèles d’Agent `agent`, les paquets de compétences `agent_skills`, les contrôles et modèles d’AiWorkspace `aiws`, et les outils d’extension `ext_tools`.

Un Agent est une sorte d’application particulière : à la création d’un Agent, le système utilise un modèle pour lui construire une application à part, qu’exécute OpenDAN. Pour savoir qui installe chaque sorte d’application, où elle s’exécute et comment les identités et les données sont isolées, voir [Couche applicative : catégories d’applications](app-layer.md) ; pour savoir quelle sorte un développeur doit choisir, voir [Types d’applications : lequel développer](../../sdk/fr/app-types.md).

L’AI OS n’est pas une couche à part : AICC, aiworkspace et local-models sont des services de cadre ; le code d’OpenDAN se trouve dans `src/frame/opendan/`, et à l’exécution il tourne en tant qu’application, avec un processus par Agent ; les Agents, les modèles d’Agent et les compétences appartiennent à la couche applicative. Voir [Présentation de l’AI OS](aios-overview.md).

## Principes de conception

BuckyOS s’adresse à des personnes ordinaires sans compétences d’exploitation, et les principes suivants servent tous cette prémisse. Pour chacun, on indique comment il se traduit dans la structure du code.

### Zéro exploitation

Le système doit rester fiable, sûr et facile à mettre à niveau sans personnel d’exploitation professionnel. Ce qui le montre : l’activation se fait dans une page web (`src/kernel/node_active/`) ; les configurations de nœud, les adresses des services, les politiques d’autorisations et la configuration des passerelles sont toutes déduites par l’ordonnanceur, sans fichier de configuration écrit à la main ; l’installation, la mise à niveau et la désinstallation des applications passent toutes par le même chemin « planifier, confirmer, ordonnancer, converger », sans avoir à se connecter à une machine.

### Ce qui peut se faire au-dessus du noyau reste hors du noyau

`src/readme.md` le formule ainsi : « garder le noyau simple ; ce qui peut se faire dans une couche supérieure ne doit pas se faire dans une couche inférieure ». Les principes de conception ajoutent la phrase suivante : ce qui n’a pas besoin d’être implémenté dans un service système ne doit pas l’être. Ce qui le montre :

- Le noyau ne contient que ce qu’exige le démarrage de la Zone. Les appels d’IA, la messagerie, les fichiers et les espaces de travail sont tous dans `src/frame/`, pas dans le noyau.
- Dans cet esprit, la politique d’autorisations par défaut range les services système en trois niveaux : `kernel` (node-daemon, l’ordonnanceur, system-config, verify-hub, cyfs-gateway et les outils en ligne de commande), `system`, et `frame`, qui a le moins d’autorisations. Cependant, la politique générée par l’ordonnanceur range actuellement tous les services système enregistrés sous `services/` dans le groupe `kernel`, si bien que les règles des niveaux `system` et `frame` ne restreignent pas encore les services en cours d’exécution (voir [Autorisations et confidentialité](permission-and-privacy.md)).
- Une fonction qu’une application peut construire en combinant le SDK et les services existants ne donne pas lieu à un nouveau service système.

### État centralisé, déduction déterministe

Les composants ne coopèrent pas en s’envoyant des commandes ; ils lisent et écrivent l’état dans system-config. L’ordonnanceur déduit ses résultats uniquement de l’état ; node-daemon ne reconnaît qu’un état cible, `nodes/<node>/config`, et ne demande pas « que dois-je faire ». Ce qui le montre : la boucle principale de `src/kernel/scheduler/src/system_config_agent.rs` est « lire toutes les entrées, déduire, réécrire en une transaction » ; `node_main` dans `src/kernel/node_daemon/src/node_daemon.rs` lit la configuration du nœud à chaque tour et fait converger les instances vers l’état cible, une par une.

La raison : l’état global d’un système distribué est difficile à obtenir complètement et en temps réel, et les commandes émises sur cette base sont difficiles à exécuter complètement et en temps réel, d’autant plus que le système est chargé. L’ordonnanceur ne fait donc pas d’ordonnancement en temps réel de type « contrôle et rétroaction » ; chaque nœud utilise plutôt une logique locale capable de converger, et rattrape l’état cible de lui-même. Le prix à payer : toute coordination immédiate entre composants doit passer par l’état et par la boucle d’ordonnancement, et la conception doit éviter délibérément de figer des exigences de temps réel.

### Laisser planter

Face à une situation imprévue, on journalise et on quitte ; par défaut, on ne réessaie pas et on n’essaie pas de démarrer ses propres dépendances. Seul node-daemon démarre des processus : à chaque tour, il vérifie quels services et quelles applications doivent tourner sur le nœud et redémarre tout processus absent. Ce qui le montre : `src/kernel/kmsg/src/main.rs` renvoie une erreur et quitte dès que la connexion échoue au démarrage, en attendant que node-daemon le relance au tour suivant ; hormis cyfs-gateway et system-config, démarrés en premier pendant l’amorçage, node-daemon démarre les services du nœud en parallèle, sans ordre de démarrage.

### Zéro confiance et zéro dépendance

Zéro confiance : aucun appel n’est considéré comme sûr par défaut, même à l’intérieur de la Zone. Les services système exigent que les requêtes portent un jeton de session, le vérifient eux-mêmes et contrôlent les autorisations des deux côtés, « quel utilisateur » et « quelle application » ; la requête n’est acceptée que si les deux côtés l’autorisent. Quand la NodeGateway transmet une requête à un autre nœud, elle passe par rtcp : rien ne circule en clair, même sur le réseau local. Les exceptions actuelles : le point d’entrée HTTP de kevent n’exige pas de jeton, et kmsg ne vérifie pas l’appelant ; voir [Flux du noyau : kevent et kmsg](flow-kevent-kmsg.md). Ce qui le montre : `get_kernel_service_url` dans `src/kernel/buckyos-api/src/runtime.rs` ne se connecte directement que s’il existe une instance locale, et sinon passe toujours par la NodeGateway ; `enforce` dans `src/rbac/` du dépôt buckyos-base vérifie d’abord l’identité de l’application, puis celle de l’utilisateur.

Zéro dépendance : les chemins essentiels d’une Zone ne dépendent d’aucun service extérieur à la Zone. Ce qui le montre : system-config et verify-hub sont tous deux dans la Zone ; les paquets d’applications fournis avec le système sont livrés dans `$BUCKYOS_ROOT/data/cache/` et installés par l’installateur de la Zone elle-même ; le SN est facultatif.

### Les journaux d’abord

Les journaux sont une infrastructure du système distribué, pas seulement un outil de développement et de débogage. Chaque service écrit ses journaux dans son propre répertoire sous `$BUCKYOS_ROOT/logs/`, avec une rotation par taille et un niveau par défaut info (réglable via `logs/log_settings.cfg` ou la variable d’environnement `BUCKY_LOG`). La convention de développement est d’écrire une ligne de journal de niveau info quand une requête se termine ou qu’un état est mis à jour, afin de pouvoir reconstituer à partir des journaux ce qui s’est passé après une erreur. La commande `buckyos log` (fournie par control-panel) permet de lister les services qui ont des journaux (`services`), d’interroger (`query`), de suivre en continu (`tail`) et d’exporter (`export`) les journaux système anonymisés.

## Implémentation

- `src/readme.md` : le découpage des répertoires du code source et le sens des dépendances
- `src/bucky_project.yaml` : modules de construction et emplacements d’installation
- `src/kernel/` : services et bibliothèques du noyau
- `src/kernel/buckyos-api/` : le runtime, les types et les clients de services utilisés par toutes les couches
- `src/kernel/buckyos-api/src/rbac_config.rs` : la politique d’autorisations par défaut et les groupes comme `kernel`, `system` et `frame`
- `src/kernel/buckyos-api/src/runtime.rs` : découverte de services, `get_kernel_service_url`
- `src/kernel/buckyos-api/src/rdb_mgr.rs` : instances RDB
- `src/kernel/node_daemon/` : node-daemon ; `node_main` dans `src/node_daemon.rs` est la boucle de convergence
- `src/kernel/node_daemon/src/active_server.rs` : le service d’activation
- `src/kernel/node_daemon/src/kevent_server.rs` : le service kevent du nœud
- `src/kernel/node_active/` : la page d’activation
- `src/kernel/sys_config_service/` : system-config
- `src/kernel/scheduler/` : l’ordonnanceur ; `src/system_config_agent.rs` est la boucle d’ordonnancement, `src/system_config_builder.rs` la configuration initiale écrite à l’amorçage
- `src/kernel/verify_hub/` : verify-hub
- `src/kernel/kevent/`, `src/kernel/kmsg/` : notification d’événements et file de messages
- `src/kernel/task_manager/`, `src/kernel/workflow/` : services de gestion des tâches et de workflow
- `src/kernel/node_executor/`, `src/kernel/buckyos_agent_daemon/` : exécutants des commandes d’Agent
- `src/kernel/node_updater/` : vérification, migration, sauvegarde et restauration des données
- `src/kernel/config_feed/` : abonnement de configuration
- `src/kernel/computer_driver/`, `src/kernel/sqlite_schema/` : pilote de contrôle du bureau, marquage du format SQLite
- `src/kernel/klog/`, `src/kernel/klog_daemon/`, `src/kernel/slog/`, `src/kernel/slog_daemon/` : modules de réplication et de collecte de journaux non livrés avec le système
- `src/kernel/kmsg/src/main.rs` : quitte si la connexion échoue au démarrage (un exemple de « laisser planter »)
- `src/frame/control_panel/src/sys_log_mgr.rs` : l’interrogation et l’export des journaux derrière `buckyos log`
- `src/frame/control_panel/src/pre_install_reconciler.rs` : applications préinstallées
- `src/frame/` : services de cadre
- `src/apps/` : paquets d’applications intégrés
- Dépôt cyfs-gateway : `src/apps/cyfs_gateway/` (le programme de passerelle), `src/components/cyfs-gateway-lib/src/rtcp/` (rtcp), `src/components/cyfs-sn/` (SN)
- Dépôt BNS : `src/apps/bns/`, `src/components/bns-*/`
- Dépôt buckyos-base : `src/name-lib/`, `src/name-client/` (DID et résolution de noms), `src/kRPC/` (kRPC), `src/rbac/` (vérification des autorisations), `src/buckyos-kit/src/log_util.rs` (répertoire des journaux, rotation et niveau par défaut)
- Dépôt cyfs-ndn : `src/ndn-lib/`, `src/named_store/`, `src/cyfs/` (CYFS et NamedStore)

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Vue d’ensemble et différences de conception](../../design/arch/01_overview.md)
- [Principes de conception de l’architecture de BuckyOS](<../../design/arch/BuckyOS 架构设计原则.md>)
- [Schéma de l’architecture du système (drawio)](<../../design/arch/BuckyOS Architecture.drawio>)
- [Réseau et accès](../../design/arch/06_network_and_gateways.md)
- [Orientation de l’architecture de stockage des données sur disque](<../../design/arch/buckyos 数据落盘架构方向.md>)
