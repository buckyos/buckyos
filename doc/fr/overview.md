<!-- source: doc/zh_CN/overview.md blob: 1827b402f689dacd2efc9b20a4e000a985390383 -->
# Présentation de BuckyOS

Cette page est le point d’entrée de la documentation de BuckyOS. Elle s’adresse aux ingénieurs et aux développeurs tiers qui découvrent BuckyOS. Après l’avoir lue, vous saurez ce qu’est BuckyOS et à qui il s’adresse, vous connaîtrez quelques concepts centraux comme Zone, OOD et DID, vous comprendrez de quelles couches le système se compose et en quoi il diffère des systèmes que vous connaissez, et vous saurez quel article lire ensuite.

## Qu’est-ce que BuckyOS

BuckyOS est un système d’exploitation d’IA personnel et open source. Il organise les appareils que possède une personne (ou une famille, une petite équipe) en une Zone, c’est-à-dire un cloud personnel contrôlé par son propriétaire, et y gère en un seul endroit les identités, les applications, les données et les Agents d’IA.

Aujourd’hui, l’identité, les données et les services courants de la plupart des gens se trouvent chez des plateformes. BuckyOS veut permettre aux personnes ordinaires de posséder leur identité, leurs services et leurs données sans dépendre d’une plateforme, et permettre aux Agents d’IA de travailler sur les appareils de l’utilisateur, avec ses propres données.

Ses utilisateurs sont des personnes ordinaires sans compétences d’exploitation ; « zéro exploitation » est donc la première contrainte de conception : l’activation, la connexion au réseau, les certificats, les mises à niveau et les autorisations, dont s’occupe habituellement un administrateur, doivent tous être pris en charge automatiquement par le système.

BuckyOS est livré sous plusieurs formes :

- L’édition standard : préinstallée en usine par les fabricants de matériel, pour les particuliers et les familles. « BuckyOS » sans suffixe désigne cette édition.
- BuckyOS Enterprise : déployé pour des organisations par des intégrateurs système, avec la prise en charge de plusieurs utilisateurs ; son noyau est le même que celui de l’édition standard.
- BuckyOS Desktop : une application de bureau installée sur Mac et Windows ; c’est toujours une Zone à un seul nœud.

Au-delà de ces utilisateurs, les lecteurs comprennent aussi les développeurs tiers qui créent des applications, des Agents et des extensions pour BuckyOS, ainsi que les contributeurs du système lui-même.

## Concepts centraux

Zone : un cloud logique appartenant à un utilisateur, et le périmètre de base que BuckyOS gère et ordonnance. Une Zone a un propriétaire, un nom de domaine (par exemple `test.buckyos.io` dans l’environnement de développement) et un groupe d’appareils. On accède aux applications par des sous-domaines du domaine de la Zone, par exemple `https://<app-name>.<zone-domain>/`.

Nœuds et OOD : chaque appareil d’une Zone est un nœud (node). Un OOD (Owner Online Device) est un nœud qui héberge les services centraux de la Zone (system-config, l’ordonnanceur, verify-hub, etc.) ; les autres nœuds exécutent les applications et les services. Dans l’implémentation actuelle, une Zone a un seul OOD.

> **Prévu (partiellement implémenté) :** Une Zone peut avoir 2n+1 OOD, entre lesquels l’état central est répliqué, de sorte que la Zone reste disponible quand une minorité des OOD tombe en panne. Ce qui est implémenté : la découverte mutuelle des OOD et les tunnels chiffrés entre eux ; sur chaque OOD, system-config reste un stockage indépendant sur une seule machine, et les OOD ne répliquent pas les données entre eux.

