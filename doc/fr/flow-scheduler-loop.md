<!-- source: doc/zh_CN/flow-scheduler-loop.md blob: 9e77f80b122524cbc79ed917dd78f9f027d27ee2 -->
# Flux du noyau : ce qui fait tourner l’ordonnanceur

Pour l’ordonnancement et la convergence des nœuds, les composants de BuckyOS ne se donnent pas d’ordres directs. L’intention de l’utilisateur est écrite dans system-config, l’ordonnanceur en déduit la configuration de chaque nœud, node-daemon amène le nœud à l’état que décrit cette configuration, et les services en cours d’exécution réécrivent la situation réelle, qui devient l’entrée du tour d’ordonnancement suivant. Cet article suit un tour de cette boucle dans l’ordre chronologique : ce qui déclenche un tour d’ordonnancement, comment un tour lit, calcule et écrit, comment node-daemon réalise l’installation, le démarrage, l’arrêt et la mise à niveau, comment l’état est signalé, et comment les échecs sont retentés. Tout l’article s’appuie sur un même exemple : un utilisateur qui installe une application.

Cet article suppose que vous connaissez les notions de base de [system-config](kernel-system-config.md) et de l’[ordonnanceur](kernel-scheduler.md) ; ce dernier article décrit ce que l’ordonnanceur ordonnance et comment il calcule, celui-ci ce qui le fait tourner et comment ses résultats sont appliqués.

## Une boucle fermée

```mermaid
flowchart LR
  CP[Control Panel et autres points d’entrée de gestion] -->|écrit l’état souhaité, la spec| SC[(system-config)]
  SC -->|exporte toutes les entrées à chaque tour| S[ordonnanceur]
  S -->|réécrit en une transaction configurations de nœud, informations de service, permissions et configuration des passerelles| SC
  SC -->|lit la configuration de ce nœud toutes les 5 secondes| N[node-daemon]
  N -->|déploie, démarre, arrête| P[processus des services et des applications]
  P -->|signalements d’instance| SC
  N -->|informations d’appareil, signalements d’instance d’application| SC
```

Chaque flèche du schéma est une lecture ou une écriture dans system-config. Cette conception a pour effet que, quand une étape échoue, la relecture suivante permet de voir dans les données à quoi le système doit ressembler et à quoi il ressemble maintenant, puis de reprendre. Le système ne dépend pas de la réussite d’une opération donnée, mais d’une convergence continue. Converger, c’est amener progressivement l’état réel à l’état souhaité.

## Ce qui déclenche un tour d’ordonnancement

system-config n’a pour l’instant pas d’abonnement aux changements ; l’ordonnancement n’est donc pas déclenché par des événements du type « telle clé a changé ». L’ordonnancement est déclenché dans les cas suivants.

1. La boucle résidente. Une fois l’ordonnanceur démarré en mode résident, une tâche d’arrière-plan exécute un tour toutes les 5 secondes : elle attend d’abord 5 secondes, puis lit, calcule et écrit. Le tour s’exécute qu’il y ait eu des changements ou non ; s’il y a quelque chose à écrire, c’est la comparaison des entrées du tour avec l’instantané du tour précédent qui le décide.
2. Un tour déclenché par un plan d’installation. Une fois que l’exécuteur d’installation a écrit l’état souhaité, il exécute immédiatement un tour supplémentaire dans le même processus (qui commence lui aussi par attendre 5 secondes), et ne marque l’installation comme terminée qu’après la réussite de ce tour. Quand le Control Panel appelle `retry_install_plan` pour relancer une installation, un tour de plus est aussi exécuté. Quand l’ordonnanceur redémarre, il termine d’abord les plans d’installation restés inachevés la fois précédente (chaque plan exécute lui aussi un tour), et ne démarre qu’ensuite le service kRPC et la boucle résidente.
3. L’ordonnancement d’amorçage au premier démarrage. Au premier démarrage d’une Zone, node-daemon sur le premier OOD constate qu’il n’y a pas encore de `boot/config` dans le system-config local, et exécute une fois l’ordonnanceur avec `scheduler --boot` : il écrit les données initiales avec `create` (une clé existante le fait échouer, ce qui empêche d’écraser des données), exécute un tour d’ordonnancement, fait rafraîchir par system-config les clés publiques de confiance, puis quitte. Ensuite, node-daemon démarre l’ordonnanceur résident d’après la configuration de nœud. Pour cette partie, voir [Flux du noyau : amorçage](flow-boot.md).
4. Recalcul des autorisations seulement. Après avoir modifié des groupes d’utilisateurs, des paramètres de runtime d’Agent, etc., le Control Panel appelle `refresh_rbac` de l’ordonnanceur. Cela ne régénère que `system/rbac/policy` et ne fait aucun placement.

