<!-- source: doc/zh_CN/kernel-scheduler.md blob: f076e7568e15815ffc6a1276ddc98b0294c812ad -->
# Noyau : ordonnanceur

L’ordonnanceur (scheduler) est le seul composant du noyau de BuckyOS qui prend des décisions : il lit l’état actuel de la Zone dans system-config, en déduit ce que chaque nœud doit exécuter, où joindre les services et qui a quelles autorisations, puis réécrit les résultats dans system-config. Cet article décrit quels objets l’ordonnanceur ordonnance, quelles sont ses entrées, selon quelles règles il calcule et où ses sorties sont écrites ; il s’adresse aux développeurs qui veulent comprendre ou modifier la logique d’ordonnancement. Pour savoir ce qui déclenche un tour d’ordonnancement, comment les résultats sont appliqués sur les nœuds et comment les échecs sont retentés, voir [Flux du noyau : ce qui fait tourner l’ordonnanceur](flow-scheduler-loop.md). La dernière section présente l’ordonnancement de Thunks prévu, et où en est son implémentation.

Avant de lire, mieux vaut connaître [system-config](kernel-system-config.md) : les entrées et les sorties de l’ordonnanceur sont toutes des clés de system-config.

## Rôle : un déducteur d’état déterministe

Dans BuckyOS, seul l’ordonnanceur prend des décisions. Les autres composants, y compris node-daemon sur chaque nœud et les différents services, se contentent d’appliquer les états cibles déjà écrits, d’y converger et de rendre compte.

L’ordonnanceur rend chaque décision atomique :

1. Il lit toutes les entrées en une fois ;
2. Il calcule en mémoire, sans lire aucun nouvel état pendant le calcul ;
3. Il regroupe toutes les décisions du tour en une seule transaction et la réécrit.

Hormis l’heure courante (qui sert à juger si les instances sont encore en vie), une décision ne dépend que des entrées du tour et de l’instantané du tour précédent ; on peut la voir comme une fonction pure. Cette conception a quelques avantages directs :

- Facile à reproduire. En cas de problème, les entrées et l’heure du tour suffisent pour le rejouer hors ligne, et les tests n’ont qu’à construire des structures de données en mémoire, sans simuler le réseau ni le stockage.
- Résistant aux plantages. Si l’ordonnanceur plante avant d’écrire, les décisions du tour n’ont pas pris effet, et le tour suivant recalcule depuis le début ; s’il plante après avoir écrit, les décisions ont pris effet en entier. Les services qui tournent réellement sont gérés par node-daemon ; un plantage de l’ordonnanceur ne fait que suspendre les nouvelles décisions et n’affecte pas ce qui tourne.
- Pas de stockage propre. Tout l’état de l’ordonnanceur (instantané compris) est dans system-config ; aucune procédure de récupération séparée n’est nécessaire.
- Avec un seul décideur, nul besoin de protocole de consensus entre décideurs. La cohérence côté exécution est assurée par « convergence idempotente plus recalcul au tour suivant ».

Ce dont l’ordonnanceur n’est pas chargé compte tout autant : la distribution et la mise en file des tâches, l’orchestration des workflows et la sémantique métier ne relèvent pas de lui. L’ordonnanceur répond seulement à « dans quel état les choses doivent être » et « où les placer ».

Le code source de l’ordonnanceur se trouve dans `src/kernel/scheduler/`. L’algorithme central, `NodeScheduler`, est dans `scheduler.rs` et ne fait aucune E/S ; les parties qui lisent et écrivent system-config et traduisent les actions en opérations clé-valeur sont dans `system_config_agent.rs`, `app.rs` et `service.rs`. Le processus tourne de l’une de deux façons :

- `scheduler --boot` : s’exécute une fois au premier démarrage de la Zone, écrit les données initiales et effectue le premier tour d’ordonnancement ;
- Mode résident : un tour toutes les 5 secondes, avec en parallèle un service kRPC `/kapi/scheduler` sur le port 3400. Ses méthodes couvrent la soumission, la consultation, l’annulation et la relance des plans d’installation (`submit_install_plan`, `get_install_plan_status`, `cancel_install_plan`, `retry_install_plan`), le recalcul des autorisations (`refresh_rbac`), la modification des raccourcis de la passerelle (`mutate_shortcut`), et `run_thunk`.

## Entrées

