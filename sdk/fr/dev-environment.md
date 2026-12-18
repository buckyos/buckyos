<!-- source: sdk/zh_CN/dev-environment.md blob: ee1c03b7bcaff35e084698850d6fca86428ce6b2 -->
# Mettre en place l’environnement de développement

Cet article explique comment préparer l’environnement de développement de BuckyOS. Il s’adresse à deux sortes de lecteurs. Les premiers sont les développeurs d’applications tierces : ils ont besoin d’une Zone où installer des applications, de l’outil en ligne de commande `buckyos` et du SDK. Les seconds sont les contributeurs de BuckyOS : ils compilent, installent et font tourner une Zone de développement à partir des sources. Après l’avoir lu, vous saurez quoi installer sur chaque plateforme, quelle commande sert à compiler, démarrer, vérifier et arrêter le système, et quelles commandes effacent la configuration et les données.

## Choisir d’abord une voie

Les applications BuckyOS sont installées et s’exécutent dans une Zone. Une Zone est un cloud logique qui appartient à un utilisateur : un ensemble d’appareils appartenant au même propriétaire. La plus petite Zone ne compte qu’un appareil, qui est aussi l’OOD (Owner Online Device, le nœud qui héberge les services centraux comme system-config et l’ordonnanceur).

| Ce que vous voulez faire | Ce qu’il faut préparer |
| --- | --- |
| Développer des applications | Une Zone dont vous êtes administrateur ; la CLI `buckyos` ; le SDK (paquet npm `buckyos`) |
| Modifier BuckyOS lui-même | La chaîne de compilation complète ; une Zone de développement compilée et démarrée à partir des sources |

Pour développer seulement des applications, il n’est pas nécessaire de compiler BuckyOS à partir des sources. Mais porter une application Docker demande une Zone capable d’exécuter des conteneurs : tenez-en compte en choisissant la Zone.

## Préparer une Zone où installer des applications

### BuckyOS Desktop

BuckyOS Desktop est une application de bureau installée sur Mac ou sur Windows. Elle est à elle seule une Zone à un seul nœud. Le programme d’installation se télécharge sur la page des versions de BuckyOS. Une fois l’application installée et activée, ouvrez Desktop (interface web), le bureau BuckyOS dans le navigateur, qui est aussi le panneau de configuration. Allez dans « Service d’applications › Ajouter une application », puis, sous « Choisissez le package d’application », choisissez un fichier `.pikg` pour installer l’application ; vous pouvez aussi y glisser le fichier. Ouvrir un fichier `.pikg` dans « Fichiers » fait aussi apparaître la boîte de dialogue d’installation.

BuckyOS Desktop Lite n’exécute pas de conteneurs. On ne peut y ajouter que des applications web statiques et des applications de script écrites par vous-même et exécutées avec Deno ; les applications Docker, les applications de script en Python et les applications de script écrites par d’autres ne sont pas prises en charge.

### Zone de développement à partir des sources

Une Zone démarrée à partir des sources sur une machine de développement Linux est la plus adaptée au débogage. Démarrée avec le groupe de configuration `dev`, elle n’a pas besoin d’être activée à la main, et elle a les valeurs prédéfinies suivantes :

| Élément | Valeur |
| --- | --- |
| Domaine de la Zone | `test.buckyos.io` |
| Propriétaire | `devtest` |
| Mot de passe | `bucky2025` |

Le DNS public résout `test.buckyos.io` et `*.test.buckyos.io` vers `127.0.0.1`. Dans le navigateur de la machine de développement, il suffit donc d’ouvrir `http://test.buckyos.io` pour accéder au bureau, et les applications installées sont accessibles à `http://<nom de l’application>.test.buckyos.io`, sans modifier hosts. Quand la Zone tourne dans une machine virtuelle, accédez-y depuis la machine virtuelle, ou configurez vous-même la résolution de noms et la redirection sur l’hôte.

Les étapes de mise en place sont décrites plus bas, dans « Construire BuckyOS à partir des sources ».

### Une Zone existante

Toute Zone dont vous êtes administrateur peut servir aux tests, car seuls les administrateurs de la Zone peuvent installer des applications. Évitez de déboguer sur la Zone que vous utilisez tous les jours : les paquets en cours de développement ne sont pas signés, et leur niveau de sécurité à l’installation est « Non signé (développement) ».

## Installer la CLI et le SDK

La CLI `buckyos` et le SDK TypeScript se trouvent dans le même paquet npm, `buckyos`. La CLI sert à initialiser des projets d’application, à compiler et empaqueter des PIKG (le format de paquet de BuckyOS, fichiers `.pikg`), ainsi qu’à installer et gérer les applications ; le SDK est la bibliothèque que le code de l’application `import`.

