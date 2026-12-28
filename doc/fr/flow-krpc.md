<!-- source: doc/zh_CN/flow-krpc.md blob: fe2bbcacd182bd67454e527b92a00d03ade8cd6d -->
# Flux du noyau : kRPC de bout en bout

Dans BuckyOS, presque tous les appels entre services passent par kRPC : le Desktop dans le navigateur appelle le panneau de configuration, une application dans un conteneur appelle MessageHub, un service système lit et écrit dans system-config. Cet article suit un appel réel du début à la fin : comment l’appelant obtient un jeton de session, comment la requête trouve une instance du service en passant par NodeGateway, à quoi ressemble le message, comment le serveur vérifie le jeton et effectue le contrôle RBAC, et ce qui est renvoyé en cas de succès ou d’échec. Il s’adresse aux développeurs qui écrivent des services système ou qui doivent comprendre « pourquoi un appel a échoué ». Après lecture, vous devriez savoir lire un message kRPC et savoir par quel maillon commencer en cas d’échec : le jeton, la passerelle ou l’autorisation côté serveur.

## Qu’est-ce que kRPC

kRPC est un RPC en JSON sur HTTP : l’appelant envoie un POST HTTP à `/kapi/<service_name>`, et le corps de la requête est un objet JSON qui contient le nom de la méthode, les paramètres et un tuple de métadonnées appelé `sys`. Il repose sur trois conventions :

- Les services sont exposés sous `/kapi/<service_name>`. L’appelant n’a pas besoin de savoir sur quel nœud ni sur quel port se trouve le service ; c’est NodeGateway (la passerelle locale de chaque nœud, dont le point d’entrée est `127.0.0.1:3180`) qui le trouve.
- L’identité de l’appelant est portée par le jeton de session placé dans le corps de la requête. Les jetons de session sont émis par verify-hub (le service de connexion unifiée et d’émission des jetons) ; chaque service les vérifie lui-même, la passerelle ne les vérifie pas.
- L’autorisation se fait côté serveur : le service consulte la politique RBAC (Role-Based Access Control, contrôle d’accès fondé sur les rôles) selon « qui (l’utilisateur), par quelle application, sur quelle ressource, fait quelle action ». Le modèle d’autorisations complet est décrit dans [Autorisations et confidentialité](permission-and-privacy.md) ; cet article montre seulement à quelle étape d’un appel il intervient.

```mermaid
sequenceDiagram
    participant C as Appelant
    participant VH as verify-hub
    participant GW as NodeGateway
    participant S as Service cible
    C->>VH: Échange des identifiants contre un jeton de session
    VH-->>C: session token + refresh token
    C->>GW: POST /kapi/<service>, jeton dans sys
    GW->>S: Choix d’une instance d’après SERVICE_INFO, puis transfert
    S->>S: Vérification de la signature et des déclarations, contrôle RBAC
    S-->>C: {"result": ...} ou {"error": ...}
```

La suite de l’article s’appuie sur un exemple concret : la barre des tâches du Desktop (le bureau BuckyOS dans le navigateur) appelle périodiquement la méthode `system.metrics` du service de panneau de configuration `control-panel` pour lire des indicateurs comme le CPU et la mémoire.

## Étape 1 : obtenir un jeton de session

Un jeton de session est un JWT (JSON Web Token) que verify-hub signe avec sa propre clé privée ; il est valable 15 minutes. Le jeton de rafraîchissement (refresh token) émis en même temps est valable 7 jours et sert à obtenir de nouveaux jetons de session. Une session sudo ne dure par défaut que 3 minutes. Les principales déclarations du jeton sont `sub` (le sujet, en général le nom d’utilisateur), la cible (`target_kind` plus des champs comme `appid`, qui indiquent pour quelle instance d’application ou quel service système le jeton est émis ; appelée « target » ci-dessous), `token_use` (session ou rafraîchissement), `exp`, `iss` et l’indicateur `sudo`. La liste complète se trouve dans [Autorisations et confidentialité](permission-and-privacy.md). Les appelants obtiennent leur premier jeton de façons différentes.

### WebUI dans le navigateur

