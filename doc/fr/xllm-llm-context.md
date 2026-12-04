<!-- source: doc/zh_CN/xllm-llm-context.md blob: 29602717ecf83ae7de3b0374038fa65bcc7e9ac2 -->
# xllm : contexte LLM

Cet article explique comment BuckyOS fait un appel de modèle : de quelles parties se compose la couche xllm et quel est son rapport avec AICC, puis son abstraction centrale, le contexte LLM. Il montre comment l’entrée d’un appel est construite à partir de templates et de données, comment les outils sont appelés, comment les résultats structurés sont contraints, et ce qui se passe quand le budget ou la fenêtre de contexte ne suffit pas. Il s’adresse aux contributeurs qui veulent comprendre le fonctionnement des Agents, et aux développeurs qui veulent appeler des modèles depuis leurs propres programmes ou pages web. À la fin de la lecture, vous devriez savoir lire la configuration d’un comportement d’Agent et une configuration `.llm_context`, et savoir ce que le modèle reçoit au bout du compte.

## Ce qu’est xllm

xllm est la couche d’appel des LLM et de construction du contexte de BuckyOS. Elle se situe entre AICC et l’Agent :

- En dessous se trouve AICC (AI Compute Center), le point d’entrée unique de la Zone pour les appels d’IA, chargé du routage des modèles, des fournisseurs et de la facturation. AICC ne s’occupe que de « une requête d’inférence entre, une réponse sort ».
- Au-dessus se trouve l’Agent. Un Agent a une identité durable, des sessions, une mémoire et des objectifs, et il est exécuté par OpenDAN (voir [xllm : Agent Runtime](xllm-agent-runtime.md)).

La couche qui manque entre les deux assemble les éléments d’une tâche en un prompt, fait inférer le modèle, appeler des outils, lire les résultats des outils et inférer de nouveau, jusqu’à ce qu’il remette un résultat. Si elle est interrompue en route, si le processus plante ou si le contexte ne tient plus, elle peut reprendre à partir de la progression enregistrée. C’est cette couche que fournit xllm. Elle ne gère ni les sessions, ni l’identité, ni l’état durable : c’est l’hôte qui l’appelle qui en a la charge.

xllm a deux implémentations, en Rust et en TypeScript, avec la même sémantique :

| Partie | Emplacement | Rôle |
| --- | --- | --- |
| `llm_context` | `src/frame/llm_context/` | Le contexte LLM lui-même : la boucle d’une exécution bornée, la suspension et la reprise, les instantanés |
| Couche Runtime d’`agent_tool` | `src/frame/agent_tool/src/` | Moteur de templates, outils et format des résultats, tâches longues, protocole de comportement XML, environnements d’exécution (`runtime/`), SDK xllm (`xllm.rs`) |
| Ligne de commande xllm | `src/frame/agent_tool/src/run_local_llm.rs` | `agent_tool xllm` : le point d’entrée en ligne de commande pour les tâches ponctuelles |
| Version TypeScript | `src/xllm/` du dépôt `buckyos-websdk` | `buckyos/xllm` : la même sémantique des tâches, exécutable dans le navigateur, Node et Deno |

Trois types d’hôtes utilisent xllm :

1. La session d’Agent d’OpenDAN (`libopendan`). Chaque séquence d’inférence de chaque session est un « run assemblé par l’hôte » de xllm : la session décide du prompt et de l’entrée, xllm exécute.
2. La ligne de commande `agent_tool xllm`. Un outil de tâches ponctuelles pour les scripts et les programmeurs : chaque exécution part d’un contexte propre, affiche son résultat une fois terminée, puis s’arrête.
3. Les pages web et les programmes Deno, par `buckyos/xllm` du websdk.

### Rapport avec AICC

xllm appelle les modèles par des adaptateurs de fournisseur. Le type de fournisseur par défaut est `buckyos`, c’est-à-dire l’AICC de la Zone locale :

- Quand le modèle est indiqué par un nom logique (comme `llm.chat` ou `llm.vision`), la requête passe par `helper.llm_chat` d’AICC, et AICC choisit le modèle réel selon sa table de routage.
- Quand le modèle est indiqué par un sélecteur précis (`model@provider` ou `model:variant@provider`), la requête passe par `chat.completions.create`, et AICC ne fait pas de routage logique.

L’autre type de fournisseur est `openai`, qui se connecte directement à n’importe quelle interface compatible OpenAI, sans passer par BuckyOS. xllm peut ainsi fonctionner sur une machine qui n’a pas de Zone.

xllm ne réessaie pas les requêtes de modèle dans la boucle et ne change pas de modèle automatiquement. Quand le service de modèle est momentanément indisponible, le run s’arrête à une position d’où il peut reprendre : un run en ligne de commande se termine « en pause » (code de sortie 3) et peut être poursuivi plus tard avec `--resume` ; une session d’Agent infère de nouveau automatiquement après une temporisation gérée par la couche des sessions (voir [xllm : Agent Runtime](xllm-agent-runtime.md)). Une requête qu’AICC refuse avec un code d’erreur structuré (quota d’usage épuisé, crédits insuffisants, ressource non autorisée) devient telle quelle un échec, remis à l’hôte pour qu’il en informe l’utilisateur.