Installez-le dans le projet de votre application :

```bash
npm install buckyos
npx buckyos --version
```

Cette étape demande Node.js 22.13 ou une version ultérieure. Un nœud où BuckyOS est installé possède aussi une CLI fournie avec le système, dans `$BUCKYOS_ROOT/bin/buckyos` (par défaut `/opt/buckyos/bin/buckyos`). Elle embarque son propre runtime Deno et ne dépend pas de Node.js ; sa version suit celle du système et peut être légèrement en retard sur la dernière version publiée sur npm.

Les commandes de la CLI sont organisées en modules ; `buckyos --help` les liste tous. Voici les plus utilisés pour développer des applications :

| Module | Rôle |
| --- | --- |
| `pikg` | `init` génère la configuration du paquet, `doctor` vérifie l’environnement et la configuration, `build` et `pack` empaquettent, `info` affiche un paquet, `sign` le signe |
| `app` | Cycle de vie des applications : `fetch`, `install`, `status`, `list`, `uninstall`, `rollback`, etc. |
| `auth` | `whoami` affiche l’identité courante |
| `config` | Gère les profils, c’est-à-dire à quelle Zone se connecter et avec quel protocole |
| `task` | `task wait <id>` continue d’attendre une tâche en arrière-plan |

La sortie est en JSON par défaut ; ajoutez `--output table` ou `--output text` pour un format plus lisible. Le délai d’attente par défaut est de 30 secondes ; pour les opérations lentes comme l’installation d’une application Docker, ajoutez `--timeout 10m`. Les options globales comme `--profile`, `--output`, `--timeout` et `--input` doivent être placées avant le nom du module ; placées après la commande, elles provoquent `UNKNOWN_OPTION`.

### Connecter la CLI à une Zone

La CLI doit savoir à quelle Zone se connecter et sous quelle identité. La Zone est indiquée dans un profil. Les fichiers de profil se trouvent dans `~/.buckyos_tool/profiles/` ; la variable d’environnement `BUCKYOS_TOOL_CONFIG_DIR` permet de changer de répertoire. `config set --profile-name` ne crée pas de fichier de profil : créez-en d’abord un vide.

```bash
mkdir -p ~/.buckyos_tool/profiles
[ -f ~/.buckyos_tool/profiles/dv.json ] || echo '{"schema_version":1}' > ~/.buckyos_tool/profiles/dv.json
npx buckyos config set zone --value test.buckyos.io --profile-name dv
npx buckyos config set default_protocol --value http:// --profile-name dv
```

Par défaut, la CLI se connecte à la Zone en HTTPS. Le certificat de la Zone de développement construite à partir des sources est émis par une AC de test à laquelle le système ne fait pas confiance ; il faut donc régler le protocole par défaut sur `http://`. Sinon, les requêtes échouent avec `SERVICE_UNAVAILABLE`.

L’identité est choisie dans l’ordre suivant ; la première trouvée est utilisée :

1. L’option de ligne de commande `--session-token` ;
2. La variable d’environnement `BUCKYOS_APPCLIENT_SESSION_TOKEN` ;
3. L’option de ligne de commande `--session-token-file` ;
4. Le fichier d’identité indiqué par `--identity` ou dans le profil ;
5. Un fichier d’identité trouvé sur la machine : l’identité d’utilisateur sous `~/.buckyos`, ou, quand la CLI tourne sur un nœud, l’identité d’appareil du nœud lui-même. L’identité d’appareil doit être confirmée dans le terminal ; en exécution non interactive, ajoutez `--yes`. Elle convient aux requêtes en lecture seule ;
6. Quand le mode développeur de la Zone est activé, l’identité de développeur sous `~/.buckycli` ;
7. La connexion interactive par mot de passe, qui donne une session ordinaire du panneau de configuration.

Quand aucun des six premiers points ne s’applique et que l’exécution est non interactive, la commande renvoie `AUTH_REQUIRED`.

Notez que le point 2 passe avant le point 3 : quand `BUCKYOS_APPCLIENT_SESSION_TOKEN` est défini, `--session-token-file` n’a aucun effet.

### Se connecter avec une clé privée

Sur votre propre machine de développement, la connexion par clé privée est recommandée. La clé privée se trouve sous le répertoire personnel de l’utilisateur courant. `<nom de répertoire du DID>` se déduit du DID : par exemple, `did:bns:alice` donne `alice.bns.did`, et `did:web:example.com` donne `example.com` :

```text
~/.buckyos/local/identity/<nom de répertoire du DID>/did.json
~/.buckyos/security/<nom de répertoire du DID>/authentication.private.pem
```

