<!-- source: sdk/zh_CN/app-types.md blob: 59c72b7fc116b2a5ceefd63fe16953755de7b217 -->
# Types d’applications : lequel développer

Sur BuckyOS, ce que livre un développeur est un paquet `.pikg` (le format de paquet de BuckyOS). Le type du paquet détermine où il s’installe, qui l’exécute et quelles capacités du système il peut utiliser. Cet article s’adresse aux développeurs qui s’apprêtent à écrire leur première application : il compare d’abord dans un tableau six formes courantes de développement, donne ensuite des conseils pour choisir, puis présente chaque forme une par une : à quoi elle sert, où elle s’exécute, ce qu’elle peut utiliser, et quelles commandes servent à la développer et à l’empaqueter. Chaque section se termine par un lien vers un article détaillé.

## Comparaison

| Forme de développement | Pour quoi faire | Où elle s’exécute | Type de paquet (`app_type`) et sous-paquets | `pikg init --kind` | Où elle s’installe |
| --- | --- | --- | --- | --- | --- |
| Extension AiWorkspace | Ajouter des contrôles et des modèles aux espaces de travail, utilisés ensemble par les personnes et les Agents | La page AiWorkspace dans le navigateur | `aiws`, sous-paquet `aiws` | `aiws-controls` | La bibliothèque AiWorkspace de la personne qui installe |
| Application web statique | Outils et pages uniquement frontend | Le navigateur ; la passerelle sert directement les fichiers | `web`, sous-paquet `web` | `static-web` | L’instance d’application de l’utilisateur, avec son propre sous-domaine |
| Application de script | Un peu de logique backend, écrite en TypeScript | Le runtime de script fourni par le système | `dapp`, sous-paquet `script` | `script` | Idem |
| Portage d’une application existante | Un programme serveur ou une image Docker existants | Un conteneur Docker sur un nœud | `dapp`, sous-paquets `amd64_docker_image` / `aarch64_docker_image` | `docker` | Idem |
| Extension de groupe auto-hébergé | Ajouter des panneaux et des règles aux groupes hébergés par votre propre Zone | Une application sur la Zone du propriétaire du groupe, plus la configuration du groupe | Pas un type à part : `web` ou `dapp` | Selon la forme de l’application elle-même | L’application s’installe normalement, puis est inscrite dans la configuration du groupe |
| Compétences | Apprendre à un Agent à faire un type de tâche | Ne s’exécute pas ; lue par l’Agent | `agent_skills`, sous-paquet `agent_skills` | `agent-skills` | Un seul Agent |

Quelques remarques :

- `web` et `dapp` sont de la « classe App » : leur installation crée une instance d’application (AppInstance) pour un utilisateur, placée par l’ordonnanceur et démarrée par node-daemon, et chaque instance a son propre sous-domaine. `aiws` et `agent_skills` ne créent pas d’instance d’application ; ils s’installent respectivement dans la bibliothèque AiWorkspace et dans un Agent.
- Qui peut installer : l’administrateur de la Zone, qui doit ressaisir son mot de passe (sudo) lorsqu’il installe dans le Desktop ou avec une session du panneau de configuration ; ou l’Agent en lecture-écriture de l’administrateur pour le compte de son propriétaire, à condition que le niveau de risque du paquet ne soit pas « Élevé ». Un paquet de compétences ne peut s’installer que dans un Agent dont le propriétaire est administrateur, par ce propriétaire ou par l’Agent en lecture-écriture du propriétaire. Les Agents en lecture seule ne peuvent pas installer.
- Le niveau de risque dépend de la catégorie de contenu du paquet et de sa signature. Un paquet qui exécute du code sur un nœud (`dapp`) est « Élevé » s’il n’est pas signé ; un paquet `aiws` au contenu uniquement déclaratif est « Faible » quelle que soit sa signature. La boîte de dialogue d’installation affiche le niveau de sécurité et le niveau de risque.

## Comment choisir

Descendez la liste selon « le minimum dont vous avez besoin » :

