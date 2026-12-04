<!-- source: sdk/zh_CN/runtime.md blob: 8ffe5b325ab3f3279902d8b60e27fcad3dc36c11 -->
# BuckyOS Runtime

BuckyOS Runtime est le runtime d’appel propre à chaque processus : il s’occupe de « qui suis-je », « comment me connecter », « où se trouve le service système à appeler » et « où est ma configuration ». Une fois qu’il dispose d’un Runtime initialisé, le code de l’application n’a plus qu’à appeler les interfaces des services. Cet article s’adresse aux développeurs qui écrivent du code sur BuckyOS pour la première fois. Il explique comment le Runtime s’initialise dans les différentes formes d’exécution, d’où viennent l’identité et les jetons, quel chemin prennent les appels, et présente les interfaces courantes. Les implémentations Rust et TypeScript se comportent différemment à quelques endroits ; l’article les signale un par un.

## Ce que le Runtime résout

Pour appeler un service système dans BuckyOS, il faut d’abord répondre à quatre questions :

1. Identité : quelle application est l’appelant, et à quel utilisateur elle appartient.
2. Connexion : quels identifiants échanger auprès de verify-hub (le service de connexion unifiée et d’émission des jetons de session) contre un jeton de session, et comment renouveler le jeton quand il expire.
3. Découverte des services : sur quel nœud et quel port tourne le service, et s’il faut s’y connecter directement, passer par la passerelle locale ou passer par l’entrée publique de la Zone.
4. Configuration : où sont stockés la configuration de la Zone et les paramètres de l’application.

Les différentes formes d’exécution répondent différemment à ces quatre questions : une page dans le navigateur ne peut se connecter que par des cookies, un service dans un conteneur s’appuie sur des variables d’environnement injectées au démarrage, un outil en ligne de commande hors de la Zone s’appuie sur une clé privée locale. Le Runtime regroupe ces différences dans l’initialisation, et le code de l’application voit les mêmes interfaces.

Le Runtime a deux implémentations :

- Rust : `BuckyOSRuntime` dans la crate `buckyos-api`, utilisé par les services système et les applications Rust ;
- TypeScript : le paquet npm `buckyos` (c’est-à-dire le SDK), avec les points d’entrée `buckyos`, `buckyos/browser` et `buckyos/node`. Il est utilisé par les applications web et par les services écrits pour Node.js ou Deno.

Le protocole d’appel entre services est kRPC ; les services sont montés sous `/kapi/<nom du service>`. Pour les étapes que traverse un appel kRPC du client au serveur, voir [kRPC de bout en bout](../../doc/fr/flow-krpc.md).

## Formes d’exécution

| Forme | Type Rust | Type TypeScript | Source de l’identité | Entrée des appels |
| --- | --- | --- | --- | --- |
| Application web dans le navigateur | Aucun | `Browser` (`AppRuntime` dans la BuckyOS APP) | Le cookie de connexion sous le domaine de l’application | `/kapi/<nom du service>` sous le domaine courant |
| Service d’application dans un conteneur | `AppService` | `AppService` | Variables d’environnement injectées par node-daemon | La NodeGateway locale |
| Application de script | `AppService` | `AppService` | Idem | La NodeGateway locale |
| Client ou outil en ligne de commande hors de la Zone | `AppClient` | `AppClient` | Variable d’environnement contenant un jeton de session, ou signature avec une clé privée locale | L’entrée publique de la Zone |
| Service système | `KernelService`, `FrameService`, `Kernel` | Aucun | Jeton de service injecté par node-daemon | L’instance locale ou la NodeGateway |

Quelques termes : node-daemon est le processus qui, sur chaque nœud, fait converger la machine vers son état cible ; c’est lui qui démarre les applications et les services. La NodeGateway est la passerelle locale de chaque nœud, c’est-à-dire le cyfs-gateway de la machine ; son entrée unique est `127.0.0.1:3180`.