L’utilisateur saisit son mot de passe sur la page de connexion, qui appelle `auth.login` du panneau de configuration. Le panneau de configuration se connecte à verify-hub avec ce mot de passe, puis, via `/sso_callback` sur le domaine de la page cible, écrit deux cookies : le jeton de session `buckyos_session_token` (lu par la passerelle quand elle vérifie l’état de connexion pour une page d’application) et le jeton de rafraîchissement HttpOnly `buckyos_refresh_token`. Ensuite, chaque fois que le SDK de la page (buckyos-websdk) a besoin d’un jeton de session, il envoie un POST à `/sso_refresh` (avec les cookies) ; le panneau de configuration échange le jeton de rafraîchissement contre une nouvelle paire, met à jour les cookies et renvoie le jeton de session dans la réponse. Le SDK ne le garde qu’en mémoire. Les scripts de la page ne peuvent pas lire le jeton de rafraîchissement.

### Services d’application dans les conteneurs

Quand node-daemon (le processus de convergence de chaque nœud) démarre le conteneur d’une application, il signe une assertion de connexion (LoginAssertion) avec la clé privée de l’appareil et la place dans la variable d’environnement `BUCKYOS_APP_TOKEN`. Avant son premier accès à system-config, le runtime buckyos-api de l’application utilise cette assertion pour appeler `login_by_jwt` sur verify-hub et obtient en retour un jeton de session et un jeton de rafraîchissement.

### Services système

Les services du noyau et les services de cadre sont eux aussi lancés par node-daemon ; leur assertion se trouve dans `<NOM_DU_SERVICE_EN_MAJUSCULES>_SESSION_TOKEN` (par exemple `CONTROL_PANEL_SESSION_TOKEN`, avec `-` remplacé par `_`). À la connexion, le runtime vérifie que l’`appid` de l’assertion correspond au sien ; au premier renouvellement, il l’échange lui aussi contre un jeton de verify-hub avec `login_by_jwt`.

### Renouvellement

Le runtime buckyos-api vérifie la session toutes les 5 secondes. Il échange le jeton de rafraîchissement contre une nouvelle paire lorsqu’il reste environ un tiers de la durée de validité du jeton de session. Pour un jeton de 15 minutes, le `jti` échelonne les renouvellements des services démarrés ensemble entre 5 et 7,5 minutes avant l’expiration. Chaque requête peut prendre jusqu’à 10 secondes. Après un délai dépassé ou un échec de connexion, le runtime conserve le jeton en cours et espace les tentatives. Il ne considère le renouvellement comme un échec que s’il n’a toujours pas de nouveau jeton 30 secondes avant l’expiration. Si le jeton de rafraîchissement a aussi expiré et que le processus peut se connecter avec la clé privée de l’appareil, il signe une nouvelle assertion et se reconnecte. Si le jeton de session a déjà expiré au moment de l’appel, par exemple à la sortie de veille, le runtime tente de le renouveler une fois avant d’envoyer l’appel. Côté navigateur, le SDK appelle `/sso_refresh` au besoin.

## Étape 2 : trouver le service

L’URL utilisée par l’appelant dépend de l’endroit où il s’exécute :

| Appelant | URL |
| --- | --- |
| WebUI dans le navigateur | Le chemin relatif `/kapi/<service>/`, envoyé au domaine de la Zone de la page courante ; il passe d’abord par ZoneGateway (le point d’entrée externe de la Zone), puis par NodeGateway sur ce nœud |
| Service système (Rust) | Si le service cible a une instance démarrée sur ce nœud, connexion directe à son port ; sinon `http://127.0.0.1:3180/kapi/<service>`. system-config sur l’OOD est joint directement sur `3200` |
| Service d’application dans un conteneur | En général le port `3180` de l’adresse de la passerelle de l’hôte (`BUCKYOS_HOST_GATEWAY`), avec le même chemin ; le runtime Rust se connecte aussi directement quand il y a une instance sur ce nœud |

Les règles complètes pour chaque forme d’exécution figurent dans la section « Chemins d’appel » de [BuckyOS Runtime](../../sdk/fr/runtime.md). Dans l’exemple, `callControlPanel` du Desktop obtient un client via `buckyos.getServiceRpcClient('control-panel')`, et la requête part vers `/kapi/control-panel/`.

