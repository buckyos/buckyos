<!-- source: doc/zh_CN/app-layer.md blob: c6283d900c59d78e8925086cf5806f964aa2cd60 -->
# Couche applicative : catégories d’applications

Cet article décrit la couche applicative de BuckyOS du point de vue de l’architecture : quels types d’applications et de paquets d’extension existent, qui installe chaque type, où il s’exécute, sous quelle identité, où passent les frontières de ses autorisations et où vont ses données. Il s’adresse aux contributeurs et aux développeurs qui veulent comprendre comment le système héberge chaque sorte d’application. Il n’enseigne pas le développement ; pour décider quelle sorte d’application développer, lisez [Types d’applications : lequel développer](../../sdk/fr/app-types.md). Cet article-là est organisé par forme de développement, celui-ci par type de paquet, et les deux décrivent les mêmes faits de la même façon.

## Périmètre de la couche applicative

Tout ce qu’un utilisateur peut installer dans une Zone est livré sous forme de paquet PIKG, c’est-à-dire de fichier `.pikg`. L’identité d’un paquet est son AppId, et le champ `app_type` de l’AppDoc (le document de métadonnées de l’application) contenu dans le paquet détermine son type et l’endroit où il aboutit. Le service qui reçoit un type de paquet et place son contenu là où il prend effet s’appelle le destinataire de ce type.

Les types se répartissent en deux groupes :

- Les types App : `web`, `dapp`, `model`. Leur installation produit des instances d’application (AppInstance) : `dapp` et `model` sont placés sur des nœuds par l’ordonnanceur et y tournent, tandis que `web` est servi par la passerelle et n’a pas de processus.
- Les types non App : `agent` (modèles d’Agent), `agent_skills`, `aiws`, `ext_tools`. Ils ne produisent pas d’instance d’application ; ils sont installés dans un service (la gestion des Agents, un Agent donné, aiworkspace) ou dans le répertoire d’outils d’un nœud.

Il n’y a que deux façons d’installer un paquet : la ligne de commande, et la boîte de dialogue d’installation unique du système, `sysdlg/app_installer`. Dans Desktop, ouvrir n’importe quel `.pikg` mène à cette boîte de dialogue, qui vérifie d’abord le paquet puis passe à la page de confirmation propre à son type.

Le champ `app_type` d’un AppDoc a encore une valeur, `service`, qui désigne les métadonnées d’un service système intégré. Ce n’est pas un type de paquet et il n’y a pas de `.pikg` ; les services système sont livrés avec le système. Voir [Services de cadre](frame-services.md).

## Les types en un coup d’œil

Les valeurs de type du tableau ci-dessous correspondent à `AppType` dans `src/kernel/buckyos-api/src/app_doc.rs`.

| Type (`app_type`) | Ce que c’est | Destinataire | Portée | Forme à l’exécution |
| --- | --- | --- | --- | --- |
| `web` | Application web statique | control-panel + ordonnanceur + node-daemon | Utilisateur ; une instance d’application par utilisateur | Pas de processus ; la passerelle sert directement les fichiers |
| `dapp` | Application avec backend ; le backend est un script ou une image de conteneur | control-panel + ordonnanceur + node-daemon | Utilisateur ; une instance d’application par utilisateur | Conteneur ; dans l’édition sans conteneurs, le script tourne sur l’hôte |
| `model` | Modèle à poids local (un niveau de quantification d’un modèle) | control-panel + ordonnanceur + node-daemon + local-models | Zone ; une instance, liée à un nœud | Processus de moteur d’inférence sur l’hôte |
| `agent` | Modèle d’Agent | La gestion des Agents de control-panel | La bibliothèque de modèles de l’utilisateur | Le modèle lui-même ne tourne pas ; les Agents créés à partir de lui sont exécutés par OpenDAN |
| `agent_skills` | Paquet de compétences : des manuels en texte brut pour qu’un Agent accomplisse une sorte de tâche | Le service de cet Agent (OpenDAN) | Un seul Agent | Ne tourne pas ; va dans le répertoire des compétences de l’Agent |
| `aiws` | Contrôles et modèles d’AiWorkspace | aiworkspace | La bibliothèque de l’utilisateur (un Agent utilise celle de son propriétaire) | Ne tourne pas seul ; s’utilise dans les espaces de travail |
| `ext_tools` | Outils d’extension : paquets d’outils en ligne de commande sur les nœuds, comme ffmpeg et pandoc | repo-service + ordonnanceur + node-daemon | Zone ; chaque nœud | Installés dans `$BUCKYOS_ROOT/tools/` du nœud, pour être appelés par les Agents et les services système |

