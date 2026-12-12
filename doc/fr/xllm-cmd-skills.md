<!-- source: doc/zh_CN/xllm-cmd-skills.md blob: 1beafe3142d469f552f13e885af8d38c6ce5bc4d -->
# xllm : cmd_skills

Un Agent sait exécuter des commandes, mais il ne sait pas d’emblée quelle commande utiliser pour un type de tâche, avec quels arguments, ni comment confirmer que cela a marché. BuckyOS comble ce manque avec les compétences (manuels) : un manuel en texte brut, écrit pour être lu par le modèle. Cet article décrit le mécanisme des manuels : ce qu’est une compétence, à qui s’adresse chacun des trois types de compétences, comment une session découvre, choisit, fige et assemble les manuels, comment manuels et commandes se répartissent le travail, d’où viennent les manuels, qui peut les installer et ce qu’un Agent peut modifier de lui-même. Il s’adresse aux contributeurs et aux développeurs qui veulent comprendre comment les manuels parviennent au modèle. Pour écrire vous-même un manuel, le vérifier, l’empaqueter et l’installer, voir [Compétences](../../sdk/fr/app-skills.md).

## Une compétence est du texte brut

Une compétence est un répertoire : `SKILL.md` plus un `references/` facultatif. `SKILL.md` commence par un front matter (métadonnées), suivi du corps ; `references/` contient les documents plus longs que le corps lit à la demande. Le répertoire ne peut contenir que ces deux éléments, et chaque fichier doit être du texte UTF-8.

Une compétence n’apporte ni commande ni script d’installation. Un paquet qui contient un répertoire `tools/` ou un fichier non textuel est refusé, avec l’indication d’en faire plutôt un paquet d’outils d’extension. Cette séparation a trois raisons :

- Installer un manuel consiste seulement à vérifier et copier des fichiers ; rien ne s’exécute. Le texte présente moins de risques que le code, et relire un manuel est plus facile pour le propriétaire que relire un programme.
- Les commandes s’exécutent sur les nœuds et ont leur propre voie d’installation et leur propre niveau de risque (voir « Répartition entre manuels et commandes » plus bas). Mêler des commandes à un manuel permettrait à un texte de contourner ces vérifications.
- Une même commande (comme `ffmpeg`) peut servir à de nombreux manuels et à de nombreux Agents ; le système l’installe une seule fois, au lieu que chaque manuel en apporte sa copie.

Le `cmd_skills` du titre de cet article est le nom du répertoire de la racine d’Agent où sont rangés les manuels de commandes ; ces manuels sont aussi appelés compétences de commande (cmd skills). Pour la structure d’ensemble de la racine d’Agent, voir [xllm : Agent Runtime](xllm-agent-runtime.md).

## Trois types de compétences

| Type | Répertoire | Pour qui | Comment elle parvient au modèle |
| --- | --- | --- | --- |
| work (compétence de commande) | `cmd_skills/<name>/` | Sessions de travail, sessions d’interface | Figée à la création de la session ; tout le corps entre dans la section `## Commands` du prompt système |
| plan | `plan_skills/<name>/` | Sessions de planification | Non injectée ; la session lit le fichier à la demande |
| goal | `goal_skills/<name>/` | Sessions d’objectif | Non injectée ; l’entrée de l’objectif indique les chemins des manuels qu’il utilise, lus à la demande |

Une compétence work dit « quelles commandes utiliser pour ce type de tâche, et comment vérifier le résultat ». Son `scope` décide à quelles sessions elle va : `work` (par défaut) aux sessions de travail créées pour accomplir un travail concret ; `ui` aux sessions d’interface, qui dialoguent avec l’utilisateur ; `ui, work` aux deux. Un manuel d’interface entre dans le prompt de chaque conversation : il doit donc être court.

Une compétence plan dit comment un type d’objectif se découpe, s’ordonne et se valide. Elle n’écrit pas de commandes concrètes et ne désigne pas de manuels. Une session de planification découpe un objectif en plusieurs Todos (éléments à faire, chacun accompli par une session de travail), et lit les compétences plan pour décider du découpage. Le comportement de planification du modèle Jarvis (`plan_simple`) regarde d’abord ce qui existe avec `agent-session skill list --kind plan`, et lit au plus deux manuels adaptés.

