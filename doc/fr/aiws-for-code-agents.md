<!-- source: doc/zh_CN/aiws-for-code-agents.md blob: 99b6525ac94e38ee4ebf7a39527cdfc167558e9f -->
# AiWorkspace : une abstraction de plus haut niveau pour les agents de code

Ceci est un article d’opinion. Sa thèse : faire écrire de zéro une « application qui tourne » par un agent de code (un Agent qui sait écrire du code) est déjà facile ; ce qui est difficile, c’est le déploiement, les données, les autorisations, la collaboration et la maintenance à long terme. AiWorkspace transforme ces parties en capacités de la plateforme : l’agent de code travaille face à une abstraction de plus haut niveau et n’a plus à produire que des choses moins nombreuses et plus fiables. Il s’adresse aux développeurs qui créent des applications sur BuckyOS, ainsi qu’aux personnes qui conçoivent la façon de travailler des Agents. À la fin de la lecture, vous devriez savoir en quels livrables se décompose une petite application typique dans AiWorkspace, quel mécanisme de la plateforme garantit chacun d’eux, et à quels cas cette voie ne convient pas.

Pour les mécanismes d’AiWorkspace lui-même, voir [AiWorkspace](aiworkspace.md) ; cet article n’en cite que ce dont l’argumentation a besoin.

## Une application qui tourne n’est pas une application utilisable

Donnez à un agent de code la phrase « fais un tableau des tâches d’équipe qui totalise les heures de chacun et écrit un résumé chaque semaine », et quelques minutes plus tard il vous rend un front-end, un back-end et un schéma de base de données, qui tournent sans problème en local.

C’est seulement là que le vrai travail commence :

- Déploiement : il faut un serveur, un nom de domaine, des certificats, un superviseur de processus, des journaux.
- Données : il faut concevoir les tables, écrire des scripts de migration, faire des sauvegardes ; et quand un champ est renommé ou qu’une contrainte est ajoutée, que deviennent les données existantes ?
- Autorisations : il faut une connexion, et distinguer qui peut voir, qui peut modifier, et qui ne peut soumettre que sa propre ligne.
- Collaboration : quand deux personnes modifient en même temps le même enregistrement, la dernière écriture écrase-t-elle la première ?
- IA : le résumé hebdomadaire appelle un modèle ; où ranger la clé du modèle, sur quel compte imputer les coûts, comment réessayer en cas d’échec ?
- Maintenance : quelques mois plus tard, il faut changer la définition d’un indicateur, et l’Agent qui a écrit ce code a depuis longtemps oublié le contexte ; après une mise à jour des dépendances, l’ancien code tournera-t-il encore ?

Chaque point signifie en général que l’agent de code doit écrire une couche de code de plus, et chaque ligne qu’il écrit doit être maintenue par quelqu’un. Plus il y a de code, plus il y a d’endroits où se tromper, et plus l’Agent qui reprend le travail a de choses à lire.

## Un autre livrable

L’approche d’AiWorkspace est de changer ce que livre l’agent de code : non pas une application, mais quelques éléments dans un espace de travail.

| Couche d’une application classique | Qui s’en charge dans AiWorkspace | Ce que l’agent de code doit produire |
| --- | --- | --- |
| Serveur, nom de domaine, certificats, processus | La Zone de l’utilisateur et le service système `aiworkspace` | Rien |
| Base de données, transactions, migrations, sauvegardes | Les tables de l’espace de travail et les commits | Les définitions des champs de la table |
| Connexion, autorisations | Les entrées d’autorisation par chemin | Quelques règles d’autorisation (facultatif) |
| Modification à plusieurs, conflits | Les règles de fusion des commits, le CRDT du texte enrichi | Rien |
| Interface front-end | Les contrôles standard ; un contrôle d’extension quand ils ne suffisent pas | Un fichier de déclaration, ou un contrôle HTML qui ne parle qu’à l’hôte |
| Logique métier, résumés programmés | Les blocs de vœu | Un besoin, ou une macro de quelques dizaines de lignes |
| Appel des modèles | Le compte AICC de l’initiateur | Un `aiws.ai.complete` dans la macro |
| Distribution | Paquets PIKG, modèles | Une exportation |

Les sections suivantes expliquent point par point pourquoi ces livrables sont moins nombreux et plus fiables.

## Données : des définitions de champs au lieu de code de base de données

Dans un espace de travail, la table est la base de données. Un Agent crée une table en soumettant une opération `entity.create` (`doc.commit`) ; il peut aussi importer un tableau existant (la commande d’Agent `import_table`), ou placer un contrôle standard et le laisser créer la table. Ensuite, ajouter des champs, écrire des données et faire des requêtes se fait aussi en ligne de commande, par exemple :