Quelques précisions :

- `model` n’a pas de `.pikg` : son AppDoc et les métadonnées de ses paquets de poids sont publiés par abonnement de configuration ; l’installation récupère les métadonnées par identifiant, puis télécharge et vérifie les poids bloc par bloc, par identifiant d’objet.
- Certaines « sortes » sont des normes construites sur des types existants, pas de nouveaux types. Par exemple, un Jardin secret est une application `web` qui suit la norme `garden`, et un modèle de Magazine est un modèle `aiws` de la catégorie `paper`.
- Les extensions de groupe auto-hébergé et les extensions AiWorkspace sont des façons pour les applications de s’intégrer aux services système ; voir [Extensions de groupe auto-hébergé](../../sdk/fr/app-self-host-group.md) et [Extensions AiWorkspace](../../sdk/fr/app-aiws-extension.md).

> **Prévu :** Les workflows deviendront un nouveau type de paquet. `aiws` gagnera aussi des paquets de sources de données et des paquets de ressources.

## Installation : qui installe, et par quelles étapes

### Qui peut installer

La même règle s’applique à tous les types :

- Les administrateurs de la Zone peuvent installer. Dans Desktop, et en ligne de commande après une connexion par mot de passe, toute modification exige de saisir à nouveau le mot de passe. La ligne de commande ne demande pas de mot de passe après une connexion par clé privée : la clé privée prouve déjà qui vous êtes, et une telle session ne dure que 180 secondes et ne peut pas être rafraîchie.
- Un Agent en lecture et écriture d’un administrateur peut installer pour le compte de son propriétaire, sans mot de passe, à condition que le niveau de risque du paquet ne soit pas `high`. Un paquet `high` exige que le propriétaire confirme avec son mot de passe.
- Tous les autres sont refusés : les non-administrateurs, les Agents des non-administrateurs, les Agents en lecture seule, les sessions d’application et les identités d’appareil. Quand un utilisateur ordinaire a besoin d’une application, un administrateur l’installe à son nom.

Le niveau de risque est calculé à partir de la provenance, du type et de la signature du paquet. Le niveau de sécurité dépend du signataire : le paquet est fourni avec le système, signé par un éditeur de confiance, auto-signé par un utilisateur de cette Zone, signé par un contact, signé par un inconnu, ou non signé. Les deux niveaux sont affichés sur la page de confirmation et inscrits dans l’enregistrement d’installation.

### Vérification et soumission

Chaque destinataire suit les mêmes conventions :

1. La vérification ne modifie pas l’état. Elle renvoie l’identité, la version et le type du paquet, l’endroit où il aboutira, ce qu’il remplacera, les éléments de risque, les raisons de blocage, et une empreinte qui couvre le contenu, la cible et les paramètres. La porte d’entrée est `apps.inspect` de control-panel.
2. La soumission est liée à la vérification. La soumission porte l’empreinte (`apps.submit`) ; le serveur la recalcule et refuse si elle ne correspond pas.
3. Les mêmes règles de version partout. Si le paquet n’est pas installé, on l’installe ; même version et même contenu : rien ne se passe ; même version avec un contenu différent : refus, et il faut un nouveau numéro de version (`--policy local-developer` permet de passer outre, mais n’est accepté que d’une session en ligne de commande que l’administrateur a ouverte avec une clé privée ; toute autre session qui ajoute cette option est refusée ; en développement, on augmente généralement plutôt le numéro de version) ; une version supérieure est une mise à niveau ; une version inférieure est refusée, la seule exception étant un retour explicite à la version précédente.
4. Chaque type peut être désinstallé, et ce qui est supprimé et ce qui est conservé est indiqué explicitement.

### Installation des types App

`web`, `dapp` et `model` suivent le même chemin :

