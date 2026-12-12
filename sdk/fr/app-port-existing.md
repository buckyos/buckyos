<!-- source: sdk/zh_CN/app-port-existing.md blob: 21798a029517ae056c1cfbf0b63bd1d06a03baad -->
# Porter une application existante

Beaucoup de programmes serveur auto-hébergés sont déjà publiés sous forme d’images Docker. Pour faire entrer un tel programme dans BuckyOS, il n’est pas nécessaire de le réécrire : il suffit d’écrire les métadonnées de l’application, qui indiquent sur quel port le programme écoute et où vont ses données, puis d’empaqueter l’image en paquet PIKG. Cet article s’adresse aux développeurs qui ont un programme serveur tout prêt et veulent le faire tourner dans une Zone. Il présente les choix et les modifications que demande un portage : configuration du paquet, ports et entrées, répertoires de données et persistance, variables d’environnement, connexion unifiée de la Zone, ainsi qu’empaquetage, installation et mise à niveau. Avant de commencer, préparez une Zone et la CLI `buckyos` comme décrit dans [Mettre en place l’environnement de développement](dev-environment.md).

## À vérifier avant le portage

- La Zone doit pouvoir exécuter des conteneurs. L’édition complète sous Linux le peut ; sous Windows, on peut utiliser WSL containers ; BuckyOS Desktop Lite n’exécute pas de conteneurs et ne peut pas installer ce genre d’application.
- Le programme sert en HTTP. La passerelle relaie les requêtes vers le conteneur d’après le domaine et prend en charge HTTPS ; le programme lui-même peut se contenter de HTTP en clair.
- Chaque utilisateur installe son propre exemplaire. Une même application installée par deux utilisateurs donne deux instances d’application, deux conteneurs et deux jeux de données, sans rien de commun. Les programmes destinés à un usage personnel sont les plus simples à porter ; un programme conçu dès le départ pour plusieurs personnes peut être installé par un utilisateur, qui ajoute ensuite les autres sous « Qui peut l’utiliser ? » de l’application.
- Les conteneurs sont recréés. Chaque fois que node-daemon démarre l’application, il supprime d’abord l’ancien conteneur puis en crée un nouveau à partir de l’image ; c’est le cas au redémarrage comme à la mise à niveau. Tout ce qui est écrit dans le système de fichiers du conteneur hors des répertoires montés est perdu.

```mermaid
flowchart LR
    B[Navigateur] -->|"domaine de l’application"| G[Passerelle]
    G -->|vérification de connexion| G
    G -->|"port du nœud → inner_port du conteneur"| C[Conteneur de l’application]
    C -->|"$BUCKYOS_DATA_DIR"| D[(Répertoire de données sur le nœud)]
    C -.->|"facultatif : kRPC, via la passerelle de l’hôte"| S[Services système]
```

## Exemple : empaqueter une image en application

La suite s’appuie sur l’exemple de test `test/app_installer_test/pikg_samples/docker/` du dépôt. Son image est basée sur busybox et, une fois démarrée, sert une page web sur le port 80 du conteneur.

### 1. Construire l’image sur la machine locale

Créez un répertoire de projet, copiez-y le répertoire `image/` de l’exemple (`Dockerfile` et `entrypoint.sh`), puis construisez l’image :

```bash
mkdir hello-docker && cd hello-docker
npm init -y && npm install buckyos
cp -r <dépôt buckyos>/test/app_installer_test/pikg_samples/docker/image ./image
docker build -t local/hello-docker:0.1.0-amd64 ./image
```

L’image doit exister sur la machine locale. `buckyos pikg` ne lit que les images locales et ne tire rien d’un registre d’images ; à l’installation, l’image est transmise à la Zone avec le paquet et le nœud la charge depuis le paquet, si bien que la Zone n’a besoin d’accéder à aucun registre d’images non plus. Utilisez une étiquette différente pour chaque version.

### 2. Générer la configuration du paquet

```bash
npx buckyos --non-interactive pikg init . --name hello-docker --owner did:bns:devtest \
  --kind docker --source local/hello-docker:0.1.0-amd64
```