La version TypeScript reprend à l’identique les noms et les champs JSON de Rust : les enregistrements de run, les instantanés et les versions de protocole sont les mêmes (actuellement RunRecord en version 7, instantanés en version 6, protocole d’exécution `xllm/2`). La cohérence des deux côtés est vérifiée par un jeu de vecteurs de test partagés (`xllm_vectors` côté Rust les génère et les vérifie, le websdk consomme les mêmes vecteurs).

## Pourquoi une couche de contexte LLM

Dans l’industrie, les appels de modèles se font généralement à deux granularités :

- `llm.complete(prompt) → text` : trop bas. Chaque appelant doit assembler lui-même ses prompts, faire tourner la boucle d’outils, gérer les budgets et les nouvelles tentatives, ce qui revient à réécrire un petit runtime d’Agent à chaque endroit.
- `agent.sendMsg(session, msg)` : trop lourd. L’utiliser fait entrer des sessions durables, une machine à états de comportement, une mémoire et des conteneurs, que l’appelant doit tout accepter même s’il veut seulement « exécuter un modèle une fois avec quelques outils ».

Le contexte LLM est la couche intermédiaire : une unité d’exécution LLM à la granularité d’un processus. On peut la comprendre par analogie avec les processus d’un système d’exploitation :

| Système d’exploitation | Contexte LLM |
| --- | --- |
| Bloc de contrôle de processus | `LLMContext` : la requête, l’état d’exécution, les dépendances |
| Registres et pile | `LLMContextState` : l’état d’exécution sérialisable, enregistré sous forme d’instantanés |
| Cession volontaire | `ContextLimitReached` : le contexte va bientôt déborder, en attente que l’hôte réécrive l’historique |
| Interruption externe | Interruption : préempte de l’extérieur l’inférence ou l’outil en cours |
| Reprise de l’exécution | `LLMContext::resume(snapshot, fill, deps)` |
| Être tué | `BudgetExhausted` : tokens, temps ou nombre d’outils épuisé |
| Sortie | `Done`, `Error` |

Un contexte LLM correspond à « une tâche intelligente ». Sa durée de vie est courte : ce n’est pas toute la conversation d’un Agent.

### Le principe de la taille fine

`llm_context` est volontairement mince. Un champ n’entre dans ses types publics que s’il remplit deux conditions : il est aussi naturel que l’ordonnanceur soit un Agent, un workflow, un script ponctuel ou un programme d’évaluation ; et il est aussi naturel quel que soit le fournisseur de modèle ou le modèle local en dessous. Ce qui ne remplit pas ces conditions va dans la couche du dessus (l’hôte) ou dans celle du dessous (adaptateurs de fournisseur, implémentations des outils). `llm_context` ne fait donc qu’une chose : faire tourner la boucle. Il infère, distribue les appels d’outils, rapproche les résultats de l’historique, décide où s’arrêter et comment continuer, et quand enregistrer un instantané. Les outils, le format des résultats, les tâches longues, les templates et le protocole XML sont dans la couche Runtime d’`agent_tool` ; les sessions, les tours, les entrées et les sous-sessions sont dans l’hôte.

Une autre contrainte est que « rien n’attend dans la boucle ». Les tâches longues confiées par les outils, les sous-contextes et les réponses de l’utilisateur ne sont pas attendus dans la boucle : un run s’arrête d’abord à une frontière propre, l’hôte suit hors de la boucle, et le résultat revient comme nouvelle entrée.

## De quoi se compose l’entrée d’un appel

L’entrée immuable d’un run est la `LLMContextRequest` :

| Champ | Signification |
| --- | --- |
| `input` | La liste de messages déjà entièrement développée (system, historique, entrée de ce tour) ; le type des messages est directement l’`AiMessage` d’AICC |
| `model_policy` | Modèle, température, limite de tokens d’une réponse |
| `tool_policy` | Les outils proposés, l’allocation d’itérations d’outils, le nombre maximal d’appels par tour |
| `output` | Si la réponse est du texte libre ou doit respecter un JSON Schema |
| `budget` | Limites de tokens, de temps et de coût, fenêtre de contexte et seuil de cession |
| `error_policy` | Nombre d’erreurs consécutives avant d’abandonner |

À noter : quand elle entre dans le contexte LLM, `input` est déjà constituée de messages concrets. Le développement des templates, l’injection de la mémoire et l’assemblage des manuels se font tous dans l’hôte. Le contexte LLM lui-même ne matérialise qu’une chose : l’historique des étapes de la boucle de comportement (voir plus bas). La réponse à la question « que reçoit le modèle » se trouve donc dans la logique d’assemblage de l’hôte. Les sections suivantes examinent les deux types d’hôtes : la session d’Agent et la ligne de commande xllm.

## Le contexte d’une session d’Agent

Une session d’Agent (session) est l’unité d’exécution dans laquelle un Agent traite une chose ; voir [Session d’Agent : les processus de l’AI OS](agent-session.md). Chaque séquence d’inférence d’une session est assemblée par le `SessionAssembler` de `libopendan` (`src/frame/lib_opendan/src/runner/assembler.rs`), en trois blocs.

### system : un préfixe stable

