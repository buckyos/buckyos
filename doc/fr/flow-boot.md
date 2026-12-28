<!-- source: doc/zh_CN/flow-boot.md blob: 62e39a76d72b828760b7171ba2f8ea660f737567 -->
# Flux du noyau : amorçage

Quand un système d’exploitation sur une seule machine démarre, tout ce dont il a besoin se trouve sur son disque local. Un système composé de plusieurs appareils est différent : au démarrage, un nœud ne connaît que lui-même. Pour rejoindre une Zone, il doit aussi savoir à qui appartient cette Zone, quels nœuds centraux elle compte et où ils se trouvent en ce moment, et pouvoir confirmer que ces informations n’ont pas été falsifiées. Cet article décrit tout le parcours d’un nœud BuckyOS, de la mise sous tension à la connexion à sa Zone : ce que l’activation met en place, où chaque amorçage obtient les informations qui lui manquent et comment il les vérifie, comment les nœuds centraux se trouvent entre eux, et comment les nœuds ordinaires rejoignent la Zone. Il s’adresse aux contributeurs et aux développeurs tiers qui veulent comprendre le noyau de BuckyOS ; après l’avoir lu, vous devriez pouvoir dire de quel fichier et de quel service externe dépend chaque étape de l’amorçage d’un nœud, et à quel endroit l’amorçage bloque quand quelque chose ne va pas.

## Pourquoi l’amorçage a besoin d’informations externes

Commençons par quelques termes. Une Zone est un ensemble d’appareils appartenant à un utilisateur ; c’est le périmètre de base que BuckyOS gère et ordonnance. Les appareils d’une Zone sont appelés nœuds ; ceux qui hébergent les services centraux, comme system-config (la source de vérité clé-valeur de la Zone) et l’ordonnanceur, sont appelés OOD (Owner Online Device). Aujourd’hui, une Zone compte 1 OOD ; une Zone à haute disponibilité composée de 2n+1 OOD est prévue (voir « Comment les OOD se trouvent entre eux » plus loin). Le SN (Super Node) est un nœud d’assistance sur Internet qui fournit aux Zones la résolution de noms, les défis de certificat et le relais. Un DID est un identifiant décentralisé ; le document obtenu en résolvant un DID s’appelle un document DID, et il contient des clés publiques et les informations nécessaires à l’amorçage.

BuckyOS fonctionne surtout sur des réseaux domestiques et de petites équipes. La conception de l’amorçage repose sur ces hypothèses :

- les appareils sont en général derrière un NAT, leur IP change, et ils n’ont pas forcément de point d’entrée public ;
- le DNS peut être empoisonné, donc toute information obtenue sur le réseau doit pouvoir être vérifiée de façon indépendante ;
- les appareils n’ont en général ni clavier ni écran, et l’utilisateur ne peut les gérer qu’à distance. Si une seule mauvaise configuration rend le système définitivement injoignable, l’utilisateur devra peut-être rapporter l’appareil chez lui pour le réinstaller.

D’où la répartition des rôles dans l’amorçage : **l’activation établit la confiance, l’amorçage rétablit la confiance, l’exécution fait évoluer l’état.** Lors de l’activation, le propriétaire (celui à qui appartient la Zone) intègre l’appareil à sa Zone, et la racine de confiance (la clé publique du propriétaire) est alors écrite sur l’appareil ; ensuite, chaque amorçage n’utilise que cette racine de confiance locale pour vérifier les informations obtenues sur le réseau, et ne remplace jamais la racine de confiance pendant l’amorçage ; les changements de topologie de la Zone se font soit pendant l’exécution, soit sont acceptés au prochain amorçage, à condition que la transition puisse se faire en douceur.

## Ce que sait un nœud au démarrage

Le tableau ci-dessous liste les informations nécessaires à l’amorçage, leur source et la façon de confirmer qu’elles sont fiables. Les chemins `etc/`, `security/` et `local/` sont relatifs au répertoire d’exécution `$BUCKYOS_ROOT` (par défaut `/opt/buckyos/`).

| Information nécessaire | Source | Comment elle est confirmée |
| --- | --- | --- |
| À quelle Zone j’appartiens, qui est le propriétaire, la clé publique du propriétaire | `etc/node_identity.json` (écrit lors de l’activation) | C’est la racine de confiance elle-même, confirmée par le propriétaire lors de l’activation |
| La clé privée et le document de cet appareil | `security/<nom d'hôte de l'appareil>/`, `local/identity/<nom d'hôte de l'appareil>/` | Le document d’appareil est signé par le propriétaire |
| Document de Zone : liste des OOD, SN, nœuds d’entrée | Le dernier état accepté (Last Known Good State), la résolution `resolve_did`, les enregistrements DNS TXT | Seuls les JWT signés par le propriétaire sont acceptés, vérifiés avec la clé publique du propriétaire stockée localement |
| Quel SN utiliser pour le relais | `etc/sn_zone_info.json` ; à défaut, `sn` dans le document de Zone | Provient de la réponse du compte SN lors de l’activation ; le SN ne fait que transmettre du trafic chiffré |
| Les adresses actuelles des autres OOD | Découverte UDP sur le réseau local, `finder_cache.json`, DNS, SN | Les réponses de découverte portent un document d’appareil signé par le propriétaire |
| Tout le reste : utilisateurs, services, autorisations | system-config | Fourni par system-config après l’amorçage |