1. L’installateur de control-panel résout la provenance, vérifie le paquet et produit un plan d’installation immuable, qu’un administrateur confirme.
2. L’ordonnanceur valide en une seule transaction la spec de l’application `users/<user>/apps/<AppId>/spec`, le registre des applications `system/app_registry` et l’enregistrement d’installation, puis déduit les configurations de nœud, les informations de service, la politique d’autorisations et la configuration des passerelles.
3. Les instances de `dapp` et de `model` sont écrites dans les configurations de nœud, et node-daemon sur le nœud télécharge le paquet, le déploie et le démarre selon la configuration, puis signale l’état d’exécution (pour le déroulement, voir [Flux du noyau : ce qui fait tourner l’ordonnanceur](flow-scheduler-loop.md)). `web` n’a pas de processus : l’ordonnanceur ne place pas d’instance pour lui et se contente de générer ses entrées de passerelle sur chaque nœud et ses autorisations, et l’état de sa spec reste `new`.

« Installation terminée » signifie que l’ordonnanceur a publié la configuration ; cela n’attend pas que l’instance soit réellement démarrée. Pour suivre le déploiement et l’exécution, utilisez `buckyos app status`.

Quand on ouvre une application depuis le bureau, le système vérifie d’abord que l’entrée web de l’application répond, puis émet la connexion et passe à la page de l’application. Les applications statiques dont la passerelle fournit elle-même les fichiers s’ouvrent directement. Quand l’instance se trouve sur le nœud de Control Panel, Control Panel envoie une requête HTTP au même port local que celui vers lequel la passerelle transmet, et toute réponse suffit pour considérer l’application comme prête (la redirection de port accepte les connexions avant que le service du conteneur ne soit à l’écoute ; vérifier seulement que le port est ouvert ne suffit donc pas). Quand l’instance se trouve sur un autre nœud, c’est l’état d’exécution signalé par ce nœud qui compte. Tant que l’application démarre, le bureau l’indique, réessaie à intervalles croissants pendant 30 secondes au plus, et passe à la page demandée dès que l’application est prête ; aucune session n’est émise pendant l’attente. Si le déploiement ou le démarrage de l’application a échoué, ou si elle est arrêtée, le bureau en donne directement la raison, et il fait de même quand le délai est dépassé ; dans tous ces cas, il propose « Réessayer » et « Voir le diagnostic » (qui ouvre les détails de cette application dans Service d’applications). Quand l’utilisateur n’a pas l’autorisation ou que la cible est incorrecte, il n’attend pas. Les mises à niveau ne reviennent pas automatiquement en arrière : le système conserve le paquet de la version précédente, et `buckyos app rollback` permet de revenir à cette version ; les données, elles, ne reviennent pas en arrière.

Les types non App sont reçus par leurs propres destinataires : un paquet `aiws` voit son empreinte vérifiée par control-panel, puis il est transmis à aiworkspace et installé dans la bibliothèque de l’utilisateur ; pour `agent_skills`, le service de l’Agent concerné produit d’abord un plan puis installe, les paquets ne peuvent être installés que dans des Agents dont le propriétaire est administrateur, et ils sont installés par le propriétaire ou par son Agent en lecture et écriture ; `ext_tools` est d’abord stocké tel quel dans le dépôt de la Zone, repo-service, et une fois qu’un administrateur l’a activé, chaque nœud l’installe de lui-même.

### Préinstallation

Les applications fournies avec le système sont enregistrées dans `pre_install_apps` de `system/install_settings`. Une fois les services système prêts, control-panel les traite comme des tâches d’installation ordinaires et les installe avec l’installateur standard. Une application préinstallée que l’utilisateur a supprimée n’est pas réinstallée par une mise à niveau du système. Le modèle d’Agent intégré Jarvis est enregistré dans `agent_templates` du même élément, uniquement comme modèle ; il ne tourne pas comme instance d’application.

## Où cela s’exécute

L’ordonnanceur décide sur quel nœud va une instance et comment elle s’exécute (`app_run_mode` dans `src/kernel/scheduler/src/app.rs`) ; node-daemon sur le nœud choisit ensuite le runtime concret selon ce que contient le paquet et ce que la machine locale prend en charge (`resolve_runtime` dans `src/kernel/node_daemon/src/app_loader.rs`).