Une compétence goal s’adresse à un objectif (un objectif à long terme, que font avancer en continu un script de vérification et des réveils périodiques). La définition de l’objectif liste les manuels qu’il utilise ; l’entrée de chaque réveil en donne les noms et les chemins dans `<current_skills>`, et la session d’objectif les lit avec `cat` quand elle en a besoin. Les trois missions de l’objectif intégré d’auto-amélioration sont chacune une compétence goal (`self_improve_memory`, `self_improve_manuals`, `self_improve_tools`).

Seules les compétences work sont figées dans les prompts. Les compétences plan et goal sont des notes de méthode « à lire quand il faut » ; elles ne peuvent donc pas déclarer `scope` ni `commands`.

Les manuels fournis avec le modèle Jarvis peuvent servir de référence : `cmd_skills/` contient `ui_core`, `browser`, `aigc_image`, `share`, `skill_authoring`, etc. ; `plan_skills/` contient `plan_research`, `plan_software_change` et `plan_content_production` ; `goal_skills/` contient `goal_delivery`, `goal_upkeep` et les missions d’auto-amélioration citées plus haut.

## Le rôle du front matter dans le mécanisme

Le front matter au début de `SKILL.md` s’adresse au système ; le corps s’adresse au modèle. Les champs interviennent aux étapes suivantes (pour leur écriture et les règles de vérification, voir la section « Étape 2 : écrire SKILL.md » de [Compétences](../../sdk/fr/app-skills.md)) :

| Champ | Étape où il intervient |
| --- | --- |
| `description` | Index de découverte : c’est la seule ligne que voit celui qui choisit les manuels |
| `requires` | Index de découverte : une condition préalable affichée telle quelle, pour les humains et le modèle |
| `scope` | Choix et figeage : la compétence work va-t-elle aux sessions de travail, aux sessions d’interface ou aux deux |
| `platforms` | Figeage : un manuel n’est pas injecté quand le système de l’environnement d’exécution n’en fait pas partie |
| `commands` | État : indique de quel paquet d’outils d’extension vient chaque commande, et si ce paquet est installé ; ne participe pas au figeage et ne vérifie rien |

## L’index de découverte

Le modèle ne lit pas tous les manuels. Il consulte un index généré à partir des front matters. Lancer `agent-session skill list` dans une session donne une ligne par manuel, par exemple :

```text
media_check  [work] Check a delivered audio or video file with ffprobe. … — requires: a runtime with ffprobe — references: cmd_skills/media_check/references/ (1) — from media-check 0.1.0 — 518 bytes
```

Une ligne contient, dans l’ordre, le nom, le type (`[work]`, `[ui]`, `[ui,work]`, `[plan]`, `[goal]`) et la `description`, puis, selon les cas : les plateformes déclarées (comme `platforms: macos`), `requires`, le nombre de fichiers de `references/`, le paquet et la version d’origine, et la taille en octets. Les compétences plan et goal indiquent aussi le chemin de lecture, et les manuels désactivés par le propriétaire sont marqués `OFF`.

Les filtres courants sont `--kind work|plan|goal` et `--scope ui|work`. Les manuels désactivés ne sont pas listés par défaut ; `--all` les liste aussi. `--stats` ajoute le nombre de fois où chaque manuel a été figé par des sessions, et la date de la dernière fois.

`agent-session skill status` montre chaque compétence work telle que la voit le propriétaire : son `scope`, si elle est désactivée, les plateformes déclarées et, pour chaque commande de `commands`, le paquet d’outils d’extension dont elle vient et si la Zone a installé ce paquet. Une commande qu’aucun paquet d’outils d’extension ne fournit est marquée « no extension package provides it », et les commandes de la couche standard ne sont pas listées. Il ne vérifie les commandes sur aucune machine : on ne sait si une commande est là qu’au moment où elle s’exécute.

Comme le choix ne repose que sur l’index, `description` est la ligne la plus importante d’un manuel. Elle doit dire clairement « ce qu’il fait » et « quand l’utiliser », pour que celui qui choisit puisse choisir juste.

## Le choix : quels manuels prend une session

Selon la session, ce n’est pas la même partie qui décide des manuels à prendre.