Le « nom d’hôte de l’appareil » est la forme nom d’hôte du DID de l’appareil, par exemple `ood1.test.buckyos.io`. Ce tableau sert aussi de carte pour diagnostiquer l’amorçage : si les deux premières lignes manquent, le nœud passe en mode activation ; si la troisième ne peut pas être obtenue, le premier amorçage échoue ; si la quatrième et la cinquième ne peuvent pas être obtenues, les nœuds ne peuvent pas se connecter entre eux, mais une Zone à un seul OOD peut quand même démarrer localement.

## Activation : établir la confiance pour la première fois

### Le service d’activation

Un nœud fraîchement installé est lancé par le service système sous la forme `node_daemon --enable_active` (sous Linux, l’unité systemd `buckyos.service`). node-daemon est le processus qui, sur chaque nœud, amène le nœud vers son état cible. Au démarrage, il lit d’abord `etc/node_identity.json` ; si le fichier est illisible ou mal formé, c’est que l’appareil n’a pas encore été activé, et il lance alors le service d’activation sur le port 3182 :

- `POST /kapi/active` : l’interface kRPC utilisée pour l’activation ;
- `GET /device` : renvoie des informations sommaires sur l’appareil (nom d’hôte, architecture, système d’exploitation, CPU, mémoire, disques et état d’activation), pour montrer de quel appareil il s’agit avant l’activation ;
- `/` : la page d’activation (code source dans `src/kernel/node_active/`). Ses fichiers statiques sont installés dans `bin/node-active/`, et `active_config.json`, dans le même répertoire, configure le SN utilisé (`sn_base_host`, `http_schema`, et en option `acme_issuer`).

> **Prévu :** La détection automatique, par diffusion UDP sur le réseau local, des appareils en attente d’activation, et la protection de l’interface `/device` par la clé imprimée sur l’étiquette de l’appareil, ne sont pas encore implémentées. Aujourd’hui, il faut ouvrir `http://<IP de l'appareil>:3182/` avec l’adresse IP de l’appareil.

Pour savoir comment ouvrir la page d’activation et quoi remplir à chaque étape, voir la section « Activation » du [Guide de déploiement en entreprise](../../sdk/fr/enterprise/deploy.md). On ne traite ici que de l’effet des choix faits sur la page d’activation sur l’amorçage.

### Mode d’accès et domaine

La première étape de la page d’activation est le choix du mode d’accès. Il détermine comment le trafic extérieur entre dans la Zone, et correspond à `net_id` dans le document d’appareil :

| `net_id` | Option sur la page d’activation | Joignabilité du nœud d’entrée | Trafic relayé par le SN |
| --- | --- | --- | --- |
| `nat` | Relais SN | Aucun point d’entrée public | Tout |
| `portmap` | Connexion directe, seul le port RTCP redirigé | Le port rtcp (2980 par défaut) peut être redirigé, pas le 443 | HTTP(S) ; rtcp en direct |
| `wan_dyn` | Connexion directe, redirection complète des ports | 443 et 2980 joignables depuis Internet, l’IP change | Aucun en temps normal ; un tunnel de secours vers le SN est maintenu |
| `wan` | IP publique fixe | 443 et 2980 joignables depuis Internet, IP fixe | Aucun, et pas de connexion au SN |

rtcp est le protocole de tunnel chiffré que BuckyOS authentifie avec les DID des appareils ; voir [rtcp : TLS fondé sur les DID](rtcp.md).

Il existe deux types de domaine :

- Le domaine par défaut `<nom d'utilisateur>.web3.<domaine du SN>`. Le DID de la Zone est le DID du propriétaire sur BNS (le système de noms décentralisé de BuckyOS), de la forme `did:bns:<nom d'utilisateur>`. Les adresses comme les enregistrements d’amorçage sont fournis par le SN, et le certificat est émis automatiquement par le nœud au moyen d’un défi DNS-01 passant par le SN.
- Un domaine personnel ; le DID de la Zone est alors `did:web:<domaine>`. Le DNS peut être géré par le SN, géré à la main, ou confié au nœud, qui écrit lui-même les enregistrements avec un jeton de votre fournisseur DNS ; le certificat peut être émis automatiquement ou envoyé par vous. Les trois méthodes exigent un enregistrement TXT `_pkx.<domaine>` qui prouve que le domaine appartient à ce propriétaire. Avant l’activation, le nœud vérifie les enregistrements directement auprès du DNS faisant autorité, et l’activation n’est autorisée que si toutes les vérifications passent ; elles sont refaites au moment de la validation. Pour obtenir un jeton chez chaque fournisseur, voir [Configuration des fournisseurs DNS](../../sdk/fr/enterprise/dns-providers/README.md) ; pour les exigences sur les certificats envoyés, voir [Certificats personnels](../../sdk/fr/enterprise/custom-cert.md).

