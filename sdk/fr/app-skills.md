<!-- source: sdk/zh_CN/app-skills.md blob: 3244e12d04c00f8fa8766e24524675307be61547 -->
# Compétences

Une compétence (manuel) est une notice en texte brut écrite pour un Agent : quelles commandes utiliser pour un type de tâche, comment vérifier que cela a marché, quels pièges éviter. Cet article vous guide pour fabriquer un paquet de compétences de bout en bout : écrire `SKILL.md`, le vérifier en local, l’empaqueter en `.pikg`, l’installer sur votre propre Agent, puis publier une nouvelle version. Il s’adresse aux développeurs qui veulent apprendre à un Agent à faire un type de tâche. Pour savoir comment les manuels sont choisis, figés et placés dans les prompts, qui peut les installer et comment sont fixés les niveaux de risque, voir [xllm : cmd_skills](../../doc/fr/xllm-cmd-skills.md).

## Avant de commencer

Décidez d’abord deux choses.

Premièrement, quel type écrire. Il existe trois types de compétences. Une compétence work se place dans `cmd_skills/<name>/` et décrit les commandes à utiliser pour un type de tâche, les étapes, la façon de vérifier et les pièges ; quand une session la prend, tout son corps entre dans le prompt. Une compétence plan se place dans `plan_skills/<name>/` et décrit comment un type d’objectif se découpe, s’ordonne et se valide, sans commandes. Une compétence goal se place dans `goal_skills/<name>/` : c’est une méthode qu’un objectif (un objectif à long terme de l’Agent) garde pour lui-même. Dans la plupart des cas, vous écrirez une compétence work.

Pour une compétence work, il faut aussi décider à quelles sessions elle s’adresse : aux sessions de travail, créées pour accomplir un travail concret (`scope: work`, par défaut), ou aux sessions d’interface, qui dialoguent avec l’utilisateur (`scope: ui`). Un manuel d’interface entre dans chaque conversation : il doit être très court.

Deuxièmement, d’où viennent les commandes. Une compétence ne peut être que du texte : elle ne peut apporter ni commandes, ni binaires, ni scripts d’installation. Les commandes qu’utilise un manuel sont soit des commandes standard présentes dans tout environnement d’exécution, soit fournies par un paquet d’outils d’extension (un PIKG de type `ext_tools`, activé par un administrateur de la Zone dans Desktop sous Paramètres › Outils d’extension ou avec `buckyos ext-tools` ; pour en faire un vous-même, commencez par `buckyos pikg init --kind ext-tools`), soit installées sur le nœud par le propriétaire. Le manuel n’écrit que le nom des commandes dans son front matter. Pour livrer de nouvelles commandes avec un manuel, faites un paquet d’outils d’extension et un paquet de compétences, et publiez-les séparément.

Outils : toutes les commandes de cet article utilisent la ligne de commande `buckyos`. Sur une machine où BuckyOS est installé, c’est `/opt/buckyos/bin/buckyos` ; dans un projet où le websdk est installé (paquet npm `buckyos`), vous pouvez aussi utiliser `npx buckyos`. L’empaquetage et la vérification fonctionnent hors ligne ; l’installation demande une Zone et un Agent en fonctionnement. Pour préparer l’environnement, voir [Mettre en place l’environnement de développement](dev-environment.md).

## Étape 1 : créer le répertoire

L’exemple suivant fabrique une compétence work qui vérifie des fichiers audio et vidéo, avec le nom de paquet `media-check` et le nom de manuel `media_check` :

```text
media-check/
└── skills/
    └── cmd_skills/
        └── media_check/
            ├── SKILL.md
            └── references/
                └── no-duration.md
```

`skills/` est le contenu du paquet. Les règles sont les suivantes :

