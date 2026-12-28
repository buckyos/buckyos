<!-- source: doc/zh_CN/kernel-system-config.md blob: f8ba1761d5bccc602210ed12fb1c2661877d359d -->
# Noyau : system-config

system-config est le service KV du noyau de BuckyOS qui conserve l’état de la Zone ; c’est aussi la « source de vérité » de toute la Zone : utilisateurs, appareils, services, autorisations et résultats d’ordonnancement y sont tous écrits. Cet article s’adresse aux développeurs qui veulent comprendre le noyau de BuckyOS, ou qui doivent lire et écrire de la configuration dans des services système. Il explique pourquoi system-config est conçu ainsi, comment l’espace des clés est organisé, en quelles catégories se répartissent les données, comment la cohérence et les autorisations des lectures et écritures sont garanties, et où en est la haute disponibilité avec plusieurs OOD.

Dans cet article, une Zone est un cloud logique formé par un groupe d’appareils appartenant au même propriétaire, et le périmètre de base que BuckyOS gère et ordonnance ; un OOD (Owner Online Device) est un nœud de la Zone qui héberge les services centraux comme system-config et l’ordonnanceur.

## Pourquoi une source de vérité

Les appareils d’une Zone vont et viennent ; les services sont installés, mis à niveau, arrêtés ; les utilisateurs et les autorisations changent aussi. Si cet état était dispersé dans le stockage propre à chaque service, les services devraient se notifier et se synchroniser les uns les autres, et en cas de problème il serait difficile de répondre à la question « à quoi le système devrait-il ressembler maintenant ».

BuckyOS écrit l’état du plan de contrôle dans un unique stockage KV, autour duquel travaillent tous les composants du noyau :

- Les points d’entrée de gestion (par exemple le Control Panel) écrivent l’intention de l’utilisateur sous forme de « spec », c’est-à-dire d’état souhaité ;
- L’ordonnanceur lit tout l’état, en déduit ce que chaque nœud doit exécuter, où joindre les services et qui a quelles autorisations, et réécrit les résultats ;
- Sur chaque nœud, node-daemon lit la configuration écrite pour son nœud, amène le nœud à l’état cible, puis signale en retour la situation réelle ;
- Chaque service y lit ses propres paramètres et les adresses des autres services.

Les composants ne s’envoient pas de commandes ; ils coopèrent en écrivant et en lisant des données. Les avantages : les objectifs du système et son état actuel peuvent être consultés directement ; une décision de l’ordonnanceur ne dépend que du jeu de données qu’il a lu, et avec les mêmes données on peut la reproduire hors ligne ; tout composant, après un redémarrage, peut reprendre son travail en relisant.

Il y a deux contreparties. D’abord, system-config doit être disponible avant la plupart des services ; il est sur le chemin critique du démarrage (voir [Flux du noyau : amorçage](flow-boot.md)). Ensuite, ce n’est pas un centre de configuration distribué généraliste comme etcd ou Consul : il n’y a pour l’instant ni abonnement aux changements, ni réplication des données entre nœuds. BuckyOS vise des Zones de particuliers, de familles et de petites organisations, où le volume de données et la fréquence des écritures sont faibles ; l’interrogation périodique et les transactions suffisent.

## Service et stockage

system-config est un processus indépendant ; son code source se trouve dans `src/kernel/sys_config_service/`. Il tourne sur l’OOD, et c’est node-daemon qui le démarre et le surveille.

- Il fournit son service par kRPC (le protocole RPC entre services système), au chemin `/kapi/system_config` sur le port 3200. Le chemin racine du même port héberge aussi le service de résolution DID de la Zone, qui répond aux requêtes portant sur les documents DID des appareils, des utilisateurs, etc. de la Zone.
- Les données sont conservées dans la base de données embarquée sled, dans le répertoire `$BUCKYOS_ROOT/local/system_config/` (`$BUCKYOS_ROOT` vaut par défaut `/opt/buckyos`).
- Les valeurs sont toujours des chaînes. Le système écrit généralement du JSON, mais aussi du JWT (des documents DID signés) et du PEM (des clés privées). La structure d’une valeur est une convention du composant qui l’écrit ; à l’exception de quelques clés (par exemple `users/<user>/profile`, voir « Autorisations » plus bas), system-config ne vérifie pas le contenu des valeurs.
- Le préfixe `__meta/` est réservé au service lui-même : `__meta/schema_version` enregistre la version du format de stockage (actuellement `1` ; à l’ouverture d’une base existante dont la version ne correspond pas, le service refuse de démarrer), et `__meta/revision/<key>` enregistre la révision de chaque clé. Les clients ne peuvent ni lire ni écrire ce préfixe, qui n’apparaît pas non plus dans les listages.

