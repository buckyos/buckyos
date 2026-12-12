<!-- source: doc/zh_CN/xllm-agent-runtime.md blob: 0e9f3716f87b0968b51600004a681115a15740b1 -->
# xllm : Agent Runtime

Cet article explique comment BuckyOS fait tourner un Agent : d’où vient le processus de l’Agent, où sont rangées ses données, comment ses sessions sont pilotées, comment les comportements changent, sur quelle machine s’exécutent les commandes, et comment l’Agent appelle les services système de la Zone. Il s’adresse aux contributeurs qui veulent comprendre ou modifier le fonctionnement des Agents, et aux développeurs qui écrivent des modèles et des outils pour les Agents. L’état, les tours, les entrées, le contrôle et la reprise des sessions (sessions d’Agent) sont décrits dans [Session d’Agent : les processus de l’AI OS](agent-session.md) ; ce qui se passe à l’intérieur d’un appel de modèle est décrit dans [xllm : contexte LLM](xllm-llm-context.md).

## Les couches

Le runtime d’Agent comporte quatre couches, de bas en haut. Chaque couche ne fait que son propre travail :

| Couche | Emplacement | Rôle |
| --- | --- | --- |
| Contexte LLM | `src/frame/llm_context/` | Une boucle d’inférence bornée : inférence, distribution des outils, suspension et reprise |
| Couche Runtime | `src/frame/agent_tool/` | Outils et environnements d’exécution : sur quelle machine s’exécutent `shell` et les outils de fichiers, tâches longues, enregistrements de run de xllm |
| Couche des sessions | `src/frame/lib_opendan/` (paquet `libopendan`) | Entrées des sessions, tours, commits d’état, changements de comportement, sous-sessions, Agent State (les fichiers d’état et les services de l’Agent) |
| Loader | `src/frame/opendan/` | Le processus résident : héberge toutes les sessions d’un Agent et offre des services vers l’extérieur |

```mermaid
flowchart TD
    MC["msg-center / kevent / TaskMgr"] --> L["opendan : Agent Loader"]
    L --> S["libopendan : Supervisor et pilotage des sessions"]
    S --> X["xllm : run assemblé par l’hôte"]
    X --> C["llm_context : boucle d’inférence"]
    C --> T["agent_tool : distribution des outils"]
    T --> R["Environnement d’exécution : privé / nœud"]
    X --> A["AICC"]
```

Un principe traverse l’ensemble : le Loader ne contient aucun prompt ni aucun cas particulier pour un nom de comportement donné, n’analyse pas la sortie du modèle, et ne réécrit pas directement l’état des sessions. Tout ce qui touche à « la façon dont l’Agent pense » se trouve dans le modèle de l’Agent (prompts, comportements, manuels) ; la couche des sessions se contente de faire avancer les sessions selon la configuration. Changer de modèle revient donc à changer d’Agent, sans modifier le code.

## Le Loader d’OpenDAN : un processus héberge un Agent

OpenDAN est l’infrastructure de runtime d’Agents de BuckyOS, et `opendan` en est le programme Loader. Un processus `opendan` n’héberge qu’un seul Agent.

### Un Agent est une application

Le système ne crée aucun Agent à l’avance. Les utilisateurs créent leurs Agents avec l’assistant « Créer un agent » (ouvert depuis l’entrée « Jarvis » de Desktop, ou le bouton « Ajouter un agent » de la page « Utilisateurs et agents »). control-panel utilise un modèle d’Agent pour construire une application indépendante pour le nouvel Agent :

- l’AppId est égal à l’AgentId (par exemple `jarvis.test.buckyos.io`), et l’identifiant de l’instance d’application est `<agent_id>@<owner>` ;
- l’Agent a son propre DID et est lié à cette instance d’application par `AgentSpec` ; l’identité de l’Agent n’est pas celle de l’application ;
- le modèle est un paquet PIKG (PIKG est le format de paquet de BuckyOS) de la catégorie `agent`, avec un sous-paquet `agent` (la configuration, les prompts, les comportements et les manuels de l’Agent), et éventuellement un sous-paquet `agent_skills` (les compétences distribuées avec le modèle). Le modèle fourni avec le système est Jarvis (`src/apps/jarvis_agent/`).