```mermaid
flowchart LR
  creator["Désignés par le créateur<br/>--cmd-skill / todo add --skill"] --> work["Session de travail"]
  parent["Manuels de la session de travail parente<br/>(hérités si aucun n’est désigné)"] --> work
  uiset["Ensemble de manuels d’interface<br/>default_cmd_skills du modèle ou réglage du propriétaire"] --> ui["Session d’interface"]
  named["Manuels désignés pour une session de planification"] --> cand["skill_candidates<br/>(suggestions seulement)"]
  cand --> plan["Session de planification"] -->|todo add --skill| work
```

Sessions de travail : le créateur désigne les manuels. `agent-session create-worksession` prend `--cmd-skill <name>` (répétable), et un Todo prend `todo add --skill <name>`. Une session prend au plus 8 manuels (`MAX_CMD_SKILLS`). Un manuel désigné doit être une compétence work qui existe, n’est pas désactivée et a `work` dans son `scope`. Désigner une compétence plan ou goal est refusé, avec l’indication qu’elles se lisent à la demande. Quand aucun manuel n’est désigné, une session de travail dérivée d’une session de travail hérite des manuels figés dans sa session parente ; les manuels des sessions d’interface et des objectifs ne sont jamais hérités.

Les règles de désignation sont écrites dans le modèle ; celles de Jarvis sont dans `behaviors/skill_select_rule.inc` : choisir d’après `description` ; chaque manuel entre en entier dans le prompt, donc ne donner que ceux qui serviront, et aucun si aucun ne convient ; un manuel est un raccourci, pas une règle à suivre obligatoirement ; un manuel marqué de plateformes n’est donné qu’à un travail placé sur un environnement d’exécution de l’une de ces plateformes.

Sessions de planification : de simples candidats. Le `plan_simple` de Jarvis déclare `cmd_skills = "candidates"` dans les capacités de son comportement. Les manuels qui lui sont désignés ne sont pas figés ; ils sont listés sous la forme `- name: description` dans `<skill_candidates>` de la première entrée. La session de planification désigne les manuels séparément pour chaque Todo avec `--skill` ; un Todo sans `--skill` ne reçoit aucun manuel.

Sessions d’interface : l’ensemble de manuels d’interface. Les manuels que prend une nouvelle conversation viennent de `default_cmd_skills` de ce type de session dans le `agent.toml` du modèle : pour Jarvis, les discussions privées (`[session.ui]`) comme les discussions de groupe (`[session.group]`) utilisent `["ui_core"]`. Le propriétaire peut le modifier sur la page Compétences de l’Agent ou avec `buckyos skill ui-add|ui-remove|ui-reset`. L’ensemble modifié est enregistré dans `.meta/skills_state.json` et remplace le réglage du modèle, pour les discussions privées comme de groupe. L’ensemble ne peut contenir que des compétences work non désactivées qui ont `ui` dans leur `scope`, 8 au plus.

## Le figeage

À la création d’une session, son texte d’identité, son comportement d’entrée et tous les comportements accessibles depuis celui-ci par `meta.next` sont figés ensemble dans la configuration de la session, et les manuels sont figés au même moment. Chaque manuel est traité selon ces règles :

- Un manuel qui n’existe pas : la création échoue ; c’est une erreur du créateur.
- Un manuel désactivé par le propriétaire : il n’est pas pris, sans avertissement.
- Une session de planification (mode candidats) : seuls le nom et la `description` sont enregistrés, comme candidat.
- Dans une session d’interface, un manuel dont le `scope` est seulement `work` : il n’est pas pris.
- Un manuel qui déclare `platforms` alors que le système de l’environnement d’exécution n’en fait pas partie : il n’est pas injecté, et le prompt ne le mentionne pas. Si le créateur l’a désigné explicitement, la création échoue directement ; la raison ne parle que des plateformes et propose de placer le travail sur un environnement d’exécution de l’une d’elles, ou de ne pas prendre ce manuel.

En dehors des plateformes, le figeage ne confronte pas les manuels à l’environnement d’exécution : on ne sait si les commandes qu’utilise un manuel sont là qu’à l’exécution (voir « Répartition entre manuels et commandes » plus bas).

