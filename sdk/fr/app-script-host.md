<!-- source: sdk/zh_CN/app-script-host.md blob: e23d6b46152940e6fe66c9ead3f11d776fe37e53 -->
# Applications de script

Une application de script est une application exécutée par le runtime de script que fournit le système : vous livrez du code source TypeScript (ou Python), et le système prépare l’environnement d’exécution, démarre le processus et le relance après un plantage, sans que vous ayez à construire vous-même une image de conteneur. Cet article s’adresse aux développeurs qui veulent créer sur BuckyOS des applications dotées d’une logique backend. Après l’avoir lu, vous saurez qui exécute une application de script, dans quel environnement elle tourne, comment son point d’entrée est déterminé, ce que le processus peut voir et atteindre, son cycle de vie et ses journaux, ainsi que toutes les étapes de l’écriture du code jusqu’à l’empaquetage et l’installation.

Si votre application n’a qu’un frontend, voir [Applications web statiques](app-static-web.md) ; si vous avez déjà un programme serveur ou une image Docker, voir [Porter une application existante](app-port-existing.md). Pour une comparaison des types, voir [Types d’applications : lequel développer](app-types.md).

## Vue d’ensemble : comment une application de script se lance

Une application de script est une sorte de `dapp` : son AppDoc (le document de métadonnées de l’application, signé par l’éditeur) contient `dapp` dans `categories`, et le paquet a un sous-paquet nommé `script` qui contient votre code source.

Après l’installation, l’application devient, dans la Zone (un ensemble d’appareils appartenant à l’utilisateur), une instance d’application d’un utilisateur. L’ordonnanceur décide sur quel nœud placer l’instance et de quelle façon l’exécuter ; c’est le chargeur d’applications du node-daemon de ce nœud (le processus de convergence de chaque nœud, qui amène la machine à son état cible) qui la démarre effectivement.

```mermaid
flowchart LR
  A["Installation du .pikg"] --> B["Ordonnanceur : attribue nœud, port, sous-domaine"]
  B --> C["Chargeur d’applications de node-daemon"]
  C -->|Le nœud prend en charge les conteneurs| D["Mode conteneur : exécution dans l’image Worker du système"]
  C -->|Le nœud ne prend pas en charge les conteneurs| E["Mode natif : exécution directe avec le Deno du nœud"]
```

C’est le nœud qui choisit entre les deux façons de s’exécuter ; le développeur n’a pas besoin de choisir et ne le peut pas :

| | Mode conteneur | Mode natif |
| --- | --- | --- |
| Quand | Le nœud a un runtime de conteneurs (cas habituel) | Le nœud n’a pas de runtime de conteneurs, par exemple BuckyOS Desktop Lite (édition de produit `lite`) |
| Exécuté par | L’image Worker du système (`paios/aios`), un conteneur par instance d’application | Le Deno du nœud : `$BUCKYOS_ROOT/libexec/buckyos-tool/runtime/deno` |
| Langages pris en charge | TypeScript / JavaScript (Deno), Python | Uniquement TypeScript / JavaScript (Deno) |
| Droits du processus | Aucune restriction dans le conteneur (`deno run --allow-all`) | Permissions Deno restreintes aux répertoires propres à l’application (voir plus bas) |
| Quelles applications peuvent tourner | Toute application de script installée avec succès | Les applications de script préinstallées dans le manifeste du produit ; sur l’édition Lite, aussi les applications de script de l’utilisateur lui-même |

`$BUCKYOS_ROOT` est le répertoire d’exécution, `/opt/buckyos/` par défaut.

Les limites du mode natif viennent des règles d’admission de l’édition du produit :

- L’édition Lite n’accepte que les applications de script « de l’utilisateur lui-même » : l’`owner` de l’AppDoc doit être l’utilisateur pour qui elle est installée, le paquet ne contient qu’un sous-paquet `script`, et le point d’entrée est un fichier que Deno sait exécuter (`.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs`). Les points d’entrée Python sont refusés.
- Sur les systèmes qui ne sont pas l’édition Lite, les nœuds sans runtime de conteneurs n’exécutent que les applications de script préinstallées dans le manifeste du produit ; les autres applications de script y sont refusées au démarrage.

