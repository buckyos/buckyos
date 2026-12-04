<!-- source: doc/zh_CN/protocol-open-internet.md blob: c6dd5eb6db59eb5b12b3154f6bd6f3d916ed5fd6 -->
# Couche protocolaire : l’Internet libre

La couche protocolaire de BuckyOS donne à une Zone une identité vérifiable, des noms qui appartiennent à son propriétaire, et un point d’entrée joignable depuis Internet. Elle se compose de trois groupes de protocoles : DID répond à « qui êtes-vous et quelle clé utilisez-vous », BNS à « à qui appartient un nom et quels documents y sont rattachés », et rtcp à « l’appareil auquel on s’est connecté est-il bien celui-là ». Cet article s’adresse aux ingénieurs et aux développeurs tiers qui découvrent BuckyOS. Après l’avoir lu, vous devriez savoir : à quoi ressemblent les DID des différents sujets du système, où se trouvent les documents DID et comment ils sont résolus et vérifiés ; de quoi BNS se compose aujourd’hui et comment on enregistre un nom ; ce que le SN fait et ne fait pas dans tout cela ; et ce qui est déjà implémenté et ce qui est encore prévu.

## D’où vient la confiance

Pour qu’un appareil installé chez soi soit joignable depuis Internet, il faut en général un fournisseur DNS, un certificat de CA, et, s’il est derrière un NAT, un service de relais. BuckyOS utilise toujours ces services, mais la racine de confiance est la clé du propriétaire lui-même :

- Chaque sujet (propriétaire, Zone, appareil, utilisateur, Agent, application) a un DID. Résoudre un DID donne un document DID, qui contient des clés publiques.
- Les documents sont signés avec la clé du propriétaire. Peu importe d’où vient un document (BNS, un site HTTPS, le DNS, le SN, un cache local) : du moment que le client peut vérifier la signature, il peut savoir si le document a été publié par le propriétaire.
- Les noms, et « qui contrôle un nom à présent », sont enregistrés dans les contrats intelligents de BNS.
- Pour se connecter à un appareil, la poignée de main se fait avec la clé de l’appareil (rtcp), au lieu de se fier uniquement au DNS et aux CA.

Les services centralisés participent toujours à la découverte, à l’accélération et au relais. Dans cette conception, ils peuvent faire échouer des requêtes, mais pas faire accepter un document falsifié par un client. Il existe aujourd’hui deux exceptions, toutes deux liées au SN ; voir « Le rôle du SN » plus loin.

## Structure d’ensemble

```mermaid
flowchart LR
    N["Nom<br/>did:bns:alice<br/>did:web:home.example.com"] --> R["Résolveur<br/>name-client"]
    R --> S1["Contrat BNS<br/>(via le service de résolution BNS)"]
    R --> S2["Résolveur de la Zone<br/>/1.0/identifiers/"]
    R --> S3["HTTPS .well-known"]
    R --> S4["DNS TXT / SN"]
    S1 & S2 & S3 & S4 --> V["Vérification<br/>signature du propriétaire, date, révocation"]
    V --> D["Document DID de confiance<br/>owner / zone / device / agent / app"]
    D --> U1["Connexion aux appareils par rtcp"]
    D --> U2["Connexion et autorisation entre Zones"]
    D --> U3["Installation d’applications, vérification du contenu"]
```

| Couche | Question à laquelle elle répond | Implémentation principale |
| --- | --- | --- |
| DID et documents DID | Qui est ce sujet, quelle est sa clé publique, qui a signé le document | `name-lib` (types de DID et de documents) et `name-client` (résolution et vérification) du dépôt buckyos-base |
| BNS | À qui appartient un nom, et quelle est la version actuelle de chaque type de document rattaché au nom | Le contrat BNS et les composants `bns-*` du dépôt cyfs-gateway ; le proxy BNS du SN |
| rtcp | Le pair connecté détient-il la clé privée d’un appareil donné | L’implémentation de rtcp dans le dépôt cyfs-gateway |

## DID : l’identité

Le DID (Decentralized Identifier, identifiant décentralisé) est le format standard du W3C `did:<méthode>:<identifiant>`. BuckyOS utilise trois méthodes.

### Trois méthodes DID

| Méthode | Exemple | Signification |
| --- | --- | --- |
| `did:bns` | `did:bns:alice`, `did:bns:ood1.alice` | Un nom sur BNS. Les noms peuvent être hiérarchiques ; `ood1.alice` est un sous-nom de `alice` |
| `did:web` | `did:web:home.example.com`, `did:web:ood1.home.example.com` | Le did:web du W3C : le nom est un domaine, et les documents sont obtenus en HTTPS |
| `did:dev` | `did:dev:<x de la clé publique>` | La clé publique de l’appareil elle-même (encodage base64url de la coordonnée x de la clé publique Ed25519) |

Les deux premières sont des DID de nom : il faut une résolution pour obtenir la clé publique, et la clé publique peut changer tandis que le nom reste le même. `did:dev` (et `did:key`) sont des DID de clé : le nom est la clé publique, qui n’a pas besoin d’être résolue et ne peut pas l’être ; le résolveur rejette directement ce type d’entrée.