Ce qui est figé est le corps sans le front matter. Ensuite, quels que soient les manuels installés, révisés ou désactivés, les sessions de travail et les sessions d’objectif continuent d’utiliser la version figée à leur création ; seules les nouvelles sessions voient le changement. Les sessions d’interface font exception : après un changement des prompts ou des manuels de l’Agent, une session d’interface est figée une nouvelle fois, avec l’ensemble de manuels d’interface et le corps des manuels actuels, à la prochaine compression de son historique, ou quand elle reprend après plus d’une heure d’inactivité. Le but est de garder le prompt stable pendant une séquence de travail continue : ce que produit le modèle reste reproductible, et le préfixe stable peut être mis en cache par le service de modèle. Après une compression ou une longue inactivité, le préfixe doit de toute façon être reconstruit : c’est le bon moment pour passer aux nouveaux manuels.

Après la création d’une session de travail, l’hôte enregistre une utilisation, dans `usage` de `.meta/skills_state.json`, pour chaque manuel qu’elle a pris (une session qui n’a pris aucun manuel est aussi enregistrée une fois). C’est la source des statistiques d’utilisation.

## L’assemblage dans le prompt

Les manuels figés sont placés par l’assembleur de la session dans la section `## Commands` du prompt système. Pour l’ordre d’ensemble du prompt, voir [xllm : contexte LLM](xllm-llm-context.md).

- Pour une session de travail, la section commence par une phrase : les manuels qui suivent sont des raccourcis choisis pour cette session ; utilisez-les s’ils conviennent, une meilleure façon de faire est aussi acceptable. Puis chaque manuel a sa sous-section `### <name>`.
- Quand une session d’interface ne prend qu’un manuel, son corps est placé directement, sans titre de sous-section.
- La section ne contient que les manuels injectés. Les manuels laissés de côté parce que leurs plateformes ne correspondent pas ne sont pas listés, et rien n’est écrit sur les commandes dont dispose l’environnement d’exécution : un manuel que le modèle ne voit pas est un manuel que cette session ne peut pas utiliser.

`references/` n’entre pas dans le prompt. Le corps en donne le chemin (comme `$OPENDAN_AGENT_ROOT/cmd_skills/<name>/references/…`), et le modèle le lit quand il en a besoin. Les documents longs vont là ; le prompt ne porte que la partie utile à chaque fois.

## Répartition entre manuels et commandes

Un manuel ne décrit que l’usage des commandes. Les commandes elles-mêmes ont trois origines :

1. La couche standard : les commandes que BuckyOS fournit dans chaque environnement d’exécution, comme `agent-session`, `buckyos` et `aicc-tool`, et les commandes de compréhension et de génération de médias comme `gen_image` et `speech_to_text`. La liste est `STANDARD_TOOLS` dans `src/frame/lib_opendan/src/baseline.rs`. Comme les outils shell courants, ces commandes n’ont pas besoin d’être déclarées dans les manuels, et aucun paquet d’outils d’extension ne peut fournir une commande du même nom.
2. Les paquets d’outils d’extension : des outils comme `ffmpeg`, `pandoc`, `python` et `chromium`, empaquetés en PIKG (le format de paquet de BuckyOS) de type `ext_tools`, installés sur les nœuds par le système, partagés par tous les Agents de la Zone et gérés avec `buckyos ext-tools`. Certains outils sont volumineux et ne sont pas mis dans le paquet : ce sont des éléments en ligne que le nœud télécharge, comme le navigateur du paquet d’outils d’extension central `ext-core` (environ 200 Mo).
3. Les commandes que le propriétaire a installées par d’autres moyens sur ses propres nœuds.

Le système ne vérifie pas les commandes avant qu’un manuel soit utilisé. Un manuel que l’Agent peut voir (installé, non désactivé, avec un `scope` adapté et des plateformes qui correspondent) peut être désigné et injecté ; les commandes sont jugées au moment où on les utilise : une commande présente s’exécute normalement ; quand le paquet est installé mais qu’un élément en ligne dont la commande a besoin n’a pas encore été téléchargé sur ce nœud, la commande demande au nœud de le télécharger et attend, en affichant la progression, puis continue une fois le téléchargement terminé ; un téléchargement qui échoue est signalé tel quel, avec la raison ; quand le paquet n’est pas installé, le `command not found` que renvoie le shell est le résultat honnête.