- Dans `did.json`, `id` est votre DID et `name` votre nom d’utilisateur dans la Zone ; les deux sont obligatoires.
- La clé privée est une clé Ed25519 au format PEM PKCS#8 et doit correspondre à la clé publique enregistrée dans la Zone. Rendez-la lisible par vous seul : `chmod 700 ~/.buckyos/security`, et `chmod 600` sur le fichier de la clé privée.
- La clé privée ne signe que sur cette machine ; ce qui est envoyé à la Zone est une assertion de connexion valable 60 secondes et utilisable une seule fois. Ne copiez pas la clé privée sur un serveur partagé, un OOD ou une CI.
- L’horloge de cette machine doit être juste. Si elle retarde de plus de deux minutes sur la Zone, l’assertion de connexion a déjà expiré à son arrivée et la connexion est refusée.

```bash
npx buckyos --profile dv --identity alice auth whoami
```

La commande doit afficher `principal_kind` à `user`, `appid` à `buckycli` et `auth_method` à `assertion`. Une session obtenue ainsi ne dure que 180 secondes et ne peut pas être rafraîchie ; la CLI se reconnecte avec la même clé privée avant l’expiration, donc les commandes longues et le mode interactif `--cli` ne sont pas affectés. Si la reconnexion échoue, la commande s’arrête là ; elle ne passe pas à un autre compte.

Un administrateur connecté avec une clé privée n’a pas de mot de passe à saisir pour installer. Les deux opérations suivantes ne sont d’ailleurs possibles qu’avec ce type de session ; une session par mot de passe ne le permet pas, même avec sudo :

- `--policy` (par exemple `--policy local-developer`, qui remplace la même version par un nouveau contenu pendant le développement) ;
- `aiws library install` (qui installe un paquet aiws directement dans votre propre bibliothèque).

### Se connecter avec un mot de passe

Sans clé privée, la CLI demande le nom d’utilisateur et le mot de passe. Consulter, vérifier avant une installation et les opérations courantes ne demandent pas d’autre confirmation. Pour les opérations qui exigent sudo, comme installer, mettre à niveau ou désinstaller, la CLI redemande le mot de passe au moment de la soumission, et cette confirmation ne vaut que pour cette soumission. On peut aussi installer des paquets locaux et des paquets aiws sans clé privée, avec la commande d’installation ordinaire :

```bash
npx buckyos --profile dv app fetch ./hello.pikg --plan ./hello.json
npx buckyos --profile dv app install ./hello.pikg --plan ./hello.json
```

Chaque commande se connecte séparément. Pour en exécuter plusieurs de suite, entrez en mode interactif avec `npx buckyos --profile dv --cli` : vous ne vous connectez qu’une fois, mais chaque installation demande toujours le mot de passe.

Une identité d’appareil choisie automatiquement sur un nœud peut consulter et vérifier, mais pas installer : les `blockers` du résultat de la vérification contiennent `session_not_allowed`. Un appareil n’a pas de mot de passe ; passez à votre propre identité d’utilisateur.

### Utiliser un mot de passe dans un script

Un script ne peut pas saisir de mot de passe de façon interactive, et `--yes` ne remplace pas le mot de passe : quand une session par mot de passe, en exécution non interactive, rencontre une opération qui exige sudo, la commande renvoie `SUDO_REQUIRED`. Sur la Zone de développement construite à partir des sources, on peut utiliser le mot de passe de l’administrateur prédéfini pour obtenir de verify-hub (le service de connexion unifiée et d’émission des jetons de session) un jeton de session sudo du panneau de configuration, l’enregistrer dans un fichier et le passer à la CLI :

```bash
node --input-type=module <<'JS'
import { writeFileSync } from 'node:fs';
import { buckyos } from 'buckyos/node';
const nonce = Date.now();
const rpc = new buckyos.kRPCClient('http://test.buckyos.io/kapi/verify-hub', null, nonce);
const { session_token } = await rpc.call('sudo_by_password', {
  username: 'devtest', password: buckyos.hashPassword('devtest', 'bucky2025', nonce),
  target: { kind: 'system', service_id: 'control-panel' }, login_nonce: nonce,
  expires_in_secs: 1800,
});
if (!session_token) throw new Error('login failed');
writeFileSync('.dv-session-token', session_token, { mode: 0o600 });
JS
npx buckyos --profile dv --session-token-file ./.dv-session-token auth whoami
```

`auth whoami` ne fait qu’analyser le jeton localement ; il doit renvoyer `principal` à `devtest` et `appid` à `control-panel`. `expires_in_secs` est la durée de validité du jeton, au plus 1800 secondes (30 minutes) ; sans cette option, elle est de 3 minutes. Un jeton de session sudo ne peut pas être rafraîchi : quand il expire, exécutez de nouveau l’extrait ci-dessus. Ajoutez `.dv-session-token` à `.gitignore`. Cette méthode ne convient qu’à une Zone de développement locale ; ne l’utilisez pas sur une Zone qui contient de vraies données.

