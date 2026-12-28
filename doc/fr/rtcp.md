<!-- source: doc/zh_CN/rtcp.md blob: 928323e9e772feda63b40638c4fde0beaf7d8507 -->
# rtcp : TLS fondé sur les DID

rtcp est le protocole de tunnel entre appareils implémenté par cyfs-gateway ; presque toutes les connexions entre appareils dans BuckyOS passent par lui. Ce qu’il fait est proche de TLS : authentifier le pair, négocier les clés, chiffrer le transport. La différence est que l’identité ne vient pas d’un certificat de domaine émis par une CA, mais des DID (identifiants décentralisés) et des documents d’appareil signés par le propriétaire, et qu’il permet de joindre des appareils situés derrière un NAT. Cet article présente les problèmes que rtcp résout, son modèle de connexion, l’essentiel de sa poignée de main et de son authentification, une comparaison avec TLS, et les endroits où BuckyOS l’utilise. Il s’adresse aux contributeurs et aux développeurs tiers qui veulent comprendre le modèle de sécurité réseau de BuckyOS. Pour la spécification complète du protocole, voir [RTCP v4 : protocole et implémentation](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp.md) dans le dépôt cyfs-gateway ; cet article n’en présente que l’essentiel.

rtcp est l’abréviation de Reverse TCP et n’a rien à voir avec le Real-time Transport Control Protocol des RFC.

## Les problèmes à résoudre

Une Zone BuckyOS (l’ensemble des appareils d’un utilisateur ou d’un foyer) se compose en général de quelques appareils sur un réseau domestique, plus un SN (Super Node, un nœud sur Internet qui aide à l’accès) sur Internet. Les appareils doivent appeler les services les uns des autres, et les navigateurs sur Internet doivent accéder aux pages de la Zone. Cela pose trois problèmes :

- L’identité. Les appareils d’une Zone n’ont pas de certificat émis par une CA et ne devraient pas dépendre des CA : l’identité d’un appareil est son DID, et ce qui fait foi, c’est le document d’appareil signé par le propriétaire de la Zone. Il faut une méthode d’authentification qui utilise directement la clé publique du document d’appareil pour prouver que « le pair est bien cet appareil ».
- La joignabilité. Les appareils sont derrière un NAT, et l’extérieur ne peut pas s’y connecter. Un appareil qui ne peut ouvrir que des connexions sortantes doit pourtant pouvoir « être atteint ».
- La sécurité à travers un relais. Quand il n’y a pas de chemin direct, le trafic doit passer par un relais SN, mais le relais ne doit ni voir le texte en clair ni pouvoir se faire passer pour l’une ou l’autre extrémité.

La réponse de rtcp : deux appareils établissent d’abord une connexion durable authentifiée mutuellement par DID (un tunnel), puis chaque flux de données obtient sa propre connexion chiffrée ; quand un accès depuis l’extérieur est nécessaire, l’extrémité qui s’est déjà connectée vers l’extérieur « se reconnecte » à la demande de l’autre ; un relais ne fait que transmettre une connexion sous-jacente, et la poignée de main rtcp externe et le chiffrement se font entre les deux extrémités.

## Modèle de connexion

rtcp a deux types de connexion :

- tunnel : une connexion de contrôle durable, qui porte la poignée de main, les battements de cœur (`Ping`/`Pong`) et les demandes d’ouverture de flux (`Open`/`ROpen`). Une paire d’appareils ne garde qu’un seul tunnel par chemin (direct, ou via un même relais), réutilisé selon les clés publiques des deux appareils et le chemin.
- stream leg : chaque flux (un flux TCP ou des datagrammes) obtient une nouvelle connexion TCP dont le premier paquet est un `HelloStream` portant l’identifiant du flux ; ensuite, il est chiffré avec une clé dérivée pour ce seul flux.

Le point clé est que les connexions de flux sont toujours établies par le côté qui a ouvert le tunnel :

