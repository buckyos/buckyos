<!-- source: doc/zh_CN/aiworkspace.md blob: 71f39e0cb65862da4a9a6db093ba2c7879c7a86b -->
# AiWorkspace

AiWorkspace (espace de travail IA, abrégé aiws dans le code) est l’espace de travail structuré de BuckyOS que les personnes et les Agents modifient ensemble. Il ressemble à un document en ligne, avec des tables, du texte enrichi, des canevas libres, des cartes mentales, des tâches et des calendriers ; mais à l’intérieur, c’est un espace d’objets versionné, soumis à des autorisations et programmable, dans lequel les Agents et les programmes peuvent lire et écrire chaque objet aussi précisément que les personnes. Cet article présente le modèle de données d’AiWorkspace, les contrôles et la bibliothèque standard, les blocs de vœu (un Agent exécute une demande et réécrit les résultats), les paquets d’extension et les modèles, les autorisations et les ressources, ainsi que les interfaces externes. Il s’adresse aux contributeurs qui veulent comprendre son fonctionnement, et aux développeurs qui veulent écrire pour lui des contrôles, des modèles ou de l’automatisation. À la fin de la lecture, vous devriez savoir quels objets contient un espace de travail, comment une modification est soumise par un commit, et comment un bloc de vœu passe d’une phrase à un programme qu’on peut exécuter encore et encore.

Pour savoir pourquoi AiWorkspace est une bonne cible de développement pour les agents de code, voir [AiWorkspace : une abstraction de plus haut niveau pour les agents de code](aiws-for-code-agents.md).

## Qu’est-ce qu’AiWorkspace

Pour faire participer l’IA au travail de bureau, on demande souvent à un modèle de générer directement un fichier Office ou un morceau de HTML. Le résultat est à usage unique : les données et la présentation sont mêlées, changer un chiffre oblige à tout régénérer, et personne ne peut dire qui a changé quoi ni sur quelle version des données repose un résultat. AiWorkspace choisit de définir d’abord le document lui-même :

- Un document est un arbre d’objets. Les tables, les enregistrements, le texte enrichi, les images et chaque bloc d’un canevas sont des entités qui ont un ID et un nom stables.
- Toute modification est un commit. Les modifications faites par les personnes dans l’interface, les commandes des Agents et les réécritures des programmes passent par les mêmes opérations et la même validation ; elles peuvent être annulées et retracées.
- Les données et la présentation sont séparées. Une même table peut être affichée en même temps sous forme de table, de tableau Kanban, de calendrier et de graphique ; les réglages de présentation ne polluent pas les données.
- Les productions de l’IA ont une provenance. Les résultats qu’un bloc de vœu réécrit enregistrent les versions des entrées sur lesquelles ils reposent ; quand les entrées changent, les résultats s’affichent comme périmés.

AiWorkspace s’exécute dans la Zone de l’utilisateur. Ses données sont conservées dans le stockage de la Zone, et les appels à l’IA passent par l’AICC de la Zone (AI Compute Center, voir [Présentation de l’AI OS](aios-overview.md)).

Il se compose des parties suivantes :

| Partie | Emplacement | Rôle |
| --- | --- | --- |
| Noyau de données | `src/frame/aiworkspace/core/` | Logique pure : modèle d’objets, planification et validation des opérations, vérification des autorisations, contrat des blocs de vœu. N’accède ni au réseau ni aux fichiers, et peut être compilé en WASM pour s’exécuter dans le navigateur |
| Stockage | `src/frame/aiworkspace/store/` | Base de documents SQLite, conservation des objets, bibliothèque de contrôles, enregistrements d’exécution des blocs de vœu |
| Service | `src/frame/aiworkspace/server/` | Service système `aiworkspace` : interface kRPC, téléversement et téléchargement, authentification, orchestration des blocs de vœu |
| Hôte des macros | `src/frame/aiworkspace/aiws/` | L’hôte qui exécute les programmes des blocs de vœu, et la documentation d’API montrée aux modèles |
| Interface | `src/frame/desktop/src/app/aiworkspace/` | L’application AiWorkspace dans Desktop (interface web) |
| Ligne de commande | `buckyos aiws` | Point d’entrée pour les Agents et les scripts |

## Modèle de données

### L’espace de travail et ses deux arbres

Un espace de travail (Workspace) a son propre `workspace_id`, un nom et un propriétaire. Son contenu est réparti en deux arbres, rattachés à des nœuds système fixes :

- Arbre des données `data` : tables, texte enrichi, enregistrements, références de ressources, annotations, blocs de vœu, définitions de contrôles et autres entités de données, que l’on peut organiser en dossiers.
- Arbre des canevas `surfaces` : les canevas (appelés Surface dans le code) et les dossiers de canevas. Sur un canevas se trouvent des blocs, des groupes et des contrôles.

Chaque canevas a un dossier de contenu correspondant (dans le dossier système `canvas-content` sous `data`), où vont par défaut les données créées sur ce canevas. Chaque entité a un chemin : par exemple, `/data/Ventes` est une table et `/surfaces/Journal/2026-11/11-13` est un canevas. Les liens désignent les entités par leur ID, si bien que déplacer ou renommer une entité ne casse pas les liens.

Les données et les canevas sont séparés en deux arbres pour qu’une même donnée puisse apparaître sur plusieurs canevas et dans plusieurs blocs, sans que la suppression d’un bloc supprime par erreur des données encore utilisées ailleurs.

### Entités et valeurs

Les principaux types d’entités de données :