`--source` est le nom de l’image locale. `pikg init` lit l’architecture de l’image et génère le sous-paquet correspondant : `amd64_docker_image` pour une image x86_64, `aarch64_docker_image` pour une image ARM64. Le `dapp_meta/pikg.json` généré :

```json
{
  "schema_version": 1,
  "output_dir": "../dapp_dist",
  "pikg_file": "hello-docker-0.1.0.pikg",
  "sub_pkgs": {
    "amd64_docker_image": {
      "selector": { "os": "linux", "arch": "x86_64" },
      "required": true,
      "source": { "type": "docker-image", "image": "local/hello-docker:0.1.0-amd64" }
    }
  }
}
```

Pour prendre en charge les deux architectures, construisez deux images et ajoutez un `aarch64_docker_image` dans `sub_pkgs`, avec `arch` à `aarch64` dans son `selector`. Chaque nœud choisit le sous-paquet de sa propre architecture ; s’il n’y en a pas pour son architecture, l’application ne peut pas démarrer sur ce nœud. Pour construire une image x86_64 sur un Mac Apple Silicon, ajoutez `--platform linux/amd64` à `docker build`.

### 3. Déclarer l’entrée du service

Dans le `app.json` généré par `pikg init`, `service_config_tips` est vide ; il faut y ajouter l’entrée du service :

```json
{
  "schema_version": 1,
  "did": "did:bns:hello-docker.devtest",
  "name": "hello-docker",
  "version": "0.1.0",
  "owner": "did:bns:devtest",
  "author": "did:bns:devtest",
  "show_name": "Hello Docker",
  "categories": ["dapp"],
  "permissions": [],
  "selector_type": "single",
  "service_config_tips": {
    "service_endpoints": {
      "www": {
        "protocol": "http",
        "inner_port": 80,
        "required": true,
        "expose": { "route": { "type": "web" }, "scope": "", "allow_guest": false }
      }
    }
  }
}
```

`categories` à `["dapp"]` indique une application avec processus de service ; `selector_type` à `single` indique qu’un seul exemplaire de l’instance d’application s’exécute. Le `required` de l’entrée, ainsi que `scope` et `allow_guest` dans `expose`, doivent être écrits même s’ils prennent leur valeur par défaut ; sans portée particulière, écrivez une chaîne vide pour `scope`. Si on les omet, `pikg build` passe, mais l’installation échoue à l’étape de vérification avec `appdoc_binding` (`VERIFICATION_FAILED`).

### 4. Vérifier et empaqueter

```bash
npx buckyos pikg doctor ./dapp_meta
npx buckyos pikg build ./dapp_meta
npx buckyos pikg pack ./dapp_dist
npx buckyos pikg info ./dapp_dist/hello-docker-0.1.0.pikg
```

`pikg build` exporte l’image d’après son identifiant d’image, la compresse en `amd64_docker_image.tar.gz`, et inscrit le nom et l’empreinte de l’image dans le document de métadonnées de l’application `APPDOC.json`. `pikg info` doit afficher `valid` à `true` et `app.app_type` à `dapp`. Cet exemple donne un paquet d’environ 3 Mo ; la taille du paquet est à peu près celle de l’image compressée.

## Points clés de la configuration du paquet

Les champs de premier niveau de `app.json` sont fixes ; un champ inconnu fait signaler `SCHEMA_VALIDATION_FAILED` par `pikg build`. En revanche, les clés inconnues à l’intérieur de `service_config_tips` ne provoquent pas d’erreur et sont simplement ignorées : écrire par exemple `env` ou `ports` n’a aucun effet. Une fois le fichier écrit, vérifiez-le d’après cet article et `APPDOC.json`.

Les clés de `service_config_tips` utiles pour un portage :