Les informations d’hébergement d’un domaine personnel s’appellent `DomainHosting`. Elles sont écrites dans la configuration d’amorçage lors de l’activation, puis, après le premier amorçage, stockées dans system-config sous `system/domain_hosting`. Le domaine par défaut n’a pas cette entrée.

### Validation de l’activation

L’échange entre la page d’activation et le service d’activation se déroule ainsi :

1. `prepare_active_documents` : à partir du document du propriétaire, du nom et du mode d’accès, le serveur génère le document d’amorçage de la Zone, le document d’appareil et le mini-document d’appareil. Une Zone créée par la page d’activation n’a qu’un seul OOD, toujours nommé `ood1`.
2. Le propriétaire signe ces documents avec sa clé privée (dans un portefeuille, ou avec la phrase de récupération via `sign_web_active_documents`), puis `assemble_zone_document` assemble le document de Zone signé.
3. `commit_active` : le serveur vérifie de nouveau tous les documents ; pour un domaine personnel, il revérifie le DNS ; via le SN, il publie sur BNS le document de Zone et le document d’appareil (ainsi que le document du propriétaire s’il doit être mis à jour), puis attend de pouvoir relire le même contenu sur BNS ; il déclare l’appareil en ligne auprès du SN et récupère les informations de Zone attribuées par le SN, comme le relais ; quand le domaine est géré par le SN et que le certificat est émis automatiquement, il vérifie que le défi de certificat du SN fonctionne. Ce n’est qu’une fois tout cela réussi qu’il écrit les fichiers locaux.
4. Environ 2 secondes après l’écriture des fichiers, node-daemon s’arrête et le service système le relance. Cette fois, il peut lire `node_identity.json` et passe à l’amorçage normal. Après la validation, la page d’activation attend 2 minutes, puis vérifie toutes les 5 secondes si la Zone est accessible, jusqu’à la 5e minute au plus.

Fichiers écrits par l’activation :

| Fichier | Contenu |
| --- | --- |
| `security/<nom d'hôte de l'appareil>/authentication.private.pem` | La clé privée Ed25519 de l’appareil |
| `local/identity/<nom d'hôte de l'appareil>/did.json`, `device_doc.jwt`, `device_mini_doc.jwt` | Le document d’appareil (en JSON et en JWT signé par le propriétaire) et le mini-document |
| `security/start_config.json` | Configuration d’amorçage : document du propriétaire, JWT de chaque document, hachage du mot de passe administrateur, paramètres invité, fonctions activées, et `domain_hosting` pour un domaine personnel. Sert à générer le contenu de system-config au premier amorçage |
| `etc/zone_document.jwt` | Le document de Zone signé par le propriétaire |
| `etc/<nom d'hôte de la Zone>.zone_lkgs.json` | Le document de Zone signé lors de l’activation, conservé comme Last Known Good State (voir plus loin) |
| `etc/sn_zone_info.json` | Les informations de Zone renvoyées par le SN ; `relay_sn` y désigne le SN qui assure réellement le relais |
| `etc/node_gateway_params.json` | Paramètres de la passerelle locale : DID de l’appareil et port rtcp |
| `etc/host_account.json` | Le compte local que le propriétaire a désigné pour les Agents (seulement si un compte a été désigné) |
| `etc/node_identity.json` | DID de la Zone, DID du propriétaire, clé publique du propriétaire, nom de l’appareil, DID de l’appareil |

Avec un domaine personnel, le jeton du fournisseur DNS est stocké dans `security/dns_credentials/`, et un certificat envoyé est stocké dans des répertoires portant le nom du domaine sous `local/identity/` et `security/`. node-daemon détermine si l’appareil est activé selon que `node_identity.json` existe ou non ; c’est donc le dernier fichier d’identité écrit.

On peut aussi activer sans SN, à condition d’avoir une IP publique fixe et un domaine personnel : exécutez `buckyos provision activate` sur l’appareil (pour ses paramètres, voir `buckyos provision activate --help`). La commande génère localement les clés et les documents du propriétaire et de l’appareil, écrit les mêmes fichiers d’identité, et écrit le document de Zone sous `etc/<domaine>.zone.json`. Les enregistrements DNS et les certificats sont alors à gérer vous-même ; voir « Activation hors ligne sans SN » dans le [Guide de déploiement en entreprise](../../sdk/fr/enterprise/deploy.md). `buckyos provision status --root <répertoire d'exécution>` indique, selon la disposition propre à cette commande, si les fichiers d’activation sont complets.

## Amorçage : rétablir la confiance

### Séquence d’amorçage

Après l’activation, node-daemon procède dans l’ordre suivant à chaque amorçage (`async_main` dans `src/kernel/node_daemon/src/node_daemon.rs`) :

