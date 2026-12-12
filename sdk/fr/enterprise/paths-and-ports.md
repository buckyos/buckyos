<!-- source: sdk/zh_CN/enterprise/paths-and-ports.md blob: 7f8be26505a9b767abe7a6afa7382d84e0f3b098 -->
# Chemins et ports

Cet article liste les répertoires et les ports que BuckyOS utilise sur un serveur : ce que contient chaque sous-répertoire du répertoire d’exécution, lesquels sauvegarder et lesquels peuvent être nettoyés, quels répertoires de l’hôte les conteneurs d’applications peuvent voir ; quels ports doivent être ouverts vers l’extérieur, et lesquels ne doivent être accessibles que depuis la machine elle-même. Il s’adresse aux administrateurs qui planifient le déploiement, les pare-feu et les sauvegardes. Pour les chemins que voient les développeurs d’applications, voir [Porter une application existante](../app-port-existing.md).

## Répertoire d’exécution

Les programmes et les données de BuckyOS se trouvent tous dans le répertoire d’exécution, noté `$BUCKYOS_ROOT` dans la documentation. Sous Linux, il vaut par défaut `/opt/buckyos/`.

Les programmes déterminent le répertoire d’exécution dans cet ordre :

1. La variable d’environnement `BUCKYOS_ROOT`.
2. En remontant depuis le répertoire du programme lui-même, le premier répertoire qui contient `applist.json` (c’est-à-dire `bin/`) ; son parent est le répertoire d’exécution.
3. À défaut, la valeur par défaut.

`security/` se trouve par défaut sous le répertoire d’exécution ; la variable d’environnement `BUCKYOS_SECURITY_ROOT` permet de le placer ailleurs.

### Les sous-répertoires

| Répertoire | Contenu | Sauvegarde |
| --- | --- | --- |
| `bin/` | Programmes du système, un sous-répertoire par service, comme `bin/node-daemon/` et `bin/node-updater/` ; les paquets des applications installées (`bin/pkgs/`) ; `bin/applist.json` | Seul `applist.json` est sauvegardé |
| `libexec/` | Scripts et SDK de l’outil en ligne de commande `buckyos` et des outils d’Agent | Non sauvegardé |
| `tools/` | Outils d’extension : ffmpeg, pandoc, python3 et autres paquets d’outils partagés par tous les Agents du nœud, installés par le système | Non sauvegardé |
| `etc/` | Configuration : identité du nœud, document de Zone, configuration de la passerelle, réseau auquel appartient le nœud | Sauvegardé, sauf les fichiers installés avec les programmes et ceux propres à cette machine |
| `security/` | Clés privées et configuration sensible | Sauvegardé |
| `local/` | Données des services propres à cette machine, dont la base de données de system-config | Sauvegardé, sauf les caches |
| `data/` | Fichiers des utilisateurs, données des applications, bases de données des services, données partagées de la Zone | Sauvegardé, sauf `data/cache/` |
| `storage/` | Stockage persistant du noyau : NamedStore (conserve les objets et les blocs de fichiers par adresse de contenu) | Sauvegardé |
| `logs/` | Journaux de chaque service | Non sauvegardé |
| `tmp/` | Fichiers temporaires | Non sauvegardé |
| `share/`, `licenses/` | Textes des licences | Non sauvegardé |

La colonne « Sauvegarde » indique ce que couvre `node_updater export` ; voir [Données essentielles, sauvegarde et restauration](backup-and-key-data.md).

### Les fichiers à connaître

`etc/` :