| Clé | Rôle |
| --- | --- |
| `service_endpoints` | Entrées du service : protocole, port dans le conteneur, mode d’exposition |
| `local_cache_mount_points` | Répertoires de cache qui doivent être accessibles en écriture, mais dont la perte n’a pas d’importance |
| `data_mount_points`, `external_mount_points` | Dossiers de la Zone à monter dans le conteneur, choisis par l’utilisateur à l’installation |
| `buckets`, `storage_quota_mib` | Buckets de l’application (espaces de noms où une application conserve ses objets) et limite d’espace |
| `container_param` | Paramètres ajoutés pour le runtime de conteneurs |

`permissions` déclare les ressources auxquelles l’application doit accéder et qui ne lui appartiennent pas, comme le répertoire personnel de l’utilisateur. Si l’application n’utilise que son propre répertoire de données, il n’y a rien à déclarer.

## Ports et entrées

`service_endpoints.www.inner_port` est le port sur lequel le programme écoute dans le conteneur. Le programme doit écouter sur `0.0.0.0`, pas seulement sur `127.0.0.1`, sinon le mappage de port ne peut pas l’atteindre.

Les ports du nœud sont attribués par l’ordonnanceur, vous n’avez pas à vous en occuper : le port du nœud pour l’entrée `www` est `10000 + 16 × index d’application` (l’index est attribué à l’installation ; règles complètes dans [Chemins et ports](enterprise/paths-and-ports.md)). node-daemon démarre le conteneur avec `-p <port du nœud>:<inner_port>`, et la passerelle relaie les requêtes pour `<nom d’hôte>.<domaine de la Zone>` vers le port du nœud. Les noms d’hôte sont attribués selon les mêmes règles que pour les applications web statiques : par défaut le nom de l’application, et `<nom de l’application>-<utilisateur>` pour les utilisateurs autres que le propriétaire de la Zone ; `web_hosts` dans la sortie de `app status` fait foi. Voir [Applications web statiques](app-static-web.md).

Seule une entrée nommée `www` reçoit un domaine. Pour une entrée d’un autre nom, le port du nœud est simplement égal à `inner_port`, ce qui peut entrer en conflit avec d’autres programmes, et il n’y a pas de domaine. Une application a donc intérêt à n’avoir qu’une seule entrée HTTP, nommée `www`.

Sous chaque domaine d’application, la passerelle prend en charge une série de chemins système : `/kapi/`, `/sso_callback`, `/sso_refresh`, `/sso_logout`, `/sso/oauth/`, `/sso/did_start`, `/sso/did_callback`, `/1.0/identifiers/`, `/.well-known/`, `/ndm/`, `/ndn/`, `/s3/`, `/bucket/`, `/nfs/v1/`, `/home/`. Ces requêtes n’arrivent jamais au conteneur. Si les pages et les interfaces propres au programme utilisent ces chemins, il faut les modifier. La passerelle ajoute `X-Forwarded-Proto` et `X-Forwarded-Host` aux requêtes qu’elle relaie ; le programme doit les lire quand il génère des adresses absolues.

> **Prévu :** `expose.route` accepte aussi `{"type": "port", "preferred_port": ...}`, qui signifie ouvrir directement un port vers l’extérieur, pour des protocoles autres que HTTP. Cette déclaration passe la validation, mais l’ordonnanceur et la passerelle ne la traitent pas encore.

## Répertoires de données et persistance

Au démarrage du conteneur, node-daemon monte ces répertoires :

| Chemin dans le conteneur | Chemin sur le nœud | Droits | Description |
| --- | --- | --- | --- |
| `$BUCKYOS_DATA_DIR` | `$BUCKYOS_ROOT/data/home/<utilisateur>/.local/share/<AppId>` | Lecture-écriture | Données persistantes de l’application, conservées aux redémarrages et aux mises à niveau |
| `/tmp` | `/tmp/buckyos/<utilisateur>/<AppId>` | Lecture-écriture | Fichiers temporaires |
| `/opt/buckyos/etc` | `$BUCKYOS_ROOT/etc` | Lecture seule | Configuration du système |
| Chemins déclarés dans `local_cache_mount_points` | Sous `/tmp/buckyos/<utilisateur>/<AppId>/` | Lecture-écriture | Cache |