```mermaid
sequenceDiagram
    participant ND as node-daemon
    participant Net as BNS / DNS / SN
    participant GW as cyfs-gateway
    participant SC as system-config
    participant SCH as scheduler --boot
    ND->>ND: Lire node_identity.json, définir la clé publique du propriétaire comme racine de confiance locale
    ND->>ND: Lire le document et la clé privée de cet appareil
    ND->>Net: Résoudre et vérifier le document de Zone (ou utiliser directement la dernière version acceptée)
    ND->>ND: Déterminer le rôle de ce nœud d’après le document de Zone
    ND->>GW: Écrire la configuration de passerelle d’amorçage, lancer cyfs-gateway
    alt Ce nœud est un OOD
        ND->>SC: Lancer system-config (3200), enregistrer cet appareil
        ND->>SC: Lire boot/config
        opt Absent, et ce nœud est le premier OOD
            ND->>SCH: Exécuter scheduler --boot
            SCH->>SC: Écrire la configuration initiale, rafraîchir les clés de confiance
        end
    else Nœud ordinaire ou ZoneGateway autonome
        ND->>GW: Se connecter au system-config de l’OOD, via le port local 3180
    end
    ND->>ND: Entrer dans la boucle principale, faire converger l’état local selon system-config
```

Étape par étape :

1. Lire `etc/node_identity.json`. S’il est illisible : avec `--enable_active`, passer en mode activation ; sinon, signaler une erreur et quitter.
2. Construire à partir de la clé publique du propriétaire un document de propriétaire minimal, et le verrouiller dans le résolveur de noms de ce processus. Désormais, le document du propriétaire est toujours résolu localement, jamais en ligne.
3. Lire le document d’appareil et la clé privée de l’appareil local, et écrire `etc/node_gateway_params.json`.
4. Obtenir et accepter le document de Zone (section suivante).
5. Déterminer le rôle de ce nœud d’après la liste des OOD du document de Zone : OOD, ZoneGateway (point d’entrée externe qui n’est pas un OOD) ou nœud ordinaire.
6. Dans une Zone à plusieurs OOD, les OOD lancent le service de découverte sur le réseau local ; au besoin, le nœud cherche les autres OOD sur le réseau local (voir « Comment les OOD se trouvent entre eux »).
7. Générer la configuration de passerelle d’amorçage et lancer cyfs-gateway (le processus de passerelle du nœud ; voir [Noyau : cyfs-gateway](kernel-gateway.md)). Ainsi, avant même que l’ordonnanceur ait produit la configuration définitive, `127.0.0.1:3180/kapi/system_config` peut déjà être acheminé localement vers l’OOD.
8. Définir les variables d’environnement `BUCKYOS_ZONE_DOC` (le document de Zone en JSON) et `BUCKYOS_THIS_DEVICE` (le document de l’appareil local en JSON), et émettre avec la clé privée de l’appareil le jeton utilisé pendant l’amorçage.
9. Un OOD lance son system-config local et attend qu’il soit prêt (60 secondes au plus), puis lit `boot/config` ; un nœud ordinaire se connecte au system-config de l’OOD via la passerelle locale, et réessaie toutes les 5 secondes en cas d’échec.
10. Arrêter le service de découverte sur le réseau local, enregistrer `http://127.0.0.1:3180` local comme voie rapide pour la résolution de noms de cette Zone, et entrer dans la boucle principale.

### Obtenir le document de Zone

Le document de Zone décrit la topologie de la Zone : quels OOD elle compte, quel rôle joue chacun, quel SN elle utilise, et quel nœud sert de point d’entrée externe. On ne peut pas le traiter comme une résolution de DID ordinaire : quand on résout le document DID de quelqu’un d’autre, son système tourne déjà ; on résout au contraire son propre document de Zone pour faire démarrer son propre système, à un moment où le service de résolution de la Zone n’existe souvent pas encore. Cette étape comporte donc deux couches : la couche de résolution trouve et vérifie les documents candidats, et la machine à états d’amorçage décide s’il faut les accepter (`boot_resolve_zone_document` dans `src/kernel/node_daemon/src/zone_boot_resolve.rs`).

Les sources suivantes sont examinées dans l’ordre :

1. Le fichier de surcharge de débogage `etc/<nom d'hôte de la Zone>.zone.json`. S’il existe, il est utilisé tel quel, sans découverte réseau, et ne participe pas à l’évolution d’état décrite ensuite. `buckyos provision activate` et la configuration de l’environnement de développement l’utilisent tous les deux.
2. Le Last Known Good State (LKGS en abrégé), c’est-à-dire `etc/<nom d'hôte de la Zone>.zone_lkgs.json`, qui conserve le dernier document de Zone accepté. Sans lui, c’est un premier amorçage (First Boot) ; avec lui, un redémarrage normal (Warm Restart). Les nœuds activés par la page d’activation écrivent le LKGS dès l’activation ; leur toute première mise sous tension est donc traitée comme un redémarrage normal.
3. La découverte réseau, qui retient le premier résultat obtenu, dans l’ordre, chaque étape durant au plus 10 secondes :
   - le pipeline de résolution `resolve_did` : `did:bns` interroge BNS, `did:web` interroge `https://<domaine>/.well-known/`, plus le cache DID local ;
   - l’interrogation directe des enregistrements d’amorçage dans les DNS TXT, vérifiés avec la clé publique du propriétaire locale puis convertis en document de Zone. Cette étape ne dépend pas du service HTTPS de la Zone elle-même.