| Type | Description |
| --- | --- |
| Table | A des définitions de champs et des enregistrements. Les types de champ comprennent le texte, le nombre, le décimal exact, la devise (avec un code de devise ISO 4217), la date, le choix unique, le choix multiple, la personne, la référence d’objet (vers une image, un canevas ou un enregistrement d’une table), l’objet JSON, etc. ; les champs peuvent avoir des contraintes comme une valeur par défaut, obligatoire ou unique |
| Enregistrement | Un ensemble de propriétés nommées, adapté à une fiche ou à un jeu de paramètres |
| Texte enrichi | Texte structuré ; les mises à jour incrémentales du CRDT Loro permettent à plusieurs personnes de le modifier en même temps |
| Référence de ressource | Pointe vers un fichier ou une image du stockage de la Zone ; les octets ne sont pas copiés dans le document |
| Annotation | Commentaires et pense-bêtes ancrés à une entité, une plage ou une citation |
| Bloc de vœu | Une demande avec son analyse, son programme et ses enregistrements d’exécution (voir plus bas) |
| Définition de contrôle | La définition d’un contrôle d’extension et un instantané de son code source |

Une table peut aussi déclarer un schéma métier. `buckyos.todo@1` (tâches) et `buckyos.calendar@1` (agenda) sont des tables standard enregistrées par le noyau : les ID et types de leurs champs et leurs règles métier sont fixes et vérifiés par le noyau à chaque commit, et les contrôles standard de tâches et de calendrier comme les Agents lisent et écrivent ce même type de table.

Une table a deux autres déclarations qui lui sont propres. Ce sont des données : chaque vue, chaque contrôle et chaque Agent voit la même chose.

- Tables arborescentes. Une table déclare un champ de référence vers ses propres enregistrements comme « parent » (`payload.tree`), et ses enregistrements ont alors des niveaux : des sous-tâches sous une tâche, des entrées sous une rubrique. Une vue de table les montre dans l’ordre de l’arbre et peut les replier ; ce qui est replié est propre à chaque personne. À la validation, le noyau refuse un cycle et un arbre de plus de 32 niveaux.
- Dates de référence et dates relatives. Une table peut déclarer une date de référence (`payload.base_date`, par exemple « départ »), et ses champs de date et d’heure peuvent alors contenir `D-3` (trois jours avant la date de référence) ou `D0T09:15` (09 h 15 le jour même). C’est toujours la valeur relative qui est stockée : changer la date de référence ne réécrit aucun enregistrement, et tant qu’elle n’est pas fixée, ou que le lecteur ne peut pas la lire, la valeur s’affiche `D-3` et aucune date n’est devinée. La date de référence peut être écrite sur la table ou renvoyer à une valeur située ailleurs dans l’espace de travail, afin que plusieurs tables partagent le même jour de départ.

Chaque entité a une représentation en texte brut : une table en CSV, le texte enrichi en Markdown. Un Agent qui lit un espace de travail peut lire une entité comme un fichier (`doc.read`, `buckyos aiws cat`), et peut aussi exécuter directement des requêtes SQL sur les tables (`doc.query`, `buckyos aiws sql`).

### Références

Les relations entre objets sont toutes des références explicites, enregistrées par le noyau : un bloc pointe vers les données qu’il affiche (`source_ref` ou les liaisons nommées `bindings`), une instance de contrôle pointe vers sa définition (`def_ref`), la définition d’un contrôle composite pointe vers les définitions dont elle dépend (référence forte `def_dep`), et une référence de ressource pointe vers un objet du stockage. Une entité référencée fortement ne peut pas être supprimée ; les données créées par un contrôle lui appartiennent (`owns`) et sont supprimées avec lui.

Les entrées d’un bloc de vœu, les préconditions d’un commit et les enregistrements de dépendance d’un résultat doivent tous préciser de quelle partie d’une entité ils dépendent. Le noyau définit pour cela un ensemble fixe de sélecteurs : l’entité entière, la définition d’un champ, toutes les valeurs d’un champ, un enregistrement, une cellule, etc., chacun avec son propre numéro de version. Quand seule une colonne sans rapport a changé, un résultat qui dépend d’une autre colonne n’est pas considéré comme périmé.

### Commits et collaboration

Un commit est un ensemble d’opérations qui prend effet de façon atomique. Le catalogue d’opérations `schemas/operations.json` en compte 40, par exemple `entity.create`, `tree.move`, `table.insert_records`, `table.set_values` et `richtext.apply_update`. Chaque opération a une catégorie de fusion : les opérations comme les ajouts et les créations fusionnent automatiquement quand elles sont concurrentes ; les opérations comme les écrasements et les changements de structure doivent porter la version qu’elles ont lue (`expect`), et si cette version a changé, elles entrent en conflit : la modification de quelqu’un d’autre n’est jamais écrasée en silence.

Côté serveur, chaque espace de travail n’a qu’un seul écrivain. Un commit est d’abord planifié et validé sur une couche superposée, puis écrit dans une seule transaction SQLite avec un enregistrement d’historique ; cet enregistrement d’historique sert aussi d’enregistrement d’idempotence et de flux de modifications. Soumettre de nouveau avec la même clé d’idempotence renvoie le résultat de la première soumission.

Le journal est « à application pure » : en plus des opérations normalisées, chaque commit enregistre les lignes qu’il a réellement écrites. Une réplique dans le navigateur (le même noyau compilé en WASM) applique directement ces lignes sans replanifier, ce qui permet de faire évoluer la logique de planification du serveur sans toucher aux répliques. `doc.get_changes` et `doc.wait_changes` fournissent le flux de modifications, à partir duquel l’interface se met à jour en temps réel.