Le system d’une session qui n’est pas une session d’interface se compose des parties suivantes, dans un ordre fixe. Les deux premières ne peuvent pas être remplacées par les prompts de l’application :

1. L’identité : `role.md` de la racine de l’Agent, les ajouts du propriétaire et `self.md`.
2. Les contraintes qui ne peuvent pas être outrepassées : pour le compte de qui travaille cette session, d’où viennent ses autorisations (de l’identité, pas d’un texte de la conversation), etc.
3. Le prompt system de l’application (`prompt.system` dans la configuration de la session).
4. Les éléments de contexte initiaux (`prompt.context`).
5. L’objectif et les conditions de fin.
6. Les manuels de commandes figés dans la session (`## Commands`), c’est-à-dire les compétences que cette session utilise ; voir [xllm : cmd_skills](xllm-cmd-skills.md).

L’ordre d’une session d’interface, qui dialogue avec l’utilisateur, diffère légèrement : l’intention de conception de la session vient juste après les contraintes, le prompt de l’application n’a pas de titre, et `## Commands` vient aussi en dernier.

Ensuite, xllm ajoute encore quelques parties après le texte de l’hôte : `capabilities` (les outils ou les actions réellement disponibles dans ce run), `cmd_manual` (le manuel des commandes shell) et `runtime_protocol` (la convention sur le format des réponses). L’hôte peut en désactiver certaines, par exemple pour une session d’interface qui énonce déjà clairement ses contraintes et son format de réponse.

Les valeurs qui changent à chaque fois, comme l’heure, les sessions actives et les indices de mémoire, ne sont jamais mises dans le system, mais seulement dans les lots d’entrées. La raison est le cache de préfixe du fournisseur : ce n’est que si le system et le résumé de l’historique restent inchangés que le cache est utilisé, ce qui réduit le coût et la latence des longues conversations.

### Historique

L’historique d’une session est conservé dans son journal de travail (worklog). À chaque construction d’un run, `runner/history.rs` le reconstruit en une suite de messages : entrées de l’utilisateur, réponses de l’assistant avec leurs appels d’outils et leurs résultats, étapes de la boucle de comportement. Dans une conversation continue avec l’utilisateur, tant qu’il n’y a pas eu de compression, un nouveau run reprend telle quelle la liste brute des messages du run précédent, sans la réécrire, pour garder le préfixe inchangé.

Quand l’historique dépasse son budget, il est compressé avec `llm_compress` d’`agent_tool` : le début est conservé (la première entrée et le premier tour d’inférence), le milieu est remplacé par un message de résumé `<history_summary>`, et les tours récents sont conservés tels quels. Les résultats d’outils plus anciens sont remplacés par leur résumé ou leur titre. Si l’appel au modèle de résumé échoue, seuls les résultats d’outils anciens sont raccourcis, pour s’en sortir cette fois-ci.

### Lots d’entrées

Les entrées qu’une session reçoit des messages, des événements et d’autres sources sont rendues, lot par lot, en un message user de la forme `<session_input hook="…" time="…">…</session_input>`. On peut y trouver :

- les nouveaux messages et événements ;
- `<runtime>` : sur quelle machine et dans quel espace de travail travaille cette session ;
- les changements de la TodoList, les indices de mémoire, les autres sessions en cours ;
- les informations de passation : la tâche confiée quand un autre comportement a appelé celui-ci, ou le résultat rendu par un comportement enfant.

`hook` indique à quel moment le lot a été livré : `on_init` (début de la session), `on_input` (entrée ordinaire), `on_context_switch` (changement de comportement).

Une session d’interface, qui dialogue avec l’utilisateur, utilise un format plus proche de la discussion. Dans une discussion à deux, le message de l’utilisateur est simplement son texte brut, et les événements vont dans un bloc `<<inputs>>`. Dans une discussion de groupe, chaque entrée est un élément qui porte son auteur.

### Historique des étapes de la boucle de comportement

Un comportement est la configuration qui décide comment une session raisonne à une étape donnée ; il s’écrit dans `behaviors/<name>.toml` à la racine de l’Agent. Un comportement peut choisir l’une de deux boucles (voir « Appels d’outils » plus bas) ; l’une d’elles s’appelle la boucle de comportement (`behavior`). Avec la boucle de comportement, la décision et les résultats des actions de chaque étape sont conservés, et avant l’inférence suivante, `XmlStepRenderer` les rend : les étapes du comportement courant sont rendues sous la forme « décision de l’assistant + résultats des actions `<<last_step_action_results>>` », et les étapes héritées d’autres comportements vont dans `<<step_history>>`. C’est la seule partie que le contexte LLM matérialise lui-même.

## Le contexte de la ligne de commande xllm

Une tâche ponctuelle n’a pas de session. Son contexte est déterminé par la configuration de répertoire `.llm_context`.

xllm cherche `.llm_context` (YAML) à partir du répertoire de travail en remontant niveau par niveau, et fusionne les fichiers dans l’ordre, du répertoire parent le plus éloigné au répertoire courant : les scalaires se remplacent, les groupes de prompts sont fusionnés par nom. L’ordre de priorité final est : valeurs par défaut, configuration fusionnée des fichiers, groupe de prompts sélectionné, arguments de la ligne de commande ; la ligne de commande a la priorité la plus haute.

