<!-- source: doc/zh_CN/frame-services.md blob: 6aa06584ae94ce67290b7949a489ebc1615de1ae -->
# Services de cadre

Les services de cadre (frame services) sont des services système situés au-dessus du noyau et partagés par de nombreuses applications et de nombreux utilisateurs, comme AICC, le point d’entrée unique des appels d’IA ; msg-center, le centre de messages ; et nfs-server, le service de fichiers et de buckets. Cet article décrit les frontières et les conventions de cette couche : quelles capacités y ont leur place, comment les services de cadre sont installés, ordonnancés et exécutés, leurs identités et leurs autorisations, et comment ils s’appellent entre eux et avec les applications. Il s’adresse aux contributeurs qui veulent modifier ou ajouter des services système, et aux développeurs qui veulent savoir comment fonctionnent les services sur lesquels reposent leurs applications. Pour la liste des services et le rôle de chacun, voir [Services système par défaut](system-services.md).

## Ce que contient cette couche

Une capacité n’a sa place dans les services de cadre que si elle remplit toutes les conditions suivantes :

- Elle n’est pas un prérequis du démarrage de la Zone. Sans elle, la Zone peut quand même démarrer, connecter les utilisateurs et ordonnancer. Ce qu’exige le démarrage de la Zone (node-daemon, cyfs-gateway, system-config, l’ordonnanceur, verify-hub) appartient au noyau.
- C’est une capacité partagée. Elle sert de nombreuses applications et de nombreux utilisateurs, et elle est déployée en un seul exemplaire par Zone, au lieu d’être installée en une instance par utilisateur comme une application.
- D’autres peuvent en dépendre. Les applications, les Agents et les autres services peuvent tous l’appeler. Les applications ordinaires ne dépendent pas les unes des autres ; c’est précisément ce qui distingue les services de cadre des applications.
- Elle a besoin de plus d’autorisations qu’une application, mais de moins que le noyau. Par exemple, msg-center gère les boîtes aux lettres de tous les utilisateurs, et nfs-server gère les buckets de toutes les applications.

À l’inverse, une fonction qui ne sert qu’un type de métier, ou qui peut être construite en combinant le SDK et les services existants, doit être réalisée sous forme d’application. Les principes de conception le disent ainsi : ce qui n’a pas besoin d’être implémenté dans un service système ne doit pas l’être. Ajouter un service de cadre, c’est ajouter au système un processus résident, un ensemble de règles d’autorisations et une interface à maintenir compatible sur la durée ; la barre doit donc être haute.

## Emplacement du code source et forme à l’exécution

Le code source des services de cadre se trouve dans `src/frame/`. « Service de cadre » désigne une couche de l’architecture ; à l’exécution, les services de cadre suivent le même chemin d’ordonnancement que les services du noyau, et la différence tient à leur rôle (le démarrage de la Zone ne dépend pas des services de cadre) :

- L’ordonnanceur enregistre les services du noyau comme les services de cadre sous forme de `services/<service>/spec` et écrit leurs instances dans la section `kernel` de la configuration de nœud, et node-daemon démarre leurs processus sur l’hôte de la même façon.
- Côté autorisations, la politique d’autorisations par défaut (`src/kernel/buckyos-api/src/rbac_config.rs`) définit trois groupes pour les services système : `kernel` (toutes les autorisations), `system` (toutes les autorisations sauf sur les données liées à la sécurité) et `frame` (le moins d’autorisations). La plupart des services de cadre figurent dans le groupe `frame` ; control-panel (le plan de contrôle du système, qui modifie la configuration du système pour le compte des utilisateurs) et local-models figurent dans le groupe `system`. Mais quand l’ordonnanceur génère la politique d’autorisations, il range tous les services système enregistrés sous `services/` dans le groupe `kernel` ; les services de cadre en cours d’exécution ont donc aujourd’hui les mêmes autorisations que les services du noyau. Voir « Identité et autorisations » ci-dessous.
- `src/kernel/` contient aussi quelques services de base (task-manager, kmsg, workflow) qui tournent de la même façon que les services de cadre.
- Le code source d’OpenDAN se trouve dans `src/frame/opendan/`, mais ce n’est pas un service au niveau de la Zone : c’est le chargeur des Agents, il tourne en tant qu’application, avec un processus par Agent. Pour son mode d’exécution, voir [Couche applicative : catégories d’applications](app-layer.md).