L’annulation (`doc.undo`) compense à l’aide des opérations inverses que chaque commit conserve ; les versions (`doc.list_versions`, `doc.restore_version`) et les points de contrôle (`doc.checkpoint`) permettent de revenir à un état antérieur. Une importation ou une exécution de bloc de vœu, quelle que soit sa taille, est un seul commit ; un commit qui dépasse la limite d’une requête est téléversé par le client en plusieurs segments (`doc.stage`), puis soumis en une fois.

### Stockage et restauration

```text
<répertoire de données du service>/workspaces/<workspace_id>/doc.sqlite     document portable
<répertoire de données du service>/workspaces/<workspace_id>/local.sqlite   état local : autorisations accordées, accès de partage, verrous, exécutions des blocs de vœu, etc. ; jamais exporté
<répertoire de données du service>/trash/                                   espaces de travail supprimés, conservés 30 jours
```

Les objets tels que les ressources, les instantanés et les versions sont stockés dans le NamedStore de la Zone et conservés par des liaisons dans les buckets du propriétaire de l’espace de travail (`user/aiworkspace/<owner>/assets`, `objects`, `exports`) ; les objets sans liaison sont récupérés par le stockage (voir [Noyau : RDB, DFS et NamedStore](kernel-storage.md)).

Un espace de travail peut être exporté en entier (`doc.export`), importé (`ws.import`) et cloné (`ws.clone`). La version du format de document est `1.0` : à l’intérieur d’une même version majeure, seuls les ajouts que les implémentations plus anciennes peuvent ignorer sont permis ; les bases et les paquets d’un format plus ancien sont refusés (`UNSUPPORTED_VERSION`) et ne sont pas migrés automatiquement.

## Blocs, contrôles et bibliothèque standard

### Bloc

Chaque unité visible d’un canevas est un bloc (Block, appelé Cell dans le code). Un bloc enregistre : quel moteur de rendu utiliser (`view.type`), quelles données afficher (les liaisons), ses propres surcharges de configuration, sa position et son niveau. Il ne copie aucune donnée métier. Une même table peut être affichée par plusieurs blocs de différentes façons.

Un canevas a l’une de deux dispositions : le canevas libre (placement par coordonnées, avec rotation et connecteurs) et la page en flux (disposée de haut en bas comme un document).

### Contrôles et composition

Un bloc s’occupe de l’apparence d’un nœud ; un contrôle (Block-control) s’occupe de l’organisation, de la disposition et des opérations de conteneur d’un groupe de blocs. La frontière entre les deux est de savoir s’il faut agencer des blocs enfants. Un contrôle a deux sortes d’enfants : le contenu de l’utilisateur placé dans des emplacements (slots), qui est fait de vrais blocs persistants ; et les enfants projetés que le contrôle génère pour chaque élément de données (chaque enregistrement, chaque membre d’un répertoire), qui ne sont pas persistants. Par exemple, dans le mode tableau du contrôle de tâches, les cartes sont des projections d’enregistrements, et faire glisser une carte modifie le `status` de l’enregistrement ; dans un contrôle composite, les cartes sont de vrais blocs, et en faire glisser une modifie l’arbre des blocs.

Avant qu’un contrôle soit placé sur un canevas, il faut décider quelles données il lie. L’hôte traite cela avec deux événements : `on_bind` va du parent vers l’enfant, et chaque contrôle décide de ses propres liaisons ; `on_init_control` va de l’enfant vers le parent, et le contrôle parent vérifie que tous ses enfants sont prêts. Les règles par défaut sont les suivantes : une liaison déjà donnée est utilisée telle quelle ; sinon on utilise d’abord les données du contrôle parent ; sinon on cherche dans l’espace de travail des données acceptables. Si on n’en trouve aucune, seules les tables standard (tâches, agenda) sont créées automatiquement, et le placement échoue dans les autres cas ; s’il y en a exactement une, elle est liée directement ; s’il y en a plusieurs, une personne choisit. Les nouvelles données, le contrôle et les liaisons sont dans le même commit. Un Agent suit le même processus avec `buckyos aiws place` ; quand une personne doit choisir, il signale `NEEDS_UI` et indique quelle liaison manque.

### Bibliothèque standard

Les blocs et les contrôles intégrés sont des implémentations standard du contrat de l’hôte. Être livrés avec le système ne leur donne aucune autorisation supplémentaire, et ils servent aussi de référence aux développeurs d’extensions :

| Catégorie | Contenu |
| --- | --- |
| Affichage de base | étiquette `label` (affiche une constante ou une valeur liée, avec des formats comme date, nombre et compte à rebours), média, pense-bête |
| Graphismes | forme, cadre (Frame, une zone), connecteur, trait de stylo |
| Édition complexe | table, texte enrichi, enregistrement |
| Contrôles | carte mentale `mindmap`, contrôle composite `composite`, tâches `todo`, calendrier `calendar`, cadre PDF (en-tête et pied de page pour l’impression) |
| Hôtes d’extensions | `declarative` (rendu déclaratif), `html` (rendu HTML) |
| IA | bloc de vœu |

Les tâches et le calendrier ont des contrats publics versionnés (`aiws/contracts/todo.json`, `calendar.json`), qui déclarent les propriétés, les liaisons, les gestes et les explications pour les Agents sous la même forme que le `component.json` d’un contrôle d’extension. `control.describe` renvoie ce contrat, grâce auquel un Agent sait comment utiliser le contrôle.