Le champ `commands` du front matter liste les commandes hors de la couche standard. Il ne déclenche aucune installation et n’influe ni sur l’installation ni sur le figeage ; il sert seulement à montrer, dans `skill status`, sur la page Compétences et dans les plans d’installation, de quel paquet d’outils d’extension vient chaque commande et si la Zone a installé ce paquet ; et à comparer, lors des vérifications, avec les commandes que le corps utilise réellement.

Pour les détails sur les environnements d’exécution et sur la façon dont les éléments en ligne sont téléchargés, voir [xllm : Agent Runtime](xllm-agent-runtime.md).

## Origines et enregistrements

Chaque manuel a une origine, visible dans la sortie de `buckyos skill list` comme dans celle de `agent-session skill list --json` :

| Origine | Signification |
| --- | --- |
| `package` | Vient avec le modèle d’Agent : sous-paquet `agent` ou sous-paquet `agent_skills` du modèle, synchronisé lors des mises à niveau du modèle |
| `installed` | Installé à partir d’un paquet de compétences (un PIKG dont l’`app_type` est `agent_skills`) ou d’un répertoire |
| `imported` | Installé à partir d’un brouillon |
| `local` | Propre à l’Agent : ajouté par l’objectif d’auto-amélioration, ou écrit directement dans la racine |

Deux fichiers d’enregistrement se trouvent sous `.meta/` dans la racine d’Agent :

- `.meta/skills.json` : pour chaque manuel installé, le paquet d’origine, la version, l’AppId, l’empreinte du paquet, les niveaux de sécurité et de risque, et qui l’a approuvé (quand un Agent installe pour le compte du propriétaire, l’Agent concerné est aussi noté).
- `.meta/skills_state.json` : les enregistrements de désactivation, les statistiques d’utilisation, l’ensemble de manuels d’interface fixé par le propriétaire, les enregistrements d’audit, et l’activation de chaque mission de l’objectif d’auto-amélioration.

La synchronisation du modèle n’écrase pas les fichiers qui appartiennent à des paquets installés : une mise à niveau du modèle n’efface donc pas les manuels installés.

## Installation

L’installation se fait en deux temps. D’abord, l’Agent génère un plan d’installation, sans rien écrire. Après confirmation, l’installation se fait avec l’empreinte du plan (`plan_digest`), et elle est refusée si le plan et l’état réel ne concordent pas. Le plan indique chaque manuel, ce qu’il remplacera, ce qui sera supprimé, l’application des règles de version, le paquet d’outils d’extension dont vient chaque commande et si la Zone a installé ce paquet, ainsi que des avertissements de risque à l’intention du propriétaire : remplacement d’un manuel du même nom, `scope` contenant `ui`, téléchargement et exécution de scripts par l’Agent, installation de logiciels avec un gestionnaire de paquets, besoin des droits root, lecture de variables d’environnement qui ressemblent à des secrets, import à partir d’un texte sans signature, etc. L’installation elle-même ne fait que vérifier et copier des fichiers ; rien ne s’exécute.

Un paquet est identifié par son AppId : une version supérieure est une mise à niveau, tandis qu’une même version au contenu différent ou une version inférieure est refusée. Un manuel qui porte le même nom qu’un manuel d’une autre origine est refusé par défaut et ne le remplace que sur demande explicite ; à la désinstallation, le manuel du modèle qu’il avait remplacé est restauré. Pour les commandes et les règles exactes, voir « Publication et mise à jour » dans [Compétences](../../sdk/fr/app-skills.md).

## Autorisations

Installer un manuel change la façon dont l’Agent travaillera ensuite : l’installation, la suppression, la désactivation et l’ensemble de manuels d’interface restent donc entre les mains du propriétaire. L’Agent n’agit pour le compte du propriétaire que dans les conditions ci-dessous.

- Installer un paquet de compétences : l’appelant doit être administrateur de la Zone et propriétaire de cet Agent. Un Agent en lecture-écriture du propriétaire peut aussi installer pour le compte du propriétaire (sur lui-même ou sur un autre Agent du propriétaire), à condition que le niveau de risque du paquet ne soit pas « élevé ». La suppression suit la même logique : un Agent ne peut supprimer que des manuels venus d’un paquet de compétences et dont le niveau de risque enregistré n’est pas « élevé ». Un Agent en lecture seule ne peut ni installer ni supprimer.
- Installer un répertoire ou un brouillon, désactiver et réactiver, modifier l’ensemble de manuels d’interface, activer ou désactiver les missions d’auto-amélioration : uniquement le propriétaire. Si un Agent s’y essaie, il est refusé et reçoit la commande ou la page que le propriétaire doit utiliser.

