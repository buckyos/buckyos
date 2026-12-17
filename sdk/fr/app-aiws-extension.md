<!-- source: sdk/zh_CN/app-aiws-extension.md blob: f12e4ce128f5b41831447d39de59d45cc7f181ec -->
# Extensions AiWorkspace

AiWorkspace (espace de travail IA, abrégé aiws dans le code) est un espace de travail structuré que les personnes et les Agents modifient ensemble : un espace de travail contient des canevas (les pages de l’espace de travail), des tables, du texte enrichi et d’autres données, et les canevas portent toutes sortes de contrôles (des éléments d’interface qu’on peut installer et combiner dans un espace de travail). Une extension AiWorkspace, c’est un contrôle que vous écrivez vous-même. Cet article s’adresse aux développeurs qui veulent écrire des contrôles pour AiWorkspace. À la fin de la lecture, vous saurez ce que sont les trois sortes de contrôles, comment s’organise un répertoire source, comment compiler et déboguer dans votre propre espace de travail, comment exporter et empaqueter des contrôles pour que d’autres les utilisent, et comment faire d’un canevas un modèle.

Pour la conception d’AiWorkspace lui-même, voir [AiWorkspace](../../doc/fr/aiworkspace.md).

## Qu’est-ce qu’une extension de contrôle

Un contrôle d’extension a deux parties :

- La définition : l’implémentation du contrôle, compilée à partir d’un répertoire source et enregistrée dans l’espace de travail. La définition emporte un instantané du code source de cette compilation.
- L’instance : un bloc sur un canevas, qui fait référence à une définition et n’enregistre que ses propres surcharges : les propriétés (`config`), les données liées (`bindings`) et les gestionnaires d’événements (`on`).

Quand vous modifiez le code source et recompilez, toutes les instances qui font référence à cette définition s’affichent aussitôt avec la nouvelle implémentation ; les propriétés, les liaisons et la position propres aux instances ne changent pas.

Un contrôle d’extension n’est pas un service : installer un paquet de contrôles ne crée pas d’instance d’application et ne lance aucun processus. Le code d’un contrôle HTML s’exécute dans le navigateur de la personne qui ouvre l’espace de travail ; quand le contrôle écrit des données, il le fait par l’interface que fournit l’hôte, et c’est l’hôte qui se charge de la vérification des autorisations, du traitement des conflits et de l’annulation.

Chaque contrôle a une identité `<author_did>#<name>`, par exemple `did:bns:alice#hello-kpi`. `name` respecte `[a-z0-9][a-z0-9._-]{0,63}`, et l’identité entière fait au plus 128 octets. `author_did` n’est qu’une étiquette, que le système ne vérifie pas ; pour vraiment prouver qui est l’auteur, on s’appuie sur la signature du paquet de contrôles. Quand d’autres récupèrent, modifient et recompilent votre contrôle, l’auteur indiqué dans l’identité reste vous.

Le processus complet, de l’écriture à la réutilisation :

```mermaid
flowchart LR
  S["Répertoire source"] -->|aiws build| D["Définition dans l’espace de travail"]
  D -->|insertion| I["Instance sur un canevas"]
  D -->|ext-export| P["Paquet de contrôles .pikg"]
  P -->|installation| L["Bibliothèque de contrôles de l’utilisateur"]
  D -->|ext-export --install| L
  L -->|ext-import| D2["Définition dans un autre espace de travail"]
```

## Trois sortes de contrôles

| Sorte | Implémentation | Ce qui s’exécute | Adapté à |
| --- | --- | --- | --- |
| Déclaratif (`declarative`) | Un fichier JSON qui liste les éléments à afficher | Aucun code ne s’exécute ; l’hôte l’interprète | Cartes d’indicateurs, barres de statistiques, listes simples |
| HTML (`html`) | HTML, CSS, JavaScript | S’exécute dans une iframe du navigateur de la personne qui regarde, et lit et écrit les données via l’objet hôte `aiws` ; ne s’exécute automatiquement que s’il est approuvé | Interactions et affichages personnalisés |
| Composite (`composite`) | Une description de disposition : emplacements, habillage, événements | Aucun code ne s’exécute ; les enfants sont de vrais blocs du canevas | Agencer plusieurs blocs en un panneau |

Utilisez le déclaratif chaque fois que c’est possible : aucun code ne s’exécute et aucune approbation n’est nécessaire. Utilisez le HTML quand il faut une interaction personnalisée. Utilisez le composite quand il faut agencer d’autres contrôles ou du texte enrichi dans un même cadre.

## Exemples

Le dépôt contient deux groupes d’exemples, à consulter au fil de la lecture :

- `src/frame/aiworkspace/examples/hello-controls/` : un paquet de contrôles complet. Le scénario est une table de tâches `tasks` (champs `title`, `status`, `hours`, `owner`) :
  - `controls/hello-kpi/` : déclaratif ; affiche le nombre de tâches, le total des heures et la répartition par état ;
  - `controls/hello-card/` : HTML ; affiche une tâche sous forme de carte, un clic sur « Done » passe l’état à `done` et déclenche l’événement `completed` ; il emporte une ressource image ;
  - `controls/hello-board/` : composite ; un panneau avec un titre qui contient une colonne de `hello-card` ; il dépend de `hello-card` et fait remonter le `completed` des cartes comme son propre `card_done` ;
  - `templates/team-board.template.json` : à quoi ressemble une entrée de modèle ;
  - `aiws-manifest.json` : le manifeste du paquet.