ZoneGateway et NodeGateway : la ZoneGateway est le point d’entrée de la Zone depuis l’extérieur ; elle assure l’accès public, la terminaison TLS et le routage par sous-domaine, et ce rôle est généralement tenu par un OOD. La NodeGateway est la passerelle locale de chaque nœud, c’est-à-dire le cyfs-gateway local ; son point d’entrée unique est `http://127.0.0.1:3180`. Pour appeler un service système situé sur un autre nœud, un programme n’a qu’à accéder à `http://127.0.0.1:3180/kapi/<service_name>` sur sa propre machine ; la passerelle transmet la requête, par un tunnel chiffré, au nœud où se trouve le service.

SN (Super Node) : un nœud d’assistance sur l’internet public, qui fournit aux Zones sans IP publique un DNS dynamique, les défis de certificat et le relais. Le SN est facultatif.

DID : identifiant décentralisé. Les propriétaires, les appareils, les Zones, les Agents et les applications ont chacun leur propre DID, par exemple `did:web:ood1.test.buckyos.io` pour un appareil. Le document DID obtenu en résolvant un DID contient des clés publiques, grâce auxquelles les appareils s’authentifient mutuellement. L’identité dans BuckyOS ne dépend d’aucun compte de plateforme.

## Les couches

BuckyOS se divise en quatre couches ; chaque couche dépend de celles qui sont en dessous :

- La couche protocolaire : les protocoles qui valent aussi entre Zones, et entre une Zone et l’extérieur : DID pour l’identité, le système de noms BNS, le protocole de tunnel rtcp fondé sur les DID, et le protocole de réseau de contenu CYFS.
- Le noyau : ce qui doit fonctionner avant qu’une Zone puisse tourner : node-daemon et cyfs-gateway sur chaque nœud, ainsi que system-config, l’ordonnanceur, verify-hub, le stockage et des mécanismes de communication comme kRPC.
- Les services de cadre : des capacités générales situées au-dessus du noyau et partagées par de nombreuses applications, comme AICC (le point d’entrée unique des appels d’IA), le centre de messages, le service de fichiers et le dépôt d’applications.
- La couche applicative : les applications et les Agents que les utilisateurs installent, et les paquets d’extension installés dans les différents services.

Tout le système repose sur une simple boucle de contrôle : system-config conserve tout l’état de la Zone ; l’ordonnanceur en déduit ce que chaque nœud doit exécuter, où se trouvent les services et qui a quelles autorisations, puis réécrit le résultat dans system-config ; sur chaque nœud, node-daemon lit la part de configuration qui le concerne et amène le nœud à l’état cible.

Pour le détail de chaque couche et de leurs dépendances, voir [Conception en couches](architecture-layers.md).

## En quoi BuckyOS diffère des systèmes courants

| Comparé à | Ce qu’ils font habituellement | Ce que fait BuckyOS |
| --- | --- | --- |
| Services auto-hébergés sur une seule machine | Une machine exécute plusieurs services ; comptes, certificats, sauvegardes et mises à niveau sont gérés chacun de leur côté, et une personne entretient le tout | Plusieurs appareils forment une Zone ; la connexion et les autorisations sont fournies par le système, si bien que les applications n’ont pas à créer leur propre système de comptes ; les applications installées par chaque utilisateur sont des instances distinctes ; l’installation et les mises à niveau passent par la gestion de paquets et l’ordonnancement du système |
| Kubernetes | Un état souhaité et des contrôleurs qui y convergent ; suppose un réseau de centre de données stable et une équipe d’exploitation ; l’ordonnanceur décide surtout du placement, tandis que la découverte de services, l’exposition réseau et les autorisations relèvent de composants distincts | Aussi un état souhaité et une convergence, mais l’ordonnanceur déduit en une seule passe le placement des instances, les adresses des services, les politiques d’autorisations et la configuration des passerelles, et les réécrit dans le même stockage KV ; on suppose que les appareils sont derrière un NAT, sans IP publique, si bien que les passerelles et les tunnels sont sur le chemin principal ; l’objectif est de se passer de personnel d’exploitation |
| NAS domestique | Un seul appareil ; l’accès externe repose sur le relais cloud du fabricant ou sur une redirection de ports manuelle | Plusieurs appareils sont gérés comme une Zone ; l’accès externe, l’accès sur le réseau local et l’accès entre segments réseau passent tous par les passerelles et par les informations de service communes ; la Zone a son propre nom de domaine et ses propres certificats |
| Applications P2P | Chaque application apporte sa propre découverte de nœuds, son identité et sa traversée de NAT | L’identité DID, les tunnels chiffrés à travers les NAT et l’adressage par contenu sont fournis par le système ; l’application elle-même peut n’être qu’un service HTTP ordinaire |