```mermaid
sequenceDiagram
    participant A as Appareil A (derrière un NAT, ouvre le tunnel)
    participant B as Appareil B (accepte les connexions, par exemple le SN)
    A->>B: Connexion TCP + poignée de main, tunnel établi
    Note over A,B: Le tunnel reste en ligne
    B->>A: ROpen (par le tunnel) : ouvre le flux X, port cible 80
    A->>B: Nouvelle connexion TCP, premier paquet HelloStream(X)
    Note over A,B: Le flux X est chiffré, A le confie à un service local selon ses règles
    A->>B: Open (par le tunnel) : je veux ouvrir le flux Y
    A->>B: Nouvelle connexion TCP, premier paquet HelloStream(Y)
```

Quand B veut atteindre A, il envoie `ROpen` et A se reconnecte vers lui : c’est le « Reverse TCP ». A peut être atteint même derrière un NAT, du moment qu’il s’est connecté à B au préalable et maintient le tunnel. Quand A veut atteindre B, il envoie `Open` puis se connecte lui-même. Si le sens est mauvais (le côté passif reçoit `ROpen`), une erreur explicite est renvoyée.

Un tunnel établi avec succès signifie seulement que les deux côtés se sont authentifiés et ont confirmé les clés ; chaque flux passe encore ses propres vérifications de sens, de quota, d’autorisation et de connexion à la cible.

### Forme d’URL

Dans le framework tunnel de cyfs-gateway, les connexions rtcp s’écrivent sous forme d’URL (pour le framework lui-même, voir [Noyau : cyfs-gateway](kernel-gateway.md)) :

```text
rtcp://<DID ou nom d'hôte de l'appareil>[:port]/<cible>
rtcp://<URL bootstrap encodée en pourcentage>@<DID ou nom d'hôte de l'appareil>[:port]/<cible>
```

Quand le port est omis, c’est le `rtcp_port` du document d’appareil du pair qui est utilisé, ou 2980 à défaut. La seconde forme établit d’abord une connexion sous-jacente avec l’URL bootstrap (par exemple relayée par le SN jusqu’à l’appareil cible), puis effectue par-dessus la poignée de main rtcp avec l’appareil cible. Le relais ne voit que les métadonnées de la poignée de main, en clair, et le texte chiffré qui suit. Les flux suivants empruntent la même voie bootstrap et ne reviennent jamais à une connexion directe.

## Identité : qui est le pair

Pour chaque pair, rtcp enregistre trois choses à la fois :

- le DID logique : le nom auquel l’appelant veut se connecter, ou le nom que le pair déclare dans la poignée de main, par exemple un nom d’appareil dans la Zone ;
- le DID d’appareil canonique : le `did:dev` dérivé de la clé publique Ed25519 que le pair utilise réellement ; la réutilisation des tunnels et la preuve de possession de la clé reposent sur lui ;
- la source de confiance : d’où provient cette correspondance « nom vers clé publique ».

Il existe plusieurs sources de confiance : l’adressage direct par `did:dev` (la clé publique est dans le DID) ; les enregistrements de confiance de la machine locale ou de la Zone ; la source faisant autorité de la méthode DID ; et les enregistrements d’amorçage DNS TXT, désactivés par défaut. Les règles métier peuvent attribuer les autorisations selon la source de confiance ; par exemple, un pair qui se connecte avec une simple clé publique (`did:dev`) n’hérite pas des autorisations de propriétaire ou de Zone d’un appareil nommé.

### Obtenir la clé publique du pair lors d’une connexion sortante

Par défaut, `authority_current` est exigé : consulter d’abord les enregistrements de confiance de la machine locale et de la Zone (dans BuckyOS, les enregistrements de la Zone sont fournis par system-config via le port local 3180) ; s’ils donnent une réponse, elle fait foi, y compris une réponse négative comme « n’existe pas » ou « révoqué » ; s’ils n’en donnent pas, interroger la source faisant autorité de cette méthode DID, et le résultat doit porter une preuve d’autorité. Les enregistrements DNS TXT ordinaires passent toujours après la source faisant autorité de la méthode DID ; ce n’est que lorsque `dns_txt_bootstrap` est explicitement activé et que la source faisant autorité est réellement injoignable que les indications `DEV=`/`PKX=` des TXT sont utilisées, et elles sont alors marquées comme ne faisant pas autorité.