Les enregistrements de l’Agent dans system-config se trouvent sous `users/<owner>/agents/<agent_id>/` : `spec` (la liaison et le document de l’Agent), `settings` (les réglages du propriétaire : ajouts au rôle, environnements d’exécution, activation des discussions de groupe, etc.), `profile` (la carte de profil), `info` (écrit par le Loader après un chargement réussi ; control-panel s’en sert pour savoir que l’Agent est prêt), et `key` (la clé privée de l’Agent, lue uniquement par control-panel pour signer au nom de l’Agent ; le processus de l’Agent lui-même ne peut pas la lire).

### Où il s’exécute

L’ordonnanceur attribue un nœud à l’Agent comme à toute autre application, et node-daemon le démarre. Il y a deux façons de l’exécuter :

- Conteneur (par défaut) : `opendan` tourne dans un conteneur de l’image aios. Le conteneur monte la racine de l’Agent (en lecture-écriture), le répertoire personnel du propriétaire (en lecture-écriture ou en lecture seule, selon l’autorisation choisie à la création de l’Agent), le volume des outils d’extension et les outils en ligne de commande de BuckyOS.
- Processus hôte : quand le produit n’active pas les conteneurs (par exemple BuckyOS Desktop sur Mac et Windows), un Agent du propriétaire de la Zone qui a choisi comme défaut l’environnement d’exécution local d’un nœud s’exécute directement comme processus `bin/opendan/opendan` sur ce nœud, sans image.

En développement, on peut aussi utiliser `src/debug_jarvis.sh` pour exécuter au premier plan, sur la machine hôte, un Agent déjà créé, avec de vrais services de messages, AICC et kmsg ; ou utiliser `opendan --dev` pour exécuter sans Zone, avec des entrées venant d’une file de fichiers locale.

### Ce qui se passe au démarrage

L’ordre de démarrage dans `loader.rs` est le suivant :

1. vérifier que la racine de l’Agent appartient bien à cet Agent (voir la section suivante) ;
2. synchroniser la racine de l’Agent avec le paquet de modèle déployé ;
3. écrire le rôle de l’instance (le nom de l’Agent et les ajouts du propriétaire au rôle), et suivre les changements de réglages pendant l’exécution ;
4. lire et valider `agent.toml` ; en cas d’erreur de configuration, la signaler et s’arrêter ;
5. ouvrir Agent State (l’implémentation par fichiers) ;
6. construire le Supervisor et y rattacher les objectifs, démarrer le module de navigateur et les tâches de synchronisation des sources de données des espaces de travail ;
7. démarrer le service HTTP : l’interface kRPC et l’interface web de l’Agent ;
8. commencer à héberger les sessions, et prévenir le propriétaire des sessions interrompues par le dernier arrêt ;
9. démarrer la passerelle de messages des sessions d’interface, la surveillance des réglages, la passerelle d’annulation du Centre des tâches, etc. ;
10. écrire `info`.

Le port du service est attribué par l’ordonnanceur ; par défaut, c’est 4060. L’interface kRPC d’Agent State est montée sur `/kapi/opendan`, et aussi sur `/kapi/<agent_id>` pour que Desktop y accède par la ZoneGateway ; l’interface web y accède par `/api/opendan`, sur la même origine. Les appelants doivent présenter un jeton de session émis par verify-hub, et le sujet doit être le propriétaire de cet Agent ou le root de la Zone. Les appels faits sous une identité d’application ou d’Agent (par exemple un autre Agent du propriétaire) sont en plus autorisés méthode par méthode. La seule exception est le service AiWorkspace : il peut appeler `sync.run` et `sync.get` pour exécuter les programmes de synchronisation qui alimentent les sources de données des espaces de travail.

### Ce qu’il héberge

- Les sessions d’interface : le Loader reçoit les messages de msg-center et, selon les règles `[[loader.ui]]` de `agent.toml`, établit des sessions avec les utilisateurs (`msg.chat`, une session par interlocuteur) ou avec les groupes (`msg.group`, une session par groupe). Seuls les messages du propriétaire entrent dans une session ; ceux des autres personnes sont seulement marqués comme lus, sans appel de modèle ni réponse. Dans une discussion de groupe, un tour ne commence que si la condition de déclenchement réglée par le propriétaire est remplie (par défaut, une mention @ du propriétaire).
- Les sessions de travail et les sessions de plan : créées par d’autres sessions ; le Loader les héberge et les fait avancer.
- Les objectifs : les objectifs à long terme de l’Agent. Le Loader établit une session d’objectif pour chaque objectif de la liste des objectifs, et lui fournit des occasions de s’exécuter selon le calendrier.
- Chaque tour correspond à une tâche dans TaskMgr (`opendan.agent_turn/v1`) : le propriétaire peut voir dans le Centre des tâches ce que fait l’Agent, et l’annuler de là.
- Les fichiers produits par les sessions sont stockés comme objets nommés dans le NamedStore et rattachés au bucket d’objets d’application `artifacts` de cet Agent.