Au début de chaque tour, l’ordonnanceur appelle `dump_configs_for_scheduler` de system-config pour obtenir, en un seul appel, toutes les clés de six préfixes : `boot/`, `devices/`, `users/`, `services/`, `system/` et `nodes/`. Il fait ensuite deux choses.

D’abord, il valide les données liées aux applications : `system/app_registry` doit exister et être bien formé ; la spec de chaque application doit correspondre au numéro d’ordre et au nom d’hôte attribués dans le registre ; la clé de chaque entrée d’application dans une configuration de nœud doit être égale à son AppInstanceId. Si quoi que ce soit ne va pas, le tour est abandonné d’emblée : mieux vaut ne rien changer que décider sur des données erronées.

Ensuite, il construit les données d’ordonnancement à partir de ces clés :

| Données d’ordonnancement | Source |
| --- | --- |
| Nœuds | `devices/<node>/info` : type de nœud, région réseau, prise en charge des conteneurs, CPU, mémoire, GPU. Quand les données de ressources manquent, on suppose 2000 MHz et 2 Gio de mémoire |
| Utilisateurs | Les comptes à l’état Active dans `users/<user>/settings` |
| Specs de service | `services/<service>/spec` (services système) et `users/<user>/apps/<app>/spec` (applications). Les applications web statiques n’ont pas de processus et ne participent pas au placement |
| Instances d’application | Les entrées `apps` de `nodes/<node>/config` font foi ; les signalements d’instance ne servent qu’à mettre à jour leur heure de vie, et ne peuvent pas créer un placement à partir de rien |
| Instances de services système | Les entrées `kernel` de `nodes/<node>/config` font foi, quel que soit l’état du nœud ; les signalements d’instance `services/<service>/instances/<node>` n’apportent que l’heure de vie, l’état et les ports à l’entrée du même nœud, et un signalement sans entrée (le service a été retiré de ce nœud) ne compte pas |
| Instantané précédent | `system/scheduler/snapshot` |

## Objets ordonnancés

### Nœuds (NodeItem)

Les nœuds portent les ressources. Les types de nœud sont OOD, Server, Desktop, Mobile, Sensor et IoTController ; seuls les OOD et les Server reçoivent des instances de service. Chaque nœud porte d’office une étiquette `node:<node_id>`, qu’une spec peut utiliser pour épingler des instances sur un nœud donné.

Les états de nœud sont New, Prepare, Ready, Abnormal, Unavailable, Removing et Deleted. Seuls les nœuds Ready peuvent recevoir de nouvelles instances. L’état du nœud est lu dans le champ `state` de `devices/<node>/info`, et considéré comme Ready s’il est absent ; les informations d’appareil que signale actuellement node-daemon ne contiennent pas ce champ, si bien que l’état des nœuds ne participe pas encore réellement à l’ordonnancement : tous les nœuds sont traités comme Ready.

Les ressources d’un nœud proviennent des informations de l’appareil : la mémoire disponible est la mémoire totale moins l’utilisation signalée ; le CPU disponible est actuellement compté comme le total, sans retrancher l’utilisation réelle.

### Specs de service (ServiceSpec)

Les specs sont ce qui est ordonnancé ; une spec décrit l’état cible d’un service et ses besoins en ressources. L’identifiant d’une spec est le nom du service système, ou l’AppInstanceId d’une instance d’application (`<app_id>@<user_id>`). Principaux champs :

- `spec_type` : Kernel (services système), Service, App (applications). Actuellement, toutes les `services/<service>/spec` sont traitées comme Kernel, et le type Service n’est pas utilisé.
- `best_instance_count` : le nombre d’instances souhaité.
- `need_container` : s’il faut obligatoirement tourner dans un conteneur. Les applications ont besoin d’un conteneur par défaut ; les applications avec un paquet de script, les Agents qui tournent sur le runtime natif du propriétaire et les applications de modèle n’en ont pas besoin.
- Besoins en ressources : CPU, mémoire, mémoire GPU et puissance de calcul. Actuellement, chaque spec est comptée pour 50 MHz de CPU et 32 Mio de mémoire, avec un besoin GPU de 0.
- `node_affinity` : une étiquette que le nœud doit porter ; actuellement, seuls les Agents qui tournent sur le runtime natif du propriétaire l’utilisent, pour s’épingler sur le nœud désigné. `network_affinity` : la région réseau préférée ; actuellement, aucune spec ne la définit.
- `service_ports_config` : la correspondance entre noms de service et ports.