| Forme à l’exécution | S’applique à | Qui l’exécute |
| --- | --- | --- |
| Servi par la passerelle | `web` | Les pages web du paquet sont un paquet de répertoire ; le cyfs-gateway de chaque nœud sert directement les fichiers, sans processus |
| Conteneur Docker | `dapp` avec un sous-paquet `<arch>_docker_image` | node-daemon le démarre avec Docker, un conteneur par instance |
| Script dans un conteneur Worker | `dapp` avec un sous-paquet `script` | L’image Worker du système (`paios/aios`) : TypeScript et JavaScript s’exécutent avec Deno, Python est aussi pris en charge ; un conteneur par instance |
| Script sur l’hôte | Scripts de `dapp` dans l’édition sans conteneurs | Le Deno propre au nœud les exécute directement ; seuls TypeScript et JavaScript sont pris en charge |
| Agent dans un conteneur Worker | Agents | OpenDAN dans le conteneur, un conteneur par Agent |
| Agent sur l’hôte | Dans l’édition sans conteneurs, les Agents du propriétaire de la Zone | `bin/opendan/opendan` sur le nœud, à condition que le environnement d’exécution par défaut de l’Agent soit ce nœud et que le nœud soit ouvert aux Agents du propriétaire |
| Processus de moteur d’inférence | `model` | Le runtime de modèles de node-daemon ; le moteur provient du paquet d’extension `ext-model-loader` |

Règles de placement : les instances d’application ne sont placées que sur des nœuds OOD ou Server dont l’état est Ready ; celles qui ont besoin de conteneurs ne sont placées que sur des nœuds qui prennent en charge les conteneurs ; `model` est lié à un nœud par l’ordonnanceur selon la capacité du pool de mémoire de chaque nœud.

La présence de conteneurs dans une Zone est décidée par la configuration du produit (`etc/product.json` dans le répertoire d’installation). L’édition complète (`full`) prend en charge toutes les formes. Parmi les types App, l’édition sans conteneurs (`lite`) n’accepte que les applications web statiques, les applications de script préinstallées par le produit et les applications de script de l’utilisateur lui-même (celles dont le propriétaire de l’AppDoc est l’utilisateur pour qui elles sont installées), les scripts tournant sur l’hôte ; `model`, `aiws` et `ext_tools` sont acceptés par les deux éditions. L’édition sans conteneurs exécute au plus un Agent à la fois sur l’ensemble du système (`max_running_agents` vaut 1 dans la configuration du produit) ; l’édition complète n’a pas de limite.

Chaque instance d’application reçoit dans le registre un numéro d’ordre `app_index` (à partir de 1). Son service `www` écoute sur le nœud au port `10000 + app_index × 16` (si le résultat est 10080, on utilise 10081), et les autres services utilisent les ports déclarés dans l’AppDoc. Les utilisateurs n’accèdent pas directement à ces ports, mais passent par des sous-domaines : l’instance du propriétaire de la Zone est `https://<app-name>.<zone-domain>/`, celles des autres utilisateurs `<app-name>-<username>` ; la passerelle les route vers l’instance. Les `shortcuts` des paramètres de passerelle `services/gateway/settings` permettent aussi de faire pointer un nom d’hôte directement vers une instance d’application ou un service système ; par défaut, il n’y en a qu’un : `_` (le domaine de la Zone lui-même) pointe vers control-panel.

> **Prévu :** node-daemon réserve un runtime de machine virtuelle (`RuntimeType::Vm`) pour les applications qui n’ont ni image de conteneur ni script ; il n’est pas encore implémenté.

## Identité