Le LKGS est écrit dès l’activation parce qu’au premier amorçage la Zone n’est pas encore en marche, et une requête HTTPS vers son propre domaine peut rester bloquée jusqu’à l’expiration du délai (par exemple quand le routeur ne permet pas d’accéder à sa propre IP publique depuis l’intérieur), alors que le document que l’activation vient de signer, et dont elle a confirmé la relecture sur BNS, n’a pas besoin d’être découvert une nouvelle fois.

Quelle que soit leur provenance, les candidats issus du réseau doivent passer les mêmes vérifications : ce doit être un JWT vérifiable avec la clé publique du propriétaire inscrite dans `node_identity.json` (un JSON non signé est toujours rejeté) ; son `id` doit être le DID de cette Zone ; le propriétaire doit correspondre ; et la clé déclarée par le document doit être exactement la clé publique du propriétaire stockée localement. Les fichiers locaux (fichier de surcharge de débogage, LKGS) bénéficient du même niveau de confiance que `node_identity.json` et peuvent être en JSON, mais ils doivent aussi passer les deux dernières vérifications, pour qu’un nœud réactivé dans une autre Zone ne lise pas un ancien état. L’ancre de confiance de l’amorçage est la clé publique du propriétaire établie à l’activation, et non un certificat HTTPS.

### Règles d’acceptation

Une fois le document candidat obtenu, la machine à états le traite selon le type d’amorçage :

| Cas | Premier amorçage | Redémarrage normal |
| --- | --- | --- |
| Échec de la résolution, signature incorrecte, DID non concordant | L’amorçage échoue | Ignoré ; l’amorçage continue avec le LKGS |
| Identique au LKGS | — | Utilisé |
| Date d’émission (`iat`) plus ancienne que celle du LKGS | — | Traité comme un retour en arrière, ignoré |
| Même `iat` mais contenu différent | — | Traité comme un conflit de version, ignoré |
| Aucun OOD dans le nouveau document | — | Ignoré |
| Passage d’un OOD à plusieurs, ou l’inverse | — | Ignoré : le basculement entre mode mono-machine et cluster à consensus ne peut pas se faire automatiquement à l’amorçage |
| Le rôle de ce nœud a changé (entre OOD, ZoneGateway et nœud ordinaire) | — | Ignoré : le système risquerait de perdre son point d’entrée de gestion |
| Autres changements (par exemple 3 OOD qui deviennent 5) | — | Accepté, écrit dans le LKGS |
| Résolution réussie au premier amorçage | Accepté, écrit dans le LKGS | — |

Quand un candidat est ignoré, le journal indique l’`iat` du candidat et celui du LKGS, ainsi que la raison. Le principe : l’état de la dernière exécution réussie est plus fiable que tout état nouvellement obtenu, et un nouveau document n’est accepté que si l’on peut y passer en douceur depuis l’état actuel. Le but n’est pas d’être prudent, mais de garantir qu’un système distant reste gérable après n’importe quelle mise à jour de configuration.

Quand ce nœud est le seul OOD de la Zone, l’amorçage ne dépend d’aucun autre appareil, et attendre la résolution réseau ne ferait que ralentir l’amorçage quand le réseau est coupé. Un tel nœud démarre directement sur le LKGS et fait la résolution en arrière-plan : une fois juste après l’amorçage, puis toutes les heures, avec un délai croissant de 30 secondes à 10 minutes en cas d’échec. La résolution en arrière-plan contourne le résolveur de Zone local et le cache de résolution (qui contiennent le document chargé à l’amorçage) ; un résultat accepté est écrit dans le LKGS et ne prend effet qu’au prochain amorçage, avec un avertissement dans le journal qui indique les changements d’`iat`, de liste des OOD et de SN. Les nœuds ayant un autre rôle et ceux des Zones à plusieurs OOD ont besoin de la liste actuelle des OOD pour entrer dans la Zone ; ils résolvent donc toujours avant de démarrer.

La clé publique du propriétaire est la racine de confiance de toute la Zone ; les autorisations internes et la vérification des signatures en dépendent. Si le document du propriétaire était résolu en ligne à l’amorçage, il suffirait qu’il soit modifié par erreur ou remplacé pour que tout le système devienne ingérable ; c’est pourquoi, pendant l’amorçage, seule la clé publique du propriétaire inscrite dans `node_identity.json` est utilisée.

> **Prévu :** Changer la clé du propriétaire nécessite une procédure de maintenance contrôlée : arrêter la Zone, passer en mode maintenance, remplacer les informations du propriétaire dans le `node_identity.json` de chaque nœud, vérifier, puis redémarrer. Aucune commande de ce type n’est fournie pour l’instant.

### Enregistrements d’amorçage dans le DNS

La longueur des enregistrements DNS TXT est limitée ; les informations d’amorçage d’une Zone dans le DNS sont donc réparties en trois enregistrements :

- `BOOT=` : le document d’amorçage de la Zone (un JWT signé par le propriétaire), qui contient la liste des OOD, le SN et la période de validité ;
- `PKX=` : la composante x de la clé publique du propriétaire, avec laquelle les résolveurs vérifient `BOOT` par eux-mêmes ;
- `DEV=` : le mini-document d’appareil du nœud d’entrée (un JWT signé par le propriétaire), avec les champs nécessaires à l’amorçage comme le port rtcp.