NodeGateway est le cyfs-gateway local. Ses règles de transfert sont dans `boot_gateway.yaml`, et ses données viennent de `node_gateway_info.json`, généré par l’ordonnanceur :

1. Elle extrait le nom du service du chemin `/kapi/<service_id>` et cherche le sélecteur de ce service dans `SERVICE_INFO` (sur quels nœuds il a des instances, avec ports et poids). Si rien n’est trouvé, elle renvoie immédiatement HTTP 503, avec le corps de réponse `service_not_ready:<service_id>`.
2. La passerelle n’analyse pas le jeton à cette étape. Les règles prévoient une liste `block_services` pour bloquer des services par application ; la liste générée par l’ordonnanceur est actuellement toujours vide.
3. S’il y a une instance sur ce nœud, la requête est transférée à `127.0.0.1:<port>`, avec le chemin inchangé.
4. Si l’instance est sur un autre nœud, la passerelle prend dans `ROUTES` les routes vers ce nœud, réparties en routes principales et routes de secours. Une route peut être directe, relayée par un SN (Super Node, nœud d’assistance sur l’Internet public) ou passer par ZoneGateway ; toutes utilisent rtcp, un protocole de tunnel authentifié par le DID (identifiant décentralisé) de l’appareil. La passerelle répartit en round robin et passe à la route suivante en cas d’erreur ou de délai dépassé, avec au plus 3 tentatives. Si `ROUTES` est absent, elle revient à l’ancien `NODE_ROUTE_MAP`.

`control-panel` écoute sur le port `4020`, et l’ordonnanceur ne le place que sur l’OOD (Owner Online Device, le nœud qui héberge les services centraux) ou sur des nœuds de type Server. Dans une Zone avec un seul OOD, la requête arrive à `127.0.0.1:4020` dès l’étape 3. Le calcul des routes est décrit dans [Noyau : cyfs-gateway](kernel-gateway.md).

`/kapi/kevent/*` est une exception : il ne consulte pas `SERVICE_INFO` et va directement au service kevent dans le node-daemon local ; kevent n’exige pas non plus de jeton. Voir [Flux du noyau : kevent et kmsg](flow-kevent-kmsg.md).

## Étape 3 : le message de requête

Le corps de la requête envoyée par le Desktop ressemble à ceci :

```json
{
  "method": "system.metrics",
  "params": { "lite": true },
  "sys": [1733212345678, "<session token>"]
}
```

`sys` a quatre formes : `[seq]`, `[seq, token]`, `[seq, null, trace_id]` et `[seq, token, trace_id]`.

- `seq` est un numéro de séquence que l’appelant incrémente. La réponse doit renvoyer la même valeur ; si elle ne correspond pas, le client signale `seq not match`.
- Le deuxième élément est le jeton de session. Quand seul un identifiant de trace est transmis, cette position vaut `null`.
- `trace_id` sert au traçage entre services ; le serveur le renvoie tel quel.

Le serveur (`buckyos-http-server` de buckyos-base) n’accepte que POST, avec un corps de requête d’au plus 1 Mio. Le délai d’attente par défaut du client Rust est de 15 secondes.

## Étape 4 : le serveur vérifie le jeton

Les services vérifient eux-mêmes les jetons. À la connexion, le runtime buckyos-api lit la configuration de la Zone et y prend la clé publique de verify-hub dans `verify_hub_info`. Ensuite, pour chaque requête, il fait trois choses :

1. Il vérifie la signature et la date d’expiration.
2. Il vérifie les déclarations : l’émetteur est verify-hub, le jeton est destiné à une session (ce n’est pas un jeton de rafraîchissement) et la cible est valide. La `zone` portée par le jeton doit être cette Zone ; un jeton émis par une autre Zone n’est pas valable ici.
3. Les sessions restreintes (celles des comptes Limited et des utilisateurs externes) sont refusées par défaut ; seules les méthodes que le service leur ouvre explicitement les acceptent.

Le panneau de configuration ajoute sa propre logique d’entrée :