Selon leur emplacement, les appelants y accèdent à des adresses différentes :

| Appelant | Adresse |
| --- | --- |
| Services système sur l’OOD (services du noyau et services de cadre) | `http://127.0.0.1:3200/kapi/system_config`, connexion directe |
| Services système sur les autres nœuds ; applications et Agents sur n’importe quel nœud | `http://127.0.0.1:3180/kapi/system_config`, transmis à l’OOD par la NodeGateway locale (le cyfs-gateway local) ; dans un conteneur, `127.0.0.1` est remplacé par l’adresse donnée par la variable d’environnement `BUCKYOS_HOST_GATEWAY` |
| Navigateurs et applications clientes | `/kapi/system_config` sous l’adresse publique de la Zone |

Le code Rust y accède par `SystemConfigClient` (`src/kernel/buckyos-api/src/system_config.rs`), généralement obtenu avec `get_system_config_client()` du runtime ; les requêtes portent automatiquement le jeton de session de l’identité courante. Pour lire et écrire ses propres paramètres, un service utilise `get_my_settings()` et `update_my_settings()` du runtime, sans avoir à construire lui-même les noms de clés (voir [BuckyOS Runtime](../../sdk/fr/runtime.md)).

### Interface

| Méthode | Rôle |
| --- | --- |
| `sys_config_get` | Lit une clé et renvoie la valeur et sa révision |
| `sys_config_set` | Écrit une clé, en l’écrasant si elle existe |
| `sys_config_create` | N’écrit que si la clé n’existe pas ; échoue si elle existe déjà |
| `sys_config_delete` | Supprime une clé ; échoue si la clé n’existe pas |
| `sys_config_append` | Ajoute une chaîne à la fin de la valeur existante |
| `sys_config_set_by_json_path` | Traite la valeur comme du JSON et n’en modifie que quelques chemins |
| `sys_config_list` | Liste les enfants directs d’un préfixe |
| `sys_config_exec_tx` | Exécute atomiquement un groupe d’opérations d’écriture, avec éventuellement une condition de révision |
| `dump_configs_for_scheduler` | Exporte en une fois toutes les clés de six préfixes ; seuls l’ordonnanceur et node-daemon peuvent l’appeler |
| `sys_refresh_trust_keys` | Recharge les clés publiques de confiance et la politique d’autorisations |
| `sys_config_resolve_oauth_did` | Lors d’une connexion avec l’identité d’une autre Zone, résout le DID de la Zone d’origine |

## L’espace des clés

Les clés sont des chemins séparés par `/`. Les branches de premier niveau sont `boot`, `devices`, `users`, `security`, `services`, `nodes` et `system` ; `resolver` apparaît aussi une fois que le service de résolution DID de la Zone a enregistré des documents. Le tableau ci-dessous liste les principales clés que les composants du système lisent et écrivent réellement :

