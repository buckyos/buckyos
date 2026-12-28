<!-- source: doc/zh_CN/README.md blob: 52202353b8eebf35f69138c36dcc723db9a9063b -->
# Architecture de BuckyOS

[English](../README.md) | [简体中文](../zh_CN/README.md) | **Français**

Comment BuckyOS est conçu, pour les contributeurs et les développeurs qui veulent comprendre son fonctionnement. Les articles correspondent à l’implémentation actuelle ; ce qui n’est pas encore implémenté figure dans des paragraphes marqués « Prévu ».

Pour développer des applications sur BuckyOS, commencez par la [documentation développeur](../../sdk/fr/README.md).

## Vue d’ensemble

| Article | Contenu |
| --- | --- |
| [Présentation de BuckyOS](overview.md) | Ce qu’est BuckyOS, ses concepts clés et ce qui le distingue des systèmes courants. Commencez ici |
| [Conception en couches](architecture-layers.md) | La couche protocolaire, le noyau, les services de cadre et la couche applicative, et leurs dépendances |
| Le problème à résoudre : l’Internet libre | En cours de rédaction |
| Le problème à résoudre : le logiciel à l’ère de l’IA | En cours de rédaction |
| [Couche protocolaire : l’Internet libre](protocol-open-internet.md) | DID et BNS : des identités et des noms qui ne dépendent d’aucune plateforme, et une Zone joignable |
| [Couche protocolaire : (Agent) Content Network](protocol-content-network.md) | Comment le contenu est publié, sélectionné, consommé et attribué |
| [Noyau : system-config](kernel-system-config.md) | La source de vérité clé-valeur de la Zone |
| [Noyau : ordonnanceur](kernel-scheduler.md) | Déduit l’état cible de chaque nœud à partir de l’état actuel |
| [Noyau : RDB, DFS et NamedStore](kernel-storage.md) | Les catégories de données et l’endroit où chacune est stockée |
| [Noyau : cyfs-gateway](kernel-gateway.md) | NodeGateway, ZoneGateway et les tunnels |
| [Services de cadre](frame-services.md) | Les limites et les conventions de la couche de services système au-dessus du noyau |
| [Couche applicative : catégories d’applications](app-layer.md) | Comment le système héberge chaque type d’application |
| [Présentation de l’AI OS](aios-overview.md) | Agent Loop, AICC, outils d’Agent, AiWorkspace et réseau d’Agents |

## Composants clés

| Article | Contenu |
| --- | --- |
| [Flux du noyau : amorçage](flow-boot.md) | Un système distribué a besoin d’informations extérieures pour démarrer : activation et amorçage |
| [Flux du noyau : ce qui fait tourner l’ordonnanceur](flow-scheduler-loop.md) | Ce qui déclenche une passe d’ordonnancement et comment le résultat converge sur les nœuds |
| [Flux du noyau : kRPC de bout en bout](flow-krpc.md) | Un appel système, de la connexion au retour |
| [Flux du noyau : kevent et kmsg](flow-kevent-kmsg.md) | Notification d’événements et messagerie fiable |
| [rtcp : TLS fondé sur les DID](rtcp.md) | Des connexions chiffrées entre appareils sans certificats d’AC |
| [Protocole CYFS : le nouveau Content Network](cyfs-protocol.md) | Identifiants d’objet, objets standard et lecture par `/ndn/`, et ce qui reste prévu |
| [Autorisations et confidentialité](permission-and-privacy.md) | Identité, connexion, RBAC et limites des données utilisateur |

## AI OS, AiWorkspace et services système

| Article | Contenu |
| --- | --- |
| [xllm : contexte LLM](xllm-llm-context.md) | Vue d’ensemble de xllm ; comment l’entrée d’un appel de modèle est construite |
| [xllm : Agent Runtime](xllm-agent-runtime.md) | Comment les Agents sont chargés et pilotés |
| [xllm : cmd_skills](xllm-cmd-skills.md) | Le fonctionnement des manuels de compétences |
| [Session d’Agent : les processus de l’AI OS](agent-session.md) | Le modèle de session : état, entrées, contrôle et reprise |
| [AiWorkspace : une abstraction de plus haut niveau pour les agents de code](aiws-for-code-agents.md) | Pourquoi AiWorkspace convient mieux aux agents de code pour développer des applications |
| [AiWorkspace](aiworkspace.md) | Un espace de travail structuré que les personnes et les Agents modifient ensemble |
| [Services système par défaut](system-services.md) | Le rôle de chaque service système, son point d’entrée et l’emplacement de ses données |

## Référence

| Article | Contenu |
| --- | --- |
| [Glossaire](glossary.md) | Les termes en chinois, anglais et français |
| [Licences et éléments de distribution](licensing.md) | Les licences, les éléments de licence des paquets de distribution et les sources correspondantes |
