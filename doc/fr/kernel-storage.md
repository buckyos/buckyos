<!-- source: doc/zh_CN/kernel-storage.md blob: c9d1d7401cf58d0a8fe9cf632021eb5a81d2170c -->
# Noyau : RDB, DFS et NamedStore

Pour que BuckyOS puisse sauvegarder, restaurer et migrer d’un appareil à l’autre, le système doit savoir, pour chaque donnée, ce qu’elle est, à qui elle appartient et si sa perte est grave. C’est pourquoi BuckyOS ne laisse pas les services et les applications écrire des fichiers où bon leur semble ; il fournit plutôt plusieurs ressources de stockage : des instances de base de données relationnelle (RDB, Relational Database) ; NamedStore, accessible par identifiant d’objet ; les buckets, qui expriment « ce qu’il faut garder » au-dessus de NamedStore ; et un système de fichiers pour les données qui ont vraiment besoin d’une sémantique de dossier. Cet article explique en quelles catégories se répartissent les données, quelle ressource chacune utilise, où elle se trouve dans le répertoire d’exécution, et les différences entre une Zone qui n’a qu’un OOD (Owner Online Device, le nœud qui héberge les services centraux comme system-config) et une Zone à plusieurs nœuds. Il s’adresse aux développeurs qui conçoivent les données persistantes d’un service ou d’une application, et aux exploitants qui doivent comprendre ce que couvre la sauvegarde ; après l’avoir lu, vous devriez pouvoir choisir le bon emplacement pour une nouvelle donnée et la retrouver sous `/opt/buckyos/`.

## Les catégories de données

| Donnée | Stockée avec | Accès | Emplacement |
| --- | --- | --- | --- |
| Configuration de la Zone : utilisateurs, appareils, services, autorisations, résultats d’ordonnancement | system-config (la source de vérité KV de la Zone) | kRPC | `local/system_config/` sur l’OOD |
| Enregistrements métier structurés | Instances RDB | Chaîne de connexion obtenue par `rdb_mgr` de `buckyos-api` | Selon la partition, voir plus bas |
| Objets immuables et contenu des fichiers | NamedStore | Identifiant d’objet | `storage/named_store*/` |
| « Ces objets, je veux les garder » | Buckets | `bucket.*` et `/bucket/v1` de nfs-server | Index dans `data/nfs-server/bucket-index.db`, contenu dans NamedStore |
| Données qui ont besoin d’une sémantique de dossier : fichiers des utilisateurs, répertoires de travail des Agents, compatibilité avec les anciennes applications | Le système de fichiers fourni par nfs-server | `cyfs:///`, `/nfs/v1` | `data/` |
| Messages qui doivent être remis | kmsg | kRPC | `local/kmsg/` |

Les identités et les clés (`etc/`, `security/`, `local/identity/`) sont traitées autrement ; voir [Données essentielles, sauvegarde et restauration](../../sdk/fr/enterprise/backup-and-key-data.md). Pour kmsg, voir [Flux du noyau : kevent et kmsg](flow-kevent-kmsg.md) ; pour system-config, voir [Noyau : system-config](kernel-system-config.md).

Pour choisir l’emplacement d’une nouvelle donnée, posez-vous quatre questions dans l’ordre :

1. Est-ce un enregistrement structuré qu’on interrogera par champ ? Si oui, utilisez une RDB. Dans les tables, stockez des identifiants d’objet ou des noms dans des buckets, pas des chemins locaux.
2. Est-ce un objet immuable (un message, une publication, un paquet, un instantané) ? Si oui, écrivez-le dans NamedStore, puis liez-le à un bucket de type `object`.
3. Est-ce une suite d’octets (un fichier téléversé, une image, un produit de build) ? Si oui, écrivez-la dans NamedStore, puis liez-la à un bucket de type `data`.
4. Faut-il absolument une sémantique de système de fichiers (un dossier d’utilisateur, un fichier qu’un programme externe doit ouvrir par son chemin) ? Dans ce cas seulement, utilisez le système de fichiers.

## RDB : des instances de base de données gérées par le système