```bash
buckyos aiws table field-add "/data/tasks" --name hours --type number --workspace $WS
buckyos aiws sql 'SELECT "owner", sum("hours") FROM "/data/tasks" GROUP BY 1' --workspace $WS
buckyos aiws table field-add "/data/tasks" --name parent --type object_ref --record-of . --workspace $WS   # une référence vers un enregistrement de la même table
buckyos aiws table tree "/data/tasks" --parent parent --workspace $WS                   # les tâches ont désormais des sous-tâches
buckyos aiws table base-date "/data/tasks" --date 2027-03-24 --name departure --workspace $WS  # les dates peuvent s’écrire D-3
```

Le type, le caractère obligatoire ou unique et la valeur par défaut d’un champ sont vérifiés par le noyau à chaque écriture, que celle-ci vienne de l’interface, d’un Agent, d’une importation ou d’un contrôle. Les champs de devise portent un code de devise, et les montants sont des décimaux exacts ; les tâches et le calendrier disposent des tables standard `buckyos.todo@1` et `buckyos.calendar@1` enregistrées par le noyau, dont le noyau vérifie les règles métier (par exemple, une heure de début qui n’est pas après l’heure de fin). L’Agent n’a pas besoin d’écrire de code de validation, et il ne peut pas non plus écrire de données qui contournent la validation.

Changer la structure ne demande aucun script de migration : `table.migrate_field` convertit les valeurs existantes selon des règles et signale celles qui n’ont pas pu être converties. Chaque écriture est un commit, avec une clé d’idempotence ; les modifications qui écrasent doivent porter la version qu’elles ont lue, et si quelqu’un a déjà modifié entre-temps, il y a conflit au lieu d’un écrasement silencieux. Si un Agent écrit une erreur, `doc.undo` permet de l’annuler.

Cela veut dire que, dans la couche des données, l’Agent ne produit plus que des définitions de champs, et que c’est la plateforme qui garantit que « les données sont cohérentes ».

## Interface : la plupart du temps, inutile de l’écrire

Dans de nombreux cas, les contrôles standard suffisent. Les tâches et le calendrier sont des contrôles officiels avec des contrats publics, et un Agent peut en placer un sur un canevas en une seule commande :

```bash
buckyos aiws place todo --workspace $WS --surface <canevas>
```

Au placement, les données sont choisies d’après les liaisons que déclare le contrôle (le contrôle de tâches n’a pas son propre `on_bind` et suit les règles par défaut) : si l’espace de travail n’a pas de table de tâches, une table est créée ; s’il y en a exactement une, elle est liée directement ; s’il y en a plusieurs, l’appelant doit en désigner une. La nouvelle table, le contrôle et les liaisons sont dans le même commit.

Quand il faut une interface personnalisée, le plus simple est un contrôle déclaratif, qui n’exécute aucun code. La carte de comptage de `src/frame/aiworkspace/examples/hello-controls/` n’a que deux fichiers : `component.json` déclare qu’elle accepte une table comme liaison `tasks` et qu’elle a deux propriétés, `label` et `accent` ; `declarative.json` tient en trois lignes :

```json
{ "kind": "metric", "label": "Tasks", "bind": "tasks.count" },
{ "kind": "value",  "label": "Hours", "bind": "tasks.sum:hours" },
{ "kind": "bar",    "label": "By status", "bind": "tasks.status" }
```

Quand un script est vraiment nécessaire, on écrit un contrôle HTML, mais le script ne parle qu’à l’objet hôte `aiws` :

```js
aiws.input('task').props().then(render)                              // lire l’enregistrement lié
aiws.watch('task', () => aiws.input('task').props().then(render))    // redessiner quand quelqu’un d’autre le modifie
done.onclick = () => aiws.record('task').set({ status: 'done' })     // les écritures passent par l’hôte
```

Les écritures passent par l’hôte : les autorisations, les verrous, l’annulation et la détection des conflits sont donc tous gérés par l’hôte, et s’exécutent avec l’identité de l’utilisateur courant ; le code du contrôle ne contient ni jeton ni adresse d’API.

La compilation est transactionnelle : un `buckyos aiws build <répertoire>` réussi est un commit, et toutes les instances des canevas utilisent aussitôt la nouvelle implémentation ; un échec ne soumet rien et renvoie des diagnostics avec fichier et numéro de ligne. Si la nouvelle interface casserait des instances existantes (par exemple si une liaison obligatoire est renommée), la compilation échoue et liste les instances concernées. L’Agent obtient une erreur claire, et non une panne découverte après la mise en ligne.