Chaque type a son utilité. Les DID de nom permettent de désigner un sujet sur la durée, alors que les appareils, clés et adresses qui se trouvent derrière peuvent changer ; les DID de clé permettent aux deux côtés d’une connexion de confirmer que « l’autre détient bien cette clé privée ». C’est pourquoi le document DID d’un appareil a pour `id` un DID de nom (par exemple `did:web:ood1.test.buckyos.io`), et le `did:dev:<x>` qui correspond à la clé publique par défaut du document sert là où il faut prouver la possession de la clé, comme dans la poignée de main rtcp ou la connexion de l’appareil au SN.

Les noms courts que l’utilisateur saisit dans l’interface ou en ligne de commande sont complétés par `DID::from_friendly_name` : un ou deux segments (`alice`, `app1.alice`) sont traités comme des noms BNS, trois segments ou plus (`app1.example.com`) comme des domaines.

### Les sujets et leurs DID

Le DID de la Zone dépend de la façon dont elle a été activée :

- Activation avec un nom BNS enregistré sur le SN : le propriétaire est `did:bns:alice`, et le DID de la Zone est aussi `did:bns:alice` ; le document du propriétaire et le document de Zone sont rattachés séparément au même nom. L’adresse dans le navigateur est `alice.web3.buckyos.ai`.
- Activation avec un domaine personnel : le propriétaire est toujours `did:bns:alice`, et le DID de la Zone est `did:web:home.example.com`.
- Sans SN ni BNS, en ouvrant directement sur la machine une Zone à un seul OOD (`buckyos provision activate --domain <domaine>`) : le propriétaire et la Zone ont tous deux le DID `did:web:<domaine>`. Cette voie nécessite un domaine public fixe.

Les autres sujets de la Zone sont tous des sous-noms du DID de la Zone :

| Sujet | Composition du DID | Exemple | Où se trouve la clé privée |
| --- | --- | --- | --- |
| Propriétaire | Le nom choisi à l’activation | `did:bns:alice` | Dérivée de la phrase de récupération et conservée par le propriétaire ; la page d’activation exige de sauvegarder la phrase de récupération. La même phrase de récupération dérive aussi une adresse EVM, qui détient le nom BNS |
| Zone | Le nom du propriétaire, ou un domaine personnel | `did:bns:alice`, `did:web:home.example.com` | Pas de clé privée propre ; le document de Zone est signé par le propriétaire |
| Appareil (nœud) | `<nom de l'appareil>.<Zone>` | `did:bns:ood1.alice` | Générée sur l’appareil, stockée sous `security/` dans le répertoire d’exécution local de l’appareil |
| Autres utilisateurs de la Zone | `<nom d'utilisateur>.<Zone>` | `did:web:bob.test.buckyos.io` | Générée et stockée par la Zone à la création du compte |
| Agent | `<nom de l'Agent>.<Zone>` | `did:bns:jarvis.alice` | Stockée dans system-config, à `users/<owner>/agents/<agent_id>/key`. Le runtime de l’Agent ne peut pas la lire ; quand il a besoin d’une signature, il appelle `agent.sign_app_doc` de control-panel, qui signe pour lui, et chaque signature est journalisée |
| Application | `<nom de l'application>.<éditeur>` | `did:bns:demo.tester` | L’éditeur |

Le DID d’un Agent n’est pas la même chose que l’application qui l’héberge : l’Agent a son propre DID et sa propre clé, et `AgentSpec` le lie à une instance d’application dans laquelle il s’exécute (voir `src/kernel/buckyos-api/src/app_schema.rs`). Quand un Agent change de nœud ou de runtime, son DID ne change pas.

### Documents DID

Plusieurs documents peuvent être rattachés à un même nom ; on les distingue par le type de document (`doc_type`). Une requête précise toujours « DID + type de document » :

| Type de document | Contenu | Type dans le code |
| --- | --- | --- |
| `owner` | Le propriétaire : nom, nom affiché, avatar, clé publique, Zones liées (`binded_zone_list`), adresse de portefeuille | `OwnerDocument` |
| `zone` | La Zone : propriétaire, liste des OOD, domaine d’accès, SN, documents compacts de chaque appareil | `ZoneDocument` |
| `boot` | Les informations minimales pour l’amorçage de la Zone : liste des OOD, SN, propriétaire, date d’expiration. Aussi réduit que possible pour tenir dans un enregistrement DNS TXT | `ZoneBootDocument` |
| `device` | Un appareil : Zone et propriétaire auxquels il appartient, clé publique, type d’appareil, type de réseau (`net_id`), port rtcp | `DeviceDocument`, `DeviceMiniDocument` |
| `info` | Les informations que l’appareil déclare en cours d’exécution : liste d’IP, CPU, mémoire, etc. Ni signées ni vérifiées | `DeviceInfo` |
| `user` | Le profil public d’un utilisateur, fusionné avec le document `owner` pour l’affichage | `UserProfile` |
| `agent` | Un Agent : propriétaire, clé publique, coordonnées, ports des services qu’il expose | `AgentDocument` |
| `app` | Le document de métadonnées de l’application, AppDoc | `AppDoc` |