Dans le conteneur, `$BUCKYOS_DATA_DIR` a une valeur de la forme `/opt/buckyos/data/home/devtest/.local/share/hello-docker.devtest.bns.did`, qui varie selon l’utilisateur qui installe ; le programme doit donc la lire dans la variable d’environnement, sans la coder en dur. Beaucoup de programmes codent en dur leur répertoire de données sous la forme d’un chemin comme `/data`, ou le reçoivent par un argument de ligne de commande. Dans ce cas, ajoutez à l’image un script de démarrage qui fait le lien :

```sh
#!/bin/sh
set -eu
mkdir -p "$BUCKYOS_DATA_DIR"
exec /usr/local/bin/myserver --data-dir "$BUCKYOS_DATA_DIR" --listen 0.0.0.0:8080
```

Les répertoires du tableau ci-dessus montés en lecture-écriture sont eux-mêmes rendus accessibles en écriture à tous ; un programme que l’image exécute sous un utilisateur non root peut donc y écrire.

Quand SELinux est activé sur le nœud (par exemple en mode Enforcing, celui de Fedora et de RHEL par défaut), un conteneur ne peut écrire que dans des fichiers étiquetés `container_file_t`. À chaque démarrage du conteneur, Docker donne cette étiquette aux répertoires de l’hôte montés en lecture-écriture dans le tableau ci-dessus (option de montage `z` ; plusieurs conteneurs peuvent partager un même répertoire) ; les fichiers restaurés depuis une sauvegarde ou déplacés depuis ailleurs sont donc eux aussi réétiquetés au démarrage suivant. Les montages en lecture seule gardent leurs étiquettes.

Un répertoire de cache se déclare ainsi ; la valeur `null` indique qu’il n’y a pas de description supplémentaire :

```json
"local_cache_mount_points": { "/var/cache/myserver": null }
```

À la désinstallation, `app uninstall --data retain` conserve les données de l’application, et `--data delete` supprime le répertoire correspondant à `$BUCKYOS_DATA_DIR` ainsi que le répertoire temporaire.

### Monter des dossiers existants de la Zone

`data_mount_points` et `external_mount_points` servent à monter dans le conteneur des dossiers qui existent déjà dans la Zone (par exemple la photothèque de l’utilisateur). Les deux champs sont traités de la même façon ; ils ne diffèrent que par l’accès proposé par défaut dans l’écran d’installation du bureau : quand la déclaration n’indique pas `access`, le premier est en lecture-écriture et le second en lecture seule. `app.json` ne déclare que le chemin dans le conteneur. C’est un chemin Linux : il commence par `/` et ne peut contenir ni `.`, ni `..`, ni `\`, ni `:`. Écrivez-le ainsi aussi quand le nœud tourne sous Windows ou macOS :

```json
"data_mount_points": { "/mnt/photos": null }
```

Déclarer ne veut pas dire monter. Monter ou non, et quel dossier, est décidé à l’installation ; si rien n’est indiqué, rien n’est monté. Pour une installation depuis le bureau, l’écran d’installation propose un interrupteur pour chaque chemin déclaré ; l’activer demande à l’utilisateur de choisir un dossier de la Zone. Pour une installation avec la CLI, écrivez le choix dans un fichier JSON :

```json
{
  "install_params": {
    "data_mount_points": {
      "/mnt/photos": { "target_path": "cyfs:///home/devtest/photos", "access": "read_only" }
    }
  }
}
```

Puis passez-le à `app fetch` avec l’option globale `--input` ; le plan d’installation généré inclut alors ce montage :

```bash
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --input ./install-input.json \
  app fetch ./dapp_dist/hello-docker-0.1.0.pikg --plan ./hello-docker.install-plan.json