- `src/frame/aiworkspace/examples/control-examples/` : quatre contrôles qui utilisent des capacités plus récentes : écran TV (`tv-screen`, un emplacement média qui lit en synchronisation avec l’horloge du service), visibilité limitée (`time-limited`, un emplacement visible pendant un certain temps après sa première ouverture), vote photo (`photo-vote`, projections, choix ou création d’une table de données au placement, action d’initialisation) et écoute à plusieurs (`listen-together`, un contrôle HTML qui décide lui-même de ses liaisons, transfert d’actions, état personnel).

## Répertoire source

Un contrôle est un répertoire ; par exemple `hello-card` :

```
hello-card/
├── component.json    interface : identité, sorte, propriétés, liaisons, événements, fichiers d’entrée
├── view.html         entrée (contrôle HTML)
├── style.css
├── behavior.js
├── check.svg         ressource
├── AGENT.md          présentation destinée aux Agents
└── .aiws-build.json  privé au client : base de référence de la dernière compilation ou récupération
```

Règles :

- 64 fichiers au plus ; les sous-répertoires sont permis, et le nom d’un fichier est son chemin relatif (par exemple `icons/check.svg`).
- Les fichiers et répertoires dont le nom commence par `.` sont privés au client et n’entrent pas dans l’instantané.
- Chaque fichier du répertoire entre dans l’instantané du code source, que `component.json` le mentionne ou non ; un fichier mentionné par `component.json` mais absent fait échouer la compilation.

### component.json

| Clé | Description |
| --- | --- |
| `manifest_version` | Obligatoire, de `1` à `6` ; voir plus bas |
| `ident` | Obligatoire, `{ "author_did", "name" }` |
| `kind` | Obligatoire, `declarative`, `html` ou `composite` |
| `title`, `description` | Titre (obligatoire, 256 caractères au plus), description (4000 caractères au plus) |
| `host_api` | La version de l’API hôte pour laquelle un contrôle HTML est écrit ; 2 par défaut, 7 au plus |
| `accepts`, `allow_no_source`, `default_size` | Les types possibles de la source de données principale, si l’absence de source de données est permise, la taille par défaut `{ w, h }`. Les contrôles composites n’ont pas les deux premières |
| `config_schema` | Les propriétés de l’instance, un sous-ensemble de JSON Schema : `type`, `enum`, `default`, `required`, `title`, `description`, `minimum`, `maximum`, `minLength`, `maxLength`, ainsi que `properties` et `items` pour l’imbrication. Tout autre mot-clé fait échouer la compilation. Desktop en tire le formulaire des propriétés de l’instance |
| `bindings` | Les entrées de données nommées : `{ "<nom>": { "accepts", "required", "title", "description" } }` ; les noms respectent `[a-z][a-z0-9_]{0,31}`, 32 au plus |
| `events` | Les événements que le contrôle déclenche (voir « Événements et actions ») |
| `actions` | Les actions de la barre d’outils de l’instance, 16 au plus |
| `entry` | L’entrée : un nom de fichier JSON pour le déclaratif ; `{ "html", "css", "js" }` pour le HTML ; `composition.json` pour le composite |
| `assets` | Les fichiers de ressources qui accompagnent le code source ; ils entrent dans l’instantané et le paquet, mais ne sont pas intégrés à la définition |
| `catalog` | L’affichage dans le catalogue d’insertion : `{ "group", "icon", "description" }` |
| `agent` | Le nom du fichier Markdown de présentation destiné aux Agents, 64 Kio au plus |
| `deps` | Les identités des autres contrôles dont il dépend, 32 au plus |

Les fichiers d’entrée et `AGENT.md` sont intégrés à la définition ; la définition entière fait au plus 512 Kio.

`manifest_version` est la version de ce format de fichier ; les nouvelles versions ne font qu’ajouter des clés facultatives. Indiquez au moins la version qui a introduit chaque capacité que vous utilisez ; sinon la compilation vous demande d’augmenter le numéro de version :

| Version | Capacités ajoutées |
| --- | --- |
| 1 | Contrôles déclaratifs et HTML |
| 2 | Contrôles composites, `deps` |
| 3 | `events`, HTML `host_api: 3`, boutons des contrôles déclaratifs, événements et disposition `grid` des contrôles composites |
| 4 | `actions`, HTML `host_api: 4`, projections, emplacements média et visibilité limitée dans le temps des contrôles composites |
| 5 | `on_bind`, `on_init_control` (quoi lier au placement, quoi faire une fois placé), HTML `host_api: 5`, `6` |
| 6 | `category` des modèles dans le manifeste du paquet ; rien de nouveau dans `component.json` |

## Contrôles déclaratifs

L’entrée est un fichier JSON, par exemple le `declarative.json` de `hello-kpi` :