Entre son écriture et le moment où il est pris en compte, un changement passe donc par plusieurs attentes : l’ordonnanceur lit la nouvelle spec en 5 secondes au plus ; node-daemon lit la nouvelle configuration de nœud en 5 secondes au plus ; c’est seulement alors que le déploiement commence. Les informations de service d’un même service sont rafraîchies au plus une fois toutes les 30 secondes, et les clients mettent en outre en cache pendant 10 secondes les clés sous `services/`.

## Ce qui se passe pendant un tour

Chaque tour comporte trois étapes, lire, calculer, écrire : il lit en une fois toutes les entrées avec `dump_configs_for_scheduler` et les valide ; il calcule en mémoire toutes les actions du tour, ainsi que la politique d’autorisations, la configuration des passerelles, etc. qui les accompagnent ; puis il les valide ensemble en une seule `exec_tx`, de sorte que tout prend effet ou que rien ne prend effet. Après une validation réussie, l’instantané est écrit séparément. Quand les entrées n’ont pas changé, la transaction du tour est vide. Cependant, les heures de signalement des instances et l’utilisation mémoire des nœuds changent sans cesse ; dans une Zone en fonctionnement, les informations de service, la politique d’autorisations et la configuration des passerelles sont donc réécrites environ toutes les 30 secondes, le plus souvent avec un contenu inchangé. Pour ce que calcule chaque étape, voir [Noyau : ordonnanceur](kernel-scheduler.md).

## Comment node-daemon converge

Sur chaque nœud, node-daemon a lui aussi une boucle qui exécute un tour toutes les 5 secondes. À chaque tour :

1. Toutes les 30 secondes, il collecte les informations locales et les écrit dans `devices/<node>/info`, en publiant en même temps un événement `/devices/<node>/info` par kevent ; quand la Zone est configurée avec un SN (un nœud public qui fournit à la Zone le DDNS, les défis de certificat et le relais), il signale aussi ces informations au SN.
2. Si la machine locale est un OOD, il s’assure que le system-config local tourne.
3. Il lit `nodes/<node>/config`.
4. Pour chaque service du noyau et chaque instance d’application de la configuration de nœud, il appelle `ensure_run_item_state()` pour l’amener à l’état cible. Les services du noyau et les applications sont traités au plus 4 à la fois chacun ; pour les applications de modèle, les arrêts passent avant les démarrages, car elles partagent le pool de mémoire.
5. Pour les instances d’application qui portent une demande de nettoyage et dont l’état cible n’est pas « en cours d’exécution », il effectue un nettoyage.
6. Il lit `nodes/<node>/gateway_info` et `nodes/<node>/gateway_config` ; si leur contenu a changé, il les écrit dans `$BUCKYOS_ROOT/etc/node_gateway_info.json` et `$BUCKYOS_ROOT/etc/node_gateway.json` et fait recharger le cyfs-gateway local, en le redémarrant si nécessaire.

`ensure_run_item_state()` est une petite machine à états. Dans la configuration de nœud, l’état cible `Started` signifie « en cours d’exécution », `Exited` signifie « déployer seulement », et toute autre valeur signifie « arrêté ». Elle observe d’abord l’état actuel de l’instance, puis décide quoi faire :