### Admission lors d’une connexion entrante

Le pair joint à la poignée de main son document d’appareil signé par le propriétaire. Le récepteur vérifie d’abord la signature du pair avec la clé publique du document, puis vérifie le document avec la bibliothèque de résolution de noms. Cette étape n’utilise que les caches déjà vérifiés localement et les enregistrements de la Zone ; elle n’interroge pas la source faisant autorité de la méthode DID pour une simple poignée de main entrante, afin que personne ne puisse se servir d’une poignée de main pour faire envoyer des requêtes au nœud. Une fois la vérification réussie, le niveau de relation configuré décide de l’acceptation :

| `named_min_relation` | Exigence |
| --- | --- |
| `same_zone` | Le propriétaire du document est le même que celui de cette machine, et la Zone du document est aussi celle de cette machine |
| `known_owner` | Le document est vérifié et porte une preuve de confiance d’un document de propriétaire |
| `any` | Il suffit que le document soit vérifié, quelle que soit la relation |

Les pairs dont le document est explicitement invalidé (par exemple remplacé par une version plus récente, ou révoqué) sont rejetés d’emblée. Les pairs sans document d’appareil, et ceux dont cette machine ne peut pas encore vérifier le document (par exemple quand elle n’en a aucune trace, comme pour un appareil d’une autre Zone qui se connecte pour la première fois), sont traités comme anonymes et rejetés par défaut (`anonymous: reject`) ; quand c’est explicitement autorisé, ils ne sont acceptés que sur la base de la clé publique dont ils prouvent la possession, sans information de propriétaire ni de Zone.

Après l’acceptation, si une confirmation en arrière-plan auprès de la source faisant autorité révèle que le document d’appareil a été remplacé par une version plus récente ou invalidé, les tunnels existants de cette identité sont fermés et ses connexions ultérieures sont refusées. Un même DID d’appareil canonique ne peut correspondre qu’à un seul nom logique vérifié à un instant donné, pour qu’une même clé ne puisse pas se faire passer pour deux noms d’appareil.

## Poignée de main et chiffrement

Une poignée de main de tunnel échange quatre paquets une fois la connexion TCP établie :

1. `Hello` (en clair) : le DID de l’initiateur, son port d’écoute, un JWT facultatif du document d’appareil, et un jeton signé en EdDSA. L’`aud` du jeton est `buckyos-rtcp-v4-hello`, et son contenu comprend les noms des deux côtés, le DID d’appareil canonique du pair, une clé publique X25519 éphémère, la date d’émission (validité de 60 secondes au plus) et un nonce.
2. `HelloAck` (en clair) : un jeton signé par le répondeur avec sa propre clé d’appareil (`aud` vaut `buckyos-rtcp-v4-ack`), qui porte sa propre clé publique X25519 éphémère et est lié au `Hello` auquel il répond.
3. `HelloAckConfirm` (le premier enregistrement chiffré) : l’initiateur renvoie le défi du répondeur, chiffré avec la clé négociée, ce qui prouve que les deux côtés ont obtenu la même clé.
4. `TunnelResult` (chiffré) : après ses vérifications d’admission, le répondeur indique s’il accepte. L’initiateur ne considère le tunnel comme établi que s’il reçoit « accepté ».

L’essentiel de la dérivation des clés :