- Il prend d’abord le jeton dans `sys`, et à défaut dans le paramètre `session_token`.
- Les méthodes publiques comme `auth.login` n’exigent pas de jeton.
- Pour les autres méthodes, après vérification du jeton, il construit un principal appelant : utilisateur ordinaire, appareil, Agent ou DID externe. Quand le principal appelle en tant qu’Agent en mode lecture seule, il ne peut appeler qu’un ensemble de méthodes en lecture seule, dont `system.metrics`.

`system.metrics` ne lit que l’instantané des indicateurs en mémoire du panneau de configuration ; il peut donc s’exécuter dès cette étape.

## Étape 5 : le contrôle RBAC

Les méthodes qui lisent ou écrivent des données de la Zone doivent aussi passer le RBAC. Le service appelle `runtime.enforce(req, action, resource)` : il vérifie une fois avec le `sub` du jeton (l’utilisateur) et une fois avec la cible (écrite `app:<appid>` ou `system:<service>`), et l’appel n’est accepté que si les deux l’autorisent. Avec un jeton sudo, si le côté utilisateur ne suffit pas, il vérifie encore avec `su_<nom d’utilisateur>`. En cas de refus, le runtime relit une fois la politique en contournant le cache, puis vérifie à nouveau, pour qu’une autorisation qui vient d’être écrite ne soit pas refusée. D’où vient la politique, quels sont les rôles et en combien de temps elle s’applique : voir la section « Autorisation : RBAC » de [Autorisations et confidentialité](permission-and-privacy.md).

`system.metrics` dans l’exemple n’a pas besoin du RBAC, mais les autres méthodes du panneau de configuration lisent souvent system-config. Dans ce cas, system-config effectue le même contrôle sur la ressource `obj://config/<key>` ; voir [Noyau : system-config](kernel-system-config.md).

## Réponses et erreurs

En cas de succès :

```json
{ "result": { "cpu": { "usagePercent": 12.5, "...": "..." }, "memory": { "...": "..." } }, "sys": [1733212345678] }
```

Quand le gestionnaire côté serveur renvoie une erreur, le statut HTTP reste 200 et l’erreur figure dans le corps de la réponse :

```json
{ "error": "Invalid token: missing session token", "sys": [7, "doc-trace-1"] }
```

La réponse ci-dessus est celle réellement obtenue en appelant `system.metrics` sans jeton sur une Zone de développement (la requête portait l’identifiant de trace `doc-trace-1`). Les erreurs typées portent aussi les champs `code` et `data` ; les clients se fondent sur `code` et n’analysent pas le texte de `error`. Par exemple, en cas d’accès refusé, `code` vaut `access_denied` et `data` indique le motif du refus.

Pour savoir à quel maillon un appel a échoué :

- HTTP 503 `service_not_ready:<id>` : la passerelle n’a pas d’informations d’instance pour ce service ; vérifier l’ordonnanceur et l’état du service.
- HTTP 200 avec un `error` dans le corps de la réponse : la requête a atteint le service ; voir si l’erreur concerne le jeton (`Invalid token`, `Token expired`) ou les autorisations (`No permission`, `access_denied`).
- Délai dépassé ou erreur de connexion : vérifier les routes ; voir [Noyau : cyfs-gateway](kernel-gateway.md).

## Appels entre Zones

Pour appeler un service d’une autre Zone, le jeton de cette Zone n’y est pas valable. Le déroulement diffère en trois points :

- **Origine du jeton** : ce nœud signe avec la clé privée de l’appareil une assertion de connexion inter-Zones (valable 60 secondes au plus) pour le compte d’un DID d’utilisateur ou d’Agent qu’il héberge, et l’envoie à `login_by_cross_zone_assertion` sur le verify-hub de la Zone cible, qui renvoie une paire de jetons émise par la Zone cible. Le client les met en cache par (Zone, service, principal).
- **Transport** : il passe d’abord par l’entrée SOCKS de la passerelle locale, `127.0.0.1:3186`, et atteint l’autre côté via rtcp ; quand rtcp ne peut pas se connecter, il utilise HTTPS vers `https://<zone host>` et réessaie rtcp toutes les 5 minutes.
- **Autorisation**. La Zone cible émet des sessions External restreintes pour `msg-center`, `homestation` et `aiworkspace`. Le principal est un DID externe qui ne peut appeler que les méthodes explicitement ouvertes par le service cible. Pour `aiworkspace`, la session permet uniquement de lister les espaces de travail que ce DID a rejoints. Pour `aicc`, la Zone cible n’émet une session pour l’un de ses comptes qu’à un DID déjà lié à ce compte.