`AppDoc` est défini dans `src/kernel/buckyos-api/src/app_doc.rs` ; les autres types sont définis dans `src/name-lib/` du dépôt buckyos-base. Pour des raisons de nommage historiques, beaucoup d’endroits des dépôts les appellent `OwnerConfig`, `ZoneConfig` et `DeviceConfig` ; ce sont des documents DID, pas une configuration d’exécution ordinaire.

Le format des documents suit les documents DID du W3C : `@context` contient `https://www.w3.org/ns/did/v1` et le contexte propre à BuckyOS, les clés publiques sont écrites dans `verificationMethod` (type `Ed25519VerificationKey2020` ; l’id de la clé par défaut est `#main_key`), avec en plus `iat` (date d’émission) et `exp` (date d’expiration). Un document peut être en JSON, ou un JWT signé en EdDSA. Les documents qui doivent circuler sur des canaux non fiables sont toujours des JWT. Le résolveur utilise `iat` pour distinguer les versions plus récentes et plus anciennes d’un même document (le contrat BNS a en plus son propre numéro de version croissant).

### Résolution

Les services système de BuckyOS et cyfs-gateway utilisent le même résolveur : `name-client` du dépôt buckyos-base, dont les points d’entrée sont `resolve_did(did, doc_type)` et `resolve_did_ex`, qui accepte des options. Il cherche une réponse dans cet ordre :

1. Le locker local : des réponses fixes écrites par l’administrateur local ou par un framework de test, à la manière de `/etc/hosts`.
2. Le locker de Zone : le résolveur de cette Zone, à l’adresse de la NodeGateway locale `127.0.0.1:3180`. Pour les noms propres à la Zone, sa réponse est définitive ; pour les noms extérieurs à la Zone, à moins que l’administration de la Zone n’ait enregistré une réponse pour ce nom sous `resolver/cache/` dans system-config, il répond « pas d’avis », et le résolveur continue de chercher.
3. Le cache local.
4. Les sources enregistrées par méthode DID, en trois niveaux : faisant autorité (authority), de confiance (trust) et ordinaire (normal). Les réponses des sources faisant autorité sont adoptées directement ; les sources ordinaires ne fournissent que des candidats, adoptés seulement s’ils passent la vérification. Aucune source de confiance n’est enregistrée par défaut. Les documents de type `owner` ne sont demandés qu’aux sources faisant autorité, jamais aux sources ordinaires.

L’enregistrement des sources par défaut est le suivant (`register_default_sources` de `name-client`) :

| Méthode DID | Source faisant autorité | Sources ordinaires |
| --- | --- | --- |
| `did:bns` | Le service de résolution BNS (`BnsProvider` ; adresse prise dans `bns_host` de `machine.json`, par défaut `bns.buckyos.ai`) | Le point de publication HTTPS du nom sur le domaine passerelle web3, et l’interface de résolution de l’hôte du nom parent ; DNS TXT (utilisé seulement pendant l’amorçage de cette Zone) ; l’interface de résolution du SN (quand `web3_bridge.sn` est configuré) |
| `did:web` | Le point de publication HTTPS du domaine, et l’interface de résolution de l’hôte du nom parent (`WebProvider`) | DNS TXT (utilisé seulement pendant l’amorçage de cette Zone) ; l’interface de résolution du SN (quand `web3_bridge.sn` est configuré) |
| `did:dev`, `did:key` | Non enregistrée, pas de résolution | — |

Toutes les parties fournissent les documents par la même interface HTTP, alignée sur W3C DID Resolution :

```text
GET /1.0/identifiers/<did>?type=<doc_type>    Interface de résolution, renvoie une enveloppe DID Resolution
GET /.well-known/did.json                      Point d'entrée compatible did:web, renvoie le document du type par défaut
GET /.well-known/<doc_type>.json               Obtenir un document par type (extension BuckyOS)
```

Dans l’enveloppe de l’interface de résolution, `didDocumentMetadata.buckyos.documentStatus` donne l’état : `active`, `missing` (l’autorité répond explicitement qu’il n’a jamais été publié), `revoked`, `expired`, `migrated`, etc. Les codes de statut suivent aussi des conventions : `200` signifie qu’il y a un document ; `404` avec `missing` est une réponse négative faisant autorité ; `410` signifie révoqué ou supprimé (`revoked`, `tombstoned`) ; `503` signifie que ce résolveur n’a pas d’avis sur ce nom et que le client doit essayer une autre source ; les DID de clé comme `did:dev` reçoivent `400` ; pour les requêtes de versions historiques avec `versionId` ou `versionTime`, une partie qui ne les prend pas en charge renvoie `501`, et ne fait jamais passer la version actuelle pour une version historique.

Chaque Zone fait tourner un tel résolveur. Il est rattaché au service system-config (`src/kernel/sys_config_service/src/zone_did_resolver.rs`) et exposé à l’extérieur par la ZoneGateway, avec des données issues de system-config : documents du propriétaire et des utilisateurs dans `users/<user>/doc`, appareils dans `devices/<name>/doc` et `devices/<name>/info`, documents d’Agent tirés de l’`AgentSpec` de `users/<owner>/agents/<agent_id>/spec`, et document de Zone tiré de `boot/config`. On peut l’interroger directement sur n’importe quel nœud :