## Logique : le besoin devient une macro réexécutable

« Totaliser chaque semaine les heures par personne et écrire un résumé », c’est, dans une application classique, une tâche back-end, un minuteur et un bout de code qui appelle un modèle. Dans AiWorkspace, c’est un bloc de vœu :

1. Analyse : le modèle lit l’espace de travail et détermine les entrées (quels champs de la table des tâches), les sorties (une table de synthèse, un paragraphe de texte) et les vérifications de recette, ce qui forme le contrat de tâche.
2. Codage : il écrit la macro d’après le contrat et l’exécute à l’essai ; elle n’est enregistrée que si les vérifications passent.
3. Exécution : chaque exécution suivante ne fait qu’exécuter la macro enregistrée, sans boucle de modèle.

Une macro est un très petit module JavaScript, dont les limites sont imposées par l’hôte :

```js
export default async function main(aiws) {
  aiws.declare({ inputs: { tasks: ['owner', 'hours'] }, ai: { complete: { max_calls: 1, max_tokens: 1000 } } })
  const { rows } = await aiws.sql('SELECT "owner", sum("hours") AS "hours" FROM tasks GROUP BY 1 ORDER BY 2 DESC')
  aiws.result.table('by_owner', rows, { key: ['owner'], fields: { owner: 'text', hours: 'number' } })
  aiws.facts({ total: rows.reduce((s, r) => s + r.hours, 0) })
  const { text } = await aiws.ai.complete({ prompt: `Résume en deux phrases : ${JSON.stringify(rows)}. Ne cite que les chiffres donnés.` })
  aiws.result.text('summary', text)
}
```

Ces quelques dizaines de lignes sont fiables parce qu’elles peuvent faire très peu de choses :

- Elles ne peuvent lire que les entrées et les champs déclarés. Les champs sont fixés par leur ID au moment du codage : renommer une table ou un champ n’affecte donc pas les exécutions ; si un champ déclaré est supprimé ou change de type, le bloc de vœu affiche « Codage requis » au lieu de lire des valeurs vides et de calculer faux.
- Les calculs sur des ensembles sont confiés à `aiws.sql`, qui s’exécute sur l’instantané de cette exécution, avec des plafonds de temps et de nombre de lignes.
- Elles ne peuvent pas accéder au réseau hors de la Zone, ni lire l’horloge, ni écrire directement dans l’espace de travail. Les résultats sont remis à l’hôte ; à la fin de l’étape, le service les planifie en un commit, l’écrit et enregistre les versions des entrées sur lesquelles ils reposent.
- Les appels à l’IA ont des plafonds déclarés, et les réponses sont mises en cache selon leur contenu ; si un chiffre du texte ne figure ni dans `aiws.facts` ni dans une table de résultats, l’utilisateur en est averti.
- Le niveau des vérifications de recette (`aiws.check`) est fixé par l’étape d’analyse : si une vérification de niveau erreur échoue, cette exécution n’écrit rien.

Quand les données d’entrée changent, les résultats s’affichent comme périmés (`doc.freshness`), et il suffit à l’utilisateur de cliquer de nouveau sur exécuter. Les enregistrements d’exécution sont conservés dans le bloc de vœu, et on peut revenir en arrière si le résultat ne convient pas. Ce que l’Agent produit se réduit d’« un service » à « un programme vérifié aux limites claires ».

## Données externes : récupérer et utiliser séparément

Quand il faut des données externes, les récupérer et les utiliser deviennent deux choses distinctes. Une source de données d’un espace de travail est une table munie d’une `source` : elle est en lecture seule pour les personnes et les blocs, seule une actualisation l’écrit, et chaque actualisation est un commit. Quand un site externe demande une connexion, une pagination ou une analyse, un Agent écrit une tâche de synchronisation qui écrit les résultats au format `aiws.sync.v1` dans `/home/<owner>/agents/<agent_id>/sync/<task_id>/out.json`, et la source de données pointe vers ce fichier. Les enregistrements reçoivent un ID stable d’après leur clé primaire ; les champs qu’une actualisation supprime ou dont elle change le type sont signalés, et les blocs de vœu qui les lisent reviennent alors à « Codage requis ».

Ainsi, la fragilité de la collecte reste enfermée dans la tâche de synchronisation, et en cas d’échec l’espace de travail garde les dernières données valides ; la macro qui consomme les données reste déterministe et vérifiable hors ligne.