Les états de spec correspondent ainsi au `state` écrit dans system-config :

| État de la spec | `state` dans la configuration | Traitement par l’ordonnanceur |
| --- | --- | --- |
| New | `new` | Place les instances, puis passe l’état à Deployed |
| Deployed | `running` | Complète les instances quand il en manque |
| Disable | `stopped`, `stopping` | Applications : suspend les instances ; services système : il n’existe pas d’opération de désactivation, rien n’est fait |
| Deleted | `deleted` | Récupère toutes les instances |
| Abnormal | `restarting`, `updating` | Ni placement ni récupération |

Le code comporte aussi un état DeployFailed, que rien ne définit actuellement.

### Instances (ReplicaInstance)

Une instance est un exemplaire d’une spec sur un nœud, identifié de façon unique par (identité du service, nœud). Ses états sont Prepare, Running, Suspended et Deleted. Une instance porte un `last_update_time`, la plus récente preuve de vie acceptable, qui peut provenir d’un vrai signalement ou d’une valeur temporaire injectée par l’ordonnanceur au moment du placement (voir plus bas).

### Informations de service (ServiceInfo)

Les informations de service sont les informations d’accès calculées à partir des instances en vie : une instance unique quand une seule instance est en vie, sinon un ensemble pondéré d’instances (tous les poids valent actuellement 100). Écrites dans `services/<id>/info`, elles contiennent le DID, l’identifiant réseau et le port de chaque nœud, avec la méthode de sélection `random`. Les appelants comme les passerelles s’y fient pour trouver le service.

### OPTask

OPTask est la structure de données des tâches d’exploitation, rattachées aux nœuds ; un seul corps de tâche est défini, `NodeInitBaseService`. La logique qui examine les OPTask est vide et ne produit aucune action. OPTask doit être remplacé par Function Instance ; voir la dernière section.

## Un tour de calcul : `schedule()`

`NodeScheduler::schedule()` se déroule en quatre étapes.

### Étape 1 : examen des nœuds

Les nœuds New passent à Prepare, et les nœuds Removing à Deleted. Les petits systèmes de 7 nœuds au plus bénéficient d’une simplification : si cette étape a produit des actions, le reste du tour est sauté, pour que les changements de nœuds et les changements d’instances ne s’accumulent pas dans le même tour. Comme indiqué à la section précédente, tous les nœuds sont actuellement Ready ; cette étape ne produit donc généralement aucune action.

### Étape 2 : instanciation et désinstanciation des specs

Cette étape ne s’exécute que si les specs ont changé : par rapport à l’instantané précédent, le nombre de specs a changé, ou l’état d’une spec, son nombre d’instances, ses besoins en CPU et en mémoire, son affinité ou son besoin de conteneur ont changé. Elle s’exécute aussi quand une application est à l’état suspendu et a trop peu d’instances en cours d’exécution. Le démarrage, l’arrêt et les besoins en ressources d’une application de modèle changent à chaque chargement ; ils sont traités à part à chaque tour (voir « Applications de modèle » ci-dessous), et ici seule sa suppression compte comme un changement. Ni les specs ni les entrées de services système des configurations de nœud ne portent de version ; les mises à niveau des services système ne passent donc pas par cette étape.

Pour chaque spec :

- New ou Deployed : pour les applications, on reprend d’abord les instances suspendues (triées par identifiant de nœud, jusqu’à atteindre le nombre souhaité), si bien qu’une application redémarrée retourne sur son nœud d’origine et continue d’utiliser son volume de données d’origine. Ensuite, s’il y a moins d’instances que souhaité, les instances manquantes sont placées. Une spec New passe à Deployed après le placement, et est réécrite dans la configuration avec `running`.
- Disable : pour les applications, toutes les instances non encore suspendues sont marquées Suspended, et l’état cible dans la configuration de nœud passe à arrêté. Disable n’est actuellement pas traité pour les services système.
- Deleted : toutes les instances de la spec sont récupérées. L’entrée d’une application dans la configuration de nœud est conservée, avec un état cible arrêté, et en cas de désinstallation une demande de nettoyage y est jointe ; l’entrée d’un service système est supprimée de la configuration de nœud.

