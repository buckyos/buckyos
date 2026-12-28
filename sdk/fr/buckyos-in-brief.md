<!-- source: sdk/zh_CN/buckyos-in-brief.md blob: 3eaf178aa33c1345c06bcd81c4406822e1f38cae -->
# BuckyOS en bref

Cet article s’adresse aux développeurs qui prévoient de créer des applications sur BuckyOS. Après l’avoir lu, vous saurez ce qu’est BuckyOS ; en quoi confier une application à BuckyOS diffère de déployer un service dans le cloud ; par quelles étapes passe une application, de l’écriture du code à son utilisation ; et quels documents lire ensuite.

## Ce qu’est BuckyOS

La plupart des logiciels d’aujourd’hui sont des services : le programme tourne sur les serveurs de l’éditeur, et les données y restent aussi. BuckyOS déplace cet environnement serveur sur les appareils de l’utilisateur. L’utilisateur installe et active BuckyOS et obtient une Zone, puis installe des applications dans la Zone et les utilise depuis un navigateur ou un client.

Quelques notions de base :

- Zone : un ensemble d’appareils appartenant au même propriétaire, qui forment un cloud logique. C’est le périmètre de base que BuckyOS gère et ordonnance. Chaque Zone a son propre nom de domaine (par exemple `test.buckyos.io`, utilisé par l’environnement de développement local) et son DID (identifiant décentralisé).
- Nœud et OOD : chaque appareil d’une Zone est un nœud. Le nœud qui héberge les services centraux comme system-config et l’ordonnanceur s’appelle l’OOD (Owner Online Device). La Zone la plus simple n’a qu’un OOD.
- ZoneGateway et SN : la ZoneGateway est le point d’entrée externe de la Zone ; elle assure la terminaison TLS et le routage par sous-domaine. Quand un appareil n’a pas d’IP publique, un SN (Super Node) sur Internet aide à la résolution de noms et au relais.
- Services système : un ensemble de services installés avec le système, par exemple la connexion et les sessions (`verify-hub`), les fichiers (`nfs-server`), les messages et notifications (`msg-center`), les appels d’IA (AICC, AI Compute Center), les tâches (`task-manager`) et l’espace de travail IA (`aiworkspace`). Les applications les appellent par le SDK.
- Desktop : en ouvrant le domaine racine de la Zone dans un navigateur, on voit le bureau web de BuckyOS, qui est aussi le panneau de configuration. Une application peut s’ouvrir dans une fenêtre du Desktop, ou seule sous son propre sous-domaine.

BuckyOS intègre aussi OpenDAN, l’environnement d’exécution des Agents, et Jarvis, le modèle d’Agent fourni avec le système. Dans BuckyOS, les Agents sont un rôle au même titre que les utilisateurs et les applications ; ils sont traités à part plus bas.

## En quoi cela diffère du « déploiement dans le cloud »

| | Déployer dans le cloud | Installer dans BuckyOS |
| --- | --- | --- |
| Ce que livre le développeur | Un service en fonctionnement | Un paquet `.pikg` |
| Qui l’exécute et le maintient | Le développeur | La Zone de l’utilisateur : l’ordonnanceur décide sur quel nœud il tourne, node-daemon le démarre |
| Combien d’exemplaires | Un seul déploiement partagé par tous les utilisateurs | Un par Zone, avec une instance d’application par utilisateur de la Zone |
| Comptes | Créés par l’application, ou connexion tierce | Les comptes de la Zone, avec une connexion unifiée du système |
| Où sont les données | Dans la base de données du développeur | Dans la Zone de l’utilisateur |
| Point d’entrée | Votre propre domaine | `<nom>.<domaine de la Zone>` ; les services système sont sous `/kapi/<nom du service>` |

### Les applications s’installent dans la Zone de l’utilisateur

Les applications sont livrées sous forme de paquets `.pikg`. L’administrateur de la Zone les installe ; les Agents en lecture-écriture de l’administrateur peuvent aussi installer, pour le compte de leur propriétaire, les paquets dont le niveau de risque n’est pas élevé. Une fois installée, l’application devient une instance d’application d’un utilisateur, identifiée par `<AppId>@<utilisateur>`, par exemple `text-editor.buckyos.bns.did@devtest`.

L’ordonnanceur décide sur quel nœud tourne une application, et le node-daemon de ce nœud la maintient dans l’état voulu. Les ports ne sont pas codés en dur : le paquet déclare le port sur lequel le service écoute dans le conteneur ou le processus, et l’adresse externe est attribuée à l’installation et à l’ordonnancement.

Cela entraîne quelques différences de conception :