Dans Node.js, le SDK TypeScript détermine le type d’après l’environnement : si `BUCKYOS_APP_INSTANCE_ID` est défini, c’est `AppService`, sinon `AppClient`. Dans le navigateur, c’est `Browser` ; quand la page tourne dans la BuckyOS APP, qui fournit `window.BuckyApi`, c’est `AppRuntime`, qui se comporte comme `Browser`.

## Identité

Chaque application a trois identifiants :

| Identifiant | Exemple | Description |
| --- | --- | --- |
| App DID | `did:bns:hello-web.devtest` | Identité décentralisée de l’application, écrite dans `did` de `app.json` |
| AppId | `hello-web.devtest.bns.did` | Dérivé de l’App DID ; ne contient pas d’utilisateur |
| AppInstanceId | `hello-web.devtest.bns.did@devtest` | `<AppId>@<utilisateur propriétaire>`, l’exemplaire de l’application d’un utilisateur |

Une même application installée par des utilisateurs différents donne des instances d’application différentes ; les données, les paramètres et les sessions de connexion sont isolés par instance. La fonction `appIdFromDid()` du SDK calcule l’AppId à partir du DID.

## Connexion et jetons

verify-hub émet deux sortes de jetons :

- Jeton de session (session token) : valable 15 minutes, joint aux requêtes lors des appels de services. Chaque jeton de session est lié à une cible : une instance d’application, ou un service système.
- Jeton de rafraîchissement (refresh token) : valable 7 jours, sert à obtenir de nouveaux jetons de session. Chaque rafraîchissement fournit un nouveau jeton de rafraîchissement, et l’ancien devient invalide après un délai de grâce de 35 secondes.

Il existe aussi la session sudo : l’utilisateur saisit de nouveau son mot de passe, et verify-hub émet un jeton de session de courte durée portant la marque `sudo`, valable 3 minutes par défaut et 30 minutes au plus, sans jeton de rafraîchissement ; les comptes Limited ne peuvent pas en demander. Elle signifie « la personne vient de confirmer » ; elle ne donne par elle-même aucun droit d’administrateur. Les opérations qui exigent actuellement une session sudo sont : installer, mettre à niveau, ramener à la version précédente et désinstaller des applications dans Desktop (Control Panel), opérations qui exigent en outre que l’appelant soit administrateur de la Zone ; changer le mot de passe ; changer le domaine de la Zone ; écrire `system/buckyos_dev_config` ; dans Fichiers, accéder aux fichiers de l’hôte sous « cet ordinateur » et monter des répertoires locaux. Pour la façon dont sudo agit dans le RBAC, voir [Autorisations et confidentialité](../../doc/fr/permission-and-privacy.md).

Les identifiants présentés à verify-hub à la connexion varient selon la forme ; après la connexion, le renouvellement est fait automatiquement par le Runtime, et le code de l’application n’a pas à s’en occuper.

### Navigateur

La page ne conserve aucune clé ; elle s’appuie sur les cookies que la passerelle pose sous le domaine de l’application :

```mermaid
sequenceDiagram
    participant P as Page de l’application
    participant G as Passerelle (domaine de l’application)
    participant L as Page de connexion (sous-domaine sys)
    P->>G: POST /sso_refresh (avec cookie)
    G-->>P: 401, pas connecté
    P->>L: buckyos.login() redirige vers /login?redirect_url=...
    L-->>G: Connexion réussie, GET /sso_callback
    G-->>P: Pose les cookies, retour à la page d’origine
    P->>G: POST /sso_refresh
    G-->>P: Jeton de session
```