| Clé | Contenu | Principal écrivain | Principal lecteur |
| --- | --- | --- | --- |
| `boot/config` | La configuration d’amorçage de la Zone : document DID de la Zone, liste des OOD, clé publique de verify-hub, etc. | L’ordonnancement d’amorçage au premier démarrage | system-config lui-même (racine de confiance), l’ordonnanceur, la résolution DID |
| `devices/<node>/doc` | Le document DID de l’appareil (JWT) | node-daemon, qui l’enregistre au démarrage | Résolution DID, vérification d’identité |
| `devices/<node>/info` | Informations d’exécution de l’appareil : CPU, mémoire, GPU, IP, observations réseau, etc. | node-daemon, toutes les 30 secondes | L’ordonnanceur, qui en tire les nœuds |
| `users/<user>/settings` | Données de référence du compte : type, état, groupes, empreinte du mot de passe | Initialisation, Control Panel | L’ordonnanceur, le flux de connexion |
| `users/<user>/doc`, `users/<user>/profile` | Le document DID de l’utilisateur (la liaison unique entre compte et DID) ; le profil de l’utilisateur | Control Panel ; l’utilisateur peut modifier son propre profil | Connexion, vérification d’identité |
| `users/<user>/apps/<app>/spec` | L’état souhaité de l’application | Le flux d’installation, Control Panel, l’ordonnanceur | L’ordonnanceur |
| `users/<user>/apps/<app>/install_record` | Enregistrement d’installation | Le flux d’installation | Control Panel |
| `users/<user>/apps/<app>/settings` | Les paramètres propres à l’application | L’application elle-même, l’interface de gestion | L’application elle-même |
| `users/<user>/agents/<agent>/...` | `spec`, `settings`, `profile`, `info` et `install_record` de l’Agent, ainsi que la clé privée propre à l’Agent, `key` | Les flux d’installation et de gestion des Agents | L’ordonnanceur, le runtime des Agents |
| `security/<user>/key`, `security/verify-hub/key` | Clés privées | Initialisation, gestion des comptes | Lisibles seulement par le rôle `kernel` (qui inclut actuellement tous les services système), les appareils OOD, root et `su_admin` |
| `services/<service>/spec` | L’état souhaité d’un service système | Initialisation, flux de gestion | L’ordonnanceur |
| `services/<service>/instances/<node>` | Le signalement de l’instance sur un nœud | Le service lui-même ou node-daemon | L’ordonnanceur |
| `services/<service>/info` | Informations de découverte du service : nœuds et ports disponibles | L’ordonnanceur | Les appelants, la configuration des passerelles |
| `services/<service>/settings` | Les paramètres propres au service | Le service lui-même, l’interface de gestion | Le service lui-même |
| `nodes/<node>/config` | Configuration de nœud : quels services du noyau et quelles instances d’application ce nœud doit exécuter, et l’état cible de chacun | L’ordonnanceur | node-daemon |
| `nodes/<node>/gateway_info`, `nodes/<node>/gateway_config` | Informations de routage et configuration de la passerelle de ce nœud | L’ordonnanceur | node-daemon, qui les écrit pour le cyfs-gateway local |
| `nodes/<node>/settings` | Paramètres réglables du nœud | Control Panel | L’ordonnanceur |
| `system/rbac/policy` | La partie générée dynamiquement de la politique d’autorisations | L’ordonnanceur | system-config et tous les services qui font de l’autorisation |
| `system/app_registry` | Registre des applications : attribue à chaque application un numéro d’ordre et un nom d’hôte | Le flux d’installation | L’ordonnanceur, le flux d’installation |
| `system/scheduler/snapshot` | Instantané du tour d’ordonnancement précédent | L’ordonnanceur | L’ordonnanceur |
| `system/scheduler/install_plan_executions/<id>` | Enregistrements d’exécution des plans d’installation | L’ordonnanceur | Control Panel |
| `system/content_registry` | Registre des gestionnaires de contenu : quelle application peut ouvrir quel type de contenu | L’ordonnanceur | Les applications, Desktop |
| `system/buckyos_info` | Version du système, numéro de build, dates d’installation et de mise à jour | L’ordonnancement d’amorçage au premier démarrage ; rafraîchi par system-config après une mise à niveau du système | Control Panel, `buckyos system status` |
| `resolver/cache/<DID>/...` | Documents servis par le service de résolution DID de la Zone, par exemple les documents DID des groupes et les AppDoc des applications propres à la Zone | msg-center, quand il publie le DID d’un groupe ; control-panel, quand il met une application en rayon | La résolution DID sur le même port |

Deux précisions :

- L’identifiant de service d’une instance d’application est `<app_id>@<user_id>` (AppInstanceId) ; les signalements d’instance et les informations de service des applications se trouvent donc aussi sous `services/`, par exemple `services/<app_id>@<user_id>/info`.
- Pour changer le comportement du système, il faut modifier l’état souhaité (les diverses clés `spec`), et non la sortie de l’ordonnanceur (`nodes/<node>/config`, `services/<service>/info`). La sortie de l’ordonnanceur est déduite de ses entrées ; une modification manuelle peut être écrasée au tour suivant, ou ne plus correspondre à l’instantané de l’ordonnanceur.

## Quatre catégories de données

Le dernier segment d’un nom de clé indique à peu près la nature des données. BuckyOS utilise sans cesse les quatre catégories suivantes :

