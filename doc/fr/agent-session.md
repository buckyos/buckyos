<!-- source: doc/zh_CN/agent-session.md blob: 44a6fc6d70ac2ddb1d6ebec42e2f77cd8d3557e1 -->
# Session d’Agent : les processus de l’AI OS

Dans un système d’exploitation traditionnel, un programme est un fichier sur disque, et un processus en est une exécution. Un processus a son propre numéro, son espace d’adressage, son état, ses entrées et sorties, ses relations parent-enfant ; il peut être ordonnancé, recevoir des signaux, être suspendu et repris. Dans l’AI OS de BuckyOS, l’équivalent s’appelle une session d’Agent (Agent Session, ci-après simplement session) : l’unité d’exécution dans laquelle un Agent traite une chose. Cet article suit l’idée qu’« une session ressemble à un processus » et explique point par point ce que contient une session, qui l’ordonnance, comment elle reçoit des entrées et des commandes de contrôle, comment elle crée des sous-sessions, et comment elle reprend après un plantage. Il s’adresse aux contributeurs qui veulent comprendre comment les Agents s’exécutent, et aux développeurs qui écrivent des compétences, des modèles ou des programmes de contrôle externes pour les Agents. À la fin de la lecture, vous devriez savoir lire un répertoire de session, savoir quand stop, pause et resume prennent effet, et savoir comment un objectif à long terme est réveillé encore et encore.

Les sessions sont implémentées dans `libopendan` (`src/frame/lib_opendan/`). Le service qui charge et héberge les sessions est l’Agent Loader d’OpenDAN (`src/frame/opendan/`). Le chargement d’un Agent, le changement de comportement et l’endroit où s’exécutent les commandes sont décrits dans [xllm : Agent Runtime](xllm-agent-runtime.md). Ce qui se passe à l’intérieur d’une boucle d’inférence et d’outils est décrit dans [xllm : contexte LLM](xllm-llm-context.md). Cet article ne traite que de la couche des sessions.

## Pourquoi voir une session comme un processus

Un Agent n’est pas un processus. Un Agent est un sujet doté de son propre DID (voir [Présentation de l’AI OS](aios-overview.md)), et un même Agent fait beaucoup de choses à la fois : discuter avec l’utilisateur, exécuter plusieurs tâches, surveiller quelques objectifs sur la durée. Chacune de ces choses a besoin de son propre contexte continu, de sa propre progression et de sa propre issue, sans se mélanger aux autres. C’est exactement le problème que les systèmes d’exploitation résolvent avec les processus : un même programme peut avoir plusieurs instances en cours, chacune ordonnancée, mise en attente et terminée indépendamment.

La principale différence entre une session et un processus est qu’une session n’occupe pas durablement un processus du système d’exploitation. Tout son état se trouve dans le répertoire de session sur disque. L’Agent Loader ne charge la session que lorsqu’il doit la faire avancer, et la décharge quand elle est inactive. Une session ressemble donc plutôt à un « processus persistant » : après un redémarrage de la machine ou un changement d’hôte, elle reprend depuis la dernière position commitée, tant que son répertoire existe.

Le tableau suivant sert de carte à l’article :

| Notion de processus | Équivalent dans une session | Implémentation principale |
| --- | --- | --- |
| Programme | Le modèle d’Agent, les classes de session de `agent.toml`, les comportements et les compétences ; figés dans la configuration de la session à sa création | `protocol/config.rs` |
| Type de processus | Session d’interface, session de travail, session d’objectif | `SessionKind` |
| PID | Le sid, par exemple `work-20261203-1` | `state/registry.rs` |
| Espace d’adressage | Le répertoire de session : configuration, état, journal de travail, instantanés des runs | `session/mod.rs`, `protocol/mod.rs` |
| État du processus | `RunState`, plus un indicateur de pause | `protocol/state.rs` |
| Ordonnanceur | Le Supervisor de l’Agent Loader et la boucle `drive` | `host/mod.rs`, `runner/drive.rs` |
| Pile d’appels | `process_stack` : les contextes de comportement suspendus | `runner/` |
| Entrée standard, sortie standard | Le bus d’entrée, `outbox` | `protocol/input.rs`, `runner/outbound.rs` |
| Signaux | Les enregistrements `control` du bus d’entrée | `runner/inputs.rs` |
| fork et wait | Les sous-sessions et `wait_children` | `api.rs`, `runner/children.rs` |
| Démons et tâches planifiées | Les objectifs et le GoalHost qui les réveille | `goal.rs`, `host/goals.rs` |
| Code de sortie | `Outcome`, le rapport final et l’état de validation | `protocol/state.rs` |
| Verrou de fichier | Le bail de pilotage | `lock.rs` |