Le niveau de risque d’un paquet de compétences est déterminé par sa signature. Les manuels appartiennent à la catégorie de contenu « texte d’Agent » : les paquets fournis avec le système, ou signés par un éditeur de confiance, par un utilisateur de cette Zone ou par un Agent de cet utilisateur, sont de risque faible ; les paquets non signés, ou signés par un contact ou par un inconnu, sont de risque moyen ; un paquet non signé, ou dont le signataire est inconnu, qui provient en plus d’une pièce jointe de message ou d’un lien (y compris une installation depuis une URL) passe à élevé. Quand un Agent installe un paquet non signé ou dont le signataire est inconnu, il compte comme « venant de l’extérieur », donc élevé, quelle que soit la provenance déclarée. Pour qu’un Agent installe un paquet qu’il a fait lui-même, il doit donc d’abord le signer avec `buckyos pikg sign --as-agent` ; c’est la Zone qui signe, avec la clé privée propre de cet Agent.

Le niveau de risque et les avertissements de risque de la section précédente sont deux choses différentes : le niveau décide si un Agent peut installer sans le mot de passe du propriétaire ; les avertissements sont des rappels sur le contenu du manuel, que le propriétaire voit chaque fois qu’il confirme une installation.

## L’Agent modifie ses propres manuels

Ce qu’un Agent peut modifier est limité. Tout ce qui décide où un manuel est utilisé et de quelles commandes il a besoin est laissé au propriétaire.

Révision : `agent-session skill revise <name> --file <nouveau SKILL.md> --reason <raison>`. Seuls les manuels qui ne viennent pas d’un paquet peuvent être révisés (origine `local` ou `imported`). Un changement de `scope`, `commands` ou `platforms` est refusé ; pour modifier ces champs, il faut écrire un brouillon. L’ancien texte est conservé dans le répertoire du manuel sous `revisions/<horodatage en millisecondes>.md`, et un enregistrement d’audit est écrit.

Ajout : `agent-session skill add <name> --file <SKILL.md> --reason <raison>`. Seules les sessions de l’objectif d’auto-amélioration et les sessions de travail qu’il envoie peuvent l’utiliser, et ce qu’elles ajoutent est une compétence work d’origine `local`. Elle doit passer les mêmes vérifications qu’un paquet installé, doit avoir une `description` et un corps, et son `scope` ne peut pas contenir `ui`.

Brouillons : `skills_drafts/<slug>/`, avec la même organisation qu’un paquet de compétences plus un `draft.json`, qui note d’où vient le texte d’origine, comment il a été découpé, quelles commandes ont été vérifiées sur quel environnement d’exécution, et une explication des risques à l’intention du propriétaire. Les brouillons ont deux sources : le propriétaire confie un texte à l’Agent (`buckyos skill import` ou la page Compétences), et l’Agent utilise le comportement `skill_import` pour le réécrire en brouillon selon le manuel `skill_authoring` ; ou l’objectif d’auto-amélioration écrit une modification qui demande une décision du propriétaire. Un brouillon ne prend jamais effet de lui-même : le propriétaire l’examine, puis l’installe ou l’abandonne. Pour les commandes, voir [Compétences](../../sdk/fr/app-skills.md).

L’objectif d’auto-amélioration est un objectif intégré au système, activé par le modèle d’Agent (Jarvis a `[session.goal.self_improve] enabled = true` dans `agent.toml`). Il a trois missions : `memory` (ranger la mémoire), `manuals` (tenir les manuels à jour avec le travail réel) et `tools` (fabriquer les outils qui manquent à l’Agent). Le propriétaire peut activer ou désactiver chaque mission sur la page Compétences ou avec `buckyos skill self-improve [duty] [on|off]`. La mission `manuals` compare les résultats réels des sessions de travail avec et sans manuels (les statistiques d’utilisation comptent les sessions de travail qui n’ont pris aucun manuel), puis révise un des manuels propres à l’Agent, écrit un brouillon, ou fait une suggestion au propriétaire. Ne rien changer est aussi une issue normale.