```json
{ "layout": "stack", "items": [
  { "kind": "metric", "label": "Tasks", "bind": "tasks.count" },
  { "kind": "value",  "label": "Hours", "bind": "tasks.sum:hours" },
  { "kind": "bar",    "label": "By status", "bind": "tasks.status" } ] }
```

- `layout` : `stack` (vertical) ou `row` (horizontal).
- Sortes d’éléments : `text`, `value`, `metric`, `bar`, `list`, `badge`, `button` (à partir de `manifest_version` 3, `{ "kind": "button", "label", "emit", "params" }` déclenche un événement).
- Expressions `bind` : le préfixe est un nom déclaré dans `bindings`, suivi de `count` (nombre de lignes), `sum:<champ>`, `avg:<champ>`, `min:<champ>`, `max:<champ>`, ou d’un nom de champ ; `props.<clé>` lit une propriété d’un enregistrement. `bar` compte par champ, et `list` peut limiter le nombre d’éléments avec `limit`.
- `format` : `text`, `number`, `percent`, `currency`.
- `view.items` : un autre ensemble d’éléments utilisé à la place en mode consultation.
- `inspector` : les éléments modifiables du panneau des propriétés ; les sortes sont `text`, `number`, `select`, `boolean`, `color`.

L’hôte interprète ces éléments et n’exécute aucun code.

## Contrôles HTML

Dans `component.json`, indiquez `kind: "html"`, `host_api` et `entry: { "html", "css", "js" }`. Le contrôle s’exécute dans une iframe du navigateur de la personne qui regarde et n’a affaire qu’à l’objet hôte `aiws`. Les tournures de base utilisées dans le `behavior.js` de `hello-card` :

```js
aiws.input('task').props().then(render)                            // lire l’enregistrement lié
aiws.watch('task', () => aiws.input('task').props().then(render))  // suivre les changements de données
done.onclick = () => aiws.record('task').set({ status: 'done' })   // les écritures passent par l’hôte
aiws.ready()                                                       // signaler à l’hôte que le contrôle est prêt
```

L’hôte attend `aiws.ready()` 8 secondes au plus ; chaque appel à l’API hôte attend 20 secondes au plus.

### API hôte

L’hôte prend en charge en même temps toutes les versions de 2 à 7, et chaque contrôle utilise la version qu’il déclare dans `host_api` :

| Version | Membres ajoutés |
| --- | --- |
| 2 | `aiws.bindings`, `aiws.input(name)` (lire des lignes, des champs, du Markdown, des propriétés, des octets), `aiws.watch`, `aiws.table(name).upsert` / `setColumn`, `aiws.record(name).set`, `aiws.text(name).setMarkdown`, `aiws.createBlock`, `aiws.batch`, `aiws.asset(name)`, `aiws.context.config`, `aiws.notify`, `aiws.ready` |
| 3 | `aiws.emit(name, params)`, `aiws.context.interactive` (si l’on est en mode exécution), `parent` / `slot` de `aiws.createBlock` |
| 4 | `aiws.onConfig`, `aiws.serverNow()` (horloge du service), `aiws.userState.get` / `set` (l’état propre à chaque personne), `aiws.mediaUrl` (adresse audio et vidéo où l’on peut se déplacer), `aiws.on('action:<id>')` |
| 5 | `aiws.on('bind')`, `aiws.on('init_control')` : le script décide des liaisons quand le contrôle est placé |
| 6 | `aiws.query(sql, params)` : une requête SQL sur les tables de l’espace de travail |
| 7 | `aiws.mediaUrl` et `input(name).bytes` peuvent demander une version dérivée pour miniature ou intégration au lieu du fichier d’origine |

Quand l’hôte est plus ancien que la définition (le `host_api` de la définition est supérieur aux versions que l’hôte prend en charge), le contrôle s’affiche comme un instantané statique avec la mention « Nécessite l’API hôte n », sans erreur. Avant d’utiliser un membre facultatif, vérifiez qu’il existe, par exemple `typeof aiws.asset === 'function'`.

### Ressources

Les images, polices et fichiers de données sont listés dans `assets` et placés dans le même répertoire. À l’exécution, `aiws.asset(name)` renvoie une URL blob ; `name` doit figurer dans `assets`. Les ressources suivent l’instantané du code source et le paquet, et ne sont pas intégrées à la définition.

### Exécution et confiance