```bash
curl 'http://127.0.0.1:3180/1.0/identifiers/did:web:test.buckyos.io?type=zone'
curl 'http://127.0.0.1:3180/1.0/identifiers/did:web:ood1.test.buckyos.io?type=device'
```

### Vérification

Le résolveur vérifie chaque document candidat individuellement, et ne lui fait jamais confiance simplement parce qu’il « vient de tel service » :

- Les réponses des sources faisant autorité et de confiance sont dispensées de vérification de signature, mais leur identité, leurs dates et leur état de révocation connu sont tout de même contrôlés.
- Les documents des sources ordinaires doivent être des JWT et déclarer `owner`, et `owner` doit être égal au « propriétaire attendu ». Le propriétaire attendu est pris en priorité dans le lien de propriété fourni par la source faisant autorité ; pour `did:bns`, quand la source faisant autorité n’en fournit pas, on se replie sur le nom parent : le propriétaire de `did:bns:ood1.alice` doit être `did:bns:alice`. `did:web` n’a pas ce repli. Un document ne peut pas s’accorder lui-même la confiance en se désignant comme son propre propriétaire. Quand un document issu d’une source ordinaire est identique au dernier hachage publié par la source faisant autorité, sa signature n’est pas vérifiée une nouvelle fois.
- La signature est vérifiée avec la clé que le propriétaire avait au moment où le document a été émis, y compris les anciennes clés depuis remplacées. Ainsi, quand le propriétaire change de clé, les anciens documents restent vérifiables.
- Signatures hébergées par la Zone : les documents des sous-noms directs de la Zone (par exemple `did:bns:g1.alice`) peuvent aussi être signés par l’OOD de cette Zone ; le document de l’appareil signataire doit avoir le même propriétaire et la même Zone que la Zone. La chaîne de confiance est : propriétaire → document d’appareil de l’OOD émis par le propriétaire → document du sous-nom. La Zone peut ainsi émettre des documents pour les sous-noms qu’elle héberge, comme les groupes, sans avoir à utiliser à chaque fois la clé privée du propriétaire.
- Le type `info` (informations d’exécution de l’appareil) n’est ni signé ni vérifié ; il n’est pris que dans les lockers et le cache local, et n’est partagé qu’au sein de la Zone.

Le résultat de la vérification indique de quelle source vient le document, s’il est signé, et de quels documents parents il dépend. La vérification dit seulement « ce document a été publié par le propriétaire » ; que le pair détienne réellement la clé privée du document, c’est à l’application de le prouver séparément, par exemple avec la poignée de main rtcp.

Les documents d’Agent fournis par le résolveur de Zone sont du JSON non signé. Pour une Zone `did:web`, l’interface de résolution est la source faisant autorité, et les autres Zones peuvent les adopter directement ; pour une Zone `did:bns`, les documents d’Agent ne sont pas publiés sur BNS, et un document non signé obtenu auprès d’une source ordinaire ne passe pas la vérification ; les autres Zones ne peuvent donc pas, pour l’instant, résoudre `did:bns:<nom de l'Agent>.<propriétaire>`.

L’amorçage d’un nœud est une exception : il ne résout pas le document du propriétaire en ligne. `$BUCKYOS_ROOT/etc/node_identity.json`, écrit lors de l’activation, contient la clé publique du propriétaire et le DID de la Zone ; c’est la racine de confiance du nœud. Les documents de Zone candidats obtenus sur le réseau à l’amorçage (y compris par DNS TXT) ne sont acceptés que s’ils sont des JWT vérifiables avec cette clé publique locale ; mettre à jour le document du propriétaire passe par la procédure de maintenance. Pour les détails du processus d’amorçage, voir [Flux du noyau : amorçage](flow-boot.md).

### Profils publics et DID Object

Là où une personne est affichée, comme dans les contacts ou les listes de membres d’un groupe, `resolve_user_profile` de `name-client` résout d’abord le document `owner`, puis récupère le profil public de type `user`, fusionne les deux et renvoie le résultat en indiquant la provenance de chaque champ.

Les DID ne servent pas qu’aux personnes et aux appareils. Un `did:web` de type chemin (par exemple `did:web:myhome.com:devices:cam01`) peut identifier n’importe quel objet : son document DID s’appelle une DID Object Card et pointe vers un DID Object Profile, qui utilise un sous-ensemble restreint de la description W3C Web of Things pour déclarer les propriétés, actions et événements de l’objet. Les Agents manipulent ainsi des objets vérifiés par DID et dont les capacités sont déclarées, plutôt que des URL quelconques. `name-lib` contient les types Card et Profile, et `name-client` le client correspondant, `DIDObjectClient`. En ligne de commande, `buckyos obj read` récupère directement la Card et le Profile en HTTP et les affiche ; `buckyos obj call` confie l’appel au xcall des outils d’Agent, qui invoque l’action via `DIDObjectClient`.