## Racine d’Agent et modèles

Chaque Agent a un répertoire racine (la racine d’Agent, AgentRoot, aussi appelée AgentRootFS) qui contient tout son état persistant. Il se trouve à :

```text
$BUCKYOS_ROOT/data/home/<owner>/agents/<agent_id>/
```

Dans le conteneur, il est monté au même chemin. Contenu principal :

| Chemin | Contenu |
| --- | --- |
| `agent.toml` | La configuration de l’Agent : modèle de langage, Loader, modèles de chaque type de session |
| `role.md`, `self.md` | Le texte d’identité, placé au début du system de chaque session |
| `behaviors/` | Les configurations de comportement (`<name>.toml`) et les fragments partagés (`.inc`) |
| `cmd_skills/`, `plan_skills/`, `goal_skills/` | Les trois types de manuels de compétences ; voir [xllm : cmd_skills](xllm-cmd-skills.md) |
| `skills_drafts/` | Les brouillons de compétences écrits par l’Agent, en attente d’installation par le propriétaire |
| `goal_checks/`, `goal_jobs/` | Les scripts de vérification et les jobs des objectifs |
| `tools/` | Les outils écrits par l’Agent lui-même |
| `memory/` | La mémoire |
| `sessions/` | Un répertoire par session : configuration, état, journal de travail, runs de xllm |
| `state/` | Agent State : registre des sessions, registre des environnements d’exécution, registre des espaces de travail, objectifs, etc. |
| `.meta/` | Des métadonnées comme le fichier d’identité, la liste de synchronisation du modèle, les ajouts au rôle |

### Identité

`.meta/identity.json` indique à quel Agent appartient ce répertoire (le DID et l’identifiant d’objet du document de l’Agent). S’il indique un autre Agent, ou un Agent du même nom supprimé puis recréé, l’ancien répertoire est déplacé en entier vers `agents/.archived/<agent_id>-<horodatage>`, et un nouveau répertoire vide est créé. Le nouvel Agent n’hérite d’aucune donnée.

### Synchronisation du modèle

Le sous-paquet `agent` d’un modèle (comme Jarvis) est une racine d’Agent initiale : `agent.toml`, `role.md`, `self.md`, `behaviors/`, les différentes compétences, les scripts de vérification des objectifs, les textes en plusieurs langues, etc. À chaque démarrage, le Loader synchronise la racine avec le paquet de modèle déployé. La règle est de « conserver les modifications locales » :

- les nouveaux fichiers sont copiés ;
- les fichiers que ni l’Agent ni le propriétaire n’ont modifiés suivent les mises à jour du modèle ; les fichiers retirés du modèle sont supprimés s’ils n’ont pas été modifiés ;
- les fichiers modifiés sont conservés et ne sont pas écrasés par le modèle ;
- `agent.toml` est fusionné à trois voies, clé par clé : les clés modifiées localement sont conservées, les autres suivent le modèle.

Ce qui a été installé, et depuis quel paquet, est noté dans `.meta/rootfs_sync.json`. `opendan rootfs-plan --agent-root <dir> --package <dir>` indique en JSON quels fichiers une synchronisation ajouterait, mettrait à jour, conserverait et supprimerait, sans modifier aucun fichier. `opendan check-package <répertoire du paquet>` vérifie le `agent.toml` et les comportements d’un paquet de modèle selon les règles qu’applique le Loader au démarrage, et affiche `{"ok":true,"problems":[]}` en cas de succès.

Ainsi, lors d’une mise à niveau du modèle, ni les manuels accumulés par l’Agent ni les prompts modifiés par le propriétaire ne sont perdus. Attention : une session fige à sa création le texte d’identité, les comportements et les manuels qu’elle utilise. Une mise à jour du modèle ne concerne que les sessions créées ensuite, et les sessions d’interface figées de nouveau (voir [Session d’Agent](agent-session.md)).

### `agent.toml`

`agent.toml` comporte plusieurs parties :