Lors de l’initialisation par `buckyos.initBuckyOS(appId)`, le SDK obtient le domaine de la Zone à partir de `/1.0/identifiers/self` sur le domaine courant (mis en cache dans `zone_host_name_v2` de `localStorage`), puis essaie d’obtenir un jeton de session par `POST /sso_refresh`. Quand l’utilisateur n’est pas connecté, `getAccountInfo()` renvoie `null` ; appeler `buckyos.login()` mène à `sys.<zone>/login` (en gardant le http ou le https de la page courante). Après la connexion, le navigateur revient au domaine de l’application par `/sso_callback`, où la passerelle pose deux cookies : `buckyos_session_token` (le jeton de session) et `buckyos_refresh_token` (le jeton de rafraîchissement, HttpOnly, illisible pour les scripts de la page). `buckyos.logout()` appelle `/sso_logout` et vide le cache local.

Le jeton de session est lié à l’instance d’application ; la connexion et les appels de services ne fonctionnent donc que si la page est ouverte depuis le domaine propre à cette instance d’application.

### Services d’application dans un conteneur et applications de script

Quand node-daemon démarre une application, il injecte des variables d’environnement d’identité (voir « Protocole des variables d’environnement » plus bas). Parmi elles, `BUCKYOS_APP_TOKEN` est une assertion de connexion (LoginAssertion) signée avec la clé privée d’appareil de ce nœud, qui ne contient que `appid`, `sub` (le propriétaire), l’appareil émetteur et la date d’expiration. Ce n’est pas en soi un jeton de session : il faut d’abord l’échanger auprès de `login_by_jwt` de verify-hub contre un jeton de session et un jeton de rafraîchissement liés à cette instance d’application. Le `login()` de Rust le fait automatiquement ; avec le SDK TypeScript, l’application doit pour l’instant appeler elle-même `VerifyHubClient.loginByJwt()` pour faire l’échange, puis passer les jetons à `initBuckyOS()` ; voir l’exemple plus bas. Après l’échange, le Runtime les renouvelle automatiquement. Cette assertion n’est valable que pour l’instance d’application courante ; ne la conservez pas et ne la transmettez pas à d’autres processus.

À l’initialisation, le Runtime vérifie que ces variables sont cohérentes entre elles : `BUCKYOS_APP_INSTANCE_ID` doit valoir `<BUCKYOS_APP_ID>@<BUCKYOS_OWNER_USER_ID>`, l’AppId doit pouvoir être dérivé de l’App DID, et `BUCKYOS_DATA_DIR` doit être un chemin absolu ; si l’AppId ou le propriétaire passés en argument diffèrent des variables d’environnement, l’initialisation échoue aussitôt. Dans un service d’application, il suffit donc de passer un AppId vide à l’initialisation.

### Clients hors de la Zone

`AppClient` cherche des identifiants dans cet ordre :

1. La variable d’environnement `BUCKYOS_APPCLIENT_SESSION_TOKEN` ;
2. Une clé privée locale d’utilisateur ou d’appareil : il signe lui-même une assertion de connexion, puis l’échange auprès de verify-hub contre un jeton de session. Le SDK TypeScript cherche les clés privées dans `privateKeySearchPaths`, `BUCKYOS_APP_CLIENT_DIR`, `~/.buckyos`, `~/.buckycli`, `$BUCKYOS_ROOT` et `$BUCKYOS_ROOT/etc`.

Le domaine de la Zone vient de `BUCKYOS_ZONE_HOST`, du `node_identity.json` du nœud, ou de la première Zone liée dans la configuration de l’utilisateur. La CLI `buckyos` est un `AppClient` ; pour son ordre de choix de l’identité, voir [Mettre en place l’environnement de développement](dev-environment.md).

### Services système

Les services système sont démarrés par node-daemon ; leur jeton se trouve dans `<nom du service>_SESSION_TOKEN`, où le nom du service est mis en majuscules et `-` remplacé par `_` : par exemple, `verify-hub` correspond à `VERIFY_HUB_SESSION_TOKEN`. Les applications tierces n’ont pas affaire à cette catégorie.

## Chemins d’appel

Le Runtime choisit l’URL du service selon la forme :

