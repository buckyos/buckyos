<!-- source: doc/zh_CN/system-services.md blob: 27de8766cf9ce351b3a6872da5b30a4430a22750 -->
# Services système par défaut

Dans une Zone qui vient d’être activée, outre le noyau, une bonne dizaine de services système tournent par défaut : control-panel, qui gère les utilisateurs et les applications ; le service de fichiers nfs-server ; le centre de messages msg-center ; le point d’entrée des appels d’IA AICC ; etc. Le bureau BuckyOS ouvert dans un navigateur, et les interfaces « Fichiers », « MessageHub » et « Centre IA » qu’il contient, reposent tous sur ces services.

Cet article présente ces services un par un : ce qu’ils font, par où les atteindre (nom de service, chemin de passerelle, port, interface du bureau), où se trouvent leurs données, et quelles commandes permettent de les consulter ou de les manipuler. Il s’adresse aux ingénieurs, développeurs et exploitants qui découvrent BuckyOS. Après l’avoir lu, vous saurez rattacher une interface du bureau, un nom de service dans un journal ou un répertoire sur le disque à un service précis.

Les services du noyau (system-config, l’ordonnanceur, node-daemon, verify-hub, etc.) ne sont listés que dans un tableau résumé ; pour les détails, voir l’article du noyau consacré à chacun. Les limites et les conventions communes de la couche des services de cadre (comment les services se connectent, comment ils déclarent leurs données, ce à quoi ils ont accès) sont décrites dans [Services de cadre](frame-services.md) et ne sont pas reprises ici.

## Vue d’ensemble

### Ce qui compte comme « service par défaut »

Au premier démarrage d’une Zone (un cloud logique formé d’un ensemble d’appareils appartenant à l’utilisateur), l’ordonnanceur génère le contenu initial de system-config (la source de vérité KV de la Zone) à partir des paramètres de démarrage. Ce contenu comprend les specs de 13 services, chacune écrite sous `services/<nom du service>/spec` :

`verify-hub`, `scheduler`, `task-manager`, `kmsg`, `repo-service`, `aicc`, `msg-center`, `nfs-server`, `aiworkspace`, `homestation`, `local-models`, `workflow`, `control-panel`.

Dans cet article, « services par défaut » désigne ces 13 services, plus quelques processus du noyau qui n’ont pas besoin de spec et tournent toujours (system-config, node-daemon, cyfs-gateway). Deux autres sortes d’éléments sont fournies avec le système, mais sous une autre forme :

- Le runtime d’Agent OpenDAN n’est pas un service global : chaque Agent est une application construite à partir d’un modèle, et chacun exécute son propre processus OpenDAN.
- Les applications préinstallées (l’éditeur de texte et le test du système) et le modèle d’Agent Jarvis sont enregistrés dans `system/install_settings`, et control-panel les installe selon le processus normal d’installation des applications.

### Comment les services sont lancés

Ces 13 services suivent le même chemin de déploiement :

1. La spec est écrite sous `services/<nom du service>/spec`. Elles sont toutes de type `KernelServiceSpec`, et chaque service attend 1 instance. La spec déclare le port, le chemin externe (par défaut `/kapi/<nom du service>`), ainsi que les instances RDB et les buckets que le service utilise.
2. L’ordonnanceur choisit un nœud pour le service (il ne considère que les OOD et les nœuds de type serveur à l’état prêt ; l’OOD est le nœud qui héberge les services centraux) et l’écrit dans la table `kernel` de la configuration de nœud `nodes/<nœud>/config` de ce nœud.
3. Le node-daemon du nœud lit la configuration de nœud et démarre le programme correspondant depuis `$BUCKYOS_ROOT/bin/<nom du service>/` comme processus de l’hôte. Une fois démarré, le service écrit périodiquement l’état de son instance (nœud, port) dans `services/<nom du service>/instances/<nœud>`.
4. L’ordonnanceur rassemble les instances de tous les nœuds, écrit le résultat de la découverte de services `services/<nom du service>/info`, et met à jour les tables de routage des passerelles de chaque nœud.

Les services de cadre sous `src/frame/` sont donc aujourd’hui enregistrés dans la table `kernel` de la configuration de nœud, comme les services du noyau, et tournent comme processus de l’hôte. Dans la politique d’autorisations `system/rbac/policy` générée par l’ordonnanceur, ces 13 services appartiennent tous au groupe `kernel`. Pour la façon dont l’ordonnanceur dérive ces configurations, voir [Noyau : ordonnanceur](kernel-scheduler.md) ; pour l’ordre de démarrage, voir [Flux du noyau : amorçage](flow-boot.md) ; pour les groupes d’autorisations, voir [Autorisations et confidentialité](permission-and-privacy.md).

### Comment accéder à un service

Les navigateurs et les applications ne se connectent pas directement au port d’un service : ils passent par une passerelle. Les navigateurs accèdent à la ZoneGateway (le point d’entrée externe de la Zone, `80` / `443`) ; les processus d’un nœud et les applications en conteneur accèdent à la NodeGateway locale (`127.0.0.1:3180`). Entre services système, une cible située sur le même nœud est atteinte directement sur son port ; sinon l’appel passe lui aussi par la NodeGateway. La passerelle trouve le service cible de deux façons :

- Le chemin `/kapi/<nom du service>` : tout le trafic kRPC (le protocole RPC entre services système) emprunte ce chemin, disponible sous n’importe quel sous-domaine de la Zone. La passerelle cherche le nom du service dans la table de découverte de services et transfère vers un port local, ou vers un autre nœud par un tunnel rtcp.
- Quelques services occupent aussi des chemins ou des sous-domaines au niveau de la Zone, par exemple le protocole de fichiers `/nfs/v1/*`, le protocole de publication `/home/*` et le domaine de partage `share.<zone>`. Les sections ci-dessous les énumèrent un par un.

Les ports des services sont internes au nœud et n’ont pas besoin d’être ouverts vers l’extérieur. `nfs-server`, `aiworkspace` et `local-models` n’écoutent que sur `127.0.0.1` ; les autres services écoutent actuellement sur toutes les adresses. Pour la liste complète des ports et les recommandations de pare-feu, voir [Chemins et ports](../../sdk/fr/enterprise/paths-and-ports.md) ; pour le détail du routage de la passerelle, voir [Noyau : cyfs-gateway](kernel-gateway.md).

La plupart des services vérifient d’abord, à chaque requête, le jeton de session émis par verify-hub, puis l’autorisent selon la politique d’autorisations. Il y a deux exceptions : le point d’entrée HTTP de kevent `/kapi/kevent/*` n’exige pas de jeton, et kmsg ne vérifie ni le jeton ni les autorisations de l’appelant. Voir [kevent et kmsg](flow-kevent-kmsg.md).

### Tableau récapitulatif