Ce jeton est une session du panneau de configuration, pas une session ouverte avec une clé privée, d’où quelques limites :

- `app install`, `app uninstall` et les commandes du même genre fonctionnent ;
- avec `--policy`, la commande est refusée avec `POLICY_NOT_ALLOWED` ; incrémentez le numéro de version pour tester un nouveau paquet ;
- `aiws library install` est refusé avec `session_not_allowed` ; utilisez `app install` à la place ;
- une fois le jeton expiré, les commandes renvoient `SESSION_EXPIRED` ; la CLI n’en demande pas un autre à votre place.

Par ailleurs, en exécution non interactive (`--non-interactive`, ou quand l’entrée n’est pas un terminal), toute opération qui demande une confirmation doit recevoir `--yes` : installation, mise à niveau, retour arrière, désinstallation, écrasement d’un fichier de plan d’installation existant, et utilisation de l’identité d’appareil. Sans cette option, la commande renvoie `CONFIRMATION_REQUIRED`.

## Construire BuckyOS à partir des sources

Cette section s’adresse aux contributeurs qui modifient BuckyOS lui-même ; elle convient aussi aux développeurs d’applications qui veulent une Zone de développement complète sous Linux.

### Obtenir les sources

Clonez les deux dépôts suivants dans le même répertoire parent :

```bash
git clone --branch main https://github.com/buckyos/buckyos.git
git clone --branch main https://github.com/buckyos/cyfs-gateway.git
```

cyfs-gateway est le programme de passerelle de BuckyOS ; il se trouve dans un dépôt séparé et se compile séparément. Si vous devez modifier le SDK ou la CLI, clonez aussi `buckyos-websdk` dans le même répertoire parent. Sans ce répertoire, la compilation utilise directement `buckyos@latest` publié sur npm.

### Dépendances

| Dépendance | Rôle |
| --- | --- |
| Rust (stable) | Noyau et services système |
| La chaîne d’outils C/C++ de la plateforme, CMake | Dépendances natives ; libopus, utilisée par AiWorkspace, est compilée à partir des sources |
| Python 3.12+, `uv` | Scripts de compilation et de démarrage. `uv run` prépare automatiquement `buckyos-devkit` d’après le `pyproject.toml` à la racine du dépôt ; inutile de créer un environnement virtuel à la main |
| Node.js, npm, pnpm | Interfaces web et SDK |
| Deno | Paquet de distribution du SDK et de la CLI |
| Docker (sous Windows, WSL containers peut le remplacer) | Exécution des applications en conteneur |

La CI qui compile BuckyOS utilise Node.js 24, pnpm 10.13.1 et Deno 2.9.2 ; en cas de doute sur les versions, installez celles-ci. Le `package.json` de `buckyos-websdk` fixe sa propre version de pnpm dans le champ `packageManager` (actuellement 11.18.0) ; c’est elle qui compte quand vous compilez le SDK à partir des sources.

Le script `devenv.py` à la racine du dépôt installe ces dépendances pour la plateforme courante. Ajoutez d’abord `--dry-run` pour voir les commandes qu’il va exécuter, puis lancez-le pour de bon :

```bash
python3 devenv.py --dry-run
python3 devenv.py
```

Il accepte aussi `--skip-docker` (ne pas installer de runtime de conteneurs), `--skip-cross-tools` (ne pas installer les outils de compilation croisée pour Linux), `--skip-buckyos-dir` (ne pas préparer `/opt/buckyos`) et `--skip-msvc` (ne pas installer Visual Studio Build Tools sous Windows).

Différences entre plateformes :

- Linux : installe les outils de compilation, CMake, OpenSSL, clang et unzip avec le gestionnaire de paquets de la distribution (apt, dnf, yum, pacman ou zypper) ; installe Node.js 24 s’il n’y a pas de Node.js (une version déjà présente n’est pas touchée) ; installe rustup, uv et Deno, et autant que possible Docker ; active pnpm via corepack ; ajoute la cible et la chaîne de compilation croisée musl ; crée `/opt/buckyos` et en donne la propriété à l’utilisateur courant. Pour exécuter Docker sans sudo, ajoutez-vous au groupe docker et reconnectez-vous.
- macOS : installe avec Homebrew `git wget pkgconf cmake openssl@3 python@3.12 node pnpm rustup uv deno`, Docker Desktop et les outils de compilation croisée musl, et prépare `/opt/buckyos`.
- Windows : installe avec winget Git, Python, Node.js LTS, pnpm, rustup, uv, Deno, CMake, Visual Studio 2022 Build Tools et LLVM. Après l’installation, vérifiez que Python est en version 3.12 ou ultérieure. Pour le runtime de conteneurs, WSL est installé par défaut et WSL containers est utilisé ; vous pouvez aussi utiliser Docker Desktop à la place, voir « Windows et WSL containers » plus bas.