Une tâche peut avoir des sous-tâches (la table des tâches est une table arborescente), des personnes à qui elle est attribuée (un champ de personne, plusieurs personnes) et une apparence propre à chaque statut (icône, couleur, titre barré ou non) ; « sans objet » (`skipped`) compte comme clos mais pas comme terminé. L’échéance d’une tâche et le début et la fin d’un événement peuvent être relatifs à la date de référence ; le calendrier range ce qui n’a pas encore de date de référence sous « <nom de la date de référence> non fixée », où elle peut être fixée sur place.

### Contrôles d’extension

Les développeurs peuvent écrire leurs propres contrôles. Un répertoire source correspond à un contrôle, d’une de trois sortes : déclaratif (`declarative` : un fichier JSON interprété par l’hôte, aucun code ne s’exécute), HTML (`html` : du HTML, du CSS et du JavaScript qui s’exécutent dans le navigateur de la personne qui regarde et lisent et écrivent les données via l’objet hôte `window.aiws`) et composite (`composite` : ne décrit que la disposition et les emplacements ; les enfants sont de vrais blocs). `component.json` déclare l’identité du contrôle (DID de l’auteur plus un nom), ses propriétés, ses liaisons nommées, ses événements, ses actions et ses dépendances ; `AGENT.md` s’adresse aux Agents.

`buckyos aiws build` compile un répertoire source en une définition de contrôle dans l’espace de travail, enregistrée dans le document avec un instantané du code source. Une compilation réussie est un commit, et toutes les instances des canevas qui y font référence s’affichent aussitôt avec la nouvelle implémentation ; une compilation qui échoue ne soumet rien et renvoie des diagnostics. Les gestionnaires d’événements des contrôles (écrire des données, exécuter un bloc de vœu, etc.) ne s’exécutent qu’en mode exécution du canevas, et l’exécutant est la personne qui a cliqué.

Pour le format du répertoire, l’API hôte et toutes les étapes de la compilation à la publication, voir [Extensions AiWorkspace](../../sdk/fr/app-aiws-extension.md) ; les exemples se trouvent dans `src/frame/aiworkspace/examples/`.

## Blocs de vœu : écrire une demande, un Agent l’exécute

Un bloc de vœu est une case de l’espace de travail : l’utilisateur y écrit une demande, par exemple « totaliser les ventes par mois et écrire un court commentaire », et un Agent la transforme en une tâche qu’on peut exécuter encore et encore, dont les résultats sont réécrits dans l’espace de travail. Ce qui le distingue de « demander une fois à l’IA dans une fenêtre de discussion », c’est que les entrées, les productions et le programme de la tâche sont tous conservés dans le document : quand les données changent, on clique de nouveau sur exécuter, sans redécrire le besoin ni faire refaire tout le travail au modèle à chaque fois.

### Trois étapes

| Étape | Ce qu’elle fait | Production |
| --- | --- | --- |
| Analyse `analyze` | Le modèle lit l’espace de travail (outils en lecture seule : plan, recherche, lecture, requête SQL) et détermine la demande, les entrées, les sorties et les vérifications de recette | Le contrat de tâche : entrées nommées, convention de sortie, vérifications et leurs niveaux |
| Codage `code` | Écrit le programme (la macro) d’après le contrat et l’exécute à l’essai jusqu’à ce que les vérifications passent | La macro : code source et manifeste déclaré |
| Exécution `run` | Exécute la macro enregistrée sur les données actuelles, sans boucle de modèle | Résultats : tables, texte, enregistrements, images, HTML, instances de contrôles |

À la fin de chaque étape, le service écrit directement le résultat ; il n’y a pas d’étape « prévisualiser puis confirmer ». Si le résultat ne convient pas, on revient à l’étape précédente pour la refaire, ou on revient en arrière d’après l’enregistrement d’exécution (`proc.rollback`). Si l’analyse ne trouve pas les entrées dont elle a besoin, l’exécution échoue et son enregistrement liste ce qui manque ; l’utilisateur lie les entrées dans les propriétés du bloc de vœu et relance l’analyse.

Les champs d’entrée de la macro sont fixés par leur ID au moment du codage : renommer une table ou un champ n’affecte donc pas les exécutions ; si un champ lu par la macro est supprimé ou change de type, le bloc de vœu revient à « Codage requis ». L’état principal est le premier qui s’applique, dans cet ordre : « Analyse requise », « Codage requis », « En attente de données », « Vous ne pouvez pas lire ses entrées », « Exécution impossible », « En cours », « Résultats périmés », « À jour ». Pour un bloc de vœu qui n’a jamais été exécuté, « Résultats périmés » s’affiche comme « Pas encore de résultats ».

### Les limites de la macro

Une macro est un module JavaScript (`program/main.js`) qui ne peut utiliser que l’objet `aiws` fourni par l’hôte (API dans `src/frame/aiworkspace/aiws/README.md`) :