| Nom du service | Source | Port | Entrée de passerelle | Interface du bureau | Répertoire des journaux |
| --- | --- | --- | --- | --- | --- |
| `control-panel` | `src/frame/control_panel/` | 4020 | `/kapi/control-panel`, chemins SSO, racine `<zone>`, sous-domaines `www.` `sys.` `homestation.` `messagehub.` | Le bureau lui-même ; Paramètres, Utilisateurs et agents, Service d’applications, Diagnostic | `control-panel` |
| `repo-service` | `src/frame/repo_service/` | 4000 | `/kapi/repo-service` | Publication dans Service d’applications | `repo_service` |
| `task-manager` | `src/kernel/task_manager/` | 3380 | `/kapi/task-manager`, `/kapi/task-dispatcher` | Centre des tâches | `task_manager` |
| `workflow` | `src/kernel/workflow/` | 4070 | `/kapi/workflow` | Flux de travail | `workflow` |
| `nfs-server` | `src/frame/nfs_server/` | 4110 | `/kapi/nfs-server`, `/nfs/v1/*`, `/ndm/*`, `/bucket/*`, `/s3/*`, `/ndn/*`, sous-domaines `share.` `s3.` | Fichiers, Aperçu, Mon contenu | `nfs_server` |
| `msg-center` | `src/frame/msg_center/` | 4050 | `/kapi/msg-center` | MessageHub, Mon réseau | `msg_center` |
| `homestation` | `src/frame/homestation/` | 4130 | `/kapi/homestation`, `/home/*` | HomeStation | `homestation` |
| `aicc` | `src/frame/aicc/` | 4040 | `/kapi/aicc`, `/kapi/aicc/openai/v1` | Centre IA | `aicc` |
| `local-models` | `src/frame/local_models/` | 4140 | `/kapi/local-models`, `/kapi/local-models/v1` | Modèles locaux du Centre IA | `local_models`, `model_runtime` |
| `aiworkspace` | `src/frame/aiworkspace/` | 4120 | `/kapi/aiworkspace`, sous-domaines `aiws-<espace de travail>.` | AI Workspace | `aiworkspace` |
| `kmsg` | `src/kernel/kmsg/` | 4030 | `/kapi/kmsg` | Aucune | `kmsg` |
| `scheduler` | `src/kernel/scheduler/` | 3400 | `/kapi/scheduler` | Aucune | `scheduler` |
| `verify-hub` | `src/kernel/verify_hub/` | 3300 | `/kapi/verify-hub` | Page de connexion | `verify_hub` |

Le « répertoire des journaux » est le nom du répertoire sous `$BUCKYOS_ROOT/logs/`, et aussi la valeur de l’option `--service` de `buckyos log`. Il reprend le nom du programme, qui n’est pas toujours identique au nom du service ; par exemple, les journaux de `msg-center` sont dans `msg_center/`.

## Services du noyau (résumé)

Le noyau est l’ensemble des services et des bibliothèques qui doivent fonctionner avant le démarrage de la Zone. Seuls leurs points d’entrée et l’emplacement de leurs données sont listés ici.

| Service | Ce qu’il fait | Entrée et port | Données | Détails |
| --- | --- | --- | --- | --- |
| system-config | La source de vérité KV de la Zone : utilisateurs, appareils, services, autorisations et résultats d’ordonnancement y sont tous écrits | 3200, `/kapi/system_config` ; chemins de résolution des documents DID `/1.0/identifiers/*`, `/.well-known/*` | `local/system_config/` | [Noyau : system-config](kernel-system-config.md) |
| scheduler (ordonnanceur) | Lit l’état actuel dans system-config, en dérive les configurations de nœud, les informations de service, les autorisations et la configuration des passerelles, puis les réécrit | 3400, `/kapi/scheduler` | Ne conserve aucune donnée propre ; tous les résultats sont dans system-config | [Noyau : ordonnanceur](kernel-scheduler.md), [Ce qui fait tourner l’ordonnanceur](flow-scheduler-loop.md) |
| node-daemon | Le processus de convergence de chaque nœud : lit la configuration de nœud de ce nœud et démarre ou arrête services, applications et conteneurs. Il héberge aussi le kevent local (notifications d’événements du noyau, 3181 et 3183, chemin de passerelle `/kapi/kevent/*`) et le Node Executor (l’exécutant de commandes du nœud, 3184, n’écoute qu’en local, ouvert seulement s’il est activé dans les paramètres du nœud). Avant l’activation, il sert la page d’activation (3182) | Pas de service kRPC | `local/node_daemon/` | [Amorçage](flow-boot.md), [kevent et kmsg](flow-kevent-kmsg.md) |
| verify-hub | Connexion unifiée ; émet et vérifie les jetons de session | 3300, `/kapi/verify-hub` | `data/var/verify-hub/sessions.db` | [Autorisations et confidentialité](permission-and-privacy.md) |
| cyfs-gateway | La passerelle de la Zone et des nœuds : ZoneGateway (80 / 443), NodeGateway (3180), tunnels rtcp (2980) | Voir à gauche | Configuration dans `etc/` (`boot_gateway.yaml`, etc.) ; certificats et autres dans `data/var/cyfs_gateway/` | [Noyau : cyfs-gateway](kernel-gateway.md), [rtcp](rtcp.md) |
| kmsg | La file de messages fiable du noyau | 4030, `/kapi/kmsg` | `local/kmsg/` | [kevent et kmsg](flow-kevent-kmsg.md) |

system-config, node-daemon et cyfs-gateway ne font pas partie de ces 13 specs de service : node-daemon est démarré par le système d’exploitation hôte, et system-config et cyfs-gateway sont lancés directement par node-daemon pendant l’amorçage. Ils sont la condition préalable à l’ordonnancement des autres services.

## Services de cadre et autres services système

Les services par défaut extérieurs au noyau sont présentés un par un ci-dessous. Les sources de task-manager et de workflow sont dans `src/kernel/`, les autres dans `src/frame/`.

Les « Données » de chaque section suivent les catégories de [Noyau : RDB, DFS et NamedStore](kernel-storage.md) :

- Instance RDB : la base de données relationnelle du service. La partition `user_data` du service est dans `$BUCKYOS_ROOT/data/<nom du service>/`, sa partition `local` dans `$BUCKYOS_ROOT/local/<nom du service>/`.
- Bucket : l’espace de noms dans lequel le service conserve ses objets ; il décide aussi combien de temps les objets sont gardés. L’identifiant d’un bucket au niveau utilisateur est `user/<nom du service>/<utilisateur>/<nom du bucket>`, celui d’un bucket au niveau de la Zone `zone/<nom du service>/_/<nom du bucket>` ; le contenu lui-même est dans le NamedStore du nœud (le stockage qui conserve les objets nommés par identifiant d’objet).
- Paramètres : `services/<nom du service>/settings`, dans system-config.

Tous les chemins relatifs ci-dessous sont sous `$BUCKYOS_ROOT`.

### control-panel : le point d’entrée de gestion des utilisateurs, des appareils, des applications et des Agents