Une fois `devenv.py` terminé, ouvrez un nouveau terminal pour les étapes suivantes. Sous Linux, uv et Deno sont installés dans le répertoire personnel de l’utilisateur courant (`~/.local/bin`, `~/.deno/bin`). Les programmes d’installation ajoutent ces deux répertoires aux fichiers de configuration du shell, mais le `PATH` du terminal qui a exécuté `devenv.py` ne change pas, et l’étape suivante y échoue avec `uvx: command not found`. Sous Windows, les logiciels installés par winget ne sont de même trouvés que depuis un nouveau terminal.

### Compiler et installer cyfs-gateway

À partir de la racine du dépôt `buckyos` :

```bash
cd ../cyfs-gateway/src
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-build
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-install --app=cyfs-gateway
cd ../../buckyos/src
```

Compiler seulement le dépôt `buckyos` ne produit pas les exécutables de la passerelle ; cette étape est donc obligatoire la première fois. Répétez-la ensuite quand le code de la passerelle est mis à jour.

`--app=cyfs-gateway` n’installe que la passerelle, dans le répertoire d’exécution (`/opt/buckyos` par défaut). Le dépôt de la passerelle contient aussi `web3-gateway`, utilisé par le SN ; sans `--app`, il est installé lui aussi, dans `/opt/web3-gateway`. Un utilisateur ordinaire ne peut pas créer de répertoire sous `/opt`, et la commande se termine par une `PermissionError`. Une Zone de développement n’en a pas besoin.

### Compiler BuckyOS

Les commandes suivantes s’exécutent dans `buckyos/src` :

```bash
uv run buckyos-build.py
```

`buckyos-build.py` prépare d’abord le paquet de distribution du SDK et de la CLI (qui contient le runtime Deno), puis appelle `buckyos-build` de `buckyos-devkit`. Quand un répertoire `buckyos-websdk` existe au même niveau, le SDK est compilé à partir des sources, et un échec de cette compilation arrête tout, sans repli sur le paquet publié ; sans ce répertoire, `buckyos@latest` est téléchargé depuis npm. N’exécutez pas directement `buckyos-build` du devkit : cela saute l’étape du paquet de distribution, et `start.py` refusera ensuite de démarrer faute de trouver le paquet de distribution dans `rootfs/libexec/buckyos-tool/`.

Les produits de la compilation sont rassemblés dans `src/rootfs`. `buckyos-build.py` ne met pas à jour le système déjà installé ; utilisez `start.py` à l’étape suivante pour copier les produits dans le répertoire d’exécution.

Options de compilation courantes :

| Option | Effet |
| --- | --- |
| `--skip-web` | Saute les modules web ; prépare quand même le SDK et la CLI |
| `-s <module>...` | Ne compile que les modules indiqués (plusieurs possibles) ; les noms de modules viennent de `src/bucky_project.yaml` |
| `amd64`, `aarch64` | Compilation croisée pour les cibles Linux musl |

Quand les sources du SDK sont ailleurs, indiquez leur emplacement avec la variable d’environnement `BUCKYOS_SDK_TOOL_SOURCE`, et Deno avec `BUCKYOS_SDK_TOOL_DENO`. Les compilations de publication utilisent un paquet de distribution précompilé ; dans ce cas, les quatre variables `BUCKYOS_SDK_TOOL_ARTIFACT`, `BUCKYOS_SDK_TOOL_RELEASE_MANIFEST`, `BUCKYOS_SDK_TOOL_SBOM` et `BUCKYOS_SDK_TOOL_DENO` doivent toutes être définies ensemble.

### Premier démarrage : installation à neuf

Les Agents et les applications de script s’exécutent dans l’image de travail `paios/aios`, et BuckyOS ne la télécharge pas de lui-même. Téléchargez-la sur cette machine avant le premier démarrage :

```bash
sudo docker pull paios/aios:latest-amd64     # latest-aarch64 sur ARM64
```

Sous Linux, `node_daemon` s’exécute en tant que root : la télécharger avec `sudo docker` suffit, sans vous ajouter au groupe docker. Sous macOS, démarrez d’abord Docker Desktop et n’écrivez pas `sudo`. Le système démarre aussi sans cette image, mais l’application de script préinstallée et les Agents créés ensuite ne peuvent pas être déployés, et `start.py` affiche à la fin l’image manquante et la commande qui la télécharge. Sautez cette étape quand vous installez l’édition Lite.