```

- Le chemin dans le conteneur indiqué dans les paramètres d’installation doit avoir été déclaré dans `app.json` ; sinon le `config` du plan vaut `NOT_READY`, avec le message `unknown mount point`.
- `target_path` est l’adresse d’un dossier de la Zone, écrite `cyfs:///<chemin>`, où `<chemin>` est le chemin du dossier dans le système de fichiers de la Zone : le dossier `photos` du répertoire personnel de devtest est `/home/devtest/photos`. Ce n’est pas un chemin disque du nœud, il est donc le même quel que soit le système d’exploitation du nœud ; pour la même raison, il ne peut désigner que des fichiers de cette Zone, ni des répertoires système comme `$BUCKYOS_ROOT/etc`, ni une autre Zone. S’il est mal écrit, le `config` du plan vaut `NOT_READY`.
- Si le dossier n’existe pas, il est créé au démarrage du conteneur ; pour un montage en lecture-écriture, le nouveau dossier est rendu accessible en écriture à tous. Les permissions d’un dossier existant ne sont pas modifiées : pour qu’un programme que l’image exécute sous un utilisateur non root puisse y écrire, il faut que le dossier le permette déjà.
- Si le dossier se trouve sur un disque ou un partage réseau monté dans « Fichiers », le conteneur monte ce disque ou ce partage ; tant qu’il est hors ligne, le conteneur ne peut pas démarrer, et le message d’erreur indique que ce dossier n’est pas disponible pour le moment.
- Quand SELinux est activé sur le nœud, les dossiers montés en lecture-écriture reçoivent l’étiquette `container_file_t`, comme les répertoires du tableau ci-dessus ; ceux en lecture seule ne sont pas modifiés. Quand un dossier ne se trouve pas réellement sous `$BUCKYOS_ROOT/data` (par exemple, il est sur un disque monté dans « Fichiers »), son étiquette est gérée par l’utilisateur et n’est pas modifiée. Le conteneur peut alors y écrire ou non selon son étiquette actuelle ; si ce n’est pas `container_file_t`, node-daemon écrit dans son journal, au démarrage du conteneur, un avertissement qui désigne ce montage.
- `access` est obligatoire et vaut `read_only` ou `read_write`.
- Les mises à niveau reprennent les paramètres d’installation précédents, et les montages restent les mêmes. À la désinstallation, ces dossiers ne sont pas supprimés, quelle que soit l’option `--data` choisie.

## Variables d’environnement

Le conteneur reçoit un ensemble de variables d’identité, décrites en détail dans [BuckyOS Runtime](runtime.md). Celles qu’on utilise couramment pour un portage :

| Variable | Usage |
| --- | --- |
| `BUCKYOS_DATA_DIR` | Répertoire des données persistantes |
| `BUCKYOS_APP_INSTANCE_ID` | Identifiant de cette instance, `<AppId>@<utilisateur>` |
| `BUCKYOS_OWNER_USER_ID` | L’utilisateur qui a installé cette instance |
| `BUCKYOS_HOST_GATEWAY` | Nom d’hôte qui permet d’atteindre la passerelle de l’hôte depuis le conteneur (`host.docker.internal` sous Docker) |
| `BUCKYOS_APP_TOKEN` | Assertion de connexion à échanger contre un jeton de session ; le SDK s’en sert pour appeler les services système |

Les variables d’environnement dont le programme a lui-même besoin (adresse de la base de données, interrupteurs de fonctions, etc.) vont dans le `ENV` de l’image, ou sont définies dans le script de démarrage. `container_param` peut aussi passer `-e KEY=VALUE` : la valeur est découpée en arguments, ajoutés tels quels après les arguments du runtime de conteneurs et avant le nom de l’image. Mais la page de confirmation d’installation présente `container_param` à part comme élément de risque, et Windows WSL containers ne prend pas forcément en charge les arguments propres à Docker ; ce qui peut aller dans l’image ne doit pas passer par lui.

> **Prévu :** `service_config_tips.bash_envs` et `start_param` peuvent être écrits dans le paquet, mais node-daemon ne les transmet pas encore au conteneur ; ne comptez pas dessus.

Les images basées sur Alpine (musl) ne peuvent pas résoudre l’adresse de l’hôte `host.wslc.internal` sous Windows WSL containers. Pour une application qui appelle les services système et doit aussi prendre en charge Windows, utilisez une image de base fondée sur glibc.

## Connexion unifiée de la Zone