Les services et les applications ne décident pas eux-mêmes où placer leurs fichiers SQLite. Ils déclarent `rdb_instances` dans leur spec de service ou leur manifeste d’application, et à l’exécution ils obtiennent une chaîne de connexion par nom d’instance avec `rdb_mgr::get_rdb_instance`. Les déclarations des services système sont écrites dans `system_config_builder.rs` de l’ordonnanceur et stockées dans `services/<name>/spec` de system-config ; celles des applications sont dans `users/<user>/apps/<appid>/spec`.

La configuration d’une instance comprend :

- `backend` : `sqlite` (par défaut) ou `postgres` ;
- `version` et `schema` : un jeu d’instructions de création de tables par backend ;
- `connection` : la chaîne de connexion, facultative ;
- `partitions` : les partitions à utiliser.

Sans `connection`, la base SQLite est `<partition_dir>/<instance_name>.db`. Si vous écrivez vous-même la chaîne de connexion, le chemin doit être développé à partir de l’espace réservé `$partdata` (ou `$appdata`) : les chemins absolus sont interdits, et `../` ne peut pas servir à sortir du répertoire de la partition. Le backend Postgres exige une chaîne de connexion configurée explicitement.

La partition détermine le répertoire du fichier de base de données, et aussi son cycle de vie :

| Partition | Services système | Applications | Signification |
| --- | --- | --- | --- |
| `user_data` (par défaut) | `data/<appid>/` | `data/<user>/<appid>/` | Données de l’utilisateur ou de la Zone |
| `cache` | `data/cache/<appid>/` | `data/cache/<user>/<appid>/` | Données dérivées qui peuvent être reconstruites |
| `local` | `local/<appid>/` | Interdit | État d’exécution de la machine locale ; en cas de perte, reconstruit à partir d’une base vide |
| `storage` | `storage/<appid>/` | Interdit | Données persistantes de l’infrastructure du noyau |

Sur une Zone de développement, on trouve des fichiers comme ceux-ci :

- sous `data/msg-center/` se trouvent les bases de msg-center ;
- `data/nfs-server/bucket-index.db` est l’index des buckets, lui-même une instance RDB de la partition `user_data` ;
- l’instance de task-manager déclare à la fois les partitions `user_data` et `local`, avec des bases respectivement dans `data/task-manager/` et `local/task-manager/`.

> **Prévu :** La RDB distribuée n’est pas implémentée. La partition `storage` ne fait que lui réserver une place ; aujourd’hui, toutes les instances sont des fichiers SQLite locaux.

## NamedStore : accès par identifiant d’objet

Un objet nommé est un objet immuable identifié par un hachage de son contenu ; son identifiant s’appelle identifiant d’objet, il est calculé à partir du contenu et peut être vérifié sans connexion au réseau. NamedStore conserve deux sortes de choses par identifiant d’objet :

- les objets : FileObject, DirObject et divers objets structurés, dont le corps est stocké dans des tables SQLite ;
- les chunks : les blocs en lesquels le contenu d’un fichier est découpé, chacun stocké comme un fichier.

Le NamedStore de chaque nœud est décrit par `storage/named_store.json`. La configuration par défaut comporte trois shards de même poids, `named_store1`, `named_store2` et `named_store3`. À l’écriture, un hachage cohérent Maglev choisit le shard d’après l’identifiant d’objet. Chaque répertoire de shard contient :

- `named_store.db` : les objets, l’état des chunks, les pins, les relations de référence ;
- `chunks/` : les fichiers des chunks.

Un chunk peut aussi être enregistré comme « lien local » vers un fichier local existant, sans en faire une copie supplémentaire. Les fichiers de poids des modèles locaux sont enregistrés de cette façon.

Les processus n’accèdent pas tous à NamedStore de la même façon :

- Les processus dont le type d’exécution est `Kernel` ou `KernelService` (les services système lancés directement par node-daemon, comme msg-center et nfs-server) ouvrent directement le NamedStore du nœud local avec `get_local_named_store`, et peuvent poser des pins.
- Les applications et les Agents accèdent au proxy `/ndm/proxy/v1` de nfs-server par la passerelle locale ; les clients extérieurs à la Zone accèdent au même proxy par l’adresse publique de la Zone, et c’est nfs-server qui décide des autorisations. Les téléversements depuis le navigateur passent par `/ndm/v1/uploads` (téléversement par segments compatible tus).