```bash
uv run start.py --all
uv run check.py --wait 60
```

Un système qui vient de démarrer met une dizaine de secondes ou plus à lancer ses services ; avec `--wait 60`, la vérification attend jusqu’à 60 secondes.

`--all` est une installation à neuf, pas un redémarrage. Selon `clean_paths` de `src/bucky_project.yaml`, il supprime `etc/`, `logs/`, `local/`, `security/`, `data/var/` et `data/cache/` sous le répertoire d’exécution, recopie tous les modules, puis génère la configuration avec le groupe de configuration `dev`. Les identités, la configuration des appareils et les journaux sont tous recréés, sans sauvegarde. `etc/devenv.json` (les remplacements d’images locaux) est conservé.

`data/` (y compris les fichiers des utilisateurs dans `data/home/` et les données des services dans `data/srv/`) et `storage/` sont conservés par défaut, et les anciennes données passent dans la nouvelle Zone.

Pour partir d’une Zone vide, utilisez `uv run start.py --all --wipe-data`. `--wipe-data` ne s’utilise qu’avec `--all` ou `--reinstall`. **Il supprime définitivement les données de la Zone sur cette machine et les sauvegardes de migration**, et la migration des données est sautée pour ce démarrage.

- Il vide `data/`, `storage/`, l’ancien `var/`, `cache/`, `tmp/`, `bin/applist.json`, `migrate-backups/` et `.node-updater/` sous le répertoire d’exécution. Les bases de données, le WAL, les objets et les blocs de fichiers du Named Store sont tous supprimés. L’installateur remet le `storage/named_store.json` par défaut, et de nouveaux shards sont créés une fois les services démarrés.
- Dans la version en conteneurs, les volumes d’instances d’applications correspondant à `storage/apps/<runtime_key>/` sont supprimés, y compris ceux du mode sans échec. Le volume partagé des outils et les volumes sans répertoire correspondant sont conservés.
- Il ne suit pas les liens symboliques pour supprimer des fichiers externes. Un Named Store configuré séparément hors de ces répertoires et les sauvegardes exportées ailleurs à la main ne sont pas concernés.

Le répertoire d’exécution est par défaut `/opt/buckyos` sous macOS et Linux, et `C:\buckyos` sous Windows ; la variable d’environnement `BUCKYOS_ROOT` permet de le changer.

`--all` installe par défaut l’édition complète. Ajoutez `--edition lite` pour installer l’édition Lite : elle n’exécute pas de conteneurs, ne peut installer que des applications web statiques et vos propres applications de script Deno, et n’a pas besoin de Docker. Utilisez l’édition Lite sur les machines de développement macOS et Windows qui n’ont pas de runtime de conteneurs.

Pour passer par le vrai processus d’activation, utilisez un autre groupe de configuration :

```bash
uv run start.py --reinstall release
```

`--reinstall <groupe de configuration>` est aussi une installation à neuf, mais ne conserve pas `etc/devenv.json`. La commande ci-dessus génère un système relié à l’environnement `buckyos.ai` et pas encore activé ; ouvrez `http://127.0.0.1:3182` dans un navigateur pour l’activer. Le groupe de configuration `nightly` se relie à l’environnement `buckyos.io`. Les autres groupes de configuration (`vmtest`, `alice.ood1`, etc.) servent aux tests automatisés et sont définis dans `src/make_config.ts` et `src/devenv_config.ts`.

Il y a aussi un `build.py` à la racine du dépôt, qui enchaîne toutes les étapes ci-dessus en une seule commande : il vérifie et télécharge les images Docker utilisées par le système (`paios/aios`, etc.), clone les dépôts `cyfs-gateway` et `BuckyOSApp` s’ils manquent, compile et installe BuckyOS et la passerelle, exécute `start.py --all`, puis lance les vérifications. Lui aussi fait une installation à neuf.

### Mises à jour et redémarrages courants

| Objectif | Commande (dans `buckyos/src`) |
| --- | --- |
| Compiler | `uv run buckyos-build.py` |
| Installer les derniers produits de compilation et redémarrer | `uv run start.py` |
| Redémarrer seulement, sans mettre à jour les fichiers | `uv run start.py --skip-update` |
| Vérifier l’état | `uv run check.py` |
| Arrêter | `uv run stop.py` |

Sans option, `start.py` appelle d’abord `stop.py` pour arrêter le système en cours d’exécution, remplace ensuite les modules installés par les produits de compilation, convertit les données existantes au format de cette version, puis démarre `node_daemon` (le processus qui, sur chaque nœud, fait converger la machine vers son état cible). Il ne compile pas automatiquement et ne régénère pas la configuration.