| Forme | Implémentation | URL |
| --- | --- | --- |
| Navigateur | TypeScript | Chemin relatif `/kapi/<nom du service>/`, relayé par la passerelle du domaine courant |
| Service d’application | TypeScript | `http://<BUCKYOS_HOST_GATEWAY>:3180/kapi/<nom du service>` ; `host.docker.internal` si la variable manque |
| Service d’application | Rust | Si le service a une instance démarrée sur ce nœud, connexion directe à son port ; sinon passage par `http://<BUCKYOS_HOST_GATEWAY>:3180/kapi/<nom du service>`. `nfs-server` passe toujours par la NodeGateway |
| Client | TypeScript | Toujours `<defaultProtocol><domaine de la zone>/kapi/<nom du service>` |
| Client | Rust | Si `BUCKYOS_HOST_GATEWAY` est défini, port 3180 de cet hôte ; si la machine est un nœud de cette Zone, `127.0.0.1:3180` ; sinon `http(s)://<domaine de la zone>/kapi/<nom du service>` |
| Service système | Rust | Connexion directe si ce nœud a une instance, sinon passage par la NodeGateway locale ; `system_config` sur l’OOD est joint directement sur le port 3200 |

La raison de cette conception : un processus dans un conteneur ne peut pas atteindre le `127.0.0.1` de l’hôte, seulement l’adresse de la passerelle de l’hôte (`host.docker.internal` sous Docker, `host.wslc.internal` sous Windows WSL containers) ; le trafic entre nœuds est entièrement confié à la NodeGateway, qui le relaie par rtcp (le tunnel authentifié par les DID des appareils), de sorte que même sur le réseau local aucun trafic en clair n’est envoyé directement.

Une page dans le navigateur n’a pas besoin de savoir où se trouvent les services : sous chaque domaine d’application, la passerelle prend en charge `/kapi/*` ainsi que des chemins système comme `/1.0/identifiers/*`, `/.well-known/*`, `/sso_*`, `/ndn/*`, `/bucket/*` et `/home/*` ; une requête qui arrive à la passerelle est relayée vers le service système correspondant. Les pages et les interfaces propres à l’application ne doivent donc pas utiliser ces chemins.

Différences entre les deux implémentations : l’`AppClient` TypeScript n’a pas les deux branches « passerelle de l’hôte » et « nœud local » de Rust ; même s’il tourne sur un nœud de la Zone, il passe par le domaine public de la Zone. L’`AppService` TypeScript passe toujours par la NodeGateway, sans connexion directe locale. Le résultat est en général le même, avec un relais de plus.

## Configuration

- Configuration de la Zone : node-daemon la transmet à l’application dans la variable d’environnement `BUCKYOS_ZONE_CONFIG` ; le Runtime s’en sert pour déterminer l’identité de la Zone et son point d’entrée de confiance.
- Paramètres de l’application : stockés dans system-config (la source de vérité KV de la Zone) sous `users/<utilisateur>/apps/<AppId>/settings`, sous forme d’un objet JSON. Dans le navigateur, `<utilisateur>` est l’utilisateur connecté ; dans un service d’application, c’est le propriétaire de l’instance.
  - Rust : `get_my_settings()` lit l’objet entier, `update_my_settings(json_path, value)` en modifie une partie selon un chemin JSON.
  - TypeScript : `getAppSetting(name)` lit une entrée ; `setAppSetting(name, value)` lit l’objet entier, modifie une entrée et réécrit l’objet entier.
  - Cette clé n’existe pas avant la première écriture par l’application. D’ici là, `getAppSetting()` et `setAppSetting()` lèvent tous deux `system_config key not found`, car `setAppSetting()` lit aussi d’abord. La première fois, il faut donc écrire l’objet entier avec `getSystemConfigClient().set(path, JSON.stringify(obj))` ; ensuite seulement on peut lire et écrire entrée par entrée. Si la lecture échoue, utilisez des valeurs par défaut.
  - Une application ne peut lire et écrire que ses propres paramètres ; lire ceux d’une autre application est refusé (`No read permission`). La clé n’est pas supprimée à la désinstallation de l’application.