Le SN fournit ces trois enregistrements à partir des documents présents sur BNS ; l’utilisateur n’a pas à les écrire. Les domaines personnels gérés à la main ou par une API DNS n’ont pas ces trois enregistrements, et leur premier amorçage repose sur le LKGS écrit lors de l’activation. Attention : ils sont distincts de `_pkx.<domaine>`, qui prouve la propriété du domaine.

La liste des OOD du document d’amorçage de la Zone utilise une chaîne de description compacte, de grammaire `[#|$]<nom>[:<IP>][@<net_id>]` :

| Préfixe | Signification |
| --- | --- |
| Aucun | À la fois OOD et utilisable comme point d’entrée externe |
| `#` | Uniquement point d’entrée externe (ZoneGateway), pas un OOD |
| `$` | Uniquement OOD, ne sert pas de point d’entrée externe |

Une entrée avec une IP mais sans `net_id` est considérée comme `wan`. Par exemple, `["$ood1", "#gate1:203.0.113.7"]` signifie que `ood1`, sur le réseau interne, n’assure que le rôle d’OOD, et que `gate1`, sur Internet, ne sert que de point d’entrée : un serveur cloud bon marché peut servir de ZoneGateway, ce qui évite de dépendre du relais du SN. La première entrée de la liste qui peut servir de point d’entrée est la ZoneGateway par défaut.

## Premier amorçage : générer `boot/config`

Après avoir lancé system-config (port 3200), un OOD y enregistre d’abord le document et les informations de l’appareil local, puis lit `boot/config`. Si cette clé n’existe pas, la Zone n’a jamais été initialisée, et le flux BOOT_INIT commence :

1. Seul le premier OOD de la liste des OOD effectue l’initialisation ; les autres OOD vérifient toutes les 5 secondes et attendent qu’elle soit terminée. Avec plusieurs OOD, le premier OOD attend aussi que tous les OOD aient enregistré les informations de leur appareil.
2. node-daemon exécute `scheduler --boot` (`src/kernel/scheduler/src/main.rs`). L’ordonnanceur lit le document de Zone depuis `BUCKYOS_ZONE_DOC` ; si `boot/config` existe déjà, il refuse de s’exécuter, pour ne pas écraser une Zone déjà initialisée.
3. L’ordonnanceur produit le modèle d’initialisation à partir de `security/start_config.json` (`security/scheduler/boot.template.toml` en priorité, sinon `etc/scheduler/boot.template.toml`), y ajoute la configuration de la Zone, les clés de verify-hub, les définitions des services centraux, les utilisateurs par défaut et la configuration de nœud des OOD, puis écrit le tout dans system-config, entrée par entrée. Les écritures se font en mode « création » : toute clé qui existe déjà fait échouer l’initialisation. Parmi elles, `boot/config` contient `ZoneConfig` : un document de Zone public plus des champs internes comme la clé publique de verify-hub.
4. L’ordonnanceur exécute un cycle d’ordonnancement, puis demande à system-config de rafraîchir ses clés de confiance : la clé publique du propriétaire et celle de verify-hub sont ajoutées à la liste de confiance. verify-hub est le service qui gère la connexion unifiée et émet les jetons de session ; dès lors, les services accèdent à system-config avec les jetons qu’il émet.

En cas d’échec de l’initialisation, node-daemon attend 5 secondes et réessaie. Une fois l’initialisation réussie, node-daemon lit `boot/config`, définit la variable d’environnement `BUCKYOS_ZONE_CONFIG` et passe en fonctionnement normal.

Avant que verify-hub ne tourne, personne ne peut obtenir de jeton de session ; system-config est donc en mode d’amorçage tant que `boot/config` n’existe pas : il n’accepte que les assertions d’amorçage signées par le node-daemon local avec la clé privée de l’appareil, et n’autorise que les opérations nécessaires à l’initialisation ; une fois les clés de confiance rafraîchies, ce mode est fermé définitivement. Pour les détails, voir « Mode d’amorçage » dans [Noyau : system-config](kernel-system-config.md).

On voit donc que `boot/config` n’est pas seulement une information sur la Zone : c’est aussi la source de la liste de confiance de system-config. Quand il manque ou qu’il est endommagé, les conséquences prennent souvent la forme de nombreuses erreurs d’autorisation sans lien apparent.

## Comment les OOD se trouvent entre eux

Dans une Zone à plusieurs OOD, un OOD doit, à l’amorçage, établir des tunnels rtcp avec les autres OOD. La difficulté : il connaît leur nom, mais pas leur IP actuelle. Les adresses proviennent de :