La conversion utilise `node_updater migrate` du paquet installé ; elle est sautée quand le format est le même que lors de la dernière conversion. Les originaux des bases de données converties restent dans `migrate-backups/<heure>/` sous le répertoire d’exécution, et ne sont supprimés que si `--wipe-data` est indiqué explicitement. Quand des données ne peuvent pas être converties, elles restent telles quelles, et `start.py` affiche la raison et se termine sans démarrer le système ; ajoutez `--skip-migrate` pour sauter la conversion et démarrer directement, auquel cas des services peuvent refuser de lire les données à l’ancien format.

La façon de démarrer dépend de la plateforme :

- Linux : les fichiers sont mis à jour sous l’identité de l’utilisateur courant ; l’effacement des données, l’exécution de `node_updater migrate` et le démarrage de `node_daemon` se font en tant que root via `sudo`. Sans `--wipe-data`, une réinstallation conserve le propriétaire de `.node-updater/` et de `migrate-backups/`. `.node-updater/` doit appartenir à root ou au propriétaire du répertoire d’exécution, sinon le programme de migration refuse de démarrer. L’utilisateur courant a besoin du droit d’écriture sur le répertoire d’exécution et des droits sudo. N’enveloppez pas tout le script dans `sudo`, sinon il restera dans le dépôt des fichiers appartenant à root.
- macOS : dans une session graphique, `start.py` enregistre et démarre le LaunchAgent `com.buckyos.runtime` pour l’utilisateur courant ; dans une session sudo ou SSH, il se rabat sur le démarrage direct des processus, et les fonctions liées au bureau ne sont alors pas disponibles.
- Windows : exécutez les mêmes commandes dans PowerShell.

Si BuckyOS est géré par systemd sur cette machine, arrêtez-le d’abord avec `systemctl` avant de mettre à jour ; `stop.py` ne désactive pas le redémarrage automatique de systemd. Utilisez des machines ou des environnements différents pour le développement à partir des sources et pour les tests de BuckyOS Desktop ; sinon ils se disputent le même répertoire d’exécution et les mêmes ports.

`start.py` ne télécharge pas les images système comme `paios/aios` et `paios/exttool` ; quand elles manquent, il affiche seulement une indication `docker pull`.

### Vérifier l’état

```bash
uv run check.py
```

On peut aussi exécuter `uv run src/check.py` depuis la racine du dépôt. Le script détermine d’après `etc/node_identity.json` si le nœud est activé, puis vérifie les processus et les ports :

- Processus : `node_daemon`, `cyfs_gateway`, `system_config`, `scheduler`, `verify_hub`, `control_panel`, `workflow` ;
- Ports : 80, 3180, 3200, 3300, 4020, 4070. Quand le nœud n’est pas activé, il vérifie à la place le port 3182 de la page d’activation.

`Overall Status`, au début de la sortie, donne l’état global ; si un élément échoue (`FAIL`), le code de sortie est 1. `control_panel` ou `workflow` qui ne tourne pas, ou les ports 4020 ou 4070 injoignables, ne comptent que comme des avertissements. Sous Linux, exécuté par un utilisateur ordinaire, le script ne voit pas quel port est occupé par un processus root ; la colonne des ports affiche alors `WARN ... is reachable`, l’état global est `Running With Warnings` et le code de sortie est 0. Tant que les ports sont joignables, c’est normal.

Juste après le démarrage du système, tous les services ne sont pas encore lancés, et la vérification signale `Booting` ou `Abnormal`. Avec `--wait <secondes>`, elle recommence toutes les 2 secondes tant qu’un élément échoue, jusqu’à ce que tout passe ou que ce délai soit écoulé, et n’affiche que le dernier résultat.

Les journaux des services se trouvent sous `$BUCKYOS_ROOT/logs`.

### Arrêter

```bash
uv run stop.py
```

`stop.py` termine les processus de BuckyOS d’après leur nom et les numéros de processus enregistrés, décharge le LaunchAgent sous macOS (pour qu’il ne soit pas relancé automatiquement), supprime les conteneurs d’applications dont le nom commence par `buckyos-app-`, et arrête les conteneurs `devtest-*` sur les plateformes autres que Windows. Sous Linux, exécuté par un utilisateur ordinaire, il se relance lui-même via `sudo`. L’édition Lite n’appelle pas Docker.

## Windows et WSL containers

Sous Windows, `node_daemon` peut gérer des conteneurs Linux directement par `wslc.exe`, sans Docker Desktop, et sans installer de distribution ni de Docker Engine dans WSL. Les paquets d’applications utilisent toujours des images Docker.

Conditions : Windows 11, virtualisation matérielle activée, et un WSL qui fournit `wslc.exe` (2.9.3 ou ultérieur). Dans un PowerShell administrateur, exécutez ce qui suit, puis redémarrez quand on vous le demande :