control-panel est le service de gestion des ressources de la Zone ; toutes les opérations d’écriture sur les utilisateurs, les appareils, les applications et les Agents passent par lui. Une écriture logique doit souvent modifier plusieurs clés de system-config dans une même transaction (par exemple, créer un utilisateur écrit à la fois `users/<uid>/settings`, `doc`, `key` et `profile`). En la regroupant dans un service, les clients n’ont pas à assembler chacun la transaction. Quand il accède à des chemins protégés, il utilise le jeton de l’appelant lui-même, si bien que les autorisations sont toujours jugées par rapport à l’appelant.

Il est aussi chargé de : l’installation, la mise à niveau, la désinstallation, le démarrage et l’arrêt des applications (chaque installation est une tâche reprenable dans task-manager), et la création d’Agents à partir de modèles ; les méthodes `auth.*` derrière la page de connexion et les rappels de l’authentification unique (SSO) ; l’hébergement du bureau (interface web) et l’enregistrement de l’état du bureau de chaque utilisateur ; le choix des paquets d’outils d’extension (ffmpeg, pandoc, Python, etc.) activés par l’administrateur ; les diagnostics en lecture seule (état du système, passerelle, conteneurs, journaux, paquets de diagnostic) ; l’installation des applications préinstallées après le démarrage du système.

Points d’entrée :

- kRPC : `/kapi/control-panel`, port 4020. Les méthodes sont groupées par domaine, par exemple `user.*`, `user_group.*`, `agent.*`, `apps.*`, `auth.*`, `sso.*`, `system.*`, `ext_tools.*`, `zone.*`.
- Chemins SSO : `/sso_callback`, `/sso_refresh`, `/sso_logout`, `/sso/oauth/*`, `/sso/did_start`, `/sso/did_callback`. La passerelle transmet toujours ces chemins à control-panel.
- Pages web statiques : le bureau est sous `/`, ses fichiers dans `bin/control-panel/web/`. La passerelle confie à control-panel le domaine racine de la Zone `<zone>`, ainsi que `www.<zone>`, `sys.<zone>`, `homestation.<zone>` et `messagehub.<zone>` ; il y renvoie la page du bureau. La correspondance du domaine racine est écrite dans le raccourci `_` de `services/gateway/settings`.

Données :

- Les données principales sont dans system-config : `users/<uid>/*` (utilisateurs, état du bureau, specs des applications, Agents), ainsi que les enregistrements propres à control-panel `services/control_panel/*` (invitations d’utilisateurs, sources de connexion externes, modifications d’applications, etc.). Il n’a pas d’instance RDB.
- Fichiers locaux : l’état de la connexion par compte externe (OAuth) dans `data/var/control-panel/oauth.sqlite`, le cache de l’abonnement de configuration dans `data/var/control-panel/config_feed/` ; le dossier de bureau de l’utilisateur `data/home/<utilisateur>/Desktop/`, dont les raccourcis (`.lnk`) et les widgets (`.widget`) sont écrits par control-panel.
- Buckets : `user/control-panel/<utilisateur>/wallpapers` (fonds d’écran du bureau) ; au niveau de la Zone, `packages` et `package_objects` (paquets et objets de métadonnées des applications installées), `agent_templates` (modèles d’Agent installés en ligne de commande) et `pikg_staging` (paquets mis en attente avant installation, conservés 1 jour).

Ligne de commande : `buckyos app` (applications), `buckyos agent` (Agents), `buckyos runtime` (environnements d’exécution des Agents), `buckyos ext-tools` (outils d’extension), `buckyos executor` (appareils légers et exécutants), `buckyos log` (journaux du système), `buckyos diagnostic` (paquets de diagnostic) et `buckyos system` (état et version du système) reçoivent tous leur réponse de control-panel.

### repo-service : le dépôt de paquets de cette Zone

repo-service est le nœud local de la Zone dans le Content Network (le réseau de publication, de collecte et de diffusion des contenus). Il enregistre quels objets nommés cette Zone connaît (collectés), lesquels elle détient effectivement (épinglés), ainsi que les preuves de provenance, de collecte, de téléchargement et d’installation de chaque contenu. Il ne tient que des enregistrements locaux et ne s’occupe pas du transfert réseau.

Son usage le plus direct aujourd’hui est l’« étagère » : l’administrateur dépose ses propres paquets `.pikg` (le format de paquet de BuckyOS) dans le Repo de cette Zone, pour l’installation d’applications et l’activation d’outils d’extension. Quand le DID de l’application est un nom de cette Zone, la mise en rayon publie aussi le DID de l’application : control-panel signe l’AppDoc avec la clé de l’OOD de la Zone et l’enregistre auprès du résolveur DID de cette Zone, pour que les autres Zones puissent vérifier qui a publié un paquet de cette application. Retirer un paquet de l’étagère ne fait que le désépingler ; cela n’affecte ni les copies déjà installées ni le DID de l’application.

- Entrée : `/kapi/repo-service`, port 4000. Les méthodes incluent `store`, `collect`, `pin`, `unpin`, `add_proof`, `resolve`, `list`, `serve`, etc.
- Données : instance RDB `repo-service-main` (`data/repo-service/repo-service-main.db`) ; le contenu épinglé lui-même est retenu par le bucket de Zone `zone/repo-service/_/packages`.
- Interface : les paquets sont publiés et retirés dans le Service d’applications du bureau, qui écrit dans repo-service par l’intermédiaire de control-panel.
- Ligne de commande : `buckyos app publish`, `app published`, `app unpublish` (l’étagère) ; `buckyos ext-tools import` (dépose un paquet d’outils d’extension construit dans le Repo).

### task-manager : des tâches unifiées

Installer une application, un Agent qui traite un tour de conversation, une exécution de workflow, une notification qui attend la confirmation de l’utilisateur : tout cela est du travail asynchrone. task-manager leur offre une même abstraction, la Task : de son acceptation à son achèvement, un travail reste toujours le même objet, et son identifiant ne change pas lorsqu’il change d’exécutant, attend une autorisation ou est mis en pause. Les interfaces et la ligne de commande peuvent donc lister, attendre, annuler et relancer toutes sortes de travaux de la même manière.

Le même processus héberge aussi le centre de distribution des tâches (Task Dispatch Center) : les exécutants déclarent à l’avance les types de tâches qu’ils savent traiter, et le centre de distribution leur remet activement les tâches selon ces déclarations (d’abord offer, puis activate). Les exécutants n’interrogent pas en boucle et ne s’arrachent pas les tâches.