Le system se compose de sections numérotées, concaténées par numéro croissant, chacune commençant par `## <nom>`. Certains numéros ont des alias fixes :

| Alias | Numéro | Usage |
| --- | --- | --- |
| `role` | 10 | Rôle et responsabilités |
| `contexts` / `env` | 20 | Contexte et environnement ; le système ajoute les informations d’environnement d’exécution que le template ne référence pas |
| `rules` | 30 | Règles de conduite ; le système y joint les outils réellement disponibles |
| `cmd_manual` | 40 | Manuel des commandes shell ; n’apparaît que si le shell est activé |
| `output_format` | 100 | Exigences sur la sortie finale |

D’autres numéros (comme `"25"`) permettent d’insérer votre propre section entre deux autres. La dernière section est toujours `## runtime_protocol` : la convention de réponse dont dépend la boucle, gérée par le système et non remplaçable. Vous pouvez aussi écrire `prompt.mode: custom` et rédiger vous-même tout le prompt métier dans `prompt.system` (`select` et `sections` ne sont alors plus utilisables) ; le système n’ajoute que `capabilities` (qui contient le manuel des commandes quand le shell est activé) et `runtime_protocol`.

Les messages user sont, dans l’ordre : la tâche (donnée en ligne de commande > valeur par défaut du groupe > entrée standard), les pièces jointes (les pièces jointes textuelles enveloppées dans `<material name="…">`, les images comme blocs d’image), puis les éléments transmis par un tube. Quand `file_model` est configuré, les images sont d’abord analysées par le modèle de fichiers, et le modèle principal reçoit le texte de l’analyse.

Un exemple minimal :

```yaml
# project/.llm_context
provider:
  type: buckyos
model: llm.chat
prompt:
  groups:
    triage:
      default_user: Trouve la première erreur qui apparaît dans les éléments fournis et explique sa cause en une phrase.
      sections:
        role:
          text: Tu es un assistant d’analyse des journaux de construction.
        contexts:
          text: Heure actuelle {{runtime.current_time}}, répertoire de travail {{runtime.cwd}}.
  select: triage
```

Lancer `cat build.log | agent_tool xllm` dans `project/` exécute la tâche par défaut du groupe `triage`, avec le journal transmis comme élément. Le system que reçoit le modèle est, dans l’ordre, `## role`, `## contexts`, `## rules`, `## runtime_protocol`. Cet exemple n’a pas besoin d’outils : les outils sont désactivés par défaut, et le modèle n’infère qu’une fois. Pour lui permettre de lire des fichiers et d’exécuter des commandes, écrivez `tools: true` dans la configuration, ou ajoutez `--tools` en ligne de commande.

## Syntaxe des templates

BuckyOS a deux jeux de templates de prompts. Ils servent à des endroits différents et suivent des règles différentes.

### Templates de comportement : `PromptRenderEngine`

Les prompts des comportements d’un Agent sont rendus par `agent_tool::prompt_engine::PromptRenderEngine`. C’est un moteur de templates de texte générique. Il ne connaît pas les notions propres aux Agents, comme les sessions ou les espaces de travail : toutes les données sont calculées par l’hôte et transmises comme variables.

Avant le rendu, quand `libopendan` charge un fichier de comportement, il développe d’abord les directives `__INCLUDE(path)__` qu’il contient : chacune est remplacée par le contenu du fichier désigné. Le chemin est relatif au fichier qui contient la directive, les inclusions peuvent s’imbriquer (jusqu’à 8 niveaux), et si le fichier n’existe pas, le chargement du comportement échoue. Cette étape ne fait que concaténer du texte ; elle sert à partager des fragments de règles (fichiers `.inc`) entre plusieurs comportements. Les quatre templates `system`, `on_init`, `on_input` et `on_context_switch` sont développés ; `goal_activation` ne l’est pas.

Le moteur effectue le rendu en deux étapes. La première traite quatre directives :

| Directive | Effet |
| --- | --- |
| `__INCLUDE(path)__` | Insère un fichier. Le chemin doit se trouver dans la liste blanche de répertoires racines fournie par l’hôte ; un chemin relatif part du répertoire du template courant ; le contenu inséré repasse par le moteur. Pour le rendu des templates de comportement, aucun répertoire racine n’est fourni et cette directive est sans effet ; c’est le développement au chargement décrit plus haut qui s’applique |
| `__ENV($expr)__` | Insère une valeur ; `expr` peut être un chemin pointé (comme `$owner.name`) |
| `__VAR(name, $expr)__` | Enregistre une variable, utilisable ensuite sous la forme `{{ name }}` |
| `__EXEC(cmd)__` | Exécute une commande et insère sa sortie. Désactivée par défaut ; non activée pour les templates de comportement d’un Agent |

La seconde étape effectue le rendu selon la syntaxe de templates upon : `{{ name }}` insère une variable, `{% if %}` et `{% for %}` fournissent les conditions et les boucles, `{{ x | filter }}` applique un filtre. Les filtres disponibles sont `xml`, `attr` (échappement XML), `json` (JSON compact), `truncate`, `oneline`, `quote`, `join`, `default`, `time` et `render_format`. Pour produire un `{{` littéral, écrivez `\{{`.

