<!-- source: sdk/zh_CN/app-static-web.md blob: c5657184dd08dc2284ccf602165d1151f3790fbc -->
# Applications web statiques

Une application web statique n’a que des fichiers front-end, sans processus back-end : la passerelle envoie directement les pages au navigateur, et les pages se connectent et appellent les services système de la Zone par le SDK. Cet article prend l’exemple d’une petite application qui enregistre une note, et va de la création du projet jusqu’à l’empaquetage, l’installation, l’accès, la mise à niveau et la désinstallation. Le lecteur doit savoir écrire des pages web et utiliser npm, et avoir déjà préparé une Zone et la CLI `buckyos` comme décrit dans [Mettre en place l’environnement de développement](dev-environment.md).

## Quand choisir une application web statique

Elle convient quand :

- Toute la logique de l’application peut se faire dans le navigateur, et les données à conserver peuvent être confiées aux services système : fichiers et objets dans le bucket de l’application (l’espace de noms où une application conserve ses objets), paramètres dans system-config, appels d’IA à AICC (l’entrée unique de la Zone pour les appels d’IA).
- Vous voulez que l’application s’installe vite et consomme peu. Une application web statique n’occupe ni processus ni port, et peut être installée même sur les éditions qui n’exécutent pas de conteneurs, comme BuckyOS Desktop Lite.
- Vous voulez un risque faible à l’installation. Une application web statique non signée est évaluée au niveau de risque « Moyen » ; une application avec conteneur, au niveau « Élevé ».

Elle ne convient pas quand il faut un processus résident ou des tâches planifiées, ou quand il faut garder des secrets ou appeler des API externes côté serveur. Dans ce cas, utilisez une [application de script](app-script-host.md), ou empaquetez un programme serveur existant en application avec conteneur comme décrit dans [Porter une application existante](app-port-existing.md). Pour choisir entre les sortes d’applications, voir [Types d’applications : lequel développer](app-types.md).

## Créer le projet

L’exemple est construit avec Vite et n’utilise aucun framework front-end. Avec React ou Vue, c’est pareil, pourvu que le résultat final soit un répertoire de fichiers statiques.

```bash
mkdir hello-web && cd hello-web
npm init -y
npm install buckyos
npm install --save-dev vite
```

`index.html` :

```html
<!doctype html>
<html lang="fr">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>Hello BuckyOS</title>
  </head>
  <body>
    <main id="app">Connexion en cours…</main>
    <script type="module" src="/src/main.js"></script>
  </body>
</html>
```

Le code de la page, `src/main.js`, est donné plus bas dans la section « Se connecter et appeler les services système depuis la page ». Compilez d’abord une fois pour obtenir le répertoire `dist/` :

```bash
npx vite build
```

Puis générez la configuration du paquet avec la CLI :

```bash
npx buckyos --non-interactive pikg init . --name hello-web --owner did:bns:devtest --kind static-web --source ./dist
```

`--owner` est le DID de l’éditeur ; le DID de l’application est formé du nom et de l’éditeur : `did:bns:hello-web.devtest`. Pour tester sur la Zone de développement construite à partir des sources, vous pouvez utiliser `did:bns:devtest` ; pour une vraie publication, remplacez-le par votre propre DID. `--source` désigne le répertoire des produits de compilation. La commande ne génère que deux fichiers, `dapp_meta/app.json` et `dapp_meta/pikg.json`.

## Structure des répertoires

```text
hello-web/
├── index.html
├── src/main.js
├── dist/              produits de compilation, entrée de l’empaquetage
├── dapp_meta/
│   ├── app.json       métadonnées de l’application
│   └── pikg.json      configuration de l’empaquetage
└── dapp_dist/         sortie de l’empaquetage
```

`dapp_meta/` doit être versionné ; `dist/` et `dapp_dist/` sont générés : ajoutez-les à `.gitignore`.

### app.json