- Chaque compétence est `<répertoire du type>/<name>/SKILL.md`, éventuellement avec des fichiers sous `references/`. Un paquet peut contenir plusieurs compétences, et mélanger les trois types.
- Un répertoire de compétence ne peut rien contenir d’autre que `SKILL.md` et `references/` ; sinon, tout le paquet est refusé. Un `.md` isolé placé directement sous `cmd_skills/` n’est pas une compétence et est refusé lui aussi. Les autres fichiers à la racine de `skills/` (comme un `README.md`) ne provoquent pas d’erreur : le résultat de la vérification les liste dans `ignored_files`, et ils ne sont pas placés sur l’Agent à l’installation.
- Tous les fichiers doivent être du texte UTF-8. En présence d’un répertoire `tools/` ou d’un fichier non textuel, tout le paquet est refusé.
- `<name>` ne peut contenir que des lettres, des chiffres, `_`, `-` et `.`, ne peut pas commencer par `.`, et fait au plus 200 caractères. Il est conseillé de n’utiliser que des minuscules, des chiffres, `_` et `-`.

## Étape 2 : écrire SKILL.md

### front matter

`SKILL.md` commence par un front matter encadré par deux lignes `---` :

```markdown
---
name: media_check
description: Check a delivered audio or video file with ffprobe — duration, codecs, resolution. Use it when a work must confirm that a media file it produced or received meets a stated length or format.
requires: a runtime with ffprobe (an extension package or the owner's own install)
commands: ffprobe
scope: work
---
```

Le front matter n’est pas du YAML complet. L’analyseur lit `key: value` ligne par ligne et retire les guillemets autour des valeurs. Écrivez chaque champ sur une ligne et séparez les éléments d’une liste par des virgules ; n’écrivez ni valeurs sur plusieurs lignes ni listes sous la forme `- item`.

| Champ | Valeur | Vérification | Remarques |
| --- | --- | --- | --- |
| `name` | Le nom du manuel | S’il est présent, il doit être identique au nom du répertoire, sinon le paquet est refusé | Facultatif |
| `description` | Une ou deux phrases | Avertissement `no_description` s’il manque | Dites ce que fait le manuel et quand l’utiliser. Quand un Agent choisit ses manuels, il ne voit que cette ligne |
| `requires` | Texte libre | Non vérifié | Une condition préalable pour les humains, affichée dans la liste des manuels |
| `commands` | Noms de commandes, séparés par des virgules | Seules les compétences work peuvent l’avoir ; refusé dans les compétences plan et goal | Ne listez que les commandes hors des commandes standard |
| `scope` | `work`, `ui`, `ui, work` | Les autres valeurs sont refusées ; seules les compétences work peuvent l’avoir | `work` par défaut |
| `platforms` | Une combinaison de `linux`, `macos`, `windows` | Les autres valeurs sont refusées | Aucune restriction par défaut. Les manuels qui ne fonctionnent que sur certains systèmes sont déconseillés ; ne l’écrivez que si c’est vraiment le cas. Quand il est déclaré, une session dont le système de l’environnement d’exécution n’en fait pas partie ne reçoit pas le manuel, et un travail désigné pour un tel environnement d’exécution est refusé |

Les compétences plan et goal ne peuvent pas avoir `commands` ni `scope` ; elles n’ont en général que `name`, `description` et `requires`. La ligne `baseline` des anciens manuels n’est plus nécessaire : elle est lue puis ignorée, et les vérifications ne la regardent pas.

`commands` n’a pas besoin de lister les outils fournis avec le shell ni les commandes standard de BuckyOS (`agent-session`, `buckyos`, `aicc-tool`, les commandes de génération de médias, etc. ; la liste complète est `STANDARD_TOOLS` dans `src/frame/lib_opendan/src/baseline.rs`). Écrire ou non `commands` ne change rien ni à la possibilité d’installer le paquet, ni à la possibilité pour l’Agent d’utiliser le manuel. Il sert seulement à l’affichage : la page Compétences, `skill status` et le plan d’installation montrent de quel paquet d’outils d’extension vient chaque commande, et si la Zone a installé ce paquet. Le système ne vérifie pas les commandes avant qu’un manuel soit utilisé ; on ne sait si une commande est là qu’au moment où elle s’exécute. Les éléments en ligne des paquets d’outils d’extension (comme le navigateur d’`ext-core`) sont téléchargés à leur première utilisation ; voir [xllm : Agent Runtime](../../doc/fr/xllm-agent-runtime.md).