| Cible | État actuel | Action |
| --- | --- | --- |
| En cours d’exécution | Démarré | Rien |
| En cours d’exécution | N’existe pas | Déployer, puis démarrer |
| En cours d’exécution | Arrêté, terminé | Démarrer |
| En cours d’exécution | En cours de déploiement | Attendre le tour suivant |
| Arrêté | Démarré | Arrêter |
| Arrêté | Autre | Rien |
| Déployer seulement | N’existe pas | Déployer |

La façon de déployer et de démarrer dépend du type d’instance :

- Services du noyau : le déploiement installe, depuis l’environnement de paquets du système, le paquet indiqué dans la configuration de nœud ; les entrées de services système de la configuration de nœud ne donnent actuellement que le nom du paquet, sans version, et c’est donc l’exemplaire installé avec le système sous `bin/<service>/` qui est utilisé. Le démarrage exécute le script de démarrage du paquet et transmet au service, par une variable d’environnement, une assertion de connexion signée par cet appareil.
- Applications : on détermine d’abord le mode d’exécution d’après le paquet de l’application et les capacités du nœud, puis chaque mode est traité à part. Pour une application en conteneur, l’image est préparée puis le conteneur est démarré ; une application de script peut tourner dans un conteneur, ou être exécutée directement par le Deno propre au nœud ; un Agent tourne dans un conteneur, ou directement sur le runtime propre au nœud ; une application de modèle voit son moteur et ses poids préparés en arrière-plan, et elle est démarrée à un tour ultérieur, une fois prête.

Les mises à niveau ne demandent pas de commande à part. La spec d’une application porte un descripteur de déploiement : l’identifiant d’objet de l’AppDoc et un `spec_generation` incrémenté à chaque installation et mise à niveau. Une fois la nouvelle version écrite dans la spec, l’ordonnanceur réécrit sur place, au tour suivant, le descripteur de déploiement de l’entrée correspondante dans la configuration de nœud. Quand node-daemon observe une instance, il compare ce qui tourne avec le descripteur de déploiement de la configuration : si les étiquettes du conteneur ou l’identifiant de déploiement enregistré par un processus natif ne correspondent pas, l’instance est considérée comme « arrêtée » ou « inexistante » ; elle est donc redéployée et redémarrée selon le tableau ci-dessus, et la nouvelle version remplace l’ancienne.

Les services système ne suivent pas ce chemin : ni leurs specs ni leurs entrées de configuration de nœud ne portent de version ; leurs programmes sont mis à niveau avec l’ensemble du système, sans intervention de l’ordonnanceur.

## Comment l’état est signalé

L’ordonnanceur connaît la réalité par trois sortes de signalements :

- Les informations d’appareil : node-daemon écrit `devices/<node>/info` toutes les 30 secondes, et l’ordonnanceur s’en sert pour construire les nœuds et leurs ressources.
- Les instances de services système : le runtime (`buckyos-api`) de chaque processus de service signale périodiquement `services/<service>/instances/<node>`, au plus une fois toutes les 30 secondes par service ; le signalement comprend l’état, le port réellement écouté, l’identifiant de processus et une heure d’expiration (heure du signalement plus 90 secondes).
- Les instances d’application : chaque fois que node-daemon observe une instance d’application, il écrit `services/<app_instance_id>/instances/<node>`, avec l’état, la santé et le descripteur de déploiement ; quand le déploiement ou le démarrage échoue, il signale « terminé » et « en mauvaise santé », avec un code et un message d’erreur.

L’ordonnanceur en déduit quelles instances sont encore en vie et génère `services/<id>/info` (pour la fenêtre de vie et l’intervalle de rafraîchissement, voir « Étape 4 : calcul des informations de service » dans [Noyau : ordonnanceur](kernel-scheduler.md)), sur lequel s’appuient aussi bien les appelants que la configuration des passerelles (pour la façon dont les services sont appelés, voir [Flux du noyau : kRPC de bout en bout](flow-krpc.md)).