- Préférences de l’utilisateur : `getUserPreferences()` en TypeScript renvoie le thème, la couleur d’accentuation et la langue choisis par l’utilisateur, ainsi que son profil public ; `onUserPreferencesChanged()` s’abonne aux changements.

Les données volumineuses propres à l’application ne vont pas dans les paramètres : écrivez-les dans le bucket de l’application (l’espace de noms où une application conserve ses objets) ou dans le répertoire de données du conteneur ; voir [Applications web statiques](app-static-web.md) et [Porter une application existante](app-port-existing.md).

## Protocole des variables d’environnement

Les variables d’environnement servent seulement à transmettre de node-daemon à l’application l’identité, les chemins et les adresses qu’un processus doit connaître à son démarrage ; ce n’est pas une configuration persistante. Les applications Docker et les applications de script reçoivent toutes les variables suivantes :

| Variable | Contenu |
| --- | --- |
| `BUCKYOS_APP_ID` | AppId |
| `BUCKYOS_APP_DID` | App DID |
| `BUCKYOS_APP_INSTANCE_ID` | `<AppId>@<propriétaire>` |
| `BUCKYOS_OWNER_USER_ID` | Identifiant d’utilisateur du propriétaire de l’instance |
| `BUCKYOS_DATA_DIR` | Répertoire des données persistantes, de la forme `/opt/buckyos/data/home/<propriétaire>/.local/share/<AppId>` |
| `BUCKYOS_APP_TOKEN` | Assertion de connexion signée par l’appareil, à échanger contre un jeton de session |
| `BUCKYOS_HOST_GATEWAY` | Nom d’hôte qui permet d’atteindre la passerelle de l’hôte depuis le conteneur |
| `BUCKYOS_KEVENT_DAEMON_ADDR` | Entrée de kevent (notification des événements du noyau), `<hôte>:3183` |
| `BUCKYOS_ZONE_CONFIG` | JSON de la configuration de la Zone |
| `BUCKYOS_THIS_DEVICE` | JSON du document d’appareil de ce nœud |

Il y a aussi `app_instance_config`, `BUCKYOS_NODE_SESSION_ID` et `BUCKYOS_INSTANCE_EPOCH`, à usage interne du Runtime et de node-daemon ; les applications ne doivent pas en dépendre.

Les applications de script reçoivent en plus `BUCKYOS_SERVICE_PORT` (le port à écouter), `BUCKYOS_APP_TYPE`, `BUCKYOS_PKG_DIR`, `BUCKYOS_LOG_DIR`, `BUCKYOS_STORAGE_DIR` et d’autres variables, dont le sens est donné dans [Applications de script](app-script-host.md). Les applications qui apportent leur propre image Docker ne reçoivent pas ces variables : le programme écoute simplement le `inner_port` déclaré dans `app.json` ; voir [Porter une application existante](app-port-existing.md).

Variables qu’on peut définir côté client : `BUCKYOS_APPCLIENT_SESSION_TOKEN` (fournit directement un jeton de session), `BUCKYOS_ZONE_HOST` (domaine de la Zone pour le client TypeScript), `BUCKYOS_HOST_GATEWAY` (hôte de la passerelle pour le client Rust). Tous les processus natifs reconnaissent `BUCKYOS_ROOT`, le répertoire d’exécution : `/opt/buckyos` par défaut, `C:\buckyos` sous Windows.

## Initialisation et interfaces courantes

### TypeScript : application web

```ts
import { buckyos } from 'buckyos'

await buckyos.initBuckyOS('hello-web.devtest.bns.did')
const account = await buckyos.getAccountInfo()
if (!account) {
  await buckyos.login()          // redirige vers la page de connexion
} else {
  const settings = buckyos.getSystemConfigClient()
  const files = buckyos.getBucketClient()
}
```

Pour un exemple complet, voir [Applications web statiques](app-static-web.md).

### TypeScript : service d’application

