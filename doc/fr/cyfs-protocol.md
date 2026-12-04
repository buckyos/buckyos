<!-- source: doc/zh_CN/cyfs-protocol.md blob: f405f463db092af76de4a707210076b316daf112 -->
# Protocole CYFS : le nouveau Content Network

CYFS est le protocole de réseau de contenu de BuckyOS : il définit comment le contenu publié est nommé, comment il est lu d’une Zone à l’autre, et comment les octets lus sont vérifiés. Cet article s’adresse aux ingénieurs et aux développeurs tiers qui veulent comprendre le protocole CYFS lui-même. Les documents de référence du protocole se trouvent dans le dépôt cyfs-ndn ; cet article en est un résumé et précise, point par point, ce qui est déjà implémenté dans cyfs-ndn et BuckyOS et ce qui est encore prévu. Pour le fonctionnement d’ensemble du réseau de contenu (publication, curation, consommation, attribution), voir [Couche protocolaire : (Agent) Content Network](protocol-content-network.md).

## Positionnement : un protocole sémantique très mince

CYFS ne s’occupe que de la couche sémantique du contenu : comment un contenu publié est identifié par un identifiant d’objet, comment le contenu circule entre Zones, et comment les données lues sont vérifiées. Dans CYFS, un « nœud » désigne une Zone, pas un appareil précis : le téléphone, l’ordinateur et le serveur domestique d’une personne appartiennent généralement, du point de vue de CYFS, à la même Zone.

Techniquement, CYFS est une extension minimale de HTTP : quelques en-têtes `cyfs-*` de plus dans les réponses, et une notation de plus dans les URL pour l’adressage à l’intérieur d’un objet. Tout ce que HTTP, JWT, W3C DID ou la RFC 8785 savent déjà faire, CYFS ne le redéfinit pas. Les capacités suivantes sont délibérément laissées hors du protocole :

| Capacité | Prise en charge par |
| --- | --- |
| Identité | W3C DID ; dans BuckyOS, principalement BNS et `did:web`, voir [Couche protocolaire : l’Internet libre](protocol-open-internet.md) |
| Connexions de confiance entre nœuds | Le cadre de tunnels de cyfs-gateway, par exemple [rtcp](rtcp.md) |
| Paiement et règlement | Le protocole exige seulement, pour accéder à un contenu protégé, une preuve d’achat vérifiable ; il ne précise pas comment l’obtenir |
| Métadonnées globales | Contrats intelligents. CYFS n’utilise pas de DHT |
| Échange P2P par pièces (piece), Tracker | Pas de définition propre. Un Chunk peut être tiré de n’importe quelle source, puis vérifié par son Chunk ID |

Deux principes traversent le protocole :

- **Tirer, jamais pousser (No-Push / Pull-first).** Un contenu arrive dans une Zone parce que le destinataire (ou un curateur qui travaille pour lui) décide de le tirer, et non parce que l’éditeur le pousse. On peut livrer entre Zones de petits objets comme des messages ou des commentaires, mais les pièces jointes et les gros contenus sont toujours tirés par le destinataire, à la demande.
- **Trouver une source et vérifier sont deux choses distinctes.** Qui peut dire « ces données se trouvent peut-être là-bas » peut être très permissif ; la fiabilité des données renvoyées par une source ne dépend que de leur passage au contrôle de l’identifiant d’objet. Les miroirs, les caches et les nœuds intermédiaires peuvent donc tous être non fiables.

## Documents de référence et état de l’implémentation

Les documents du protocole se trouvent dans le répertoire `doc/CYFS Protocol/` du dépôt cyfs-ndn :