### Corps

Le corps est ce que lit le modèle. Les points suivants décident de son utilité :

- Placez les commandes à exécuter dans des blocs de code `bash` ou `sh`. L’outil de vérification repère dans ces blocs les commandes que le manuel utilise réellement et les compare avec `commands` ; indiquez le langage des blocs de code écrits dans d’autres langages.
- Dites ce qui compte comme réussi. Par exemple : « Success : every stated requirement is met by a value read from this output ; report the values you read. » Les critères de validation sont ce qui manque le plus souvent aux modèles.
- Écrivez les pièges, pas les généralités. Le modèle sait déjà se servir d’un shell ; la valeur d’un manuel tient aux options, à l’ordre et aux pièges propres à ce scénario.
- Ne recopiez pas de descriptions d’interface qui vont se périmer ; indiquez plutôt de consulter `--help`, `buckyos command describe` ou le code source.
- Maîtrisez la longueur. Le corps d’une compétence work entre en entier dans le prompt de la session. Il est conseillé qu’un manuel d’interface ne dépasse pas 16 KiB et qu’un manuel plan ne dépasse pas 3 KiB ; au-delà, vous recevez un avertissement. Placez les longs tableaux, les procédures peu courantes et les exemples complets dans `references/`, et indiquez dans le corps quand lire quel chemin. Écrivez le chemin tel qu’il sera après l’installation, par exemple `$OPENDAN_AGENT_ROOT/cmd_skills/media_check/references/no-duration.md`.
- Une compétence plan dit « comment découper, dans quel ordre, comment valider », et dit « cette étape a besoin d’un manuel qui fait X ». Elle n’écrit pas de commandes concrètes, ni de formes qui désignent des manuels comme `create-worksession` ou `--cmd-skill`.
- Ne recopiez ni clés, ni jetons, ni données personnelles.

Les éléments suivants ne sont pas des erreurs, mais ils sont présentés au propriétaire comme avertissements de risque à l’installation ; évitez-les sauf nécessité : faire télécharger un script par l’Agent et l’exécuter directement (`curl … | sh`), installer des logiciels avec un gestionnaire de paquets (`apt-get`, `pip install`, `brew install`, etc.), demander les droits root (`sudo`), écrire des variables en majuscules dont le nom ressemble à un secret (contenant `TOKEN`, `SECRET`, `PASSWORD`, `API_KEY`, etc.).

Le corps de `media_check` :

````markdown
# media_check

Read the facts of the file as JSON and check them against what the work asked for:

```bash
ffprobe -v error -show_format -show_streams -of json "<file>"
```

- Duration: `format.duration`, in seconds.
- Video size: `width` and `height` of the stream whose `codec_type` is `video`.

Success: every stated requirement is met by a value read from this output; report the values you read.

For containers that report no duration, read `$OPENDAN_AGENT_ROOT/cmd_skills/media_check/references/no-duration.md`.
````

Les manuels fournis avec le modèle d’Agent Jarvis (dans le dépôt, sous `src/apps/jarvis_agent/agent/cmd_skills/` et les répertoires voisins) sont des références toutes prêtes. Parmi eux, `skill_authoring` est le guide de format que suit l’Agent quand il écrit lui-même des manuels ; son contenu correspond à cette section.

## Étape 3 : générer les métadonnées du paquet

Exécutez dans le répertoire du projet :

```bash
cd media-check
buckyos --non-interactive pikg init . --name media-check --owner did:bns:<votre-nom> --kind agent-skills --source ./skills
```