- Un ECDH sur les clés publiques X25519 éphémères des deux côtés donne un secret partagé, à partir duquel HKDF-SHA256 dérive la clé et l’IV du canal de contrôle. Les entrées de la dérivation comprennent les DID logiques et les DID d’appareil canoniques des deux côtés, les deux clés publiques éphémères et les deux nonces ; une différence sur n’importe lequel des noms, clés, rôles ou instances de poignée de main donne donc une clé différente.
- Chaque flux dérive sa propre clé à partir de la clé du canal de contrôle et de l’identifiant du flux ; les flux n’utilisent pas directement la clé du canal de contrôle.
- La couche d’enregistrement est en AES-256-GCM, avec au plus 16 Kio de texte en clair par enregistrement, et les deux sens utilisent des séquences de nonces différentes.
- Chaque clé a une limite d’usage : pour le canal de contrôle, au plus 2^24 enregistrements ou 4 Gio par sens, et 24 heures ; pour un flux, au plus 2^20 enregistrements ou 1 Gio par sens, et 24 heures. Quand un tunnel expire ou que les identifiants de flux sont épuisés, les deux côtés ferment l’ancien tunnel et obtiennent de nouvelles clés à la poignée de main suivante ; il n’y a pas de renouvellement de clé à chaud.

Les datagrammes (sémantique UDP) sont découpés par longueur à l’intérieur d’un flux chiffré, 65507 octets au plus chacun ; ce sont des messages émulés sur un flux, qui ne conservent pas la sémantique de perte et de désordre d’UDP.

### Choix de l’IP

Quand le pair a plusieurs adresses, rtcp utilise les IP candidates fournies par la bibliothèque de résolution de noms (triées selon le RTT et l’historique d’échecs enregistrés localement) et les essaie en parallèle, comme Happy Eyeballs : la première tentative démarre immédiatement, une autre démarre ensuite toutes les 250 millisecondes, et la première à terminer la poignée de main l’emporte. Les flux suivants privilégient l’adresse qui a fonctionné la dernière fois, toujours en concurrence parallèle.

### Maintien de la connexion

Un tunnel envoie régulièrement des `Ping` ; s’il ne reçoit pas de `Pong` correspondant, il est fermé et retiré. Un tunnel configuré pour être maintenu en permanence (`keep_tunnel`) est reconstruit après un certain nombre d’échecs consécutifs. Les tunnels ouverts par cette extrémité qui n’ont eu aucun flux depuis longtemps sont fermés.

## Chaque flux est autorisé séparément

L’authentification du tunnel répond seulement à la question « qui est le pair » ; elle ne l’autorise pas à accéder à n’importe quel service. Avant d’être transmis, chaque flux passe par les règles process chain (le langage de règles de cyfs-gateway) de la pile de protocole rtcp, et ces règles voient :

- `source_device_id`, `source_canonical_device_id` : le DID logique et le DID d’appareil canonique du pair ;
- `source_identity_trust` : la source de confiance ;
- `source_zone_relation` : `same_zone`, `cross_zone` ou `unknown` ;
- `dest_host`, `dest_port`, `protocol`, `stream_purpose` : la cible à laquelle le pair veut se connecter et le type de flux ;
- l’IP et le port source de la connexion sous-jacente.

Quand un flux est confié à un service HTTP, la passerelle transmet au service HTTP le DID du pair et la source de confiance établis par la poignée de main ; les en-têtes de requête de même nom envoyés par le client ne peuvent pas les falsifier.

## Comparaison avec TLS

| | TLS (Web PKI) | rtcp |
| --- | --- | --- |
| Identité | Nom de domaine, certificat émis par une CA | DID, document d’appareil signé par le propriétaire |
| Racine de confiance | La liste de CA intégrée au système | La clé publique du propriétaire, les enregistrements de confiance de la Zone, la source faisant autorité de la méthode DID |
| Sens de l’authentification | En général, le serveur seulement | Mutuelle ; les deux côtés signent avec leur clé d’appareil |
| Échange de clés | ECDHE | X25519 éphémère, dérivation par HKDF-SHA256 |
| Chiffrement des enregistrements | AES-GCM, ChaCha20-Poly1305, etc., négociable | AES-256-GCM fixe, sans négociation d’algorithme |
| Sens de connexion | Le client se connecte au serveur | Dès qu’une extrémité maintient un tunnel, l’autre peut lui demander de se reconnecter ; les appareils derrière un NAT sont donc joignables |
| Multiplexage | Une session par connexion | Un tunnel de contrôle ; chaque flux a sa propre connexion et sa clé dérivée |
| À travers un relais | Non prévu | Permet d’établir d’abord la connexion sous-jacente via un relais ; le relais ne voit que les métadonnées de la poignée de main et le texte chiffré |
| Confidentialité de l’identité | TLS 1.3 chiffre les certificats | Non fournie : `Hello`, `HelloAck` et les documents d’appareil sont en clair |
| Révocation | CRL, OCSP | Les tunnels existants sont fermés quand un document a une version plus récente ou est invalidé par l’autorité ; pas d’interrogation périodique de révocation |