- La découverte sur le réseau local : avec plusieurs OOD, les OOD font tourner un service de découverte sur le port UDP 2980 (même numéro que le port TCP 2980 de rtcp, mais autre protocole). Celui qui cherche diffuse une requête toutes les 2 secondes sur l’adresse de diffusion IPv4 de chaque interface réseau, et attend 3 secondes au plus. Requêtes et réponses portent une identité signée ; la réponse contient le document d’appareil de l’autre OOD, signé par le propriétaire, que le chercheur vérifie avec la clé publique du propriétaire en confirmant qu’il appartient au même propriétaire. Les résultats sont écrits dans le fichier local `local/node_daemon/finder_cache.json`, valable 7 jours ; si la diffusion échoue, le cache est utilisé. Un OOD arrête le service de découverte une fois son amorçage terminé.
- L’IP portée par la chaîne de description d’OOD dans le document de Zone, et l’IP signée par le propriétaire dans le document d’appareil.
- Les résultats des requêtes DNS et SN.
- Après l’amorçage, les informations d’appareil que chaque nœud déclare dans system-config (`devices/<nom du nœud>/info`).

À partir de ces sources, node-daemon génère pour le nœud local la table de routage d’amorçage `etc/node_gateway_info.json` : pour chaque autre OOD, un candidat direct `rtcp://<nom de l'OOD>.<nom d'hôte de la Zone>/` ; quand la Zone a un SN et que ni le nœud local ni la cible ne sont `wan`, un candidat de secours relayé par le SN est ajouté. Dans le candidat relayé, le tunnel rtcp est toujours établi de bout en bout avec l’identité de l’appareil cible, et le SN ne fait que transporter les données chiffrées. La sélection de service pour system-config pointe vers le port 3200 de tous les OOD. Les cibles de tunnel à maintenir en permanence sont écrites dans `etc/node_gateway.json` : les autres OOD, les nœuds d’entrée qui ne sont pas des OOD, et le relais SN quand le nœud local n’est pas `wan`.

La passerelle ne choisit que parmi les candidats fournis par cette table de routage, et n’invente jamais elle-même un chemin de relais ; pour le format des candidats et les règles de sélection, voir « Sélection de service » dans [Noyau : cyfs-gateway](kernel-gateway.md). Après l’amorçage, l’ordonnanceur régénère la table de routage de chaque nœud à partir des observations réseau que déclarent les nœuds, et elle remplace la version d’amorçage.

> **Prévu (partiellement implémenté) :** Les Zones à 2n+1 OOD ne peuvent pas encore fonctionner complètement. Ce qui est implémenté : la détection des rôles, la découverte sur le réseau local, les tunnels permanents et les candidats relayés entre OOD, et l’initialisation unique par le premier OOD. Ce qui ne l’est pas : system-config est pour l’instant un stockage mono-machine, sans réplication des données entre OOD, et chaque OOD lit et écrit son propre system-config local ; il n’existe pas non plus de contrainte du type « ne lancer system-config qu’après avoir établi des tunnels avec au moins n autres OOD ».

## Le rôle du SN dans l’amorçage

Pendant l’amorçage, le SN fait trois choses :

- Répondre pour les enregistrements d’amorçage : pour le domaine par défaut et les domaines gérés par le SN, le SN fournit les enregistrements `BOOT`, `PKX` et `DEV` et les enregistrements d’adresse à partir des documents présents sur BNS.
- Relayer : quand le nœud local n’est pas `wan`, cyfs-gateway maintient un tunnel rtcp avec le SN, par lequel arrivent les requêtes venues de l’extérieur de la Zone. La cible est en priorité `relay_sn` dans `etc/sn_zone_info.json`, ou `sn` dans le document de Zone quand il est vide. Une fois en fonctionnement, node-daemon rafraîchit ces informations auprès du SN toutes les heures, avec un délai croissant de 15 secondes à 5 minutes en cas d’échec ; quand `relay_sn` change, il redémarre cyfs-gateway pour mettre à jour le tunnel.
- Enregistrer la présence en ligne : le nœud déclare au SN son état en ligne et ses adresses, à partir desquels le SN fournit les adresses dynamiques.

« Le trafic est-il relayé par le SN », « le SN répond-il pour les adresses », « le SN répond-il aux défis de certificat » sont trois questions indépendantes : la première ne dépend que du mode d’accès, les deux autres de qui résout le domaine. Ainsi, `wan` peut aussi utiliser un domaine géré par le SN : le SN fournit alors l’IP fixe et répond aux défis de certificat, mais ne relaie pas le trafic. La seule combinaison qui se passe entièrement du SN est « `wan` + domaine personnel + `buckyos provision activate` ».

## Comment un nœud ordinaire rejoint la Zone

Les appareils absents de la liste des OOD sont des nœuds ordinaires ; les nœuds d’entrée préfixés par `#`, qui ne sont pas des OOD, suivent le même chemin. Quand ils démarrent, la Zone tourne en général déjà, et leur seul objectif est de se connecter à system-config.

1. Comme les OOD, ils obtiennent et acceptent d’abord le document de Zone.
2. Ils cherchent les OOD sur le réseau local. Ainsi, même si le point d’entrée externe tombe en panne, la Zone reste accessible depuis le réseau local.
3. Ils génèrent la table de routage d’amorçage, qui fait pointer system-config vers les OOD. Un nœud ordinaire maintient des tunnels permanents avec 2 OOD au plus, un nœud d’entrée autonome avec tous les autres nœuds de la liste des OOD ; quand le nœud local n’est pas `wan`, un tunnel vers le relais SN est ajouté.
4. Ils lancent cyfs-gateway, puis se connectent via `http://127.0.0.1:3180/kapi/system_config` en local. La passerelle achemine la requête vers l’OOD par rtcp. Tant que la passerelle n’est pas prête ou que l’OOD n’a pas démarré, ils réessaient toutes les 5 secondes.
5. Une fois connectés, ils obtiennent `ZoneConfig` et entrent dans la boucle principale ; l’ordonnanceur leur fournit ensuite la configuration de passerelle définitive.