Les chemins cités sans préfixe dans la suite sont relatifs à `src/frame/lib_opendan/src/`.

Un point prête facilement à confusion : dans le code, `process_stack`, `ProcessFrame` et `max_process_depth` désignent les contextes de comportement à l’intérieur d’une même session, l’équivalent de la pile d’appels d’un processus. Ce ne sont pas les « processus » dont parle cet article. En revanche, chaque commande qu’une session exécute dans son environnement d’exécution (un programme lancé par l’outil `shell`) est un vrai processus du système d’exploitation.

## Trois types de sessions

Un système d’exploitation a des shells interactifs, des traitements par lots qui se terminent une fois exécutés, et des démons résidents. Les sessions sont de même réparties en trois types selon leur rôle, définis par `SessionKind` dans `protocol/config.rs` :

| Type | Préfixe du sid | Rôle | Comment elle se termine |
| --- | --- | --- | --- |
| Session d’interface | `ui` | Répond à l’utilisateur sur la durée ; une conversation avec l’utilisateur correspond à une session d’interface | Ne s’arrête jamais, elle est seulement archivée : après l’archivage, le message suivant de la même conversation ouvre une nouvelle génération |
| Session de travail | `work` | Exécute une tâche déjà précise ; réussit dans ses limites, et doit aussi pouvoir échouer clairement | Réussit ou échoue, et laisse un rapport final |
| Session d’objectif | `goal` | Travaille autour d’un objectif à long terme ; à chaque réveil, elle observe, juge et agit | Quand l’objectif est atteint ou archivé ; la fin d’un réveil n’est pas la fin de l’objectif |

Le classement repose sur le rôle, pas sur « la présence ou non d’entrées de l’utilisateur » ni sur la durée d’exécution. Une session d’interface confie le travail à faire à des sessions de travail et ne garde que les décisions de l’utilisateur et les résultats, pour que la conversation principale ne soit pas noyée sous de longues sorties d’outils. Une session d’objectif peut ne rien faire quand il n’y a pas de travail concret. Quand il y a quelque chose à faire, elle peut agir directement ou créer une session de travail.

Un même type peut comprendre différentes classes de session, configurées sous `[session.<class>]` dans le `agent.toml` de l’Agent ; la classe par défaut est `work`. Par exemple, le plan à long terme qui porte une TodoList et crée une session de travail par élément est la classe `plan_simple` (`work_card.rs`), et la classe des sessions d’objectif est `goal`. Une classe fournit des politiques par défaut pour le cycle de vie, les entrées, le budget, etc. La façon dont la session raisonne réellement est décidée par un comportement (la configuration qui décide comment une session raisonne à une étape donnée).

## Identité : le sid et l’appartenance

Chaque session a un sid au format `<préfixe du type>-<YYYYMMDD>-<numéro>`, par exemple `work-20261203-1`. Le numéro est le compteur du jour pour cet Agent, attribué sous le verrou `.locks/session-ids.lock` (`reserve_session_id` dans `state/registry.rs`).

À la création d’une session, une clé est d’abord calculée. Pour les trois types, elle contient le DID de l’Agent. Une session d’interface y ajoute la clé de routage de la conversation ; une session de travail, son créateur et la clé d’idempotence fournie par l’appelant ; une session d’objectif, l’identifiant et l’époque de l’objectif (`ids.rs`). La correspondance entre clés et sid est conservée sous `state/sessions/.ids/` : créer de nouveau une session avec la même clé donne donc la même session. Ainsi, des situations comme « un appel d’outil a été rejoué » ou « un message a été livré deux fois » ne produisent pas de session supplémentaire. Une session de travail dont l’appelant n’a pas fourni de clé d’idempotence utilise une clé aléatoire : chaque création donne une nouvelle session.

La configuration d’une session indique à qui elle appartient : `agent_did` (l’Agent auquel elle appartient), `created_by` (qui l’a créée et par quelle voie), `owner`, et `driver`, le seul sujet autorisé à la faire avancer (l’appid du processus pilote). Un processus qui n’est pas le pilote et tente de faire avancer la session reçoit `NotDriver`.

## Espace d’adressage : le répertoire de session

L’espace d’adressage d’un processus contient le code, les données et la pile. L’« espace d’adressage » d’une session est un répertoire, par défaut `sessions/<sid>/` dans la racine de l’Agent (racine d’Agent, ou AgentRoot, située après déploiement dans `data/home/<owner>/agents/<agent_id>/`) :