- Elle déclare d’abord avec `aiws.declare` les entrées et les champs qu’elle lit, les capacités d’IA qu’elle utilise et leurs plafonds, et les chemins de la Zone auxquels elle accède. Ce qui n’est pas déclaré ne peut pas être lu.
- Les calculs sur des ensembles passent par `aiws.sql` : une requête SQLite en lecture seule sur les tables d’entrée déclarées, sur l’instantané de cette exécution.
- Les appels à l’IA passent par `aiws.ai.complete`, `aiws.llm.map`, `aiws.ai.image` et `aiws.ai.video`. Les réponses sont mises en cache selon leur contenu : la même requête ne coûte plus rien lors de l’exécution suivante.
- Elle ne peut lire que les ressources de sa propre Zone (`aiws.zone.fetch`, qui n’autorise que GET, HEAD et les préfixes de chemin déclarés) ; elle ne peut pas accéder au réseau hors de la Zone, ni lire l’horloge (la date vient de `aiws.request`).
- Elle n’écrit pas directement dans l’espace de travail. Elle remet les résultats à l’hôte (`aiws.result.table`, `text`, `record`, `file`, `html`, `control`, etc.) ; à la fin de l’étape, le service planifie les résultats en un commit, l’écrit et enregistre les dépendances.

### Qui exécute

Le service n’appelle pas de modèle et n’exécute pas de programme. Chaque étape est accomplie par un exécutant :

- Exécution locale (par défaut) : le navigateur de l’initiateur. La macro s’exécute dans un Worker à l’intérieur d’une iframe sandbox cachée, sans droits de même origine, avec une CSP qui interdit le réseau ; elle ne peut appeler `sql`, l’IA et les lectures dans la Zone que par un pont de messages restreint.
- Exécution hébergée : l’Agent de l’initiateur. L’Agent réclame l’exécution avec `buckyos aiws run-claim`, obtient le répertoire de l’étape avec `run-files`, exécute la macro dans un sous-processus Deno restreint avec `run-program` (lecture seule du répertoire de l’étape, écriture uniquement dans `output/`, réseau uniquement vers l’hôte de la Zone), puis rend le résultat avec `run-report`.

Avec l’un comme avec l’autre exécutant, les appels à l’IA sont facturés au compte AICC de l’initiateur. L’identité avec laquelle une exécution lit et écrit l’espace de travail est l’« identité de la macro » : par défaut, c’est la personne qui a déclenché l’exécution, et un bloc de vœu peut aussi être lié à un groupe logique, dont l’intersection fixe un plafond à la macro (`acl.bind_macro`). La portée d’écriture ne dépasse jamais l’intersection de l’identité de la macro et de la déclaration des sorties.

Quand plusieurs personnes actualisent le même bloc de vœu en même temps, le commit qui applique les résultats porte des préconditions (les entrées que des personnes peuvent modifier, et le `last_run` du bloc de vœu lui-même) ; un seul résultat est accepté, et les autres obtiennent un conflit. Une source de données actualisée pendant l’exécution ne compte pas comme un conflit : les résultats sont écrits normalement, enregistrent la version qu’ils ont lue, et s’affichent aussitôt comme périmés.

### Fraîcheur

Chaque résultat écrit par un bloc de vœu porte un enregistrement de dépendance : quel bloc de vœu, quelle exécution, et quelle version de quelles entrées il a lue. `doc.freshness` compare ces versions aux données actuelles et renvoie `current`, `stale`, `upstream_stale`, `unavailable` ou `unknown`. Un résultat que l’utilisateur a modifié à la main est écrasé par l’exécution suivante ; l’enregistrement d’exécution le signale, et on peut le retrouver en revenant en arrière. L’utilisateur peut aussi choisir de conserver la modification manuelle et de la réenregistrer sur les dépendances de cette exécution.

### Sources de données

Les blocs de vœu ne consomment que des données de l’espace de travail. Les données externes deviennent d’abord une source de données dans l’espace de travail : une entité de données munie d’une `source`, qui indique d’où viennent les données. La source peut être une URL (le service fait un GET sans identifiants), un autre espace de travail du même service, un fichier du dossier personnel du propriétaire, ou les contacts du propriétaire (`source.bind_contacts`). Seul le propriétaire de l’espace de travail peut définir, modifier ou retirer `source`. Une source de données est en lecture seule pour les personnes et les blocs, et seule une actualisation l’écrit : `proc.start` exécute le programme `source.refresh@1`, et le service récupère les données, les compare et soumet un commit. On peut définir un intervalle d’actualisation (pas moins de 15 minutes) ; les actualisations programmées se font avec l’identité du propriétaire. Les données externes qui demandent une connexion, une pagination ou l’analyse de pages web sont écrites périodiquement par une tâche de synchronisation d’un Agent dans un fichier du dossier personnel du propriétaire (`/home/<propriétaire>/agents/<agent_id>/sync/<task_id>/out.json`), et la source de données pointe vers ce fichier.

> **Prévu (partiellement implémenté) :** Les sources de données que l’Agent du propriétaire actualise avec des identifiants (`auth_mode: hosted`) peuvent pour l’instant seulement être enregistrées : les actualisations programmées les ignorent, et une actualisation manuelle récupère toujours les données sans identifiants. Les paquets d’extension AIWS ne peuvent pas encore fournir d’adaptateurs de sources de données.

## Paquets d’extension et modèles

### Bibliothèque de contrôles et paquets d’extension

Chaque utilisateur a sa propre bibliothèque de contrôles (un Agent utilise celle de son propriétaire), depuis laquelle les espaces de travail ajoutent des contrôles. Les contrôles sont distribués sous forme de paquets PIKG (type d’application `aiws`, voir [Couche applicative : catégories d’applications](app-layer.md)) ; un paquet va dans la bibliothèque de contrôles, ne s’exécute pas comme une application et ne crée pas de service. Il y a deux façons d’entrer dans la bibliothèque :