> **Prévu :** Le parcours utilisateur pour ajouter un nouvel appareil comme nœud ordinaire à une Zone existante n’est pas implémenté : la page d’activation comme `buckyos provision activate` ne créent qu’un OOD (`ood1`). Les fichiers d’identité dont un nœud ordinaire a besoin ne peuvent pour l’instant être générés que par des outils de développement.

## Problèmes courants

- Le premier amorçage bloque sur « boot resolve zone document failed » : il n’y a pas de LKGS, et aucun document de Zone vérifiable ne peut être obtenu sur le réseau. Vérifiez que `etc/` contient bien `<nom d'hôte de la Zone>.zone_lkgs.json`, et que BNS et le DNS sont joignables.
- « NOT smoothly evolvable » apparaît dans le journal : la machine à états a rejeté le nouveau document de Zone résolu, et le système démarre sur le LKGS. C’est le comportement attendu, et le journal en donne la raison.
- `scheduler --boot` signale `boot/config already exists` : la Zone a déjà été initialisée, ou d’anciennes données ont été restaurées dans system-config. Il faut d’abord comprendre pourquoi la clé existe, plutôt que de la supprimer.
- De nombreuses erreurs `NoPermission` après l’amorçage : vérifiez d’abord que `boot/config` est complet, car la liste de confiance est générée à partir de lui.

## Implémentation

- `src/kernel/node_daemon/src/node_daemon.rs` : séquence d’amorçage (`async_main`), lancement de system-config et initialisation de `boot/config`, connexion des nœuds ordinaires, synchronisation de la configuration de passerelle et rafraîchissement des informations SN dans la boucle principale
- `src/kernel/node_daemon/src/zone_boot_resolve.rs` : découverte, vérification et règles d’acceptation du document de Zone, lecture et écriture du LKGS, installation de la confiance locale envers le propriétaire, rafraîchissement en arrière-plan
- `src/kernel/node_daemon/src/boot.rs` : détection des rôles, recherche des OOD sur le réseau local, table de routage d’amorçage et cibles des tunnels permanents
- `src/kernel/node_daemon/src/finder.rs` : découverte UDP sur le réseau local et `finder_cache.json`
- `src/kernel/node_daemon/src/sn_zone_info.rs` : `sn_zone_info.json` et choix du relais SN
- `src/kernel/node_daemon/src/active_server.rs` : service d’activation (port 3182), préparation et validation des documents d’activation, écriture des fichiers d’activation
- `src/kernel/node_daemon/src/domain/` : plan des enregistrements, vérifications, écriture par API DNS, certificats et contrôles en cours d’exécution pour un domaine personnel
- `src/kernel/node_daemon/src/main.rs` : paramètres de démarrage comme `--enable_active`
- `src/kernel/node_active/` : la page d’activation (`src/startup.ts` est la vérification d’amorçage après la validation)
- `src/kernel/buckyos-api/src/device_identity.rs` : chemins et écriture des fichiers d’identité, schéma de la configuration d’amorçage
- `src/kernel/buckyos-api/src/domain_hosting.rs` : `DomainHosting` et `system/domain_hosting`
- `src/kernel/scheduler/src/main.rs` : `scheduler --boot`
- `src/kernel/scheduler/src/system_config_builder.rs` : contenu de system-config écrit à l’initialisation
- `src/kernel/sys_config_service/src/main.rs` : mode d’amorçage et rafraîchissement des clés de confiance
- `src/rootfs/etc/scheduler/boot.template.toml` : le modèle d’initialisation
- `cli/modules/provision.ts` et `src/provision_activate.ts` du dépôt websdk : activation en ligne de commande avec `buckyos provision`
- `src/active.ts` : script d’activation en ligne de commande de ce dépôt, qui fait la même chose que `buckyos provision activate`
- `src/name-lib/src/zone.rs` du dépôt buckyos-base : document d’amorçage de la Zone, chaîne de description d’OOD
- `src/name-client/` du dépôt buckyos-base : pipeline de résolution DID et analyse des enregistrements d’amorçage DNS TXT (`src/provider.rs`)

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Traitement particulier de resolve-did-document pendant l’amorçage de BuckyOS](<../../design/arch/BuckyOS Booting阶段 resolve-did-document的特殊处理说明.md>)
- [Zone Boot Config et ZoneGateway](<../../design/arch/gateway/zone-boot-config与zone-gateway.md>)
- [Génération de la configuration de la Boot Gateway](<../../design/arch/gateway/boot_gateway的配置生成.md>)
- [Protocole d’activation des appareils](../../design/设备激活协议.md)
- [Chapitre 3 : démarrer sa propre Zone](<../../design/sdk/introduce/Chapter3 Start zone.md>)