Pour que votre application fonctionne sur toutes les sortes de nœuds, écrivez-la donc en TypeScript, avec un point d’entrée `.ts`.

## Structure du paquet

Le répertoire de projet d’une application de script :

```
hello-script/
├── dapp_meta/
│   ├── app.json        Métadonnées de l’application (génèrent l’AppDoc)
│   └── pikg.json       Configuration d’empaquetage : de quel répertoire vient le sous-paquet script
└── dist/               Contenu du sous-paquet script, mis tel quel dans le paquet
    ├── main.ts         Point d’entrée
    ├── deno.json       Indique qu’il s’agit d’une application TypeScript ; contient aussi la carte d’import
    └── buckyos_script.json   Facultatif : désigne le point d’entrée
```

`dapp_meta/` peut être généré avec `buckyos pikg init` (voir « De zéro à l’installation » plus bas), après quoi vous ajoutez à la main les points de service.

### app.json

Un `app.json` minimal qui fonctionne :

```json
{
  "schema_version": 1,
  "did": "did:bns:hello-script.alice",
  "name": "hello-script",
  "version": "0.1.0",
  "owner": "did:bns:alice",
  "author": "did:bns:alice",
  "show_name": "hello-script",
  "categories": ["dapp"],
  "permissions": [],
  "selector_type": "single",
  "service_config_tips": {
    "service_endpoints": {
      "www": {
        "protocol": "http",
        "inner_port": 3000,
        "required": true,
        "expose": { "route": { "type": "web" }, "scope": "", "allow_guest": false }
      }
    }
  }
}
```

Points essentiels :

- `service_endpoints` déclare les services que l’application fournit. `www` est le service principal ; quand il n’y a qu’un service, c’est lui le service principal.
- `inner_port` est le port sur lequel l’application écoute dans le conteneur. Le port réellement écouté est celui de la variable d’environnement `BUCKYOS_SERVICE_PORT` (voir plus bas) ; ne le codez pas en dur.
- `expose.route.type: "web"` signifie que le service est offert en HTTPS par la passerelle, sur un sous-domaine : un sous-domaine lui est attribué à l’installation (`web_hosts` dans la sortie de `buckyos app status`, en général le nom de l’application), et les utilisateurs y accèdent par `https://<sous-domaine>.<domaine de la Zone>/`.
- Le `required` du point de service, ainsi que le `scope` et le `allow_guest` de `expose`, doivent être écrits même lorsqu’ils prennent leur valeur par défaut (pour `scope`, écrivez une chaîne vide s’il n’y a pas de portée particulière). Si vous les omettez, l’empaquetage réussit, mais l’installation échoue à la validation sur le contrôle `appdoc_binding`.
- `allow_guest` indique si les invités non connectés peuvent accéder à ce point d’entrée. S’il vaut `false`, la passerelle envoie les requêtes non connectées vers la page de connexion de la Zone.
- `permissions` liste les autorisations système demandées par l’application ; chaque élément est de la forme `{ "scope_path": ..., "required": ..., "exp": ... }`. Pour le modèle d’autorisations, voir [Autorisations et confidentialité](../../doc/fr/permission-and-privacy.md).

Dans `service_config_tips`, on peut aussi demander des buckets (`buckets`), un quota de stockage (`storage_quota_mib`), etc. ; voir `src/apps/sys_test/dapp_meta/app.json`.

### pikg.json

```json
{
  "schema_version": 1,
  "output_dir": "../dapp_dist",
  "pikg_file": "hello-script-0.1.0.pikg",
  "sub_pkgs": {
    "script": { "required": true, "source": { "type": "path", "path": "../dist" } }
  }
}
```

`sub_pkgs.script.source` pointe vers le répertoire source ; à l’empaquetage, tout le répertoire va dans le sous-paquet `script`.

## Comment le point d’entrée est déterminé

Le point d’entrée est recherché dans l’ordre suivant, identique dans les deux modes :