## Implémentation

- `src/frame/lib_opendan/src/skills.rs` : liste des manuels, vérification des paquets (lint), plans d’installation et avertissements de risque, règles de version, révision, ajout, ensemble de manuels d’interface, statistiques d’utilisation, brouillons, lecture et écriture de `.meta/skills.json` et `.meta/skills_state.json`
- `src/frame/lib_opendan/src/protocol/behavior.rs` : `SkillKind`, `SkillMeta`, analyse et validation du front matter (`split_front_matter`, `check_front_matter`, `skill_scope`, `skill_platforms`), `MAX_CMD_SKILLS`, la structure figée `FrozenPrompt`
- `src/frame/lib_opendan/src/state/behaviors.rs` : le figeage à la création d’une session (`freeze_config`), le nouveau figeage des sessions d’interface (`refrozen`), la vérification des manuels désignés (`check_named_skills`, `check_cmd_skill_names`)
- `src/frame/lib_opendan/src/runner/drive.rs` : quand les sessions d’interface sont figées de nouveau (`refresh_frozen`)
- `src/frame/lib_opendan/src/api.rs` : refus de créer une session si les plateformes d’un manuel désigné ne correspondent pas, héritage des manuels par les sessions de travail, enregistrement de l’utilisation
- `src/frame/lib_opendan/src/runner/assembler.rs` : la section `## Commands` (`commands_section`) et `<skill_candidates>`
- `src/frame/lib_opendan/src/runner/goal.rs` : `<current_skills>` dans l’entrée d’un objectif
- `src/frame/lib_opendan/src/template.rs` : `default_cmd_skills` et l’ensemble de manuels d’interface du propriétaire
- `src/frame/lib_opendan/src/xagent_cli.rs` : `agent-session skill list|status|revise|add` (ligne d’index `skill_line`), `create-worksession --cmd-skill`, `todo add --skill`
- `src/frame/lib_opendan/src/baseline.rs` : la liste des commandes de la couche standard `STANDARD_TOOLS`
- `src/frame/lib_opendan/src/goal.rs` : déterminer si une session appartient à l’objectif d’auto-amélioration
- `src/frame/opendan/src/skill_packages.rs` : lecture des paquets de compétences depuis la Zone, niveaux de risque, autorisations d’installation (`agent_may`)
- `src/frame/opendan/src/service.rs` : vérifications « propriétaire uniquement », « Agent en lecture seule » et « administrateur » de l’interface `skills.*`, et répartition des appels
- `src/frame/opendan/src/home.rs` : traitement de l’interface `skills.*`, vérification de l’empreinte du plan d’installation
- `src/frame/opendan/src/rootfs.rs` : synchronisation du sous-paquet `agent_skills` du modèle, conservation des fichiers des paquets installés
- `src/kernel/buckyos-api/src/pikg_trust.rs` : les tables des niveaux de sécurité et de risque des PIKG, les règles de version
- `src/kernel/buckyos-api/src/app_doc.rs` : `AppType::AgentSkills` et le sous-paquet `agent_skills`
- `src/apps/jarvis_agent/agent/agent.toml` : l’ensemble de manuels d’interface de Jarvis et l’activation de l’objectif d’auto-amélioration
- `src/apps/jarvis_agent/agent/behaviors/skill_select_rule.inc`, `plan_simple.toml`, `skill_import.toml`, `goal.toml` : les règles de choix des manuels, le mode candidats des sessions de planification, la génération des brouillons, la façon dont les objectifs lisent les manuels
- `src/apps/jarvis_agent/agent/cmd_skills/`, `plan_skills/`, `goal_skills/` : les manuels fournis avec Jarvis ; `cmd_skills/skill_authoring/` est le guide de format que suit l’Agent pour écrire des brouillons
- `src/frame/opendan/web/src/pages/Skills.tsx` : la page Compétences de l’Agent
- `cli/modules/skill.ts` du dépôt `buckyos-websdk` : la commande `buckyos skill`

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Guide de développement d’Agents OpenDAN](../../design/sdk/OpenDAN_Agent_Dev_Guide.md) (§2.4 skills)
- [Types de paquets PIKG](../../design/pikg/types.md)