Un identifiant d’objet n’emporte par lui-même ni responsabilité de conservation ni droit de lecture. Qu’un objet soit conservé ou non dépend de l’existence d’un pin (une marque de conservation) :

- Chaque pin enregistre un détenteur et une portée. `Recursive` conserve l’objet avec ses objets enfants et ses chunks, `Lease` ne conserve que l’objet lui-même, et `Skeleton` conserve l’objet lui-même et arrête la cascade vers le bas.
- Les objets et les chunks qui n’ont aucun pin et ne sont référencés ni par un autre objet ni par le système de fichiers sont supprimés par le ramasse-miettes (GC, garbage collection). Ni les uns ni les autres ne sont supprimés moins de 24 heures après leur dernière lecture ou écriture, ce qui laisse à celui qui les a écrits le temps de les conserver.

Sur une Zone de développement, dans le premier shard, la grande majorité des pins ont un détenteur qui commence par `bucket:`, c’est-à-dire un bucket. Il y a aussi quelques détentions de courte durée pendant un traitement, comme `ndm-hold:` et `ndm-upload:`.

## Buckets : noms et conservation

Un bucket est l’espace de noms d’une application au-dessus de NamedStore : chaque nom (clé) d’un bucket pointe vers un identifiant d’objet, et chaque liaison est un engagement de conservation. À la liaison, nfs-server pose un pin sur l’objet avec `bucket:<bucket_id>` comme détenteur ; quand on délie l’objet, le pin est retiré. Quand le même objet est lié par plusieurs buckets, ses octets ne sont stockés qu’une seule fois.

Les identifiants de bucket ont deux formes :

- `user/<appid>/<user>/<name>` : un bucket qui appartient à un utilisateur ;
- `zone/<appid>/_/<name>` : un bucket qui appartient à toute la Zone.

Ils sont déclarés à l’un de deux endroits :

- Les applications les écrivent dans `service_config_tips.buckets` de `dapp_meta/app.json`, et indiquent leur quota avec `storage_quota_mib`. À l’installation, control-panel copie ces déclarations (avec `rdb_instances`) dans le `spec_config` de la spec de l’application.
- Les services système les ont dans le `spec_config.buckets` que l’ordonnanceur génère pour eux.

Un bucket est créé à sa première utilisation.

Il existe deux types de buckets : les buckets `data` lient des fichiers et des répertoires, se lisent comme des flux d’octets et sont aussi exposés par une interface compatible S3 (l’API de stockage objet d’Amazon S3) ; les buckets `object` lient d’autres objets et se lisent comme des corps d’objet. Chaque bucket a aussi une politique de données, `data_policy`, d’après laquelle le système décide comment conserver son contenu et comment compter le quota :

| `data_policy` | Usage | Conservation |
| --- | --- | --- |
| `documents` | Contenu créé par l’utilisateur ou qu’il veut explicitement garder | Pin `Recursive` ; aucune date d’expiration autorisée |
| `app_data` | Données nécessaires au fonctionnement de l’application et coûteuses à reconstruire | Pin `Recursive` |
| `collected` | Contenu créé par d’autres, que l’utilisateur a délibérément mis de côté ; la source est enregistrée à la liaison | Pin `Recursive` ; aucune date d’expiration autorisée |
| `ambient` | Contenu créé par d’autres, appréciable mais dont on peut se passer ; la source est enregistrée à la liaison | `Lease` : seule la présence de l’objet de description est garantie ; le contenu peut être récupéré de nouveau à la source |
| `temp` | Produits intermédiaires d’un traitement | Pin `Recursive` ; date d’expiration obligatoire, 30 jours au plus |
| `cache` | Contenu dérivé qu’on peut reconstruire à partir d’autres sources | Pas de pin. L’entretien en arrière-plan de NamedStore récupère les objets non conservés selon leur date de dernière utilisation ; quand un bucket dépasse son quota souple, les règles de cycle de vie exécutées toutes les heures délient les clés restées le plus longtemps sans lecture |