Quand un objet est placé directement dans un template, le moteur n’insère pas tout son JSON. Il écrit au plus deux lignes de texte lisible à partir des champs propres de l’objet : la première ligne prend le premier champ non vide parmi `title`, `name` et `subject` ; la seconde, le premier non vide parmi `summary`, `description` et `status`, sous la forme `<champ>: <valeur>`. Un hôte peut enregistrer un format dédié pour un type de valeur ; par exemple, `libopendan` enregistre `message.xml`, `event.xml` et `attachments.list` pour les messages, les événements et les listes de pièces jointes. Ce n’est que lorsqu’aucun champ lisible n’est trouvé que le moteur se rabat sur le JSON compact, en enregistrant un avertissement. Si vous voulez du JSON, écrivez explicitement `| json`.

Une variable introuvable est rendue comme une chaîne vide et comptée comme avertissement. Quand `__ENV__`, `__INCLUDE__` ou `__EXEC__` échoue, un commentaire `<!-- … failed: … -->` est laissé à sa place et compté, et l’hôte décide de la suite. Si le template lui-même contient une erreur de syntaxe, tout le rendu échoue, et le lot d’entrées reste dans la file sans être consommé. Les objets et tableaux insérés sont soumis à un budget de 16K tokens ; au-delà, le début et la fin sont conservés et le milieu indique combien a été omis. La sortie complète fait au plus 256 KiB.

Les templates suivants peuvent être écrits dans le TOML d’un comportement :

- `[prompt] system` : le template system propre à ce comportement, avec les variables `identity`, `behavior`, `session` et `workspace.id` ;
- `[prompt] on_init`, `on_input`, `on_context_switch` : les templates d’entrée pour ces moments, avec les variables `input` (ce lot d’entrées), `session`, `runtime`, `handover` (la passation), `hints` (les indices de mémoire), `builtin` (la sortie complète du template intégré), etc. ;
- `[prompt] goal_activation` : le template d’en-tête d’objectif d’une session d’objectif, avec la variable `goal`.

Quand aucun template n’est configuré, l’hôte concatène directement, sans passer par le moteur. Voici un fragment du comportement `analyze_intent` de Jarvis : au chargement, il intègre deux fichiers de règles partagés, et il place à la fin la tâche transmise par l’appelant.

```toml
[prompt]
on_context_switch = """
<intent_analysis>
...
__INCLUDE(work_request_rule.inc)__

__INCLUDE(skill_select_rule.inc)__
...
Request: {{handover.sub_task.task}}
</intent_analysis>
"""
```

### Templates de section de xllm

Le texte des sections de `.llm_context`, et le texte system qu’un hôte remet à xllm, n’acceptent que deux types d’espaces réservés : `{{runtime.<clé>}}` (informations sur l’environnement d’exécution, comme `id`, `kind`, `os`, `arch`, `hostname`, `shell`, `cwd`, `current_time` et `timezone`) et `{{env.<nom>}}` (variables d’environnement). Le texte system remis par un hôte ne peut pas utiliser `current_time` ni `timezone` : les valeurs qui changent ne vont pas dans le system. Les valeurs substituées ne sont pas réinterprétées récursivement, et `\{{` produit un `{{` littéral. Contrairement aux templates de comportement, les règles sont ici strictes : référencer une variable qui n’existe pas est une erreur signalée avant l’envoi de toute requête au modèle. Le résultat du rendu et les variables utilisées sont enregistrés avec le run et réutilisés à la reprise, sans nouveau rendu.

## Appels d’outils

### Deux boucles

Le contexte LLM prend en charge deux boucles, choisies par `loop_model` (`[prompt] mode` dans la configuration d’un comportement) :

- `function_call` (par défaut) : utilise les appels d’outils natifs du modèle. Dans une réponse, le modèle peut demander un lot d’outils ; les résultats sont rapprochés sous forme de messages tool, et le modèle infère de nouveau, jusqu’à ce qu’une réponse n’appelle plus d’outil. Cette réponse est le résultat.
- `behavior` : utilise le protocole de comportement XML. À chaque étape, le modèle répond par un document `<response>` qui contient `<observation>`, `<intent>`, `<actions>` (les actions à exécuter, exécutées dans l’ordre) et `<report>`. `<report end="true">` signifie que le résultat final complet est remis. Une réponse sans action, qui ne termine pas et ne passe pas la main, est une « cession » : le run s’arrête et attend de nouvelles entrées. Les résultats des actions reviennent comme entrée de l’étape suivante.

La boucle de comportement convient aux scénarios qui demandent des décisions en plusieurs étapes et des changements de comportement entre les étapes. Chacune de ses étapes ne conserve que la décision et les résultats des actions ; les messages d’outils natifs internes à une étape n’apparaissent plus dans les prompts suivants, et l’historique est plus compact. Dans la boucle de comportement, `tools2actions` peut transformer l’ensemble des outils en actions.

### D’où viennent les outils

- Les groupes d’outils intégrés : `bash` (`read_file`, `write_file`, `edit_file`, `shell`) et `bash_core` (`read`, `write_file`, `edit_file`, `shell` ; `read` sait aussi lire les objets `cyfile:`). `shell` utilise Bash sous Linux et macOS, et PowerShell sous Windows ; son texte de description est généré pour le shell réel.
- Les services MCP.
- Les outils nommés enregistrés par l’hôte. Dans une session d’Agent, un comportement doté d’une déclaration `[tool]` est aussi proposé à l’appelant comme outil ; l’appeler exécute ce comportement dans un sous-contexte.