1. L’`entry` de `buckyos_script.json` à la racine du paquet, par exemple `{"entry": "main.ts"}`. Ce doit être un chemin relatif à l’intérieur du paquet, et le fichier doit exister.
2. À défaut, le premier fichier existant parmi les noms candidats. TypeScript : `main.ts`, `start.ts`, `index.ts`, `main.tsx`, `start.tsx`, `index.tsx` ; Python : `main.py`, `start.py`, `__main__.py`. S’il y a un `deno.json` ou un `deno.jsonc`, seuls les candidats TypeScript sont cherchés ; sinon, s’il y a un `pyproject.toml` ou un `requirements.txt`, seuls les candidats Python ; s’il n’y a ni l’un ni l’autre, les deux groupes sont cherchés.

La façon d’exécuter le point d’entrée se décide différemment dans les deux modes :

- Le mode natif se fie à l’extension du point d’entrée : les extensions que Deno sait exécuter sont exécutées avec le Deno du nœud ; les autres (y compris `.py`) ne sont pas exécutées.
- Le mode conteneur détermine le langage d’après les fichiers du paquet, sans regarder l’extension du point d’entrée : un `deno.json` ou un `deno.jsonc` signifie TypeScript ; sinon un `pyproject.toml` ou un `requirements.txt` signifie Python ; sinon il regarde s’il y a des fichiers candidats TypeScript, puis Python. Si le langage ne peut pas être déterminé, le démarrage échoue, par exemple quand `buckyos_script.json` désigne `server.ts` comme point d’entrée alors que le paquet n’a pas de `deno.json`.
  - TypeScript : s’il y a un `deno.json`, il précharge d’abord les dépendances avec `deno cache`, puis lance `deno run --allow-all <point d’entrée>`.
  - Python : il crée un environnement virtuel dans le volume de l’instance (`/opt/buckyos/instance/venv`), réinstalle les dépendances quand `pyproject.toml` ou `requirements.txt` change, puis exécute le point d’entrée avec le `python` de cet environnement.

Une application TypeScript place donc un `deno.json` à la racine du paquet (sans configuration, `{}` suffit), et n’ajoute `buckyos_script.json` que si le point d’entrée ne porte pas l’un des noms candidats.

### Embarquer les dépendances dans le paquet

Le réseau n’est pas toujours disponible au démarrage, et en mode natif le répertoire de cache de Deno est vide au départ. Il vaut mieux mettre les dépendances dans le paquet au moment de la construction : activez `vendor` dans `deno.json`, et `deno cache` place à la construction les dépendances `jsr:` et `npm:` dans le répertoire `vendor/` du paquet.

Pour le SDK TypeScript de BuckyOS (le paquet npm `buckyos`), vous pouvez copier son résultat de construction dans le paquet et le désigner par une carte d’import. Par exemple, copiez le `dist/` du SDK vers `dist/vendor/buckyos/`, et écrivez dans `deno.json` :

```json
{ "imports": { "buckyos/node": "./vendor/buckyos/node.mjs" } }
```

`src/apps/sys_test/` en est un exemple complet : son `prepare.mjs` ne copie que les modules réellement utilisés par le `dist/node.mjs` du SDK, et met les dépendances `jsr:` dans le paquet ; il démarre même sans réseau et avec un cache vide.

## Environnement d’exécution : ce que voit le processus

### Variables d’environnement