1. Vous voulez seulement qu’un Agent apprenne à faire quelque chose, et les commandes ou interfaces nécessaires existent déjà : écrivez des compétences. Elles accompagnent souvent les autres formes : vous développez une application, puis vous y joignez une compétence qui apprend aux Agents à l’utiliser.
2. Ce que vous construisez est un contenu du type tableau, carte ou tableau Kanban, placé dans un espace de travail et modifié ensemble par les personnes et les Agents : écrivez une extension AiWorkspace. Les données sont stockées dans l’espace de travail, et vous n’avez pas besoin de votre propre backend.
3. Vous n’avez besoin que d’un frontend, et les données peuvent vivre dans les services système : faites une application web statique. Elle n’a pas de processus serveur, son installation et son fonctionnement coûtent le moins, et elle s’installe même sur les éditions de BuckyOS sans runtime de conteneurs.
4. Vous avez besoin de votre propre logique serveur, par exemple recevoir des rappels, faire des traitements planifiés ou conserver votre propre état : faites une application de script, écrite en TypeScript. Le système prépare l’environnement d’exécution, et vous n’avez pas besoin de construire d’image.
5. Vous avez déjà un programme serveur, ou vous dépendez d’un langage ou d’une bibliothèque système particuliers : empaquetez-le dans une image Docker et portez-le. Il ne peut s’exécuter que sur les nœuds dotés d’un runtime de conteneurs.
6. La fonction concerne les groupes, par exemple ajouter un panneau à un groupe, ou vérifier quelque chose avant qu’une personne rejoigne le groupe ou y écrive : faites une extension de groupe auto-hébergé. En dessous, c’est toujours une application de type 3, 4 ou 5.

En cas de doute, commencez par une application web statique ou une application de script : les deux utilisent TypeScript et le même SDK, et le code de la partie web peut être partagé.

## Le processus de développement commun

Toutes les formes s’empaquettent à peu près de la même façon (les extensions AiWorkspace s’empaquettent par export depuis un espace de travail, et les compétences ont une commande de vérification en plus ; voir leurs sections). À la racine du projet :

```bash
npm install buckyos                       # Le SDK et la commande buckyos sont dans le même paquet npm
npx buckyos pikg init . --kind script --owner did:bns:alice --source ./app
npx buckyos pikg doctor                   # Vérifie les métadonnées et le répertoire source
npx buckyos pikg build                    # Génère dapp_dist/ : l’AppDoc et chaque sous-paquet
npx buckyos pikg pack                     # Produit dapp_dist/<nom>-<version>.pikg
npx buckyos pikg info dapp_dist/<nom>-<version>.pikg   # Valide le paquet hors ligne
```

`pikg init` écrit deux fichiers : `dapp_meta/app.json` (les métadonnées de l’application, qui deviennent l’AppDoc) et `dapp_meta/pikg.json` (d’où viennent les sous-paquets) ; pour des types comme les extensions AiWorkspace et les compétences, il écrit en plus un squelette quand le répertoire source n’existe pas encore. Versionnez `dapp_meta/` ; `dapp_dist/` est régénéré à chaque construction. Les identifiants de l’application sont déduits de `--owner` et du nom : avec le nom `notes` et le propriétaire `did:bns:alice`, on obtient l’App DID `did:bns:notes.alice`, et l’AppId est `notes.alice.bns.did`. Quand il faut prouver l’identité de l’éditeur, signez avec `pikg sign`. Aucune des étapes ci-dessus n’a besoin d’une Zone en fonctionnement.

La commande d’installation dépend du type :

| Type | Installation en ligne de commande |
| --- | --- |
| `web`, `dapp` | La première fois : `buckyos app fetch <paquet> --plan <fichier de plan>`, puis `buckyos app install <paquet> --plan <fichier de plan>` ; ensuite, `buckyos app install <nouveau paquet>` effectue la mise à niveau |
| `aiws` | `buckyos app install <paquet>`, installé dans la bibliothèque de contrôles de la personne qui installe |
| `agent_skills` | `buckyos skill install <paquet> --agent <AgentId>` |

Avant de s’exécuter, ces commandes affichent le résultat des vérifications et demandent une confirmation ; dans un script, ajoutez l’option globale `--yes` (comme dans `buckyos --yes app install …`). Ouvrir n’importe quel `.pikg` dans le Desktop affiche la boîte de dialogue d’installation unifiée du système, qui mène à la page de confirmation propre au type du paquet. `buckyos app install` refuse les paquets `agent_skills` (`SKILLS_NOT_AN_APP`) ; utilisez `buckyos skill install`.

## Extensions AiWorkspace

AiWorkspace (espace de travail IA) est un espace de travail structuré que les personnes et les Agents modifient ensemble, composé de canevas, de tables de données, de texte riche, etc. Un paquet d’extension lui ajoute des contrôles et des modèles.