Le `app.json` généré par `pikg init`, complété par un nom d’affichage et une déclaration de stockage, constitue tout ce que cet exemple utilise :

```json
{
  "schema_version": 1,
  "did": "did:bns:hello-web.devtest",
  "name": "hello-web",
  "version": "0.1.0",
  "owner": "did:bns:devtest",
  "author": "did:bns:devtest",
  "show_name": "Hello Web",
  "categories": ["web"],
  "permissions": [],
  "selector_type": "static",
  "service_config_tips": {
    "buckets": {
      "notes": { "kind": "data", "data_policy": "app_data" }
    },
    "storage_quota_mib": 64
  }
}
```

- `did`, `name`, `version`, `owner`, `author`, `show_name`, `categories` et `selector_type` sont obligatoires. `categories` à `["web"]` indique une application web statique ; `selector_type` à `static` indique qu’il n’y a pas de processus à exécuter, seulement des fichiers statiques.
- Un champ de premier niveau inconnu fait échouer `pikg build` (`SCHEMA_VALIDATION_FAILED`) ; une faute de frappe dans un nom de champ est ainsi détectée tôt.
- `permissions` déclare les ressources auxquelles l’application doit accéder et qui ne lui appartiennent pas, comme le répertoire personnel de l’utilisateur `user/home`. Si l’application n’utilise que son propre bucket, il n’y a rien à déclarer.
- `service_config_tips.buckets` déclare les buckets de l’application. `kind` à `data` indique des données ordinaires ; `data_policy` détermine combien de temps les données sont conservées : `app_data` désigne les données propres à l’application, qu’on peut choisir de conserver ou de supprimer à la désinstallation. Quand des buckets de classe `app_data` ou `temp` sont déclarés, il faut indiquer `storage_quota_mib`, la limite d’espace totale de ces buckets (en Mio). Les buckets sont créés par le système à leur première utilisation.
- Les informations d’affichage comme l’icône et la description vont dans le champ facultatif `presentation` ; pour ses champs, voir le modèle généré par `pikg init` et le manuel de référence du SDK.

### pikg.json

```json
{
  "schema_version": 1,
  "output_dir": "../dapp_dist",
  "pikg_file": "hello-web-0.1.0.pikg",
  "sub_pkgs": {
    "web": {
      "required": true,
      "source": { "type": "path", "path": "../dist" }
    }
  }
}
```

`sub_pkgs.web` est le sous-paquet web, dont le contenu vient de `../dist`. `pikg_file` est le nom du fichier produit par l’empaquetage ; changez-le en même temps que le numéro de version, sinon le paquet de la nouvelle version garde l’ancien nom.

## Se connecter et appeler les services système depuis la page

```js
import { buckyos, bucket } from 'buckyos'

// L’AppId est dérivé de l’App DID : did:bns:hello-web.devtest → hello-web.devtest.bns.did
const APP_ID = 'hello-web.devtest.bns.did'
const app = document.getElementById('app')

async function start() {
  await buckyos.initBuckyOS(APP_ID)
  const account = await buckyos.getAccountInfo()
  if (!account) {
    app.innerHTML = '<button id="login">Se connecter</button>'
    document.getElementById('login').onclick = () => buckyos.login()
    return
  }

  const prefs = await buckyos.getUserPreferences()
  const notes = buckyos.getBucketClient()
  const bucketId = bucket.userBucketId(APP_ID, account.user_id, 'notes')

  let saved = ''
  try {
    const response = await notes.fetchObject(bucketId, 'note.txt')
    saved = await response.text()
  } catch (error) {
    if (!(error instanceof bucket.BucketError && error.code === 'no_such_key')) throw error
  }

  app.innerHTML = `
    <p>Bonjour, ${account.user_name} (thème : ${prefs.theme ?? 'par défaut'})</p>
    <textarea id="note" rows="6" cols="40"></textarea>
    <button id="save">Enregistrer</button>`
  document.getElementById('note').value = saved
  document.getElementById('save').onclick = async () => {
    const text = document.getElementById('note').value
    await notes.putBytes(bucketId, 'note.txt', text, { contentType: 'text/plain; charset=utf-8' })
  }
}

start().catch((error) => { app.textContent = String(error) })
```