Les variables d’identité et d’adresse (`BUCKYOS_APP_ID`, `BUCKYOS_APP_DID`, `BUCKYOS_APP_INSTANCE_ID`, `BUCKYOS_OWNER_USER_ID`, `BUCKYOS_APP_TOKEN`, `BUCKYOS_DATA_DIR`, `BUCKYOS_HOST_GATEWAY`, `BUCKYOS_KEVENT_DAEMON_ADDR`, `BUCKYOS_ZONE_CONFIG`, `BUCKYOS_THIS_DEVICE`) sont les mêmes que pour toutes les applications ; pour leur signification, voir [le protocole des variables d’environnement de BuckyOS Runtime](runtime.md#protocole-des-variables-denvironnement). Les applications de script reçoivent en plus :

| Variable | Signification |
| --- | --- |
| `BUCKYOS_SERVICE_PORT` | Le port sur lequel le service principal doit écouter |
| `BUCKYOS_APP_TYPE` | `script` pour les applications de script |
| `BUCKYOS_PKG_DIR` | Le répertoire du paquet qui contient le point d’entrée |
| `BUCKYOS_LOG_DIR` | Le répertoire où l’application écrit ses propres fichiers journaux |
| `BUCKYOS_STORAGE_DIR` | Le répertoire de stockage propre à cette instance (voir « Répertoires » plus bas) |
| `SCRIPT_APP_ID`, `SCRIPT_PACKAGE_ROOT`, `SCRIPT_DATA_ROOT` | Identifiant de l’application, répertoire du paquet, répertoire de données, pour les anciens scripts |

`BUCKYOS_HOST_GATEWAY` vaut `host.docker.internal` (qui désigne l’hôte) en mode conteneur, et `127.0.0.1` en mode natif.

### Ports et réseau

L’application n’a qu’à écouter sur `BUCKYOS_SERVICE_PORT` sur `0.0.0.0` ; cela vaut pour les deux modes :

- En mode conteneur, c’est l’`inner_port` (par exemple 3000), et l’hôte y fait correspondre le port attribué à l’instance. Cette correspondance porte sur toutes les adresses de l’hôte : les appareils qui peuvent joindre ce nœud peuvent donc accéder directement à l’application par `http://<adresse du nœud>:<port de l’instance>/`, sans passer par le contrôle de connexion de la passerelle. Si les interfaces de l’application ne doivent pas être publiques, vérifiez vous-même les appelants, ou bloquez ces ports avec un pare-feu (pour la plage de ports, voir [Chemins et ports](enterprise/paths-and-ports.md#les-ports-des-applications)).
- En mode natif, c’est directement le port attribué à l’instance. Le chargeur vérifie que l’application est prête par `127.0.0.1:<port>` : si, 120 secondes après le démarrage, elle n’accepte toujours aucune connexion sur ce port, l’état de l’instance signale une erreur `not_listening`.

Ne commencez à écouter qu’une fois l’application prête à traiter des requêtes. Quand un utilisateur ouvre l’application depuis le bureau, celui-ci attend que ce port réponde à une requête HTTP (n’importe quel code d’état convient) avant d’entrer dans l’application, pendant 30 secondes au plus. Si les tâches de démarrage, comme la connexion aux services ou l’initialisation de la base de données, sont faites avant l’écoute, l’utilisateur ne voit pas d’erreur de passerelle ; mais si l’application n’écoute toujours pas après 30 secondes, il voit qu’elle « n’a pas fini de démarrer ».

La passerelle transmet à ce port les requêtes adressées à `https://<sous-domaine>.<domaine de la Zone>/`. L’application n’a pas à gérer elle-même TLS ni les certificats.

Les services système s’atteignent par la NodeGateway du nœud : `http://$BUCKYOS_HOST_GATEWAY:3180/kapi/<nom du service>`. Les services système communiquent entre eux par le protocole kRPC, montés sous `/kapi/<service_name>` ; pour le déroulement, voir [kRPC de bout en bout](../../doc/fr/flow-krpc.md).

### Répertoires

Montages en mode conteneur :

| Chemin dans le conteneur | Emplacement sur l’hôte | Accès | Usage |
| --- | --- | --- | --- |
| `/mnt/buckyos/pkg` | Le paquet installé | Lecture seule | Le contenu d’origine du paquet |
| `/opt/buckyos/instance` | Un volume Docker par instance, `buckyos-instance-<clé d’instance>` | Lecture-écriture | Copie de travail, caches de dépendances (cache Deno, environnement virtuel Python) |
| La valeur de `BUCKYOS_DATA_DIR` (`$BUCKYOS_ROOT/data/home/<owner>/.local/share/<app_id>`) | Le même chemin | Lecture-écriture | Données persistantes |
| `/opt/buckyos/logs` | `$BUCKYOS_ROOT/logs/apps/<clé d’instance>` | Lecture-écriture | Les fichiers journaux propres à l’application |
| `/opt/buckyos/storage` | `$BUCKYOS_ROOT/storage/apps/<clé d’instance>` | Lecture-écriture | Le répertoire de stockage propre à cette instance |
| `/opt/buckyos/etc` | `$BUCKYOS_ROOT/etc` | Lecture seule | Configuration du système |
| `/opt/buckyos/tools` | Le volume des outils d’extension | Lecture seule | Outils d’extension comme ffmpeg et pandoc ; `bin/` est ajouté au `PATH` |

À chaque démarrage, le script d’entrée synchronise `/mnt/buckyos/pkg` vers la copie de travail du volume de l’instance (`/opt/buckyos/bin/<app_id>` pointe vers elle), et le processus s’exécute dans la copie de travail.

N’écrivez les données que dans `BUCKYOS_DATA_DIR` : elles y sont conservées lors des mises à niveau et des redémarrages de l’application. Le contenu du volume de l’instance est un cache et peut être reconstruit. `/opt/buckyos/storage` est le répertoire de stockage propre à cette instance, et non le `storage/` du nœud : on n’y voit ni le NamedStore du nœud ni les autres instances. Choisir de supprimer les données à la désinstallation le supprime aussi. Pour enregistrer des objets, utilisez les services système (par exemple les buckets).

Quand SELinux est activé sur le nœud (par exemple en mode Enforcing, celui de Fedora et de RHEL par défaut), un conteneur ne peut écrire que dans des fichiers étiquetés `container_file_t`. À chaque démarrage du conteneur, Docker donne cette étiquette aux répertoires de l’hôte montés en lecture-écriture dans le tableau ci-dessus (option de montage `z`) ; les fichiers restaurés depuis une sauvegarde ou déplacés depuis ailleurs sont donc eux aussi réétiquetés au démarrage suivant. Les montages en lecture seule gardent leurs étiquettes.

En mode natif, il n’y a pas de montage : le processus voit directement ces répertoires sur le nœud, et les permissions Deno n’ouvrent que :

- le réseau (`--allow-net`) et les variables d’environnement (`--allow-env`) ;
- en lecture : le répertoire du paquet, ainsi que les quatre répertoires ci-dessous ;
- en lecture-écriture : le répertoire de données (`BUCKYOS_DATA_DIR`), le répertoire de cache (`$BUCKYOS_ROOT/data/cache/<owner>/<app_id>`, sous lequel se trouve le cache Deno `DENO_DIR`) le répertoire des journaux (`$BUCKYOS_ROOT/logs/apps/<clé d’instance>`) et le répertoire de stockage (`BUCKYOS_STORAGE_DIR`, `$BUCKYOS_ROOT/storage/apps/<clé d’instance>`).

Le processus ne peut pas lancer de sous-processus, ni voir les autres fichiers du nœud. Les applications de script préinstallées utilisent les autorisations qui leur sont attribuées dans le manifeste du produit.

La « clé d’instance » est la valeur SHA-256 en hexadécimal de l’identifiant d’instance d’application `<AppId>@<propriétaire>` ; vous pouvez la calculer vous-même :

```bash
printf '%s' 'hello-script.alice.bns.did@alice' | sha256sum
```

## Identité et appel des services système

`BUCKYOS_APP_TOKEN` n’est pas un jeton de session, mais une assertion de connexion émise par le nœud. Après le démarrage, l’application l’utilise d’abord pour obtenir auprès de verify-hub (le service de connexion unifiée) un jeton de session et un jeton de rafraîchissement liés à cette instance d’application : appelez `login_by_jwt` sur `http://$BUCKYOS_HOST_GATEWAY:3180/kapi/verify-hub`, avec la cible `{ "kind": "app", "app_instance_id": "<app_id>@<owner>" }`. Le renouvellement est ensuite laissé au SDK.

Avec la version actuelle du SDK TypeScript, il faut d’abord échanger soi-même les jetons, puis passer `sessionToken` et `refreshToken` à `initBuckyOS` : si l’on initialise directement en `AppService`, le SDK vérifie l’assertion de connexion comme un jeton de session et signale une erreur. Pour le code, voir [l’exemple côté serveur de « Développer de préférence en TypeScript »](typescript-first.md#exemple-minimal-le-côté-serveur-dune-application-de-script) ; le `bootstrapSdk` de `src/apps/sys_test/main.ts` procède de la même façon. Les langages sans SDK peuvent appeler directement verify-hub avec le même protocole. Pour les autres usages du SDK, voir [BuckyOS Runtime](runtime.md).

Juste après le démarrage de l’application, la NodeGateway ou verify-hub peuvent ne pas être encore prêts. Réessayez en cas d’échec de connexion et sur 502, 503 et 504 ; pour 401, 403 et les identifiants refusés, signalez directement l’erreur. C’est ce que fait sys_test.

L’application appelle les services système en tant qu’« instance d’application ». Ce qu’elle peut faire dépend des autorisations que le système accorde à cette instance, et ne se confond pas avec ce que peut faire son propriétaire.

## Cycle de vie

- Démarrage : après l’installation, le node-daemon du nœud démarre l’application lors du tour de convergence suivant. node-daemon vérifie périodiquement (un tour toutes les 5 secondes environ) quelles applications doivent tourner sur la machine, et redémarre celles qui sont arrêtées ou sorties.
- Mode conteneur : le conteneur tourne avec `--rm`, sans politique de redémarrage Docker ; quand le processus sort, le conteneur est supprimé avec lui, et node-daemon le recrée.
- Mode natif : si le processus sort dans les 500 millisecondes suivant son démarrage, ce démarrage compte comme un échec, et l’erreur contient les dernières lignes du journal. En cas d’échecs consécutifs, le délai avant la tentative suivante commence à 5 secondes et double, jusqu’à 300 secondes au plus.
- Avant chaque démarrage, le chargeur vérifie de nouveau que la configuration d’exécution est à jour, et que l’édition du produit autorise toujours cette application.
- Opérations manuelles : `buckyos app stop <app>`, `buckyos app start <app>`, `buckyos app restart <app>` ; `buckyos app status <app>` affiche l’état d’exécution, le sous-domaine et les opérations possibles. Pour `<app>`, écrivez l’AppId (comme `hello-script.alice.bns.did`) ou l’App DID ; écrire seulement `hello-script` est compris comme `did:bns:hello-script` et ne trouve rien. Tant que l’opération précédente n’est pas terminée, les nouvelles opérations sont refusées (`APP_MUTATION_IN_PROGRESS`) ; attendez un peu et réessayez.
- Mise à niveau : installez un paquet de version supérieure (`buckyos --yes app install ./hello-script-0.2.0.pikg`). La mise à niveau interrompt le service (`upgrade_interrupts_service` vaut `true` dans la sortie de `app status`), et le répertoire de données est conservé. Les versions ne peuvent que monter : la même version avec un contenu différent, ou une version inférieure, est refusée ; pour revenir à la version précédente, utilisez `buckyos app rollback <app>` (les données ne reviennent pas en arrière).
- Désinstallation : `buckyos --yes app uninstall <app> --data retain|delete` ; `--data` est obligatoire. `delete` supprime le répertoire de données, le répertoire de cache, le répertoire des journaux et le volume de l’instance ; les paramètres de l’application dans system-config (`users/<owner>/apps/<app_id>/settings`) ne sont pas supprimés. Par défaut, la commande attend au plus 30 secondes (modifiable avec `--timeout`) ; quand elle signale `TIMEOUT`, la désinstallation se poursuit en arrière-plan ; vérifiez avec `app status`.

## Journaux

`buckyos log` ne lit que les journaux des services système et ne voit pas ceux des applications. Les journaux des applications sont sur le nœud :

- Mode conteneur : la sortie standard et la sortie d’erreur vont dans le journal du conteneur, que l’on consulte avec `docker logs buckyos-app-<sous-domaine>` (par exemple `docker logs buckyos-app-buckyos-systest`). Les fichiers journaux que l’application écrit elle-même vont dans `BUCKYOS_LOG_DIR` (`/opt/buckyos/logs`), qui correspond sur l’hôte à `$BUCKYOS_ROOT/logs/apps/<clé d’instance>/`.
- Mode natif : la sortie standard et la sortie d’erreur sont écrites dans `$BUCKYOS_ROOT/logs/apps/<clé d’instance>/native.log`. Si ce fichier dépasse 16 Mio au démarrage du processus, l’ancien contenu est déplacé dans `native.log.1`.

## De zéro à l’installation

Les étapes ci-dessous se font sur une machine de développement où la CLI `buckyos` et Deno sont installés. Pour préparer l’environnement de développement et connecter la CLI à une Zone, voir [Mettre en place l’environnement de développement](dev-environment.md).

### 1. Écrire le point d’entrée

`dist/main.ts` :

```ts
const port = Number(Deno.env.get("BUCKYOS_SERVICE_PORT") ?? "3000");
Deno.serve({ hostname: "0.0.0.0", port }, (req) => {
  const url = new URL(req.url);
  return new Response(`hello from ${Deno.env.get("BUCKYOS_APP_ID") ?? "dev"}: ${url.pathname}\n`);
});
```

`dist/buckyos_script.json` :

```json
{ "entry": "main.ts" }
```

### 2. Exécuter en local

```bash
cd dist
deno check main.ts
BUCKYOS_SERVICE_PORT=38517 deno run --allow-net --allow-env main.ts
# Dans un autre terminal
curl http://127.0.0.1:38517/abc      # → hello from dev: /abc
```

En exécution locale, il n’y a pas de variables comme `BUCKYOS_APP_TOKEN` ; le code doit afficher un message clair quand elles manquent.

### 3. Générer les métadonnées et empaqueter

À la racine du projet :

```bash
buckyos --non-interactive pikg init . --name hello-script --owner did:bns:alice --kind script --source ./dist
```

Cette commande génère `dapp_meta/app.json` et `dapp_meta/pikg.json`. Le `service_config_tips` généré est vide ; ajoutez le point de service `www` dans `app.json` comme décrit plus haut. Puis :

```bash
buckyos pikg doctor dapp_meta      # Vérifie les métadonnées et le résultat de construction
buckyos pikg build dapp_meta       # Génère dapp_dist/
buckyos pikg pack dapp_dist        # Empaquette et valide, ce qui donne dapp_dist/hello-script-0.1.0.pikg
buckyos pikg info dapp_dist/hello-script-0.1.0.pikg
```

`pikg info` affiche `app_type: "dapp"`, et `pkg_list.script` vaut `all.script.hello-script.alice.bns.did#0.1.0`. Ces commandes s’exécutent uniquement en local et ne se connectent à aucune Zone ; si la CLI est configurée avec `--profile`, ne le passez pas en les exécutant.

Remplacez `owner` par votre propre DID. Sur l’édition Lite, `owner` doit être l’utilisateur qui installe cette application.

### 4. Installer

Pour la première installation, générez d’abord un plan d’installation, puis installez selon ce plan :

```bash
buckyos app fetch ./dapp_dist/hello-script-0.1.0.pikg --plan ./hello.install-plan.json
buckyos --yes app install ./dapp_dist/hello-script-0.1.0.pikg --plan ./hello.install-plan.json
buckyos app status hello-script.alice.bns.did
```

Avant l’installation, la commande affiche le résultat des vérifications préalables et demande une confirmation ; dans un script, ajoutez `--yes`. Quand `app status` affiche `READY`, ouvrez `https://<sous-domaine>.<domaine de la Zone>/` avec le sous-domaine de `web_hosts`.

Seuls l’administrateur de la Zone ou l’Agent de l’administrateur en mode lecture-écriture peuvent installer des applications. Un administrateur connecté avec une clé privée installe directement ; s’il est connecté par mot de passe, il le saisit une nouvelle fois avant la soumission. Quand le niveau de risque du paquet est élevé (par exemple, paquet non signé ou d’un éditeur inconnu), un Agent ne peut pas l’installer directement : il faut le mot de passe de l’administrateur.

### 5. Déboguer

- Voir l’état : `buckyos app status <app>`.
- Voir les journaux : `docker logs buckyos-app-<sous-domaine>` en mode conteneur, `native.log` en mode natif.
- Après une modification du code : augmentez le numéro de version, réempaquetez, puis mettez à niveau avec `buckyos --yes app install <nouveau .pikg>`. Un contenu modifié sous le même numéro de version est refusé.

L’option `--policy local-developer` de `app install` permet d’écraser une même version, mais elle n’est acceptée que d’une session en ligne de commande que l’administrateur a ouverte avec une clé privée (voir [Mettre en place l’environnement de développement](dev-environment.md)) ; avec une connexion par mot de passe ou une session sudo du panneau de configuration, elle est refusée avec `POLICY_NOT_ALLOWED`. Sans clé privée, augmentez le numéro de version.

Une référence plus complète est l’application intégrée `buckyos-systest` (source `src/apps/sys_test/`) : c’est une application de script qui se connecte en tant qu’AppService avec le SDK, fournit des interfaces sous `/sdk/appservice/` dans son backend, et livre avec le paquet une page frontend construite dans `web/`.

## Implémentation

- `src/kernel/node_daemon/src/app_loader.rs` : le chargeur d’applications, qui choisit le mode d’exécution ; le conteneur Worker du mode conteneur (montages, variables d’environnement, correspondance de ports), et le démarrage de Deno, les variables d’environnement et les autorisations du mode natif
- `src/kernel/node_daemon/src/native_app.rs` : démarrage, arrêt, vérification de disponibilité, temporisation après échec et rotation des journaux des processus natifs
- `src/kernel/node_daemon/src/run_item.rs` : la convergence des éléments d’exécution par node-daemon (déploiement et démarrage s’ils n’existent pas, démarrage s’ils sont arrêtés)
- `src/kernel/node_daemon/src/node_daemon.rs` : la boucle de convergence de node-daemon
- `publish/aios/entrypoint.sh` : le point d’entrée de l’image Worker : synchronisation de la copie de travail, détection du langage, recherche du point d’entrée, exécution de Deno ou de Python
- `src/kernel/buckyos-api/src/product.rs` : éditions du produit, règles d’admission, `buckyos_script.json` et candidats de point d’entrée, interpréteur du point d’entrée en mode natif
- `src/kernel/buckyos-api/src/app_identity.rs` : AppId, AppInstanceId et clé d’instance (`runtime_key`)
- `src/kernel/buckyos-api/src/app_doc.rs` : les champs d’AppDoc, de `service_endpoints` et d’`expose`
- `src/kernel/buckyos-api/src/pikg_trust.rs` : niveau de risque des paquets, règles de version (mise à niveau, même version, rétrogradation)
- `src/frame/control_panel/src/app_install_driver.rs` : les validations à l’installation (`appdoc_binding`, etc.)
- `src/product/full.json`, `src/product/lite.json` : les manifestes des deux éditions du produit
- `src/kernel/scheduler/src/app.rs` : le mode d’exécution d’une application de script (conteneur ou natif)
- `src/kernel/scheduler/src/install_plan_executor.rs` : attribution du sous-domaine à l’installation
- `src/frame/control_panel/src/app_install_frontdoor.rs` : qui peut installer, restrictions liées à sudo et aux Agents, `--policy` accepté seulement d’une session en ligne de commande que l’administrateur a ouverte avec une clé privée
- `src/apps/sys_test/` : l’exemple intégré d’application de script (connexion AppService, empaquetage, dépendances embarquées)
- `test/app_installer_test/pikg_samples/script-host/` : un exemple minimal d’application de script en Python
- `../buckyos-websdk/src/runtime.ts` : le runtime AppService du SDK (variables d’environnement d’identité, adresses des services, vérification des jetons)
- `../buckyos-websdk/cli/modules/pikg.ts` : la commande `buckyos pikg` (`--kind script`)
- `../buckyos-websdk/cli/modules/app.ts` : la commande `buckyos app` (fetch, install, status, restart, rollback, uninstall, etc.)

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Rust App Loader](../../design/app_service/rust_app_loader.md)
- [Types de paquets PIKG](../../design/pikg/types.md)
- [Configuration des paquets d’application](../../design/sdk/app-package-config.md)
- [Prise en main du développement d’applications](../../design/sdk/app-dev-quickstart.md)