> **Prévu :** La configuration de nœud comporte une section à part, `frame_services`, et les types du runtime incluent `FrameService`, réservés aux services de cadre qui pourront être installés séparément et tourner dans des conteneurs. Ce n’est pas encore activé : `FrameServiceInstanceConfig::new` renvoie simplement « non implémenté », et node-daemon ne traite pas cette section. En attendant, les services de cadre ne peuvent être livrés qu’avec le système.

## Installation, ordonnancement et exécution

De la construction jusqu’à l’appel, un service de cadre passe par les étapes suivantes :

1. Livré avec le système. Un service de cadre est un module de construction de `src/bucky_project.yaml`, installé dans `$BUCKYOS_ROOT/bin/<service>/` et mis à niveau avec le système.
2. Enregistré au premier démarrage. Au premier démarrage de la Zone, l’ordonnanceur, en mode d’amorçage, écrit la `services/<service>/spec` de chaque service système : les métadonnées du service (un AppDoc de type `service`), le nombre d’instances souhaité (actuellement toujours 1), le port principal, le chemin exposé `/kapi/<service>`, ainsi que les instances RDB, les buckets et le quota de stockage dont il a besoin. Pour les services qui ont des paramètres réglables, il écrit aussi des `services/<service>/settings` par défaut.
3. Placé. L’ordonnanceur choisit un nœud OOD ou Server dont l’état est Ready, et écrit l’instance dans `kernel.<service>` de `nodes/<node>/config`.
4. Démarré. À chaque tour, node-daemon sur ce nœud vérifie quels services doivent y tourner. Quand un service ne tourne pas, il signe un justificatif de connexion avec la clé privée de l’appareil local, le place dans la variable d’environnement `<SERVICE_NAME>_SESSION_TOKEN` (le nom du service en majuscules, avec `-` remplacé par `_`, par exemple `AICC_SESSION_TOKEN` ou `MSG_CENTER_SESSION_TOKEN`), puis lance le programme situé sous `$BUCKYOS_ROOT/bin/<service>/`. Si le processus s’arrête, il est relancé au tour suivant.
5. Signalé. Une fois connecté, le processus du service commence à écouter sur son port et écrit périodiquement ses informations d’instance (nœud, port, identifiant de processus, état de santé) dans `services/<service>/instances/<node>`. L’ordonnanceur regroupe les informations d’instance de tous les nœuds dans `services/<service>/info`, dont les appelants se servent pour trouver le service.

Les services de cadre tournent sur l’hôte sous l’utilisateur système de node-daemon (root sous Linux), sans isolation par conteneur. La politique d’autorisations limite ce à quoi ils peuvent accéder par les interfaces du système, pas ce que le processus peut faire sur l’hôte. C’est aussi pourquoi les services de cadre ne peuvent aujourd’hui provenir que de la distribution du système et ne peuvent pas être installés par des tiers.

## Ports et point d’entrée `/kapi/<service>`

Chaque service système écoute sur un port principal fixe. Les services de cadre utilisent la plage 4000–4999 (par exemple `4040` pour aicc et `4050` pour msg-center) ; les numéros de port sont définis dans les fichiers clients de `src/kernel/buckyos-api/`. Pour le port et le point d’entrée de chaque service, voir le tableau de [Services système par défaut](system-services.md) ; pour la table complète des ports, voir [Chemins et ports](../../sdk/fr/enterprise/paths-and-ports.md).

Les appelants ne doivent pas coder en dur les ports et les adresses des nœuds ; ils laissent le runtime (`BuckyOSRuntime` de `buckyos-api`) choisir une adresse d’après `services/<service>/info` :

- Si le service a une instance en cours d’exécution sur le nœud local : connexion directe à `http://127.0.0.1:<port>/kapi/<service>`, sans passer par la passerelle.
- Sinon : accès à la NodeGateway locale, `http://127.0.0.1:3180/kapi/<service>`, et la passerelle transmet la requête par un tunnel rtcp à un nœud qui a une instance. Même si la cible est sur le même réseau local, la requête passe par le tunnel chiffré.
- Les applications et les Agents qui tournent dans des conteneurs remplacent `127.0.0.1` par l’adresse de l’hôte donnée par la variable d’environnement `BUCKYOS_HOST_GATEWAY`.
- Les pages dans le navigateur et les clients hors de la Zone accèdent à `https://<zone-domain>/kapi/<service>`, routé par la ZoneGateway.