Points essentiels :

- `APP_ID` doit correspondre au `did` de `app.json` : à `did:bns:<nom>` correspond l’AppId `<nom>.bns.did`. On peut aussi le calculer avec `appIdFromDid('did:bns:hello-web.devtest')` du SDK.
- `initBuckyOS()` obtient les informations de la Zone à partir du domaine courant et essaie de récupérer l’état de connexion. Si l’utilisateur n’est pas connecté, `getAccountInfo()` renvoie `null`, et `buckyos.login()` redirige vers la page de connexion de la Zone, qui revient à cette page après la connexion.
- Chaque utilisateur installe sa propre instance de l’application, et les buckets sont eux aussi séparés par utilisateur : `userBucketId(APP_ID, utilisateur, 'notes')` donne `user/hello-web.devtest.bns.did/devtest/notes`. Quand l’objet n’existe pas, `fetchObject()` lève une `BucketError` dont le `code` est `no_such_key`.
- Inutile d’écrire l’adresse des services : dans la page, le SDK utilise le chemin relatif `/kapi/<nom du service>`, que la passerelle relaie vers le service système correspondant. Pour la même raison, ne placez pas les fichiers propres à l’application sous les chemins `/kapi/`, `/sso_*`, `/ndn/`, `/bucket/`, `/home/` et `/.well-known/`, qui sont pris en charge par la passerelle.

Pour le fonctionnement de la connexion, des jetons et des chemins d’appel, voir [BuckyOS Runtime](runtime.md).

## Débogage en local

La session de connexion est liée à l’instance d’application ; la connexion et les appels de services système ne fonctionnent que si la page est ouverte depuis le domaine propre à l’application. Par conséquent :

- Pour travailler seulement sur l’interface et les interactions, vous pouvez lancer un serveur de développement local avec `npx vite`, mais `getAccountInfo()` n’obtient alors aucun compte et les services système ne répondent pas. Regroupez le code qui lit et écrit les données dans un module, et remplacez-le par des données factices pour le débogage local.
- Pour déboguer avec les services système, installez l’application dans la Zone et regardez le résultat : modifiez le code, incrémentez `version`, recompilez, réempaquetez et mettez à niveau avec `app install` (voir « Mise à niveau, retour arrière et désinstallation » plus bas). Les outils de développement du navigateur fonctionnent normalement.

Il n’existe pas pour l’instant de proxy local pour les applications web statiques tierces ; on ne peut pas se connecter à la Zone directement depuis un serveur de développement sur sa machine.

## Empaquetage

```bash
npx vite build
npx buckyos pikg doctor ./dapp_meta
npx buckyos pikg build ./dapp_meta
npx buckyos pikg pack ./dapp_dist
npx buckyos pikg info ./dapp_dist/hello-web-0.1.0.pikg
```

- `pikg doctor` vérifie l’environnement de la CLI, `app.json`, `pikg.json` et les entrées de la compilation ; ne continuez que si `healthy` vaut `true`.
- `pikg build` empaquette `dist/` en `web.tar.gz`, génère le document de métadonnées de l’application `APPDOC.json` ainsi que `PACKAGE_META.json`, et les place dans `dapp_dist/`. Chaque compilation remplace l’ancien contenu de `dapp_dist/`, y compris le `.pikg` de la version précédente ; pour garder un ancien paquet, copiez-le ailleurs d’abord.
- `pikg pack` scelle `dapp_dist/` en un seul fichier `.pikg`.
- `pikg info` vérifie le paquet. En phase de développement, vous devez voir `valid` à `true`, `app_doc_form` à `unsigned` et `app.app_id` à `hello-web.devtest.bns.did`.