rtcp n’a pas vocation à remplacer HTTPS pour l’accès externe. Les navigateurs accèdent toujours à la Zone avec un TLS standard et des certificats de CA publiques ; rtcp sert entre appareils, et pour acheminer le trafic TLS venu de l’extérieur jusqu’aux appareils derrière un NAT.

## Limites connues

Voici les risques que l’implémentation actuelle accepte explicitement :

- `HelloStream` n’a pas d’authentification de message supplémentaire. Un attaquant présent sur la liaison qui connaît l’identifiant d’un flux en attente peut s’en emparer, mais il ne peut provoquer qu’un déni de service ; il ne peut ni lire ni falsifier les données métier.
- Il n’y a pas d’enregistrement de fermeture authentifié. Une connexion fermée à la limite d’un enregistrement est traitée comme une fin normale ; une troncature de la fin ne peut donc pas être distinguée d’une fermeture normale.
- La confidentialité de l’identité n’est pas assurée : un observateur sur la liaison peut voir les DID et les documents d’appareil des deux côtés.
- Les paquets de poignée de main sont limités à 64 Kio ; un document d’appareil trop volumineux ne peut pas tenir dans `Hello`.
- Il n’y a pas d’interrogation périodique de révocation en arrière-plan. Si un appareil révoqué ne se connecte plus à ce nœud, ses tunnels existants ne peuvent être nettoyés que par les battements de cœur, la rotation à expiration ou une confirmation à la demande auprès de l’autorité.

## Où BuckyOS utilise rtcp

- Le cyfs-gateway de chaque nœud a une pile de protocole rtcp `node_rtcp`, dont le port vient du document d’appareil (2980 par défaut) et dont l’identité est le DID de l’appareil local. Elle rejette les pairs anonymes, et les pairs nommés doivent avoir au moins `known_owner`.
- Appels de services au sein d’une Zone : la NodeGateway locale (`127.0.0.1:3180`) transmet les requêtes par rtcp au nœud qui fournit le service. Le candidat direct de la table de routage est `rtcp://<nom du nœud>.<nom d'hôte de la Zone>/` ; les candidats relayés par le SN ou par une ZoneGateway utilisent la forme bootstrap, et le rtcp jusqu’au nœud cible reste de bout en bout. Le protocole du service peut donc être du HTTP en clair.
- Tunnels maintenus en permanence : les nœuds dont le mode d’accès n’est pas une IP publique fixe (`wan`) maintiennent un tunnel avec le relais SN quand la Zone a un SN ; les OOD maintiennent aussi des tunnels entre eux, et les nœuds ordinaires avec deux OOD au plus. C’est par ce tunnel que le SN fait entrer les accès extérieurs, avec `ROpen`.
- Accès depuis Internet : une fois que la passerelle du nœud a signalé au SN qu’elle dispose de son propre certificat, le SN ne déchiffre pas le HTTPS destiné au domaine de la Zone ; il envoie le trafic TLS brut par rtcp au port 443 du nœud, qui termine le TLS ; le HTTP va au port 80. Pour la situation antérieure à ce signalement, voir la section « Relais SN » de [Noyau : cyfs-gateway](kernel-gateway.md). Les règles de `node_rtcp` imposent que les pairs extérieurs à la Zone (SN compris) ne puissent atteindre que 80 et 443.
- L’identité d’appareil que voient les services : la NodeGateway écrit le DID d’appareil du pair et la source de confiance établis par rtcp dans les en-têtes de requête `X-Cyfs-Rtcp-Device` et `X-Cyfs-Rtcp-Trust`, après avoir supprimé les en-têtes de même nom envoyés par le client.
- Accès entre Zones : les services système atteignent le port 80 des autres Zones par la sortie SOCKS5 locale `127.0.0.1:3186` ; cette sortie se connecte par rtcp à l’appareil d’entrée de l’autre Zone, qui décide d’accepter ou non selon ses propres règles d’admission. Quand la passerelle d’en face n’a jamais vérifié le document de cet appareil, les règles d’admission ci-dessus la conduisent à le rejeter comme pair anonyme ; le client inter-Zones passe alors en HTTPS pour atteindre l’autre Zone, et retente rtcp toutes les 300 secondes.
- Node Executor : quand d’autres nœuds atteignent le port local 3184 par rtcp, les règles cherchent `source_device_id` dans la liste blanche.
- Indices de connectivité directe : node-daemon interroge la passerelle locale sur l’état des tunnels rtcp et le déclare comme observation réseau ; l’ordonnanceur s’en sert pour juger si deux nœuds peuvent se connecter en direct.