- `[llm_context]` : la configuration de modèle de base de toutes les sessions, sous la même forme que `.llm_context`. Jarvis utilise `provider.type = "buckyos"` et `model = "llm.chat"`, c’est-à-dire un modèle logique passant par AICC.
- `[loader]`, `[[loader.ui]]`, `[loader.goals]`, `[loader.browser]` : le fonctionnement du Loader, par exemple au bout de combien de temps d’inactivité une session est déchargée, quel type de message crée quel type de session, et si les objectifs et le navigateur sont activés.
- `[session.<class>]` : les modèles de chaque type de session. Jarvis définit les classes `ui`, `group`, `work`, `plan_simple` et `goal` ; chacune fixe le comportement par défaut, les manuels par défaut, la politique de fin, la profondeur d’imbrication, etc.

## Le pilotage des sessions

Une session (session d’Agent) est l’unité d’exécution dans laquelle un Agent traite une chose. Les sessions d’interface qui dialoguent avec l’utilisateur, les sessions de travail qui accomplissent un travail et les sessions d’objectif qui font avancer un objectif à long terme sont toutes des sessions ; seuls leurs modèles diffèrent. Les règles des tours, des entrées, du contrôle et de la reprise sont dans [Session d’Agent : les processus de l’AI OS](agent-session.md) ; cette section ne traite que du côté runtime.

Le Supervisor du Loader (`libopendan::host`) fait tourner une boucle de pilotage pour chaque session non terminée pilotée par ce processus. Il prend un lot d’entrées, le rend en un message user et l’injecte dans le run courant du contexte LLM (s’il n’y en a pas, il en crée un selon la configuration du comportement), l’exécute, puis, selon l’issue du run (voir les six issues dans [xllm : contexte LLM](xllm-llm-context.md)), décide de clore le tour, de changer de comportement, ou de garder le tour ouvert en attendant que les issues des tâches longues et des sous-sessions reviennent comme nouvelles entrées. Une session inactive depuis plus de `idle_unload_secs` et sans travail en attente est déchargée, puis rechargée à l’arrivée de nouvelles entrées.

Après un redémarrage du processus, le premier parcours du Supervisor reprend en charge toutes les sessions non terminées. Les sessions qui travaillaient au moment du redémarrage ne continuent pas automatiquement : elles sont marquées comme interrompues, le Loader prévient le propriétaire, et le propriétaire décide s’il faut faire `resume`. Les autres continuent à partir de leur état sur disque.

Quand un run s’arrête parce que le service de modèle est momentanément indisponible (une erreur réessayable), la couche des sessions conserve le run et infère de nouveau après une temporisation. L’intervalle commence à 30 secondes et double, jusqu’à 10 minutes ; après au plus 6 tentatives consécutives, ou 30 minutes au total, la session échoue avec `provider_unavailable` (`runner/retry.rs`).

### Comportements

Un comportement est la configuration qui décide comment une session raisonne à une étape donnée ; il s’écrit dans `behaviors/<name>.toml` : quelle boucle utiliser, les templates system et d’entrée, les outils disponibles, le budget, le modèle et le format de réponse. Dans Jarvis, les sessions d’interface utilisent `chat_route` par défaut, les sessions de travail utilisent `plan_simple` par défaut (il découpe le travail en une TodoList, et chaque Todo s’exécute dans sa propre session de travail), les travaux ponctuels simples utilisent `work_simple`, et les sessions d’objectif utilisent `goal`.

Un comportement peut passer la session à un autre comportement. La manière est déterminée par le `[entry] mode` du comportement cible :

| Mode | Ce que possède la cible | Après la fin |
| --- | --- | --- |
| `switch_context` | Son propre contexte : son propre system, ses outils, son modèle et son historique | Pas de retour automatique ; revenir demande une nouvelle passation |
| `create_sub_context` | Un nouveau sous-contexte qui n’emporte que l’historique que l’appelant choisit de transmettre | Le résultat est rendu à l’appelant |
| `fork` | Une branche du contexte de l’appelant : le même system et les mêmes outils, et tout l’historique jusqu’au point de bifurcation | Le résultat est rendu à l’appelant |

L’avantage de `fork` est que le préfixe est exactement celui de l’appelant : le cache de préfixe du fournisseur continue de servir. L’`analyze_intent` de Jarvis est une cible `fork` : avec `[tool]`, il se déclare comme une fonction `try_analyze_user_intent` visible par le modèle de l’appelant. Quand une session d’interface l’appelle, il analyse l’intention de l’utilisateur dans une branche, crée une session de travail ou un objectif, puis rend le résultat à la conversation. Un sous-contexte peut à son tour appeler des sous-contextes ; la profondeur maximale est limitée par `max_process_depth`.