```text
sessions/<sid>/
  readme.md, report.md            Description et rapport final, pour les humains
  .runtime/bin/                   Commandes propres à la session (comme agent-session)
  .opendan_agent_session/
    session_config.json           Configuration figée à la création : type, politiques, prompts, comportements, abonnements, canaux
    state.json                    État courant, le point de commit
    worklog.jsonl                 Journal de travail, en ajout seul
    summary.json                  Résumé après compression de l’historique
    static.json                   Statistiques : tokens, nombre d’inférences, tours, runs
    usage.jsonl                   Consommation de chaque inférence
    lease.json                    Bail de pilotage
    binding.json                  Liaison à l’environnement d’exécution, écrite au premier pilotage
    runs/<run_id>/                Enregistrement et instantanés de chaque run du contexte LLM
```

Quelques points de conception :

- La configuration est figée à la création. Si le modèle, les prompts, les comportements ou les manuels de l’Agent sont modifiés ensuite, les sessions de travail et les sessions d’objectif déjà en cours ne sont pas affectées, et ce qu’elles font reste prévisible ; pour utiliser la nouvelle configuration, il faut ouvrir une nouvelle session. Les sessions d’interface font exception. Après un changement des prompts de l’Agent, une session d’interface est figée une nouvelle fois, avec le texte d’identité, les comportements et les manuels actuels, à la prochaine compression de son historique, ou quand elle reprend après plus d’une heure d’inactivité (`prompt_cache_idle` ; le cache de préfixe du service de modèle a alors très probablement expiré). Le panneau de session d’OpenDAN affiche les différences entre la configuration actuelle et la configuration figée (`prompt.changed` dans le kRPC `ui.conversation`). Les paramètres d’exécution comme les abonnements et le routage des discussions de groupe peuvent être modifiés en cours d’exécution par des commandes de contrôle.
- `state.json` est le seul point de commit. Chaque changement d’état remplace ce fichier en entier, de façon atomique, incrémente `rev`, et note jusqu’où le journal de travail a été commité. La fin du journal au-delà de la position commitée est coupée au chargement suivant. Il n’y a donc pas d’état intermédiaire entre « commité » et « non commité ».
- Le journal de travail `worklog.jsonl` enregistre tout ce qui se passe dans la session : début et fin des tours, lots d’entrées, messages de l’utilisateur, réponses du modèle, chaque étape d’un comportement, résultats d’outils, commandes de contrôle, remise des rapports, etc. (`WorklogBody`). C’est à la fois le registre d’audit et la source à partir de laquelle l’historique de la conversation est reconstruit.
- Le répertoire ne dépend pas de son emplacement. Un répertoire de session n’a pas besoin d’être sous l’AgentRoot ; le registre de l’Agent (`state/sessions/<sid>.json` dans l’AgentRoot) note où il se trouve. L’état dans le registre n’est qu’un cache ; ce qui fait foi est le `state.json` de la session elle-même.

Contrairement à un processus, un répertoire de session n’est pas une frontière d’isolation. Les sessions d’un même Agent partagent le système de fichiers, la mémoire et l’identité externe de l’Agent. Les sessions n’échangent pas d’informations par leurs répertoires respectifs, mais par le retour des résultats et par les entrées (voir « Parents et enfants » plus bas).

## État et ordonnancement

### État

`protocol/state.rs` définit l’état d’une session :

- `RunState` : `created`, `ready`, `running`, `waiting`, `finished`.
- L’`Outcome` à la fin : `succeeded`, `failed`, `stopped`.
- La pause est un indicateur d’une autre dimension, `paused`, avec une source de pause `PauseSource` : `user` (quelqu’un l’a demandée), `parent` (la session parente a été mise en pause), `interrupted` (la session travaillait quand l’hôte a redémarré), `goal` (son objectif est en sommeil), `budget` (le budget de période de l’objectif ou le budget total d’arrière-plan de l’Agent est épuisé), `queue` (une même conversation ne fait qu’une chose à la fois, et la tâche précédente n’est pas terminée).

Les sources de pause sont enregistrées séparément parce que les conditions de reprise diffèrent. Quand la session parente reprend, la session reprend avec elle. Quand l’objectif se réveille, elle reprend avec lui. Quand la période de budget est réinitialisée, elle reprend automatiquement. Une session en file d’attente reprend automatiquement quand la tâche qui la précède a réussi. Une interruption causée par un redémarrage ne reprend qu’après la confirmation d’une personne.

### Ordonnancement

L’ordonnanceur est le Supervisor de l’Agent Loader (`host/mod.rs`). Il parcourt régulièrement le registre, trouve les sessions non terminées qu’il pilote, et donne à chacune une boucle de service : il appelle `runner::drive` pour faire avancer la session jusqu’à ce qu’elle soit inactive, attend son événement de réveil (émis à l’arrivée de nouvelles entrées), puis la fait avancer de nouveau. À l’arrivée de nouvelles entrées, `ensure_task` démarre immédiatement une boucle de service pour la session. Une session inactive depuis plus longtemps que la durée configurée est déchargée, et il ne reste que son état sur disque. Les sessions de premier niveau et les sous-sessions ont chacune leur propre boucle de service.

