<!-- source: sdk/zh_CN/typescript-first.md blob: b8650ec6e2ce4dc72031e22e4b4504d27b389cf2 -->
# Développer de préférence en TypeScript

Les applications BuckyOS peuvent être développées dans de nombreux langages : une application Docker peut contenir un programme écrit dans n’importe quel langage, et la plupart des services système sont écrits en Rust. Mais aux développeurs tiers, nous recommandons TypeScript en priorité. Cet article explique pourquoi, puis donne des exemples minimaux, de l’installation du SDK jusqu’à la connexion et à l’appel des services système, et explique enfin les différences entre le navigateur et le côté serveur, ainsi que les cas où il faut utiliser Rust. Après l’avoir lu, vous saurez appeler les services système de la Zone avec le SDK depuis des pages web et des applications de script.

## Pourquoi TypeScript

### Le SDK et la ligne de commande ont le même code source

Le paquet npm `buckyos` contient à la fois le SDK et l’outil en ligne de commande `buckyos`. Les modules de la ligne de commande (`cli/modules/` de buckyos-websdk) sont écrits avec ce même SDK, importé depuis `buckyos/node`. Le `$BUCKYOS_ROOT/bin/buckyos` livré avec un système installé (`$BUCKYOS_ROOT` est le répertoire d’exécution, `/opt/buckyos/` par défaut) exécute ce même code source, avec le Deno fourni par le système ; quand vous utilisez `npx buckyos` dans un projet, c’est Node.js qui l’exécute.

Cela apporte deux avantages :

- Tout ce que la ligne de commande sait faire, votre code peut le faire aussi par le SDK ; il n’y a pas d’interface interne réservée à la ligne de commande.
- Le code source de la ligne de commande est un ensemble d’exemples tout prêts. Pour savoir comment appeler une opération, lisez le code source du module correspondant, ou affichez son schéma JSON complet avec `buckyos command describe <module> <commande>`.

### Le même code tourne dans le navigateur, Deno et Node.js

Le SDK est construit séparément pour chaque environnement d’exécution : l’importer dans un navigateur donne la version navigateur, l’importer dans Node.js ou Deno donne la version serveur. À l’initialisation, le SDK détermine lui-même dans quel environnement d’exécution il se trouve, et choisit en conséquence la méthode de connexion et les adresses des services système (voir « Environnements d’exécution » plus bas).

Partout où BuckyOS doit exécuter du TypeScript, il y a déjà un runtime :

- Les pages web, y compris les applications web statiques et les contrôles HTML d’AiWorkspace, s’exécutent dans le navigateur.
- Les applications de script sont exécutées par Deno : sur un nœud doté d’un runtime de conteneurs, dans l’image Worker du système ; sur un nœud qui n’en a pas, directement avec le Deno du nœud, auquel cas seuls TypeScript et JavaScript sont pris en charge.
- La ligne de commande et les outils d’Agent sont exécutés par Deno.

Une application écrite en TypeScript fonctionne donc aussi sur les éditions de BuckyOS sans runtime de conteneurs, sans environnement d’exécution supplémentaire à préparer.

### Les Agents peuvent le lire et s’en servir comme base

Les outils que BuckyOS écrit pour les Agents sont eux aussi, en principe, écrits en TypeScript sur ce SDK, et distribués avec le système sous forme de code source :

- `$BUCKYOS_ROOT/libexec/buckyos-tool/` contient le code source TypeScript de la ligne de commande et le résultat de construction du SDK ; ce dernier inclut les déclarations de types et des source maps qui contiennent le code source. Les conteneurs des Agents montent ces fichiers en lecture seule.
- `$BUCKYOS_ROOT/libexec/buckyos-agent/` contient les outils propres aux Agents, comme la génération d’images ou le traitement des médias, tous en code source TypeScript exécuté par Deno.