- Installer un fichier de paquet : c’est le rôle d’un administrateur de la Zone, soit par le processus d’installation du panneau de configuration, soit avec sa propre session de ligne de commande `buckyos` ; l’Agent en lecture-écriture de l’administrateur peut installer les paquets dont le niveau de risque n’est pas élevé.
- Enregistrer ses propres contrôles : tout utilisateur peut enregistrer directement dans sa propre bibliothèque les contrôles et les modèles compilés dans ses propres espaces de travail (`from` de `ext.install`), sans fichier de paquet.

Lors de l’ajout (`ext.import`), les dépendances viennent en premier, et le tout est écrit en un seul commit. Quand la bibliothèque reçoit une nouvelle version, la définition dans un espace de travail ne change pas d’elle-même ; il faut la mettre à niveau explicitement (`ext.upgrade`), avec des règles de migration si l’interface se restreint, et la configuration et le contenu des instances sont conservés. Un document emporte les définitions de contrôles qu’il utilise et les instantanés de leur code source ; ainsi, un espace de travail exporté ou cloné ne dépend pas de l’environnement de l’auteur d’origine, et les mises à niveau du système ou des extensions ne modifient pas en douce les contrôles déjà enregistrés.

### Modèles

Un modèle est un instantané : les canevas choisis, les données qu’ils référencent et les définitions de contrôles qu’ils utilisent, plus des paramètres et les tables à vider, distribué avec un paquet de contrôles. Un modèle permet de créer un nouvel espace de travail (`ext.create_from_template`) ou d’ajouter ses canevas dans un dossier d’un espace de travail existant (`ext.add_from_template`). Le paquet de modèles fourni avec le système, `paper.buckyos.bns.did`, propose des modèles de journal, qui créent un nouveau canevas à chaque numéro d’un sujet ; la compétence d’objectif (Goal skill) `topic_desk` de Jarvis, le modèle d’Agent intégré, les utilise pour publier ses numéros.

### Importation

Desktop sait importer du draw.io, du PDF, de l’Office (docx, pptx), des tables (CSV, xlsx, SQLite, tables collées) ainsi que des plans OPML et Markdown. Les modules d’importation de tables et d’Office sont partagés avec les commandes d’Agent `import_table` et `import_office` (`src/tools/buckyos-agent/`).

> **Prévu :** L’installation d’extensions d’importation par PIKG, un pipeline d’importation unifié « détection, candidats, assistant, rapport de pertes », le collage d’objets d’un espace de travail à un autre (aujourd’hui, un bloc copié ne peut être collé que dans le même espace de travail, et le presse-papiers du système ne transporte que du texte et des références de fichiers), ainsi que l’enregistrement et le regroupement des instances de modèles ne sont pas encore implémentés.

## Autorisations et ressources

### Autorisations

Les autorisations se règlent par chemin. Chaque entrée autorise (allow) ou refuse (deny) un ensemble de capacités sur tout l’espace de travail (chemin `/`) ou sur un sous-arbre :

| Capacité | Signification |
| --- | --- |
| `read` | Lire |
| `append` | Ajouter, par exemple ajouter des enregistrements à une table |
| `update` | Modifier |
| `delete` | Supprimer |
| `structure` | Modifier la structure, par exemple ajouter des champs ou modifier la barre d’outils d’un canevas |
| `comment` | Annoter |
| `export` | Exporter |
| `manage` | Gérer, par exemple modifier les autorisations ou approuver du code HTML |
| `run` | Seulement exécuter la tâche prédéfinie d’un bloc de vœu, sans pouvoir la modifier |

Une capacité est décidée par le niveau le plus proche de l’entité qui la mentionne (l’entité, chacun de ses ancêtres, l’espace de travail) ; à l’intérieur d’un même niveau, le bénéficiaire le plus spécifique l’emporte (bénéficiaires individuels, puis groupes logiques et `@creator`, puis `@guest` et `@all`) ; à rang égal, le refus l’emporte ; si aucun niveau ne la mentionne, elle est refusée.

Le bénéficiaire d’une entrée peut être un bénéficiaire individuel (DID d’un utilisateur, d’un Agent, etc., un invité, un lien de partage), un groupe logique défini dans l’espace de travail, ou l’un des groupes fixes `@all` (quiconque peut entrer dans l’espace de travail), `@guest` (invités anonymes) et `@creator` (le créateur de l’entité). Les membres d’un groupe logique peuvent être des bénéficiaires individuels, des groupes d’utilisateurs BuckyOS, les contacts portant une étiquette donnée, ou n’importe quel compte non restreint. Le propriétaire `@owner` n’a pas besoin d’entrée et a toujours toutes les capacités ; `@all` et `@guest` ne peuvent pas recevoir `manage` ni `run`, et `@creator` ne peut pas recevoir `manage`. Un Agent sans configuration propre dans un espace de travail est traité comme son propriétaire. Il n’y a pas d’autorisation par champ ni par enregistrement ; l’exception est qu’une table peut déclarer un champ comme « auteur » (submitter) : les personnes qui n’ont que le droit d’ajout ne peuvent alors modifier et supprimer que les enregistrements qu’elles ont elles-mêmes soumis, ce qui convient aux inscriptions, aux votes et aux cas semblables.

Les autorisations se gèrent par l’interface `acl.*` et par `buckyos aiws acl` et `acl-edit` ; on peut demander pourquoi quelqu’un a ou n’a pas une capacité (`acl explain`), et chaque modification est consignée. Les liens de partage sont des accès de partage (`ws.create_entry`, `ws.join_entry`) et ne peuvent accorder que la lecture, l’annotation ou la modification. Le service authentifie lui-même chaque requête avec le jeton de session émis par verify-hub (voir [Autorisations et confidentialité](permission-and-privacy.md)).