- Entrée : `/kapi/task-manager` (tâches) et `/kapi/task-dispatcher` (distribution), tous deux sur le port 3380. Les changements de tâches émettent des kevents (`/obj/taskmgr/<task_id>/changed`, etc.), mais les événements ne servent qu’à accélérer ; c’est la base de données qui fait foi.
- Données : l’instance RDB `task-mgr-main` a deux partitions, séparées selon le domaine de stockage de la tâche : les tâches des utilisateurs sont dans `data/task-manager/task-mgr-main.db`, les tâches système dans `local/task-manager/task-mgr-main.db`, et un arbre de tâches ne se trouve que dans une seule partition. L’instance RDB du centre de distribution `task-dispatcher-main` est dans `local/task-manager/task-dispatcher-main.db`.
- Interface : le Centre des tâches du bureau (`/taskcenter`).
- Ligne de commande : `buckyos task list`, `task get`, `task wait`, `task cancel`, `task retry`.

### workflow : l’orchestration des workflows

workflow est un orchestrateur : donnez-lui une définition de workflow (un modèle écrit dans un DSL) et une entrée, il crée un Run et le fait avancer étape par étape selon les dépendances. Les capacités concrètes sont appelées dans d’autres services par des adaptateurs (comme `service::aicc.*`) ; chaque Run et ses étapes sont synchronisés en un arbre de tâches dans task-manager, et ce sont les tâches qui font foi pour l’état et les erreurs.

Le service intègre deux définitions système en lecture seule, `media.understand` et `media.page`. Les Agents utilisent `media.understand` pour comprendre un fichier multimédia : il examine le fichier au regard du modèle auquel il est destiné et renvoie soit un fichier que le modèle accepte (l’original, une image réduite, un enregistrement converti, une transcription, un PDF tiré d’un document Office), soit un dossier (les pages d’un PDF en texte et en images, un long enregistrement transcrit par segments, une vidéo sous forme de parole transcrite et d’images). `media.page` convertit des pages web en PDF ou en images. Les résultats sont mis en cache par étape, si bien qu’une même conversion n’est faite qu’une fois.

workflow gère aussi les tâches planifiées (`cron`, `once`, `run_every`) : à chaque déclenchement, il crée une tâche enfant sous la tâche racine de la planification et la confie au service propriétaire de ce type de tâche ; les planifications et les enregistrements de déclenchement sont tous conservés dans task-manager.

- Entrée : `/kapi/workflow`, port 4070.
- Données : `data/srv/workflow/workflow.db` (index du cache des étapes, génération de démarrage du service, enregistrements des exécutions en cours) ; les buckets `zone/workflow/_/artifacts` (produits de conversion, conservés 30 jours) et `zone/workflow/_/scratch` (entrées figées au moment de l’exécution, conservées 7 jours) ; les objets fonction et les objets résultat sont dans NamedStore.
- Interface : le Flux de travail du bureau.
- Ligne de commande : pas de sous-commande dédiée. L’état d’un Run peut être consulté avec `buckyos task`.

> **Prévu (partiellement implémenté) :** La conception exige que les définitions de workflow, les sorties des nœuds d’un Run et les flux d’événements soient persistés, afin que le service reprenne les Runs inachevés à partir des données persistées après un redémarrage. Actuellement, seuls l’index du cache des étapes et les enregistrements d’exécution sont écrits dans `workflow.db`, et les tâches planifiées sont conservées dans task-manager ; les définitions soumises par les utilisateurs et les flux d’événements des Runs ne sont gardés qu’en mémoire du processus et sont perdus au redémarrage du service. Les définitions système sont rechargées à chaque démarrage.

### nfs-server : fichiers et objets

nfs-server est le service de fichiers de la Zone. Par NFSP (NamedFileSystem Protocol, le protocole de fichiers de BuckyOS), il expose `$BUCKYOS_ROOT/data/` comme `cyfs:///` : chaque répertoire visible de premier niveau sous `data/` (`home/`, `srv/`, etc.) est une racine d’export. Chaque requête fait d’abord vérifier le jeton de session de l’appelant, puis est autorisée selon le contrôle d’accès du chemin : le propriétaire de la Zone a toutes les autorisations, chaque utilisateur gère son propre `home/<user_id>`, les autres chemins dépendent des enregistrements d’autorisation, et l’accès anonyme ne va qu’aux contenus publics.

En plus des fichiers, nfs-server héberge aussi le plan de données des objets :

- Téléversement : les fichiers et répertoires sont téléversés par `/ndm/*`, et le résultat est un ensemble d’objets nommés.
- Buckets : il gère les buckets de tous les services et de toutes les applications, avec les méthodes `bucket.*`, le plan de données `/bucket/v1/<bucket_id>/<key>` et l’interface compatible S3 (`https://<zone>/s3` ou `https://s3.<zone>`).
- Lecture entre Zones : `/ndn/<obj_id>` lit en lecture seule par identifiant d’objet, pour les contenus publics et les partages qui portent un jeton.
- Liens de partage : les méthodes `share.*` ; les liens sont sous `share.<zone>/s/<token>`.
- Les rendus d’aperçu et les vignettes, et la récupération périodique des objets qu’aucun bucket ni aucun bail ne retient.

Points d’entrée : `/kapi/nfs-server` (kRPC), ainsi que les chemins au niveau de la Zone `/nfs/v1/*`, `/ndm/*`, `/bucket/*`, `/s3/*`, `/ndn/*`, `/kapi/dfs/*`, et les sous-domaines `share.<zone>` et `s3.<zone>`. Le service n’écoute que sur `127.0.0.1:4110`. NFSP et `/ndn/` sont des protocoles généraux entre Zones, c’est pourquoi ils ne sont pas placés sous `/kapi/<nom du service>`.

Données :

- `data/.fsdb/` : la base de métadonnées des fichiers, les tâches de copie, les sessions de téléversement et le répertoire de préparation. Son nom commence par `.`, il n’apparaît donc pas dans les répertoires exportés.
- Instance RDB `bucket-index` (`data/nfs-server/bucket-index.db`) : l’index de tous les buckets de la Zone.
- Buckets de Zone : `shares` (instantanés des partages), `preview-cache` (rendus d’aperçu), `public-objects` (objets publics), `public-cache` (contenus publics d’ailleurs mis en cache, évictables à tout moment).
- Paramètres : `services/nfs-server/settings`.

Interface : Fichiers, Aperçu et Mon contenu (vos propres partages) dans le bureau ; la page Stockage des Paramètres peut déclencher immédiatement une récupération.

Ligne de commande : `buckyos bucket` (lecture et écriture des buckets, clés S3), `buckyos share` (liens de partage).

### msg-center : le centre de messages

msg-center est un système de messagerie personnelle à stockage et retransmission, adressé par DID (identifiant décentralisé). Il ressemble davantage à un courrier électronique amélioré pour les serveurs personnels et les Agents qu’à un serveur de messagerie instantanée. La fiabilité passe avant le débit : un message est d’abord persisté comme objet immuable, puis remis selon des règles déterminées ; les échecs peuvent être retentés, et après un redémarrage ou une coupure réseau le système reprend à partir de l’état persisté. Les connexions en ligne et les notifications d’événements ne sont que des signaux d’accélération.