`drive` (`runner/drive.rs`) est le seul point d’entrée pour faire avancer une session. Il prend d’abord le bail de pilotage, puis boucle : prendre un lot d’entrées, le confier au run courant du contexte LLM pour qu’il avance, interpréter l’issue du run, décider si le tour se termine. Il s’arrête quand la condition d’arrêt demandée par l’appelant est remplie (inactivité, fin, tour clos, etc.).

### Une session ne fait avancer qu’une chose à la fois

À tout instant, une session n’a qu’un seul run en cours de pilotage (`live_run` dans `state.json`). Quand un comportement change ou appelle un sous-contexte, le run courant est suspendu et empilé dans `process_stack`, avec le rôle `parked` (passé à un autre contexte, il pourra y revenir plus tard) ou `caller` (il attend que le sous-contexte renvoie un résultat). Quand le sous-contexte se termine, l’appelant est dépilé et continue. Comme la pile d’appels d’un processus, c’est séquentiel. Pour les détails, voir [xllm : Agent Runtime](xllm-agent-runtime.md).

Ce pilotage séquentiel est un compromis délibéré. Le travail parallèle est confié à des sous-sessions, qui ont chacune leur boucle. À l’intérieur d’une session, les entrées restent ordonnées et l’état n’est modifié que par une inférence à la fois, pour que la reprise puisse rejouer de façon déterministe.

### Le droit de piloter : le bail

Pour faire avancer une session, il faut détenir son bail : un verrou de fichier exclusif sur `lease.json` (`lock.rs`). Le verrou est détenu pendant tout le pilotage et libéré par le système d’exploitation quand le détenteur se termine ou plante. Il n’y a ni expiration ni renouvellement, et rien ne dépend des horloges. À chaque prise du bail, son époque augmente de un ; avant d’écrire, le détenteur peut vérifier qu’il détient toujours le bail (`fenced`). Les runs, l’entretien de la mémoire, les artefacts, etc. utilisent le même type de verrou.

## Tours : d’une entrée à un résultat

Un processus traite une requête ; une session traite un tour : à partir d’un lot d’entrées, à travers un certain nombre d’inférences, d’appels d’outils et de changements de contexte, jusqu’à la remise d’un résultat ou une issue claire.

- Quand aucun tour n’est ouvert, un lot d’entrées commité ouvre un nouveau tour (`runner/receipts.rs`). Les entrées qui arrivent pendant qu’un tour est ouvert sont fusionnées dans le tour courant.
- Seule la session peut clore un tour. L’issue est l’une des valeurs de `TurnStatus` : `completed` (un résultat a été remis), `failed` (erreur irrécupérable), `budget_exhausted` (budget épuisé), `stopped` (arrêté par stop).
- Les interruptions, les erreurs réessayables, un contexte qui ne tient plus, l’attente de tâches longues ou de sous-sessions lancées par ce run ne terminent pas le tour. Après la reprise, le même tour continue.
- Chaque tour est aussi une tâche du gestionnaire de tâches (`runner/turn_task.rs`) : le Centre des tâches montre donc ce que fait l’Agent. Quand cette tâche est annulée dans le Centre des tâches, une session d’interface ou une session d’objectif ne termine que ce tour, tandis qu’une session de travail arrête tout le travail (`CancelBridge` dans `src/frame/opendan/src/tasks.rs`).

Le moment où une session se termine est déterminé par les conditions de fin de sa configuration (`EndConditionType`) : le modèle déclare explicitement avoir terminé, la sortie satisfait un schéma, ou le nombre de tours terminés atteint une limite.

## Entrées et sorties

### Le bus d’entrée

Chaque session a un bus d’entrée, l’équivalent de son entrée standard, mais typé. Les enregistrements du bus (schéma `opendan.session_input/3`, `protocol/input.rs`) sont de trois types :

| Type | Contenu |
| --- | --- |
| `msg` | Un message : des paroles envoyées par l’utilisateur ou par un autre sujet |
| `event` | Un événement, avec sa source : un objet, une session, une tâche, un minuteur ou le système |
| `control` | Une commande de contrôle (voir la section suivante) |

Dans la Zone, le bus est implémenté avec kmsg, la file de messages fiable du noyau, à raison d’une file par session (`channel/kmsg.rs`). L’expéditeur vérifie la capacité avant d’ajouter. Au plus 64 enregistrements peuvent être en attente (`MAX_PENDING_INPUTS`) ; quand la file est pleine, l’expéditeur reçoit `InputFull`. Le monde extérieur entre par des passerelles : `msg` (les messages de MessageHub), `task` (la fin d’une tâche), `timer` (les minuteurs) et `kevent` (les événements du noyau), sous `bridge/`, ne font que livrer. Elles ne décident pas de la façon dont les événements sont traités.