```powershell
wsl --install --no-distribution
wsl --update
wsl --version
wslc version
wslc run --rm hello-world
```

Quand `wslc.exe` est trouvé, il est utilisé en priorité ; il est cherché dans `PATH` et à `%ProgramFiles%\WSL\wslc.exe`. S’il n’est pas trouvé, Docker est utilisé. Vous pouvez choisir explicitement dans le même PowerShell que celui qui démarre BuckyOS :

```powershell
$env:BUCKYOS_CONTAINER_RUNTIME = "wslc"   # ou "docker"
uv run src/start.py --skip-update
```

`stop.py` lit la même variable. Points d’attention :

- Les images, conteneurs et volumes de WSLC sont liés à l’utilisateur Windows qui l’appelle et à son niveau de privilèges. `node_daemon`, l’import des images et `stop.py` doivent s’exécuter sous le même utilisateur, avec le même niveau administrateur ; sinon ils ne se voient pas les uns les autres.
- Ne changez pas de runtime pendant que des conteneurs tournent ; arrêtez-les d’abord avec le runtime d’origine. Les deux runtimes conservent leurs images et leurs volumes séparément.
- Les conteneurs accèdent à l’hôte Windows par `host.wslc.internal` ; ce nom est inscrit dans la variable d’environnement `BUCKYOS_HOST_GATEWAY` du conteneur. Par défaut, WSLC n’attache les ports des conteneurs qu’à l’adresse de bouclage de Windows, et BuckyOS n’indique pas d’autre adresse.
- Les images basées sur Alpine (musl) ne peuvent pas résoudre `host.wslc.internal` dans WSLC ; les images basées sur glibc (comme Ubuntu) n’ont pas ce problème.

À ce jour, ont été vérifiés sur WSLC : le démarrage des conteneurs, l’interrogation de leur état, le chargement des images, les montages de chemins, la persistance des volumes nommés et le nettoyage par `stop.py`. L’installation complète sous Windows, l’activation de la Zone et les conversations avec les Agents n’ont pas encore été vérifiées de bout en bout ; signalez les problèmes que vous rencontrez.

## Implémentation

- `devenv.py` : script d’installation des dépendances pour chaque plateforme
- `build.py` : vérification des dépendances, compilation, installation à neuf et vérification en une commande
- `pyproject.toml` : version de Python requise et dépendance `buckyos-devkit`
- `src/buckyos-build.py` : point d’entrée de la compilation ; prépare d’abord le paquet de distribution du SDK et de la CLI
- `src/tools/prepare_sdk_tool_distribution.py` : paquet de distribution du SDK et de la CLI ; utilise `buckyos@latest` quand il n’y a pas de sources locales du SDK
- `.github/workflows/build-linux.yml` : versions de Node.js, pnpm et Deno utilisées par la CI
- `src/buckyos-install.py` : appelle la commande d’installation du devkit
- `src/start.py` : arrêt, mise à jour, conversion des données, démarrage ; `--all`, `--reinstall`, `--wipe-data`, `--edition`, `--skip-migrate`
- `src/stop.py` : arrêt des processus et des conteneurs d’applications
- `src/check.py` : vérification de l’activation, des processus et des ports ; `--wait`
- `src/bucky_project.yaml` : correspondance des modules, `clean_paths`, `data_paths`
- `src/make_config.ts`, `src/devenv_config.ts` : groupes de configuration
- `src/product/full.json`, `src/product/lite.json` : capacités de l’édition complète et de l’édition Lite
- `src/kernel/buckyos-api/src/product.rs` : restrictions de l’édition Lite sur les types d’applications (seulement vos propres applications de script Deno)
- `src/kernel/node_daemon/src/wslc.rs` : choix du runtime de conteneurs et recherche de `wslc.exe`
- `src/kernel/node_daemon/src/app_loader.rs` : adresse de l’hôte sous WSLC
- `src/frame/desktop/src/app/app-service/pages/InstallWizard.tsx` : assistant d’installation du bureau
- `../buckyos-websdk/cli/core/auth.ts` : ordre de choix de l’identité de la CLI
- `../buckyos-websdk/cli/core/config.ts` : profils, options globales, protocole et délai d’attente par défaut
- `src/kernel/verify_hub/src/main.rs` : `sudo_by_password` et durée de validité des jetons sudo
- `../cyfs-gateway/src/bucky_project.yaml` : configuration de compilation et d’installation de la passerelle

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Développement d’applications tierces : du serveur HTTP aux tests DV en local](../../design/sdk/app-dev-quickstart.md)
- [Utiliser WSL containers sous Windows](../../design/windows_wslc.md)