Ses responsabilités comprennent :

- Les boîtes de réception, les boîtes d’envoi et les files de remise, y compris la remise vers d’autres Zones. Les « conversations » visibles dans l’interface sont des vues dérivées de ces enregistrements et peuvent être reconstruites à tout moment.
- Les contacts et les demandes d’ami.
- Les groupes : les groupes auto-hébergés, hébergés par la Zone du propriétaire du groupe.
- Les notifications système : les autres services envoient des notifications aux utilisateurs avec `notify.*` ; une notification qui attend une réponse de l’utilisateur est en même temps une tâche dans task-manager.
- Les canaux de messages externes : par exemple le tunnel Telegram, configuré par `telegram_tunnel` dans `services/msg-center/settings`.

Entrée : `/kapi/msg-center`, port 4050. Les groupes de méthodes incluent `msg.*`, `contact.*`, `group.*`, `notify.*`, etc. Pour le sous-domaine `messagehub.<zone>`, control-panel renvoie la page du bureau ; il sert d’origine distincte pour MessageHub, par exemple `/messagehub/guest`, où arrivent les invités par un lien de partage.

Données :

- Instance RDB `msg-center-main` (`data/msg-center/msg-center-main.db`) : enregistrements des boîtes aux lettres, enregistrements de remise, contacts, groupes et divers index.
- Buckets : `zone/msg-center/_/messages` (objets message), `zone/msg-center/_/attachments` (pièces jointes), `user/msg-center/<utilisateur>/collected` (pièces jointes conservées par l’utilisateur).

Interface : MessageHub (`/messagehub`) et Mon réseau (contacts, amis, groupes) dans le bureau.

Ligne de commande : `buckyos` n’a pas de sous-commande dédiée.

Pour développer des extensions de groupe auto-hébergé, voir [Extensions de groupe auto-hébergé](../../sdk/fr/app-self-host-group.md).

### homestation : page d’accueil personnelle et fil d’information

homestation est le backend de HomeStation : le flux de publication, la boîte de réception des remises et la chaîne de lecture de chaque utilisateur. Un seul service sert tous les utilisateurs de la Zone. Chaque utilisateur a sa propre page d’accueil `https://<zone>/home/<user>`, où il publie des contenus et suit d’autres éditeurs (des utilisateurs d’une autre Zone, ou des sources RSS et web) ; les contenus reçus sont filtrés vers une liste de lecture. La Zone a en plus une liste agrégée `/home/~zone`. Il signe pour tous les utilisateurs avec la clé d’appareil de l’OOD, et lit les contacts des utilisateurs dans msg-center.

- Entrée : le chemin de protocole au niveau de la Zone `/home/*` (pages d’accueil, flux de publication, entrées, objets, commentaires, point de remise), authentifié par le service lui-même ; les appels kRPC de l’utilisateur lui-même passent par `/kapi/homestation` (les méthodes `portal.*` sont ouvertes à tous). Port 4130.
- Données : instance RDB `homestation-main` (`data/homestation/homestation-main.db`), une seule base partagée par tous les utilisateurs ; chaque utilisateur a un ensemble de buckets `user/homestation/<utilisateur>/<nom du bucket>`, qui conservent les contenus publiés, les copies des contenus suivis, les fichiers dérivés, les téléversements non publiés (`scratch`, conservés 7 jours) et la bibliothèque de sources de lecture entretenue par l’Agent (`spider`) ; paramètres `services/homestation/settings`.
- Interface : HomeStation dans le bureau (`/homestation`) ; `homestation.<zone>` ouvre le fil par défaut de la Zone dans le bureau.
- Ligne de commande : `buckyos` n’a pas de sous-commande dédiée.

### aicc : le point d’entrée des appels d’IA

AICC (AI Compute Center) est le point d’entrée unifié des appels d’IA de la Zone. Les applications et les Agents appellent AICC par « cas d’usage » (comme `llm.summarize` ou `embedding.text`) ; AICC choisit le fournisseur (le prestataire qui sert les appels de modèles, service cloud ou modèle local) et le modèle, exécute la requête, normalise le résultat, enregistre l’utilisation et la facture en crédits IA. Quelques comportements à connaître d’abord :

- La correspondance entre cas d’usage et modèle est fixée par la table des cas d’usage, réglable à trois niveaux : Zone, groupe de routage et utilisateur. Quand un appel échoue, il ne change par défaut ni de modèle ni de fournisseur ; il ne bascule qu’une fois, et seulement si le cas d’usage a une politique « Si indisponible ».
- En plus de kRPC, AICC offre une interface compatible OpenAI `/kapi/aicc/openai/v1` (`/chat/completions`, `/models`, `/embeddings`), authentifiée par des jetons d’API commençant par `bkai_`, pour les logiciels qui ne connaissent pas BuckyOS ou pour l’AICC d’une autre Zone.
- Les métadonnées des modèles, des fournisseurs, etc. viennent d’un abonnement de configuration signé : le système en préinstalle un, auquel s’ajoutent les sources d’abonnement et les paramètres locaux, et le résultat est mis en cache dans `data/aicc/config_feed/`.

Entrée : `/kapi/aicc`, port 4040.

Données :

- Instance RDB `aicc-usage-log` (`data/aicc/aicc-usage-log.db`) : événements d’utilisation, enregistrements d’exécution, comptes et mouvements de crédits, politiques, groupes de routage, prix, jetons d’API, voix personnelles.
- Buckets par utilisateur `user/aicc/<utilisateur>/outputs` (fichiers générés, conservés 7 jours) et `inputs` (ressources jointes aux requêtes, conservées 1 jour).
- Paramètres `services/aicc/settings` : instances de fournisseurs, routage, etc.

Interface : le Centre IA du bureau (pages « Fournisseurs », « Modèles », « Gestion du routage », « Cas d’usage », « Utilisation », « Politiques de quota », « Crédits IA », « Grille tarifaire », entre autres).

Ligne de commande : `buckyos ai`, avec notamment `ai providers`, `ai routing`, `ai usecase`, `ai usage`, `ai credit`, `ai token`.

Pour la place d’AICC dans l’AI OS, voir [Présentation de l’AI OS](aios-overview.md).

### local-models : les modèles locaux

local-models permet à la Zone de faire tourner des modèles sur son propre matériel. Un modèle local se compose de deux parties :

- Le modèle de poids (une variante de quantification d’un modèle) est une App standard de type `model`, installée et désinstallée comme les autres applications.
- Le moteur d’inférence (`llama-server` de llama.cpp, plus mlx sur Apple Silicon) est fourni par le paquet d’outils d’extension `ext-model-loader`, téléchargé seulement quand un nœud en a besoin.