- `node_identity.json` : à quelle Zone et à quel propriétaire appartient ce nœud, et le DID du nœud. Si ce fichier existe, le nœud a été activé.
- `zone_document.jwt` : le document de Zone signé par le propriétaire. `<hôte de la Zone>.zone_lkgs.json` est le dernier document de Zone accepté ; `<hôte de la Zone>.zone.json` est un fichier de surcharge local, utilisé par les nœuds activés hors ligne en ligne de commande. Pour leur usage au démarrage, voir [Flux du noyau : amorçage](../../../doc/fr/flow-boot.md).
- `machine.json` : le réseau auquel le nœud se rattache (`buckyos.ai` ou `buckyos.io`). `product.json` : le type d’édition ; `full` exécute des conteneurs, `lite` non ; sans ce fichier, `full` est retenu. Ces deux fichiers appartiennent à cette installation et à cette machine, pas à la Zone : ils ne sont donc pas sauvegardés.
- `boot_gateway.yaml`, `cyfs_gateway.yaml`, `node_gateway*.json`, `user_gateway.yaml`, `post_gateway.yaml` : configuration de la passerelle.
- `scheduler/` : les modèles de démarrage publics de l’ordonnanceur.
- `host_account.json` : le compte Linux qu’utilisent sur cette machine les Agents disposant de l’accès à l’hôte.

`security/` :

- `start_config.json` : la configuration de démarrage écrite à l’activation. Elle contient le document du propriétaire, le nom de la Zone, l’empreinte du mot de passe administrateur et le mode d’hébergement du domaine. Elle sert à initialiser system-config au premier démarrage.
- `<appareil>.<hôte de la Zone>/` (par exemple `ood1.home.example.com/`) : la clé privée d’appareil de ce nœud.
- `dns_credentials/<id>.json` : le jeton du fournisseur DNS. Il n’existe que si le DNS est réglé sur « API DNS ». Permissions 0600 pour le fichier, 0700 pour le répertoire.
- `<domaine>/`, `_.<domaine>/` : la clé privée `server.private.pem` du certificat du domaine de la Zone. La partie publique du certificat, `server.fullchain.pem` et `server.meta.json`, se trouve dans les répertoires de même nom sous `local/identity/`.
- `scheduler/` : les modèles de démarrage privés de l’ordonnanceur.

`local/` :

- `system_config/` : la base de données de system-config. system-config est le stockage clé-valeur de la Zone : utilisateurs, appareils, configuration des services et des applications, autorisations, tout s’y trouve. C’est la source unique de la configuration de la Zone.
- `identity/` : le document DID de l’appareil, et la partie publique du certificat du domaine de la Zone.
- `kmsg/`, `node_daemon/`, `task-manager/` et autres : l’état de chaque service sur cette machine. `did_docs/` est un cache de documents DID.

`data/` :

- `home/<utilisateur>/` : les fichiers de l’utilisateur. On y trouve `.local/share/<ID de l’application>/`, les données des applications, et `agents/<ID de l’Agent>/`, le répertoire de travail d’un Agent (AgentRoot).
- `srv/library/` : la bibliothèque partagée au sein de la Zone. `srv/publish/` : le contenu que la Zone publie vers l’extérieur. `srv/<service>/` : les données persistantes d’un service.
- `<service>/`, `<utilisateur>/<application>/` : les bases de données relationnelles (SQLite) des services système et des applications. `.fsdb/` : la base de données du service de fichiers (nfs-server), qui enregistre les autorisations des fichiers, les partages et des informations similaires.
- `var/<service>/` : les données d’exécution d’un service, par exemple les sessions de connexion et l’état de la passerelle.
- `cache/` : les caches que les services peuvent reconstruire, sous `cache/<service>/` ; les poids des modèles locaux s’y trouvent aussi (`cache/local-models/weights/`). Les fichiers `*.pikg` placés directement sous `cache/` sont les paquets des applications intégrées installées avec le système.

`storage/` : `named_store.json` liste les emplacements de stockage de NamedStore. Par défaut, ce sont les sous-répertoires `named_store1`, `named_store2`, etc. du même répertoire, mais ils peuvent aussi pointer hors du répertoire d’exécution. `apps/<clé d’instance>/` est le stockage propre à chaque instance d’application (applications de script, Agents).

En dehors du répertoire d’exécution, BuckyOS utilise aussi :

- `/etc/systemd/system/buckyos.service` : l’unité du service système.
- `/tmp/buckyos/` : les fichiers temporaires des applications et des services.
- Des volumes nommés Docker : un `buckyos-instance-<clé d’instance>` par instance d’application, plus le volume des outils d’extension `buckyos-tools` partagé par tous les Agents (sous Linux, son contenu est le répertoire `tools/` du répertoire d’exécution).
- Les images Docker `paios/aios` (l’environnement d’exécution des applications et des Agents) et `paios/exttool` (le contenu initial des outils d’extension).