```ts
import { buckyos, RuntimeType, VerifyHubClient } from 'buckyos/node'

const env = process.env
const gateway = env.BUCKYOS_HOST_GATEWAY ?? 'host.docker.internal'

// Échanger l’assertion de connexion injectée par node-daemon contre le jeton de session et le jeton de rafraîchissement de cette instance
const verifyHub = new VerifyHubClient(
  new buckyos.kRPCClient(`http://${gateway}:3180/kapi/verify-hub`),
)
const { session_token, refresh_token } = await verifyHub.loginByJwt({
  jwt: env.BUCKYOS_APP_TOKEN!,
  target: { kind: 'app', app_instance_id: env.BUCKYOS_APP_INSTANCE_ID! },
})

await buckyos.initBuckyOS('', {
  appId: '',                     // l’identité d’un service d’application vient des variables d’environnement
  runtimeType: RuntimeType.AppService,
  zoneHost: '',
  defaultProtocol: 'https://',
  sessionToken: session_token,
  refreshToken: refresh_token,
})
await buckyos.login()            // vérifie le jeton, puis le renouvelle automatiquement
const dataDir = buckyos.getAppDataDir()
```

Si l’on appelle `initBuckyOS()` directement en tant que `AppService` sans échanger d’abord le jeton, le SDK vérifie dès l’initialisation l’assertion de connexion `BUCKYOS_APP_TOKEN` comme s’il s’agissait d’un jeton de session ; cela échoue avec `session token app_instance_id mismatch`, et `login()` n’est jamais atteint. Les exemples côté serveur de [Développer de préférence en TypeScript](typescript-first.md) et de [Applications de script](app-script-host.md) sont écrits de la même façon.

### Rust

En plus de `buckyos-api`, une application Rust dépend de la crate `kRPC` (dans le dépôt `buckyos-base`), qui fournit le type d’erreur `RPCErrors` :

```rust
use buckyos_api::*;
use kRPC::RPCErrors;