Pour quoi faire : des façons d’afficher et de modifier un type de données, comme des cartes d’indicateurs clés, des tableaux Kanban ou des formulaires d’un format particulier ; ou tout un ensemble de modèles d’espaces de travail. Une fois le contrôle fait, les personnes l’insèrent sur un canevas, et les Agents peuvent aussi le placer sur un canevas avec `buckyos aiws place` et lire et écrire les données qui lui sont liées avec les commandes `aiws`.

Où elle s’exécute : il existe trois sortes de contrôles.

- `declarative` : une déclaration JSON, interprétée par l’hôte, sans code.
- `composite` : assemble des contrôles existants en un panneau, sans code.
- `html` : votre propre HTML et vos scripts. Ils s’exécutent dans une iframe de même origine à l’intérieur de la page AiWorkspace, et lisent et écrivent l’espace de travail par l’interface `window.aiws` fournie par l’hôte. L’iframe ne sert qu’à isoler les styles et les plantages ; ce n’est pas une frontière de sécurité. Les paquets qui contiennent des contrôles `html` sont donc évalués, pour le risque, comme « exécutant du code dans un environnement restreint ».

Ce qu’elle peut utiliser : les données de l’espace de travail (tables, texte riche, fichiers et médias), les liaisons, les événements, ainsi que les autorisations, les verrous et l’annulation de l’espace de travail ; toutes les écritures passent par le service de l’espace de travail. Le paquet n’a pas de processus serveur propre.

Où elle s’installe : chaque utilisateur a une bibliothèque AiWorkspace, et un Agent utilise celle de son propriétaire. Un paquet entier est limité à 256 Mio. Une fois qu’un contrôle est importé de la bibliothèque dans un espace de travail, cet espace de travail en détient sa propre copie de la définition ; après la mise à niveau du paquet dans la bibliothèque, les définitions déjà importées dans un espace de travail se mettent à niveau avec `buckyos aiws ext-upgrade`, et les paramètres et le contenu des instances existantes sont conservés.

Développement et empaquetage :

```bash
npx buckyos pikg init . --kind aiws-controls --owner did:bns:alice --source ./aiws   # Génère le squelette d’un contrôle declarative ; ajoutez --composite pour un contrôle composite
npx buckyos aiws build ./aiws/controls/<répertoire du contrôle> --workspace <ws_id>   # Construit dans un espace de travail ; les instances sur les canevas se mettent à jour aussitôt
npx buckyos aiws ext-export <id de définition> --workspace <ws_id> --out ./pack --name <nom> --version <version> --owner did:bns:alice --pikg
```

Pendant le développement, construisez d’abord le contrôle dans votre propre espace de travail, puis reconstruisez-le après chaque modification du source ; `--watch` ne fonctionne que pour les répertoires source situés dans la Zone, pas pour les répertoires locaux. L’empaquetage se fait par export depuis l’espace de travail : `ext-export --pikg` empaquette en `.pikg` la version construite dans l’espace de travail, avec ses dépendances. Les commandes génériques `pikg build` et `pikg pack` ne vérifient que les empreintes des contrôles, et ne conviennent qu’à un squelette généré par `pikg init` et resté intact, ou à un bundle exporté par `ext-export` ; dès que vous avez construit dans le répertoire source (ce qui y laisse `.aiws-build.json`) ou modifié le source, elles échouent.

Le paquet est installé par l’administrateur de la Zone, avec `buckyos app install` comme dans le tableau ci-dessus ; `buckyos aiws library install` peut aussi l’installer, mais n’accepte qu’une session obtenue par l’administrateur en se connectant lui-même en ligne de commande. Pour réutiliser des contrôles seulement entre vos propres espaces de travail, ajoutez `--install` à l’export pour les enregistrer directement dans votre propre bibliothèque de contrôles, sans administrateur.

Voir [Extensions AiWorkspace](app-aiws-extension.md).

## Applications web statiques

Une application composée uniquement de fichiers frontend (HTML, JavaScript, CSS, images), sans processus backend.

Pour quoi faire : pages d’outils, éditeurs, visionneuses, et applications frontend qui conservent leurs données dans les services système.

Où elle s’exécute : dans le navigateur de l’utilisateur. Après l’installation, node-daemon déploie les fichiers sur le nœud, et la passerelle les sert directement sous le sous-domaine de l’application. Quand l’application n’autorise pas les invités, la passerelle vérifie la connexion avant que la requête n’arrive, et les utilisateurs non connectés sont d’abord conduits à la page de connexion de la Zone. Les éditions sans runtime de conteneurs prennent aussi en charge ce type d’application.