## Autorisations et collaboration : inutile de les écrire

Les autorisations sont une propriété de l’espace de travail, pas une partie du code de l’application. Les entrées accordent ou refusent par chemin des capacités comme `read`, `append`, `update`, `delete`, `structure` et `run` ; le bénéficiaire peut être un utilisateur ou un Agent, un groupe logique défini dans l’espace de travail (dont les membres peuvent être des groupes d’utilisateurs BuckyOS, les contacts portant une étiquette donnée, etc.), ou un groupe fixe comme `@guest` ou `@all`. Plusieurs besoins courants ont déjà un mécanisme tout prêt :

- Formulaires d’inscription, votes : déclarer un champ texte comme `submitter`, et le service y inscrit automatiquement l’auteur de la soumission ; les personnes qui n’ont que le droit d’ajout ne peuvent modifier et supprimer que leur propre ligne.
- Laisser les autres exécuter sans modifier : accorder la capacité `run`. L’identité avec laquelle une macro s’exécute ne dépasse jamais celle de la personne qui l’a déclenchée, et `acl.bind_macro` permet de lier un groupe comme plafond.
- Partage : une personne qui gère l’espace de travail crée un accès de partage pour un groupe logique (`ws.create_entry`, ou `ws.issue_share` pour inviter par le système), et l’autre partie rejoint par cet accès (`ws.join_entry`). Un accès peut donner la lecture, l’annotation ou la modification ; `manage` et `run` ne peuvent pas être partagés de cette façon.

La modification à plusieurs est gérée par les règles de fusion des commits : les opérations d’ajout fusionnent automatiquement, les opérations d’écrasement détectent les conflits par version, et le texte enrichi fusionne avec un CRDT. Quand plusieurs personnes actualisent le même bloc de vœu en même temps, un seul résultat est accepté. Rien de tout cela ne demande à l’Agent d’écrire une seule ligne de code.

## Déploiement : dans la Zone de l’utilisateur

Un espace de travail s’exécute dans la Zone de l’utilisateur ; il n’y a pas de côté serveur que l’Agent devrait déployer et surveiller. Les données restent dans le stockage de l’utilisateur, et les appels à l’IA sont imputés au compte AICC de l’utilisateur qui lance l’exécution (une exécution hébergée est faite par son propre Agent et lui est aussi imputée) : le développeur n’a ni à garder les clés de modèle des utilisateurs, ni à payer leur consommation.

La distribution se fait aussi au niveau du document : `buckyos aiws ext-export … --pikg` empaquette des contrôles en un paquet PIKG, et `buckyos aiws template export` empaquette des canevas, des structures de données et des contrôles en un modèle. D’autres l’installent dans leur propre bibliothèque de contrôles et obtiennent avec `template create` un espace de travail qui leur appartient. Un bloc de vœu copié s’exécute avec les modèles de la Zone de l’autre partie : la macro indique un usage (par exemple `llm.code`), que l’AICC de l’autre partie oriente vers un modèle réel. L’objectif de la reproduction est donc que le processus s’exécute et que la structure de la sortie respecte la convention, et non un résultat identique mot pour mot.

## Maintenance : des livrables petits, des mises à niveau explicites

Quelques mois plus tard, quand il faut changer la définition d’un indicateur, l’Agent qui reprend le travail a à lire : les définitions des champs de la table, le contrat de tâche du bloc de vœu et ses quelques dizaines de lignes de macro, le `component.json` et l’`AGENT.md` du contrôle. Tout cela se trouve dans l’espace de travail et peut être lu avec `buckyos aiws cat`, `read` et `stat`, sans dépendre de l’historique de session de l’auteur d’origine.

Les mises à niveau sont explicites :

- L’espace de travail conserve les définitions de contrôles qu’il utilise et les instantanés de leur code source : les mises à niveau du système ou de la bibliothèque de contrôles ne modifient pas en douce les documents existants.
- `buckyos aiws ext-upgrade` fait entrer dans l’espace de travail la nouvelle version de la bibliothèque, avec des règles de migration quand l’interface se restreint ; `--dry-run` liste d’abord ce qui va changer dans chaque instance.
- Quand plusieurs personnes modifient le même contrôle, `pull` récupère la base de référence, et `build`, s’il constate que cette base est dépassée, refuse avec `BUILD_BASE_STALE` et demande d’abord une fusion ; comme git, il n’écrase rien en silence.
- Quand une macro ne correspond plus à ses entrées, le bloc de vœu en indique lui-même la raison (`NEEDS_CODING` avec les champs concernés), et le recodage part de la macro existante.