L’ordonnancement ne fait qu’augmenter, jamais diminuer : quand le nombre d’instances existantes n’est pas inférieur au nombre souhaité, rien n’est fait. Un service système déjà écrit dans une configuration de nœud mais pas encore signalé compte aussi comme instance existante : si les specs changent avant son premier signalement, aucune seconde copie n’est placée sur un autre nœud ; il n’est pas non plus déplacé quand son nœud n’est plus Ready (les données du service sont sur ce nœud). Pour le déplacer, un administrateur supprime cette entrée ; le service est alors placé à nouveau au premier tour où les specs changent. Pour le traitement des instances quand un nœud perd le contact, voir « Échecs et nouvelles tentatives » dans [Flux du noyau : ce qui fait tourner l’ordonnanceur](flow-scheduler-loop.md).

### Algorithme de placement

Le placement se fait en deux étapes : filtrage et notation.

Filtrage : un nœud doit remplir toutes les conditions suivantes :

1. Son état est Ready ;
2. Son type est OOD ou Server ;
3. Si la spec a besoin d’un conteneur, le nœud prend en charge les conteneurs ;
4. Son CPU, sa mémoire, sa mémoire GPU et sa puissance de calcul disponibles ne sont pas inférieurs aux besoins ;
5. Si la spec a une `node_affinity`, le nœud porte cette étiquette.

Notation, où le score le plus élevé l’emporte :

- Marge de ressources : la moyenne de la proportion de CPU restante et de la proportion de mémoire restante après placement, multipliée par 100 ;
- Équilibrage de charge : la proportion de CPU disponible multipliée par 50, ce qui favorise la répartition des instances. Comme le CPU disponible est compté comme le total, ce terme ne reflète actuellement que les instances déjà attribuées à ce nœud dans le même tour ;
- Affinité réseau : plus 30 quand la région réseau du nœud est égale à la `network_affinity` de la spec.

Les nœuds à égalité de score n’ont pas d’ordre fixe.

Le nombre de nœuds nécessaire est choisi par score décroissant. Quand plusieurs specs sont placées dans le même tour, l’ordonnanceur tient un « registre fantôme » : à chaque instance placée, il déduit les ressources disponibles du nœud concerné, pour que le même tour n’entasse pas plusieurs specs sur un même nœud au-delà de sa capacité.

Si une spec ne trouve aucun nœud éligible, `schedule()` renvoie une erreur et tout le tour est abandonné.

Les ports sont attribués selon les règles suivantes :

- Le service `www` d’une application : `10000 + app_index × 16`, où `app_index` est le numéro d’ordre que le registre a attribué à l’application ; si le résultat est 10080, on utilise 10081 ;
- Les autres services : le port indiqué dans la spec.

Pour les instances d’application, c’est le port attribué dans la configuration de nœud qui fait foi ; pour les services système, c’est le port du signalement d’instance, c’est-à-dire le port sur lequel le service écoute réellement après son démarrage.

Une instance nouvellement placée reçoit immédiatement l’heure courante comme heure de vie, ce qui permet de générer les informations de service dès ce tour. Cela rompt le cycle de dépendances entre services du noyau au démarrage : le service A doit trouver le service B en démarrant, mais les informations de service de B n’existent qu’une fois que B a signalé son instance. Cette valeur temporaire ne vaut que pour le tour du placement ; à partir du tour suivant, une instance n’est considérée en vie que grâce à de vrais signalements.

### Applications de modèle

Les applications de modèle (des grands modèles exécutés localement) ne passent pas par le placement général décrit ci-dessus ; elles sont traitées à part à chaque tour. D’après la capacité du pool de mémoire du runtime de modèles que signale chaque nœud (l’état et les paramètres sous `nodes/<node>/model_runtime/`), les modèles sont liés aux nœuds dans l’ordre des identifiants de spec. Le seul nœud candidat est celui où tourne le service système `local-models` (il ne transmet les requêtes qu’à la machine locale, et les poids ne se trouvent que sur ce nœud), à condition que l’administrateur n’y ait pas désactivé les modèles locaux et que l’appareil soit Ready ; un modèle qui n’y tient pas n’est pas lié. Une Zone n’a qu’un seul `local-models` ; les ordonnanceurs précédents ont pu en placer deux : on prend alors celui dont l’identifiant de nœud est le plus petit, avec un avertissement à chaque tour. Les instances de modèle sur d’autres nœuds sont arrêtées si elles tournent, et liées à nouveau au nœud candidat si elles sont suspendues ; les instances suspendues dont l’affectation ne tient plus sont réaffectées. Sur un même nœud, les modèles en attente de démarrage démarrent dans l’ordre de leurs demandes ; si le pool de mémoire ne peut pas accueillir un modèle, celui-ci attend, sans préempter les modèles qui tournent déjà ; un modèle en cours d’exécution est compté pour la plus grande des deux valeurs entre sa réservation à l’affectation et ses besoins actuels en ressources. Si une application de modèle ne peut pas être écrite dans un tour, seule cette application est sautée ; les autres actions du tour ne sont pas affectées.