Comme `skills/` existe déjà, la commande ne génère que deux fichiers (quand le répertoire source n’existe pas, elle écrit aussi un squelette). `dapp_meta/app.json` est l’identité du paquet ; voici le résultat avec `--owner did:bns:devtest` :

```json
{
  "schema_version": 1,
  "did": "did:bns:media-check.devtest",
  "name": "media-check",
  "version": "0.1.0",
  "owner": "did:bns:devtest",
  "author": "did:bns:devtest",
  "show_name": "media-check",
  "categories": ["agent_skills"],
  "permissions": [],
  "selector_type": "single",
  "service_config_tips": {}
}
```

`categories` doit valoir `["agent_skills"]`. L’AppId du paquet est déduit de `did` ; ici, c’est `media-check.devtest.bns.did`. Toutes les règles de version qui suivent s’appliquent selon l’AppId.

`dapp_meta/pikg.json` décrit l’empaquetage : un unique sous-paquet, `agent_skills`, dont le contenu est pris dans `../skills` et la sortie écrite dans `../dapp_dist`, avec le nom de fichier `media-check-0.1.0.pikg`.

## Étape 4 : vérifier en local

```bash
buckyos pikg doctor ./dapp_meta
```

Exécutez-la dans le répertoire du projet. Par défaut, la ligne de commande ne peut lire que le répertoire courant, les chemins donnés dans la commande et quelques répertoires système. Si vous l’exécutez ailleurs, le `../skills` désigné par `pikg.json` sort de la zone lisible, et vous obtenez une erreur `metadata_schema` (« read access is outside system-default », ou `developer-default` avec `npx buckyos`). Ajoutez alors l’option globale `--allow-read <répertoire du projet>` ; il en va de même pour les autres fichiers utilisés plus loin (comme la clé servant à signer).

La sortie est en JSON. Regardez deux endroits : `data.healthy`, et l’élément nommé `skill_lint` dans `data.checks`. Quand `media-check` passe, cela donne (extrait) :

```json
{
  "name": "skill_lint",
  "status": "ok",
  "digest": "sha256:…",
  "skills": [{ "kind": "work", "name": "media_check", "scope": "work", "size": 518, "commands": ["ffprobe"] }],
  "warnings": []
}
```

Les vérifications se rangent en deux groupes. Les problèmes qui empêchent l’installation sont des erreurs : le `status` de `skill_lint` vaut `error` et `healthy` vaut `false`. Il s’agit d’une organisation incorrecte, d’un `SKILL.md` manquant, d’un répertoire `tools/`, d’un fichier qui n’est pas en UTF-8, d’une valeur fixe mal orthographiée, d’un `name` différent du nom du répertoire, ou d’une compétence plan ou goal qui a `scope` ou `commands`. Par exemple, un paquet qui contient `tools/install.sh` reçoit :

```text
`tools/install.sh`: a skill is text only and brings no command or install script; publish the commands as an extension package and name them in the manual's `commands`
```

Tout le reste est listé dans `warnings`. Chaque avertissement a `code`, `level`, `where` et `note`, et n’affecte pas `healthy` :

| `code` | Niveau | Signification |
| --- | --- | --- |
| `no_description` | Moyen | Pas de `description` |
| `undeclared_commands` | Faible | Un bloc de code utilise une commande que `commands` ne liste pas |
| `unused_commands` | Faible | Une commande est listée dans `commands`, mais le corps ne la mentionne pas |
| `ui_manual_large` | Faible | Un manuel d’interface dépasse 16 KiB |
| `plan_manual_large` | Faible | Un manuel plan dépasse 3 KiB |
| `plan_depends_on_commands` | Moyen | Un manuel plan contient des commandes ou des formes qui désignent des manuels |
| `network_script` | Élevé | Une construction du type `curl … \| sh` |
| `package_manager` | Moyen | Un gestionnaire de paquets est utilisé |
| `privilege` | Élevé | `sudo` est utilisé |
| `secrets` | Moyen | Une variable dont le nom ressemble à un secret apparaît |
| `ui_scope` | Moyen | `scope` contient `ui` |