Une session peut s’abonner à des événements, selon deux modes (`SubscriptionMode`) :

- Abonnement actif (`active`) : l’événement devient une entrée, réveille la session et lui donne une nouvelle occasion de s’exécuter.
- Semi-abonnement (`semi`) : l’événement est fusionné dans la liste des éléments à observer de l’état, et apparaît comme contexte avant le prochain lot d’entrées contrôlées. Il ne réveille pas la session à lui seul et ne provoque pas d’inférence supplémentaire. Il convient quand une inférence doit « jeter un œil aux changements de l’environnement au passage », par exemple le fuseau horaire de l’utilisateur, l’état du navigateur ou une tâche suivie.

Chaque lot d’entrées consommé a un reçu. `(run_id, input_seq)` identifie le lot. Le reçu est enregistré avec l’instantané du run et note quel tour le lot a ouvert et quelles entrées il contenait. La progression de la consommation de chaque source est conservée séparément dans l’état, et un cache de déduplication empêche qu’une même entrée soit consommée deux fois.

Une contrainte essentielle : rien n’attend dans la boucle d’inférence. Si un outil n’a pas terminé dans son budget d’attente, il renvoie un identifiant de tâche. La session suit ces tâches et ces sous-sessions hors de la boucle, et les résultats reviennent au même run comme entrées `event`. Poser une question à l’utilisateur fonctionne de la même façon : la question est une tâche, et la réponse de l’utilisateur est son résultat.

### Sorties

Les réponses de la session sont écrites dans l’`outbox` de son état, dans le même commit que celui qui clôt le tour (`runner/outbound.rs`). Ce n’est qu’après le commit qu’elles sont remises à l’expéditeur. Tant qu’un enregistrement n’a pas été envoyé avec succès, il porte une clé fixe ; après un redémarrage de l’hôte, il est renvoyé avec la même clé, et le destinataire déduplique grâce à elle. La destination d’une réponse (`ReplyRoute`) peut être un message (renvoyé dans la conversation) ou la session parente.

Les rapports et les artefacts sont un autre type de sortie. Le rapport final d’une session de travail est écrit dans `report.md`, et les fichiers du rapport sont stockés comme objets nommés dans le NamedStore, dans le bucket `artifacts` de l’application de cet Agent (voir [Noyau : RDB, DFS et NamedStore](kernel-storage.md)).

## Contrôle : les signaux

Les processus reçoivent le contrôle externe par des signaux. Les commandes de contrôle d’une session passent par le même bus d’entrée, avec le type `control` (`ControlCommand`) :

| Commande | Effet |
| --- | --- |
| `stop` | Arrêt. La portée `turn` ne termine que le tour courant ; `session` agit selon le type : une session de travail se termine en `stopped` (avec ses sous-sessions non terminées), une session d’objectif met son objectif en sommeil, une session d’interface refuse ; `archive` archive une session d’interface |
| `pause` / `resume` | Pause et reprise, en cascade sur les sous-sessions non terminées. `resume` est aussi le moyen de reprendre après « une interruption causée par un redémarrage » |
| `retract` | L’utilisateur retire un message : s’il est encore dans la file, il est abandonné ; s’il a été consommé et que son tour n’est pas terminé, ce tour est arrêté ; si le tour est terminé, la commande est sans effet |
| `decide` | Validation des artefacts d’une session terminée : `accept` ou `discard`. C’est la seule entrée qu’une session terminée accepte encore |
| `subscribe` / `unsubscribe` | Ajout ou retrait d’abonnements |
| Autres | `activity`, `perceive`, `reply_mode`, `route_group`, `goal_skills`, etc. ajustent les paramètres d’exécution |

Faire passer les commandes de contrôle par le bus plutôt que de modifier l’état directement présente deux avantages. Le contrôle est ordonné, auditable et récupérable comme les entrées ordinaires. Et quand la session n’est pas chargée, la commande n’est pas perdue : elle prend effet au prochain chargement.

Où les commandes prennent-elles effet ? Les inférences et les appels d’outils sont longs, et la session n’attend pas qu’ils se terminent d’eux-mêmes. Avant chaque appel d’outil et avant chaque inférence, le crochet de point de contrôle (`runner/hook.rs`) vérifie la situation. S’il y a un stop, un stop au niveau du tour, une pause, une durée de vie expirée, ou de nouveaux messages que la configuration demande de lire en cours de travail, il interrompt le run courant. Les opérations externes déjà en cours ne sont pas annulées ; la session garantit seulement qu’elle ne commence aucune nouvelle action.