Tous ces changements ont lieu dans la même session et le même tour, et n’isolent ni le système de fichiers ni l’état de la session. Le travail qui demande du parallélisme ou un cycle de vie indépendant utilise des sous-sessions : la session parente crée une sous-session, et l’issue de la sous-session revient à la session parente sous forme d’événement.

À sa création, une session fige tous les comportements qu’elle peut utiliser (le comportement d’entrée et la fermeture de ceux listés dans son `next`). Les modifications ultérieures de la racine de l’Agent n’affectent pas cette session ; une session d’interface est figée une nouvelle fois après une compression de l’historique ou une longue inactivité.

### Exécution des outils

Les outils demandés par le modèle sont distribués par le gestionnaire d’outils de la couche des sessions. Il y a deux types d’outils :

- les outils de l’hôte : exécutés dans le processus du Loader, par exemple `report`, qui remet une étape ou le rapport final, les fonctions déclarées par des comportements, et `call_behavior` ;
- les outils de l’environnement d’exécution : `shell` et les outils de lecture et d’écriture de fichiers, exécutés dans l’environnement d’exécution de la session (section suivante). Un Agent agit surtout en exécutant des commandes avec `shell`.

## Environnements d’exécution

« Où s’exécute l’Agent » et « où s’exécutent les commandes » sont deux questions différentes. La première concerne l’emplacement de l’Agent Service (le processus du Loader). La seconde concerne l’environnement d’exécution (runtime) de la session : la machine sur laquelle s’exécute `shell`, et l’emplacement du répertoire de travail par défaut.

### L’environnement d’exécution privé et les nœuds

Chaque Agent a un environnement d’exécution privé, d’identifiant `private` : c’est l’environnement où tourne l’Agent Service lui-même. Dans un conteneur, c’est ce conteneur aios ; en processus hôte, c’est l’hôte. Il existe toujours et est toujours disponible.

En plus, le propriétaire peut ouvrir ses propres appareils à l’Agent dans le catalogue des environnements d’exécution : un nœud se raccorde par le Node Executor (le service d’exécution de commandes du nœud), et `host` désigne le nœud de bureau du propriétaire. Avec `agent-session runtime list`, un Agent voit les environnements d’exécution qu’il peut utiliser.

L’environnement d’exécution d’une session est choisi et figé à sa création, et ne change plus ensuite :

1. si `--runtime` a été donné explicitement à la création, il est utilisé ;
2. sinon, une sous-session hérite de l’environnement d’exécution de sa session parente (les sessions d’interface n’héritent pas) ;
3. sinon, l’environnement d’exécution privé est utilisé.

Une session d’interface, qui dialogue avec l’utilisateur, se trouve donc toujours dans l’environnement d’exécution privé : toutes les commandes `agent-session` et les commandes des compétences s’y exécutent. Pour faire quelque chose sur l’ordinateur du propriétaire, l’Agent peut créer une session de travail dont le `--runtime` désigne cet ordinateur, ou, depuis l’environnement privé, utiliser `agent-session run --runtime <id> --cwd <répertoire> -- <commande>` pour exécuter une commande isolée, et `agent-session copy` pour copier des fichiers entre les deux côtés.

Un espace de travail (workspace) est l’endroit où se trouvent les fichiers d’un projet. Il a son propre environnement d’exécution et son propre répertoire, choisis séparément de l’environnement d’exécution de la session. Lier un espace de travail ne change pas le répertoire de travail par défaut de la session : le répertoire de travail par défaut est toujours celui de la session elle-même.

### Les commandes sont jugées au moment où on les utilise

Le système ne vérifie pas à l’avance quelles commandes a un environnement d’exécution, et ne choisit pas les manuels d’après cela. Les commandes viennent des commandes standard de BuckyOS (section suivante, présentes dans tout environnement d’exécution), des paquets d’outils d’extension, ou de logiciels que le propriétaire a installés lui-même sur le nœud. Quand une commande est utilisée :