Attention : même quand la vérification trouve des erreurs, `doctor` lui-même sort avec le code 0 ; un script doit donc tester `healthy`. Le `build` de l’étape suivante échoue directement en cas d’erreur.

## Étape 5 : empaqueter

```bash
buckyos pikg build ./dapp_meta
buckyos pikg pack ./dapp_dist
buckyos pikg info ./dapp_dist/media-check-0.1.0.pikg
```

`build` empaquette `skills/` dans `dapp_dist/agent_skills.tar.gz`, et génère `APPDOC.json` (le document de métadonnées du paquet), `PACKAGE_META.json` et `.buckyos-pikg-dist.json`, qui enregistre le résultat de la construction. `build` et `pack` refont tous deux les mêmes vérifications ; en cas d’erreur, ils ne produisent rien et signalent `SKILL_LINT_FAILED` (code de sortie 6), avec chaque problème listé dans `details.errors`.

`pack` génère `dapp_dist/media-check-0.1.0.pikg` (environ 3 KB dans cet exemple) et le vérifie sur-le-champ. `info` vérifie strictement tout le paquet, puis affiche son identité. Pour cet exemple, les points essentiels sont :

| Champ | Valeur |
| --- | --- |
| `valid` | `true` |
| `app.app_type` | `agent_skills` |
| `app.app_id` | `media-check.devtest.bns.did` |
| `subpackages[0].pkg_id` | `all.agent_skills.media-check.devtest.bns.did#0.1.0` |
| `app_doc_form` | `unsigned` (pas encore signé) |
| `signature_validation` | `not-present` |
| `offline_content_validation` | `passed` |

`test/skills_pikg_sample/` dans le dépôt est un exemple complet, avec une compétence work et une compétence plan. Vous pouvez le copier ailleurs et refaire ces étapes avec lui.

## Étape 6 : installer sur votre propre Agent

### Qui peut installer

| Source | Qui peut installer |
| --- | --- |
| Paquet `.pikg` (fichier ou URL) | Le propriétaire de l’Agent, s’il est administrateur de la Zone. Un Agent en lecture-écriture du propriétaire peut aussi installer pour le compte du propriétaire, à condition que le niveau de risque du paquet ne soit pas « élevé » |
| Répertoire, brouillon | Uniquement le propriétaire de l’Agent |

Le niveau de risque d’un paquet dépend de sa signature et de sa provenance ; les règles sont dans la section « Autorisations » de [xllm : cmd_skills](../../doc/fr/xllm-cmd-skills.md). En tant que développeur, retenez deux points : un paquet non signé installé depuis une URL a un niveau de risque élevé ; et quand un Agent installe un paquet non signé, celui-ci compte aussi comme élevé, si bien que la commande s’arrête avec `PASSWORD_REQUIRED` et indique la commande que le propriétaire doit exécuter. Un Agent en lecture seule ne peut rien installer (`PERMISSION_DENIED`).

### Installer en ligne de commande

Exécutez en tant que propriétaire (`buckyos auth whoami` affiche l’identité courante ; l’identifiant de l’Agent se trouve avec `buckyos agent list` : c’est l’AgentId complet, par exemple `jarvis.test.buckyos.io`) :

```bash
# En développement, installer directement le répertoire ; le nom du paquet est celui du répertoire
buckyos skill install ./skills --agent <agent_id>

# Installer le paquet construit
buckyos skill install ./dapp_dist/media-check-0.1.0.pikg --agent <agent_id>

# Si le paquet est en ligne, on peut aussi donner une URL
buckyos skill install https://example.com/media-check-0.1.0.pikg --agent <agent_id>
```