Les lectures passent toujours par une URL : les navigateurs utilisent `/bucket/v1/<bucket_id>/<key>`, les Agents et la ligne de commande `obj://bucket/<bucket_id>/<key>`. `/bucket/v1` sert en pièce jointe les contenus qui s’exécuteraient, comme le HTML et les scripts. Une écriture ordinaire se fait en deux étapes : écrire d’abord le contenu dans NamedStore (par téléversement ou avec `BucketClient::put_file`), puis le lier au bucket ; un contenu qui ne dépasse pas un chunk (32 Mio) peut aussi être envoyé directement par `PUT` sur `/bucket/v1/<bucket_id>/<key>`, qui l’écrit et le lie en une seule étape. nfs-server fournit aussi une interface compatible S3 sous `/s3/`, à laquelle on accède avec des clés créées par `bucket.create_s3_key`.

nfs-server est le seul processus de la Zone chargé de l’entretien en arrière-plan de NamedStore. Son calendrier d’entretien est le suivant :

| Fréquence | Ce qu’il fait |
| --- | --- |
| Toutes les 30 minutes | Propage les références en cascade, rafraîchit les enregistrements d’accès récents, supprime les pins expirés et, selon le paramètre `named_store_gc_evict` (activé par défaut), récupère les objets et les chunks non conservés (au plus 100 de chaque par shard et par passe, selon la date de dernière utilisation). Rien n’est récupéré tant qu’une nouvelle référence n’a pas atteint le shard de l’objet qu’elle protège |
| Toutes les 10 minutes | Vérifie que l’index des buckets et les pins concordent |
| Chaque jour | Effectue une vérification de cohérence approfondie |
| Toutes les heures | Exécute les règles de cycle de vie des buckets |

## DFS : les données qui ont besoin d’une sémantique de système de fichiers

Le nom DFS vient de « système de fichiers distribué » (Distributed File System) ; dans cet article, il désigne l’arborescence de fichiers que BuckyOS fournit aux données qui ont besoin d’une sémantique de dossier. Elle est fournie par le service de cadre nfs-server.

nfs-server prend chaque répertoire visible de premier niveau sous `$BUCKYOS_ROOT/data/` comme racine d’export et offre l’arborescence `cyfs:///<root>/...`. Dans la Zone, le chemin du protocole est `/nfs/v1`, et l’URL d’objet pour un accès par chemin est `obj://dfs/<path>` (via `/kapi/dfs`). Chaque requête est authentifiée par le jeton de session de l’appelant, puis autorisée selon la liste de contrôle d’accès (ACL) du chemin. Le système de fichiers lui-même n’est rien d’autre que des répertoires locaux ; en plus, nfs-server tient dans `data/.fsdb/` le fichier `filedb.sqlite` (nœuds virtuels, liaisons, partages, aperçus et autres informations que le système de fichiers local ne sait pas exprimer) et une zone de transit pour les téléversements.

Les principaux répertoires :

- `home/<user>/` : les fichiers de l’utilisateur. Le répertoire de données de compatibilité d’une application est `home/<user>/.local/share/<appid>/`, et le répertoire racine d’un Agent est `home/<user>/agents/<agent_id>/`.
- `home/<user>/Apps/<App>/<bucket>/`, `home/<user>/Collected/<App>/<bucket>/` : nfs-server projette les buckets `data` de politique `documents` et `collected` sous forme de dossiers en lecture seule. Ce ne sont pas de vrais répertoires ; y supprimer un fichier revient à le délier dans le bucket.
- `srv/` : les données partagées au niveau de la Zone.

Quand l’édition du produit installé est `lite`, nfs-server affiche aussi les fichiers propres à cet ordinateur comme un espace distinct, qui ne fait pas partie de l’espace de données de la Zone.