Le routage se fonde sur le nom de service qui suit `/kapi/` ; les noms de service doivent donc être uniques dans une Zone, et toutes les méthodes d’un même nom de service sont traitées par ce service.

## Identité et autorisations

L’identité d’un service de cadre est `system:<service_name>`, par exemple `system:aicc`. Au démarrage, il échange auprès de verify-hub le justificatif de connexion fourni par node-daemon contre un jeton de session, que le runtime renouvelle ensuite en arrière-plan. Il présente ce jeton quand il appelle d’autres services.

Les autorisations que la politique par défaut prévoit pour le groupe `frame` sont : lire la configuration globale et les informations des utilisateurs sous `boot/*` et `system/*` ; lire et écrire ses propres données sous `services/<service>/`, et seulement lire l’`info` des autres services ; gérer ses propres buckets, et téléverser des objets dans NamedStore et les y lire. Les autres autorisations sont écrites une par une, par exemple aiworkspace peut appeler AICC au nom de l’initiateur (`obj://aicc/on_behalf_of`). Le groupe `system` a toutes les autorisations, sauf sur les données liées à la sécurité (`security/*`) et quelques éléments interdits un par un.

Ces groupes ne contraignent pas aujourd’hui les services en cours d’exécution. La politique d’autorisations est assemblée à partir de la politique par défaut et de `system/rbac/policy`, générée par l’ordonnanceur ; l’ordonnanceur écrit une ligne `g, system:<service>, kernel` pour chaque service système dont la `services/<service>/spec` est enregistrée. La règle « tout autoriser » du groupe `kernel` vient avant les règles de `frame` et de `system`, et s’applique selon le principe « la première règle qui correspond décide du résultat ». Aujourd’hui, chaque service de cadre a donc en pratique les autorisations du groupe `kernel`, y compris la lecture et l’écriture de `security/*`. Pour la façon dont la politique est assemblée et dont les règles sont mises en correspondance, voir [Autorisations et confidentialité](permission-and-privacy.md).

En traitant une requête, un service de cadre doit vérifier l’appelant : d’abord valider le jeton de session, puis vérifier avec la politique d’autorisations. Chaque requête porte des identités de deux côtés, « quel utilisateur » et « à travers quelle application (ou quel service) », et elle n’est acceptée que si les deux côtés l’autorisent. Quand un utilisateur appelle msg-center à travers une application, l’utilisateur comme l’application doivent avoir l’autorisation.

## Conventions d’appel

Les services de cadre communiquent entre eux, et avec les applications, de la façon suivante :

- Les requêtes et les réponses utilisent kRPC : des requêtes JSON par HTTP POST, envoyées à `/kapi/<service>`. Le code Rust utilise les clients de `buckyos-api` (par exemple `aicc_client.rs` et `msg_center_client.rs`) ; le code TypeScript utilise le SDK fourni par buckyos-websdk.
- Les notifications de changement d’état passent par kevent, les messages qui exigent une remise fiable par kmsg, et les travaux de longue durée sont confiés à task-manager et enregistrés sous forme de tâche, dont l’appelant interroge ou attend le résultat. Attention : le point d’entrée HTTP de kevent n’exige pas de jeton de session et kmsg ne vérifie pas les autorisations de l’appelant ; ne comptez pas sur eux pour transmettre un contenu que seuls certains appelants doivent voir.
- En général, les services n’appellent pas les applications. Dans les rares cas où un service doit rappeler une application, comme le Hook d’un groupe auto-hébergé, l’application déclare sa propre interface HTTP, le service signe la requête avec une clé convenue entre les deux parties (HMAC-SHA256) et l’application vérifie la signature, sans avoir besoin du runtime de BuckyOS.
- Un service n’est pas chargé de démarrer les services dont il dépend. Quand une dépendance n’est pas disponible, l’appel échoue et l’appelant traite l’erreur ; c’est node-daemon qui garantit que les processus restent en vie.