L’implémentation est `CrossZoneClient` dans `buckyos-api`. Les règles de la connexion inter-Zones sont dans la section « Entre Zones » de [Autorisations et confidentialité](permission-and-privacy.md).

## Implémentation

- buckyos-base `src/kRPC/src/protocol.rs` : encodage et décodage des requêtes, des réponses, du tuple `sys` et de `RPCErrorDetail`
- buckyos-base `src/kRPC/src/lib.rs` : `RPCErrors`, le client Rust et son délai d’attente par défaut
- buckyos-base `src/kRPC/src/session_token.rs` : structure du jeton de session
- buckyos-base `src/buckyos-http-server/src/lib.rs` : point d’entrée du serveur kRPC (POST uniquement, limite de 1 Mio)
- buckyos-base `src/rbac/src/lib.rs` : encapsulation de casbin et `enforce`
- `src/kernel/buckyos-api/src/runtime.rs` : URL des services, connexion, maintien en vie et renouvellement, vérification des jetons, `enforce`
- `src/kernel/buckyos-api/src/app_availability.rs`, `app_identity.rs` : déclarations du jeton et cible
- `src/kernel/buckyos-api/src/lib.rs` : noms des variables d’environnement des jetons
- `src/kernel/buckyos-api/src/verify_hub_client.rs` : client verify-hub, durée de validité du jeton de rafraîchissement
- `src/kernel/buckyos-api/src/rbac_config.rs` : politique RBAC par défaut et `system/rbac/policy`
- `src/kernel/buckyos-api/src/hybrid_sso.rs` : `AccessDenial` et le code d’erreur `access_denied`
- `src/kernel/buckyos-api/src/cross_zone_client.rs`, `cross_zone_auth.rs` : connexion et transport inter-Zones
- `src/kernel/verify_hub/src/main.rs` : émission des jetons et durées de validité, connexion par assertion inter-Zones
- `src/kernel/node_daemon/src/kernel_mgr.rs`, `app_loader.rs` : assertions de démarrage pour les services et les applications
- `src/kernel/sys_config_service/src/main.rs` : autorisation de system-config sur `obj://config/<key>`
- `src/kernel/scheduler/src/system_config_agent.rs` : génération de `node_gateway_info.json` (`SERVICE_INFO`, `ROUTES`)
- `src/kernel/scheduler/src/zone_route_builder.rs` : calcul des routes principales et de secours
- `src/kernel/scheduler/src/system_config_builder.rs` : spécifications et ports des services comme `control-panel`
- `src/rootfs/etc/boot_gateway.yaml` : règles de transfert de NodeGateway
- `src/frame/control_panel/src/main.rs` : point d’entrée RPC du panneau de configuration, répartition des méthodes et méthodes qu’un Agent en lecture seule peut appeler
- `src/frame/control_panel/src/sys_auth_backend.rs` : extraction du jeton, authentification par méthode, connexion et cookies SSO
- `src/frame/control_panel/src/dashboard.rs` : `system.metrics`
- `@buckyos/desktop-shared/controlPanel/call`, `controlPanel/systemMetrics` (buckyos-client-libs) : appels côté Desktop
- buckyos-websdk `src/krpc_client.ts`, `src/runtime.ts` : client côté navigateur, URL des services et `/sso_refresh`

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [buckyos-api-runtime : découverte des services, connexion, choix du chemin d’appel](../../design/arch/08_api_runtime.md)
- [Mécanisme de connexion de BuckyOS API Runtime](../../design/sdk/runtime-login.md)
- [BuckyOS Service Selector](<../../design/arch/gateway/service selector.md>)
- [Chapitre 2 : les concepts clés à travers un parcours d’accès typique](<../../design/sdk/introduce/Chapter2 Acess app.md>)