## Exemple : installer une application

Suivons maintenant une installation complète, en supposant une Zone à un seul OOD et l’installation d’une application avec backend (`dapp`). Une application web statique (`web`) n’a pas de processus : l’ordonnanceur ne place pas d’instance pour elle et se contente de générer, dans le même tour, ses entrées de passerelle et ses autorisations ; l’état de sa spec reste `new`, et les étapes de convergence des nœuds qui suivent ne s’appliquent pas.

```mermaid
sequenceDiagram
  participant CP as Control Panel
  participant EX as Ordonnanceur (exécuteur d’installation)
  participant SC as system-config
  participant ND as node-daemon
  participant APP as Instance d’application
  CP->>EX: submit_install_plan
  EX->>SC: Transaction avec registre, spec (new), enregistrement d’installation
  EX->>SC: Tour d’ordonnancement supplémentaire, lit toutes les entrées
  EX->>SC: Transaction avec entrée de configuration de nœud, spec (running), informations de service, passerelle, permissions
  EX->>SC: Enregistrement d’installation passé à Installed
  EX-->>CP: Exécution terminée
  ND->>SC: Lit la configuration de nœud
  ND->>APP: Déploie, démarre
  ND->>SC: Signalement d’instance (démarrée)
  ND->>SC: Lit la configuration de passerelle, recharge la passerelle locale
  Note over EX,SC: À chaque tour suivant, les instances en vie rafraîchissent les informations de service
```

1. Préparer le plan d’installation. L’utilisateur installe l’application dans le Control Panel. La tâche d’installation du Control Panel résout l’application, la vérifie, récupère le paquet et le valide, dans cet ordre, et obtient un plan d’installation ; pendant la phase de préparation, elle écrit d’abord le contenu du `.pikg` dans le NamedStore local, puis appelle `submit_install_plan` de l’ordonnanceur. Les phases suivantes de déploiement et d’activation attendent le résultat de l’exécution : elles interrogent toutes les 2 secondes, pendant 180 secondes au plus.
2. Écrire l’état souhaité. L’ordonnanceur crée pour ce plan un enregistrement d’exécution `system/scheduler/install_plan_executions/<id>` ; soumettre à nouveau le même plan ne donne que ce même enregistrement. Il lit ensuite `system/app_registry`, attribue à l’application un numéro d’ordre et un nom d’hôte, et écrit ensemble, en une transaction conditionnée par la révision du registre : le nouveau registre ; `users/<user>/apps/<app>/spec` (état `new` si l’application démarre automatiquement, sinon `stopped`, avec `spec_generation` incrémenté) ; l’enregistrement d’installation `users/<user>/apps/<app>/install_record` (en cours de déploiement) ; la politique d’accès par défaut, si l’application est exposée publiquement ; et l’enregistrement d’exécution. Quand le registre est modifié en parallèle, il relit et réessaie, jusqu’à 8 fois.
3. Ordonnancer un tour immédiatement. L’ordonnanceur exécute un tour d’ordonnancement dans le même processus. La nouvelle spec est à l’état New, elle est donc placée : le filtrage et la notation choisissent un nœud, une entrée `apps/<app_instance_id>` est écrite dans `nodes/<node>/config` (état cible `Started`, port `www` `10000 + app_index × 16`, descripteur de déploiement, mode d’exécution), et l’état de la spec passe à `running`. La même transaction contient aussi les informations de passerelle et la configuration de passerelle de ce nœud, la nouvelle ligne `g, app:<app_id>, app` de la politique d’autorisations, le registre des gestionnaires de contenu (si l’application déclare des gestionnaires de contenu) et les informations de service de cette application. La nouvelle instance a reçu une heure de vie temporaire lors du placement ; ses informations de service sont donc déjà générées à ce stade.
4. Marquer l’installation comme terminée. Une fois ce tour validé avec succès, l’ordonnanceur, sous condition de la révision de la spec, passe l’enregistrement d’installation à Installed et l’enregistrement d’exécution à terminé, puis répond au Control Panel. Si la spec a été modifiée entre-temps (par exemple, local-models a rempli la section `model` d’une application de modèle qui vient d’être installée) mais qu’il s’agit toujours de ce déploiement, l’ordonnanceur relit et réessaie ; si elle a déjà été remplacée par un autre déploiement, cette exécution se termine par un échec qui n’est pas retenté. Attention : Installed signifie que l’état cible a été publié dans la configuration de nœud ; cela ne veut pas dire que l’application tourne déjà.
5. Convergence du nœud. En 5 secondes au plus, node-daemon sur le nœud cible lit la nouvelle entrée, constate que l’instance n’existe pas, la déploie (par exemple en préparant l’image de conteneur), puis la démarre. Pendant le déploiement, l’état de l’instance est signalé à chaque tour.
6. La passerelle prend effet. Dans le même tour, node-daemon constate que la configuration de passerelle a changé, écrit les fichiers locaux et recharge cyfs-gateway ; le sous-domaine de l’application devient accessible.
7. Signalement et découverte de service. Une fois l’instance démarrée, node-daemon signale « démarrée ». À chaque tour d’ordonnancement suivant, l’instance est considérée en vie. L’heure de vie temporaire donnée au placement ne vaut que pour ce tour-là : si l’application tarde à signaler qu’elle tourne, les informations de service retirent ce nœud au prochain rafraîchissement autorisé (au plus une fois toutes les 30 secondes par service), et le rajoutent quand l’application signale qu’elle tourne.