- La commande est là : elle s’exécute normalement.
- Le paquet d’outils d’extension est installé, mais un élément en ligne dont la commande a besoin n’a pas encore été téléchargé sur ce nœud : la commande demande au nœud de le télécharger et attend, en affichant la progression, puis continue une fois le téléchargement terminé. Pour l’Agent, cet appel prend simplement plus de temps.
- Le téléchargement échoue : la commande indique franchement quel élément a échoué et pourquoi.
- Le paquet d’outils d’extension n’est pas installé : le `command not found` que renvoie le shell est le résultat honnête.

Un élément en ligne est un gros fichier qu’un paquet d’outils d’extension déclare sans le livrer, comme le navigateur d’`ext-core` (environ 200 Mo). Seul le node_daemon du nœud le télécharge, et il n’y a qu’un téléchargement à la fois d’un même élément sur un même nœud, que plusieurs sessions attendent ensemble. Le premier qui l’utilise le demande : toute identité connectée de la Zone (un utilisateur, un Agent, un service) peut le demander par `ext_tools.download` de control-panel, sans mot de passe du propriétaire ; on ne peut demander que les éléments en ligne déclarés par les paquets installés sur le nœud, et aucun nouveau paquet ne peut être installé ainsi. L’`agent-browser` d’`ext-core` affiche une ligne de progression toutes les 10 secondes pendant qu’il attend, et en cas d’échec se termine avec le code de sortie 3 et la raison ; le lanceur `chromium` et `page-render` attendent le navigateur de la même façon. Pour faire de même dans un script, utilisez `buckyos ext-tools ensure <paquet> <élément en ligne>`.

Après un échec, l’utilisation suivante télécharge de nouveau. Quand un même élément a échoué n fois de suite (n ≥ 2), une utilisation moins de min(2^(n−2) minutes, 30 minutes) après le dernier échec ne télécharge pas : elle reçoit aussitôt le dernier échec et l’heure du prochain essai. Le compte repart de zéro après un téléchargement réussi ou un redémarrage de node_daemon. Les téléchargements que le propriétaire lance à l’avance dans Desktop sous Paramètres › Outils d’extension ou avec `buckyos ext-tools download` suivent la même règle.

Pour un diagnostic, on peut vérifier un environnement d’exécution :

```bash
agent-session runtime check <runtime_id>                    # vérifie depuis une session l’accessibilité, la plateforme, le bureau
xagent runtime check <runtime_id> --commands ffmpeg,pandoc  # ces commandes sont-elles là maintenant, --full donne aussi leurs versions
```

Le résultat de `--commands` est seulement affiché : il n’est pas conservé et n’entre pas dans les prompts.

La seule condition d’environnement qu’un manuel de compétence peut déclarer, ce sont ses plateformes (`platforms`) : quand le système de l’environnement d’exécution de la session n’en fait pas partie, la session ne reçoit pas ce manuel ; voir [xllm : cmd_skills](xllm-cmd-skills.md).

### Différences entre les deux façons de s’exécuter

| | Conteneur | Processus hôte |
| --- | --- | --- |
| Quand | Par défaut | Le produit n’active pas les conteneurs, et l’Agent du propriétaire a pour défaut l’environnement local d’un nœud |
| Environnement d’exécution privé | Le conteneur aios | L’hôte lui-même |
| Accès aux fichiers | Seuls les répertoires montés sont visibles : la racine de l’Agent, le répertoire personnel du propriétaire (en lecture-écriture ou en lecture seule selon les autorisations) | Suit les autorisations de fichiers de l’hôte ; pas d’isolation par des montages en lecture seule |
| Programmes | Le seul programme Rust de l’image est `opendan` ; `xagent`, `agent_tool` et `xcall` sont des liens vers lui. Les commandes écrites en TypeScript sont exécutées par le Deno de l’image | `opendan` et les autres programmes sous `bin/opendan/` sur le nœud |

Le conteneur n’est pas à lui seul la frontière de sécurité : ce qu’un Agent peut faire est finalement décidé par son identité et par le système d’autorisations de la Zone (section suivante) ; voir [Autorisations et confidentialité](permission-and-privacy.md).

## Comment un Agent appelle les capacités du système

Un Agent utilise les capacités du système surtout par la ligne de commande : le modèle appelle `shell` pour exécuter des commandes du PATH, et ces commandes appellent les services de la Zone sous l’identité de l’Agent. Plusieurs raisons font préférer la ligne de commande à un outil dédié par capacité : les commandes peuvent être enseignées au modèle dans des manuels, se combiner, et être utilisées et déboguées de la même façon par des humains dans un terminal ; et le code source des commandes écrites en TypeScript est lisible avec le runtime, si bien que l’Agent peut s’en inspirer pour dériver ses propres outils.