L’installation se fait en deux temps. D’abord, l’Agent génère un plan d’installation, sans rien écrire. Le plan indique chaque manuel, ce qu’il remplacera, ce qui sera supprimé, la décision de version, le paquet d’outils d’extension dont vient chaque commande et si la Zone a installé ce paquet (le terminal ne liste que les commandes qu’aucun paquet installé ne fournit), et les avertissements de risque (les risques liés au contenu du tableau de l’étape précédente, plus le remplacement d’un manuel du même nom, l’absence d’empreinte de paquet pour une installation depuis un répertoire, etc.). Dans un terminal, la question `[y/N]` est posée. En exécution non interactive, ajoutez l’option globale `--yes` (par exemple `buckyos --yes skill install …`) ; sinon, la commande se termine avec `CONFIRMATION_REQUIRED`, et le détail de l’erreur contient le plan. Après confirmation, l’Agent vérifie l’empreinte du plan et copie les fichiers ; rien ne s’exécute.

Un `.pikg` fait au plus 64 MiB. La ligne de commande le vérifie d’abord en local, le dépose dans la Zone par le panneau de configuration, puis l’Agent le relit lui-même, le vérifie de nouveau et détermine son niveau de risque.

Le plan ne vérifie les commandes sur aucun environnement d’exécution. Un paquet d’outils d’extension non installé n’empêche pas l’installation ; quand il est nécessaire, un administrateur de la Zone l’active avec `buckyos ext-tools enable <paquet>`.

En développement, installer et réinstaller depuis un répertoire est le plus pratique. Un paquet installé depuis un répertoire a pour identité le nom du répertoire et n’est soumis à aucune règle de version : modifiez le manuel et installez de nouveau ; ses manuels sont mis à jour, et ceux qui ne sont plus dans le répertoire sont supprimés.

### Installer depuis l’interface

Ouvrez le `.pikg` dans Fichiers, dans Desktop. La boîte de dialogue d’installation du système vous demande de choisir un de vos Agents, affiche le même plan, et installe après votre confirmation. Une fois l’installation terminée, vous pouvez ouvrir directement la page Compétences de cet Agent. La page Compétences permet aussi de consulter, désactiver et supprimer des manuels, et de gérer les brouillons et l’ensemble de manuels d’interface.

### Après l’installation

```bash
buckyos skill list --agent <agent_id>
buckyos skill status --agent <agent_id>
```

`list` liste les manuels de l’Agent ; ceux qui ont été installés indiquent leur origine, ainsi que le paquet et la version dont ils viennent. Ajoutez `--stats` pour voir combien de fois chaque manuel a été utilisé par des sessions, et combien de sessions de travail n’ont pris aucun manuel. `status` indique, pour chaque compétence work, son `scope`, si elle est désactivée, les plateformes déclarées, et de quel paquet d’outils d’extension vient chaque commande et si la Zone a installé ce paquet.

Un manuel installé ne s’applique qu’aux sessions de travail créées ensuite ; les sessions de travail existantes continuent d’utiliser la version figée à leur création. Les compétences work sont choisies d’après leur `description` par celui qui crée la session de travail ; vous pouvez aussi demander directement à l’Agent, dans une conversation, d’utiliser ce manuel pour une tâche. Un manuel dont le `scope` contient `ui` n’entre pas automatiquement dans les conversations après l’installation : le propriétaire doit l’ajouter à l’ensemble de manuels d’interface :

```bash
buckyos skill ui-add media_check --agent <agent_id>
```

Une fois ajouté, les nouvelles conversations le prennent immédiatement ; les conversations existantes le prennent à la prochaine compression de leur historique, ou quand elles reprennent après plus d’une heure d’inactivité. `ui-list` affiche l’ensemble actuel, `ui-remove` en retire un manuel, et `ui-reset` rétablit le réglage du modèle. Pour que les nouvelles sessions ne prennent pas un manuel pendant un temps, désactivez-le avec `disable <name>`, et réactivez-le avec `enable <name>`.