| Identité | Forme | Remarques |
| --- | --- | --- |
| AppId | Une forme réversible du DID de l’application ; par exemple, `did:bns:buckyos-systest.buckyos` correspond à `buckyos-systest.buckyos.bns.did`, et `did:web:filebrowser.buckyos.ai` à `filebrowser.buckyos.ai` | Identifie une application. Les enregistrements d’installation et la question « s’agit-il du même paquet » se fondent sur l’AppId ; les noms affichés et les abréviations en ligne de commande ne servent qu’à l’affichage |
| AppInstanceId | `<AppId>@<user>` | Identifie l’exemplaire d’une application propre à un utilisateur. Quand plusieurs utilisateurs installent la même application, ils obtiennent des instances, des sous-domaines et des répertoires de données différents |
| Agent | Son propre DID ; l’AgentId en est la forme réversible | À la création d’un Agent, le système construit une application à partir du modèle choisi, et le DID de cette application est celui de l’Agent ; son AppId est donc égal à l’AgentId et son instance est `<AgentId>@<owner>` |
| Service système | `system:<service_name>` | Un service livré avec le système ; ce n’est pas une application |

L’identité d’un Agent n’est ni son application d’exécution ni son modèle. L’AppId du modèle (par exemple `jarvis.buckyos.bns.did` pour Jarvis) n’identifie que le modèle ; l’AgentSpec propre à l’Agent est conservée dans `users/<owner>/agents/<AgentId>/spec`, et le binding qu’elle contient rattache l’Agent à l’instance d’application et au nom de service qui l’exécutent. La politique d’autorisations les distingue aussi : l’application d’exécution est `app:<AgentId>`, et le DID propre à l’Agent est un autre principal.