Il y a trois points d’entrée externes : les méthodes kRPC d’OpenDAN `session.stop`, `session.pause`, `session.resume` et `session.decide` (elles déposent un enregistrement sur le bus et réveillent la boucle de service, sans modifier l’état directement) ; la ligne de commande `xagent ctl <sid> stop|pause|resume|…` ; et `/stop` et `/resume` dans une discussion.

## Parents et enfants : les sous-sessions

Un processus peut créer un processus enfant avec fork et l’attendre avec wait. Une session peut créer des sous-sessions (`create_sub_session` dans `api.rs` ; dans son environnement d’exécution, un Agent utilise `agent-session create-worksession`). L’`origin` d’une sous-session enregistre la session parente, le mode de compte rendu (`final` : ne rapporter que les situations qui demandent de l’attention, et l’issue ; `progress` : envoyer aussi la progression ; `none` : ne rien envoyer), et l’appel d’outil qui l’a créée.

- Le nombre et la profondeur sont limités : chaque session peut avoir au plus 4 sous-sessions non terminées à la fois (`max_sub_sessions` ; le travail envoyé par un objectif est compté pour l’objectif dans son ensemble), imbriquées sur au plus 2 niveaux (`max_session_depth`). Une session d’objectif n’est jamais une sous-session.
- La session parente n’a pas besoin de s’abonner à ses sous-sessions. L’hôte lit le registre et synthétise des entrées pour la session parente : une sous-session est terminée, a besoin d’une entrée, ou a besoin d’une décision (`runner/children.rs`). Du point de vue d’un appel d’outil, une sous-session est une tâche longue dont l’identifiant est `session:<sid>`.
- Le run de la session parente peut répondre à l’utilisateur ou céder la main avant la fin de ses sous-sessions. Il garde alors le tour ouvert, note quelles sous-sessions il attend (`wait_children`), et continue quand leurs issues arrivent.
- stop et pause s’appliquent en cascade aux sous-sessions ; quand la session parente est arrêtée, ses sous-sessions s’arrêtent aussi.

Une sous-session copie la configuration du modèle et de l’environnement d’exécution de la session parente, mais elle a sa propre liaison d’identité et son propre contexte, et n’hérite pas de tout l’historique d’inférence de la session parente. Ce dont elle a besoin, la session parente l’écrit clairement dans la description de la tâche. Cela diffère de fork, qui copie tout l’espace d’adressage, et c’est voulu : une session de travail ne doit dépendre que du cahier des charges qui lui a été remis explicitement.

## Objectifs : les démons et leur réveil

Un démon reste résident et est réveillé par des tâches planifiées ou des événements. Une session d’objectif correspond à un objectif à long terme, mais elle « reste résidente » par la persistance, pas en occupant un processus.

Un objectif est d’abord un objet, stocké sous `state/goals/<goal_id>/` dans l’AgentRoot : sa définition (`goal.json`, avec le calendrier et le script de vérification) et ses révisions, son état, l’enregistrement de chaque réveil (`activations.jsonl`), la progression de l’ordonnancement par l’hôte (`schedule.json`), et les données de chaque époque. L’état d’un objectif est `active`, `paused`, `achieved` ou `archived`. Chaque époque de chaque objectif a une session d’objectif. La configuration de la session note seulement à quel objectif et à quelle époque elle est liée ; l’état de l’objectif en cours et le réveil en cours sont conservés dans son `state.json`. Rouvrir un objectif terminé (reopen), ou faire repartir de zéro un objectif en cours (restart), ouvre une nouvelle époque avec une nouvelle session.

Un réveil (Activation) est un tour de la session d’objectif. Une session d’objectif ne décide jamais elle-même du moment de son réveil. Les réveils sont gérés par le GoalHost de l’hôte (`host/goals.rs`) :

1. Des occasions de s’exécuter sont produites selon le calendrier (un intervalle ou une expression cron, `goal_time.rs`). La fin d’un travail enfant, la réponse de l’utilisateur à une question, un déclenchement manuel ou l’arrivée d’un événement lié produisent aussi des occasions de s’exécuter.
2. Contrôle d’admission (`gate_now` dans `goal.rs`) : un objectif ne s’exécute pas pendant son sommeil ; il ne s’exécute pas si l’intervalle minimal depuis la dernière inférence n’est pas écoulé ; il ne s’exécute pas quand le budget de période ou le budget total d’arrière-plan de l’Agent est épuisé. Il existe aussi une garantie ferme : un objectif qui ne s’est pas exécuté depuis trop longtemps reçoit une occasion, quel que soit le budget.
3. Pour un objectif doté d’un script de vérification, le script s’exécute dans Deno (`goal_check.rs`). Le script exporte `check(ctx, state)` et renvoie s’il faut s’exécuter, la raison, l’état à conserver, et des notifications qui peuvent être envoyées directement à l’utilisateur. Le script ne fait qu’observer : il n’exécute aucune commande, n’écrit aucun fichier et ne consomme aucun token. Quand l’admission échoue pour une autre raison que le sommeil, le script s’exécute quand même et ses notifications sont quand même envoyées ; seule la conclusion « il faut s’exécuter » est mise de côté. Beaucoup de « rappels à heure fixe » sont accomplis à cette étape, sans inférence.
4. Quand tout est passé, un événement de source `system:goal` est déposé dans la session d’objectif, ce qui démarre une Activation.