> **Prévu :** Le système de fichiers distribué DCFS n’est pas encore implémenté ; aujourd’hui, `cyfs:///` est le répertoire `data/` du nœud qui exécute nfs-server. Le NamedFileSystem du dépôt cyfs-ndn (une conception qui associe des métadonnées de chemin `fs_meta` à NamedStore) n’est pas utilisé par nfs-server.

## Correspondance avec le répertoire d’exécution

| Répertoire | Contenu |
| --- | --- |
| `data/` | L’arborescence de fichiers de nfs-server (`home/`, `srv/`) ; la partition RDB `user_data` (`data/<service>/`, `data/<user>/<appid>/`) ; `data/cache/` (la partition RDB `cache` et les caches reconstructibles) ; `data/var/` ; `data/.fsdb/` |
| `storage/` | `named_store.json` et les shards ; la partition RDB `storage` ; le stockage propre aux instances d’application (applications de script, Agents), `storage/apps/<runtime_key>/` |
| `local/` | L’état de la machine locale : `system_config/`, `kmsg/`, la partition RDB `local` (comme `local/task-manager/`), la partie publique des certificats `identity/`, `node_daemon/`, etc. |

La sauvegarde de la machine entière est faite par `node_updater export`. Elle comprend `data`, `storage`, `local`, `etc`, `security`, etc., et ignore les caches comme `data/cache` et `local/did_docs`, ainsi que les fichiers propres à cette machine. La partition RDB `cache` n’est donc pas sauvegardée, tandis que la partition `local` (y compris les données de system-config et de kmsg) fait partie de la sauvegarde de la machine entière.

## Un seul OOD et plusieurs nœuds

Dans une Zone à un seul OOD (BuckyOS Desktop est toujours de ce type), tous les services sont sur la même machine, tous les répertoires ci-dessus sont sur son disque, et `cyfs:///` correspond directement à `data/`.

Avec plusieurs nœuds, chaque nœud a ses propres `data/`, `storage/` et `local/`, et les données suivent les instances :

- L’ordonnanceur ne place les instances de service que sur des nœuds OOD ou Server. Les fichiers de base RDB d’un service se trouvent sur le nœud où il s’exécute.
- nfs-server n’a qu’une seule instance. L’arborescence de fichiers, l’index des buckets et l’entretien de NamedStore se trouvent tous sur le nœud où il s’exécute.
- Chaque nœud a son propre NamedStore. Les services système de type `Kernel` et `KernelService` écrivent dans le NamedStore du nœud local ; les autres processus lisent et écrivent par le proxy de nfs-server, et leurs données aboutissent dans le NamedStore du nœud où s’exécute nfs-server. Si un service système n’est pas sur le même nœud que nfs-server, les objets qu’il écrit dans le NamedStore de son nœud ne peuvent pas être liés à des buckets (la liaison exige que l’objet soit dans le NamedStore de nfs-server), et aucun processus de ce nœud n’assure la récupération en arrière-plan.
- Le system-config de chaque OOD est un stockage indépendant, sur une seule machine ; voir « Haute disponibilité » dans [Noyau : system-config](kernel-system-config.md).
- Quand une instance passe sur un autre nœud, ses données ne sont pas migrées automatiquement.

> **Prévu :** Plusieurs capacités qui rendraient les données indépendantes d’un nœud particulier ne sont pas encore en place :
>
> - DCFS, un système de fichiers qui couvre plusieurs nœuds ;
> - la RDB distribuée ;
> - le placement des shards de NamedStore sur plusieurs appareils : cyfs-ndn a des backends distants et des dispositions qui tiennent compte des appareils, mais BuckyOS ne configure pour l’instant que des shards locaux ;
> - la réplication de system-config entre plusieurs OOD : le dépôt contient `src/kernel/klog`, fondé sur Raft, mais il n’est pas raccordé à system-config et n’est pas installé avec le système.

## Implémentation