### Étape 3 : optimisation des ressources

Pas encore implémentée.

### Étape 4 : calcul des informations de service

Pour chaque spec, on rassemble les instances à l’état Running qui ont une preuve de vie datant de moins de 90 secondes, et on en génère de nouvelles informations de service. Elles sont réécrites si elles diffèrent du tour précédent, avec au moins 30 secondes entre deux écritures pour une même spec (sauf la première), pour que les informations de service ne changent pas sans cesse quand les signalements d’instance fluctuent. La comparaison inclut l’heure du dernier signalement de chaque instance ; pour un service en cours d’exécution, les informations de service sont donc réécrites environ toutes les 30 secondes, le plus souvent avec un contenu inchangé.

La fenêtre de vie de 90 secondes n’est pas une garantie de disponibilité au niveau des requêtes. L’ordonnanceur ne s’intéresse qu’au moment où une instance est « jugée hors ligne pour la première fois », et tolère un écart entre la perte de contact réelle et la déclaration de mise hors ligne. La règle pour les appelants est donc : quand les informations de service disent que le service est disponible mais que l’accès échoue, réessayer ; quand elles disent qu’il est indisponible, renvoyer directement un échec.

## Sorties

### Les actions et leurs clés

`schedule()` renvoie un ensemble d’actions, que `system_config_agent.rs` traduit ensuite en opérations clé-valeur :

| Action | Écrit |
| --- | --- |
| `ChangeNodeStatus` | `state` de `nodes/<node>/config` |
| `ChangeServiceStatus` | `state` de `services/<service>/spec` ou de `users/<user>/apps/<app>/spec` |
| `InstanceReplica` | L’entrée `kernel/<service>` ou `apps/<app_instance_id>` de `nodes/<node>/config` |
| `UpdateInstance` | Applications : le `target_state` de l’entrée passe à arrêté ; services système : non implémenté |
| `RemoveInstance` | Applications : l’entrée est conservée, son état cible passe à arrêté et une demande de nettoyage y est jointe ; services système : l’entrée `kernel/<service>` est supprimée |
| `DropInstance` | Supprime une entrée d’application (utilisé quand une application de modèle change de nœud) |
| `UpdateServiceInfo` | `services/<id>/info` |

### Autres sorties de la même transaction

Outre les actions ci-dessus, le même tour produit aussi les éléments suivants, placés dans la même transaction que les actions :

- Rafraîchissement sur place des entrées d’application : quand le descripteur de déploiement de la spec d’une application (l’identifiant d’objet de l’AppDoc et `spec_generation`) change, la spec d’exécution et le descripteur de déploiement de l’entrée correspondante dans la configuration de nœud sont réécrits ; c’est par ce chemin que passent les mises à niveau des applications (pour la façon dont le nœud remplace l’application, voir [Flux du noyau : ce qui fait tourner l’ordonnanceur](flow-scheduler-loop.md)). Le mode d’exécution d’un Agent (conteneur ou natif) suit aussi ici les changements des paramètres du propriétaire.
- Politique d’autorisations : au premier tour, ou quand les utilisateurs, les nœuds ou les specs (sans compter le démarrage, l’arrêt et les besoins en ressources des applications de modèle) ont changé par rapport à l’instantané, `system/rbac/policy` est régénérée (voir [Autorisations et confidentialité](permission-and-privacy.md)). La comparaison des nœuds inclut l’utilisation mémoire signalée ; la politique est donc régénérée après chaque signalement des informations d’appareil (environ toutes les 30 secondes).
- Configuration des passerelles : `nodes/<node>/gateway_info` et `nodes/<node>/gateway_config` sont générées pour les nœuds concernés. Quand les informations des nœuds changent (là encore, utilisation mémoire comprise), tous les nœuds sont régénérés ; le sont aussi les nœuds où des instances ont été placées ou récupérées, les nœuds dont des entrées d’application ont été rafraîchies sur place, les nœuds qu’une application de modèle a quittés, et les nœuds dont la configuration d’hébergement de domaine a expiré. Les services du noyau sont routés par le chemin `/kapi/<service>`, les applications par sous-domaine (voir [Noyau : cyfs-gateway](kernel-gateway.md)).
- Le registre des gestionnaires de contenu `system/content_registry` : régénéré à partir des gestionnaires de contenu déclarés par les applications activées.
- L’autorisation de l’exécuteur de nœud : un instantané d’autorisation écrit dans la configuration de nœud, généré à partir de `nodes/<node>/settings` et des specs des Agents.
- Les outils d’extension : `system/ext_tools/desired/<id>` est développé selon la plateforme de chaque nœud et écrit dans `ext_tools` de la configuration de nœud.
- Le fournisseur géré d’AICC (le point d’entrée unique des appels d’IA de la Zone) : quand la Zone utilise un SN, le fournisseur d’IA fourni par le SN dans `services/aicc/settings` est maintenu cohérent avec la configuration de la Zone.