Les outils sont désactivés par défaut : `tools.enabled` de `.llm_context` vaut `false` par défaut, et quand les outils sont désactivés, le modèle n’infère qu’une fois. Le modèle d’Agent Jarvis active les outils dans sa configuration de base, parce qu’un Agent agit surtout au moyen d’outils en ligne de commande (voir [xllm : Agent Runtime](xllm-agent-runtime.md)).

### Distribution et résultats

Un lot d’appels est distribué un par un, dans l’ordre donné par le modèle, et un instantané est enregistré avant chaque appel. Dans un lot d’outils natifs, tous les appels sont distribués, les erreurs métier n’interrompent pas le lot, et le modèle voit d’un coup les résultats de tout le lot. Les actions de la boucle de comportement s’arrêtent au premier échec, et les suivantes sont notées comme non exécutées.

Le résultat de chaque appel est l’un de quatre : succès, erreur, annulé, résultat inconnu. « Résultat inconnu » sert quand un lot a été interrompu ou lors d’une reprise après plantage : l’appel a pu commencer, et ses effets de bord ne peuvent pas être confirmés.

La taille des résultats d’outils est limitée : un résultat est tronqué à un budget de 16K tokens, en conservant le début et la fin et en indiquant combien a été omis. La sortie de `shell` conserve 60 KiB (le premier quart et les trois derniers quarts, car les erreurs apparaissent surtout à la fin), et la commande, la sortie et le code de sortie complets sont écrits dans le répertoire d’exécution du répertoire du run.

### Les tâches longues n’attendent pas dans la boucle

Si un outil n’a pas terminé dans un budget d’attente (25 secondes par défaut, configurable, 30 minutes au plus), il se transforme en tâche et renvoie immédiatement « la tâche X est toujours en cours ». Qui la suit dépend de l’hôte :

- dans un run propre à xllm : le modèle suit la tâche avec `wait_task`, `get_task_state` et `cancel_task` ;
- dans une session d’Agent : la session suit la tâche hors de la boucle ; quand elle se termine, le résultat revient au même run comme nouvelle entrée dans `<<task_result …>>`, et le modèle n’a pas besoin d’attendre.

Poser une question à l’utilisateur est aussi une tâche : l’appel revient dès que la question est posée, et la réponse de l’utilisateur est le résultat de cette tâche.

### Après un plantage

Comme un instantané est enregistré avant chaque appel, la reprise trouve le premier appel sans résultat et le distribue de nouveau avec le même `call_id`. Le distributeur cherche d’abord le travail antérieur par `call_id` : si une commande `shell` est déjà terminée, son résultat est utilisé directement ; les outils déclarés idempotents sont réexécutés ; les autres outils répondent « résultat inconnu » et laissent le modèle juger. Le système ne vérifie pas et n’arrête pas les anciens processus, et ne rejoue pas aveuglément les appels qui ont des effets de bord.

## Résultats structurés

Quand une machine doit lire le résultat, on peut exiger que la réponse finale soit une valeur JSON.

- Dans `.llm_context`, écrivez `json: true` ou `json_schema: {…}` ; en ligne de commande, `--json`.
- Dans un comportement, écrivez `[reply] schema = '''…'''` (seulement pour la boucle function_call). L’`analyze_intent` ci-dessus s’en sert pour définir la forme du résultat de l’analyse d’intention.

La contrainte a deux niveaux. La voie principale est la sortie structurée native du fournisseur : le schéma est remis à AICC, qui le traduit dans les paramètres correspondants des modèles de chaque éditeur. Le filet de sécurité est le « contrat de réponse » propre au contexte LLM : la réponse finale doit pouvoir être analysée comme du JSON (un niveau de bloc de code Markdown est toléré), respecter le sous-ensemble courant du schéma (`type`, `enum`, `properties`, `required`, `items`, longueurs et plages de valeurs, `anyOf`/`oneOf`/`allOf`, etc.), et passer les vérifications propres à l’hôte (par exemple « cette session a bien été créée », ce qu’un schéma ne sait pas exprimer). Si ce n’est pas le cas, la réponse en échec reste dans l’historique, un message de correction qui en donne la raison est ajouté, et le modèle répond de nouveau. Un run assemblé par l’hôte autorise une correction ; si la réponse ne respecte toujours pas le contrat, le texte d’origine et la raison sont rendus à l’hôte.

La ligne de commande xllm peut aussi extraire une partie d’une réponse structurée comme sortie : `--result-format result.report` prend le champ `report` sous le nœud racine, et `raw` conserve le texte d’origine. `--format json` enveloppe tout le résultat de l’exécution (état, réponse, artefacts, consommation, commande de reprise) dans une sortie JSON, facile à traiter par des scripts.

## Budgets et troncature

### Comment se termine un run

Un `run()` renvoie l’une de six issues, en deux groupes :