L’arrêt, le redémarrage et la désinstallation passent par la même boucle ; seul l’état souhaité écrit diffère :

- Arrêt : le Control Panel passe l’état de la spec à `stopped`, l’ordonnanceur marque l’instance comme suspendue et passe l’état cible de la configuration de nœud à arrêté, et node-daemon l’arrête.
- Redémarrage : l’état repasse à `running`, et l’ordonnanceur reprend de préférence l’instance suspendue d’origine ; l’application retourne donc sur son nœud d’origine et utilise son volume de données d’origine.
- Désinstallation : le Control Panel écrit d’abord une demande de nettoyage `users/<user>/apps/<app>/removal` (qui indique si les données sont conservées ou supprimées), puis passe l’état de la spec à `deleted`. L’ordonnanceur conserve l’entrée de la configuration de nœud, passe son état cible à arrêté et y joint la demande de nettoyage. Après avoir arrêté l’instance, node-daemon nettoie selon la demande, puis écrit le résultat (quels chemins, volumes, paquets et images ont été supprimés, et ce qui a été conservé) dans `services/<app_instance_id>/removal/<node>`.

## Échecs et nouvelles tentatives

Chaque segment de la boucle traite les échecs en « réessayant la fois suivante » ; il n’y a pas de procédure de compensation dédiée.

Côté ordonnanceur :