La méthode la plus simple ne demande aucune modification du code : mettez `allow_guest` de l’entrée `www` à `false`. Seuls les utilisateurs connectés à la Zone et compris dans la disponibilité de cette application peuvent alors l’ouvrir ; les requêtes non connectées sont redirigées par la passerelle vers `https://sys.<domaine de la Zone>/login`, et reviennent à la page d’origine après la connexion. `allow_guest` ne détermine que la disponibilité de l’application à la première installation : avec `false`, seul le propriétaire peut l’utiliser ; avec `true`, les invités non connectés sont admis en plus. Le propriétaire peut ensuite, sous « Qui peut l’utiliser ? » de cette application dans Desktop, passer à « Moi seul », « Personnes ou groupes précis » ou « Tout le monde, visiteurs compris », et une mise à niveau n’écrase pas ce choix. Pour la façon dont la disponibilité est décidée, voir « Qui peut l’ouvrir » dans [Applications web statiques](app-static-web.md).

Le système de comptes d’origine du programme est toujours là, et l’utilisateur devra peut-être se connecter une seconde fois. Pour une instance à usage personnel, on se contente souvent de créer un seul compte administrateur, ou de désactiver la connexion propre au programme.

Pour utiliser directement l’identité d’utilisateur de la Zone, il faut modifier un peu de code. Le cookie de session `buckyos_session_token`, vérifié par la passerelle, arrive au conteneur avec la requête ; c’est un JWT émis par verify-hub (le service de connexion unifiée et d’émission des jetons de session), dont le champ `sub` est l’identifiant de l’utilisateur. Le cookie du jeton de rafraîchissement `buckyos_refresh_token` est relayé lui aussi ; le programme ne doit ni journaliser ni relayer ces deux cookies. La passerelle n’ajoute aucun autre en-tête de requête indiquant l’identité de l’utilisateur.

Sous Linux, les ports des conteneurs sont mappés sur toutes les interfaces réseau du nœud (`0.0.0.0`) ; une machine du réseau local peut donc contourner la passerelle, accéder directement à ce port et forger un cookie. Le back-end ne doit donc pas se contenter d’analyser le cookie : il doit le faire vérifier par verify-hub. Initialisez d’abord le Runtime comme dans « TypeScript : service d’application » de [BuckyOS Runtime](runtime.md), puis :

```ts
import { buckyos, parseSessionTokenClaims } from 'buckyos/node'

async function currentUser(sessionToken: string): Promise<string | null> {
  try {
    await buckyos.getVerifyHubClient().verifyToken({
      session_token: sessionToken,
      expected_target: { kind: 'app', app_instance_id: process.env.BUCKYOS_APP_INSTANCE_ID! },
    })
  } catch {
    return null // signature invalide, jeton expiré, ou jeton qui n’a pas été émis pour cette instance
  }
  return parseSessionTokenClaims(sessionToken)?.sub ?? null
}
```

`verifyToken()` renvoie `true` quand la vérification réussit et lève une exception quand elle échoue ; elle ne renvoie jamais `false`. `expected_target` garantit que le jeton a été émis pour cette instance d’application : les jetons du même utilisateur pour d’autres applications ou pour le panneau de configuration sont refusés.

## Installation, mise à niveau et désinstallation

Les commandes d’installation, d’accès, de mise à niveau, de retour arrière et de désinstallation sont les mêmes que pour les applications web statiques ; voir [Applications web statiques](app-static-web.md). La première installation se fait de même : d’abord `app fetch` pour générer le plan (avec `--input` s’il faut monter des répertoires), puis `app install --plan` :

```bash
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes --timeout 10m \
  app install ./dapp_dist/hello-docker-0.1.0.pikg --plan ./hello-docker.install-plan.json
```

Ce qui diffère des applications web statiques :

