<!-- source: doc/zh_CN/kernel-gateway.md blob: 00bc64ab81eefefa594df45b7292b49f69fcc374 -->
# Noyau : cyfs-gateway

Chaque nœud BuckyOS fait tourner un processus cyfs-gateway. Les appels entre services d’une Zone, l’accès à la Zone depuis un navigateur sur Internet, la connexion entre appareils à travers les NAT, la demande et le renouvellement des certificats TLS : tout passe par lui. Cet article présente les trois rôles que cyfs-gateway joue dans BuckyOS (NodeGateway, ZoneGateway, relais SN), ses mécanismes de base (le framework tunnel et le langage de configuration process chain), la façon dont une requête est dirigée vers une instance de service précise sur un nœud précis, et l’origine de sa configuration. Il s’adresse aux contributeurs et aux développeurs tiers qui veulent comprendre la structure réseau de BuckyOS ; après l’avoir lu, vous devriez pouvoir lire les fichiers de configuration de passerelle d’un nœud, et savoir par où commencer quand vous vous demandez « pourquoi une requête a pris ce chemin ».

cyfs-gateway est un dépôt séparé (<https://github.com/buckyos/cyfs-gateway>). Dans la suite, les références à son code source sont écrites « `src/…` de cyfs-gateway » ; les chemins sans nom de dépôt se trouvent dans le dépôt BuckyOS.

## Pourquoi une passerelle au niveau du noyau

Les nœuds BuckyOS sont pour la plupart sur des réseaux domestiques : pas d’IP publique fixe, souvent derrière un NAT, des adresses locales qui changent quand le routeur redémarre, et les appareils d’une même Zone peuvent être répartis sur plusieurs réseaux locaux. Si chaque service traitait ces problèmes lui-même, chacun devrait implémenter la découverte d’adresses, la traversée de NAT, le relais, le chiffrement et la vérification d’identité.

BuckyOS confie ces problèmes à cyfs-gateway, en un seul endroit :

- les services n’écoutent que sur des ports locaux, la plupart liés uniquement à `127.0.0.1`, et ne sont pas exposés directement au réseau ;
- pour atteindre un service sur un autre nœud, l’appelant ne s’adresse qu’à la passerelle locale, qui décide de se connecter en direct, par un tunnel rtcp ou par un relais ;
- les connexions entre appareils utilisent rtcp (un tunnel chiffré authentifié par les DID des appareils ; voir [rtcp : TLS fondé sur les DID](rtcp.md)), si bien que le protocole du service lui-même peut être du HTTP en clair, alors que le transport reste chiffré et que le service sait quel appareil se trouve à l’autre bout ;
- la terminaison TLS, le routage par sous-domaine et la demande de certificats pour le point d’entrée externe se font tous sur la passerelle.

Les règles de transfert de la passerelle ne sont pas codées en dur ; elles sont pilotées par des fichiers de données générés par l’ordonnanceur. Si l’ordonnanceur a un problème, la passerelle continue de fonctionner avec la dernière configuration écrite sur disque.

## Trois rôles

Le même programme cyfs-gateway joue des rôles différents selon sa configuration.

### NodeGateway : le point d’entrée unique de chaque nœud

Le cyfs-gateway de chaque nœud est la NodeGateway de ce nœud. Il sert du HTTP sur le port 3180 ; les services système et les applications locales atteignent les services de n’importe quel nœud de la Zone via `http://127.0.0.1:3180/kapi/<nom du service>`, et les applications en conteneur utilisent l’adresse de l’hôte sur le réseau des conteneurs, avec le port 3180. Les services kRPC (le protocole RPC entre services système) sont en général montés sous `/kapi/<nom du service>`.

Les règles que la bibliothèque d’exécution applique pour choisir l’adresse d’un service (`get_kernel_service_url` et `get_zone_service_url` dans `src/kernel/buckyos-api/src/runtime.rs`) :

- Services et backends d’applications qui tournent sur un nœud : quand le service cible a une instance en cours d’exécution sur ce nœud, ils accèdent directement à son port réel ; sinon, ils passent par le port 3180 de la NodeGateway locale. Même quand la cible est sur le même réseau local et pourrait être jointe en direct, le trafic passe par la passerelle et par rtcp, car le trafic en clair sur un réseau local n’est pas sûr non plus.
- Clients qui tournent hors de la Zone : ils accèdent à `https://<nom d'hôte de la Zone>/kapi/<nom du service>`, c’est-à-dire qu’ils entrent par la ZoneGateway.

Le port 3180 est en fait lié à toutes les adresses (`[::]:3180`), car les processus des conteneurs doivent aussi pouvoir l’atteindre. La sécurité du 3180 ne peut donc pas reposer sur l’adresse de liaison ; elle est assurée conjointement par le pare-feu de l’hôte, les règles de routage de la passerelle et l’authentification propre à chaque service.

Le service HTTP `node_gateway` (qui prend en charge HTTP/1.1 et HTTP/2, avec un délai de réponse amont de 900 secondes) répartit les requêtes selon les règles suivantes, écrites dans `src/rootfs/etc/boot_gateway.yaml` :

| Requête | Traitée par |
| --- | --- |
| Chemin `/kapi/<nom du service>` | Ce service |
| `/.well-known/*`, `/1.0/identifiers/*` | system-config (qui fournit les documents DID propres à la Zone) |
| `/sso_callback`, `/sso_refresh`, `/sso_logout`, `/sso/oauth/*`, etc. | control-panel (le flux de connexion) |
| `/ndm/*`, `/ndn/*`, `/nfs/v1/*`, `/bucket/*`, `/s3/*`, `/kapi/dfs/*` | nfs-server |
| `/home/*` | homestation |
| `/kapi/kevent/*` | Le service kevent local (port 3181) |
| Nom d’hôte `public.<nom d'hôte de la Zone>` | Le répertoire public local |
| Nom d’hôte `<application>.<nom d'hôte de la Zone>` ou `<application>-<nom d'hôte de la Zone>`, ou le nom d’hôte de la Zone lui-même | L’application ou la page système correspondante |

`/kapi/kevent/*` est transmis au kevent local avant toute autre vérification, et le point d’entrée HTTP de kevent n’exige pas de jeton de session (voir [Flux du noyau : kevent et kmsg](flow-kevent-kmsg.md)). Pour les pages d’application, la passerelle commence par une vérification de connexion : les applications publiques passent directement ; pour les autres, le `buckyos_session_token` du cookie doit avoir été émis par verify-hub, être une session utilisateur et viser exactement cette instance d’application ; sinon, la requête est redirigée vers `https://sys.<nom d'hôte de la Zone>/login`. Avant de transmettre, la passerelle supprime les en-têtes comme `X-Cyfs-Rtcp-Device` et `X-Cyfs-Rtcp-Trust` envoyés par le client, puis les remplit de nouveau d’après le résultat de la poignée de main rtcp ; les services peuvent donc se fier à l’identité d’appareil qu’ils contiennent. Elle écrit aussi `X-Forwarded-Proto` et `X-Forwarded-Host`. Le contrôle des autorisations sur les chemins des services se fait dans les services eux-mêmes ; voir [Autorisations et confidentialité](permission-and-privacy.md).

La NodeGateway fournit aussi quelques points d’entrée locaux :

| Port | Rôle |
| --- | --- |
| 2980 (TCP) | La pile de protocole rtcp `node_rtcp` ; tous les tunnels entre appareils s’y connectent. Le port peut être modifié dans le document d’appareil |
| 3185 | Point d’entrée SOCKS5 par lequel les processus et conteneurs locaux atteignent le Node Executor des autres nœuds (le point d’entrée d’un nœud qui exécute les commandes des Agents, port 3184) ; n’accepte que les connexions venant de `127.*` et `172.*` |
| 3186 (écoute uniquement sur `127.0.0.1`) | Sortie SOCKS5 par laquelle les services système locaux atteignent d’autres Zones ; ne peut se connecter qu’au port 80 de l’autre Zone, atteint par rtcp |

### ZoneGateway : le point d’entrée externe de la Zone

La ZoneGateway est le point d’accès externe de la Zone : elle assure l’accès depuis Internet, la terminaison TLS et le routage par sous-domaine. C’est en général l’OOD, mais ce peut aussi être un nœud qui ne sert que de point d’entrée, par exemple un serveur cloud bon marché doté d’une IP publique (signalé par le préfixe `#` dans la liste des OOD ; voir [Flux du noyau : amorçage](flow-boot.md)).

ZoneGateway et NodeGateway sont le même programme. La configuration liée au point d’entrée comporte deux parties :

- `zone_gateway_http` : reçoit le HTTP sur le port 80 et le confie au même service `node_gateway`. Elle figure dans la configuration statique de tous les nœuds.
- `zone_tls` : termine le TLS sur le port 443, avec un certificat qui couvre `<nom d'hôte de la Zone>` et `*.<nom d'hôte de la Zone>` et un ALPN qui propose `h2` et `http/1.1` ; après déchiffrement, le trafic est lui aussi confié à `node_gateway`. L’ordonnanceur écrit cette partie dans le `gateway_config` de chaque nœud ; elle n’est générée que si la Zone utilise un SN ou a une méthode d’hébergement de domaine configurée.

Autrement dit, chaque nœud est capable d’être la ZoneGateway ; les règles de routage sont exactement celles de la NodeGateway, avec une pile de protocole TLS en plus. Le nœud qui joue effectivement le rôle de ZoneGateway dépend de l’endroit où le trafic extérieur est envoyé : l’appareil vers lequel le domaine de la Zone est résolu, ou la cible vers laquelle le SN transfère. La ZoneGateway par défaut du document de Zone est le premier appareil de la liste des OOD qui peut servir de point d’entrée ; l’ordonnanceur l’utilise aussi pour générer les chemins de relais. Les chemins qu’emprunte un navigateur pour atteindre la Zone :

```text
Navigateur --HTTPS--> ZoneGateway (terminaison TLS) --> node_gateway --local ou rtcp--> service
Navigateur --HTTPS--> SN (transfert selon le domaine, sans déchiffrement) --rtcp--> ZoneGateway (terminaison TLS) --> ...
```

Le second chemin correspond à la situation où la passerelle a déjà signalé son propre certificat au SN ; pour la situation antérieure, voir « Relais SN » plus loin.

L’attribution des sous-domaines vient de l’ordonnanceur : `sys.<nom d'hôte de la Zone>` pointe vers control-panel, de même par défaut que le nom d’hôte de la Zone lui-même, `www` et `homestation` ; `share` et `s3` pointent vers nfs-server (liens de partage et point d’entrée compatible S3 des buckets) ; `aiws-<id de l'espace de travail>.<nom d'hôte de la Zone>` pointe vers le service AiWorkspace ; les applications sont exposées sous les sous-domaines qu’elles déclarent.

Les certificats sont demandés et renouvelés automatiquement par la passerelle (ACME, défi DNS-01). L’ordonnanceur génère la configuration `acme` selon la méthode d’hébergement de domaine de la Zone : le domaine par défaut fourni via le SN et les domaines personnels gérés par le SN utilisent `sn-dns`, qui écrit le défi auprès du SN ; l’hébergement par API DNS utilise `dns-api`, qui écrit le défi chez le fournisseur DNS ; les certificats envoyés n’ont pas d’`acme`, et le système ne les renouvelle pas (voir [Certificats personnels](../../sdk/fr/enterprise/custom-cert.md)). Quand la Zone utilise un SN, `self_cert_report` est aussi généré : une fois que la pile TLS de la passerelle a chargé des certificats valides à la fois pour `<nom d'hôte de la Zone>` et `*.<nom d'hôte de la Zone>`, elle signale au SN que « ces domaines sont servis avec mon propre certificat », et le SN modifie sa façon de transférer en conséquence (voir la section suivante).

### Relais SN : quand il n’y a pas de point d’entrée public

Le SN (Super Node) est un nœud d’assistance sur Internet ; le service SN est lui aussi implémenté dans le dépôt cyfs-gateway. Quand le mode d’accès d’un nœud n’est pas `wan` (IP publique fixe), la NodeGateway maintient une connexion rtcp permanente (keep tunnel) avec le relais que le SN lui attribue. Quand une requête extérieure arrive au SN, celui-ci retrouve l’appareil cible d’après le domaine et ouvre, par ce tunnel, une connexion inverse vers le nœud :

- HTTPS, une fois que la passerelle a signalé son propre certificat : le SN ne regarde que le domaine dans la poignée de main TLS, et transmet le trafic TLS brut par rtcp au port 443 du nœud, qui termine le TLS. Le SN ne détient pas la clé privée du certificat de la Zone et ne voit pas le contenu HTTPS.
- HTTPS, tant que la passerelle n’a rien signalé : pour le domaine par défaut `<nom d'utilisateur>.web3.<domaine du SN>` lui-même, le SN termine le TLS avec son propre certificat générique, puis transmet en HTTP par rtcp au port 80 du nœud ; pendant cette période, le SN peut voir le contenu des requêtes. Les sous-domaines du domaine par défaut et les domaines personnels ne sont alors pas accessibles en HTTPS via le SN.
- HTTP : transmis au port 80 du nœud. Ce port est traité directement par `node_gateway` à l’intérieur de la pile rtcp, qui peut donc voir l’identité rtcp du visiteur.
- rtcp : d’autres appareils peuvent établir des tunnels rtcp avec le nœud via le relais SN ; le tunnel externe reste chiffré de bout en bout avec l’identité de l’appareil cible.

Les règles de `node_rtcp` limitent ce que peuvent atteindre les pairs extérieurs à cette Zone (SN compris) : seulement 80 et 443 ; tous les autres ports sont refusés. Les appareils de la même Zone ne sont pas soumis à cette limite ; ce nœud se connecte pour leur compte à l’adresse et au port cibles qu’ils demandent. Le port 3184 du Node Executor a sa propre liste blanche d’appareils.

La limite de confiance du SN tient au domaine : une fois que la passerelle a signalé son propre certificat, le SN ne peut plus déchiffrer le trafic, mais il contrôle la résolution du domaine par défaut et pourrait en théorie demander un certificat pour ce domaine. Les utilisateurs qui ne veulent pas dépendre de ce point devraient utiliser un domaine personnel, ou doter la Zone d’une ZoneGateway joignable depuis Internet.

## Mécanismes de base

### Le framework tunnel : des liaisons exprimées par des URL

cyfs-gateway unifie toutes les façons d’établir une connexion sous forme de tunnels, décrits par des URL de la forme `<scheme>://[<paramètres>@]<remote>/<target>` : `remote` est le pair atteint en premier, et `target` ce qu’il faut atteindre une fois sur place. Par exemple :

| URL | Signification |
| --- | --- |
| `tcp:///127.0.0.1:3200` | Pas de remote ; connexion directe à `127.0.0.1:3200` en TCP local |
| `rtcp://ood2.example.zone/:3200` | Établir d’abord un tunnel rtcp vers l’appareil `ood2`, puis lui faire accéder à son propre port local 3200 |
| `rtcp://<bootstrap>@ood2.example.zone/:3200` | Établir d’abord la connexion sous-jacente avec l’URL `<bootstrap>` encodée en pourcentage (par exemple via le SN), puis établir par-dessus un tunnel rtcp vers `ood2` |
| `socks://user:pass@127.0.0.1:1080/...` | Via un proxy SOCKS5 |

Les schémas intégrés sont `tcp`, `udp`, `tls`, `quic`, `socks`, `ptcp`, ainsi que `rtcp` et `rudp`. Leurs capacités diffèrent : par exemple, `tls` et `quic` ne prennent en charge que les flux, et `udp` que les datagrammes. Ce qui distingue `rtcp` des autres, c’est le multiplexage au niveau de l’appareil (une paire d’appareils partage un seul tunnel), sa propre pile d’écoute, et la possibilité de maintenir des tunnels en permanence (keep tunnel) ; il ressemble davantage à « une liaison durable entre appareils » qu’à une connexion sortante ponctuelle. Les commandes de transfert de haut niveau, les amonts HTTP et les services SOCKS établissent tous leurs connexions par URL via le même `TunnelManager` ; ajouter un protocole demande seulement d’implémenter l’interface tunnel et d’enregistrer un schéma.

> **Prévu (partiellement implémenté) :** La forme imbriquée « emprunter d’abord une connexion sous-jacente, puis établir le tunnel externe par-dessus » n’est pour l’instant implémentée que par rtcp ; comme mode de composition général pour tous les protocoles, elle est encore prévue.

### Modèle de configuration : stack, server et process chain

La configuration de cyfs-gateway se compose de quelques types d’objets :

- stack : un port d’écoute et un protocole, comme `tcp`, `tls`, `udp`, `quic`, `rtcp`. Les connexions entrantes sont traitées par les règles posées sur ses hook points.
- server : un service qui traite les requêtes, comme `http` (le `node_gateway` de BuckyOS), `dir` (répertoire statique), `socks`, `dns`.
- collection : une table de données utilisée par les règles, qui peut être chargée depuis un fichier JSON. BuckyOS charge les différentes parties de `node_gateway_info.json` sous forme de tables comme `APP_INFO`, `SERVICE_INFO`, `ROUTES`, `NODE_ROUTE_MAP`, `TRUST_KEY` et `NODE_INFO`.
- process chain : les scripts de règles posés sur les hook points.

process chain est un langage de règles intégré à la passerelle, et non un langage de script généraliste. L’hôte (une stack ou un server) décide à quel moment il s’exécute, quelles variables sont injectées (comme `REQ.host`, `REQ.path`, `REQ.dest_port`, `REQ.source_device_id`) et quelles commandes peuvent être appelées ; le script lit et écrit ces variables, prend des décisions et fait des transformations, et rend enfin un résultat structuré que l’hôte exécute. Une chain est composée de plusieurs blocks dotés de priorités ; les blocks partagent les variables de la chain et peuvent appeler un autre block avec `exec`. Les résultats courants sont :

- `server <nom>` : confier à un server ;
- `forward <URL>`, ou `forward round_robin --map ... --backup-map ...` avec des groupes de candidats : transférer via le framework tunnel ;
- `call-server`, `redirect`, `reject`, `error` : appeler un service, rediriger, refuser, renvoyer une erreur.

Par exemple, la pile de protocole du port 3180 n’a qu’une règle, `return "server node_gateway";`, qui confie toutes les connexions à `node_gateway` ; les règles de `node_gateway` trouvent ensuite l’application ou le service d’après le nom d’hôte et le chemin, puis transfèrent. Pour la liste complète des commandes, voir la [référence des commandes](https://github.com/buckyos/cyfs-gateway/blob/main/doc/reference.md) de cyfs-gateway.

## Sélection de service : comment une requête trouve une instance

Un service sur un nœud appelle `http://127.0.0.1:3180/kapi/verify-hub`. Comment la requête atteint-elle verify-hub sur un nœud donné ? La sélection se fait en trois couches, chacune prise en charge par un composant différent.

Première couche : choisir le nœud fournisseur. L’ordonnanceur génère les informations de service à partir de ce que déclarent les instances de service : seules les instances dont l’état est « en cours d’exécution » et qui ont fourni une preuve de vie dans les 90 dernières secondes sont considérées comme disponibles, et les informations d’un même service ne sont pas rafraîchies plus d’une fois toutes les 30 secondes. Ce qui est écrit dans la configuration de la passerelle, c’est `service_info.<nom du service>.selector` : le port et le poids de chaque nœud fournisseur.

Deuxième couche : choisir le chemin vers un nœud. L’ordonnanceur génère une table de routage `routes` distincte pour chaque nœud, et un même nœud cible peut y figurer différemment selon le nœud de départ : les nœuds d’un même réseau local privilégient la connexion directe, alors qu’un nœud situé ailleurs n’est peut-être joignable que par un relais. Il y a au plus trois candidats par nœud cible :

| Candidat | Priorité | Quand il existe |
| --- | --- | --- |
| `direct` : `rtcp://<cible>.<nom d'hôte de la Zone>/` | 10 | Il existe un indice de connectivité directe : la cible a une IP publique signée par le propriétaire, la dernière sonde l’a atteinte, les deux côtés ont une IPv6 globale, le mode d’accès de la cible est joignable depuis Internet (`wan`, `wan_dyn`, `portmap`), les deux côtés ont le même `net_id`, ou l’on peut déduire, via un OOD commun, qu’ils sont sur le même réseau local |
| `via-sn` : relayé par le SN | 30 | La Zone a un SN, et ni le nœud de départ ni la cible ne sont `wan` |
| `via-zone-gateway-<nom>` : relayé par une ZoneGateway | 40 | La liste des OOD contient un nœud d’entrée qui peut servir de relais (la première entrée qui peut être un point d’entrée et qui a une IP ou un mode d’accès joignable depuis Internet), et ce n’est ni le nœud de départ ni la cible |

L’URL d’un candidat relayé est `rtcp://<URL du relais encodée en pourcentage>@<cible>.<nom d'hôte de la Zone>/` (pour la forme, voir « Le framework tunnel » plus haut). Quand des candidats le précèdent déjà, un candidat relayé ajouté ensuite est marqué comme secours (`backup`) : s’il existe un candidat direct, les deux types de relais sont des secours ; s’il n’y en a pas, celui qui passe par la ZoneGateway est le secours. Les règles de la passerelle placent les candidats principaux de tous les nœuds fournisseurs dans un groupe et les candidats de secours dans un autre, puis exécutent :

```text
forward round_robin --map $primary_peers --backup-map $backup_peers \
        --group "service:${SERVICE_ID}" --next-upstream "error,timeout" --tries 3;
```

Cela signifie : tourniquet pondéré parmi les candidats principaux ; on ne passe au candidat suivant qu’en cas d’erreur ou d’expiration du délai lors de l’établissement de la connexion, et les secours ne servent que si aucun candidat principal n’est disponible ; une requête essaie au plus 3 candidats ; les échecs sont comptabilisés par service, sans influence les uns sur les autres. Le basculement n’a lieu que pendant l’établissement de la connexion ; une fois la requête envoyée, il n’y a pas de migration transparente. Quand le nœud cible est ce nœud lui-même, la requête est transmise directement à `127.0.0.1:<port>`.

Troisième couche : choisir l’IP. Un candidat rtcp ne nomme que l’appareil ; l’IP à utiliser est décidée par rtcp et la bibliothèque de résolution de noms : ils résolvent d’abord les IP candidates (si le document d’appareil indique des IP fixes, seules celles-ci sont utilisées ; sinon, c’est le résultat de la résolution de noms, auquel s’ajoutent, quand la cible est un appareil confirmé de la même Zone, les adresses que cet appareil a déclarées dans system-config), les trient selon l’historique de RTT et le nombre d’échecs enregistrés localement, puis les essaient en parallèle à la manière de Happy Eyeballs : la première tentative démarre immédiatement, une autre démarre ensuite toutes les 250 millisecondes, et la première à terminer la poignée de main rtcp l’emporte. Pour que la passerelle puisse consulter les adresses déclarées par les appareils, node-daemon enregistre, une fois l’amorçage terminé, le port local 3180 comme source de résolution de noms de la passerelle, et les requêtes atteignent system-config par le 3180. Sur les nœuds qui ne font pas tourner system-config, cette requête doit elle-même passer par rtcp pour atteindre l’OOD ; pour éviter la boucle « résoudre exige d’être connecté, se connecter exige de résoudre », node-daemon écrit les cibles et les relais de la table de routage dans `name_client.zone_locker_bypass` de la configuration de la passerelle, afin que cette source soit ignorée lors de leur résolution.

Une contrainte importante de cette organisation en couches : la passerelle ne choisit que parmi des candidats fournis explicitement, et n’« invente » jamais elle-même un chemin de relais. Pour diagnostiquer un problème, vérifiez donc d’abord que la table de routage contient les candidats attendus : si la table n’a pas de candidat direct, il est normal que la requête ne passe pas en direct ; si elle en a un mais qu’il n’a pas été utilisé, examinez alors la passerelle et le tunnel.

> **Prévu (partiellement implémenté) :** L’ordonnanceur génère déjà, pour chaque cible, des `did_ip_hints` (les IP utilisables pour une connexion directe et leur provenance) et les écrit dans `node_gateway_info.json`, mais la passerelle ne les lit pas encore ; les IP candidates proviennent toujours de la résolution de noms décrite plus haut. Un sélecteur standard qui choisirait les fournisseurs selon des politiques comme le RTT, le coût ou la reprise sur incident est également prévu ; pour l’instant, l’ordonnanceur ne génère que deux types d’informations de service : instance unique, et instances multiples pondérées.

## D’où vient la configuration

### Structure des fichiers

Au démarrage, le processus de passerelle lit `$BUCKYOS_ROOT/etc/cyfs_gateway.yaml`, qui inclut les fichiers suivants dans l’ordre :

| Fichier | Origine | Contenu |
| --- | --- | --- |
| `node_gateway_params.json` | Écrit par node-daemon d’après le document de l’appareil local | Le DID de l’appareil local et le port rtcp, utilisés comme paramètres de modèle |
| `user_gateway.yaml` | L’utilisateur | Configuration personnalisée ; remplacée là où elle entre en conflit avec la configuration générée qui suit |
| `boot_gateway.yaml` | Installé avec le système (fichier source `src/rootfs/etc/boot_gateway.yaml`) | La partie statique : les piles de protocole, le service `node_gateway` avec toutes ses règles de routage, et la définition des tables de données ; il inclut lui-même `cross_zone_socks_params.json`, généré par node-daemon (les identifiants de la sortie entre Zones) |
| `node_gateway.json` | Écrit par node-daemon, contenu fourni par l’ordonnanceur | La partie dynamique : la pile TLS de la ZoneGateway, ACME, le signalement des certificats, les services de répertoire des applications web statiques, les tunnels à maintenir, la liste d’exceptions de la résolution de noms |
| `post_gateway.yaml` | L’utilisateur | Configuration personnalisée qui remplace tout ce qui précède |

Les règles de fusion : les fichiers suivants remplacent les valeurs scalaires de même nom des fichiers précédents, les objets sont fusionnés niveau par niveau, et les tableaux sont concaténés (sans dupliquer les éléments identiques). Les tables de données lues par les règles sont rangées à part, dans `node_gateway_info.json` (tables de routage et de services) et `node_executor_acl.json` (la liste blanche du Node Executor).

### Générée par l’ordonnanceur, appliquée par node-daemon

L’ordonnanceur génère deux configurations pour chaque nœud et les écrit dans system-config (`src/kernel/scheduler/src/system_config_agent.rs`, `zone_route_builder.rs`) :

- `nodes/<nom du nœud>/gateway_info` : `node_info` (nom de ce nœud, nom d’hôte de la Zone, relais utilisé pour l’accès entre Zones), `app_info` (des sous-domaines vers les applications ou services), `service_info` (des services vers les nœuds fournisseurs), `routes` (les chemins candidats vers les autres nœuds), `node_route_map` (une URL rtcp par nœud, solution de repli quand `routes` n’a pas d’entrée pour un nœud), `trust_key` (les clés publiques qui vérifient les jetons de connexion) et `did_ip_hints`.
- `nodes/<nom du nœud>/gateway_config` : `zone_tls`, `acme` et `self_cert_report`, générés selon la méthode d’hébergement de domaine de la Zone, plus les services de répertoire des applications web statiques.

node-daemon récupère ces deux configurations dans sa boucle principale (environ toutes les 5 secondes) : quand `gateway_info` change, il l’écrit dans `etc/node_gateway_info.json` ; `gateway_config` est fusionné avec les cibles de tunnel à maintenir et la liste d’exceptions de la résolution de noms, puis écrit dans `etc/node_gateway.json`, et en cas de changement la passerelle est priée de recharger sa configuration ; quand l’ensemble des tunnels à maintenir change, la passerelle est redémarrée. Si system-config est illisible, la passerelle continue d’utiliser les fichiers existants.

Pendant l’amorçage, l’ordonnanceur ne tourne pas encore ; node-daemon écrit donc lui-même un `node_gateway_info.json` minimal : system-config pointe vers tous les OOD, avec pour chaque OOD un candidat direct et un candidat via le SN. Une fois l’ordonnanceur en marche, il écrase ce fichier. Les deux configurations écrivent le même fichier et sont lues par les mêmes règles ; la passerelle ne distingue pas un « mode amorçage » d’un « mode normal ». Pour les détails, voir [Flux du noyau : amorçage](flow-boot.md).

La passerelle locale a aussi une interface de contrôle à `http://127.0.0.1:13451`, qui n’accepte que les jetons signés avec la clé privée locale de la passerelle. node-daemon l’utilise pour interroger l’état des tunnels (le résultat est écrit, comme observation réseau, dans les informations de l’appareil local, et l’ordonnanceur s’en sert pour juger des indices de connectivité directe) et pour enregistrer des sources de résolution de noms.

## Implémentation

- `src/rootfs/etc/boot_gateway.yaml` : la configuration statique de la passerelle et toutes les règles de routage
- `src/rootfs/etc/cyfs_gateway.yaml`, `user_gateway.yaml`, `post_gateway.yaml`, `node_gateway.json`, `node_gateway_params.json` : le point d’entrée de la configuration et le contenu initial du fichier de chaque couche
- `src/kernel/scheduler/src/system_config_agent.rs` : génération de `gateway_info` et `gateway_config`, sélecteurs de service, configuration ACME et de la pile TLS
- `src/kernel/scheduler/src/zone_route_builder.rs` : génération des chemins candidats et des `did_ip_hints` par nœud de départ
- `src/kernel/scheduler/src/scheduler.rs` : vivacité des instances de service et intervalle de rafraîchissement des informations de service
- `src/kernel/node_daemon/src/node_daemon.rs` : récupération et application de la configuration de passerelle, rechargement et redémarrage de la passerelle
- `src/kernel/node_daemon/src/boot.rs` : table de routage d’amorçage, cibles des tunnels permanents, liste d’exceptions de la résolution de noms, identifiants de la sortie entre Zones
- `src/kernel/node_daemon/src/gateway_name_provider.rs` : enregistrement du 3180 comme source de résolution de noms de la passerelle
- `src/kernel/node_daemon/src/gateway_tunnel_probe.rs` : interrogation de l’état des tunnels via l’interface de contrôle
- `src/kernel/node_daemon/src/sn_zone_info.rs` : choix du relais SN
- `src/kernel/buckyos-api/src/runtime.rs` : choix de l’adresse des services, `DEFAULT_NODE_GATEWAY_PORT`
- `src/components/cyfs-gateway-lib/src/tunnel.rs` et `tunnel_mgr.rs` de cyfs-gateway : le framework tunnel
- `src/components/cyfs-gateway-lib/src/stack/` et `src/components/cyfs-gateway-lib/src/server/` de cyfs-gateway : les piles de protocole et les servers
- `src/components/cyfs-process-chain/` de cyfs-gateway : le langage process chain
- `src/components/cyfs-gateway-app-lib/src/config_merger.rs` de cyfs-gateway : inclusion et fusion des fichiers de configuration
- `src/components/cyfs-sn/` de cyfs-gateway : le service SN
- `src/web3-gateway/web3_gateway.yaml` de cyfs-gateway : la configuration de passerelle côté SN, avec le transfert selon le domaine TLS et les deux façons de traiter le HTTPS, avant et après le signalement du certificat propre

Documents associés dans le dépôt cyfs-gateway : [framework tunnel](https://github.com/buckyos/cyfs-gateway/blob/main/doc/tunnel%E6%A1%86%E6%9E%B6.md), [modèle de base de process chain](https://github.com/buckyos/cyfs-gateway/blob/main/doc/process_chain_core_model.md), [référence des commandes](https://github.com/buckyos/cyfs-gateway/blob/main/doc/reference.md).

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Réseau et accès](../../design/arch/06_network_and_gateways.md)
- [Questions d’architecture de la Gateway](../../design/arch/gateway/readme.md)
- [Mise en cluster d’une Zone](<../../design/arch/gateway/Zone集群化.md>)
- [Sélection multi-liaison des services](<../../design/arch/gateway/服务的多链路选择.md>)
- [BuckyOS Service Selector](<../../design/arch/gateway/service selector.md>)
- [Génération de la configuration de la Boot Gateway](<../../design/arch/gateway/boot_gateway的配置生成.md>)
- [Points de test de la construction des routes de Zone](<../../design/arch/gateway/test zone_route_build.md>)
- [SN (Super Node)](../../design/arch/gateway/SN.md)
- [Zone Boot Config et ZoneGateway](<../../design/arch/gateway/zone-boot-config与zone-gateway.md>)