async fn start() -> Result<(), RPCErrors> {
    let mut runtime = init_buckyos_api_runtime("", None, BuckyOSRuntimeType::AppService).await?;
    runtime.login().await?;                   // échange BUCKYOS_APP_TOKEN contre un jeton de session
    set_buckyos_api_runtime(runtime)?;        // ne peut être appelé qu’une fois par processus
    let runtime = get_buckyos_api_runtime()?;
    let system_config = runtime.get_system_config_client().await?;
    let data_dir = std::env::var("BUCKYOS_DATA_DIR").unwrap_or_default();
    Ok(())
}
```

`set_buckyos_api_runtime()` enregistre le Runtime comme global au processus et lance la tâche de renouvellement en arrière-plan ; ensuite, on le récupère n’importe où avec `get_buckyos_api_runtime()`. Quand `login()` échoue, il réessaie selon sa politique. Lisez le répertoire de données directement dans `BUCKYOS_DATA_DIR` : pour un service d’application, `get_data_folder()` de Rust renvoie `$BUCKYOS_ROOT/data/<utilisateur>/<AppId>`, et non le répertoire monté par node-daemon.

### Interfaces courantes

| Usage | TypeScript | Rust |
| --- | --- | --- |
| Compte courant et jeton de session | `getAccountInfo()`, `getCurrentIdentity()` | `get_session_token()` |
| system-config | `getSystemConfigClient()` | `get_system_config_client()` |
| Bucket de l’application | `getBucketClient()` | `get_bucket_client()` |
| Gestion des tâches | `getTaskManagerClient()` | `get_task_mgr_client()` |
| Appels d’IA (AICC) | `getAiccClient()` | `get_aicc_client()` |
| Centre de messages | `getMsgCenterClient()` | `get_msg_center_client()` |
| Événements | `getKEventClient()`, `subscribeKEvent()` | `get_kevent_client()` |
| Workflow | `getWorkflowClient()` | `get_workflow_service_client()` |
| Dépôt de paquets | `getRepoClient()` | `get_repo_client()` |
| Vérifier le jeton d’un autre | `getVerifyHubClient().verifyToken()` | `get_verify_hub_client()` |
| Client kRPC de n’importe quel service | `getServiceRpcClient(name)` | `get_zone_service_krpc_client(name)` |
| URL d’un service | `getZoneServiceURL(name)` | `get_zone_service_url(name, https_only)` |

Rust a aussi `get_control_panel_client()`, `get_scheduler_client()`, `get_msg_queue_client()`, `get_opendan_client()`, `get_named_store()`, etc., ainsi que `enforce()`, qui sert aux services système à décider des autorisations. Le client renvoyé par `get_zone_service_krpc_client()` porte un instantané du jeton de session du moment ; les jetons expirent, donc récupérez-le de nouveau avant chaque appel et ne le conservez pas longtemps.

## Implémentation

- `src/kernel/buckyos-api/src/runtime.rs` : `BuckyOSRuntime` en Rust : formes d’exécution, connexion, renouvellement, chemins d’appel, paramètres
- `src/kernel/buckyos-api/src/lib.rs` : `init_buckyos_api_runtime`, `set_buckyos_api_runtime`, `get_buckyos_api_runtime`, noms des variables de jeton de service
- `src/kernel/buckyos-api/src/app_schema.rs` : AppId, AppInstanceId
- `src/kernel/node_daemon/src/app_loader.rs` : variables d’environnement et assertion de connexion injectées dans les applications
- `src/kernel/verify_hub/src/main.rs` : émission et rafraîchissement des jetons, sessions sudo
- `src/kernel/buckyos-api/src/verify_hub_client.rs` : constantes de durée de validité des jetons, `login_by_jwt`
- `src/frame/control_panel/src/app_install_frontdoor.rs` : exigences d’administrateur et de sudo pour les opérations d’installation
- `src/frame/control_panel/src/user_mgr.rs`, `src/frame/control_panel/src/zone_domain.rs` : exigence de sudo pour changer le mot de passe et le domaine de la Zone
- `src/frame/nfs_server/src/access.rs` : exigence de sudo pour accéder aux fichiers de l’hôte
- `src/kernel/sys_config_service/src/main.rs` : exigence de sudo pour `system/buckyos_dev_config`, droits de lecture et d’écriture sur les paramètres des applications
- `src/rootfs/etc/boot_gateway.yaml` : chemins système pris en charge par la passerelle, pose des cookies à `/sso_callback`, vérification de connexion des applications
- `../buckyos-websdk/src/runtime.ts` : initialisation et chemins d’appel TypeScript pour chaque forme d’exécution
- `../buckyos-websdk/src/sdk_core.ts` : `initBuckyOS`, `login`, interfaces des paramètres et des clients
- `../buckyos-websdk/src/browser.ts`, `../buckyos-websdk/src/node.ts` : points d’entrée navigateur et Node.js
- `../buckyos-websdk/src/auth_client.ts` : redirection SSO dans le navigateur
- `../buckyos-websdk/src/verify-hub-client.ts` : `loginByJwt()`, `verifyToken()`
- `src/apps/sys_test/main.ts` : usage réel d’un service d’application qui échange le jeton avant d’initialiser le SDK
- `../buckyos-websdk/src/app_identity.ts` : dérivation de l’AppId à partir du DID
- `../buckyos-websdk/src/user_preferences.ts` : préférences de l’utilisateur
- `../buckyos-websdk/examples/app_service_local_debug.ts` : exemple d’initialisation d’un service d’application

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [buckyos api runtime](../../design/sdk/buckyos-api-runtime.md)
- [Mécanisme de connexion de BuckyOS API Runtime](../../design/sdk/runtime-login.md)
- [buckyos-api-runtime (découverte des services / connexion / choix du chemin d’appel)](../../design/arch/08_api_runtime.md)
- [Protocole des variables d’environnement](../../design/arch/11_env_contract.md)