### Ce qui peut être nettoyé et ce qu’il ne faut pas toucher

Peuvent être nettoyés :

- `logs/` : les anciens fichiers de journal.
- `tmp/` et `/tmp/buckyos/` : les fichiers temporaires.
- `data/cache/<service>/` : les caches reconstructibles. Quand l’espace manque, nettoyez-les après avoir arrêté le service ; le prix à payer est de les retélécharger ou de les recalculer. Une fois supprimés, les poids des modèles locaux doivent être retéléchargés. Ne supprimez pas les fichiers `*.pikg` sous `data/cache/`.

Ne modifiez ni ne supprimez à la main : `etc/`, `security/`, `local/`, `storage/`, ni les parties de `data/` autres que `cache/`. Bien que `local/` s’appelle « données locales », la base de données de system-config s’y trouve ; la supprimer revient à perdre la configuration de toute la Zone.

Pour le traitement de ces répertoires à la désinstallation, voir la section « Désinstallation » du [Guide de déploiement en entreprise](deploy.md).

### Ce que voient les conteneurs d’applications

Les applications et les Agents tournent dans des conteneurs Docker et ne voient que les répertoires qui y sont montés :

| Chemin dans le conteneur | Emplacement sur l’hôte | Accès |
| --- | --- | --- |
| `/mnt/buckyos/pkg` | Le paquet de l’application | Lecture seule |
| `/opt/buckyos/instance` | Le volume nommé Docker de cette instance d’application, qui contient la copie de travail du paquet et le cache des dépendances | Lecture-écriture |
| `/opt/buckyos/data/home/<utilisateur>/.local/share/<ID de l’application>` ; pour un Agent, `/opt/buckyos/data/home/<utilisateur>/agents/<ID de l’application>` | Le même chemin sous le répertoire d’exécution, c’est-à-dire `data/home/<utilisateur>/…` | Lecture-écriture |
| `/opt/buckyos/logs` | `logs/apps/<clé d’instance>/` | Lecture-écriture |
| `/opt/buckyos/storage` | `storage/apps/<clé d’instance>/` | Lecture-écriture |
| `/opt/buckyos/tools` | Le volume des outils d’extension `buckyos-tools` | Lecture seule |
| `/opt/buckyos/etc` | `etc/` | Lecture seule |

`<clé d’instance>` est une valeur de hachage, une par instance d’application. Les conteneurs d’Agent montent en plus, en lecture seule, l’outil en ligne de commande `buckyos` (`/opt/buckyos/libexec/buckyos-tool`) ; les Agents disposant de l’accès au répertoire personnel voient aussi tout le `data/home/<utilisateur>/` du propriétaire. Les applications peuvent aussi déclarer des montages supplémentaires dans leur paquet ; côté hôte, ils sont limités au répertoire d’exécution.

Quand SELinux est activé sur le serveur, un conteneur ne peut écrire que dans des fichiers étiquetés `container_file_t`. À chaque démarrage d’un conteneur, Docker donne cette étiquette (option de montage `z`) aux répertoires du tableau montés en lecture-écriture et aux dossiers qu’une application monte en lecture-écriture et qui se trouvent réellement sous `data/` ; ils sont donc aussi réétiquetés au démarrage suivant après la restauration d’une sauvegarde. Les montages en lecture seule ne sont pas modifiés. Les dossiers qui se trouvent réellement hors de `data/` (par exemple un disque monté dans « Fichiers ») ne sont pas réétiquetés ; quand un conteneur ne peut pas y écrire, le journal de node-daemon contient un avertissement qui désigne ce montage, et c’est à l’administrateur de l’étiqueter pour que le conteneur puisse y écrire.

`security/` n’est jamais monté dans un conteneur. Si `start_config.json` ou `ca_key.pem` apparaît dans `etc/`, ou si `etc/scheduler/boot.template.toml` contient une clé privée, node-daemon refuse de créer des conteneurs et demande de les déplacer d’abord dans `security/`.