Une instance d’App de modèle est « un processus de moteur plus des poids » sur un nœud donné. Elle occupe une réservation dans le pool de mémoire de ce nœud ; l’ordonnanceur l’attribue et node-daemon la démarre. Le service local-models gère lui-même le catalogue et les paramètres d’exécution des modèles installés, le chargement à la demande et l’arrêt en cas d’inactivité, ainsi que le point d’entrée d’inférence : quand un modèle ne tourne pas, ce point d’entrée demande d’abord les ressources, attend le démarrage de l’instance, puis transmet la requête. Un modèle ne cède ses ressources que s’il a dépassé son délai d’inactivité et qu’un autre modèle attend sur le même pool de mémoire. AICC le traite comme un fournisseur ordinaire nommé `local` ; les noms exacts des modèles ont la forme `qwen3.5-4b@local`.

Points d’entrée :

- Inférence : `/kapi/local-models/v1`, authentification Bearer (la clé est dans les paramètres du service et utilisée par AICC). `GET /models` liste les modèles installés ; les autres chemins (comme `/chat/completions`, `/embeddings`) trouvent le modèle d’après le `model` du corps de la requête et transmettent la requête telle quelle à son instance de moteur, sans conversion de protocole. Les processus de moteur n’écoutent que sur `127.0.0.1`, sur des ports attribués par l’ordonnanceur.
- Gestion : kRPC sur `/kapi/local-models`, par exemple `hardware.get`, `catalog.list`, `deploy.options`, `model.list`, `model.set`, `model.load`, `model.unload` ; tout sauf `model.list` est réservé aux administrateurs. Le service n’écoute que sur `127.0.0.1:4140`.

Données :

- Pas de base de données. Les modèles installés sont les Apps de type `model` dans system-config ; les paramètres sont dans `services/local-models/settings`.
- Les poids sont dans `data/cache/local-models/weights/<identifiant de contenu>/` : ils sont placés dans la partition cache parce qu’ils peuvent être retéléchargés à tout moment. Ils sont aussi enregistrés dans le NamedStore du nœud, ce qui évite une seconde copie sur le disque. Les moteurs sont sous `tools/online/<élément en ligne>/` des outils d’extension et ne sont pas supprimés quand on désinstalle un modèle.
- L’état d’exécution côté nœud est dans `local/model_runtime/`, les journaux des moteurs dans `logs/model_runtime/<AppId du modèle>.log`.

Interface : la page Modèles locaux du Centre IA dans le bureau.

Ligne de commande : les Apps de modèle s’installent, se désinstallent et se consultent avec `buckyos app`, comme les autres applications (`app list` liste les Apps de type `model`).

### aiworkspace : l’espace de travail IA

aiworkspace est le backend d’AiWorkspace (un espace de travail structuré que les personnes et les Agents modifient ensemble). Un espace de travail contient des canevas, des tables, du texte riche et divers contrôles. Le service enregistre les documents et tout leur historique, valide et applique chaque commit, gère le partage et les autorisations, gère la bibliothèque de modèles et les contrôles d’extension, et orchestre l’exécution des blocs de vœu (des cases où l’on écrit une demande, qu’un Agent réalise avant d’y réécrire le résultat).

Le service lui-même n’appelle pas de modèles et n’exécute pas de programmes : chaque étape d’un bloc de vœu est réalisée sur un exécutant (un navigateur ou un Agent). Le service fournit le budget et le contexte et récupère le résultat ; les autorisations et la facturation suivent la partie qui exécute réellement.

- Entrée : `/kapi/aiworkspace`. Le service n’écoute que sur `127.0.0.1:4120` et vérifie lui-même le jeton de session de chaque requête. Chaque espace de travail a aussi sa propre origine `aiws-<identifiant de l’espace de travail>.<zone>`, à laquelle aiworkspace répond également.
- Données : sous `data/aiworkspace/`. Chaque espace de travail a un répertoire `workspaces/<identifiant de l’espace de travail>/`, dans lequel `doc.sqlite` est le document exportable lui-même, et `local.sqlite` contient les autorisations, les verrous et les enregistrements d’exécution qui ne sont pas exportés ; les espaces de travail supprimés ou remplacés sont conservés 30 jours dans `trash/`. Les ressources, les instantanés et les objets de version sont dans NamedStore, retenus par les buckets de chaque utilisateur `user/aiworkspace/<utilisateur>/assets` et `objects` ; les paquets de la bibliothèque de contrôles sont dans le bucket `library`, et les fichiers exportés dans le bucket `exports` (conservés 7 jours). Les paramètres sont dans `services/aiworkspace/settings`.
- Interface : AI Workspace dans le bureau (`/workspace`).
- Ligne de commande : `buckyos aiws`, qui permet de trouver et lire des espaces de travail par chemin, d’interroger des tables en SQL, d’écrire du contenu, et de gérer les modèles et les contrôles d’extension ; les Agents l’utilisent aussi pour prendre en charge et exécuter des blocs de vœu.

Pour les concepts et le modèle des espaces de travail, voir [AiWorkspace](aiworkspace.md).

### OpenDAN : le runtime des Agents

OpenDAN est le runtime des Agents, pas un service global. Chaque Agent est une application indépendante construite à partir d’un modèle d’Agent (comme Jarvis) : son AppId est l’AgentId, et son instance est `<agent_id>@<owner>`. À la création d’un Agent, control-panel construit l’application à partir du modèle et l’installe pour le créateur ; node-daemon la démarre ensuite, en général en exécutant le programme `opendan` dans un conteneur. Un processus `opendan` n’héberge qu’un seul Agent et ses sessions d’Agent (l’unité d’exécution dans laquelle un Agent traite une affaire). Le noyau de l’Agent est dans des bibliothèques comme `libopendan` ; voir [xllm : Agent Runtime](xllm-agent-runtime.md) et [Session d’Agent](agent-session.md).

- Entrée : le kRPC de chaque Agent est sous `/kapi/<agent_id>`, et la passerelle le transmet au processus de cet Agent d’après la table de découverte de services. L’interface web propre à un Agent se trouve, comme celle d’une application ordinaire, sous le sous-domaine attribué lors de l’installation de l’application construite (pour les règles d’attribution, voir [Couche applicative : catégories d’applications](app-layer.md)). Le programme et les fichiers web sont installés dans `bin/opendan/`.
- Données : l’AgentRoot (modèles, sessions, mémoire, espaces de travail et compétences installées) est dans `data/home/<owner>/agents/<agent_id>/` ; les enregistrements de l’Agent sont dans system-config sous `users/<owner>/agents/<agent_id>/spec`, `settings`, `profile`, `info` ; les fichiers produits par l’Agent sont liés au bucket `user/<agent_id>/<owner>/artifacts`.
- Interface : My Agent (créer son propre Agent et y entrer), Utilisateurs et agents, et Navigateur d’agent dans le bureau ; les conversations avec les Agents ont lieu dans MessageHub.
- Ligne de commande : `buckyos agent` (lister, consulter et paramétrer les Agents, via control-panel), `buckyos skill` (les compétences de l’Agent, en appelant directement le `/kapi/<agent_id>` de cet Agent), `buckyos runtime` (les environnements d’exécution que l’Agent peut utiliser).