- Il n’y a pas de serveur central. Le même code tourne en un exemplaire distinct dans de nombreuses Zones, et chaque exemplaire ne sert que les utilisateurs d’une Zone.
- Les mises à niveau sont effectuées par la Zone de l’utilisateur. Le répertoire de données est conservé d’une version à l’autre, et le système ne fournit pas de point d’accroche pour migrer les données : une nouvelle version doit traiter elle-même les anciennes données au démarrage. Le système ne revient pas automatiquement en arrière après une mise à niveau ; l’administrateur peut revenir à la version précédente, mais les données ne reviennent pas avec elle.
- Vous ne pouvez pas vous connecter à l’environnement de l’utilisateur pour diagnostiquer un problème. Pendant le développement, vous déboguez sur votre propre Zone de développement : les journaux des services système se consultent avec `buckyos log` ; les journaux propres à l’application sont sur le nœud qui l’exécute (voir [Applications de script : journaux](app-script-host.md#journaux)).

### L’identité et les données de l’utilisateur

Les comptes appartiennent à la Zone, pas à l’application. L’application n’a pas besoin de gérer elle-même l’inscription et la connexion, et ne voit jamais le mot de passe de l’utilisateur : la page redirige, par le SDK, vers la page de connexion de la Zone, revient à l’application une fois la connexion réussie, et les requêtes suivantes portent le jeton de session émis par verify-hub.

Les données restent elles aussi dans la Zone de l’utilisateur. Les données persistantes propres à l’application vont dans le répertoire `BUCKYOS_DATA_DIR` fourni par l’environnement d’exécution ; il est isolé par utilisateur et par application (sur l’hôte, c’est `$BUCKYOS_ROOT/data/home/<utilisateur>/.local/share/<AppId>/`) et ne change pas d’une version à l’autre. Les fichiers, les messages, etc. de l’utilisateur lui appartiennent. Quand une application en a besoin, elle déclare des autorisations (`permissions`) dans le paquet, par exemple `user/home` pour accéder au répertoire personnel de l’utilisateur ou `msg-center/notify` pour lui envoyer des notifications, et l’administrateur les approuve à l’installation. À la désinstallation d’une application, l’administrateur doit choisir explicitement de conserver ou de supprimer ses données.

Concevez donc vos applications en partant du principe que les données sont entre les mains de l’utilisateur : ne tenez pas pour acquis que les données seront « synchronisées vers le serveur du développeur ».

### Entrée unifiée et connexion dans la Zone

Tous les accès HTTP dans une Zone passent par la passerelle (cyfs-gateway). Chaque application reçoit un sous-domaine de la forme `<nom>.<domaine de la Zone>`, par exemple `text-editor.test.buckyos.io` ; le nom réellement attribué est celui qui figure dans `web_hosts` dans la sortie de `buckyos app status`. Les services système sont tous montés sous `/kapi/<nom du service>` et accessibles sous le sous-domaine de n’importe quelle application ; quand le SDK d’une page web appelle un service système, la requête est donc de même origine.

Pour les applications qui n’autorisent pas les invités, la passerelle vérifie la connexion avant que la requête n’atteigne l’application : un navigateur non connecté est envoyé vers la page de connexion de la Zone, puis redirigé une fois connecté. Le processus serveur de l’application ne passe pas par Internet : il s’adresse à la NodeGateway de son nœud, et son identité vient des variables d’environnement que node-daemon injecte en le démarrant. Pour le détail de la connexion, des jetons et des chemins d’appel, voir [BuckyOS Runtime](runtime.md).

### Les Agents sont des citoyens de première classe

Un Agent a son propre DID et est chargé et exécuté par OpenDAN. Il appartient à un utilisateur (son propriétaire) et agit pour lui dans les limites des autorisations que celui-ci lui accorde : il converse avec son propriétaire dans MessageHub, lit et écrit dans AiWorkspace (un espace de travail structuré que les personnes et les Agents modifient ensemble) et appelle les services système.

Les Agents utilisent les mêmes outils que les personnes : l’outil en ligne de commande `buckyos`, et les outils d’Agent écrits en TypeScript. Pour les développeurs, cela signifie :

- Si les fonctions de votre application sont accessibles par une interface ou une commande, les Agents ont une chance de s’en servir. Pour apprendre à un Agent à l’utiliser, on écrit une compétence (skill) : un manuel en texte brut, empaqueté en `agent_skills` et installé dans l’Agent.
- Les contrôles et les modèles écrits pour AiWorkspace sont utilisables à la fois par les personnes et par les Agents.
- Les applications peuvent elles aussi utiliser l’IA : appeler par AICC les modèles configurés dans la Zone, ou utiliser xllm du SDK pour exécuter dans une page web une boucle d’Agent dotée d’outils.

## Une application, du développement à l’utilisation

```mermaid
flowchart LR
  A[Choisir un type] --> B[Écrire le code avec le SDK] --> C[Empaqueter avec pikg] --> D[Installer et tester sur une Zone de développement] --> E[Remettre aux utilisateurs pour installation] --> F[Utilisée par les utilisateurs et les Agents]
```

1. Choisir un type. Uniquement du frontend, un peu de backend, un programme serveur existant, des contrôles pour AiWorkspace : chaque cas a son type, voir [Types d’applications](app-types.md).
2. Écrire le code. Lancez `npm install buckyos` dans votre projet ; le même paquet fournit le SDK et la commande `buckyos`. TypeScript est recommandé ; pour savoir pourquoi, voir [Développer de préférence en TypeScript](typescript-first.md).
3. Empaqueter. `buckyos pikg init` génère les métadonnées d’empaquetage `dapp_meta/`, `pikg build` et `pikg pack` produisent le `.pikg`, et `pikg info` le valide hors ligne. Aucune de ces étapes n’a besoin d’une Zone en fonctionnement. Quand il faut prouver l’identité de l’éditeur, signez avec `pikg sign`.
4. Tester sur une Zone de développement. Pour la première installation, lancez d’abord `buckyos app fetch <paquet> --plan <fichier de plan>` pour générer un plan d’installation, puis `buckyos app install <paquet> --plan <fichier de plan>`. Ensuite, modifiez le code, augmentez le numéro de version, réempaquetez, et `buckyos app install <nouveau paquet>` effectue la mise à niveau. Un paquet qui a le même numéro de version mais un contenu différent est refusé.
5. Remettre aux utilisateurs. Donnez aux utilisateurs le fichier `.pikg` ou son adresse HTTP(S). Ouvrir un `.pikg` dans le Desktop affiche la boîte de dialogue d’installation unifiée du système, qui montre le résultat des vérifications, le signataire, le niveau de sécurité et le niveau de risque, et l’administrateur confirme ; l’administrateur peut aussi installer en ligne de commande. `buckyos app publish` publie le paquet dans le dépôt (Repo) de cette Zone.

   > **Prévu (partiellement implémenté) :** Le côté installation sait déjà résoudre le catalogue d’une application et vérifier les mises à jour d’après son App DID (de la forme `did:bns:<nom>.<éditeur>`) ; il n’existe pas encore de commande pour publier un paquet à un endroit où d’autres Zones peuvent le récupérer, ni pour mettre à jour l’enregistrement BNS. Pour l’instant, distribuer une application, c’est distribuer le fichier `.pikg` ou une adresse de téléchargement.

6. Utilisation. Les utilisateurs ouvrent l’application depuis le Desktop, ou vont directement sur son sous-domaine ; les Agents l’utilisent en suivant une compétence.

## Que lire ensuite

- [Mettre en place l’environnement de développement](dev-environment.md) : préparer une Zone de développement capable d’installer des applications, la CLI et le SDK.
- [Types d’applications : lequel développer](app-types.md) : comparaison des six types d’applications et comment choisir.
- [BuckyOS Runtime](runtime.md) : comment une application obtient son identité, se connecte, trouve et appelle les services système.
- [Développer de préférence en TypeScript](typescript-first.md) : installation du SDK et exemples minimaux.
- [Présentation de BuckyOS](../../doc/fr/overview.md) : BuckyOS du point de vue de la conception du système.

## Implémentation

- `src/kernel/node_daemon/src/app_loader.rs` : la façon dont les applications s’exécutent, les variables d’environnement injectées, le répertoire de données
- `src/rootfs/etc/boot_gateway.yaml` : le transfert par la passerelle selon le sous-domaine et `/kapi/<nom du service>`, la vérification de connexion et la redirection pour les applications
- `src/kernel/scheduler/` : l’ordonnanceur, qui décide sur quel nœud tourne une instance d’application et génère les routes d’applications de la passerelle
- `src/kernel/verify_hub/` : connexion et jetons de session
- `src/frame/control_panel/src/app_install_frontdoor.rs` : la porte d’entrée de l’installation : qui peut installer, vérification et validation
- `src/frame/control_panel/src/app_shelf.rs` : `app publish` vers le Repo de cette Zone
- `src/frame/desktop/src/sysdlg/app_installer/` : la boîte de dialogue d’installation unifiée du système
- `src/kernel/buckyos-api/src/permission.rs` : les autorisations qu’une application peut déclarer
- `src/kernel/buckyos-api/src/pikg_trust.rs` : les règles de version des paquets, le niveau de sécurité et le niveau de risque
- `src/frame/opendan/`, `src/frame/aicc/`, `src/frame/aiworkspace/`, `src/frame/msg_center/` : le runtime des Agents, AICC, AiWorkspace, le centre de messages
- buckyos-websdk `cli/modules/pikg.ts`, `cli/modules/app.ts` : les commandes `buckyos pikg` et `buckyos app`

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Vue d’ensemble de la documentation PIKG](../../design/pikg/README.md)
- [Registre des types PIKG](../../design/pikg/types.md)
- [Développement d’applications tierces : du serveur HTTP aux tests DV locaux](../../design/sdk/app-dev-quickstart.md)
- [*Conception et implémentation de BuckyOS* (inachevé)](<../../design/sdk/introduce/README.md>)