Un objectif peut aussi avoir des jobs (`goal_jobs.rs`) : des programmes qui s’exécutent selon un calendrier, sans aucune inférence. La collecte et le tri périodiques de données s’écrivent mieux sous forme de jobs, que l’objectif ajuste au besoin.

## Persistance et reprise

Quand un processus plante, il disparaît. Une session doit pouvoir continuer. La reprise repose sur trois éléments :

- Le point de commit. Le remplacement atomique de `state.json` est le seul point de commit. La partie du journal de travail au-delà de la position commitée est caduque.
- Les points de contrôle. Avant chaque appel d’outil et avant chaque inférence, l’instantané du run est écrit dans `runs/<run_id>/` (`session/runs.rs`). L’instantané est la seule base de la reprise.
- La réconciliation. Au chargement, `runner/reconcile.rs` compare l’état, les enregistrements des runs et les reçus. Il supprime les runs orphelins que rien ne référence, soumet de nouveau, d’après leurs reçus, les lots d’entrées en avance sur l’état, puis restaure le run depuis son instantané.

La reprise ne rejoue pas aveuglément. Le premier appel d’outil de l’instantané qui n’a pas de résultat est de nouveau distribué avec le même identifiant d’appel. L’environnement d’exécution cherche d’abord le travail antérieur par cet identifiant (par exemple la sortie d’une commande shell déjà terminée) ; les outils idempotents sont réexécutés ; les autres sont remis au modèle avec un « résultat inconnu » pour qu’il en juge. Les remises externes, comme le rapport final et les réponses, n’ont lieu qu’une fois, ce que garantissent des clés fixes.

Le redémarrage de l’hôte est un cas particulier. Les sessions qui travaillaient au moment du redémarrage ne continuent pas automatiquement. Elles sont mises en pause avec la source `interrupted` (`mark_interrupted` dans `runner/drive.rs`), l’Agent Loader prévient l’utilisateur, et l’utilisateur décide s’il faut faire `resume`. La raison est qu’une opération externe a pu être à moitié faite au moment de l’interruption, et qu’une reprise automatique n’est pas forcément sûre. Les réponses qui n’ont pas été envoyées le sont après le redémarrage.

Les versions de données incorrectes sont traitées avec la même prudence. `state.json`, `session_config.json` et les instantanés des runs portent tous une version de schéma. Quand une session rencontre une version qu’elle ne connaît pas, elle passe en `RecoveryBlocked` et laisse tout en place, sans deviner ni migrer.

## Les commandes exécutées dans une session

Les commandes qu’une session exécute dans son environnement d’exécution sont de vrais processus du système d’exploitation, et elles doivent savoir à quelle session elles appartiennent. Sur la machine où tourne le service d’Agent, les commandes trouvent la session grâce aux variables d’environnement (`OPENDAN_AGENT_DID`, `OPENDAN_SESSION_ID`, `OPENDAN_AGENT_ROOT`, etc.) et à l’AgentRoot. Les autres nœuds que le propriétaire ouvre à l’Agent n’ont rien de tout cela. À chaque pilotage, `libopendan` écrit `.opendan/session.json` et `.opendan/session.token` dans le répertoire de travail de la session (sauf sur les nœuds raccordés en lecture seule). Ce jeton est émis avec la clé de l’Agent et n’est valable que pour cette session. Il ne peut appeler que quelques méthodes d’OpenDAN (`session.helper`, `session.task`, `session.token_refresh`, `session.service_token`) : exécuter des commandes `agent-session` au nom de cette session, interroger les tâches de ce run, et obtenir le jeton de session BuckyOS propre à l’Agent (implémenté dans `session_context.rs`). L’outil en ligne de commande `agent-session` (`xagent_cli.rs`) fournit des sous-commandes pour déposer des entrées, envoyer des commandes de contrôle, créer des sessions de travail, gérer les Todos et les objectifs, envoyer des notifications, et interroger la mémoire et les compétences.

Pour les outils et les compétences que les Agents peuvent utiliser, voir [xllm : cmd_skills](xllm-cmd-skills.md) et [Présentation de l’AI OS](aios-overview.md).

## Ce qui distingue une session d’un processus

L’analogie s’arrête ici. Quelques différences méritent d’être retenues :