- Échec de lecture (system-config injoignable, validation des entrées en échec) : le tour est abandonné et repris 5 secondes plus tard.
- Échec de calcul (par exemple une spec qui ne trouve aucun nœud disponible, ou une clé impossible à analyser) : le tour est abandonné, rien n’est écrit, et il est repris 5 secondes plus tard. Une spec impossible à placer fait attendre aussi les autres changements du même tour, jusqu’à ce que le problème disparaisse (voir « Algorithme de placement » dans [Noyau : ordonnanceur](kernel-scheduler.md)).
- Échec de validation : la transaction est atomique, aucune décision du tour ne prend effet ; 5 secondes plus tard, le tour est recalculé à partir des nouvelles entrées.
- Échec d’écriture de l’instantané : la boucle d’arrière-plan s’arrête et journalise une erreur. Le processus de l’ordonnanceur continue de tourner et les méthodes kRPC comme l’installation restent disponibles, mais il n’y a plus d’ordonnancement périodique jusqu’au redémarrage de l’ordonnanceur.
- Le tour déclenché par une installation et l’ordonnancement d’amorçage n’exigent qu’« un tour réussi » : si l’une des étapes, lecture, calcul ou écriture, échoue, le tour est retenté toutes les 5 secondes jusqu’à réussir. Pendant ce temps, `submit_install_plan` ne répond pas. Une fois l’appel expiré côté Control Panel, celui-ci interroge plutôt l’enregistrement d’exécution, et s’il voit que l’état souhaité a été écrit, il appelle `retry_install_plan` pour pousser un tour de plus ; si l’installation n’est toujours pas terminée au bout des 180 secondes, elle se termine par un échec de déploiement qui peut être retenté. L’état souhaité est alors déjà écrit, et la boucle d’arrière-plan placera et démarrera quand même l’application, mais l’enregistrement d’exécution et l’enregistrement d’installation ne seront marqués comme terminés qu’après qu’une nouvelle tentative, ou la reprise au redémarrage de l’ordonnanceur, aura réussi un tour.
- Quand l’ordonnanceur redémarre, il poursuit les plans d’installation restés inachevés : ceux dont l’état souhaité n’a pas été écrit sont réexécutés, et ceux dont l’état souhaité a été écrit mais dont l’ordonnancement n’a pas abouti bénéficient d’un nouveau tour d’ordonnancement.
- Les tours ci-dessus (boucle résidente, tours déclenchés par une installation, nouvelles tentatives, `refresh_rbac`) partagent un même verrou dans le même processus, et un seul tour s’exécute à la fois : chaque tour lit, calcule et écrit sans condition de révision ; s’ils s’exécutaient en parallèle, un tour qui a lu plus tôt et validé plus tard écraserait des résultats plus récents avec des entrées anciennes (par exemple en remettant à démarré l’état cible d’une application de modèle).

Côté node-daemon :

- Impossible de lire la configuration de nœud : aucun ajustement n’est fait pendant ce tour, les instances déjà en cours d’exécution restent telles quelles, et la configuration est relue au tour suivant. C’est ainsi que les instances des autres nœuds continuent de tourner quand l’OOD qui héberge system-config est arrêté.
- Échec du déploiement ou du démarrage : l’échec est journalisé et retenté au tour suivant. L’échec d’une application est aussi inscrit dans son signalement d’instance, avec un code d’erreur et la cause ; l’ordonnanceur ne prend actuellement aucune décision sur la base de ces erreurs. Quand une application exécutée nativement sur l’hôte se termine anormalement, node-daemon attend avant de la redémarrer, avec un délai croissant qui part de 5 secondes et va jusqu’à 300 secondes, et l’erreur reste dans le signalement pendant ce temps.
- L’instance se termine d’elle-même : le tour suivant observe « terminé », et comme la cible est toujours « en cours d’exécution », l’instance est redémarrée. C’est une autoréparation locale au nœud.

Quand un nœud perd le contact, ses instances cessent de signaler ; au bout de 90 secondes, elles ne sont plus considérées en vie, et les informations de service retirent ce nœud au rafraîchissement suivant. Les instances ne sont pas migrées vers d’autres nœuds : pour l’ordonnanceur, elles sont toujours placées sur le nœud d’origine, le nombre d’instances n’est pas insuffisant et il n’y a rien à compléter. Bien que les états de spec comportent DeployFailed (échec du déploiement) et Abnormal (anomalie), l’ordonnanceur ne les définit actuellement pas de lui-même selon le déroulement de l’exécution.

> **Prévu :** Autoréparation et migration des instances placées : quand un nœud perd le contact pendant longtemps ou que le déploiement échoue de façon répétée, l’ordonnanceur marque la spec comme en échec de déploiement ou en anomalie, et récupère les instances ou les reconstruit sur d’autres nœuds.