Avec la variable d’environnement `SOURCE_DATE_EPOCH` définie, les mêmes entrées produisent le même identifiant d’objet à chaque compilation, ce qui permet de vérifier facilement si deux paquets sont identiques.

Un paquet non signé a le niveau de sécurité « Non signé (développement) » ; la confirmation d’installation affiche le niveau de sécurité et le niveau de risque. Pour le distribuer à d’autres, signez le document de métadonnées du paquet avec `pikg sign <pikg>` ; la signature change l’empreinte du paquet.

## Installer dans la Zone

Seuls les administrateurs de la Zone peuvent installer, mettre à niveau et désinstaller des applications.

Installation depuis le navigateur : ouvrez Desktop (interface web) de la Zone, allez dans « Service d’applications › Ajouter une application », choisissez `hello-web-0.1.0.pikg` sous « Choisissez le package d’application », puis confirmez en suivant les indications. Avant la soumission, Desktop demande de saisir de nouveau le mot de passe pour obtenir une session sudo de courte durée (voir [BuckyOS Runtime](runtime.md)).

Installation avec la CLI : configurez d’abord un profil nommé `dv` et obtenez le fichier de jeton de session `.dv-session-token` comme décrit dans [Mettre en place l’environnement de développement](dev-environment.md). Ce jeton dure au plus 30 minutes ; une fois expiré, les commandes signalent un échec d’authentification, et il suffit d’en obtenir un nouveau.

```bash
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive \
  app fetch ./dapp_dist/hello-web-0.1.0.pikg --plan ./hello-web.install-plan.json
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes --timeout 10m \
  app install ./dapp_dist/hello-web-0.1.0.pikg --plan ./hello-web.install-plan.json
npx buckyos --profile dv --session-token-file ./.dv-session-token \
  app status did:bns:hello-web.devtest
```

La première installation se fait en deux étapes : `app fetch` vérifie le paquet et écrit un plan d’installation (pour quel utilisateur installer, quelles autorisations accorder, les paramètres d’installation, etc.), puis `app install --plan` soumet selon ce plan. Installer sans `--plan` une application qui n’a jamais été installée renvoie `PLAN_REQUIRED`. L’installation est une tâche en arrière-plan, et la CLI n’attend par défaut que 30 secondes, d’où `--timeout 10m` ; après expiration du délai, la tâche continue, et vous pouvez continuer à l’attendre avec `task wait <ID de tâche>`.

`app fetch` génère les paramètres d’installation à partir des valeurs par défaut. Quand les valeurs par défaut ne suffisent pas à former un plan complet, une exécution non interactive renvoie `PLAN_INPUT_REQUIRED`. Écrivez alors ce qui manque dans un fichier JSON, par exemple `{"install_params": {...}}`, passez-le à `app fetch` avec l’option globale `--input <fichier>` (`--input -` lit l’entrée standard), et générez de nouveau le plan. `--input` n’accepte qu’un fichier, pas du JSON écrit directement sur la ligne de commande. Pour la façon d’écrire les paramètres d’installation, voir le montage de répertoires dans [Porter une application existante](app-port-existing.md).

Pour désigner une application, utilisez l’App DID (`did:bns:hello-web.devtest`), l’AppId (`hello-web.devtest.bns.did`) ou l’identifiant d’instance (`hello-web.devtest.bns.did@devtest`). Écrire seulement `hello-web` est interprété comme `did:bns:hello-web` et renvoie `RESOURCE_NOT_FOUND`.

## Adresse d’accès

Chaque instance d’application reçoit un nom d’hôte, et son adresse d’accès est `http(s)://<nom d’hôte>.<domaine de la Zone>`. Sur la Zone de développement construite à partir des sources, cet exemple installé par le propriétaire `devtest` est à `http://hello-web.test.buckyos.io`.

Règles d’attribution des noms d’hôte :