## Publication et mise à jour

Après avoir modifié un manuel, augmentez `version` dans `dapp_meta/app.json`, refaites `build` et `pack`, et installez de nouveau. L’Agent reconnaît les paquets par leur AppId :

- une version supérieure est une mise à niveau ; les manuels absents de la nouvelle version sont supprimés ;
- une même version au contenu strictement identique peut être réinstallée ;
- une même version au contenu différent, ou une version inférieure, est refusée. Changez donc toujours le numéro de version quand vous changez le contenu.

Quand le nom d’un manuel est le même que celui d’un manuel d’une autre origine (fourni avec le modèle, local, ou venu d’un autre paquet), l’installation est refusée par défaut ; ajoutez `--replace` pour le remplacer. Désinstallez un paquet entier avec `buckyos skill uninstall <app_id> --agent <agent_id>` : les manuels du modèle qu’il avait remplacés sont restaurés ; supprimez un manuel isolé avec `remove <name>`.

Signez le paquet avant de le distribuer à d’autres :

```bash
buckyos pikg sign ./dapp_dist/media-check-0.1.0.pikg
```

La commande signe l’AppDoc avec la clé privée de l’identité courante et écrit `APPDOC.jwt` (en conservant aussi `APPDOC.json`). L’identité courante est celle choisie avec `--identity` ; si aucune n’est choisie, c’est la seule identité qui peut être trouvée. Exécutée sur un nœud BuckyOS, la ligne de commande utilise par défaut l’identité de l’appareil local : pour signer sur un nœud, choisissez donc votre propre identité avec `--identity`, ou utilisez `--key` ci-dessous. Une clé privée qui n’existe que dans le portefeuille de BuckyOS App ne peut pas signer ici.

Vous pouvez aussi donner directement la clé avec `--key <fichier PEM de clé privée Ed25519> --did <DID>`, et utiliser `--out` pour écrire dans un autre fichier au lieu d’écraser le paquet d’origine. La signature ne change pas l’identifiant d’objet de l’AppDoc, seulement l’empreinte du paquet entier ; le résultat contient l’ancienne et la nouvelle empreinte. Pour un paquet signé, `info` affiche `app_doc_form: both`, `signature_validation: verified` et `signature.signer_did`. `info` vérifie seulement que la signature correspond à la clé publique contenue dans le paquet ; qui est le signataire, et s’il est digne de confiance, c’est à la Zone qui installe d’en juger.

Pour les manuels empaquetés dans un Agent, signez avec `buckyos pikg sign <pikg> --as-agent` : c’est la Zone qui signe, avec la clé privée propre de cet Agent, et la clé ne quitte pas la Zone. Un tel paquet compte comme auto-signé dans cette Zone, son niveau de risque est faible, et l’Agent peut l’installer sur lui-même sans le mot de passe du propriétaire.

Pour l’instant, distribuer consiste à remettre le fichier `.pikg` à l’autre partie, ou à le placer à une adresse HTTPS. `buckyos skill install` n’accepte pas comme source un DID du répertoire d’applications (il signale `SKILL_SOURCE_UNSUPPORTED`), et le `buckyos app install` ordinaire n’installe pas non plus ce type de paquet (il signale `SKILLS_NOT_AN_APP`).

## Une autre voie : laisser l’Agent rédiger

Si vous avez déjà des instructions dans un autre format (par exemple le `SKILL.md` d’un autre produit d’Agent, ou le manuel d’utilisation d’un outil), vous pouvez les confier à l’Agent pour qu’il les réécrive en brouillon, que le propriétaire examine avant de l’installer :

```bash
buckyos skill import ./notes.md --agent <agent_id> --name notes-to-slides
buckyos skill drafts --agent <agent_id>
buckyos skill draft-show notes-to-slides --agent <agent_id>
buckyos skill install --draft notes-to-slides --agent <agent_id>
```