Ce qu’elle peut utiliser : la page se connecte avec le SDK (redirection vers la page de connexion de la Zone, puis retour à l’application), puis appelle les services système. Les services système sont montés sous `/kapi/<nom du service>`, de même origine que la page, si bien qu’il n’y a rien à gérer côté requêtes entre origines. Les services vérifient les autorisations selon « quelle application, quel utilisateur » ; si vous avez besoin de données de l’utilisateur, déclarez-les dans `permissions` de `app.json`.

Développement et empaquetage :

```bash
npm run build                                 # Construit vers ./web/dist avec vos outils frontend habituels
npx buckyos pikg init . --kind static-web --owner did:bns:alice --source ./web/dist
npx buckyos pikg build && npx buckyos pikg pack
```

Voir [Applications web statiques](app-static-web.md).

## Applications de script

Vous livrez du code source TypeScript (ou Python) ; le système fournit le runtime, démarre le processus et le relance après sa sortie.

Pour quoi faire : les applications qui ont besoin de logique serveur, mais pour lesquelles maintenir une image ne vaut pas la peine, par exemple traiter des formulaires, recevoir les rappels de services externes ou organiser des données de façon planifiée.

Où elle s’exécute : c’est le nœud qui décide, pas le développeur.

- Le nœud a un runtime de conteneurs (cas habituel) : l’application tourne dans l’image Worker du système, un conteneur par instance d’application. TypeScript et JavaScript s’exécutent avec Deno, et Python est aussi pris en charge.
- Le nœud n’a pas de runtime de conteneurs, par exemple BuckyOS Desktop Lite (édition de produit `lite`) : l’application s’exécute directement avec le Deno du nœud, seuls TypeScript et JavaScript sont pris en charge, et les droits du processus sont restreints aux répertoires propres à l’application. En dehors des applications de script préinstallées avec le produit, l’édition Lite n’accepte que les applications de script de l’utilisateur lui-même (celles dont le propriétaire de l’AppDoc est l’utilisateur pour qui elles sont installées).

Utilisez donc un point d’entrée `.ts`, et l’application fonctionne sur les deux sortes de nœuds.

Ce qu’elle peut utiliser : son propre processus et son port (elle écoute sur le port donné par la variable d’environnement `BUCKYOS_SERVICE_PORT`), un répertoire de données `BUCKYOS_DATA_DIR` conservé d’une version à l’autre, et l’identité `BUCKYOS_APP_TOKEN` injectée par node-daemon : le SDK l’utilise pour obtenir une session auprès de verify-hub, puis appelle les services système par la passerelle de son nœud. Le point d’entrée externe est le sous-domaine de l’application, déclaré dans `service_config_tips.service_endpoints` de `app.json`.

Développement et empaquetage :

```bash
npx buckyos pikg init . --kind script --owner did:bns:alice --source ./app
# Déclarez service_endpoints dans dapp_meta/app.json (celui qui est généré est vide), puis :
npx buckyos pikg build && npx buckyos pikg pack
```

Voir [Applications de script](app-script-host.md).

## Porter une application existante

Faites d’un programme serveur existant une image Docker et mettez-la dans un `.pikg`.

Pour quoi faire : les projets open source ou les services maison qui ont déjà un serveur abouti ; les programmes écrits en Go, Rust, Java et autres langages ; les programmes qui dépendent de bibliothèques système particulières.

Où elle s’exécute : dans un conteneur Docker sur un nœud. Le paquet contient des images par architecture : `amd64_docker_image` (x86_64) ou `aarch64_docker_image` (ARM64), ou les deux. Elle ne peut s’installer que sur les nœuds dotés d’un runtime de conteneurs ; les éditions sans runtime de conteneurs refusent ce type d’application.