## Ports

### Les ports à ouvrir sur Internet

Seuls les trois ports ci-dessous peuvent avoir besoin d’être accessibles depuis Internet. Ceux à ouvrir dépendent du mode d’accès choisi à l’activation (voir le [Guide de déploiement en entreprise](deploy.md)) :

| Port | Protocole | Usage |
| --- | --- | --- |
| 80 | TCP | Entrée HTTP de ZoneGateway (le point d’entrée externe de la Zone) |
| 443 | TCP | Entrée HTTPS de ZoneGateway. L’ordonnanceur la configure quand la Zone a un compte SN ou a activé l’hébergement de votre propre domaine. Une Zone activée hors ligne en ligne de commande peut configurer un écouteur TLS et un certificat dans `etc/post_gateway.yaml` |
| 2980 | TCP | Port par défaut du tunnel rtcp, modifiable à l’activation. rtcp est un protocole de tunnel authentifié par les DID des appareils ; les appareils et les clients de la Zone s’en servent pour se connecter directement |

ZoneGateway est fourni par cyfs-gateway. Il assure l’accès public, la terminaison TLS et l’acheminement des requêtes vers chaque service selon le sous-domaine ; voir [Noyau : cyfs-gateway](../../../doc/fr/kernel-gateway.md).

### Les ports accessibles uniquement en local ou sur le réseau local

N’ouvrez pas les ports ci-dessous à Internet. La plupart écoutent sur toutes les adresses (ceux qui n’écoutent que sur `127.0.0.1` sont signalés) : c’est le pare-feu qui doit bloquer l’accès depuis l’extérieur.

| Port | Service | Remarques |
| --- | --- | --- |
| 3180 | NodeGateway | Le point d’entrée unique de ce nœud, c’est-à-dire le cyfs-gateway local |
| 3181 | node-daemon | Entrée HTTP `/kapi/kevent` de kevent (notification d’événements du noyau) |
| 3182 | Page d’activation | N’écoute que tant que le nœud n’est pas activé ; fermé après l’activation |
| 3183 | node-daemon | Entrée TCP native de kevent, pour les applications dans les conteneurs |
| 3184 | Node Executor | Entrée pour exécuter des commandes sur le nœud. N’écoute que sur `127.0.0.1`, et n’existe que s’il est activé dans les paramètres du nœud ; les appareils distants entrent par rtcp |
| 3185 | NodeGateway | Entrée SOCKS5 de Node Executor. Selon l’adresse source, n’accepte que `127.*` et `172.*` (le segment réseau du pont Docker) |
| 3186 | NodeGateway | Sortie SOCKS5 pour l’accès entre Zones. N’écoute que sur `127.0.0.1` |
| 3200 | system-config | |
| 3300 | verify-hub | Connexion unifiée et émission des jetons de session |
| 3380 | task-manager | |
| 3400 | scheduler | L’ordonnanceur |
| 13451 | NodeGateway | L’interface de contrôle de la passerelle. N’écoute que sur `127.0.0.1` et n’accepte que les jetons signés avec la clé privée locale de la passerelle ; node-daemon s’en sert pour consulter l’état des tunnels |

Les deux entrées de kevent ne vérifient pas l’identité de l’appelant. C’est l’une des raisons pour lesquelles 3181 et 3183 doivent rester derrière le pare-feu.

Les autres services système utilisent 4000–4999 :

| Port | Service | Port | Service |
| --- | --- | --- | --- |
| 4000 | repo-service | 4070 | workflow |
| 4020 | control-panel | 4110 | nfs-server (n’écoute que sur `127.0.0.1`) |
| 4030 | kmsg | 4120 | aiworkspace (n’écoute que sur `127.0.0.1`) |
| 4040 | aicc | 4130 | homestation |
| 4050 | msg-center | 4140 | local-models (n’écoute que sur `127.0.0.1`) |

Les ports des services système sont attribués par l’ordonnanceur et sont fixes. Pour le rôle de chaque service, voir [Services système par défaut](../../../doc/fr/system-services.md).