Les contrôles HTML et les pages HTML générées par les blocs de vœu s’exécutent dans la page de l’espace de travail, avec la même origine. L’iframe n’isole que les styles et les plantages ; ce n’est pas une frontière de sécurité : par convention, le code lit et écrit via l’hôte, mais ce qu’il peut réellement faire va au-delà de ses liaisons. C’est pourquoi écrire du code HTML exige `manage`, et la définition est marquée comme approuvée au moment de l’écriture ; le navigateur de la personne qui regarde n’exécute automatiquement que du code approuvé, et le code non approuvé ne s’exécute que si cette personne l’ouvre elle-même. Lors d’un ajout depuis un modèle, le contrôle est approuvé directement si le niveau de risque du paquet est faible ou si la personne qui l’ajoute gère la définition ; sinon, il faut attendre qu’une personne disposant de `manage` confirme « Approuver ce contrôle ».

### Ressources

- Stockage : chaque objet que détient un espace de travail est une liaison dans le bucket du propriétaire. Un téléversement est conservé provisoirement 24 heures, puis gardé aussi longtemps qu’il est référencé, et après suppression il est conservé comme historique pendant `history_retention_days` (30 jours par défaut). Le registre d’utilisation (`usage` dans `ws.get_info`) est mis à jour à chaque commit ; quand un quota est défini (`quota_bytes`), les commits, téléversements et exportations qui le dépassent sont refusés (`QUOTA_EXCEEDED`), avec l’indication de la quantité récupérable.
- Trafic : les octets récupérés par les actualisations des sources de données sont décomptés du quota de trafic (`traffic_quota_bytes`).
- IA : les coûts d’IA d’un bloc de vœu sont à la charge du compte AICC de l’initiateur ; les nombres d’appels, de tokens et d’éléments déclarés par la macro sont des plafonds par exécution.

## Présentation et impression

Les canevas libres peuvent être présentés : un parcours de présentation (`buckyos.show-path`) passe dans l’ordre par des cadres (Frame) et des Viewports (`buckyos.viewport`), et une session de présentation (`show.*`) permet au public de suivre la personne qui présente. La présentation ne réécrit pas les données du document. Une session de type cours public (`session.*`) copie en plus un espace de travail d’exécution dédié, avec un lien d’invitation et la voix (port UDP 4122, voir [Chemins et ports](../../sdk/fr/enterprise/paths-and-ports.md)).

Imprimer, c’est exporter un PDF imprimable : le service génère un paquet d’impression (`print.package`) et le confie à la tâche `media.page` du service Workflow, qui produit le PDF avec le Chromium sans interface du paquet d’outils d’extension ext-core. Les canevas libres sont paginés selon le parcours de présentation, les pages en flux sont paginées automatiquement, et le contrôle cadre PDF fournit l’en-tête, le pied de page et les numéros de page. Les polices viennent du paquet d’outils d’extension `ext-fonts` ; l’administrateur choisit les familles de polices à télécharger.

## Interfaces

### Service

AiWorkspace est le service système `aiworkspace`. Il écoute sur `127.0.0.1:4120` et est accessible par le chemin de passerelle `/kapi/aiworkspace` ; le protocole est kRPC (voir [Flux du noyau : kRPC de bout en bout](flow-krpc.md)). Chaque espace de travail a aussi sa propre adresse, `aiws-<workspace_id>.<nom d’hôte de la Zone>` : elle ouvre la page de cet espace de travail, et le contenu publié (`ws.publish`) est aussi accessible à cette adresse. Les méthodes sont regroupées par préfixe :

| Préfixe | Usage |
| --- | --- |
| `ws.*` | Espaces de travail : création, recherche ou création par nom (`ws.ensure`), liste, importation, clonage, suppression, accès de partage, publication, état de travail personnel |
| `doc.*` | Lecture et écriture des documents : `doc.commit`, `doc.read`, `doc.list`, `doc.find`, `doc.query`, `doc.outline`, flux de modifications, annulation, versions, fraîcheur, exportation |
| `acl.*` | Entrées d’autorisation, groupes logiques, requêtes et explications, journal des opérations |
| `control.*` | Catalogue et contrats des contrôles ; importation et exportation pour des contrôles comme la carte mentale |
| `ext.*` | Contrôles d’extension : compilation, exportation, empaquetage, installation, ajout, mise à niveau, modèles |
| `proc.*` | Exécutions : démarrage, réclamation, battement de cœur, outils d’étape, rendu, annulation et retour en arrière des exécutions de blocs de vœu et des actualisations de sources de données |
| `asset.*` | Importation de ressources, autorisation d’aperçu, adresses de flux multimédia |
| `show.*`, `session.*`, `print.*` | Présentation, sessions de cours public, paquets d’impression |
| `presence.*` | Qui consulte cet espace de travail (en mémoire uniquement) |
| `user.*` | Préférences personnelles communes à tous les espaces de travail |
| `source.bind_contacts` | Lie les contacts du propriétaire comme source de données |

Les JSON Schemas du catalogue des opérations de commit, des références, des manifestes de composants, des modèles, etc. se trouvent dans `src/frame/aiworkspace/schemas/`.

### Ligne de commande