- Par défaut, le nom de l’application, c’est-à-dire le premier segment de l’AppId, `hello-web` ;
- L’instance du propriétaire de la Zone utilise le nom de l’application lui-même ; les instances des autres utilisateurs utilisent `<nom de l’application>-<utilisateur>` ;
- Si le nom est déjà pris, des noms plus longs sont essayés tour à tour, et en dernier recours un suffixe de hachage est ajouté ; des noms comme `www`, `sys`, `homestation`, `share` et `s3` sont réservés au système ;
- L’attribution reste la même après une mise à niveau, et après une désinstallation suivie d’une réinstallation.

Le nom d’hôte effectif est celui de `web_hosts` dans la sortie de `app status`. La passerelle accepte aussi la forme à un seul niveau `<nom d’hôte>-<domaine de la Zone>`.

La passerelle sert les pages directement depuis le répertoire de fichiers du paquet, sans repli de routage pour les applications monopages : visiter un chemin qui n’existe pas (par exemple `/notes/42`) renvoie 404 et ne retombe pas sur `index.html`. Si vous avez besoin d’un routage côté front-end, utilisez un routage par hash (`/#/notes/42`), ou faites correspondre un fichier à chaque route.

### Qui peut l’ouvrir

Les fichiers de page d’une application web statique sont ouverts aux invités par défaut : quiconque connaît l’adresse peut ouvrir la page, mais sans se connecter il n’obtient pas de jeton de session et ne peut pas appeler les services système. Ne mettez donc aucun secret dans les pages, et ne lisez les données sensibles que par les services système.

Le droit de se connecter à cette instance d’application est déterminé par sa disponibilité (« Qui peut l’utiliser ? » dans Desktop). La disponibilité par défaut, écrite à la première installation, n’admet que les invités non connectés, plus le propriétaire lui-même (le propriétaire est toujours admis). Les autres utilisateurs de la Zone peuvent ouvrir la page, mais sont refusés quand ils cliquent pour se connecter. Pour leur permettre de l’utiliser, le propriétaire les ajoute sous « Qui peut l’utiliser ? » pour cette application dans Desktop, ou choisit « Tout le monde, visiteurs compris ». Les changements prennent effet en une demi-minute environ.

Le propriétaire peut aussi passer à « Moi seul » ou à « Personnes ou groupes précis ». Ensuite, les visites non connectées sont redirigées par la passerelle vers `https://sys.<domaine de la Zone>/login`, et reviennent à la page d’origine après la connexion. Cette redirection utilise toujours HTTPS ; le certificat de la Zone de développement construite à partir des sources est émis par une AC de test, et le navigateur signale que le certificat n’est pas fiable : pour un débogage sur votre machine, confirmez et continuez.

Une mise à niveau ne modifie pas la disponibilité de l’application. Après une désinstallation suivie d’une réinstallation, la disponibilité est réinitialisée d’après la déclaration du paquet.

## Mise à niveau, retour arrière et désinstallation

Mise à niveau :

1. Passez `version` de `app.json` à `0.1.1` et `pikg_file` de `pikg.json` à `hello-web-0.1.1.pikg`, sans changer l’App DID ;
2. Refaites `vite build`, `pikg build` et `pikg pack` ;
3. Exécutez `app install` avec le nouveau paquet, sans `--plan` :

```bash
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes --timeout 10m \
  app install ./dapp_dist/hello-web-0.1.1.pikg
```

Ajouter d’abord `--dry-run` permet de confirmer qu’il s’agit bien d’une mise à niveau (`plan_use` vaut `UPGRADE`). Une mise à niveau conserve les réglages d’installation, le nom d’hôte et les données. Si la nouvelle version déclare de nouvelles autorisations, ajoutez `--grant-new-permissions` pour les accorder en même temps.

Règles de version :