> **Prévu (partiellement implémenté) :** Le DID Object Protocol est encore à l’état d’ébauche. Ce qui est implémenté : la résolution des Card et des Profile, la lecture des propriétés et l’invocation des actions selon leur déclaration ; un Profile peut déclarer des événements et une capacité d’indexation (Index Trait). L’interface d’abonnement aux événements n’existe que dans la bibliothèque `agent-did-object-lib` et n’est pas encore reliée à des services ou à des commandes ; `buckyos obj read` ne vérifie pas encore la signature de la Card à la lecture.

## BNS : le système de noms décentralisé

BNS est le système de noms de BuckyOS. Il joue un rôle comparable au DNS, mais les noms et leur contrôle sont enregistrés dans des contrats intelligents. Son périmètre est étroit : il ne stocke que les faits qu’aucun service centralisé ne doit pouvoir réécrire unilatéralement.

- Si un nom existe, à qui il appartient, et quand il expire.
- Quelles clés et quels contrôleurs gèrent le nom.
- La version actuelle, le hachage du contenu et l’état de révocation de chaque type de document rattaché au nom.

Les gros documents, les paquets d’applications et le contenu lui-même ne sont pas stockés sur BNS ; BNS n’en enregistre que le hachage ou une référence, et le contenu réel est vérifié par son identifiant d’objet.

### Noms et enregistrements

Les noms sont des suites d’étiquettes, comme dans le DNS : un nom de premier niveau comme `alice`, un sous-nom comme `ood1.alice`, qui correspondent aux DID `did:bns:alice` et `did:bns:ood1.alice`. Pour chaque nom, le contrat enregistre :

- L’état du nom : le titulaire du titre (une adresse EVM), le propriétaire effectif (le titulaire, sauf désignation d’un autre), la date d’enregistrement, la date d’expiration et la période de grâce. Un nom peut être renouvelé, transféré et libéré.
- Les authority keys : des clés publiques qui peuvent être enregistrées sous le nom pour l’authentification et la signature des documents ; elles peuvent être remplacées et révoquées.
- Les politiques de controller : elles autorisent des contrôleurs à effectuer des opérations comme la publication de documents, avec des restrictions possibles par type de document et par durée de validité, par exemple pour permettre au SN de publier des documents au nom de l’utilisateur. Les opérations qui ne sont pas déléguées à un contrôleur ne peuvent être faites que par le propriétaire.
- Les documents : pour chaque type de document, un document actuel et ses versions historiques ; les documents courts peuvent être stockés directement sur la chaîne, les longs sous forme de référence et de hachage ; les documents peuvent être révoqués.
- Les alias : quand un nom migre vers un autre nom, la résolution renvoie `migrated` et la cible de la migration.
- Les cibles de paiement : un nom peut enregistrer une adresse de paiement, pour de futurs paiements et partages de revenus.

Les documents d’appareil n’ont pas de sous-nom propre sur BNS ; ils sont enregistrés sous le nom du propriétaire, dans un emplacement dont le type de document est le nom de l’appareil (par exemple `ood1` sous `alice`). Quand le service de résolution BNS reçoit une requête qui porte explicitement `type=device` (comme `did:bns:ood1.alice?type=device`), il la fait correspondre à cet emplacement.

### Composants et chemins de lecture et d’écriture

```mermaid
flowchart LR
    W["Écrivains<br/>(proxy du SN, portefeuilles)"] -- "Transactions EVM signées" --> SRV["bns-server<br/>/kapi/bns"]
    SRV -- "eth_sendRawTransaction" --> C["Contrat BNS"]
    C -- "Événements" --> IDX["bns-indexer<br/>projection de lecture SQLite"]
    IDX --> SRV
    SRV -- "/1.0/identifiers/" --> NC["name-client<br/>BnsProvider"]
```

- Le contrat (`src/apps/bns/` du dépôt cyfs-gateway) est une implémentation Solidity sur EVM, et la seule source de vérité de BNS. Les écritures sont toutes des transactions EVM signées ; le contrat décide des autorisations d’après le signataire de la transaction, et ne se fie pas à l’identité que l’appelant déclare.
- `bns-indexer` écoute les événements du contrat et les organise en une projection de lecture dans SQLite. La projection peut être entièrement reconstruite à partir des données de la chaîne et ne constitue pas un état faisant autorité.
- `bns-server` est la projection de lecture plus le relais des transactions : l’interface kRPC `/kapi/bns` fournit des requêtes en lecture seule sur l’état des noms, les authority keys, les documents, les événements, etc., ainsi que des interfaces pour préparer les transactions, relayer les transactions signées (`tx.submit_raw`) et consulter l’état des transactions. Il ne détient aucune clé privée et n’interprète pas le contenu des transactions. Il fournit aussi l’interface de résolution HTTP `/1.0/identifiers/`, et ne répond avec autorité que pour `did:bns`.
- `bns-client` est le client Rust ; `BnsProvider` de `name-client` lit BNS par l’interface de résolution HTTP.

### Enregistrer un nom

Pour l’instant, les noms sont enregistrés via le SN, au cours d’un processus qui se déroule sur la page d’activation :