Pour le détail de ces mécanismes, voir [Flux du noyau : kRPC de bout en bout](flow-krpc.md) et [Flux du noyau : kevent et kmsg](flow-kevent-kmsg.md).

## Où vont les données

- Paramètres : les paramètres réglables par les utilisateurs vont dans `services/<service>/settings` de system-config ; les informations d’instance que le service signale lui-même sont dans `services/<service>/instances/<node>`.
- Données structurées : déclarez des instances RDB dans `services/<service>/spec`. Le runtime du processus du service (`rdb_mgr`) calcule l’emplacement du fichier de base à partir de la partition déclarée ; le service ne décide pas lui-même où se trouve sa base. La partition par défaut `user_data` est dans `$BUCKYOS_ROOT/data/<service>/`, où la plupart des services conservent leurs données principales.
- Contenu des objets et des fichiers : déclarez des buckets et un quota de stockage dans la spec ; le contenu est stocké dans NamedStore et géré par nfs-server.
- Répertoires locaux : `buckyos-kit` définit trois répertoires, `$BUCKYOS_ROOT/data/srv/<service>/` (les données persistantes du service), `data/var/<service>/` (données d’exécution, comme les sessions de connexion) et `data/cache/<service>/` (caches reconstructibles) ; les journaux sont sous `$BUCKYOS_ROOT/logs/`.

Pour le détail du stockage, voir [Noyau : RDB, DFS et NamedStore](kernel-storage.md) ; pour savoir quelles données doivent être sauvegardées, voir [Données essentielles, sauvegarde et restauration](../../sdk/fr/enterprise/backup-and-key-data.md).

## Implémentation

- `src/frame/` : code source des services de cadre
- `src/bucky_project.yaml` : modules de construction et emplacement d’installation `bin/<service>/`
- `src/kernel/scheduler/src/system_config_builder.rs` : enregistre la `services/<service>/spec` de chaque service système à l’amorçage (`build_kernel_service_spec`)
- `src/kernel/scheduler/src/service.rs` : écrit les instances de service dans les configurations de nœud et génère `services/<service>/info`
- `src/kernel/scheduler/src/scheduler.rs` : filtrage des nœuds (`filter_node_for_instance`)
- `src/kernel/node_daemon/src/kernel_mgr.rs` : démarre les services système et génère les justificatifs de connexion
- `src/kernel/node_daemon/src/service_pkg.rs` : démarrage, arrêt et vérification d’état des processus des services système
- `src/kernel/node_daemon/src/node_daemon.rs` : la boucle de convergence de `node_main`, et `frame_services`, pas encore activé
- `src/kernel/buckyos-api/src/app_mgr.rs` : `KernelServiceSpec`, `FrameServiceInstanceConfig`, `ServiceInstanceReportInfo`, `ServiceInfo`
- `src/kernel/buckyos-api/src/control_panel.rs` : `NodeConfig`
- `src/kernel/buckyos-api/src/runtime.rs` : le type de runtime `BuckyOSRuntimeType`, le signalement des instances, `get_kernel_service_url`
- `src/kernel/buckyos-api/src/lib.rs` : `get_service_session_token_env_key`
- `src/kernel/buckyos-api/src/rbac_config.rs` : la politique d’autorisations par défaut et les groupes `kernel`, `system` et `frame`
- `src/kernel/buckyos-api/src/*_client.rs` : les clients Rust des services système, et les constantes de port qu’ils contiennent
- `src/kernel/buckyos-api/src/group_hook.rs` : signature des requêtes des Hooks de groupes auto-hébergés
- `src/kernel/buckyos-api/src/rdb_mgr.rs` : déclaration des instances RDB et emplacement des fichiers de base
- `src/kernel/scheduler/src/system_config_agent.rs` : range les services système dans le groupe `kernel` lors de la génération de la politique d’autorisations
- `src/buckyos-kit/src/path.rs` du dépôt buckyos-base : conventions des répertoires de données des services

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Vue d’ensemble et différences de conception](../../design/arch/01_overview.md)
- [Installation et mise à niveau des services](../../design/arch/05_delivery_pkg_system.md)
- [API Runtime](../../design/arch/08_api_runtime.md)
- [Identité et autorisations](../../design/arch/07_identity_and_rbac.md)