- Paquet de même version et de même contenu : considéré comme déjà installé, rien n’est fait ;
- Paquet de même version mais de contenu différent : refusé (`VERSION_REJECTED`). Incrémentez donc le numéro de version à chaque test d’un nouveau paquet ;
- Paquet de version inférieure à la version installée : refusé ; pour revenir en arrière, utilisez `app rollback`.

`app upgrade` cherche les mises à jour dans le catalogue d’applications (en résolvant les versions publiées d’après l’App DID) et n’accepte pas de fichier local ; un paquet de développement local n’a pas de trace de publication et renvoie `TRUST_RESOLUTION_REQUIRED`. Mettez toujours à niveau les paquets locaux avec `app install`.

Retour arrière : `app rollback did:bns:hello-web.devtest` revient à la version d’avant la dernière mise à niveau. Seul le programme revient en arrière, pas les données.

Désinstallation :

```bash
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes \
  app uninstall did:bns:hello-web.devtest --data retain
```

`--data retain` conserve les données de l’application ; `--data delete` supprime aussi les buckets de l’application et ses données sur les nœuds. Les paramètres de l’application (`users/<utilisateur>/apps/<AppId>/settings` dans system-config) ne sont supprimés dans aucun des deux cas, et restent lisibles après réinstallation. Après la désinstallation, l’attribution du nom d’hôte est conservée : une réinstallation retrouve la même adresse.

## Implémentation

- `../buckyos-websdk/cli/modules/pikg.ts` : `pikg init`, `doctor`, `build`, `pack`, `info`, `sign`
- `../buckyos-websdk/src/pikg/appdoc.ts` : validation des champs de `app.json`
- `../buckyos-websdk/cli/modules/app.ts` : `app fetch`, `install`, `status`, `rollback`, `uninstall`, erreurs des règles de version
- `../buckyos-websdk/src/sdk_core.ts`, `../buckyos-websdk/src/runtime.ts` : `initBuckyOS`, `login`, `getAccountInfo`
- `../buckyos-websdk/src/bucket_client.ts` : `getBucketClient`, `userBucketId`
- `../buckyos-websdk/src/user_preferences.ts` : `getUserPreferences`
- `src/frame/control_panel/src/app_install_deployer.rs` : l’entrée `www` ouverte par défaut des applications web statiques ; combinaison des paramètres d’installation en configuration d’exécution
- `src/kernel/buckyos-api/src/app_schema.rs` : attribution des noms d’hôte
- `src/kernel/buckyos-api/src/app_doc.rs` : structure d’AppDoc et de `service_config_tips`
- `src/kernel/scheduler/src/system_config_agent.rs` : entrée de passerelle des applications web statiques (service de répertoire, sans repli de routage)
- `src/kernel/scheduler/src/install_plan_executor.rs` : réservation des noms d’hôte, disponibilité initiale de l’application
- `src/kernel/buckyos-api/src/app_availability.rs` : règles de décision de la disponibilité de l’application
- `src/frame/control_panel/src/app_install_frontdoor.rs` : qui peut installer, `PLAN_REQUIRED`
- `src/rootfs/etc/boot_gateway.yaml` : chemins système pris en charge par la passerelle, vérification de connexion et redirection
- `src/frame/desktop/src/app/app-service/pages/InstallWizard.tsx` : assistant d’installation de Desktop
- `src/frame/desktop/src/app/app-service/availability.ts` : préréglages de « Qui peut l’utiliser ? » dans Desktop
- `src/apps/text_editor/` : une vraie application web statique, qui utilise la connexion, les buckets et les paramètres
- `test/app_installer_test/pikg_samples/static-web/` : le plus petit exemple d’application web statique

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Développement d’applications tierces : du serveur HTTP aux tests DV en local](../../design/sdk/app-dev-quickstart.md)
- [Autorisations, points d’accès et configuration d’exécution des paquets d’applications](../../design/sdk/app-package-config.md)
- [Registre des types PIKG](../../design/pikg/types.md)