- `src/kernel/buckyos-api/src/rdb_mgr.rs` : configuration des instances RDB, répertoires des partitions, développement des chaînes de connexion et vérification des chemins
- `src/kernel/buckyos-api/src/task_mgr.rs`, `task_dispatcher.rs`, `msg_center_client.rs` : déclarations des instances RDB par défaut des services système
- `src/kernel/scheduler/src/system_config_builder.rs` : déclarations `rdb_instances` et `buckets` des services système
- `src/kernel/buckyos-api/src/app_doc.rs` : `service_config_tips` dans le manifeste d’application (`rdb_instances`, `buckets`, `storage_quota_mib`)
- `src/kernel/buckyos-api/src/runtime.rs` : `get_named_store`, `get_local_named_store`, `get_remote_named_store`
- `src/kernel/buckyos-api/src/named_store_client.rs` : `RuntimeNamedStore`, avec deux backends, local et proxy
- `src/kernel/buckyos-api/src/bucket_client.rs` : `BucketClient`, URL des buckets, instance `bucket-index`, `bucket_event_id`
- `src/kernel/buckyos-api/src/nfs_server_client.rs` : paramètres de nfs-server (dont `named_store_gc_evict`)
- `src/frame/nfs_server/src/main.rs`, `config.rs` : `data/` comme racine en mode service, découverte des racines d’export
- `src/frame/nfs_server/src/server.rs` : routes `/nfs/v1`, `/ndn`, `/ndm/*`, `/bucket/v1`, `/s3`, `/kapi/nfs-server`, `/kapi/dfs`
- `src/frame/nfs_server/src/filedb.rs`, `filedb.sql` : filedb
- `src/frame/nfs_server/src/bucket/` : kRPC des buckets, plan de données HTTP, S3, projection dans Files, boucle d’entretien
- `src/frame/nfs_server/src/ndm/` : téléversements, proxy et détentions
- `src/frame/nfs_server/src/obj_provider.rs` : `obj://dfs` et `/kapi/dfs/obj`
- `src/frame/control_panel/src/app_install_deployer.rs` : à l’installation, écriture dans la spec des `rdb_instances` et `buckets` déclarés par l’application
- `src/kernel/node_daemon/src/app_loader.rs` : stockage propre aux instances d’application, `storage/apps/<runtime_key>/`
- `src/kernel/buckyos-api/src/app_lifecycle.rs` : répertoires de données des applications et répertoires racines des Agents
- `src/buckyos-kit/src/path.rs` du dépôt buckyos-base : conventions des répertoires comme `data/`, `local/` et `storage/`
- `src/kernel/sys_config_service/src/sled_provider.rs` : stockage sled de system-config
- `src/kernel/kmsg/src/sled_msg_queue.rs` : stockage de kmsg
- `src/kernel/node_updater/src/backup/scope.rs` : périmètre de la sauvegarde de la machine entière
- `src/kernel/node_daemon/src/node_daemon.rs` : démarrage de system-config sur l’OOD
- `src/kernel/scheduler/src/scheduler.rs` : instances placées uniquement sur des nœuds OOD et Server
- `src/kernel/klog/`, `src/kernel/klog_daemon/` : réplication de journal fondée sur Raft (non raccordée)
- `src/rootfs/storage/named_store.json` : configuration par défaut des shards de NamedStore
- `src/rootfs/etc/boot_gateway.yaml` : routes de passerelle pour `/ndm`, `/bucket`, `/s3`, `/ndn`, `/nfs/v1`, `/kapi/dfs`
- cyfs-ndn `src/named_store/` : NamedStore, la disposition des shards, les pins et le GC
- cyfs-ndn `src/bucket_store/` : index des buckets, politiques de données, cycle de vie, instantanés
- cyfs-ndn `src/s3_gateway/` : encodage et décodage du protocole S3

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Orientation de l’architecture de stockage des données sur disque de BuckyOS](<../../design/arch/buckyos 数据落盘架构方向.md>)
- [Besoins d’amélioration des partitions de données de rdb_mgr](<../../design/arch/rdb_mgr 数据分区改进需求.md>)
- [Conception des buckets d’objets d’application (Bucket)](<../../design/arch/应用对象桶 Bucket 设计.md>)
- [Les chemins (Path) dans BuckyOS](../../design/path_usage.md)
- [Les données clés du système](<../../design/key data.md>)