## Extensions du relais (prévu)

> **Prévu :** Le relais n’existe pour l’instant que sous une forme explicite à un saut : l’appelant écrit dans l’URL par quel relais passer d’abord. Le dépôt cyfs-gateway contient une [ébauche de conception d’un réseau de tunnels pair à pair RTCP Overlay](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp%20rely.md), qui envisage de permettre à n’importe quel nœud de servir de relais, de prendre en charge le relais transparent et les chemins à plusieurs sauts, et de faire passer le SN du statut de « seul relais » à celui de simple pair parmi d’autres. Rien de cela n’est encore implémenté.

## Implémentation

- `src/components/cyfs-gateway-lib/src/rtcp/rtcp.rs` de cyfs-gateway : résolution d’identité, poignée de main, gestion des tunnels, `Open`/`ROpen`, mise en concurrence des IP
- `src/components/cyfs-gateway-lib/src/rtcp/package.rs` de cyfs-gateway : format et analyse des paquets de contrôle
- `src/components/cyfs-gateway-lib/src/rtcp/stream_helper.rs` de cyfs-gateway : attente et remise des `HelloStream`
- `src/components/cyfs-gateway-lib/src/rtcp/datagram.rs` de cyfs-gateway : découpage des datagrammes
- `src/components/cyfs-gateway-lib/src/aes_stream.rs` de cyfs-gateway : couche d’enregistrement AES-256-GCM et limites d’usage des clés
- `src/components/cyfs-gateway-lib/src/stack/rtcp_stack.rs` de cyfs-gateway : configuration de la pile de protocole rtcp, admission et autorisation de chaque flux
- `src/name-client/` de buckyos-base : résolution et tri des IP, vérification des documents d’appareil
- `src/rootfs/etc/boot_gateway.yaml` : la pile de protocole `node_rtcp` de BuckyOS et ses règles, l’en-tête de requête `X-Cyfs-Rtcp-Device`
- `src/kernel/node_daemon/src/boot.rs` : cibles des tunnels permanents, liste des noms qui ne passent pas par la résolution des enregistrements de Zone
- `src/kernel/node_daemon/src/gateway_tunnel_probe.rs` : interrogation de l’état des tunnels
- `src/kernel/scheduler/src/zone_route_builder.rs` : génération des URL rtcp directes et relayées
- `src/kernel/node_daemon/src/sn_zone_info.rs` : quels appareils maintiennent un tunnel avec le SN
- `src/kernel/buckyos-api/src/cross_zone_client.rs` : les appels entre Zones passent d’abord par rtcp via la sortie 3186, puis en HTTPS en cas d’échec

Documents associés dans le dépôt cyfs-gateway : [RTCP v4 : protocole et implémentation](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp.md), [Déploiement rapide d’un nœud de transition HTTPS + RTCP](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp_https_transition_quickstart.md).

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [SN (Super Node)](../../design/arch/gateway/SN.md)
- [Sélection multi-liaison des services](<../../design/arch/gateway/服务的多链路选择.md>)