| Issue | Groupe | Signification |
| --- | --- | --- |
| `Done` | Terminale | Arrêt à une frontière propre : réponse finale, rapport de fin, passation ou cession |
| `Error` | Terminale | Une erreur s’est produite |
| `BudgetExhausted` | Terminale | Le budget est épuisé |
| `ContextLimitReached` | Suspendue | La requête à envoyer ne tient pas ; reprise après que l’hôte a réécrit l’historique |
| `Interrupted` | Suspendue | Interrompu de l’extérieur ; reprise depuis l’instantané pris avant l’interruption |
| `Settled` | Suspendue | Fin en douceur : aucune nouvelle inférence ni aucun nouvel appel n’est lancé, tous les appels sont rapprochés, et il suffit d’ajouter des entrées pour continuer |

`Done` indique seulement que le run s’est arrêté à une frontière propre, pas que la tâche est accomplie. C’est à l’hôte d’interpréter si un travail est accompli.

### Les budgets

- L’allocation d’itérations d’outils `max_tool_iterations` (8 par défaut) : un lot d’appels d’outils natifs, ou une étape avec des actions dans la boucle de comportement, compte pour une itération. Ce n’est pas un nombre d’inférences : une réponse finale qui n’appelle pas d’outil et les corrections d’analyse ne consomment pas l’allocation. Une fois l’allocation épuisée, le modèle peut encore donner une réponse finale ; s’il redemande des outils, le run se termine en `BudgetExhausted`. L’hôte peut désigner des « outils de clôture » (comme la remise d’un rapport ou une question à l’utilisateur) ; une fois l’allocation épuisée, seuls ceux-ci sont proposés, pour au plus deux lots de plus.
- Appels par tour `max_calls_per_round` : le nombre maximal d’appels d’outils natifs qu’une réponse peut demander ; l’hôte utilise 16.
- Tokens, temps, coût : `max_total_tokens`, `max_completion_tokens`, `max_wallclock_ms`, `max_cost_units`. Ce sont des lignes rouges : les franchir met fin au run.
- Erreurs consécutives : les erreurs que le modèle peut corriger lui-même (comme des arguments d’outil incorrects ou une réponse impossible à analyser) sont réécrites dans l’historique comme retour ; par défaut, au plus 3 retours consécutifs sont donnés, et la 4ᵉ erreur consécutive termine le run en `Error`. Les erreurs du fournisseur ou de l’environnement d’exécution ne comptent pas : elles terminent directement le run.

### La fenêtre de contexte

La fenêtre de contexte n’est pas une ligne rouge budgétaire, mais une autre question : elle concerne ce qui « tient encore ». Quand cela ne tient plus, il faut réorganiser l’historique, pas mettre fin au run.

- Quand la fenêtre du modèle est connue, le run cède la main avec `ContextLimitReached` dès que l’estimation de la requête à envoyer atteint une certaine part de la fenêtre (80 % par défaut) ; une requête dont l’estimation, plus la réserve pour la réponse, dépasse la fenêtre n’est jamais envoyée.
- Quand la fenêtre n’est pas connue, ce mécanisme ne se déclenche que si le fournisseur refuse avec un code d’erreur structuré (par exemple contexte trop long). Le système ne se fonde pas sur une interprétation du texte des erreurs.

La façon de réorganiser relève de l’hôte. Les deux types d’hôtes font le résumé avec le modèle logique `llm.summarize` (en connexion directe à une interface compatible OpenAI, le modèle courant est utilisé) :

- Session d’Agent : quand un run ne tient plus en cours de route, la requête est compressée jusqu’à environ 30 % de la fenêtre, puis le même run reprend ; après la fin d’un run, si l’historique dépasse une certaine part de son budget, il est aussi compressé d’abord. La fenêtre est celle du modèle indiquée par AICC, ou 128K quand elle n’est pas connue.
- Ligne de commande xllm : chaque run est compressé au plus 3 fois ; s’il ne tient toujours pas, il échoue.

Le contexte LLM ne prescrit pas lui-même de stratégie de compression : un Agent peut vouloir résumer et continuer, un workflow peut vouloir échouer et le signaler directement, une évaluation peut vouloir tronquer brutalement. Il signale seulement le fait que « cela ne tient plus ».

## Reprise : les enregistrements de run

Chaque run de xllm a un répertoire qui contient `run.json` (l’enregistrement du run : entrée, configuration effective, prompts rendus, état, résultat, consommation) et `snapshots/` (les instantanés enregistrés avant chaque appel d’outil et chaque inférence). Les runs en ligne de commande sont rangés par défaut dans `~/.xllm/runs` ; les runs d’une session d’Agent sont rangés sous `runs/` dans le répertoire de la session, au même format.

Un run en ligne de commande a trois états non terminaux, `running`, `interrupted` et `paused` (reprenable), et trois états terminaux, `completed`, `failed` et `limit_reached`. Un run dans un état non terminal peut être poursuivi avec `agent_tool xllm --resume [--run <id>] [message]` ; un message, s’il est fourni, est injecté dans le même instantané comme nouvelle entrée. `list` affiche les runs récents du répertoire de travail courant, `status` affiche l’état d’un run, sa configuration effective et s’il peut reprendre, et `result` exporte de nouveau le résultat enregistré ; aucune de ces commandes n’appelle le modèle. Le code de sortie du processus distingue ces cas : 0 terminé, 1 échec ou limite atteinte, 2 erreur d’argument ou de configuration, 3 en pause et reprenable, 4 interrompu, 5 échec d’écriture de la sortie, 6 échec d’extraction du résultat ou de validation du JSON.