- [CYFS Protocol](https://github.com/buckyos/cyfs-ndn/blob/main/doc/CYFS%20Protocol/CYFS%20Protocol.md) : le texte du protocole. C’est un brouillon en cours de révision, qui se dit lui-même en avance sur l’implémentation actuelle.
- [Objets standard de CYFS](https://github.com/buckyos/cyfs-ndn/blob/main/doc/CYFS%20Protocol/CYFS%20标准对象.md) : les règles de calcul des identifiants d’objet et les champs de chaque objet standard.
- [Instances des objets standard existants du protocole CYFS](https://github.com/buckyos/cyfs-ndn/blob/main/doc/CYFS%20Protocol/CYFS协议现有标准对象实例.md) : des instances JSON des objets standard.

L’implémentation est répartie sur plusieurs dépôts : dans cyfs-ndn, `ndn-lib` (modèle d’objets, URL et en-têtes HTTP), `named_store` (stockage local des objets nommés, c’est-à-dire NamedStore), `bucket_store` (buckets et logique de lecture de `/ndn/`) et `ndn-toolkit` (client et serveur de répertoire) ; deux types de serveurs dans cyfs-gateway ; et, dans BuckyOS, les services système qui les utilisent. Le module `ndn` du SDK TypeScript (paquet npm `buckyos`) implémente le même calcul des identifiants d’objet.

État, section par section du protocole :

| Contenu du protocole | État |
| --- | --- |
| Identifiants d’objet, Chunk ID, JSON canonique, objets standard | Implémenté |
| `FileObject` → `ChunkList` → Chunk, découpage standard de 32 MiB | Implémenté |
| Lecture par identifiant d’objet (O Link), `inner_path`, `resp=raw`, Range, `hint` | Implémenté, servi à l’extérieur par le `/ndn/` de BuckyOS ; `inner_path` ne suit que les relations de contenance et ne renvoie pas de valeurs de champs |
| Chemins sémantiques et signature `PathObject` (R Link) | Partiellement implémenté : le code de signature et de vérification existe, mais les liaisons signées par les serveurs existants ne passent pas le vérificateur par défaut ; les Zones BuckyOS ne le fournissent pas par défaut |
| Liaisons de chemin signées par des DID sub-host | Prévu |
| `SameAs` (un grand Chunk servi par concaténation d’une ChunkList) | Implémenté (côté stockage) |
| Vérification partielle des grands conteneurs (`cyfs-inner-proof`) | Prévu ; seul l’en-tête HTTP est défini |
| Livraison inter-Zones de petits objets `dispatch` et résultats de livraison | Implémenté, utilisé par HomeStation et msg-center |
| Cache côté réception (la passerelle conserve les livraisons quand l’amont est indisponible) | Partiellement implémenté : cyfs-gateway a une implémentation ; la passerelle par défaut de BuckyOS ne l’active pas |
| Répertoires au mieux (`?list=loose`) | Prévu ; `ndn-lib` n’a que des fonctions d’aide à l’analyse |
| En-têtes de contexte de requête (`cyfs-original-user`, etc.) | Partiellement implémenté : ils peuvent être analysés et définis ; les services de BuckyOS ne les utilisent pas encore |
| Vérification des reçus d’achat | Partiellement implémenté : seuls les champs sont vérifiés, pas la signature |
| Téléchargement multisource, Tracker, incitations, accélération transparente | Prévu |
| Documents de diffusion de contenu, preuves d’inclusion, versions et révocation | Prévu ; le type d’objet des preuves d’inclusion est implémenté |

Les sections suivantes reprennent cet ordre.

## Objets et identifiants d’objet

### Forme d’un identifiant d’objet

CYFS identifie un contenu par son hachage. La forme textuelle d’un identifiant d’objet (ObjId) est :

```text
{obj_type}:{hex(obj_hash)}
```

Par exemple `sha256:d1127e66…` ou `cyfile:7d28f1f3…`. À gauche, le type ; à droite, la chaîne d’octets calculée selon les règles de ce type. Le même identifiant a aussi une forme base32 : on concatène les octets UTF-8 de `obj_type`, `:` et les octets de `obj_hash`, puis on encode avec l’alphabet de la RFC 4648, en minuscules et sans remplissage. Par convention du protocole, la forme base32 n’est utilisée que dans les URL (en particulier dans les noms d’hôte), et la forme hexadécimale dans les champs JSON.

### Chunk et Chunk ID

Un Chunk est une suite d’octets immuable, et un Chunk ID est une sorte d’identifiant d’objet. L’implémentation actuelle accepte les types `sha256`, `sha512`, `blake2s256` et `keccak256`, ainsi que leurs variantes mix `mix256`, `mix512`, `mixblake2s256` et `mixkeccak256`. Les types mix placent la longueur des données devant le hachage :

```text
obj_hash = varint(u64(data_length)) || hash(data)
```

`varint` est du LEB128 non signé. Ainsi, l’identifiant seul indique la taille du Chunk, et l’ordonnancement d’un téléchargement n’a pas besoin de l’ouvrir d’abord. Le type le plus utilisé dans le système est `mix256`.

Il existe aussi `qcid` : pour un fichier de moins de 12 KiB, c’est le SHA-256 du fichier entier ; sinon, on ne hache que 4 KiB au début, au milieu et à la fin, avec un préfixe de longueur. Il ne sert qu’à la détection rapide des doublons et à savoir si un fichier local a changé ; il ne peut pas servir de preuve d’intégrité.

### Objets nommés

Un contenu structuré est un objet nommé (NamedObject) : un objet JSON qu’on canonicalise selon la RFC 8785 (JSON Canonicalization Scheme), dont on calcule le SHA-256 et auquel on ajoute un préfixe de type pour obtenir son identifiant d’objet. La canonicalisation garantit que des langages et des implémentations différents calculent le même identifiant pour le même objet. Attention : un champ absent et un champ valant `null` sont deux valeurs JSON différentes et donnent des identifiants différents ; un champ facultatif sans valeur doit donc être omis.

Un objet peut aussi être transporté sous forme de JWT. L’identifiant d’objet n’est alors calculé qu’à partir des claims du JWT, indépendamment de l’en-tête et de la signature du JWT. Vérifier l’identifiant d’objet et vérifier la signature sont deux choses différentes : la première prouve que « le contenu n’a pas été modifié », la seconde « qui l’a signé » ; la seconde relève de la confiance et de l’autorisation des couches supérieures.

### Objets standard

Types actuellement activés dans `ndn-lib` :

| Type | Objet | Usage |
| --- | --- | --- |
| `cyfile` | `FileObject` | Fichier : métadonnées comme le nom et la taille ; `content` pointe vers un Chunk ou une ChunkList |
| `cydir` | `DirObject` | Répertoire |
| `clist` | `ChunkList` | Liste de Chunks concaténés dans l’ordre pour former un fichier |
| `cymap` | `SimpleObjectMap` | Correspondance de clés vers des objets, utilisée comme élément constitutif des conteneurs |
| `cypath` | `PathObject` | Déclaration signée indiquant vers quel objet pointe actuellement un chemin sémantique |
| `cyinc` | `InclusionProof` | Preuve d’inclusion d’un contenu par un curateur |
| `cyact` | `ActionObject` | Un sujet a effectué une action sur une cible, comme télécharger, installer, acheter |
| `cyrel` | `RelationObject` | Relation entre objets, comme l’équivalence ou l’appartenance |
| `cymsg` | `MsgObject` | Message |
| `cyrece` | `ReceiptObj` | Accusé de livraison |
| `pkg` | `PackageMeta` | Métadonnées de paquet logiciel, implémentées dans `package-lib` |

`cylist` et `cypack` ne sont que des noms de types réservés, sans structure correspondante pour l’instant. JSON est extensible : les objets standard peuvent porter des champs personnalisés, et les applications peuvent construire des objets avec leurs propres noms de types.

### Gros fichiers : FileObject, ChunkList et 32 MiB

Un gros fichier n’est pas placé dans un seul Chunk, mais organisé ainsi :

```text
FileObject --content--> ChunkList --> Chunk, Chunk, ...
```

Pour que toutes les implémentations découpent exactement la même ChunkList à partir du même fichier, le protocole définit un découpage standard : un Chunk tous les 32 MiB, dans l’ordre (le dernier peut être plus petit), chacun haché en `mix256`. L’identifiant d’objet d’une `ChunkList` porte lui aussi un préfixe de longueur, mais cette longueur est la taille totale du fichier :

```text
clist:hex( varint(total_size) || sha256(JSON canonique du tableau des Chunk ID) )
```

Avec un découpage uniforme, le téléchargement d’un fichier peut tirer ses Chunks en parallèle, les Chunks déjà présents dans d’autres fichiers n’ont pas à être retéléchargés, et chaque Chunk peut être vérifié isolément. L’implémentation actuelle exige que les membres d’une ChunkList soient de type mix (sinon la taille totale ne peut pas être calculée), et un Chunk de NamedStore ne dépasse pas non plus 32 MiB.

## Lecture par identifiant d’objet : O Link et `/ndn/`

### Formes d’URL

Quand l’identifiant d’objet est connu, la lecture utilise un lien d’objet direct (O Link) :

```text
http://$zone/ndn/<obj_id>
http://$zone/ndn/<base32_obj_id>
http://<base32_obj_id>.$zone/
```

Comme le client connaît l’identifiant à l’avance et peut vérifier lui-même les octets reçus, le contenu ne peut pas être altéré même si le transport est du HTTP en clair ; le texte en clair ne protège simplement pas contre l’écoute. La troisième forme place l’objet dans le nom d’hôte, pour que le navigateur le traite comme une origine distincte ; le protocole l’autorise, mais elle n’est pas activée par défaut.

### Adressage à l’intérieur d’un objet : `inner_path`

Dans une URL, `/@/` signifie « continuer en prenant un champ à l’intérieur de l’objet courant ». `/ndn/<file_id>/@/content` localise d’abord le `FileObject`, puis prend son champ `content` ; si la valeur du champ est un identifiant d’objet, la requête renvoie l’objet ou les données vers lesquels il pointe. La règle complète du protocole : à l’intérieur d’un segment `/@/<step>`, les valeurs sont prises niveau par niveau comme un JSON Path, et `/@/` n’est utilisé qu’aux frontières entre identifiants d’objet.

À chaque niveau parcouru, la réponse porte un en-tête `cyfs-parents-N` numéroté dans l’ordre, contenant l’objet parent de ce niveau en JSON canonique (`json:` suivi de base64url) ou seulement son identifiant (`oid:`). Le client peut vérifier niveau par niveau le long de cette chaîne et effectuer en une seule requête le contrôle complet « objet racine → champ → contenu final ».

### En-têtes de réponse et `resp=raw`

| En-tête | Signification |
| --- | --- |
| `cyfs-obj-id` | Identifiant d’objet du contenu renvoyé |
| `cyfs-parents-N` | Le N-ième objet parent de la chaîne `inner_path` |
| `cyfs-chunk-size` | Quand un Chunk est renvoyé, la taille complète de ce Chunk, indépendamment de Range |
| `cyfs-path-obj` | Liaison signée d’un chemin sémantique, voir la section suivante |

Avec `?resp=raw`, le serveur renvoie tel quel le JSON de l’objet localisé, sans aucun en-tête de vérification et sans déplier davantage les références. C’est utile quand le client a déjà vérifié l’objet racine et veut seulement lire des objets enfants en masse ; utiliser `resp=raw` sur un chemin sémantique ramène la confiance au niveau d’un simple GET HTTP.

### Rendre la lecture possible aux outils HTTP ordinaires

Les liens sous `/ndn/` doivent pouvoir être lus directement par curl, ffmpeg ou la balise `<video>` d’un navigateur :

- Un lien vers un `FileObject` renvoie directement les octets du fichier, comme `/@/content` ; une `ChunkList` renvoie les octets concaténés.
- Les Range à plage unique sont prises en charge (`bytes=a-b`, `bytes=a-`, `bytes=-n`), y compris à cheval sur des frontières de Chunks, et renvoient 206 ; les Range à plages multiples renvoient le contenu complet ; une plage impossible à satisfaire renvoie 416.
- Les en-têtes `cyfs-*` ne sont que des informations supplémentaires, que les outils ordinaires peuvent ignorer.

Ces outils ne permettent pas facilement de définir des en-têtes personnalisés ; l’autorisation de lecture est donc placée dans le paramètre d’URL `hint`. `hint` est du JSON canonique encodé pour l’URL, avec deux champs, tous deux facultatifs :

```json
{ "path": "<root_obj_id>/@/content/@/3", "token": "<jeton d’accès>" }
```

`path` donne la racine d’autorisation et le chemin de la racine à la cible ; `token` est un jeton permettant de lire la racine d’autorisation. Le protocole ne définit que la syntaxe ; c’est la Zone qui décide qui peut lire.

### `/ndn/` dans BuckyOS

La ZoneGateway de BuckyOS transmet `/ndn/*` à nfs-server (la route est écrite dans `src/rootfs/etc/boot_gateway.yaml`) ; la décision d’accès comme la lecture se font dans nfs-server, avec une logique de lecture issue de `bucket_store::ndn_read` de cyfs-ndn. C’est le point d’entrée unique pour lire par identifiant d’objet entre Zones, avec les règles suivantes :

- **Connaître un identifiant d’objet ne permet pas de le lire.** Une requête anonyme n’est autorisée que si la racine d’autorisation se trouve dans l’un des deux buckets système : `public-objects` (contenu que cette Zone a explicitement rendu public, comme les éléments publics de HomeStation) ou `public-cache` (contenu déjà lisible anonymement ailleurs, que cette Zone a tiré et mis en cache) ; sinon, `hint` doit contenir un jeton en lecture seule `bkt_` qui couvre actuellement cette racine. Tout le reste renvoie 404 : on ne peut pas distinguer « non autorisé » de « inexistant ».
- **Uniquement les relations de contenance.** Sous la racine d’autorisation, seuls `FileObject.content`, le i-ème élément d’une `ChunkList` et les enfants d’un `DirObject` sont suivis ; `/` comme `/@/` comptent pour un pas. Le protocole impose la même chose pour les lectures autorisées via une racine d’autorisation : sinon, il suffirait d’écrire l’identifiant d’un objet privé dans un objet public pour le lire au travers de l’objet public. Les valeurs des champs ordinaires (par exemple `/@/name`) ne sont pas renvoyées et donnent 404 ; `resp=raw` n’a d’effet que si la cible finale est un objet, et renvoie alors son JSON, sans en-têtes `cyfs-*`.
- **Lecture seule, sans tenir compte de la connexion.** Seuls GET et HEAD sont acceptés ; l’écriture passe par le protocole de téléversement `/ndm/` interne à la Zone. Les cookies et l’en-tête Bearer ne sont pas lus : une page web ne peut pas lire des objets en profitant de la connexion du visiteur.
- **Cache et limitation de débit.** Les réponses autorisées publiquement portent `Cache-Control: public, max-age=31536000, immutable`, celles autorisées par jeton portent `private` ; l’`ETag` est l’identifiant d’objet. Les réponses autorisées via les buckets publics partagent une même limite de débit sortant, réglée par `ndn_anonymous_bytes_per_sec` dans `services/nfs-server/settings` (32 MiB/s par défaut, 0 signifie sans limite) ; les lectures autorisées uniquement par jeton ne sont pas limitées.

Pour le contexte des jetons et de l’autorisation, voir [Autorisations et confidentialité](permission-and-privacy.md) ; pour NamedStore et les buckets, voir [Noyau : RDB, DFS et NamedStore](kernel-storage.md).

Vous pouvez vérifier ce comportement sur la NodeGateway (`127.0.0.1:3180`) d’une Zone de développement locale. Ci-dessous, `<file_id>` est un `FileObject` public et `<chunk_id>` son `content` :

```bash
# En-têtes seulement (-I) : ils contiennent cyfs-obj-id, cyfs-chunk-size, cyfs-parents-0 ; sans -I, la requête renvoie les octets du fichier
curl -sI "http://127.0.0.1:3180/ndn/<file_id>"
# Vérification manuelle : le SHA-256 du corps est égal à l’ID mix256 sans son préfixe de longueur,
# et le SHA-256 du JSON renvoyé avec resp=raw est égal à la partie hachage de l’ID cyfile
curl -s "http://127.0.0.1:3180/ndn/<file_id>" | sha256sum
curl -s "http://127.0.0.1:3180/ndn/<file_id>?resp=raw" | sha256sum
# Lire le Chunk directement renvoie 404 ; le lire avec le FileObject comme racine d’autorisation renvoie 200
curl -s -o /dev/null -w "%{http_code}\n" "http://127.0.0.1:3180/ndn/<chunk_id>"
curl -s -o /dev/null -w "%{http_code}\n" \
  "http://127.0.0.1:3180/ndn/<chunk_id>?hint=%7B%22path%22%3A%22<file_id>%2F%40%2Fcontent%22%7D"
```

Dans BuckyOS, `cyfs://<base32_obj_id>.<zone>/<inner>` est l’une des façons d’écrire une URL d’objet ; pour la lecture, elle est convertie en `https://<zone>/ndn/<obj_id>/@/<inner>` (`src/kernel/buckyos-api/src/object_url.rs`). Pour construire des liens `/ndn/`, utilisez `buckyos_api::ndn_read_url` en Rust ou `objectUrl.ndnReadUrl` dans le SDK ; les liens avec jeton ne sont assemblés qu’au moment de la requête et ne sont jamais écrits dans un objet stocké de façon persistante, car cela changerait l’identifiant de l’objet.

`/ndn/` est utilisé pour : les pièces jointes des messages inter-Zones (msg-center demande un jeton à la Zone source, puis les tire en vérifiant chunk par chunk), les fichiers des éléments publics de HomeStation, l’admission dans `public-cache` (nfs-server tire depuis la Zone source sans identifiants et ne met en cache qu’après vérification), et workflow, qui passe directement des liens de fichiers à ffmpeg pour lecture. Dans le système, ceux qui tirent du contenu utilisent `CyfsNdnClient` de cyfs-ndn, qui recalcule l’identifiant de chaque objet et hache chaque Chunk pendant son téléchargement, en échouant à la moindre différence. Les nœuds l’utilisent aussi pour télécharger les poids des modèles par identifiant d’objet de répertoire, avec reprise après interruption.

> **Prévu :** Le `/ndn/` de BuckyOS ne lit actuellement que par chemin et ne prend pas en charge la forme `http://<base32_obj_id>.$zone/`, qui place l’identifiant d’objet dans le nom d’hôte. `NdnDirServer` de cyfs-ndn prend en charge cette forme (`obj_id_in_host`).

## Chemins sémantiques et PathObject

Tous les liens ne se prêtent pas à contenir directement un identifiant d’objet. Le contenu vers lequel pointe un lien sémantique (R Link) comme `http://$zone/blog/readme.md` change. CYFS permet au serveur de renvoyer, dans une même réponse, le contenu et une liaison de chemin vérifiable :

```text
cyfs-obj-id: <obj_id>
cyfs-path-obj: <PathObject JWT>
```

Un `PathObject` ne déclare qu’une chose : vers quel identifiant d’objet pointe actuellement un chemin (sans le nom d’hôte), avec la date d’émission `iat` et la date d’expiration `exp` de cette déclaration. Quand le client le reçoit :

1. Il trouve, à partir du nom d’hôte, les clés publiques de confiance de cette Zone, choisit la clé publique d’après le `kid` de l’en-tête JWT, et vérifie la signature.
2. Il vérifie que `iat` et `exp` sont dans un intervalle de temps acceptable et que la liaison n’est pas plus ancienne que celle en cache local, pour qu’une ancienne liaison ne puisse pas se faire passer pour une nouvelle.
3. Il vérifie le corps de la réponse avec `target`, ou poursuit la vérification de `inner_path` le long de `cyfs-parents-N`.

L’objectif du protocole : la fiabilité du chemin vient de la signature de la Zone, celle du contenu vient du hachage, sans dépendre des certificats TLS ni des CA.

### Ce qui est implémenté

cyfs-ndn et cyfs-gateway contiennent du code de signature et de vérification :

- **Signature :** `NdnDirServer` de `ndn-toolkit` traite un répertoire comme une racine sémantique, recherche les nouveaux fichiers, les découpe et les stocke dans NamedStore, génère à côté un enregistrement `<name>.cyobj`, et, si une clé privée Ed25519 est configurée, l’utilise pour signer des JWT `PathObject` (algorithme `EdDSA`). Le type de serveur `cyfs-dir` de cyfs-gateway ajoute en amont une chaîne de traitement, ce qui permet de résoudre les chemins en objets directement par des règles, sans dépendre d’un répertoire sur disque.
- **Vérification :** le vérificateur par défaut de `CyfsNdnClient` considère le nom d’hôte comme le DID de la Zone, obtient le document de Zone vérifié via `name_client::resolve_did`, prend la clé publique d’après `kid` et exige que cette clé soit autorisée pour la portée `zone:publish` ; il vérifie ensuite la signature, la période de validité, et que `iat` n’est pas dans le futur. Pour la résolution des DID et le rôle qu’y joue BNS, voir [Couche protocolaire : l’Internet libre](protocol-open-internet.md). La récupération du document d’un `did:web` passe elle-même par HTTPS ; les CA restent donc pour l’instant dans la chaîne de confiance.
- **Liaison au nom d’hôte :** l’implémentation ajoute à `PathObject` un champ `host`, pour empêcher qu’une liaison signée pour une Zone soit utilisée pour une autre. Le vérificateur par défaut exige qu’il soit présent et égal au nom d’hôte demandé. Le côté signature ne l’écrit que si un nom d’hôte est configuré, et aucun des usages actuels de `cyfs-dir` et de `NdnDirServer` ne le définit : les liaisons qu’ils signent ne passent donc pas actuellement le vérificateur par défaut.

La ZoneGateway de BuckyOS ne déploie pas `cyfs-dir` par défaut ; à l’extérieur, une Zone ne fournit que `/ndn/` par identifiant d’objet. Le `cyfs:///path` qu’on rencontre souvent dans la documentation de BuckyOS est la notation des chemins logiques du DFS de la Zone, servis par nfs-server selon les autorisations des chemins ; ce n’est pas un lien sémantique avec signature `PathObject`.

> **Prévu (partiellement implémenté) :** Le protocole envisage que la clé racine de la Zone serve uniquement à autoriser des DID sub-host, les liaisons de chemin courantes étant signées par la clé propre de chaque DID sub-host, ce qui forme une hiérarchie de clés légère ; l’implémentation actuelle se contente de résoudre le document DID d’après le nom d’hôte pour obtenir la clé publique, sans traitement particulier des DID sub-host. Le protocole exige que le client rejette les liaisons plus anciennes que celle en cache local ; `CyfsNdnClient` ne met actuellement pas les liaisons en cache et ne fait pas cette comparaison. Le protocole prévoit aussi d’obtenir les clés publiques directement par des enregistrements DNS ou un contrat BNS ; dans l’implémentation, les clés publiques sont toujours obtenues par résolution de DID. Pour les algorithmes de signature, le protocole autorise aussi `ES256` ; l’implémentation ne signe qu’en `EdDSA`.

## SameAs : compatibilité avec les hachages de fichiers entiers

De nombreux éditeurs publient directement le `sha256` d’un fichier entier, par exemple pour des images de système d’exploitation. Les utilisateurs veulent le lire avec `http://$zone/ndn/sha256:<hash>`, mais NamedStore stocke les gros fichiers découpés en morceaux de 32 MiB. `SameAs` est une relation d’équivalence côté stockage : le contenu d’un grand Chunk est égal à la concaténation d’une ChunkList. À la lecture de ce grand Chunk, le stockage lit dans l’ordre les Chunks de la ChunkList et les assemble en un flux d’octets continu.

`SameAs` ne change pas la racine de confiance : le client a demandé l’identifiant du grand Chunk et s’en sert pour vérifier tout le flux. L’équivalence n’est considérée comme vérifiée que si le hachage du contenu complet correspond ; une lecture Range ne peut confirmer que « ce segment est intact ».

NamedStore l’implémente déjà : `SameAs` est l’un des états de stockage d’un Chunk, créé par `add_chunk_by_same_as`, déplié automatiquement à la lecture, avec une protection contre les imbrications circulaires. Les données de plus de 32 MiB doivent être stockées de cette façon.

## Vérification partielle des grands conteneurs (prévu)

> **Prévu :** Les enfants d’un petit conteneur se vérifient normalement : on récupère d’abord l’objet parent complet, puis on regarde vers quel identifiant d’objet enfant pointe la clé. Au-delà de 4096 éléments, le JSON complet d’un conteneur ne tient plus dans un en-tête de réponse. Pour ce cas, le protocole prévoit une vérification partielle de `container_id/@/key` : le serveur renvoie dans l’en-tête `cyfs-inner-proof` une preuve de chemin semblable à un arbre de Merkle, et le client peut confirmer que `container[key]` pointe vers un objet donné sans télécharger tout le conteneur. Le document du protocole précise lui-même que cette section est une conception expérimentale, non finalisée ; `ndn-lib` ne définit actuellement que la lecture et l’écriture de cet en-tête, sans génération ni vérification de preuve.

## Livraison inter-Zones : dispatch

Le principe « tirer, jamais pousser » s’applique au contenu lui-même ; il n’interdit pas de livrer des événements sémantiques. Les petits objets comme les messages, commentaires et notifications peuvent être remis à la Zone cible par une opération d’écriture standard :

```text
PUT https://<target_zone>/<sem_path>
Content-Type: application/cyfs-named-object+json    (le corps est du JSON canonique)
Content-Type: application/cyfs-named-object+jwt     (le corps est un JWT dont les claims sont l’objet)
cyfs-obj-id: <obj_id>
```

On utilise `PUT` parce que les objets sont immuables : livrer plusieurs fois le même objet doit donner le même résultat. Le protocole ne fixe que quelques points :

- Le corps doit être un objet nommé ; le destinataire recalcule l’identifiant d’après le préfixe de type de `cyfs-obj-id` et le compare ; du JSON ordinaire sans cet en-tête est calculé comme type `jobj`.
- Le corps ne peut pas contenir directement des données de Chunk. Pour les pièces jointes et les `FileObject` référencés dans l’objet, c’est le destinataire qui décidera ensuite lui-même de les tirer ou non.
- Le chemin ne peut pas comporter d’`inner_path` : « écrire un champ » à l’intérieur d’un objet immuable n’a pas de sens ; pour mettre à jour, il faut livrer un nouvel objet.
- Si aucun gestionnaire n’existe pour le chemin, la réponse est 404. Le protocole recommande d’inclure `cyfs-dispatch-error: no-handler` ; les implémentations existantes (HomeStation, msg-center, le cache côté réception de cyfs-gateway) renvoient `cyfs-dispatch-status: rejected`, avec la raison `no-handler` dans le corps d’état.
- Accepter ou non, où stocker et qui a le droit de livrer : c’est la Zone cible qui en décide ; le protocole ne définit pas de modèle d’autorisations.

Une réponse confirmable porte un en-tête `cyfs-dispatch-status` et un corps d’état JSON, avec trois résultats possibles : `accepted` (la cible l’a reçu dans sa propre transaction ; seul ce résultat vaut livraison réussie), `cached` (conservé par un cache côté réception, et susceptible d’être encore perdu par la suite), `rejected` (refus explicite, avec la raison et l’indication d’un éventuel nouvel essai). L’appelant doit aussi gérer un quatrième cas : l’absence de réponse confirmable. Il peut alors relivrer le même objet de façon idempotente, ou interroger le résultat avec `GET <target>?dispatch-status=<obj_id>`. La cible de livraison s’écrit toujours `https://<zone-host>/<path>`, générée par `normalize_cyfs_dispatch_target` de `ndn-lib`, de sorte que l’expéditeur, la passerelle et le destinataire utilisent la même chaîne.

Utilisation dans BuckyOS :

- Le point de livraison de **HomeStation** est `https://<zone>/home/<user>/inbox` ; il accepte les objets sous forme JWT et prend aussi en charge les requêtes `?dispatch-status=`.
- Le point de livraison de **msg-center** est `/kapi/msg-center/<did>/inbox` ; les messages de groupe suivent la même sémantique des résultats de livraison.
- Les autorisations sont décidées par BuckyOS lui-même : une livraison doit porter un jeton de session émis par le verify-hub de la Zone locale, et les expéditeurs d’autres Zones obtiennent d’abord un jeton par connexion inter-Zones. La signature prouve seulement qui a écrit le contenu, pas qui a envoyé la requête. Voir [Autorisations et confidentialité](permission-and-privacy.md).

> **Prévu (partiellement implémenté) :** Le protocole envisage que la ZoneGateway conserve les livraisons quand l’amont à domicile (l’OOD) est hors ligne, renvoie `cached`, puis les retransmette quand l’amont est de retour. cyfs-gateway implémente déjà ce type de serveur (type `named-inbox-cache`, avec des limites sur la taille par objet, le nombre d’éléments et le volume total, et retransmission avec nouvel essai à délai croissant), mais la configuration de passerelle par défaut de BuckyOS ne l’active pas ; pour l’instant, quand l’amont est indisponible, la livraison échoue directement et c’est l’expéditeur qui réessaie.

## Deux formes de répertoires sémantiques

Quand un chemin sémantique est utilisé comme répertoire, le protocole admet deux niveaux de confiance :

- **Conteneur fortement cohérent :** le chemin est lié à un identifiant d’objet conteneur fixe, qui peut être signé, scellé et tiré de manière vérifiable depuis plusieurs sources, au prix d’une mise à jour de l’identifiant du conteneur à chaque écriture. Convient aux répertoires versionnés et aux archives. `DirObject` associé à `PathObject` correspond à cette forme.
- **Répertoire au mieux :** le chemin n’est pas lié à un objet fixe ; à chaque requête, le serveur agrège la liste courante des enfants et la renvoie, sous forme d’un simple tableau d’identifiants d’objets enfants, 4096 au plus à la fois, paginé avec `before`, `after` et `limit`, `cyfs-list-truncated` indiquant si la liste est tronquée. La liste elle-même n’est pas vérifiable, mais chaque enfant qu’elle contient peut être vérifié isolément. Convient aux boîtes de réception, commentaires et notifications fréquemment écrits.

> **Prévu :** Pour la forme de requête des répertoires au mieux `GET <path>?list=loose` et les en-têtes de réponse `cyfs-list-mode` et `cyfs-list-truncated`, `ndn-lib` ne dispose que de fonctions d’aide à l’analyse et à la construction, qu’aucun serveur ni client n’utilise encore. Les messages de groupe de BuckyOS et les listes de HomeStation sont actuellement paginés par les interfaces de leurs services respectifs.

## Contexte de requête et achat de contenu

Le protocole définit quatre en-têtes de requête pour les requêtes inter-Zones, afin d’exprimer « qui accède, et pourquoi » :

| En-tête de requête | Signification |
| --- | --- |
| `cyfs-original-user` | DID de l’utilisateur à l’origine de la requête. Une simple déclaration, pas une authentification |
| `cyfs-cascades` | La chaîne d’actions derrière la requête (tableau d’`ActionObject`, 6 au maximum), par exemple « consulter la page → cliquer sur Acheter → demander la pièce jointe » |
| `cyfs-proofs` | Des preuves de divers types sous forme JWT, le plus souvent des reçus d’achat |
| `cyfs-access-code` | Un simple code d’accès, en général avec sa propre date d’expiration |

Face au contenu protégé, CYFS adopte la position d’un « accord de bonne foi » : une fois des données sur l’Internet public, il n’existe aucun moyen fiable d’empêcher leur diffusion. Le protocole enregistre des faits vérifiables comme « qui a payé » et « qui a provoqué cette diffusion », point de départ du partage des revenus ; les nœuds honnêtes renvoient les données selon les règles, et ceux qui ne les respectent pas perdent la caution des curateurs et les revenus futurs. Un reçu est d’abord un fait économique (« Alice a acheté ce contenu ») ; il ne signifie pas de lui-même « seule Alice peut le lire » ; les activités qui exigent des contraintes fortes doivent les mettre en œuvre au sein de la Zone avec une authentification plus forte. En vérifiant un reçu, la passerelle contrôle la signature ou l’état sur la chaîne, l’étendue du contenu couvert, la période de validité et une éventuelle révocation, et décide selon les règles métier s’il faut que le payeur soit le demandeur.

Ce qui est implémenté : `ndn-lib` sait analyser et écrire ces quatre en-têtes, et `CyfsNdnClient` peut les définir dans ses requêtes ; `ActionObject` définit des types d’actions comme télécharger, installer, partager et acheter. Quand il fournit des paquets logiciels, le repo-service de BuckyOS enregistre pour chaque téléchargement un `ActionObject` comme preuve de téléchargement, et stocke les preuves d’inclusion.

> **Prévu (partiellement implémenté) :** Les services de BuckyOS ne lisent pas encore ces quatre en-têtes de requête, et la NodeGateway supprime en outre tout `cyfs-original-user` envoyé par le client. repo-service exige un reçu pour le contenu marqué comme payant, mais vérifie seulement que les champs identifiant du reçu, acheteur et signature sont présents et que le nom du contenu correspond au contenu (si le vendeur est omis, on prend le propriétaire du contenu) ; il ne vérifie pas la signature, et n’est relié ni à un contrat de paiement (le mode par défaut envisagé par le protocole est un contrat d’achat de contenu sur USDB) ni à un flux HTTP 402.

## Téléchargement multisource et accélération (prévu)

> **Prévu :** Le découpage standard permet de tirer en parallèle les différents Chunks d’un fichier depuis des sources différentes : l’éditeur d’origine, les diffuseurs (`Reference`), les curateurs, les caches des autres appareils de la Zone. Un ordonnanceur de récupération choisit d’où tirer chaque Chunk selon l’historique, la latence, le taux d’échec et la distance, et change de source quand l’une est lente. Un curateur fait généralement aussi office de Tracker : par les preuves de téléchargement, il sait « qui a obtenu ce contenu récemment » ; des preuves de téléchargement assorties d’incitations rendent les Zones qui ont obtenu le contenu récemment disposées à continuer de fournir de l’accélération. Des équipements réseau comme les routeurs peuvent aussi rediriger de façon transparente les requêtes de récupération vers un nœud de cache plus proche. Dans le document du protocole, les sections Tracker et accélération transparente ne sont encore que des emplacements réservés.

Actuellement, `CyfsNdnClient` tire depuis une seule source, vérifie chunk par chunk, et peut reprendre le téléchargement d’un répertoire après interruption ; rien de ce qui précède n’est encore implémenté.

## Diffusion du contenu et cycle de vie

La seconde moitié du protocole étend l’éditeur unique à tout un écosystème de diffusion ; pour le fonctionnement d’ensemble du réseau de contenu, voir [Couche protocolaire : (Agent) Content Network](protocol-content-network.md). Seule une petite partie, au niveau des objets, est implémentée : le type d’objet des preuves d’inclusion `cyinc` (`InclusionProof`) et les métadonnées de paquet logiciel `pkg` ; repo-service et le processus d’installation des applications stockent et transmettent les preuves d’inclusion.

> **Prévu :** Un nom fort (dans l’écosystème, par défaut un nom BNS) sert de point d’entrée et d’ancre de confiance pour le contenu, avec la chaîne de confiance « nom → Zone → chemin sémantique → objet → ChunkList → Chunk ». Pour chaque contenu diffusé de façon indépendante, un document de diffusion du contenu signé par le propriétaire liste les versions disponibles, les versions obsolètes et les avis de sécurité ; les curateurs examinent le contenu, signent des preuves d’inclusion et fournissent des miroirs ; révoquer une version consiste à publier un nouveau document, de numéro de version supérieur, qui la marque comme obsolète.

## Implémentation

Dépôt cyfs-ndn :

- `src/ndn-lib/src/lib.rs` : constantes des types d’objets
- `src/ndn-lib/src/object.rs` : identifiants d’objet, calcul de l’identifiant des objets nommés, encodage et décodage JWT
- `src/ndn-lib/src/hash.rs`, `src/ndn-lib/src/chunk/` : méthodes de hachage, Chunk ID, ChunkList, `qcid`
- `src/ndn-lib/src/fileobj.rs` : `FileObject`, `PathObject`
- `src/ndn-lib/src/dirobj.rs`, `src/ndn-lib/src/simple_object_map.rs` : `DirObject`, `SimpleObjectMap`
- `src/ndn-lib/src/base_content.rs` : `InclusionProof`
- `src/ndn-lib/src/action_obj.rs`, `src/ndn-lib/src/relation_obj.rs`, `src/ndn-lib/src/msgobj.rs` : objets d’action, de relation, de message et d’accusé de livraison
- `src/ndn-lib/src/cyfs_http.rs` : analyse des URL, en-têtes de requête et de réponse `cyfs-*`, fonctions d’aide pour les formes de répertoire
- `src/ndn-lib/src/ndn_hint.rs` : le paramètre `hint`
- `src/ndn-lib/src/cyfs_dispatch.rs` : normalisation des cibles de dispatch, validation du corps, résultats de livraison
- `src/package-lib/src/meta.rs` : `PackageMeta`
- `src/named_store/src/` : NamedStore et NDM, y compris `SameAs` et la limite de 32 MiB par Chunk
- `src/bucket_store/src/ndn_read.rs`, `src/bucket_store/src/http.rs` : analyse de `/ndn/`, parcours des relations de contenance, Range et réponses
- `src/bucket_store/src/access.rs` : vérification des jetons de lecture de `/ndn/`
- `src/ndn-toolkit/src/cyfs_ndn_dir_server.rs` : `NdnDirServer`, répertoire racine sémantique et signature de `PathObject`
- `src/ndn-toolkit/src/cyfs_ndn_client.rs`, `src/ndn-toolkit/src/cyfs_ndn_dir_pull.rs` : `CyfsNdnClient`, vérificateur de liaison de chemin, reprise des téléchargements de répertoires

Dépôt cyfs-gateway :

- `src/components/cyfs-gateway-lib/src/server/cyfs_dir_server.rs` : le type de serveur `cyfs-dir`
- `src/components/cyfs-gateway-lib/src/server/named_inbox_cache_server.rs`, `src/components/cyfs-gateway-lib/src/server/dispatch.rs` : le cache côté réception `named-inbox-cache`
- `src/components/cyfs-gateway-app-lib/src/server_registry.rs` : enregistrement des deux types de serveurs

Dépôt buckyos-base :

- `src/name-lib/src/key_scope.rs` : portées de clés comme `zone:publish`
- `src/name-client/src/lib.rs` : `resolve_did`, point d’entrée par lequel le vérificateur de liaison de chemin obtient les clés publiques

Dépôt BuckyOS :

- `src/rootfs/etc/boot_gateway.yaml` : routes de `/ndn/*`, `/ndm/*`, `/home/*`
- `src/frame/nfs_server/src/ndn/` : ordre de décision de `/ndn/`, admission dans les buckets publics, limitation du débit anonyme, récupération depuis l’origine `ambient`
- `src/frame/nfs_server/src/config.rs`, `src/kernel/buckyos-api/src/nfs_server_client.rs` : réglages comme `ndn_anonymous_bytes_per_sec`
- `src/kernel/buckyos-api/src/nfs_share.rs` : les deux buckets système `public-objects` et `public-cache`
- `src/kernel/buckyos-api/src/object_url.rs` : analyse des URL d’objet `cyfs://` et `ndn_read_url`
- `src/frame/homestation/src/ingress.rs`, `src/frame/homestation/src/delivery.rs`, `src/frame/homestation/src/http.rs` : point de livraison et envoi de HomeStation
- `src/frame/homestation/src/publish.rs` : mise à disposition des fichiers des éléments publics via `/ndn/`
- `src/frame/msg_center/src/cyfs_dispatch.rs`, `src/frame/msg_center/src/group_http.rs` : point de livraison et résultats de livraison de msg-center
- `src/frame/msg_center/src/remote_attachment.rs` : récupération des pièces jointes inter-Zones via `/ndn/`
- `src/frame/repo_service/src/service.rs` : preuves de téléchargement, preuves d’inclusion, vérification des reçus pour le contenu payant
- `src/frame/control_panel/src/ndn_download.rs`, `src/frame/control_panel/src/model_apps.rs` : récupération des paquets logiciels et des poids de modèles avec `CyfsNdnClient`
- `src/kernel/workflow/src/io.rs` : transmission des liens `/ndn/` aux outils externes pour lecture

Dépôt buckyos-websdk :

- `src/ndn_types.ts` : identifiants d’objet et objets standard en TypeScript
- `src/object_url.ts`, `src/ndn.ts` : `ndnReadUrl` et le module `ndn`

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Conception des buckets](<../../design/arch/应用对象桶 Bucket 设计.md>) : le §4.6 traite des règles de décision de `/ndn/`, des buckets publics et des jetons
- [key url](<../../design/key url.md>) : conventions d’URL pour `cyfs://`, `/ndn/`, les cibles de livraison, etc.