1. La page d’activation génère une phrase de récupération, en dérive la clé Ed25519 du propriétaire et une adresse EVM, et demande à l’utilisateur de sauvegarder la phrase de récupération.
2. L’utilisateur crée un compte sur le SN avec un code d’invitation. Le SN enregistre le nom BNS en une seule transaction : il crée le nom et écrit le document initial du propriétaire et la politique de controller du SN. Le titulaire du nom est l’adresse EVM de l’étape 1 ; aucune authority key n’est enregistrée à ce moment-là, donc le propriétaire effectif est aussi cette adresse. Le SN paie les frais de transaction. Le SN ne crée le compte local qu’une fois la transaction confirmée.
3. À la validation de l’activation, le nœud publie sur BNS le document de Zone et le document d’appareil (des JWT) via l’interface `bns.publish_document` du SN, ainsi que le document du propriétaire s’il doit être mis à jour, et ne considère l’opération terminée qu’une fois ces documents apparus dans la projection de lecture.

> **Prévu :** Le contrat dispose déjà, en tout ou partie, des capacités suivantes, mais elles n’ont pas encore de point d’entrée complet pour l’utilisateur : l’écriture directe sur BNS par l’utilisateur avec son propre portefeuille (l’interface web de gestion de BNS est pour l’instant en lecture seule) ; les parcours utilisateur de transfert de nom, de renommage et de migration d’alias ; la modification ou la révocation de l’autorisation de publication du SN ; la consultation des documents historiques par date via l’interface de résolution HTTP (elle renvoie pour l’instant `501`) ; les reçus d’achat, paiements et partages de revenus fondés sur les noms (le contrat n’a que des cibles de paiement, pas de mécanisme de reçu).

### Relation avec le DNS et did:web

Les noms BNS doivent être accessibles depuis un navigateur ordinaire ; chaque nom `did:bns` correspond donc à un domaine passerelle web3 : `did:bns:alice` correspond à `alice.web3.buckyos.ai`. Le domaine racine de la passerelle est configuré dans `web3_bridge.bns` de `machine.json`, par défaut `web3.buckyos.ai`. Il ne détermine que la conversion entre DID et domaines, et se configure indépendamment de l’adresse du service de résolution BNS (`bns_host`). Ces domaines passerelles sont servis par le service DNS du SN, avec des réponses tirées des documents présents sur BNS et de l’état en ligne des appareils.

Les enregistrements DNS TXT sont un autre support des informations d’amorçage de la Zone ; ils servent à obtenir le matériel d’amorçage minimal avant que les services HTTP de la Zone ne soient en marche :

```text
BOOT=<JWT du document boot>;
PKX=<x de la clé publique du propriétaire>;
DEV=<JWT du document compact de l'appareil passerelle>;
```

Quand le SN répond aux requêtes TXT, il compose ces enregistrements à partir des documents présents sur BNS, comme `zone` et `boot`. `name-client` n’utilise le DNS comme source ordinaire que pendant l’amorçage de cette Zone, et ce qu’il obtient doit être vérifiable avec la clé publique du propriétaire. Le DNS n’est ici qu’un canal de transport, pas une racine de confiance.

Avec un domaine personnel, le DID de la Zone est `did:web:<domaine>`, et le document de Zone est aussi publié sous le nom BNS du propriétaire. Le domaine peut être résolu par le SN, configuré à la main, ou confié au nœud, qui écrit les enregistrements par l’API du fournisseur DNS. Les trois méthodes exigent un enregistrement TXT `_pkx.<domaine>` qui prouve que le domaine appartient à ce propriétaire, de valeur `PKX(<x de la clé publique du propriétaire>)` ; les enregistrements de résolution du domaine lui-même sont des enregistrements A/AAAA quand la passerelle a une IP publique fixe (`net_id` vaut `wan`), et sinon un CNAME vers `<nom du propriétaire>.web3.<domaine racine du SN>` sur le SN. Pour la marche à suivre, voir la section « Activation » du [Guide de déploiement en entreprise](../../sdk/fr/enterprise/deploy.md) et [Configuration des fournisseurs DNS](../../sdk/fr/enterprise/dns-providers/README.md).

Les documents `did:web` s’obtiennent en HTTPS selon les règles du did:web du W3C : `https://<domaine>/.well-known/did.json`. La ZoneGateway de BuckyOS fournit le document de Zone à cette adresse, et les autres types de documents à `/.well-known/<doc_type>.json` ; pour les sous-noms de la Zone (appareils, utilisateurs, Agents), le client peut aussi interroger `/1.0/identifiers/` sur l’hôte du nom parent.

### Le rôle du SN

Le SN (Super Node) est un nœud d’assistance sur Internet. À ce stade, il assure :

- Les comptes et les codes d’invitation, ainsi que l’enregistrement des noms BNS décrit plus haut et la publication de documents, dont il paie les frais.
- La résolution DNS faisant autorité pour les domaines passerelles web3 et pour les domaines personnels qui lui sont confiés.
- Une déclaration d’adresse comparable au DDNS : les appareils déclarent régulièrement leur état en ligne et leurs adresses, et le SN répond avec les adresses joignables du moment.
- Les défis DNS lors des demandes de certificat : les nœuds écrivent les enregistrements TXT `_acme-challenge` via le SN.
- Le relais : quand la passerelle est derrière un NAT, le trafic passe par un nœud relais attribué par le SN (rtcp).
- Le HTTPS du domaine par défaut : tant que la passerelle n’a pas signalé son propre certificat au SN, c’est le SN qui termine le TLS du domaine par défaut.