Il y a aussi un port UDP : 4122, le port média de la voix dans les sessions d’AiWorkspace. Il écoute sur l’adresse de sortie de cette machine et sur `127.0.0.1`. Les navigateurs se connectent directement à cette adresse, sans relais : les navigateurs qui participent à la voix doivent donc pouvoir l’atteindre directement. Définissez `AIWS_MEDIA_PORT` dans les variables d’environnement d’aiworkspace pour changer le port, ou réglez-la sur `off` pour désactiver la voix.

> **Prévu (partiellement implémenté) :** Dans une Zone à plusieurs OOD, les OOD se découvrent sur le réseau local par UDP 2980 (même numéro de port que le TCP 2980 de rtcp, mais protocole différent), et accèdent aux ports les uns des autres, comme 3200, par rtcp. Le code existe, mais les Zones à plusieurs OOD ne peuvent pas encore fonctionner complètement, et un nœud à un seul OOD n’écoute pas sur UDP 2980.

### Les ports des applications

Les ports des applications commencent à 10000, avec une plage de 16 ports par application : le service principal (`www`) utilise `10000 + numéro × 16`. 10080 est un port auquel les navigateurs refusent d’accéder ; si le service principal tombe dessus, 10081 est utilisé à la place. Le moteur d’inférence des modèles locaux utilise `10000 + numéro × 16 + 8` dans la même plage et n’écoute que sur `127.0.0.1`. Le numéro est attribué à l’installation de l’application et ne change plus ensuite : les ports ne changent donc pas non plus. Docker associe le port du service principal d’une application à toutes les adresses de l’hôte : lui aussi doit être bloqué par le pare-feu. Les clients doivent lire le résultat de la découverte de services au lieu de calculer le port d’après la formule.

Sur les ordinateurs des utilisateurs, l’application BuckyOS peut écouter sur `127.0.0.1:3187` pour fournir une configuration de proxy au navigateur du système. Cela n’a rien à voir avec le serveur.

## Implémentation

- `../buckyos-base/src/buckyos-kit/src/path.rs` : l’ordre de détermination du répertoire d’exécution, et les fonctions utilitaires pour les répertoires de chaque service
- `src/bucky_project.yaml` : les modules installés (fichiers des programmes) et les chemins des données
- `src/rootfs/` : le modèle du répertoire d’exécution ; `src/rootfs/etc/boot_gateway.yaml` définit les ports 80, 3180, 3185, 3186 et le port rtcp
- `src/kernel/node_updater/src/backup/scope.rs` : les chemins inclus dans les sauvegardes et ceux qui en sont exclus
- `src/kernel/node_daemon/src/app_loader.rs` : les montages des conteneurs et la vérification des fichiers sensibles dans `etc/`
- `src/kernel/node_daemon/src/paios_images.rs` : les images `paios` et le volume des outils d’extension `buckyos-tools`
- `src/kernel/buckyos-api/src/product.rs` : `etc/product.json` et le type d’édition
- `src/kernel/node_daemon/src/kevent_server.rs` : les ports 3181 et 3183 de kevent
- `src/kernel/node_daemon/src/finder.rs` : la découverte sur le réseau local avec plusieurs OOD (UDP 2980)
- `src/kernel/node_daemon/src/active_server.rs` : le port 3182 de la page d’activation
- `src/kernel/scheduler/src/system_config_builder.rs` : l’attribution des ports des services système
- `src/kernel/scheduler/src/system_config_agent.rs` : le port 443 de ZoneGateway (`zone_tls`)
- `src/kernel/scheduler/src/scheduler.rs` : les règles d’attribution des ports des applications
- `src/kernel/buckyos-api/src/` : les constantes de port de chaque service (`*_SERVICE_PORT`, `BASE_APP_PORT`) ; `local_models.rs` contient le port du moteur des modèles locaux
- `src/frame/aiworkspace/server/src/media.rs` : le port UDP de la voix des sessions
- `../buckyos-base/src/buckyos-kit/src/log_util.rs` : le répertoire des journaux et `logs/log_settings.cfg`

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Les chemins dans BuckyOS](../../../design/path_usage.md)
- [Les données essentielles du système](<../../../design/key data.md>)