En mode d’amorçage (`--boot`), le registre de contenu, l’autorisation de l’exécuteur et les outils d’extension ne sont pas générés, et l’expiration de la configuration d’hébergement de domaine n’est pas vérifiée ; la politique d’autorisations, elle, est toujours générée.

### Instantané

Une fois la transaction validée avec succès, si l’état du tour (utilisateurs, nœuds, specs, instances, informations de service et leurs heures de rafraîchissement) diffère de l’instantané précédent, l’ordonnanceur l’écrit dans `system/scheduler/snapshot`. Cet état inclut les heures de signalement des instances ; une Zone en fonctionnement écrit donc l’instantané à presque chaque tour. L’instantané ne sert qu’à détecter les changements au tour suivant ; ce n’est pas une source de faits. L’instantané et la transaction sont écrits séparément : en cas de plantage entre les deux, le tour suivant détecte à tort « un changement » et réécrit une fois de plus les autorisations et la configuration des passerelles ; comme les écritures sont idempotentes, le résultat n’en est pas affecté.

## Ordonnancement de Thunks (prévu, partiellement implémenté)

> **Prévu (partiellement implémenté) :** Remplacer OPTask par Function Instance comme nouvelle primitive de l’ordonnanceur.
>
> Objectif : la primitive d’ordonnancement passe de l’impératif « exécuter tel script sur tel nœud » à un simple appel de fonction pure `exec(fun_id, params)`. Un tel appel s’appelle un Thunk, c’est-à-dire une fonction plus ses paramètres ; l’ordonnanceur décide seulement sur quel nœud il est évalué et ne comprend pas la sémantique métier. L’état mutable à effets de bord devient une entrée immuable grâce à un état de nœud versionné `node_state(id, version)` ; les résultats de calcul sont conservés sous forme d’objets nommés (des objets immuables identifiés par le hachage de leur contenu), de sorte que des Thunks identiques peuvent réutiliser leurs résultats d’une tâche à l’autre. L’orchestration des workflows reste dans le service workflow (espace utilisateur), la transmission persistante et la mise en file des tâches incombent à task-manager, et l’ordonnanceur garde son rôle de « seulement faire des affectations déterministes ».
>
> Ce qui est déjà implémenté :
>
> - Les structures de données : `FunctionObject` (type de fonction, référence au contenu, fonction pure ou non, types et schémas des paramètres et des résultats) et `ThunkObject` (`fun_id` plus les paramètres), tous deux des objets nommés, définis dans `src/kernel/buckyos-api/src/thunk_object.rs`. Les types de fonction sont ExecPkg, Script, OPTask, Operator et Native.
> - La méthode kRPC `run_thunk` de l’ordonnanceur implémente la moitié « choix du nœud » : elle vérifie que les paramètres sont prêts (la vérification d’existence des paramètres de type identifiant d’objet est pour l’instant une logique provisoire : toute valeur non vide est considérée comme existante), construit des nœuds Ready candidats à partir des mêmes données de system-config, les filtre et les note selon les ressources, l’affinité et le besoin de GPU, et choisit un nœud. La moitié « livraison » est un bouchon qui ne renvoie qu’un accusé indiquant qu’un répartiteur externe doit lier la tâche au nœud. Rien dans le dépôt n’appelle actuellement `run_thunk`.
> - Le service workflow exécute les Thunks de type Native dans son propre processus (`LocalThunkRunner`), branchés par l’interface `ThunkDispatcher`, sans passer par l’ordonnanceur.
>
> Pas encore implémenté : la livraison entre nœuds et l’exécution des Thunks côté nœud, la boucle d’exécution des OPTask, l’état de nœud versionné, la réutilisation des résultats fondée sur les objets nommés, et un module de distribution des tâches chargé de la transmission persistante. Le Node Executor déjà présent sur les nœuds sert actuellement à exécuter les commandes des Agents, pas les Thunks.