```bash
agent_tool xllm "Résume la cause des anomalies de ce journal" --file build.log --format json
agent_tool xllm list --limit 5
agent_tool xllm status
agent_tool xllm --resume
```

La sortie de `--format json` comprend `run_id`, `status`, `resumable`, `answer`, `usage`, ainsi que `response_model`, le modèle réellement utilisé après le routage par AICC.

## Le runtime TypeScript

`buckyos/xllm` du websdk implémente la même sémantique : configuration, assemblage des prompts, les deux boucles, les budgets et les six issues, les enregistrements de run et la reprise. Son cœur n’utilise que des API standard du Web comme `fetch` et `AbortController`, si bien que le même code s’exécute dans le navigateur, Node et Deno.

Dans le navigateur, ses possibilités s’arrêtent à celles du JS intégré à la page : aucune nouvelle interface côté serveur, aucun jeton privilégié, et les appels de modèles utilisent la session propre de la page. Le navigateur n’a pas d’environnement d’exécution généraliste. Un site utilise `createSiteRuntime` pour envelopper ses propres fonctions JS dans un environnement d’exécution `site` ; le nom du scénario fait partie de son identité, et la configuration ne peut que restreindre davantage ses capacités. `siteTools` sont des outils de base facultatifs qui exposent les ressources et les commandes de la page sous forme de `read`, `write`, `edit` et `exec`. La boucle n’exécute jamais de code produit par le modèle.

L’hôte Deno (`buckyos/xllm/deno`) implémente l’environnement d’exécution `native` et le stockage des runs sous forme de fichiers, avec le même comportement que la version Rust.

## Implémentation

- `src/frame/llm_context/src/` : la boucle du contexte LLM, les instantanés, la suspension et la reprise (`context_loop.rs`, `behavior_loop.rs`, `context_derive.rs`, `request.rs`, `outcome.rs`, `json_check.rs`, `context_window.rs`)
- `src/frame/agent_tool/src/prompt_engine.rs` : le moteur de templates de comportement `PromptRenderEngine`
- `src/frame/agent_tool/src/xllm.rs` : le SDK xllm : analyse et fusion de `.llm_context`, templates de section, assemblage des prompts, fournisseur AICC, enregistrements de run et reprise
- `src/frame/agent_tool/src/run_local_llm.rs` : la ligne de commande `agent_tool xllm`
- `src/frame/agent_tool/src/xllm_vectors.rs` : les vecteurs de test partagés avec la version TypeScript
- `src/frame/agent_tool/src/step_record.rs` : `XmlStepRenderer`, le rendu de l’historique des étapes de la boucle de comportement
- `src/frame/agent_tool/src/text_budget.rs` : le budget de 16K tokens d’un résultat
- `src/frame/agent_tool/src/llm_bash.rs` : l’outil `shell` et la troncature de sa sortie
- `src/frame/agent_tool/src/task_model.rs`, `tasks.rs`, `task_bridge.rs` : les tâches longues et le budget d’attente au sein d’un appel
- `src/frame/agent_tool/src/exec_tracking.rs` : repérer, lors d’une reprise après plantage, les appels qui sont peut-être en cours d’exécution
- `src/frame/agent_tool/src/llm_compress.rs` : la compression de l’historique
- `src/frame/agent_tool/src/runtime/` : les environnements d’exécution et les informations `{{runtime.*}}`
- `src/frame/lib_opendan/src/runner/assembler.rs` : l’assemblage du system et des lots d’entrées d’une session d’Agent
- `src/frame/lib_opendan/src/runner/input_view.rs` : les variables des templates d’entrée et les formats nommés
- `src/frame/lib_opendan/src/runner/history.rs` : la reconstruction de l’historique d’une session à partir du journal de travail
- `src/frame/lib_opendan/src/runner/mod.rs` : le budget d’historique d’une session, la fenêtre par défaut et le taux de compression (`RunnerOptions`)
- `src/frame/lib_opendan/src/protocol/behavior.rs` : la configuration des comportements (`[prompt]`, `[budget]`, `[reply]`, `[tool]`, `[entry]`)
- `src/apps/jarvis_agent/agent/agent.toml`, `behaviors/` : le `llm_context` de base et des exemples de comportements de Jarvis
- `src/xllm/` du dépôt `buckyos-websdk` : le runtime TypeScript (`core/`, `runtime/`, `hosts/browser/`, `hosts/deno/`, `providers/aicc.ts`)

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Conception de LLM Context](<../../design/llm_context/LLM Context 设计.md>)
- [Découvrir rapidement l’Agent Loop fondée sur LLM Context](../../design/llm_context/readme.md)
- [Référence du SDK Rust de xllm](../../design/llm_context/xllm_rust_sdk.md)
- [Le runtime TypeScript de xllm](../../design/llm_context/xllm_ts_runtime.md)
- [Prompt Render Engine](../../design/llm_context/prompt_render_engine.md)
- [Variables des templates de Render Prompt](../../design/llm_context/Render_Prompt_Template_Variables.md)