### Les commandes standard

Il n’existe qu’une seule liste des commandes de l’environnement standard, `libopendan::baseline::STANDARD_TOOLS` : l’installation des points d’entrée sur l’hôte l’utilise, et aucun paquet d’outils d’extension ne peut fournir une de ses commandes. Par usage :

- Agent et sessions : `agent-session` (le point d’entrée des opérations sur la session courante : sessions, objectifs, Todos, environnements d’exécution, espaces de travail, compétences, tâches, copie de fichiers, questions à l’utilisateur), `xagent`, `agent_tool` (y compris `agent_tool xllm`), `xcall` ;
- BuckyOS et AICC : `buckyos` (la ligne de commande unifiée pour le système, les applications, les fichiers, AiWorkspace, les compétences, etc.), `aicc-tool`, `ai_provider`, `ai_quota`, `ask_user`, `materialize_resource`, `resume_aicc_task`, etc. ;
- Médias : `llm_understand_media`, et les commandes qui génèrent et modifient des images, de l’audio et de la vidéo (`gen_image`, `text_to_speech`, `edit_video`, etc.).

Les commandes hors de la liste standard dont un type de compétence a besoin sont installées sur les nœuds sous forme de paquets d’outils d’extension (PIKG avec `app_type = ext_tools`).

### Identité

Les commandes appellent les services sous l’identité de l’Agent, pas sous celle du propriétaire, et n’ont pas besoin de la clé privée du propriétaire :

- Dans l’environnement de chaque session, et avant chaque exécution d’une commande locale, la couche des sessions renouvelle et injecte un jeton de session émis par verify-hub (la variable d’environnement `BUCKYOS_APPCLIENT_SESSION_TOKEN`). Si le renouvellement échoue, l’exécution est bloquée, plutôt que d’appeler avec un jeton expiré.
- `buckyos`, les commandes d’AICC et `agent_tool xllm` se connectent avec ce jeton : la consommation des appels de modèles de l’Agent est donc enregistrée au nom de l’Agent.
- L’environnement de la session contient aussi des variables comme `OPENDAN_AGENT_DID`, `OPENDAN_SESSION_ID`, `OPENDAN_AGENT_ROOT` et `OPENDAN_RUNTIME_ID`, grâce auxquelles `agent-session` sait à quel Agent et à quelle session il appartient, et accède à Agent State.
- Les environnements d’exécution des nœuds n’ont pas ces variables. À chaque pilotage, la couche des sessions écrit les informations de la session dans `.opendan/session.json`, dans le répertoire de travail de la session sur le nœud. À côté, `.opendan/session.token` est un jeton émis avec la clé de l’Agent et valable uniquement pour cette session ; les commandes du nœud s’en servent pour trouver les services de l’Agent.

Le côté serveur décide de ce qui est permis selon cette identité et les règles d’autorisation de la Zone. À la création d’un Agent, on peut lui donner un accès en lecture-écriture ou en lecture seule aux fichiers du propriétaire. Un Agent en lecture seule voit, dans le conteneur, le répertoire personnel du propriétaire monté en lecture seule, et par kRPC il ne peut modifier que ce qui lui appartient.

### Les manuels enseignent les commandes au modèle

Le modèle ne sait pas d’emblée utiliser ces commandes. Chaque session fige quelques manuels de compétences (la section `## Commands`) qui indiquent au modèle quelles commandes utiliser pour un type de tâche et comment vérifier le résultat. Les manuels ne sont que du texte ; les commandes sont fournies par l’environnement standard ou par des paquets d’outils d’extension. Pour la répartition entre les deux, voir [xllm : cmd_skills](xllm-cmd-skills.md).

## Implémentation