## Coûts et limites

Cette abstraction a ses limites, qu’il faut connaître avant de la choisir :

- Elle convient au travail centré sur les données : formulaires, rapports, tableaux Kanban, agendas, organisation de documentation, chaînes de production de contenu. Les services publics à forte concurrence, les jeux en temps réel et les programmes qui ont besoin de protocoles réseau personnalisés n’ont pas leur place dans un espace de travail.
- Une macro ne peut pas accéder au réseau hors de la Zone, et une requête SQL est limitée à 2 secondes et 5000 lignes. Les données externes ne peuvent entrer que par les sources de données et les tâches de synchronisation.
- Les blocs de vœu ne s’exécutent pour l’instant que lorsqu’on les déclenche explicitement, sans recalcul automatique déclenché par les changements de données ; la synchronisation hébergée avec identifiants, ainsi que les adaptateurs de sources de données et les importateurs fournis par des paquets d’extension, sont encore prévus (voir « Ce qui n’est pas encore implémenté » dans [AiWorkspace](aiworkspace.md)).
- Plus la plateforme en prend en charge, moins l’Agent a de liberté : les données ne peuvent être écrites que par les opérations et la validation de l’espace de travail, et les interfaces doivent suivre le contrat de l’hôte. C’est un compromis voulu : les contraintes apportent la traçabilité et la possibilité d’annuler.
- Par convention, un contrôle HTML ne lit et n’écrit que via l’hôte, mais il s’exécute avec la même origine que la page de l’espace de travail, et l’iframe n’est pas une frontière de sécurité. C’est pourquoi le code HTML doit être écrit, ou approuvé, par une personne disposant de l’autorisation `manage` pour s’exécuter automatiquement quand d’autres l’ouvrent (voir [AiWorkspace](aiworkspace.md#autorisations)). Si un contrôle déclaratif suffit, n’écrivez pas de HTML.

Un espace de travail n’est pas la seule option. Quand il vous faut votre propre processus back-end ou que vous voulez porter un programme existant, BuckyOS prend aussi en charge d’autres types d’applications ; voir [Types d’applications : lequel développer](../../sdk/fr/app-types.md). Mais pour un besoin comme « un tableau des tâches d’équipe », faire produire à l’agent de code un espace de travail plutôt qu’une application, c’est lui laisser beaucoup moins à écrire, et ce qu’il écrit est plus facile à comprendre et à reprendre pour l’Agent suivant.

## Implémentation

- `src/frame/aiworkspace/examples/hello-controls/` : les exemples de contrôles déclaratif, HTML et composite cités dans cet article
- `src/frame/aiworkspace/aiws/` : l’hôte des macros et le guide d’écriture (`README.md`), les contrats des contrôles standard (`contracts/`)
- `src/frame/aiworkspace/core/` : le noyau : validation des tables et tables standard (`standard.rs`), migration des champs, autorisations (`access.rs`), fraîcheur
- `src/frame/aiworkspace/store/src/ext.rs` : compilation des contrôles, vérification de la base de référence, empaquetage, installation, mise à niveau
- `src/frame/aiworkspace/server/src/source.rs` : actualisation des sources de données et tâches de synchronisation
- `src/frame/aiworkspace/server/src/wish/`, `src/frame/aiworkspace/store/src/wish/` : orchestration et enregistrements d’exécution des blocs de vœu
- `src/frame/desktop/src/app/aiworkspace/` : l’exécutant dans le navigateur (`executor/`) et l’hôte des contrôles (`ui/extensions/`)
- `src/tools/buckyos-agent/commands/import_table.ts` : la commande d’Agent d’importation de tables
- `../buckyos-websdk/cli/modules/aiws.ts`, `aiws_place.ts` : la ligne de commande `buckyos aiws` et le processus de placement
- `../buckyos-websdk/src/aiws_bind.ts` : les règles de liaison par défaut au placement

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Architecture en couches de BuckyOS AI Workspace](<../../design/workspace/BuckyOS AI Workspace 分层架构.md>) : la répartition du travail entre les deux sortes d’IA (l’Agent qui construit l’espace de travail et le bloc de vœu), et ce qu’il faut conserver après un clonage
- [Blocs, contrôles composites et bibliothèque standard](../../design/workspace/kernel/05-Block控件与标准库.md)
- [Exécution des tâches et IA](../../design/workspace/kernel/08-任务执行与AI.md)
- [Paquets d’extension, importation et modèles](../../design/workspace/kernel/09-扩展包导入与模板.md)