| Catégorie | Signification | Exemples |
| --- | --- | --- |
| Info | Informations signalées à l’exécution ; écrites par celui qui les signale, en lecture seule pour les autres rôles | `devices/<node>/info`, `services/<service>/instances/<node>` |
| Settings | Configuration réglable par les utilisateurs ou les administrateurs ; le système ne la modifie jamais automatiquement | `users/<user>/settings`, `services/<service>/settings`, `users/<user>/apps/<app>/settings`, `nodes/<node>/settings` |
| Config | Configuration d’exécution construite automatiquement par le système ; les utilisateurs ne doivent pas la modifier à la main | `boot/config`, `nodes/<node>/config`, `nodes/<node>/gateway_config`, `system/rbac/policy` |
| Doc | Documents qui ont un émetteur, sont vérifiables et généralement en lecture seule | `devices/<node>/doc`, `users/<user>/doc` ; l’AppDoc d’une application est aussi intégré à la spec de l’application |

Il existe en outre deux autres sortes de clés courantes : `spec` est un état souhaité, écrit par le flux d’installation ou par un point d’entrée de gestion, et consommé par l’ordonnanceur ; `profile` est le profil d’un utilisateur ou d’un Agent, que l’intéressé peut modifier. `services/<service>/info` contient « info » dans son nom, mais c’est un résultat que l’ordonnanceur agrège à partir des signalements d’instance ; par nature, il est plus proche de Config.

Distinguer ces catégories sert à préciser qui est responsable d’une donnée : une Info périmée signifie que celui qui la signale a un problème ; une Config modifiée à la main risque d’être écrasée au tour suivant ; le système ne touche jamais aux Settings, donc un réglage erroné doit être corrigé par une personne. Les autorisations suivent à peu près ce découpage : un service peut écrire ses propres Info et Settings, et ne peut que lire sa propre spec.

## Cohérence : révisions, transactions et cache

system-config n’a qu’un processus de service et une base de données ; côté serveur, un verrou global protège le stockage et les requêtes sont exécutées l’une après l’autre. Côté serveur, une lecture voit donc toujours toutes les écritures réussies qui la précèdent.

Chaque clé a une révision, incrémentée à chaque écriture et renvoyée avec la valeur à la lecture. Outre l’écriture d’une seule clé, il existe trois façons courantes d’écrire :

- `create` ne réussit que si la clé n’existe pas. Il convient à l’initialisation et évite d’écraser des données existantes.
- `set_by_json_path` ne modifie que quelques chemins d’une valeur JSON ; par exemple, l’ordonnanceur ne modifie que `/apps/<app_instance_id>` dans `nodes/<node>/config`, sans toucher aux autres entrées du même document.
- `exec_tx` place un groupe d’opérations (création, mise à jour, ajout, modification par chemin, suppression) dans une seule transaction de base de données : soit toutes prennent effet, soit aucune. Elle peut porter une condition `main_key = {key, revision}` : à la validation, la révision de cette clé doit être égale à la valeur donnée, sinon toute la transaction est rejetée ; quand la transaction réussit, la révision de cette clé est incrémentée, même si la transaction ne l’a pas écrite. Cela permet d’utiliser `main_key` comme verrou optimiste. Par exemple, le flux d’installation prend la révision de `system/app_registry` comme condition pour écrire ensemble le registre, la spec de l’application et l’enregistrement d’installation ; quand plusieurs installations ont lieu en même temps, une seule réussit, et les autres relisent puis réessaient.

Toutes les décisions d’un tour de l’ordonnanceur sont elles aussi réécrites en une seule `exec_tx` ; les nœuds ne lisent donc jamais un résultat d’ordonnancement « à moitié écrit ».

Quand une écriture (`set`, `create`, `delete`, `set_by_json_path` et `exec_tx`, mais pas `append`) touche `boot/config` ou une clé sous `system/rbac/`, system-config recharge les clés publiques de confiance et la politique d’autorisations juste après la validation.

Les clients ont un cache : `SystemConfigClient` ne met en cache que les clés sous `services/` et `system/rbac/`, pour 10 secondes ; une écriture faite par le même client invalide l’entrée de cache correspondante. Quand un autre processus modifie des informations de service ou la politique d’autorisations, il peut donc falloir jusqu’à 10 secondes pour que le changement soit visible. La politique d’autorisations fait exception : quand d’autres services font de l’autorisation par le runtime, un refus contourne le cache, relit une fois la politique et décide à nouveau (au plus une fois par seconde et par processus), pour que les autorisations tout juste accordées prennent effet rapidement. system-config lui-même recharge la politique juste après son écriture.