Le SN n’est pas une racine de confiance. Les clients traitent l’interface de résolution du SN comme une source ordinaire : chaque document qu’il renvoie est vérifié d’après la signature du propriétaire, et tout ce qu’il peut faire, c’est faire échouer des requêtes. Il y a deux exceptions :

- Pour les noms enregistrés via le SN, le SN est un contrôleur mandaté : la politique de controller écrite à l’enregistrement l’autorise à publier sur BNS, au nom de l’utilisateur, des documents de n’importe quel type rattachés à ce nom, y compris le document du propriétaire. BNS est la source faisant autorité pour `did:bns`, et les clients adoptent directement les documents présents sur BNS. Le serveur du SN applique des contrôles supplémentaires aux documents de propriétaire et n’autorise pas la modification des champs d’identité existants. Ces écritures sont toutes des transactions sur la chaîne, consultables publiquement ; le propriétaire du nom (l’adresse EVM dérivée de la phrase de récupération de l’utilisateur) peut modifier ou révoquer cette autorisation sur la chaîne.
- Pour les Zones qui utilisent le domaine par défaut du SN, tant que la passerelle n’a pas signalé son propre certificat au SN, le SN termine le HTTPS de ce domaine avec son propre certificat générique et peut voir le contenu des requêtes ; voir la section « Relais SN » de [Noyau : cyfs-gateway](kernel-gateway.md).

Une Zone dont la passerelle a une IP publique fixe n’a besoin ni du relais SN ni de la déclaration d’adresse ; si elle utilise en plus un domaine personnel avec des enregistrements A/AAAA écrits directement, l’accès quotidien ne passe pas par le SN. Une Zone `did:web` ouverte avec `buckyos provision activate` ne dépend en rien du SN ni de BNS.

> **Prévu :** Le SN est une infrastructure de transition. L’objectif à long terme est que BNS, les résolveurs locaux et les passerelles contrôlées par les utilisateurs eux-mêmes reprennent ses fonctions actuelles, pour réduire peu à peu à zéro la dépendance des Zones envers le SN.

## rtcp : des connexions fondées sur l’identité de l’appareil

rtcp est le protocole de tunnel implémenté par cyfs-gateway ; il fonctionne comme « un TLS où le DID de l’appareil remplace le certificat ». L’initiateur commence par résoudre et vérifier le document DID de l’appareil pair pour obtenir sa clé publique ; pendant la poignée de main, les deux côtés signent avec la clé privée de leur appareil, échangent des clés éphémères et dérivent des clés de session, puis chaque flux de données est chiffré séparément. Une poignée de main réussie prouve que le pair détient la clé privée de l’appareil, sans dépendre d’une CA. Le port rtcp de chaque nœud est indiqué dans le champ `rtcp_port` du document d’appareil ; il vaut 2980 par défaut.

rtcp est déjà utilisé à deux endroits : le routage entre les nœuds d’une Zone (l’ordonnanceur génère des routes de la forme `rtcp://ood2.<nom d'hôte de la Zone>/`, et les nœuds derrière un NAT sont relayés par le SN) ; et les appels de services système entre Zones. Ces derniers concernent pour l’instant msg-center, HomeStation, et AICC quand il utilise l’AICC d’une autre Zone comme fournisseur de modèles : ils se connectent par rtcp à la passerelle d’en face via le point d’entrée SOCKS de la passerelle locale, `127.0.0.1:3186` ; si la passerelle d’en face n’a jamais vérifié cet appareil, elle refuse la connexion, et quand ils ne peuvent pas se connecter, ils se replient sur HTTPS et retentent rtcp toutes les 5 minutes. Les requêtes HTTP arrivées par rtcp sont marquées par la passerelle avec l’identité de l’appareil pair, ce que verify-hub utilise pour traiter les connexions entre Zones ; voir [Autorisations et confidentialité](permission-and-privacy.md).

Pour les détails du protocole, la dérivation des clés et le modèle de sécurité, voir [rtcp : TLS fondé sur les DID](rtcp.md).

## Deux façons d’accéder à une Zone

Une même Zone accepte deux façons d’y accéder en même temps, l’une pour la compatibilité, l’autre pour la vérification forte :

| | Navigateurs (compatibilité maximale) | Nœuds et clients BuckyOS (vérification forte) |
| --- | --- | --- |
| Trouver le point d’entrée | DNS : `alice.web3.buckyos.ai` ou un domaine personnel | Résoudre et vérifier les documents `owner`, `zone` et `device` |
| Confirmer le pair | Un certificat TLS émis par une CA | La poignée de main rtcp vérifie la clé privée de l’appareil |
| Transport | HTTPS vers la ZoneGateway, ou relayé par le SN | Un tunnel rtcp, avec repli sur HTTPS quand la connexion échoue |
| Vérification du contenu | Repose sur TLS | Les identifiants d’objet sont vérifiés en plus (voir [Protocole CYFS](cyfs-protocol.md)) |