## Implémentation

- `src/kernel/scheduler/src/main.rs` : les modes résident et `--boot` ; en mode résident, démarrage de la boucle d’ordonnancement en arrière-plan et reprise des installations inachevées
- `src/kernel/scheduler/src/system_config_agent.rs` : `schedule_loop`, `build_schedule_plan`, lecture et validation des entrées, `refresh_rbac`, rafraîchissement sur place des entrées d’application, sorties de passerelle et d’autorisations
- `src/kernel/scheduler/src/scheduler.rs` : `schedule()`, placement, calcul des informations de service
- `src/kernel/scheduler/src/app.rs` : écriture, arrêt et désinstallation des entrées d’instance d’application
- `src/kernel/scheduler/src/install_plan_executor.rs` : exécution des plans d’installation, déclenchement de l’ordonnancement, marquage de fin et reprise
- `src/kernel/scheduler/src/scheduler_server.rs` : distribution des méthodes de `/kapi/scheduler`
- `src/kernel/node_daemon/src/node_daemon.rs` : la boucle principale de node-daemon, le signalement des informations d’appareil, le traitement des configurations de nœud et de passerelle, le déclenchement de l’ordonnancement d’amorçage
- `src/kernel/node_daemon/src/run_item.rs` : la machine à états `ensure_run_item_state()`
- `src/kernel/node_daemon/src/kernel_mgr.rs` : déploiement, démarrage et arrêt des services du noyau
- `src/kernel/node_daemon/src/app_mgr.rs` : contrôle des instances d’application, signalements d’instance, nettoyage à la désinstallation
- `src/kernel/node_daemon/src/app_loader.rs` : détermination du mode d’exécution des applications, déploiement, démarrage, observation et comparaison des descripteurs de déploiement
- `src/kernel/node_daemon/src/native_app.rs` : processus des applications exécutées nativement sur l’hôte, et délai croissant après échec
- `src/kernel/node_daemon/src/service_pkg.rs` : chargement des paquets de service et exécution des scripts
- `src/kernel/buckyos-api/src/runtime.rs` : signalement d’instance depuis les processus de service (`update_service_instance_info`)
- `src/kernel/buckyos-api/src/control_panel.rs` : `NodeConfig`, écriture des signalements d’instance
- `src/kernel/buckyos-api/src/app_mgr.rs` : structures des signalements d’instance, des états d’instance, etc.
- `src/kernel/buckyos-api/src/app_install.rs`, `src/kernel/buckyos-api/src/scheduler_client.rs`, `src/kernel/buckyos-api/src/app_lifecycle.rs` : enregistrements d’installation, enregistrements d’exécution des plans d’installation, demandes et rapports de nettoyage à la désinstallation
- `src/frame/control_panel/src/app_install_deployer.rs` : le Control Panel soumet les plans d’installation et attend le résultat
- `src/frame/control_panel/src/app_install_driver.rs` : les phases de la tâche d’installation ; la phase de préparation écrit dans NamedStore
- `src/frame/control_panel/src/app_installer.rs` : écriture de la spec et des demandes de nettoyage à l’arrêt, au démarrage et à la désinstallation
- `src/frame/control_panel/src/user_mgr.rs`, `user_group_mgr.rs`, `agent_mgr.rs`, `agent_runtimes.rs` : appels à `refresh_rbac`
- `src/kernel/node_daemon/src/model_runtime/` : pour les applications de modèle, les arrêts avant les démarrages
- `src/kernel/buckyos-api/src/system_config.rs` : le cache client de 10 secondes pour `services/`

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Notes d’implémentation de l’ordonnanceur](../../design/arch/scheduler/scheduler.md)
- [Réflexions sur la conception de l’ordonnanceur de BuckyOS](../../design/arch/scheduler/scheduler_final.md)
- [Chapitre 4 : la vie et la mort d’un Service](<../../design/sdk/introduce/Chapter4 Service lifecycle.md>)