Ce qu’elle peut utiliser : le conteneur dispose de variables d’environnement comme `BUCKYOS_APP_TOKEN`, `BUCKYOS_DATA_DIR` et `BUCKYOS_HOST_GATEWAY` (voir [Runtime](runtime.md#protocole-des-variables-denvironnement)), et le répertoire de données de l’application est monté dans le conteneur. Contrairement aux applications de script, le conteneur n’a pas de `BUCKYOS_SERVICE_PORT` : le programme écoute sur l’`inner_port` déclaré dans `app.json`. Le programme peut appeler les services système avec le SDK (Node.js), ou envoyer directement des requêtes HTTP : kRPC, le protocole RPC entre services système, est du JSON sur HTTP. Les programmes qui n’appellent pas les services système fonctionnent aussi ; ils ne peuvent simplement pas utiliser les comptes et les données de la Zone.

Développement et empaquetage :

```bash
docker build -t myapp:1.0 .
npx buckyos pikg init . --kind docker --owner did:bns:alice --source myapp:1.0   # Lit l’architecture dans l’image locale
npx buckyos pikg build && npx buckyos pikg pack                                    # L’image est exportée pendant build
```

Voir [Porter une application existante](app-port-existing.md).

## Extensions de groupe auto-hébergé

Un groupe auto-hébergé est un groupe hébergé par la Zone de son propriétaire. Les applications peuvent ajouter des capacités métier à ces groupes. Ce n’est pas un type de paquet à part : vous écrivez une application ordinaire, l’installez sur la Zone du propriétaire du groupe, puis l’inscrivez dans la configuration du groupe par l’interface de groupe du centre de messages (`msg-center`).

Pour quoi faire : des activités comme le service client, les communautés ou les cours, en combinant selon les besoins les moyens suivants.

- Configuration du groupe : écrire en une fois les modèles, les règles, l’annonce et les limites à la création du groupe (`group.create`), puis les modifier par révision (`group.apply_config`).
- Panneaux : afficher une page de l’application dans une iframe, dans les détails d’une session de groupe de MessageHub. L’adresse doit être en https et sous un sous-domaine d’application de la Zone du propriétaire du groupe ; un groupe peut avoir au plus 8 panneaux.
- Hooks métier : quand quelqu’un rejoint le groupe, écrit ou lit des messages, la Zone du propriétaire du groupe rappelle le service HTTP de l’application, qui décide d’autoriser ou de refuser. Les requêtes sont signées en HMAC-SHA256 ; côté Rust, on peut les vérifier avec `buckyos_api::verify_group_hook_signature`.
- Client personnalisé : les pages de l’application envoient et reçoivent les messages du groupe avec les interfaces `group.*` et `msg.post_send`, et l’on peut aussi restreindre l’accès au groupe à cette seule application.
- Connexion des clients par l’application : le backend de l’application émet des identifiants de connexion pour ses propres clients externes et les fait entrer dans une session de groupe donnée.

Où elle s’exécute : si vous n’utilisez que la configuration et les panneaux, une application web statique suffit ; si vous utilisez des hooks métier ou la connexion des clients par l’application, il faut un processus serveur, donc une application de script ou une application Docker.

Développement et empaquetage : empaquetez et installez selon la forme d’application choisie, puis appelez l’interface de groupe pour écrire la configuration. `test/test_msg_center/group_ext_sample/` dans le dépôt contient un exemple minimal pour chaque sorte d’extension.

Voir [Extensions de groupe auto-hébergé](app-self-host-group.md).

## Compétences

Une compétence (skill) est un manuel en texte brut qui permet à un Agent de faire un type de tâche : un `SKILL.md`, plus un répertoire `references/` facultatif. L’Agent la lit quand il en a besoin et la suit.

Pour quoi faire : apprendre à un Agent à utiliser votre application, un ensemble de commandes ou une procédure. Une compétence n’apporte elle-même ni commandes ni scripts d’installation : les commandes qu’elle utilise sont soit des commandes standard du système, soit fournies par des paquets d’outils d’extension, et leurs noms sont listés dans `commands` de l’en-tête (front matter).

Où elle s’exécute : elle ne s’exécute pas. Le paquet a trois répertoires selon l’usage : `cmd_skills/` (pour le travail courant et les conversations), `plan_skills/` et `goal_skills/`, avec un sous-répertoire par compétence. L’installation se limite à vérifier et copier ; rien n’est exécuté. Les paquets qui contiennent un répertoire `tools/` ou des fichiers non UTF-8 sont refusés. Les sessions déjà créées continuent d’utiliser les manuels en vigueur à leur création ; seules les nouvelles sessions utilisent une compétence fraîchement installée.

Où elle s’installe : un seul Agent. Un paquet est limité à 64 Mio.

Développement et empaquetage :

```bash
npx buckyos pikg init . --kind agent-skills --owner did:bns:alice --source ./skills   # Génère skills/cmd_skills/<nom>/SKILL.md
npx buckyos pikg build && npx buckyos pikg pack
npx buckyos skill install dapp_dist/<nom>-<version>.pikg --agent <AgentId>
```

Pendant le développement, vous pouvez aussi installer directement un répertoire : `buckyos skill install ./skills --agent <AgentId>` ; seul le propriétaire de l’Agent peut le faire. L’installation liste d’abord le plan, puis demande une confirmation ; ajoutez `--yes` pour une exécution non interactive.

Voir [Compétences](app-skills.md).

## Autres types de paquets

Les types suivants sont eux aussi des `.pikg` ou des types du système PIKG, mais ce ne sont pas des points de départ courants pour le développement d’applications tierces :

- Modèle d’Agent (`agent`, `--kind agent`) : le modèle de système de fichiers racine utilisé pour créer un Agent, qui contient `agent.toml`, des prompts, des behaviors et des compétences, par exemple Jarvis, intégré au système.
- Outils d’extension (`ext_tools`, `--kind ext-tools`) : des paquets d’outils en ligne de commande installés sur chaque nœud de la Zone, utilisés par les Agents et les services système, importés et activés avec `buckyos ext-tools`.
- Modèle local (`model`, `--kind model`) : une variante de quantification d’un modèle, installée comme App et liée à un nœud par l’ordonnanceur. Il n’a pas de `.pikg` : les poids sont sur un service de téléchargement et récupérés par référence.

## Implémentation

- buckyos-websdk `cli/modules/pikg.ts` : la commande `buckyos pikg`, et la correspondance entre `--kind`, type de paquet et sous-paquets
- buckyos-websdk `cli/modules/app.ts` : la commande `buckyos app`, qui oriente selon le type de paquet
- buckyos-websdk `cli/modules/aiws.ts`, `src/aiws_ext.ts` : les commandes de contrôles d’extension de `buckyos aiws` et les vérifications d’empaquetage
- buckyos-websdk `cli/modules/skill.ts` : la commande `buckyos skill`
- `src/kernel/buckyos-api/src/app_doc.rs` : AppDoc, `service_config_tips`, `service_endpoints`
- `src/kernel/buckyos-api/src/pikg_trust.rs` : règles de version, niveau de sécurité, catégorie de contenu, niveau de risque
- `src/kernel/buckyos-api/src/product.rs`, `src/product/` : éditions du produit et règles d’admission (édition Lite)
- `src/kernel/scheduler/src/app.rs` : si une application de script s’exécute en conteneur ou en natif (`app_run_mode`)
- `src/kernel/scheduler/src/system_config_agent.rs` : routes de passerelle des applications web statiques (`build_static_web_app_host_entry`)
- `src/kernel/node_daemon/src/app_loader.rs` : la façon dont chaque sorte d’application s’exécute, et les variables d’environnement injectées
- `publish/aios/entrypoint.sh` : choix du point d’entrée et détection du langage des applications de script dans l’image Worker
- `src/frame/control_panel/src/app_install_frontdoor.rs` : la porte d’entrée de l’installation, qui peut installer, sudo et sessions en ligne de commande
- `src/frame/desktop/src/sysdlg/app_installer/` : la boîte de dialogue d’installation unifiée du système
- `src/frame/aiworkspace/`, `src/frame/desktop/src/app/aiworkspace/ui/extensions/htmlRuntime.ts` : la bibliothèque d’extensions d’AiWorkspace et l’hôte des contrôles HTML
- `src/frame/msg_center/src/group_types.rs` : validation de la configuration de groupe, des panneaux et des déclarations de hooks métier
- `src/kernel/buckyos-api/src/group_hook.rs` : signature des hooks de groupe
- `test/test_msg_center/group_ext_sample/` : exemples d’extensions de groupe auto-hébergé
- `src/frame/lib_opendan/src/skills.rs` : vérification de la structure des paquets de compétences, plan d’installation, installation et suppression
- `src/frame/opendan/src/skill_packages.rs` : lecture des paquets de compétences depuis la Zone par le service d’Agent, autorisations d’installation

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Registre des types PIKG](../../design/pikg/types.md)
- [Format de conteneur PIKG](../../design/pikg/format.md)
- [Guide de développement d’Agents OpenDAN](../../design/sdk/OpenDAN_Agent_Dev_Guide.md)
- [Développement d’applications tierces : du serveur HTTP aux tests DV locaux](../../design/sdk/app-dev-quickstart.md)
- [Configuration des paquets d’application](../../design/sdk/app-package-config.md)
- [Étendre le groupe auto-hébergé](../../design/sdk/扩展self-host-group.md)