La voie navigateur fonctionne dès qu’il y a un DNS et un certificat, pour que n’importe quel appareil puisse accéder à la Zone. La voie de vérification forte ne dépend pas de l’honnêteté du DNS ni des CA : le DNS, le SN et les sites HTTPS peuvent tous fournir des éléments candidats, mais sans la clé privée du propriétaire et celle de l’appareil, personne ne peut faire accepter au client un document ou une connexion falsifiés.

> **Prévu (partiellement implémenté) :** La voie de vérification forte sert pour l’instant entre les nœuds d’une Zone et pour les appels de services système entre Zones. Une façon générale, pour les clients externes (téléphones, applications de bureau, programmes tiers), d’accéder à une Zone directement par DID sans passer par aucune CA, ainsi que la vérification de bout en bout des liens de contenu `cyfs://`, sont encore en cours de développement.

## Implémentation

- `src/name-lib/` du dépôt buckyos-base : types de DID, `DidDocType`, et définitions de `OwnerDocument`, `ZoneDocument`, `ZoneBootDocument`, `DeviceDocument`, `AgentDocument`, ainsi que de la DID Object Card et du Profile
- `src/name-client/` du dépôt buckyos-base : le résolveur `resolve_did` / `resolve_did_ex`, l’enregistrement des sources, la vérification et les signatures hébergées par la Zone, `BnsProvider`, `WebProvider`, `DnsProvider`, la fusion des profils publics, le client DID Object
- `src/buckyos-kit/src/machine_config.rs` du dépôt buckyos-base : les valeurs par défaut de `bns_host` et `web3_bridge` dans `machine.json`
- `src/kernel/sys_config_service/src/zone_did_resolver.rs` : le résolveur DID de la Zone (`/1.0/identifiers/`, `/.well-known/`)
- `src/kernel/node_daemon/src/active_server.rs` : dérivation des clés, correspondance des noms et publication des documents sur BNS lors de l’activation
- `src/kernel/buckyos-api/src/domain_hosting.rs`, `src/kernel/node_daemon/src/domain/` : les trois façons de configurer un domaine personnel, la preuve de propriété `_pkx` et les enregistrements de résolution
- `src/kernel/node_daemon/src/zone_boot_resolve.rs` : résolution du document de Zone et vérification locale de sa signature à l’amorçage
- `src/kernel/node_active/` : la page d’activation (phrase de récupération, adresse EVM, enregistrement sur le SN, configuration du domaine)
- `src/frame/control_panel/src/user_mgr.rs` : DID et clés des utilisateurs de la Zone
- `src/frame/control_panel/src/agent_mgr.rs`, `src/frame/control_panel/src/agent_signing.rs` : DID, documents et signature pour le compte des Agents
- `src/frame/control_panel/src/app_install_resolver.rs` : résolution du document `app` d’un DID d’application
- `src/kernel/buckyos-api/src/app_doc.rs` : `AppDoc`
- `src/kernel/buckyos-api/src/app_schema.rs` : `AgentSpec` et le chemin des clés d’Agent dans system-config
- `src/kernel/buckyos-api/src/cross_zone_client.rs`, `src/kernel/buckyos-api/src/cross_zone_auth.rs` : appels entre Zones par rtcp, repli sur HTTPS, et assertions de connexion
- `src/frame/aicc/src/provider/builtin/zone_aicc.rs` : appels entre Zones quand AICC utilise l’AICC d’une autre Zone comme fournisseur
- `src/frame/agent-did-object-lib/` : la bibliothèque d’appel des DID Object et d’abonnement à leurs événements
- `src/kernel/scheduler/src/zone_route_builder.rs` : routes rtcp entre les nœuds d’une Zone
- `src/apps/bns/` du dépôt cyfs-gateway : le contrat BNS
- `src/components/bns-client/`, `bns-evm/`, `bns-indexer/`, `bns-server/` du dépôt cyfs-gateway : le client BNS (y compris la politique de controller du SN), les transactions EVM, l’indexation des événements et la projection de lecture, les services de résolution kRPC et HTTP
- `src/components/cyfs-sn/` du dépôt cyfs-gateway : le SN (comptes, proxy BNS, résolution DNS, informations de présence des appareils, attribution des relais)
- `src/components/cyfs-gateway-lib/src/rtcp/` du dépôt cyfs-gateway : rtcp
- `cli/modules/provision.ts` du dépôt buckyos-websdk : ouverture locale sans SN ni BNS
- `cli/modules/obj.ts` du dépôt buckyos-websdk : la commande `buckyos obj`

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Découvrir BNS](<../../design/arch/认识BNS.md>)
- [BNS, le système de noms décentralisé](<../../design/arch/BNS 去中心的名字系统.md>)
- [Unifier les termes Zone DID et hostname](<../../design/arch/zone_did和host_name用语统一.md>)
- [Traitement particulier de resolve DID Document pendant l’amorçage de BuckyOS](<../../design/arch/BuckyOS Booting阶段 resolve-did-document的特殊处理说明.md>)