## Applications système

### Desktop (interface web)

Le bureau BuckyOS ouvert dans un navigateur est aussi le panneau de configuration de la Zone. Sa source est dans `src/frame/desktop/` ; une fois construit, il est installé dans `bin/control-panel/web/` et servi par control-panel. Ce n’est pas une App installée séparément, mais un ensemble d’interfaces intégrées, chacune appelant son propre service :

| Interface du bureau | Backend principal |
| --- | --- |
| My Agent, Navigateur d’agent | control-panel, OpenDAN |
| MessageHub, Mon réseau | msg-center |
| AI Workspace | aiworkspace |
| Centre IA | aicc, local-models |
| HomeStation | homestation |
| Fichiers, Aperçu, Mon contenu | nfs-server |
| Service d’applications | control-panel, repo-service |
| Paramètres, Utilisateurs et agents, Diagnostic | control-panel (les Paramètres écrivent aussi les paramètres de chaque service) |
| Centre des tâches | task-manager |
| Flux de travail | workflow |

Chaque interface intégrée peut aussi s’ouvrir comme page autonome : `/messagehub`, `/homestation`, `/workspace` et `/taskcenter` ont des adresses dédiées, les autres sont sous `/app/<identifiant de l’interface>` (par exemple `/app/settings`). Le bureau fournit aussi la page de connexion `/login`, et les boîtes de dialogue système `/sysdlg/*` que les autres applications peuvent appeler (choisir des fichiers, installer une application, partager, ajouter un ami, etc.).

### Applications préinstallées

`pre_install_apps` dans `system/install_settings` liste les applications installées avec le système. Leurs paquets sont sous `data/cache/`, et control-panel les installe selon le processus normal des applications une fois les services système prêts :

- Éditeur de texte (Text Editor, `text-editor.buckyos.bns.did`) : une application web statique, servie directement par la passerelle à l’adresse `text-editor.<zone>`. À la première création du dossier de bureau d’un utilisateur, un raccourci vers elle y est placé. Source dans `src/apps/text_editor/`.
- Test du système (BuckyOS System Test, `buckyos-systest.buckyos.bns.did`) : une application de script, exécutée dans l’environnement d’application démarré par node-daemon, qui sert à vérifier que les capacités du système comme l’identité des applications, la passerelle, kevent et les tâches fonctionnent. Source dans `src/apps/sys_test/`.

Pour les différences entre types d’applications, voir [Couche applicative : catégories d’applications](app-layer.md).

### Le modèle d’Agent Jarvis

`agent_templates` dans `system/install_settings` liste les modèles d’Agent intégrés ; il s’agit actuellement de Jarvis (`jarvis.buckyos.bns.did`, paquet sous `data/cache/`). Un modèle ne sert qu’à créer des Agents et n’est jamais lui-même installé comme instance en cours d’exécution. Les modèles que les utilisateurs installent en ligne de commande sont conservés dans le bucket `agent_templates` de control-panel. La source du modèle est dans `src/apps/jarvis_agent/`.

### Page d’activation

Tant qu’un nœud n’est pas activé (lié pour la première fois à un propriétaire, une identité et un nom de domaine), node-daemon sert la page d’activation sur le port 3182 ; les fichiers de la page sont dans `bin/node-active/`, la source dans `src/kernel/node_active/`. Elle n’est plus nécessaire une fois l’activation terminée.

## Programmes installés avec le système mais non lancés par défaut

Quelques autres programmes sous `$BUCKYOS_ROOT/bin/` sont installés avec le système, mais ne font pas partie des services par défaut de l’ordonnanceur :

- `smb-service` : partage les fichiers de la Zone en SMB. Le programme est installé, mais l’ordonnanceur ne génère pas de spec de service pour lui, il ne tourne donc pas par défaut.
- `node-updater` : vérifie, migre, sauvegarde et restaure les données BuckyOS de la machine locale ; il est appelé lors de l’installation et de la mise à niveau. Pour son utilisation, voir [Données essentielles, sauvegarde et restauration](../../sdk/fr/enterprise/backup-and-key-data.md).
- `buckyos-agent-daemon` : un exécutant qui tourne sur des ordinateurs Linux, macOS ou Windows qui ne sont pas des nœuds de la Zone, et permet aux Agents d’exécuter des commandes et de manipuler des fichiers sur cet ordinateur ; son adresse de connexion est émise par la Zone (Paramètres du bureau, ou `buckyos executor`).
- `buckyos` : l’outil en ligne de commande ; toutes les commandes `buckyos <module>` citées dans cet article sont cet outil.

## Consulter l’état des services