En lisant ce code, les Agents apprennent à appeler le système, et peuvent en combiner les éléments pour créer de nouveaux outils. Si votre application est elle aussi écrite en TypeScript avec le même SDK, un Agent qui lit votre code et écrit des compétences ou des outils pour votre application a affaire au même ensemble d’interfaces.

### xllm a un runtime TypeScript

xllm est la couche de BuckyOS qui appelle les LLM et construit leur contexte. `buckyos/xllm` dans le SDK en est l’implémentation TypeScript : une page web peut exécuter dans sa propre page une boucle d’Agent dotée d’outils, les outils étant des fonctions JavaScript de la page, et les appels de modèle passant par l’AICC de la Zone (AI Compute Center, le point d’entrée unifié des appels d’IA de la Zone), avec la session de l’utilisateur courant. Les versions TypeScript et Rust utilisent le même format d’enregistrement des exécutions, et un ensemble commun de vecteurs de test garantit la cohérence de leur comportement ; l’hôte Deno fourni par `buckyos/xllm/deno` peut poursuivre l’exécution de tâches laissées par la version Rust.

Le cœur n’utilise que des API standard du Web comme `fetch`, `AbortController` et `TextEncoder`, si bien que le même code tourne dans les pages, les Web Workers, Node.js et Deno.

## Démarrer

### Installation

```bash
npm install buckyos
```

La version actuelle est 0.7.x et nécessite Node.js 22.13 ou plus récent. Le SDK évolue vite ; figez la version avec un fichier de verrouillage comme `package-lock.json`. Aucune installation globale n’est nécessaire : `npx buckyos --help` utilise la ligne de commande de votre projet.

Dans Deno, importez avec un spécificateur npm, par exemple dans `deno.json` :

```json
{
  "imports": {
    "buckyos/node": "npm:buckyos@^0.7/node"
  }
}
```