- L’installation doit charger l’image sur le nœud et démarrer le conteneur, ce qui est plus lent que pour une application web statique ; ajoutez `--timeout 10m` à la CLI. Le conteneur s’appelle `buckyos-app-<nom d’hôte>`.
- Une application avec conteneur non signée est évaluée au niveau de risque « Élevé », et la page de confirmation d’installation liste des éléments de risque comme « Exécute ses propres programmes sur vos appareils » ; si `container_param` est utilisé, il s’y ajoute un élément « Paramètres du conteneur ».
- Pour une mise à niveau, changez ensemble `version` de `app.json`, l’étiquette de l’image, ainsi que `source.image` et `pikg_file` de `pikg.json` :

```bash
docker build -t local/hello-docker:0.1.1-amd64 ./image
# modifier version dans app.json, source.image et pikg_file dans pikg.json
npx buckyos pikg build ./dapp_meta
npx buckyos pikg pack ./dapp_dist
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes --timeout 10m \
  app install ./dapp_dist/hello-docker-0.1.1.pikg
```

La mise à niveau recrée le conteneur avec la nouvelle image ; les données de `$BUCKYOS_DATA_DIR` et les paramètres d’installation sont conservés, et l’application est brièvement indisponible pendant l’opération. Si la nouvelle version doit migrer un format de données, le programme s’en charge lui-même au démarrage ; `app rollback` recrée le conteneur avec l’image de la version précédente : seul le programme revient en arrière, pas les données. À la désinstallation, le nœud supprime l’image de la version courante.

Pour diagnostiquer un problème, consultez sur le nœud la sortie du conteneur avec `docker logs buckyos-app-<nom d’hôte>` ; les journaux des services système se trouvent sous `$BUCKYOS_ROOT/logs`.

## Implémentation

- `../buckyos-websdk/cli/modules/pikg.ts` : `pikg init --kind docker`, vérification et export des images
- `../buckyos-websdk/src/pikg/appdoc.ts` : validation de `app.json` et de `service_config_tips`, correspondance entre sous-paquets et architectures
- `src/kernel/buckyos-api/src/app_doc.rs` : AppDoc, `ServiceConfigTips`, déclaration des points de montage
- `src/kernel/buckyos-api/src/app_install.rs` : paramètres d’installation `InstallParams`
- `src/kernel/buckyos-api/src/app_mgr.rs` : configuration d’exécution `ServiceSpecConfig`
- `src/kernel/buckyos-api/src/pikg_trust.rs` : niveaux de sécurité, niveaux de risque et éléments de risque
- `src/frame/control_panel/src/app_install_deployer.rs` : combinaison des déclarations et des paramètres d’installation en configuration d’exécution
- `src/kernel/scheduler/src/scheduler.rs` : attribution des ports des instances
- `src/kernel/scheduler/src/install_plan_executor.rs` : noms d’hôte et disponibilité initiale de l’application
- `src/kernel/scheduler/src/system_config_agent.rs` : entrées de passerelle des domaines d’applications
- `src/kernel/buckyos-api/src/app_availability.rs` : règles de décision de la disponibilité de l’application
- `src/frame/control_panel/src/app_install_driver.rs` : vérifications avant installation (`appdoc_binding`, etc.)
- `src/kernel/node_daemon/src/app_loader.rs` : chargement des images, arguments de `docker run`, montages et vérification des chemins, variables d’environnement, nettoyage à la désinstallation
- `src/rootfs/etc/boot_gateway.yaml` : chemins système, vérification de connexion, en-têtes de relais
- `src/kernel/verify_hub/src/main.rs` : `verify_token`
- `../buckyos-websdk/src/verify-hub-client.ts` : `verifyToken()`
- `../buckyos-websdk/cli/core/app.ts` : lecture de l’option globale `--input`
- `test/app_installer_test/pikg_samples/docker/` : l’exemple utilisé dans cet article

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Autorisations, points d’accès et configuration d’exécution des paquets d’applications](../../design/sdk/app-package-config.md)
- [Développement d’applications tierces : du serveur HTTP aux tests DV en local](../../design/sdk/app-dev-quickstart.md)
- [Registre des types PIKG](../../design/pikg/types.md)
- [Les chemins (Path) dans BuckyOS](../../design/path_usage.md)
- [Protocole des variables d’environnement](../../design/arch/11_env_contract.md)