L’iframe n’isole que les styles et les plantages ; ce n’est pas une frontière de sécurité : le code du contrôle s’exécute avec la même origine que la page de l’espace de travail. Les règles d’approbation se trouvent dans [AiWorkspace : autorisations](../../doc/fr/aiworkspace.md#autorisations) ; pour les développeurs, trois points comptent :

- Compiler un contrôle HTML et l’ajouter depuis la bibliothèque de contrôles à un espace de travail exigent tous deux l’autorisation de gérer (`manage`) l’espace de travail ; ainsi, la définition qui y est écrite est approuvée.
- Le navigateur de la personne qui regarde n’exécute automatiquement que les contrôles HTML approuvés ; un contrôle non approuvé ne s’exécute que si cette personne le lance à la main.
- Un contrôle HTML ajouté par un modèle est approuvé directement si le niveau de risque du paquet est faible ou si la personne qui fait l’opération gère la définition ; sinon, il faut attendre qu’une personne disposant de l’autorisation de gérer clique sur « Approuver ce contrôle » dans « Contrôles de l’espace de travail ».

## Contrôles composites

L’entrée d’un contrôle composite est `composition.json`, qui ne décrit que la disposition et n’exécute aucun code. L’exemple de `hello-board` :

```json
{
  "layout": { "algorithm": "stack", "direction": "column", "spacing": "{{config.gap}}", "padding": 12 },
  "slots": {
    "header": { "max": 1, "accepts": ["richtext", "shape"], "placement": "top", "title": "Header" },
    "cards": { "accepts": ["cell:did:bns:alice#hello-card", "richtext"], "min": 0, "placement": "stack", "title": "Cards" }
  },
  "events": { "card_done": { "from": { "slot": "cards", "event": "completed" }, "title": "A card was completed" } },
  "chrome": { "background": "{{config.background}}", "radius": 12, "title": { "text": "{{config.title}}", "slot": "header" }, "empty": "Drop task cards here" }
}
```

- `layout` : un algorithme intégré à l’hôte : `stack` (direction, espacement, marge intérieure), `fixed` (les enfants gardent leurs propres coordonnées) ou `grid` (`columns` de 1 à 12, `gap`). Aucun algorithme n’est chargé depuis un paquet.
- `slots` : 16 au plus. `accepts` indique ce qu’un emplacement accepte : `cell:<identité>` (les instances d’un contrôle donné), un type de vue comme `richtext`, ou `container` ; `min` est le nombre créé à l’insertion, et `max` la limite ; `placement` vaut `top`, `stack`, `bottom` ou `free`.
- `chrome` : arrière-plan, arrondi des coins, bordure, titre, texte de l’état vide.
- Dans une chaîne, `{{config.<clé>}}` prend une propriété de l’instance, ou à défaut la valeur par défaut de `config_schema`.
- `events` : fait remonter un événement d’un contrôle enfant d’un emplacement comme un événement propre au contrôle composite.

Une instance est un conteneur ; le contenu de ses emplacements est fait de vrais blocs du canevas, que l’on peut sélectionner, annoter et faire désigner par un Agent individuellement, et chacun porte un champ `slot`. Après une modification de la disposition ou de l’habillage suivie d’une recompilation, les panneaux existants sont réagencés, et le contenu de l’utilisateur n’est pas recréé.

Les autres contrôles qu’utilise un contrôle composite s’indiquent dans le `deps` de `component.json`. À la compilation, chaque dépendance doit déjà se trouver dans le même espace de travail (sinon `DEP_MISSING` est signalé) ; une définition dont d’autres dépendent ne peut pas être supprimée, et elle est emportée automatiquement à l’exportation.

À partir de `manifest_version` 4, un contrôle composite peut aussi avoir des projections (`projections` : les tables, répertoires, etc. liés, développés selon un gabarit en éléments d’affichage en lecture seule), des emplacements média (`media`) et des emplacements à visibilité limitée dans le temps (`visible`) ; `control-examples` en montre l’usage complet.

## Événements et actions

Un contrôle déclare ses événements dans le `events` de `component.json` (16 au plus ; les types de paramètres sont `string`, `number`, `boolean`, `object` et `entity`). Un contrôle HTML les déclenche avec `aiws.emit`, un contrôle déclaratif avec `button`, et un contrôle composite fait remonter les événements de ses contrôles enfants.

Une instance associe des gestionnaires aux événements dans son propre `on` (un par événement, ou jusqu’à 4) :

| Gestionnaire | Effet |
| --- | --- |
| `{ "kind": "write", "target", "what", "args" }` | Écrit les données liées à l’instance : `recordSet`, `upsert` ou `setMarkdown` |
| `{ "kind": "wish", "wish_id", "inputs" }` | Exécute l’étape suivante d’un bloc de vœu (une case où l’on écrit une demande, qu’un Agent exécute en réécrivant les résultats) |
| `{ "kind": "open", "target" }` | Ouvre une liaison ou une entité |
| `{ "kind": "notify", "text" }` | Affiche une notification locale |

Les chaînes peuvent utiliser `{{event.<paramètre>}}` et `{{config.<clé>}}`. Dans Desktop, après avoir sélectionné un contrôle, on peut modifier ces gestionnaires dans la section « Interaction » du panneau des propriétés.

Un canevas a un mode conception et un mode exécution, que l’on bascule avec ▶ / ✎ dans la barre d’outils. En mode conception, un clic sélectionne et déplace, les événements ne sont pas exécutés, et le coin du bloc indique « non exécuté » ; ce n’est qu’en mode exécution qu’un clic exécute, l’exécutant étant la personne qui a cliqué, avec ses autorisations, et toutes les `write` d’un même événement sont regroupées en un seul commit annulable. Une recompilation, une actualisation ou la réception d’une synchronisation sur un autre appareil ne rejouent pas les événements. Un contrôle HTML ne peut pas déclencher d’événement avant que l’utilisateur y ait cliqué ou appuyé sur une touche pour la première fois.

Les `actions` (à partir de `manifest_version` 4) sont des boutons de la barre d’outils de l’instance, chacun étant `{ id, title, icon, modes, needs, run }`. Outre les quatre gestionnaires ci-dessus, `run` peut aussi être `config` (modifier les propriétés de l’instance elle-même) ou `forward` (transmettre au contrôle HTML en cours d’exécution, qui le reçoit avec `aiws.on('action:<id>')`).

## Développer et déboguer dans votre propre espace de travail

Les étapes ci-dessous utilisent la CLI `buckyos` ; Desktop (interface web) a l’interface correspondante. Pour installer la CLI et se connecter, voir [Mettre en place l’environnement de développement](dev-environment.md).

### Préparer un espace de travail de développement

```bash
buckyos aiws ws-ensure ext-dev --title "Développement de contrôles"
```

Le `workspace_id` renvoyé (de la forme `ws_…`) se passe avec `--workspace` dans les commandes suivantes ; on le note `$WS` ci-dessous. Si un espace de travail du même nom existe déjà, c’est lui qui est renvoyé.

### Créer un répertoire source

Deux façons :

- Desktop : ouvrez l’espace de travail, choisissez « Contrôles de l’espace de travail… » dans le menu principal « Insérer », cliquez sur « Nouveau contrôle… », saisissez le nom, choisissez la sorte et le DID de l’auteur, puis cliquez sur « Créer et compiler ». Desktop crée le squelette dans votre dossier personnel (`/home/<vous>/AI Workspace/<espace de travail>/controls/<nom>/`), le compile aussitôt et place une instance de test sur le canevas. Après avoir sélectionné plusieurs blocs sur un canevas, « Définir comme contrôle… » génère directement un contrôle composite.
- CLI : générez un squelette de paquet dans un nouveau répertoire. L’exemple est un contrôle déclaratif (`aiws/controls/hello/` contient `component.json`, `declarative.json` et `AGENT.md`) ; avec `--composite`, l’exemple est un contrôle composite :

  ```bash
  mkdir hello && cd hello
  buckyos pikg init . --owner did:bns:alice --kind aiws-controls --source ./aiws
  ```

### Compiler

```bash
buckyos aiws build ./aiws/controls/hello --workspace $WS
```

- Les fichiers d’un répertoire local sont téléversés avec la requête ; quand une requête dépasserait 4 Mio, les fichiers les plus gros sont d’abord téléversés dans votre bucket `exports` et transmis par référence. Le répertoire peut aussi être un chemin de la Zone, par exemple `"/home/alice/AI Workspace/Demo/controls/kpi-card"`.
- Une réussite est un commit : la définition, l’instantané du code source et l’enregistrement de compilation sont écrits ensemble, et toutes les instances des canevas sont aussitôt mises à jour. Le résultat contient le `def_entity_id` de la définition et l’identité `ident`, qui sont aussi écrits dans le `.aiws-build.json` du répertoire.
- Un échec ne soumet rien et renvoie `BUILD_FAILED` avec une liste de diagnostics ; chacun a `file`, `line`, `col`, `severity` et `message`, et si nécessaire aussi `code`, les instances concernées `instances` et les définitions qui en dépendent `dependents`.
- `--dry-run` vérifie seulement, sans soumettre. `--watch` suit un répertoire de la Zone et recompile automatiquement quand des fichiers changent, comme « Compiler à l’enregistrement » dans Desktop ; les répertoires locaux ne prennent pas en charge `--watch`, relancez donc `build` vous-même après chaque modification.
- La définition va par défaut dans le dossier `data/extensions` de l’espace de travail ; `--folder` permet d’en changer.

### Placer sur un canevas

Desktop : dans l’onglet « Extensions de l’espace de travail » du catalogue d’insertion, choisissez le contrôle, remplissez le formulaire généré à partir de `config_schema` et de `bindings` (propriétés et données), puis validez.

CLI :

```bash
buckyos aiws place did:bns:alice#hello-kpi --workspace $WS --surface <id du canevas> --bind "tasks=<id d’entité de la table>"
```

Sans `--bind`, les données sont choisies selon les règles par défaut (voir [AiWorkspace : contrôles et composition](../../doc/fr/aiworkspace.md#contrôles-et-composition)) : si l’espace de travail ne contient qu’une seule donnée acceptable, elle est liée directement ; s’il y en a plusieurs et qu’une personne doit choisir, la commande échoue avec `NEEDS_UI` et indique quelle liaison fournir.

### Modifications et travail à plusieurs

- Après une modification du code source et une recompilation, toutes les instances s’affichent avec la nouvelle implémentation.
- Si une modification restreint une interface dont dépendent des instances (par exemple renommer une liaison, ou supprimer un emplacement ou un événement utilisé par des instances), la compilation échoue et liste les instances concernées. Fournissez alors une migration avec `--migration <fichier>`, au même format que pour les mises à niveau (voir « Installation et réutilisation »).
- Quand quelqu’un d’autre doit aussi modifier ce contrôle, il commence par le récupérer : `buckyos aiws pull <def_entity_id> --workspace $WS --out ./hello-kpi --local` obtient l’instantané du code source et la base de référence de l’espace de travail. Il compile une fois ses modifications faites.
- Si quelqu’un a recompilé après votre récupération, votre compilation est refusée (`REVISION_CONFLICT`, motif `BUILD_BASE_STALE`), avec l’invitation à récupérer d’abord puis à fusionner. Ajoutez `--force` si vous voulez vraiment écraser. Le détail du contrôle dans Desktop a les boutons correspondants « Compiler » et « Récupérer ».

### Compiler les exemples du dépôt

Copiez `src/frame/aiworkspace/examples/hello-controls/controls/` dans un répertoire à vous et compilez dans l’ordre des dépendances : d’abord `hello-kpi` et `hello-card`, puis `hello-board` (qui dépend de `hello-card`). Il en va de même pour `control-examples`, par exemple `buckyos aiws build <répertoire>/tv-screen --workspace $WS`.

## Exportation et empaquetage

Les contrôles compilés dans un espace de travail peuvent être exportés en un bundle, puis empaquetés en un paquet `.pikg` (le format de paquet de BuckyOS) :

```bash
buckyos aiws ext-export <id de définition>,<id de définition> --workspace $WS --out ./pack \
  --name hello-controls --version 0.1.0 --owner did:bns:alice --pikg
```

- Ce qui est exporté, c’est la version déjà compilée dans l’espace de travail, pas vos modifications locales pas encore compilées. Les contrôles dont il dépend sont emportés automatiquement, chacun une seule fois.
- La commande écrit `aiws-manifest.json` et `controls/<répertoire>/` sous `./pack/aiws/` ; avec `--pikg`, elle les empaquette aussi en un paquet dans `./pack`. `--migrations` écrit dans le manifeste les migrations permettant de mettre à niveau chaque contrôle depuis ses anciennes versions.
- Avec `--install`, les contrôles sont aussi enregistrés dans votre propre bibliothèque de contrôles, sans administrateur et sans passer par le processus d’installation ; le `pkg_id` dans la bibliothèque est `--name` (ici `hello-controls`). Pour développer seul et réutiliser entre quelques-uns de vos espaces de travail, c’est le plus simple.
- Desktop : dans « Contrôles de l’espace de travail », cochez les contrôles et cliquez sur « Exporter la sélection (n)… » ; vous pouvez choisir « Rendre disponible dans tous mes espaces de travail », « Écrire le bundle dans mon dossier personnel » et « Créer un .pikg ».

Le contenu principal du manifeste du paquet `aiws-manifest.json` : `manifest_version`, `purpose: "aiws"`, la version de l’API hôte `host_api`, `controls` (chacun avec `ident`, `name`, `kind`, `version`, `digest`, `dir`, `title`, `deps`, `migrations`) et `workspace_templates`. `digest` est une empreinte du contenu du répertoire du contrôle : pour chaque fichier du répertoire, on prend `[chemin relatif, sha256 hexadécimal du contenu]`, on trie ces paires par chemin en un tableau JSON, puis on prend le sha256 de ce JSON.

Ne modifiez pas à la main les fichiers d’un bundle : quand `digest` ne correspond pas, l’empaquetage échoue (`INVALID_PACKAGE: ... the files do not match the manifest digest`). Pour changer quelque chose, modifiez le code source, recompilez et réexportez.

`pikg build` vérifie seulement les empreintes des contrôles sans les recalculer, et n’accepte pas le `.aiws-build.json` d’un répertoire source ; donc, dès que vous avez compilé dans le répertoire source ou modifié le code source, empaquetez avec `ext-export --pikg`. Seul un squelette généré par `pikg init` et laissé intact, ou un bundle exporté par `ext-export`, peut être empaqueté directement avec les outils PIKG. Par exemple, après une exportation dans `./pack` avec `ext-export` sans `--pikg`, exécutez dans `./pack` :

```bash
buckyos pikg init . --name hello-controls --owner did:bns:alice --kind aiws-controls --source ./aiws
buckyos pikg build dapp_meta
buckyos pikg pack dapp_dist
buckyos pikg info dapp_dist/hello-controls-0.1.0.pikg
```

Dans `pikg info`, `app_type` vaut `aiws`, et le paquet ne contient qu’un seul sous-paquet `aiws`. Un paquet fait au plus 256 Mio et 4096 fichiers. Signez-le avec `buckyos pikg sign` avant de le publier ; un paquet non signé reçoit un niveau de risque plus élevé à l’installation.

## Installation et réutilisation

### Bibliothèque de contrôles

Chaque utilisateur a sa propre bibliothèque de contrôles, qui contient les paquets de contrôles installés. Les Agents n’ont pas de bibliothèque propre et utilisent celle de leur propriétaire. Les paquets de contrôles préinstallés par le système se trouvent dans la bibliothèque de chaque utilisateur.

- L’installation d’un fichier de paquet est faite par un administrateur de la Zone :
  - Dans « Contrôles de l’espace de travail » de Desktop, cliquez sur « Importer un fichier .pikg… ».
  - `buckyos app install ./hello-controls-0.1.0.pikg` : installe par le panneau de configuration ; l’administrateur peut être connecté par clé privée ou par mot de passe. Avec une connexion par mot de passe, la CLI redemande le mot de passe avant la soumission ; un script ne peut pas le faire de façon interactive et a besoin de la session sudo obtenue dans [Mettre en place l’environnement de développement](dev-environment.md), sinon la commande signale `SUDO_REQUIRED`.
  - `buckyos aiws library install <fichier>` : installe directement dans votre propre bibliothèque, et n’accepte qu’une session en ligne de commande `buckyos` que l’administrateur a ouverte avec une clé privée (voir [Mettre en place l’environnement de développement](dev-environment.md)) ; les sessions ouvertes par mot de passe et celles du panneau de configuration sont refusées avec `PERMISSION_DENIED` (`install:session_not_allowed`), même avec sudo : utilisez alors la commande précédente.
  - L’Agent en lecture-écriture de l’administrateur peut aussi installer, mais quand le niveau de risque du paquet est élevé (par exemple un paquet non signé contenant des contrôles HTML, reçu par un message ou un lien), l’installation échoue avec `PASSWORD_REQUIRED` et doit être confiée au propriétaire, qui confirme avec son mot de passe.
- Ce que `ext-export --install` ou `template export --install` enregistre, ce sont des contrôles de vos propres espaces de travail ; tout utilisateur peut le faire (voir « Exportation et empaquetage »).
- Installer un paquet de contrôles ne crée pas d’instance d’application et ne lance pas de service ; il n’apparaît pas dans `app list`.
- Les versions suivent la gestion sémantique de version : une même version avec un contenu différent, ou une version inférieure, est refusée ; une version supérieure est une mise à niveau.
- Consulter : `buckyos aiws library list` liste pour chaque paquet sa version, son origine, son niveau de risque et qui l’a approuvé, ainsi que les contrôles, dépendances et modèles qu’il contient. Supprimer : `buckyos aiws library remove <pkg_id>`.

### Ajouter à un espace de travail

```bash
buckyos aiws ext-import <pkg_id>#did:bns:alice#hello-board --workspace $WS
```

Le `<pkg_id>` se prend dans `library list` : un paquet installé depuis un fichier a la forme `hello-controls.alice.bns.did`, et un paquet enregistré avec `--install` porte le nom donné à l’exportation, par exemple `hello-controls`. Désigner seulement `hello-board` ajoute aussi d’abord `hello-card`, dont il dépend, le tout en un seul commit ; si l’espace de travail contient déjà un contrôle de même identité, c’est celui-là qui est utilisé. Dans Desktop, c’est « Ajouter depuis ma bibliothèque… » dans « Contrôles de l’espace de travail ».

Un contrôle ajouté n’a pas de répertoire source. Pour le modifier, récupérez-le avec `pull` dans un répertoire à vous, puis compilez vos modifications dans votre propre espace de travail ; l’identité reste celle de l’auteur d’origine, et la provenance est conservée.

D’une Zone à l’autre, exportez d’abord les contrôles et leurs octets dans la Zone où se trouvent les contrôles avec `buckyos aiws library bundle <pkg_id> --out bundle.json`, puis ajoutez-les depuis la Zone de l’espace de travail cible avec `buckyos aiws ext-import --bundle bundle.json --workspace <id de l’espace de travail>`. Si l’espace de travail contient déjà le même contrôle, la version existante est gardée par défaut (le résultat est `satisfied`) ; ce n’est qu’avec `--upgrade` qu’il est mis à niveau vers la version plus récente du bundle.

### Mise à niveau

Quand une nouvelle version est installée dans la bibliothèque, les espaces de travail qui ont déjà ajouté le contrôle ne suivent pas automatiquement. Mettez à niveau dans l’espace de travail :

```bash
buckyos aiws ext-upgrade <id de définition> --workspace $WS [--migration m.json] [--dry-run] [--force]
```

Dans Desktop, « Mettre à jour… » apparaît dans le détail du contrôle.

- Si la version et l’origine sont les mêmes, rien ne se passe.
- Si le contrôle a été recompilé localement après son ajout, la commande renvoie `EXT_LOCAL_CHANGES` et liste les différences ; seul `--force` les écrase.
- Quand la nouvelle version restreint l’interface, la compatibilité est évaluée instance par instance, et les instances incompatibles sont listées dans les diagnostics ; une fois une migration fournie, chaque instance est réécrite dans le même commit. Une migration peut renommer, supprimer et compléter par des valeurs par défaut (propriétés et liaisons), renommer et déplacer des emplacements, et renommer et supprimer des événements, par exemple `{ "did:bns:alice#hello-kpi": { "bindings": { "rename": { "tasks": "items" } } } }`. L’auteur peut aussi écrire les migrations dans le manifeste du paquet, et la mise à niveau les utilise alors par défaut.
- Les contrôles du même paquet dont il dépend sont mis à niveau avec lui, dépendances en premier. Les surcharges et le contenu des instances sont tous conservés.

## Modèles

Un modèle est un instantané d’un espace de travail ou de canevas, publié avec un paquet de contrôles. Il comprend les canevas choisis, les données référencées par ces canevas, les définitions de contrôles qu’ils utilisent (avec leurs dépendances et les instantanés du code source) et les données indiquées.

Pour exporter un modèle : « Enregistrer comme modèle… » dans le menu principal « Canevas » de Desktop, ou :

```bash
buckyos aiws template export --workspace $WS --surfaces <id du canevas> --id team-board --title "Team task board" \
  --param team_name:string:Team --reset tasks --out ./tpl --name team-kit --pikg --install
```

- `--category` : `workspace` (par défaut ; sert à créer un nouvel espace de travail), `canvas` ou `paper` (ajoutés à un espace de travail existant).
- `--param name:type[:default]` : les paramètres à remplir à la création ; le type est `string`, `number` ou `boolean`, et le modèle y fait référence avec `{{params.<nom>}}`.
- `--reset` : vide les lignes de ces tables à la création.
- `--data` : des entités de données supplémentaires à emporter ; `--meta` : des informations complémentaires.
- `--install` : enregistre aussi le modèle dans votre propre bibliothèque de contrôles ; le `pkg_id` est `--name`.

Le résultat de l’exportation est `templates/<id>/` (`snapshot.json`, `objects/`, `chunks/`) plus une entrée dans le `workspace_templates` du manifeste, les contrôles étant dans le paquet. Installer le paquet ne crée pas d’espace de travail à lui seul. Pour l’utiliser :

```bash
buckyos aiws template list
buckyos aiws template create team-kit#team-board --title "Notre équipe" --param team_name=Infra
buckyos aiws template create <pkg_id>#<id du modèle> --workspace $WS --parent /surfaces --seed s1   # catégories canvas et paper : ajoutés à un espace de travail existant
```

Chaque création produit un espace de travail indépendant, que les mises à niveau ultérieures du paquet de contrôles n’affectent pas. Lors d’un ajout à un espace de travail existant, les id sont réattribués d’après `--seed`, et relancer avec la même graine n’ajoute rien en double.

## La présentation destinée aux Agents

`AGENT.md` indique aux Agents à quoi sert le contrôle, quand l’utiliser, quelles données lier, et ce que signifient ses propriétés et ses événements. Les Agents n’ont pas Desktop ; ils utilisent les contrôles par la CLI et cette présentation : trouver le contrôle dans la bibliothèque, lire la présentation, l’ajouter à un espace de travail, le placer sur un canevas. Si un contrôle HTML décide lui-même de ses liaisons (`on_bind: "script"`), la présentation doit dire clairement quels `--bind` fournir lors du `place`. Pour la rédaction, inspirez-vous de l’`AGENT.md` de chaque répertoire de contrôle des exemples.

## Implémentation

- `src/frame/aiworkspace/README.md` : la section « Extension controls », le contrat complet des contrôles d’extension
- `src/frame/aiworkspace/schemas/` : `component.schema.json`, `composition.schema.json`, `block-def.schema.json`, `aiws-manifest.schema.json`, `template.schema.json`, `migration.schema.json`
- `src/frame/aiworkspace/server/src/ext.rs`, `src/frame/aiworkspace/store/src/ext.rs` : les méthodes `ext.*` : compilation, exportation, empaquetage, installation, ajout, mise à niveau, modèles
- `src/frame/aiworkspace/core/src/types.rs` : validation des entités de définition, `manifest_version`, marque d’approbation du code HTML
- `src/frame/aiworkspace/server/tests/ext.rs` : tests qui compilent les contrôles d’exemple
- `src/frame/aiworkspace/examples/` : contrôles d’exemple
- `src/frame/desktop/src/app/aiworkspace/ui/extensions/` : côté Desktop : interpréteur déclaratif (`declarative.tsx`), environnement d’exécution HTML et API hôte (`htmlRuntime.ts`, `bridge.ts`), événements et actions (`events.ts`, `actions.ts`), boîte de dialogue « Contrôles de l’espace de travail » (`ExtensionsDialog.tsx`), Définir comme contrôle (`DefineControlDialog.tsx`), Enregistrer comme modèle (`SaveTemplateDialog.tsx`)
- `src/frame/desktop/src/i18n/aiworkspace/ext.ts` : les textes de l’interface ci-dessus
- `../buckyos-websdk/src/aiws_ext.ts` : vérification du code source, empreintes de contenu, empaquetage des fichiers de compilation, génération de squelette
- `../buckyos-websdk/cli/modules/aiws.ts`, `../buckyos-websdk/cli/modules/aiws_place.ts` : la commande `buckyos aiws`
- `../buckyos-websdk/cli/modules/pikg.ts` : la commande `buckyos pikg` (`--kind aiws-controls`)
- `src/frame/control_panel/src/app_install_frontdoor.rs` : les règles d’installation de `app install` (qui peut installer, quand sudo est nécessaire)

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Principes d’implémentation des extensions de BuckyOS AI Workspace](<../../design/workspace/BuckyOS AI Workspace 扩展实现思路.md>)