`import` accepte aussi une URL ou l’entrée standard (`-`). `--scope work|ui|plan` indique le type voulu, et `--runtime` fixe l’environnement d’exécution sur lequel sont vérifiées les commandes mentionnées dans le texte. L’Agent ouvre une session de travail qui découpe le texte selon les types adéquats, les écrit au format fixé, vérifie les commandes utilisées, et écrit dans `draft.json` une explication des risques à l’intention du propriétaire. Le brouillon est placé dans `skills_drafts/<slug>/` de la racine d’Agent et n’a aucun effet tant qu’il n’est pas installé ; si vous n’en voulez pas, supprimez-le avec `draft-discard`. Demander à l’Agent dans une conversation de « faire une compétence de ce texte » a le même effet.

## Implémentation

- `src/frame/lib_opendan/src/skills.rs` : vérification de l’organisation des paquets (`place`), règles de lint, plans d’installation et avertissements de risque, paquet d’outils d’extension dont vient chaque commande (`command_sources`), application des règles de version, mise à jour des paquets installés depuis un répertoire, installation et suppression, brouillons
- `src/frame/lib_opendan/src/protocol/behavior.rs` : analyse du front matter et validation des valeurs fixes
- `src/frame/lib_opendan/src/ids.rs` : les règles de caractères des noms de manuels (`validate_session_id`)
- `src/frame/lib_opendan/src/baseline.rs` : la liste des commandes standard `STANDARD_TOOLS`
- `src/frame/opendan/src/skill_packages.rs` : lecture des paquets de compétences depuis la Zone, autorisations d’installation
- `src/frame/opendan/src/service.rs`, `home.rs` : l’interface `skills.*` du service d’Agent et les vérifications d’autorisations ; `home.rs` lit les paquets d’outils d’extension de la Zone et indique d’où viennent les commandes pour le plan d’installation et `skills.status`
- `src/kernel/buckyos-api/src/pikg_trust.rs` : niveaux de sécurité, niveaux de risque et règles de version des PIKG (`decide_version`)
- `src/kernel/buckyos-api/src/app_doc.rs` : le type de paquet `agent_skills`
- `src/frame/control_panel/src/agent_signing.rs` : la signature `--as-agent`
- `src/frame/desktop/src/sysdlg/app_installer/KindFlows.tsx` : le parcours des paquets de compétences dans la boîte de dialogue d’installation du système
- `src/frame/opendan/web/src/pages/Skills.tsx` : la page Compétences de l’Agent
- `src/apps/jarvis_agent/agent/cmd_skills/skill_authoring/` : le guide de format que suit l’Agent pour écrire des manuels et des brouillons
- `src/apps/jarvis_agent/agent/behaviors/skill_import.toml` : le comportement qui réécrit un texte en brouillon
- `test/skills_pikg_sample/` : exemple de paquet de compétences
- `cli/modules/skill.ts` du dépôt `buckyos-websdk` : la commande `buckyos skill`
- `cli/modules/skill_lint.ts` du dépôt `buckyos-websdk` : les vérifications des compétences dans `pikg doctor`, `build` et `pack`
- `cli/modules/pikg.ts`, `pikg_archive.ts`, `pikg_protocol.ts` du dépôt `buckyos-websdk` : `init`, `doctor`, `build`, `pack`, `info` et `sign` de `buckyos pikg`
- `cli/runtime/host.ts` du dépôt `buckyos-websdk` : les périmètres de lecture et d’écriture de la ligne de commande (`--allow-read`)
- `cli/core/identity.ts` du dépôt `buckyos-websdk` : l’identité utilisée quand aucune n’est choisie

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Guide de développement d’Agents OpenDAN](../../design/sdk/OpenDAN_Agent_Dev_Guide.md) (§2.4 skills)
- [Types de paquets PIKG](../../design/pikg/types.md)