Il n’y a pour l’instant pas d’abonnement aux changements. L’ordonnanceur et node-daemon lisent tous deux activement toutes les 5 secondes ; un service qui s’intéresse aux changements d’un paramètre doit décider lui-même quand relire. Quelques cas disposent de notifications d’événements à part ; par exemple, quand node-daemon signale les informations de l’appareil, il publie en même temps un événement `/devices/<node>/info` par kevent (le mécanisme de notification d’événements du noyau) (voir [Flux du noyau : kevent et kmsg](flow-kevent-kmsg.md)).

> **Prévu :** Ajouter au client un abonnement aux changements (watch), pour que le cache se rafraîchisse automatiquement quand une valeur change, et réduire l’interrogation périodique.

## Autorisations

### Identité et RBAC

Chaque requête porte un jeton de session émis par verify-hub (le service de connexion unifiée et d’émission des jetons de session). system-config vérifie d’abord le jeton, puis contrôle selon la politique RBAC les identités des deux côtés, utilisateur et application. L’origine des jetons de session, des rôles et des politiques est expliquée dans [Autorisations et confidentialité](permission-and-privacy.md) ; on ne traite ici que ce qui est propre à system-config.

Les clés publiques de confiance proviennent de la clé publique de verify-hub et de celle du propriétaire dans `boot/config`, ainsi que de la clé publique de cet appareil. Quand system-config rencontre un émetteur qui n’en fait pas partie, s’il s’agit d’un compte de niveau administrateur (root ou un compte de type administrateur) ou d’un OOD ou nœud ordinaire enregistré, system-config lit son document DID dans sa propre base pour obtenir la clé publique, et la met en cache.

Le chemin de ressource de la clé `k` est `obj://config/<k>`. Les lectures et les listages vérifient `read`, toutes les sortes d’écriture vérifient `write`, et chaque clé d’une `exec_tx` est vérifiée séparément. Les règles peuvent utiliser un paramètre du même nom qu’un rôle pour désigner le demandeur lui-même ; par exemple, la règle `obj://config/users/{users}/*` du rôle `users` ne permet aux utilisateurs de lire que les clés à leur propre nom, et la règle `obj://config/users/{user}/apps/{app}/settings` du rôle `app` ne permet à une application de lire et d’écrire que ses propres paramètres. Selon la politique par défaut, les utilisateurs ordinaires et les applications ne peuvent lire et écrire que les clés à leur propre nom, et lire la configuration d’amorçage et l’`info` de chaque service ; les services système sous `services/` sont actuellement tous dans le rôle `kernel` et peuvent lire et écrire toutes les clés.

Outre le RBAC, system-config applique quelques vérifications strictes :

- Personne ne peut accéder aux clés sous `__meta/` ;
- Écrire `system/buckyos_dev_config` exige sudo ;
- Une session restreinte ne peut que lire ses propres settings et profile, et écrire son propre profile ;
- Quand un appelant qui n’est pas un gestionnaire d’identités (services système, appareils, root et comptes de type administrateur) écrit `users/<user>/profile`, le DID du profil doit correspondre à celui lié dans `users/<user>/doc`, et il ne peut pas être supprimé ;
- `dump_configs_for_scheduler` ne peut être appelé que par l’ordonnanceur et node-daemon.

### Mode d’amorçage

Dans une Zone toute neuve, il n’y a pas encore de `boot/config` et verify-hub ne tourne pas : personne ne peut obtenir de jeton de session. system-config est alors en mode d’amorçage : il n’accepte que les assertions signées avec la clé privée de cet appareil et dont l’audience (`aud`) est `system-config-bootstrap`. node-daemon utilise ces assertions pour enregistrer l’appareil et pour lancer l’ordonnanceur avec `--boot` afin d’écrire les données initiales. Le mode d’amorçage se ferme quand l’ordonnancement d’amorçage se termine et rafraîchit les clés publiques de confiance, ou quand arrive le premier jeton de session valide de verify-hub, et il ne se rouvre plus. Ensuite, les assertions d’appareil ne gardent que deux capacités : lire et lister, et permettre à node-daemon d’écrire `devices/<node>/doc` et `devices/<node>/info` de cet appareil. Pour le déroulement complet du premier démarrage, voir [Flux du noyau : amorçage](flow-boot.md).

## Haute disponibilité

Aujourd’hui, system-config est sur chaque OOD un stockage indépendant sur une seule machine : node-daemon démarre sur chaque OOD un system-config local et ne se connecte qu’à cette copie locale, et les OOD ne répliquent pas les données entre eux. Les nœuds qui ne sont pas des OOD n’exécutent pas system-config ; ils accèdent à la copie de l’OOD par la NodeGateway locale.