L’endroit où un Agent exécute des commandes (ses environnements d’exécution) et l’endroit où l’Agent lui-même tourne sont deux choses distinctes : outre l’environnement d’exécution privé dans lequel vit l’Agent, le propriétaire peut aussi ouvrir ses propres nœuds à l’Agent via le Node Executor. Voir [xllm : Agent Runtime](xllm-agent-runtime.md#environnements-dexécution).

## Frontières des autorisations

Chaque requête d’une application porte des identités de deux côtés : quel utilisateur s’en sert, et quelle application (`app:<AppId>`). Quand un service vérifie avec la politique d’autorisations, la requête n’est acceptée que si les deux côtés l’autorisent. Une application peut donc au plus faire « ce que cet utilisateur peut faire et que cette application est aussi autorisée à faire ».

La politique par défaut limite les autorisations du groupe `app` au périmètre propre de l’application : lire et écrire ses propres paramètres et informations d’exécution sous `users/<user>/apps/<AppId>/`, seulement lire sa propre spec, lire la configuration d’amorçage globale et l’`info` de chaque service, et gérer ses propres buckets `obj://bucket/user/<AppId>/…`. Les Agents sont de deux sortes, selon leurs propres paramètres : l’application d’exécution `app:<AgentId>` d’un Agent en lecture et écriture appartient à quatre groupes, `app`, `agent`, `agent_runtime` et `agent_read_write`, et le DID propre à l’Agent appartient à `agent` ; l’application d’exécution d’un Agent en lecture seule n’appartient qu’à `agent_read_only`, et ne peut ni écrire ni installer de paquets. Pour les règles de chaque groupe, voir [Autorisations et confidentialité](permission-and-privacy.md).

L’AppDoc déclare les autorisations supplémentaires dont l’application a besoin (`permissions`). Deux d’entre elles sont aujourd’hui réellement vérifiées par le système : envoyer des notifications système aux utilisateurs exige de déclarer `msg-center/notify` (msg-center vérifie que l’autorisation est déclarée, approuvée et que l’utilisateur ne l’a pas désactivée), et un Agent qui lit et écrit le répertoire personnel de son propriétaire doit déclarer `user/home` (cela ne vaut que pour les Agents, et décide si le répertoire personnel du propriétaire est monté en lecture seule ou en lecture et écriture). À l’installation, les autorisations requises et l’autorisation de notification sont cochées par défaut, l’administrateur décide pour le reste ; les autorisations approuvées sont inscrites dans la spec de l’application. Les mises à niveau conservent les autorisations déjà approuvées ; les autorisations nouvellement déclarées par une nouvelle version doivent être acceptées explicitement (`--grant-new-permissions` de `buckyos app install` et `app upgrade`).

Le conteneur est la frontière d’isolation entre une application et l’hôte : dans un conteneur, seuls les répertoires montés sont visibles ; pour savoir lesquels, voir « Ce que voient les conteneurs d’applications » dans [Chemins et ports](../../sdk/fr/enterprise/paths-and-ports.md). Attention : les applications de script d’un conteneur Worker se voient monter l’ensemble de `$BUCKYOS_ROOT/storage/` (en lecture et écriture) et `etc/` (en lecture seule). Dans l’édition sans conteneurs, les applications de script de l’utilisateur lui-même sont limitées par les options de permissions de Deno : elles peuvent accéder au réseau et lire les variables d’environnement, ne peuvent lire que leur propre répertoire de paquet, ne peuvent lire et écrire que leurs propres répertoires de données, de cache et de journaux, et ne peuvent pas lancer de sous-processus ; les applications de script préinstallées par le produit tournent avec les autorisations plus larges que leur donne la configuration du produit ; les Agents sur l’hôte n’ont pas cette isolation et ne reposent que sur les vérifications côté serveur.

## Où vont les données

| Type | Emplacement des données |
| --- | --- |
| `dapp` | Répertoire de données `$BUCKYOS_ROOT/data/home/<user>/.local/share/<AppId>/`, monté au même chemin dans le conteneur ; répertoire de cache `data/cache/<user>/<AppId>/` ; les applications Docker ont en plus un répertoire temporaire `/tmp/buckyos/<user>/<AppId>/`, qui est `/tmp` dans le conteneur ; paramètres dans `users/<user>/apps/<AppId>/settings` de system-config ; les applications qui ont besoin d’une base de données déclarent des instances RDB dans leur spec ; les objets vont dans les buckets de l’application |
| `web` | Aucun répertoire côté serveur. Les pages lisent et écrivent leurs propres paramètres et buckets via le SDK, avec l’identité de l’application |
| Agent | L’AgentRootFS est dans `$BUCKYOS_ROOT/data/home/<owner>/agents/<AgentId>/` ; les paramètres, le profil et les informations d’exécution sont sous `users/<owner>/agents/<AgentId>/` |
| `model` | Les poids sont sous `$BUCKYOS_ROOT/data/cache/local-models/weights/` sur le nœud lié, et enregistrés dans NamedStore |
| `aiws` | La bibliothèque de chaque utilisateur dans aiworkspace |
| `agent_skills` | Le répertoire des compétences dans l’AgentRootFS de cet Agent |
| `ext_tools` | `$BUCKYOS_ROOT/tools/` sur chaque nœud ; ce que voient les conteneurs est un autre volume Docker, en lecture seule, monté sur `/opt/buckyos/tools` |

Pour désinstaller un type App, il faut choisir explicitement de conserver ou de supprimer les données (`buckyos app uninstall <app> --data retain` ou `--data delete`). En cas de conservation, la spec est marquée comme supprimée, et le numéro d’ordre et le nom d’hôte dans le registre, ainsi que les données, sont conservés et réutilisés à la réinstallation ; en cas de suppression, le répertoire de données et le répertoire de cache de l’application, les volumes de l’instance et les buckets de l’application sont supprimés sur le nœud où tourne l’application ; dans les deux cas, les paramètres, la spec et l’enregistrement d’installation dans system-config, ainsi que les paquets téléchargés dans le dépôt de paquets du nœud, restent en place.

Désinstallation des autres types : un paquet `aiws` est retiré de la bibliothèque de l’utilisateur, et les définitions de contrôles déjà importées dans des espaces de travail ainsi que les espaces de travail créés à partir de ses modèles ne sont pas affectés ; pour `agent_skills`, les compétences apportées par le paquet sont supprimées ; une fois `ext_tools` désactivé, chaque nœud supprime ses fichiers, et le paquet dans le dépôt est conservé ; un modèle d’Agent ne peut pas être supprimé tant que des Agents l’utilisent, et les Agents déjà créés ne sont pas affectés par la suppression du modèle.

## Implémentation

- `src/kernel/buckyos-api/src/app_doc.rs` : `AppDoc` et `AppType`
- `src/kernel/buckyos-api/src/app_identity.rs` : `AppId`, `AppInstanceId`, `AgentId`
- `src/kernel/buckyos-api/src/app_schema.rs` : le registre des applications `AppRegistry`, `AgentSpec`, les paramètres de runtime des Agents, `native_agent_node`, `NodeExecutionSpec`
- `src/kernel/buckyos-api/src/app_mgr.rs` : `AppServiceInstanceConfig`, `AppRunMode`
- `src/kernel/buckyos-api/src/app_availability.rs` : la clé de la spec d’application, `users/<user>/apps/<AppId>/spec`
- `src/kernel/buckyos-api/src/permission.rs` : périmètres des autorisations des applications
- `src/kernel/buckyos-api/src/product.rs` : éditions du produit et règle d’admission `admit_app_with`
- `src/kernel/buckyos-api/src/pikg_trust.rs` : niveau de sécurité, niveau de risque, règles de version
- `src/kernel/buckyos-api/src/rbac_config.rs` : autorisations par défaut des groupes comme `app` et `agent`
- `src/product/full.json`, `src/product/lite.json` : capacités des deux éditions du produit
- `src/frame/control_panel/src/app_install_frontdoor.rs` : la porte d’entrée de l’installation et « qui peut installer » (`require_package_actor`)
- `src/frame/control_panel/src/app_install_planner.rs` : plans d’installation et autorisations par défaut
- `src/frame/control_panel/src/pre_install_reconciler.rs` : préinstallation
- `src/frame/control_panel/src/agent_mgr.rs` : modèles d’Agent et construction des Agents
- `src/kernel/scheduler/src/app.rs` : décision du mode d’exécution, `app_run_mode`
- `src/kernel/scheduler/src/system_config_agent.rs` : entrées de passerelle des applications web statiques, politique d’autorisations des applications et des Agents
- `src/kernel/scheduler/src/scheduler.rs` : filtrage des nœuds et attribution des ports
- `src/kernel/node_daemon/src/app_loader.rs` : choix du runtime sur le nœud (`resolve_runtime`), montages des conteneurs, justificatifs de connexion des applications
- `src/kernel/node_daemon/src/model_runtime/` : exécution des moteurs d’inférence des modèles
- `src/kernel/node_daemon/src/ext_tools.rs` : installation des outils d’extension sur les nœuds
- `src/rootfs/etc/scheduler/boot.template.toml` : enregistrement des applications préinstallées et des modèles d’Agent intégrés
- `src/frame/opendan/` : le chargeur d’Agents OpenDAN
- `src/frame/aiworkspace/` : le destinataire des paquets `aiws`
- `src/kernel/buckyos-api/src/app_lifecycle.rs` : demandes et rapports de nettoyage à la désinstallation, `app_owned_data_paths`
- `src/frame/control_panel/src/app_installer.rs` : les méthodes `apps.*`, l’arrêt et la désinstallation
- `src/frame/control_panel/src/sys_auth_backend.rs` : la vérification que l’application est prête avant de l’ouvrir, `app_launch_wait`
- `src/frame/desktop/src/app/web-frame/launch.ts` : l’attente et le délai maximal quand le bureau ouvre une application
- `src/frame/control_panel/src/app_install_engine.rs` : l’empreinte des plans d’installation
- `src/frame/control_panel/src/aiws_pkg.rs` : transmission des paquets `aiws` à aiworkspace
- `src/frame/desktop/src/sysdlg/app_installer/` : la boîte de dialogue d’installation unique
- `src/frame/opendan/src/skill_packages.rs` : règles d’installation des paquets de compétences
- `src/frame/msg_center/src/notify_apps.rs` : vérification de l’autorisation `msg-center/notify`
- `src/kernel/scheduler/src/install_plan_executor.rs` : attribution des numéros d’ordre et des noms d’hôte dans le registre
- `publish/aios/entrypoint.sh` : choix de Deno ou de Python selon le point d’entrée dans l’image Worker

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Registre des types PIKG](../../design/pikg/types.md)
- [Vue d’ensemble de la documentation PIKG](../../design/pikg/README.md)
- [Cycle de vie des applications BuckyOS et responsabilités de l’infrastructure](<../../design/app_service/BuckyOS App基础设施职责边界.md>)
- [Exigences pour les conteneurs paios](../../design/app_service/paios容器需求.md)
- [Les applications dans buckyos (ancienne version)](<../../design/sdk/buckyos app.md>)