- `src/frame/opendan/src/main.rs` : les arguments du Loader, les formes Zone et `--dev`, la répartition entre plusieurs points d’entrée
- `src/frame/opendan/src/loader.rs` : l’ordre de démarrage et l’arrêt
- `src/frame/opendan/src/rootfs.rs` : l’organisation de la racine d’Agent, l’identité, la synchronisation du modèle
- `src/frame/opendan/src/config.rs` : la partie Loader de `agent.toml`
- `src/frame/opendan/src/records.rs` : les enregistrements de l’Agent dans system-config
- `src/frame/opendan/src/ui.rs` : les sessions d’interface et la passerelle de messages (seul le propriétaire passe, déclenchement dans les discussions de groupe)
- `src/frame/opendan/src/tasks.rs` : les tours et les tâches de TaskMgr
- `src/frame/opendan/src/service.rs` : le service kRPC d’Agent State et l’autorisation des appelants
- `src/frame/opendan/src/objects.rs` : le stockage des artefacts dans le NamedStore et le bucket `artifacts`
- `src/frame/lib_opendan/src/host/` : le Supervisor et l’hôte des objectifs
- `src/frame/lib_opendan/src/runner/` : la boucle de pilotage des sessions (`drive.rs`, `outcome.rs`, `assembler.rs`, `history.rs`, `tools.rs`, `children.rs`), la temporisation des erreurs réessayables (`retry.rs`)
- `src/frame/lib_opendan/src/template.rs` : les modèles de session (`[session.<class>]`)
- `src/frame/lib_opendan/src/protocol/behavior.rs`, `protocol/config.rs` : la configuration des comportements, les modes d’entrée et l’héritage
- `src/frame/lib_opendan/src/state/` : Agent State, le chargement et le figeage des comportements
- `src/frame/lib_opendan/src/api.rs` : la création des sessions et le figeage de l’environnement d’exécution (`freeze_runtime`)
- `src/frame/lib_opendan/src/protocol/runtime.rs` : le registre des environnements d’exécution (`private`, `host`, modes de connexion)
- `src/frame/lib_opendan/src/runtime/` : la construction de l’environnement d’exécution d’une session, la liaison, les variables d’environnement et la vérification
- `src/frame/lib_opendan/src/baseline.rs` : la liste des commandes standard, et les sondes de commandes utilisées pour le diagnostic (`runtime check --commands`)
- `src/frame/lib_opendan/src/session_context.rs` : le contexte des processus d’une session et le jeton de session
- `src/frame/lib_opendan/src/transfer.rs` : la copie de fichiers entre environnements d’exécution
- `src/frame/lib_opendan/src/bin/`, `xagent_cli.rs` : les commandes `xagent` et `agent-session`
- `src/frame/agent_tool/src/runtime/` : les environnements d’exécution (native, remote_node, remote_ssh)
- `src/frame/agent_tool/src/runtime_context.rs` : l’injection du jeton de session
- `src/kernel/node_daemon/src/app_loader.rs` : le démarrage des conteneurs d’Agent et des processus hôtes, les montages
- `src/kernel/node_daemon/src/ext_tools.rs` : l’installation des paquets d’outils d’extension, le téléchargement des éléments en ligne et l’intervalle après des échecs successifs
- `src/kernel/buckyos-api/src/ext_tools_install/ensure.rs` : demander un élément en ligne au moment où on l’utilise, et l’attendre
- `src/frame/control_panel/src/ext_tools_mgr.rs` : `ext_tools.download` (demander le téléchargement d’un élément en ligne)
- `src/frame/opendan/src/browser/download.rs` : le téléchargement du navigateur à sa première utilisation
- `publish/exttool/ext-core/` : `agent-browser`, le lanceur `chromium` et `page-render` qui attendent le téléchargement du navigateur
- `cli/modules/ext_tools.ts` du dépôt `buckyos-websdk` : `buckyos ext-tools ensure`, `download`
- `src/frame/control_panel/src/agent_mgr.rs`, `agent_signing.rs` : la création des Agents, les enregistrements des Agents et la signature au nom des Agents
- `build_aios` : la construction de l’image aios, `opendan` et les liens des commandes
- `src/kernel/scheduler/src/app.rs`, `src/kernel/buckyos-api/src/app_schema.rs` : le mode d’exécution d’un Agent (`agent_run_mode`, `native_agent_node`)
- `src/apps/jarvis_agent/` : le modèle d’Agent intégré Jarvis
- `src/debug_jarvis.sh` : le débogage d’un Agent au premier plan sur la machine hôte

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Conception d’AgentRuntime](<../../design/llm_context/AgentRuntime 设计.md>)
- [OpenDAN Agent Session Runtime](<../../design/opendan/OpenDAN Agent-Session-Runtime.md>)
- [new opendan agent runtime](../../design/opendan/NewOpenDANRuntime.md)
- [Agent RootFS](<../../design/opendan/Agent RootFS.md>)
- [Découvrir rapidement l’Agent Loop fondée sur LLM Context](../../design/llm_context/readme.md)