Une application de script n’a pas forcément accès au réseau au démarrage ; mieux vaut livrer le SDK avec le paquet : copiez le résultat de construction du SDK dans le paquet et faites pointer la carte d’import vers les fichiers du paquet ; voir [Applications de script : embarquer les dépendances dans le paquet](app-script-host.md#embarquer-les-dépendances-dans-le-paquet).

### Chemins d’import

| Chemin d’import | Usage |
| --- | --- |
| `buckyos` | Choisi automatiquement selon l’environnement : la version navigateur dans un navigateur, la version serveur dans Node.js et Deno |
| `buckyos/browser` | Utiliser explicitement la version navigateur |
| `buckyos/node` | Utiliser explicitement la version serveur (Node.js, Deno) |
| `buckyos/xllm` | Le runtime TypeScript de xllm |
| `buckyos/xllm/deno` | L’hôte Deno de xllm ; n’entre pas dans les bundles pour navigateur |
| `buckyos/aiws_ext` | Vérification et empaquetage des contrôles d’extension AiWorkspace |
| `buckyos/app-frame` | Les messages entre la page d’une application et l’hôte qui la contient (fenêtre du Desktop, client mobile), par exemple pour la barre de titre et les boîtes de dialogue système |
| `buckyos/open-app` | Les demandes d’ouverture d’une application, et les règles pour ouvrir une nouvelle fenêtre ou basculer vers une fenêtre déjà ouverte |

Pour les autres chemins d’import (`buckyos/nfsp`, `buckyos/content`, `buckyos/transfer`, `buckyos/provision`, etc.), voir `doc/modules/` dans le dépôt du SDK.

### Exemple minimal : page web

Voici le point d’entrée d’une application web statique. Si l’utilisateur n’est pas connecté, il l’envoie vers la page de connexion de la Zone ; une fois connecté, il lit l’utilisateur courant et ses préférences :

```ts
import { buckyos } from 'buckyos/browser'

// L’AppId de l’application : l’App DID did:bns:notes.alice s’écrit notes.alice.bns.did
const APP_ID = 'notes.alice.bns.did'

async function start(): Promise<void> {
  await buckyos.initBuckyOS(APP_ID)

  const account = await buckyos.getAccountInfo()
  if (!account) {
    // La fenêtre courante va vers la page de connexion de la Zone ; après la connexion, elle revient ici et la page se recharge
    await buckyos.loginByBrowserSSO()
    return
  }

  // Le thème, la langue et le profil public de l’utilisateur, fournis par le service control-panel
  const prefs = await buckyos.getUserPreferences()
  document.body.textContent = `${account.user_id} · ${prefs.locale ?? ''} · ${prefs.theme ?? ''}`
}

void start()
```

Quelques remarques :

- L’argument de `initBuckyOS` est l’AppId de l’application, qui doit correspondre à l’application installée. Le cookie de session est émis par instance d’application, et la passerelle comme les services système s’en servent pour savoir « quelle application, quel utilisateur ».
- La page de connexion est à `sys.<domaine de la Zone>/login`. L’application n’a pas besoin de son propre écran de connexion, et ne voit jamais le mot de passe de l’utilisateur.
- Les services système sont montés sous `/kapi/<nom du service>`, de même origine que la page ; les appels depuis le navigateur ne font donc pas intervenir de requêtes entre origines.

### Appeler n’importe quel service système

Le SDK fournit des clients typés pour les services système les plus courants, par exemple `getAiccClient()`, `getAiWorkspaceClient()`, `getMsgCenterClient()`, `getTaskManagerClient()` et `getSystemConfigClient()`. Pour les méthodes qui n’ont pas de client dédié, utilisez le client kRPC générique :

```ts
import { buckyos } from 'buckyos/browser'

export async function readPreferences(): Promise<unknown> {
  const rpc = buckyos.getServiceRpcClient('control-panel')
  return await rpc.call('user.preferences.get', {})
}
```

kRPC est le protocole RPC entre services système : un HTTP POST vers `/kapi/<nom du service>`, dont le corps est le JSON `{ "method": ..., "params": ..., "sys": [numéro de séquence, jeton de session] }`. Le SDK remplit le numéro de séquence et le jeton de session ; côté serveur, il renouvelle aussi périodiquement la session auprès de verify-hub. Les langages sans SDK peuvent envoyer directement des requêtes dans ce format.

### Exemple minimal : le côté serveur d’une application de script

Le processus d’une application de script est démarré par node-daemon. Le point d’entrée ci-dessous se connecte, puis fournit un service HTTP :

```ts
import { buckyos, RuntimeType, VerifyHubClient } from 'buckyos/node'

// node-daemon injecte des variables d’environnement d’identité au démarrage du processus. BUCKYOS_APP_TOKEN est une assertion de connexion ;
// on l’échange d’abord auprès du verify-hub de la passerelle de ce nœud contre le jeton de session et le jeton de rafraîchissement de cette instance d’application
const env = (name: string) => Deno.env.get(name) ?? ''
const gateway = env('BUCKYOS_HOST_GATEWAY') || 'host.docker.internal'
const verifyHub = new VerifyHubClient(new buckyos.kRPCClient(`http://${gateway}:3180/kapi/verify-hub`))
const tokens = await verifyHub.loginByJwt({
  jwt: env('BUCKYOS_APP_TOKEN'),
  target: { kind: 'app', app_instance_id: env('BUCKYOS_APP_INSTANCE_ID') },
})
await buckyos.initBuckyOS('', {
  appId: '', zoneHost: '', defaultProtocol: 'https://', // L’identité est lue dans les variables d’environnement
  runtimeType: RuntimeType.AppService,
  sessionToken: tokens.session_token,
  refreshToken: tokens.refresh_token,
})
await buckyos.login() // Ensuite, le SDK renouvelle automatiquement

const port = Number(env('BUCKYOS_SERVICE_PORT') || '3000')
Deno.serve({ port }, async () => {
  // Les paramètres de cette instance d’application, stockés dans system-config sous users/<propriétaire>/apps/<AppId>/settings
  const settingsKey = `users/${env('BUCKYOS_OWNER_USER_ID')}/apps/${buckyos.getAppId()}/settings`
  await buckyos.getSystemConfigClient().set(settingsKey, JSON.stringify({ last_visit: new Date().toISOString() }))
  return Response.json({
    app: buckyos.getAppInstanceId(), // <AppId>@<propriétaire>
    dataDir: buckyos.getAppDataDir(), // Le répertoire de données persistantes de l’application, conservé d’une version à l’autre
    lastVisit: await buckyos.getAppSetting('last_visit'),
  })
})
```

Quelques remarques :

- Avec la version actuelle du SDK, l’initialisation en `AppService` exige de lui passer des jetons déjà échangés. Si vous appelez seulement `initBuckyOS()` sans jetons, le SDK vérifie `BUCKYOS_APP_TOKEN` comme s’il s’agissait d’un jeton de session et signale `session token app_instance_id mismatch`.
- Tant que les paramètres n’ont jamais été écrits, `getAppSetting` comme `setAppSetting` échouent faute de pouvoir lire la clé (`setAppSetting` lit d’abord les paramètres existants pour les fusionner) ; c’est pourquoi l’exemple écrit la valeur entière avec le client system-config.
- Le port d’écoute est celui de `BUCKYOS_SERVICE_PORT` ; ne le codez pas en dur. Pour l’empaquetage et l’installation, voir [Applications de script](app-script-host.md).

### Exécuter une boucle d’Agent dans une page web

`buckyos/xllm` permet à une page d’exécuter une boucle d’Agent avec ses propres outils. L’exemple ci-dessous ne donne au modèle qu’un seul outil, et les appels de modèle passent par AICC :

```ts
import { AiccLlmClient, MemoryRunStore, XllmRun, XllmTask, createSiteRuntime } from 'buckyos/xllm'
import { buckyos } from 'buckyos/browser'

let note = ''

// Une scène : le modèle ne peut appeler que les outils listés ici
const runtime = createSiteRuntime({
  scene: 'notes.append',
  origin: location.origin,
  hostname: location.hostname,
  tools: {
    append_note: {
      spec: {
        description: 'Append text to the note',
        args_schema: { type: 'object', properties: { text: { type: 'string' } }, required: ['text'] },
      },
      call: ({ text }) => {
        note += String(text)
        return 'ok'
      },
    },
  },
})

export async function askAgent(input: string): Promise<string> {
  const deps = {
    llm: new AiccLlmClient(buckyos.getAiccClient()), // Utilise la session de l’utilisateur actuellement connecté
    runtime,
    store: new MemoryRunStore(),
    hostPromptSections: 'NONE' as const,
  }
  const task = await XllmTask.prepareHosted(
    { model: 'llm.chat', max_tool_iterations: 4, tools: { enabled: true, tools: [{ name: 'append_note' }] } },
    'notes.append',
    'You help the user keep a note.',
    deps,
  )
  const run = await XllmRun.start(task, deps, { input })
  const outcome = await run.execute()
  return outcome.status
}
```

Ce que l’Agent de la page peut faire est plafonné par ce que le JavaScript de la page peut faire lui-même : il utilise la session de la page et n’a aucune autorisation supplémentaire. La sortie du modèle n’est jamais exécutée comme du code.

## Environnements d’exécution

Le SDK détermine l’environnement d’exécution à l’initialisation : une page de navigateur est `Browser` (`AppRuntime` dans la BuckyOS APP) ; dans Node.js ou Deno, c’est `AppService` (un processus d’application démarré par node-daemon) si la variable d’environnement `BUCKYOS_APP_INSTANCE_ID` est définie, et sinon `AppClient` (un client extérieur à la Zone, comme un outil en ligne de commande). Pour la source de l’identité, les adresses des services système et le renouvellement des jetons dans chaque environnement, voir [BuckyOS Runtime](runtime.md#formes-dexécution).

Les différences à surveiller en écrivant le code :

- N’ont de sens que dans le navigateur : `loginByBrowserSSO()` redirige vers la page de connexion ; `getCurrentIdentity()` et `getUserPreferences()` dépendent de la session de navigateur laissée par la page de connexion, et renvoient côté serveur une identité anonyme ou un résultat vide.
- N’a de sens que dans `AppService` : `getAppDataDir()`, qui renvoie le `BUCKYOS_DATA_DIR` injecté par node-daemon.
- Le côté serveur d’une application n’accède pas aux services système par Internet, mais par la NodeGateway de son nœud : `http://<BUCKYOS_HOST_GATEWAY>:3180/kapi/<nom du service>`.

`AppClient` sert surtout aux outils en ligne de commande ; les applications tierces en ont rarement besoin.

## Quand utiliser Rust

- Les services système et les composants du noyau sont écrits en Rust, avec la crate `buckyos-api` de ce dépôt (`src/kernel/buckyos-api/`). Ses types de runtime correspondent à ceux du SDK TypeScript (`AppClient`, `AppService`, ainsi que `KernelService` et d’autres utilisés par les services système).
- Les couches de runtime comme xllm gardent une implémentation en Rust, et la version TypeScript reste compatible avec elle au niveau du protocole.
- Quand une application tierce a besoin de Rust (ou d’un autre langage), empaquetez-la dans une image Docker ; voir [Porter une application existante](app-port-existing.md). Le conteneur a lui aussi des variables d’environnement comme `BUCKYOS_APP_TOKEN`, et le programme peut appeler directement les services système dans le format kRPC décrit plus haut. Les applications de script ne prennent en charge que TypeScript, JavaScript, et Python en mode conteneur.

Pour le reste, préférez TypeScript : il fonctionne sur toutes les formes de BuckyOS, son SDK est le plus complet, et c’est le plus facile à lire et à réutiliser pour les Agents.

## Implémentation

- buckyos-websdk `package.json` : nom du paquet npm, version, chemins d’export, version de Node.js requise
- buckyos-websdk `src/sdk_core.ts` : l’objet `buckyos`, le choix de la méthode de connexion, les paramètres d’application, les préférences de l’utilisateur
- buckyos-websdk `src/runtime.ts` : détection de l’environnement d’exécution, adresses des services dans chaque environnement, vérification et renouvellement des jetons de session
- buckyos-websdk `src/krpc_client.ts` : le client kRPC
- buckyos-websdk `src/verify-hub-client.ts` : `VerifyHubClient`, échange de jetons avec `loginByJwt`
- buckyos-websdk `src/browser.ts`, `src/node.ts`, `src/index.ts` : points d’entrée des versions navigateur et serveur
- buckyos-websdk `src/xllm/` : le runtime TypeScript de xllm ; `tests/deno/` : tests d’interopérabilité entre l’hôte Deno et la version Rust
- buckyos-websdk `cli/` : la ligne de commande `buckyos` ; `cli/modules/` contient les modules de commandes, `cli/system_launcher.ts` est le point de lancement de la version installée avec le système
- `src/tools/buckyos-agent/` : les outils TypeScript propres aux Agents
- `src/kernel/node_daemon/src/app_loader.rs` : les variables d’environnement injectées dans les processus d’application, et le montage de la ligne de commande et du SDK dans les conteneurs des Agents (`BUCKYOS_TOOL_MOUNT_ENTRIES`)
- `publish/aios/entrypoint.sh` : la façon dont les applications de script s’exécutent dans l’image Worker
- `src/kernel/buckyos-api/src/runtime.rs` : les types de runtime côté Rust
- `src/frame/llm_context/tests/vectors/` : les vecteurs de test partagés par les versions TypeScript et Rust de xllm
- les « principes d’implémentation des outils » dans `AGENTS.md` : les outils d’Agent s’écrivent de préférence en TypeScript

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Le runtime TypeScript de xllm](../../design/llm_context/xllm_ts_runtime.md)
- [Développement d’applications tierces : du serveur HTTP aux tests DV locaux](../../design/sdk/app-dev-quickstart.md)