Autre différence : les appels à l’intérieur d’une Zone sont eux aussi authentifiés. Les interfaces des services système exigent que l’appelant présente un jeton de session émis par verify-hub, puis vérifient selon la politique d’autorisations « quel utilisateur, à travers quelle application » effectue l’opération ; les transferts entre nœuds passent par des tunnels chiffrés. BuckyOS ne considère pas le fait d’« être sur le réseau interne » comme une raison de faire confiance. Pour le détail des frontières d’autorisations et les exceptions actuelles, voir [Autorisations et confidentialité](permission-and-privacy.md).

## AI OS

L’AI OS est la partie de BuckyOS qui fait des Agents des citoyens de première classe : chaque Agent a son propre DID, il est chargé et exécuté comme une application par OpenDAN, le runtime des Agents, il appelle les modèles via AICC et travaille avec les personnes dans AiWorkspace (espace de travail IA). Voir [Présentation de l’AI OS](aios-overview.md).

## Que lire ensuite

- Pour comprendre comment le système est construit : commencez par [Conception en couches](architecture-layers.md), puis lisez [Noyau : system-config](kernel-system-config.md), [Noyau : ordonnanceur](kernel-scheduler.md) et [Flux du noyau : amorçage](flow-boot.md).
- Pour comprendre le réseau et l’identité : [Couche protocolaire : l’Internet libre](protocol-open-internet.md), [rtcp : TLS fondé sur les DID](rtcp.md), [Autorisations et confidentialité](permission-and-privacy.md).
- Pour développer des applications : [BuckyOS en bref](../../sdk/fr/buckyos-in-brief.md), [Mettre en place l’environnement de développement](../../sdk/fr/dev-environment.md), [Types d’applications : lequel développer](../../sdk/fr/app-types.md) ; pour la façon dont le système héberge chaque sorte d’application, voir [Couche applicative : catégories d’applications](app-layer.md).
- Pour découvrir les Agents et l’IA : [Présentation de l’AI OS](aios-overview.md).
- Si vous rencontrez un terme inconnu : [Glossaire](glossary.md).

## Implémentation

- `src/kernel/` : services et bibliothèques du noyau
- `src/kernel/node_daemon/` : node-daemon, le processus de convergence de chaque nœud
- `src/kernel/sys_config_service/` : le service system-config
- `src/kernel/scheduler/` : l’ordonnanceur
- `src/kernel/verify_hub/` : verify-hub, connexion et jetons de session
- `src/kernel/buckyos-api/src/runtime.rs` : découverte de services et point d’entrée par défaut `3180` de la NodeGateway
- `src/kernel/buckyos-api/src/rbac_config.rs` : la politique d’autorisations par défaut
- `src/frame/` : services de cadre
- `src/apps/` : paquets d’applications intégrés
- Dépôt cyfs-gateway : passerelle, rtcp, BNS, SN
- `src/name-lib/` et `src/name-client/` du dépôt buckyos-base : DID et résolution de noms
- Dépôt cyfs-ndn : CYFS et NamedStore

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Guide de l’architecture du système](../../design/arch/README.md)
- [Vue d’ensemble et différences de conception](../../design/arch/01_overview.md)
- [Réseau et accès](../../design/arch/06_network_and_gateways.md)
- [Identité et autorisations](../../design/arch/07_identity_and_rbac.md)