- Une session n’isole ni le système de fichiers ni l’état externe. Les sessions d’un même Agent partagent l’AgentRoot, la mémoire et l’identité. L’isolation et les autorisations relèvent de l’environnement d’exécution et des mécanismes d’autorisation du système (voir [Autorisations et confidentialité](permission-and-privacy.md)).
- Une session ne reste pas en mémoire. Être suspendue et déchargée est le cas normal ; le chargement, la réconciliation et la reprise font partie de chaque pilotage.
- La « sortie » d’une session ne se résume pas à un code de sortie. Une session de travail laisse un rapport final quand elle se termine, et ses artefacts ont un état de validation (`pending`, `accepted`, `discarded`), qu’une personne ou un niveau supérieur fixe avec `decide`.
- Une sous-session ne copie pas le contexte de la session parente. Les résultats reviennent par les entrées, pas par une mémoire partagée.

## Implémentation

- `src/frame/lib_opendan/src/protocol/` : les structures persistantes d’une session : configuration (`config.rs`), état (`state.rs`), bus d’entrée (`input.rs`), journal de travail (`worklog.rs`), objectifs (`goal.rs`), constantes de répertoire (`mod.rs`)
- `src/frame/lib_opendan/src/ids.rs`, `src/frame/lib_opendan/src/state/` : attribution des sid, registre de l’Agent, organisation de l’AgentRoot
- `src/frame/lib_opendan/src/session/` : répertoires de session, commits, enregistrements des runs et points de contrôle ; `live.rs` est le seul à écrire pendant que le bail est détenu, et `commit_state` est le point de commit
- `src/frame/lib_opendan/src/runner/` : la boucle de pilotage `drive.rs` (y compris le nouveau figeage des sessions d’interface), entrées et reçus, commandes de contrôle, sorties, sous-sessions, réconciliation de reprise, crochet de point de contrôle, tâches des tours
- `src/frame/lib_opendan/src/host/` : le Supervisor (ordonnancement et chargement), les files séquentielles, le GoalHost
- `src/frame/lib_opendan/src/channel/`, `src/frame/lib_opendan/src/bridge/` : les files du bus d’entrée et les passerelles vers l’extérieur
- `src/frame/lib_opendan/src/lock.rs` : le bail de pilotage
- `src/frame/lib_opendan/src/api.rs` : création des sessions, création des sous-sessions, dépôt des entrées
- `src/frame/lib_opendan/src/goal.rs`, `goal_check.rs`, `goal_jobs.rs`, `goal_time.rs` : objectifs, scripts de vérification, jobs, calendriers
- `src/frame/lib_opendan/src/work_card.rs`, `todos.rs` : la classe des plans à long terme et la TodoList
- `src/frame/lib_opendan/src/session_context.rs`, `xagent_cli.rs` : l’identité des commandes dans une session et la ligne de commande `agent-session`
- `src/frame/opendan/` : l’Agent Loader : charge l’AgentRoot, démarre le Supervisor, interface kRPC (`session.*`, `ui.*`, `goals.*`)
- `src/frame/opendan/src/tasks.rs` : la passerelle d’annulation entre les tours et le Centre des tâches (`CancelBridge`)
- `src/frame/opendan/src/objects.rs` : stockage des artefacts dans le bucket `artifacts`
- `test/opendan/` : les JSON Schema du protocole et les répertoires de référence des scénarios de reprise

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Conception de l’architecture des sessions d’Agent d’OpenDAN](<../../design/opendan/OpenDAN Agent Session架构设计.md>) : les rôles des trois types de sessions, le modèle des objectifs, l’ordonnancement et les budgets
- [Protocole des sessions d’Agent](../../design/opendan/protocol/README.md) : index des documents du protocole, règles de version, scénarios des répertoires de référence
- [Session Directory Protocol](<../../design/opendan/protocol/Session Directory Protocol.md>) : organisation des répertoires, ordre des commits, règles des tours, règles de reprise
- [Session Input Protocol](<../../design/opendan/protocol/Session Input Protocol.md>) : le bus d’entrée, les abonnements, les reçus, la création des sous-sessions et leurs comptes rendus
- [Session Control Protocol](<../../design/opendan/protocol/Session Control Protocol.md>) : la sémantique complète de stop, pause, resume et de la cascade
- [Lease Protocol](<../../design/opendan/protocol/Lease Protocol.md>) : le droit de piloter et les différents verrous
- [Agent State Protocol](<../../design/opendan/protocol/Agent State Protocol.md>) : organisation de l’AgentRoot, registre, objectifs
- [Découvrir rapidement l’Agent Loop d’OpenDAN fondée sur LLM Context](../../design/llm_context/readme.md) : Round, Step, Turn et changement de contexte