Les commandes ci-dessous sont toutes en lecture seule et s’exécutent sur un nœud où BuckyOS est installé (le programme est `$BUCKYOS_ROOT/bin/buckyos`). Sans autre identité, il utilise l’identité d’appareil de la machine locale ; exécuté dans un script (de façon non interactive), il faut ajouter l’option globale `--yes` pour le confirmer, sinon il signale `CONFIRMATION_REQUIRED`. Pour se connecter à une Zone en tant qu’utilisateur depuis une machine de développement, voir [Mettre en place l’environnement de développement](../../sdk/fr/dev-environment.md#connecter-la-cli-à-une-zone).

```bash
# État général de la Zone, clés de service enregistrées dans system-config, version du système
buckyos --yes system status
buckyos --yes system info

# Services enregistrés dans system-config, et spec, résultat de découverte et instances d’un service
buckyos --yes system-config list services
buckyos --yes system-config get services/aicc/spec
buckyos --yes system-config get services/aicc/info
buckyos --yes system-config list services/aicc/instances

# Services qui ont des journaux, et requêtes de journaux par service
buckyos --yes log services
buckyos --yes log query --service msg_center --level error --limit 100
buckyos --yes log tail --service aicc
```

Quelques remarques :

- Les `services` de `system status` ne sont que les noms des clés sous `services/` dans system-config, et `status` vaut actuellement toujours `unknown` : il ne reflète pas si le service tourne. Quand l’utilisation du processeur, de la mémoire, du disque ou de l’espace d’échange dépasse 85 %, elle est signalée dans `warnings` et `state` passe à `warning` (au-delà de 95 %, c’est `critical`).
- Les nœuds sur lesquels un service tourne réellement, et ses ports, sont donnés par `node_list` dans `services/<nom du service>/info`.
- En plus des services présentés ici, `system-config list services` liste aussi les instances d’application (`<AppId>@<utilisateur>`, les modèles locaux compris), les paramètres de passerelle `gateway` et les enregistrements propres à control-panel `control_panel`.
- `log tail` continue d’afficher les nouvelles entrées de journal ; appuyez sur Ctrl-C pour arrêter.

Dans l’environnement de développement, `uv run src/check.py` à la racine du dépôt vérifie l’état d’activation, les processus et les ports essentiels (passerelle 80 et 3180, system-config 3200, verify-hub 3300, control-panel 4020, workflow 4070) ; voir [Mettre en place l’environnement de développement](../../sdk/fr/dev-environment.md).

## Implémentation

- `src/kernel/scheduler/src/main.rs` : génère le system-config initial au démarrage et y ajoute tour à tour chaque service par défaut
- `src/kernel/scheduler/src/system_config_builder.rs` : specs, ports, instances RDB, déclarations de buckets et paramètres par défaut de chaque service par défaut
- `src/kernel/scheduler/src/system_config_agent.rs` : la table de découverte de services de la passerelle et les correspondances de sous-domaines (`sys`, `www`, `homestation`, `messagehub`, `share`, `s3`, `aiws`, applications et Agents), ainsi que le groupe `kernel` des services dans la politique d’autorisations
- `src/kernel/scheduler/src/scheduler.rs` : sélection des nœuds pour les instances de service
- `src/rootfs/etc/boot_gateway.yaml` : les règles de routage de la passerelle, correspondance de `/kapi/<nom du service>` et des chemins au niveau de la Zone vers les services
- `src/rootfs/etc/scheduler/boot.template.toml` : `system/install_settings` (applications préinstallées, modèles d’Agent) et raccourcis de passerelle
- `src/bucky_project.yaml` : modules de construction et répertoires installés sous `bin/`
- `src/kernel/buckyos-api/src/` : constantes des noms de service, ports, instances RDB et déclarations de buckets de chaque service (`control_panel.rs`, `repo_client.rs`, `task_mgr.rs`, `task_dispatcher.rs`, `workflow_service.rs`, `nfs_share.rs`, `bucket_client.rs`, `msg_center_client.rs`, `homestation_client.rs`, `aicc_client.rs`, `aicc_usage_log.rs`, `local_models.rs`, `aiworkspace_client.rs`, `msg_queue.rs`, `kevent_client.rs`, `node_executor.rs`, `lib.rs`)
- `src/kernel/buckyos-api/src/runtime.rs` : conventions des répertoires de données des services, publication de l’état des instances de service (`services/<nom du service>/instances/<nœud>`)
- `src/kernel/node_daemon/src/kernel_mgr.rs`, `service_pkg.rs` : démarrage des services depuis `bin/<nom du service>/`
- `src/kernel/node_daemon/src/active_server.rs` : la page d’activation (3182)
- `src/kernel/node_daemon/src/node_executor_host.rs` : Node Executor (3184)
- `src/kernel/node_daemon/src/model_runtime/` : processus des moteurs de modèles locaux
- `src/kernel/sys_config_service/` : system-config
- `src/kernel/verify_hub/` : verify-hub
- `src/kernel/kmsg/` : kmsg
- `src/kernel/kevent/` : kevent
- `src/kernel/task_manager/` : task-manager et le centre de distribution des tâches
- `src/kernel/workflow/` : workflow ; `src/kernel/workflow/src/system_defs.rs` contient les définitions `media.*` intégrées, `state.rs` l’état en mémoire des définitions et des Runs, `persistence.rs` le `workflow.db`, `scheduled_task_manager.rs` les tâches planifiées
- `src/frame/control_panel/` : control-panel ; `pre_install_reconciler.rs` installe les applications préinstallées, `agent_mgr.rs` crée les Agents, `app_shelf.rs` est l’étagère, `ext_tools_mgr.rs` les outils d’extension, `desktop_folder.rs` le dossier de bureau, `dashboard.rs` est `system.status`
- `src/frame/repo_service/` : repo-service
- `src/frame/nfs_server/` : nfs-server
- `src/frame/msg_center/` : msg-center
- `src/frame/homestation/` : homestation
- `src/frame/aicc/` : AICC ; `src/frame/aicc/src/protocol_server/` est l’interface compatible OpenAI
- `src/frame/local_models/` : local-models
- `src/frame/aiworkspace/` : aiworkspace
- `src/frame/opendan/` : OpenDAN (Agent Loader) ; `src/frame/lib_opendan/` : la bibliothèque du noyau de l’Agent
- `src/frame/smb_service/` : smb-service
- `src/kernel/node_updater/` : node-updater
- `src/kernel/buckyos_agent_daemon/` : buckyos-agent-daemon
- `src/frame/desktop/` : le bureau (interface web) ; `src/app/registry.tsx` contient les interfaces intégrées, `src/models/desktopFolder.ts` le bureau par défaut, `src/app/standalone/address.ts` les adresses des pages autonomes
- `src/kernel/node_active/` : la page d’activation
- `src/apps/text_editor/`, `src/apps/sys_test/`, `src/apps/jarvis_agent/` : les applications préinstallées et le modèle Jarvis
- `../buckyos-websdk/cli/modules/` : les modules de la ligne de commande `buckyos`

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Control Panel Service](../../design/control_panel/Control_Panel_Service.md), [Control Panel Durable Data Schema](<../../design/control_panel/Control Panel Durable Data Schema.md>)
- [Exigences techniques de RepoService](<../../design/repo_service/Repo v2.md>), [Repo Service Durable Data Schema](<../../design/repo_service/Repo Service Durable Data Schema.md>)
- [TaskMgr 2.0](<../../design/task_mgr/task-mgr 2.0.md>), [Task Dispatch Center](../../design/task_mgr/task_dispatch_center.md)
- [Workflow Service](<../../design/workflow/workflow service.md>), [Déclencheurs temporisés et gestion des tâches planifiées des workflows](../../design/workflow/workflow的定时触发器和计划任务管理.md)
- [Share Durable Data Schema](<../../design/nfs_server/Share Durable Data Schema.md>), [Conception des buckets](<../../design/arch/应用对象桶 Bucket 设计.md>)
- [Conception de MessageCenter](<../../design/message_hub/Message Center.md>), [Message Center Durable Data Schema](<../../design/message_hub/Message Center Durable Data Schema.md>), [System Notify](<../../design/message_hub/System Notify.md>)
- [Architecture de HomeStation](<../../design/homestation/BuckyOS HomeStation 架构设计.md>), [Protocole et implémentation de HomeStation](<../../design/homestation/HomeStation 协议与实现.md>), [HomeStation Durable Data Schema](<../../design/homestation/HomeStation Durable Data Schema.md>)
- [Conception du service AICC](../../design/aicc/AICC.md), [Conception de l’API AICC](../../design/aicc/aicc_api设计.md), [Modèles locaux](../../design/aicc/local_models.md)
- [AiWorkspace Durable Data Schema](<../../design/workspace/BuckyOS AiWorkspace Durable Data Schema.md>)
- [Répartition des responsabilités de l’infrastructure des Apps](<../../design/app_service/BuckyOS App基础设施职责边界.md>), [Processus d’installation des Apps](<../../design/app_service/BuckyOS App安装流程.md>)
- [verify-hub](../../design/arch/verify-hub/verify-hub.md)