## Implémentation

- `src/kernel/scheduler/src/scheduler.rs` : `NodeScheduler`, les objets ordonnancés, le calcul en quatre étapes, l’algorithme de placement, le calcul des informations de service, la structure OPTask
- `src/kernel/scheduler/src/system_config_agent.rs` : lecture et validation des entrées, construction des données d’ordonnancement, traduction des actions en opérations clé-valeur, rafraîchissement sur place des entrées d’application, génération des autorisations et de la configuration des passerelles, registre de contenu, boucle d’ordonnancement
- `src/kernel/scheduler/src/app.rs` : écriture des instances d’application dans les configurations de nœud, modes d’exécution, entrées des applications de modèle
- `src/kernel/scheduler/src/service.rs` : écriture des instances de services système et des informations de service
- `src/kernel/scheduler/src/main.rs` : les modes `--boot` et résident, génération des données initiales
- `src/kernel/scheduler/src/system_config_builder.rs` : les clés initiales et les specs de services système écrites au premier démarrage
- `src/kernel/scheduler/src/zone_route_builder.rs` : génération des routes de passerelle
- `src/kernel/scheduler/src/executor_auth.rs` : l’instantané d’autorisation de l’exécuteur de nœud
- `src/kernel/scheduler/src/ext_tools_projection.rs` : développement des outils d’extension dans les configurations de nœud
- `src/kernel/scheduler/src/install_plan_executor.rs` : exécution des plans d’installation
- `src/kernel/scheduler/src/scheduler_server.rs` : distribution des méthodes de `/kapi/scheduler`
- `src/kernel/scheduler/src/thunk_runner.rs` : la logique de choix du nœud et le bouchon de livraison de `run_thunk`
- `src/kernel/scheduler/src/scheduler_test.rs`, `src/kernel/scheduler/src/model_pass_test.rs` : tests de l’algorithme d’ordonnancement
- `src/kernel/buckyos-api/src/lib.rs` : le point de départ des ports d’application, `BASE_APP_PORT`
- `src/kernel/buckyos-api/src/app_schema.rs` : le registre des applications et sa validation, `native_agent_node`
- `src/name-lib/src/device.rs` du dépôt buckyos-base : les informations d’appareil `DeviceInfo`, source des ressources des nœuds
- `src/kernel/buckyos-api/src/app_mgr.rs` : structures et énumérations d’état des specs de service, des signalements d’instance et des informations de service
- `src/kernel/buckyos-api/src/control_panel.rs` : la configuration de nœud `NodeConfig`
- `src/kernel/buckyos-api/src/local_models.rs` : runtimes de modèles et affectation des modèles
- `src/kernel/buckyos-api/src/thunk_object.rs` : `FunctionObject`, `ThunkObject`
- `src/kernel/buckyos-api/src/scheduler_client.rs` : le client kRPC de l’ordonnanceur
- `src/kernel/workflow/src/dispatcher.rs`, `src/kernel/workflow/src/local_thunk_runner.rs` : l’interface de livraison des Thunks de workflow et l’exécution locale
- `src/kernel/node_daemon/src/node_executor_host.rs` : le Node Executor du nœud

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Notes d’implémentation de l’ordonnanceur](../../design/arch/scheduler/scheduler.md)
- [Réflexions sur la conception de l’ordonnanceur de BuckyOS](../../design/arch/scheduler/scheduler_final.md)
- [Implémenter un ordonnanceur distribué avec Function Instance](../../design/arch/scheduler/使用function_instance实现分布式调度器.md)
- [Un système d’ordonnancement distribué fondé sur Function Instance](../../design/arch/scheduler/function_instance调度器论文.md)
- [Conception du Node Executor](../../design/arch/node_exector.md)
- [Exigences techniques du Workflow Service](<../../design/workflow/workflow service.md>)