Ce qui est réellement utilisable aujourd’hui, c’est donc une Zone à un seul OOD. Quand cet OOD est arrêté, tout le plan de contrôle de la Zone s’arrête : ni ordonnancement, ni installation, ni connexion ne sont possibles ; les instances qui tournent déjà sur d’autres nœuds ne sont pas arrêtées pour autant, et la convergence reprend quand l’OOD revient. Au premier démarrage d’une Zone à plusieurs OOD, le premier OOD attend que les `devices/<node>/info` de tous les OOD apparaissent dans sa propre base avant de lancer l’ordonnancement d’amorçage, mais les autres OOD n’écrivent que dans leur propre base locale ; cette étape ne s’achève donc pas aujourd’hui.

> **Prévu (partiellement implémenté) :** Une Zone peut avoir 2n+1 OOD, entre lesquels system-config forme un stockage à cohérence majoritaire, de sorte que la Zone reste lisible et modifiable quand une minorité quelconque d’OOD tombe en panne. Ce qui est déjà implémenté : les OOD se découvrent sur le réseau local, ils maintiennent des tunnels rtcp entre eux, et la passerelle dirige les requêtes vers system-config sur tous les OOD (voir « Comment les OOD se trouvent entre eux » dans [Flux du noyau : amorçage](flow-boot.md)). Pas encore implémenté : la réplication des données, les écritures majoritaires, la bascule en cas de panne.

## Implémentation

- `src/kernel/sys_config_service/src/main.rs` : point d’entrée du service, distribution des méthodes kRPC, autorisation, mode d’amorçage, chargement des clés publiques de confiance, `dump_configs_for_scheduler`
- `src/kernel/sys_config_service/src/sled_provider.rs` : stockage sled, révisions, transactions et validations conditionnelles
- `src/kernel/sys_config_service/src/kv_provider.rs` : l’interface de stockage
- `src/kernel/sys_config_service/src/install_info.rs` : maintenance de `system/buckyos_info`
- `src/kernel/sys_config_service/src/zone_did_resolver.rs` : la résolution DID de la Zone sur le même port
- `src/kernel/buckyos-api/src/system_config.rs` : `SystemConfigClient`, le cache client, l’encodage des transactions
- `src/kernel/buckyos-api/src/rbac_config.rs` : le modèle et la politique RBAC par défaut, le chargement et la synchronisation de la politique
- `src/kernel/buckyos-api/src/runtime.rs` : choix de l’adresse de system-config, `get_my_settings` / `update_my_settings`, autorisation côté service
- `src/kernel/buckyos-api/src/control_panel.rs` : les structures de configuration de nœud comme `NodeConfig`, l’écriture des signalements d’instance
- `src/kernel/buckyos-api/src/app_mgr.rs` : les structures des specs de service, des signalements d’instance, des informations de service, etc.
- `src/kernel/buckyos-api/src/app_schema.rs` : la structure de `system/app_registry`
- `src/kernel/buckyos-api/src/app_install.rs`, `src/kernel/buckyos-api/src/app_availability.rs`, `src/kernel/buckyos-api/src/scheduler_client.rs` : nommage des clés liées à l’installation
- `src/kernel/scheduler/src/system_config_agent.rs` : génération de `system/rbac/policy`
- `src/kernel/scheduler/src/system_config_builder.rs` : les clés initiales écrites au premier démarrage
- `src/kernel/node_daemon/src/node_daemon.rs` : démarrage du system-config local, détermination du premier OOD, enregistrement de l’appareil et signalement des informations de l’appareil
- `src/kernel/node_daemon/src/boot.rs` : découverte mutuelle des OOD sur le réseau local
- `src/kernel/node_daemon/src/kernel_mgr.rs` : émission des assertions de connexion pour les services système
- `src/kernel/scheduler/src/main.rs` : l’ordonnancement d’amorçage `--boot`
- `src/kernel/scheduler/src/install_plan_executor.rs` : la transaction d’installation conditionnée par la révision de `system/app_registry`
- `src/frame/msg_center/src/group_publication.rs` : écriture des documents DID des groupes sous `resolver/`
- `src/rbac/` du dépôt buckyos-base : décisions RBAC (`enforce`)
- `src/kRPC/src/session_token.rs` du dépôt buckyos-base : jetons de session et identités sudo

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [system-config Key Reference](../../design/arch/system_config_reference.md)
- [BuckyOS Security Arch](<../../design/arch/BuckyOS Security Arch.md>)