`buckyos aiws` est le principal point d’entrée des Agents et des scripts : parcours et lecture par chemin (`ls`, `find`, `grep`, `cat`, `read`, `stat`), requêtes SQL (`sql`), écriture de tables et de texte enrichi (`table`, `text`), création de canevas et de blocs (`new`, `add`, `place`), autorisations (`acl`, `acl-edit`), contrôles et modèles (`build`, `pull`, `ext-export`, `library`, `ext-import`, `ext-upgrade`, `template`), et accomplissement des exécutions de blocs de vœu en tant qu’exécutant (`run-claim`, `run-files`, `run-program`, `run-report`, etc.). `buckyos command describe aiws <commande>` donne une description des arguments lisible par machine.

### Navigateur

L’application AiWorkspace de Desktop appelle le service via le WebSDK et tient une réplique dans le navigateur : le même noyau de données compilé en WASM applique les lignes de modification envoyées par le serveur, et les modifications locales pas encore confirmées s’affichent d’abord sur la réplique.

## Ce qui n’est pas encore implémenté (prévu)

En plus des éléments prévus signalés dans les sections ci-dessus, les conceptions suivantes ont une orientation arrêtée mais ne sont pas encore implémentées :

- En dehors des blocs de vœu, il n’y a pas de macros autonomes (des scripts avec un point d’entrée et des paramètres qui agissent sur un espace de travail ou un canevas) ; les gestionnaires d’événements des contrôles, les actions déclarées par les extensions et les macros ne sont pas encore unifiés en un seul catalogue d’actions avec paramètres et résultats.
- Les blocs de vœu ne s’exécutent que lorsqu’on les déclenche explicitement ; il n’y a pas de recalcul automatique déclenché par les changements de données.
- Les formules sont évaluées pour l’affichage par l’interface, pas par le serveur : l’éditeur ne permet pas encore de saisir directement une formule, et on ne vérifie pas si les résultats matérialisés sont périmés.
- Un mode de travail facultatif « état de flow » et une zone de suggestions.
- La publication immuable, et l’enregistrement du contenu d’un espace de travail dans la bibliothèque de contenus de l’utilisateur.

## Implémentation

- `src/frame/aiworkspace/core/` : le noyau de données : modèle d’objets, planification et validation des opérations (`plan.rs`), autorisations (`access.rs`), tables standard (`standard.rs`), marques d’approbation des définitions (`types.rs`), fraîcheur, contrat des blocs de vœu
- `src/frame/aiworkspace/store/` : stockage SQLite, conservation des objets, entrées d’autorisation (`acl.rs`), bibliothèque de contrôles et empaquetage (`ext.rs`), modèles (`template.rs`), paquets d’impression (`print.rs`), exécutions des blocs de vœu (`wish/`)
- `src/frame/aiworkspace/server/` : processus du service, répartition kRPC, authentification, sources de données (`source.rs`, `contacts.rs`), orchestration des blocs de vœu (`wish/`), installation des contrôles (`ext.rs`), présentation (`show.rs`), sessions de cours public (`session.rs`), présence (`presence.rs`), impression (`print.rs`), pages des espaces de travail (`pages.rs`)
- `src/frame/aiworkspace/aiws/` : hôte des macros, guide d’écriture des macros, prompts d’analyse et de codage, contrats des contrôles standard
- `src/frame/aiworkspace/wasm/` : le noyau utilisé par la réplique du navigateur
- `src/frame/aiworkspace/controls/` : logique de disposition et de projection des contrôles
- `src/frame/aiworkspace/import-*/`, `src/frame/aiworkspace/print/` : modules d’importation et impression
- `src/frame/aiworkspace/schemas/` : schémas du protocole et catalogue des opérations
- `src/frame/aiworkspace/examples/` : exemples de paquets de contrôles
- `src/frame/desktop/src/app/aiworkspace/` : l’application AiWorkspace de Desktop ; `executor/` est l’exécutant des blocs de vœu dans le navigateur, et `ui/extensions/` est l’hôte des contrôles d’extension
- `src/kernel/buckyos-api/src/aiworkspace_client.rs` : nom du service, port, réglages par défaut et client
- `src/kernel/workflow/src/functions/media/` : `media.page`, utilisé pour l’impression
- `src/tools/buckyos-agent/commands/import_table.ts`, `import_office.ts` : commandes d’importation de l’Agent
- `../buckyos-websdk/cli/modules/aiws.ts`, `aiws_place.ts` : la commande `buckyos aiws` et le processus de placement
- `../buckyos-websdk/src/aiws_bind.ts` : règles de liaison par défaut

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Conception du noyau de BuckyOS AI Workspace](../../design/workspace/kernel/README.md) : index de la conception du noyau, domaines d’état, écarts avec l’implémentation
- [Modèle de données et références](../../design/workspace/kernel/02-数据模型与引用.md)
- [Commits, collaboration et restauration](../../design/workspace/kernel/03-提交协作与恢复.md)
- [Sources de données, publication et synchronisation](../../design/workspace/kernel/04-数据源发布与同步.md)
- [Blocs, contrôles composites et bibliothèque standard](../../design/workspace/kernel/05-Block控件与标准库.md)
- [Exécution des tâches et IA](../../design/workspace/kernel/08-任务执行与AI.md)
- [Paquets d’extension, importation et modèles](../../design/workspace/kernel/09-扩展包导入与模板.md)
- [Autorisations, ressources et conservation](../../design/workspace/kernel/11-权限资源与保留.md)
- [Gouvernance des interfaces et recette](../../design/workspace/kernel/12-接口治理与验收.md)
- [Conception centrale de l’implémentation de BuckyOS AI Workspace](<../../design/workspace/BuckyOS AI Workspace 实现的核心设计.md>)
- [Architecture en couches de BuckyOS AI Workspace](<../../design/workspace/BuckyOS AI Workspace 分层架构.md>)
