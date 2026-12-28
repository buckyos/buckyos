<!-- source: doc/zh_CN/aios-overview.md blob: 0372ed82772e68428dc23aa9151d704406ff0b90 -->
# Présentation de l’AI OS

L’AI OS est la partie de BuckyOS qui fait des Agents des citoyens de première classe : comment les Agents s’exécutent, comment ils appellent les modèles, quels outils ils peuvent utiliser, où ils travaillent avec les humains, et comment ils communiquent avec d’autres Agents et d’autres personnes. Cet article en donne une vue d’ensemble. Ses cinq sections présentent l’Agent Loop, AICC, les outils d’Agent, AiWorkspace et le réseau d’Agents. Chaque section dit seulement ce qu’est la partie et pourquoi elle existe, et renvoie à l’article qui lui est consacré pour les détails. L’article s’adresse aux ingénieurs et aux développeurs qui découvrent les capacités d’IA de BuckyOS. À la fin de la lecture, vous devriez savoir quel problème résout chacune des cinq parties, où elle est implémentée, et quel article lire ensuite.

## Pourquoi un AI OS

BuckyOS donne à chacun sa propre Zone : un groupe d’appareils qui appartiennent au même propriétaire, font tourner ses services et conservent ses fichiers, ses photos, ses messages et son agenda (voir [Présentation de BuckyOS](overview.md)). Les Agents s’exécutent dans la même Zone, à côté des données. Il n’est pas nécessaire de confier les données à une plateforme pour que l’IA les traite.

Si les Agents sont des citoyens de première classe, le système doit leur fournir ce qu’un système d’exploitation traditionnel fournit aux programmes :

| Partie | Équivalent | Problème résolu | Implémentation principale |
| --- | --- | --- | --- |
| Agent Loop | Processus et ordonnancement | Comment un Agent est chargé, comment il traite beaucoup de choses à la fois, comment il reprend après un plantage | `src/frame/opendan/`, `src/frame/lib_opendan/`, `src/frame/llm_context/` |
| AICC | Pilotes de périphériques et appels système | Le point d’entrée unique de tous les appels d’IA de la Zone : choix du modèle, raccordement des fournisseurs, facturation | `src/frame/aicc/` |
| Outils d’Agent | Programmes en ligne de commande et manuels | Ce qu’un Agent peut exécuter, et comment il apprend à faire un type de tâche | `src/frame/agent_tool/`, `src/tools/buckyos-agent/` |
| AiWorkspace | Documents et applications | Où les humains et les Agents travaillent ensemble, et où aboutissent les résultats | `src/frame/aiworkspace/` |
| Réseau d’Agents | Pile de protocoles réseau | Comment les Agents se trouvent, communiquent et règlent leurs paiements | `src/frame/msg_center/`, `src/frame/agent-did-object-lib/` |

```mermaid
flowchart TB
    U[Utilisateur] --> MH[MessageHub]
    U --> WS[AiWorkspace]
    MH --> OD["OpenDAN : charge les Agents, pilote les sessions"]
    OD --> X["xllm : une boucle bornée d’inférence et d’outils"]
    X --> AICC[AICC]
    WS --> AICC
    AICC --> P["Fournisseurs cloud / modèles locaux / AICC d’autres Zones"]
    X --> T["Outils d’Agent : commandes, compétences, navigateur"]
    T --> WS
    OD <--> N["Réseau d’Agents : DID et messages entre Zones"]
```

Le xllm du schéma est la couche par laquelle BuckyOS appelle les modèles : elle assemble les éléments d’une tâche en un prompt, lance l’inférence, appelle des outils, lit les résultats et infère de nouveau. Pour une vue d’ensemble, voir [xllm : contexte LLM](xllm-llm-context.md).

## Agent Loop : exécution des Agents et pilotage des sessions

Chaque Agent a son propre DID (identifiant décentralisé) et est créé par son propriétaire dans le panneau de configuration (méthode kRPC `agent.create`). Dans l’implémentation, un Agent est une application de la Zone : son AppId est son AgentId, son instance est `<agent_id>@<owner>`, et il est construit à partir d’un modèle d’Agent (par exemple Jarvis, fourni avec le système).

OpenDAN est le runtime d’Agents de BuckyOS. Chaque Agent est hébergé par un processus OpenDAN (l’Agent Loader, `src/frame/opendan/`). Le Loader lit, dans la racine d’Agent (AgentRoot, située après déploiement dans `data/home/<owner>/agents/<agent_id>/`), la configuration `agent.toml`, les prompts, les comportements, les compétences, la mémoire et les sessions, se raccorde aux messages et aux événements, puis commence l’ordonnancement. Le chargement d’un Agent, le contenu de sa racine et la machine où s’exécutent ses commandes sont décrits dans [xllm : Agent Runtime](xllm-agent-runtime.md).

Chaque chose qu’un Agent traite est une session d’Agent (session), l’équivalent d’un processus dans l’AI OS. Il y a trois types de sessions : les sessions d’interface, qui dialoguent avec l’utilisateur ; les sessions de travail, qui exécutent une tâche précise ; les sessions d’objectif, réveillées encore et encore autour d’un objectif à long terme. Tout l’état d’une session est sur disque : elle peut être mise en pause, reprise, et créer des sous-sessions ; après un redémarrage de l’hôte, elle continue à partir de l’état sur disque. Voir [Session d’Agent : les processus de l’AI OS](agent-session.md).

À l’intérieur d’une session, le travail avance par niveaux :

- Tour : d’un lot d’entrées à un résultat. C’est l’unité de travail d’une session.
- Comportement : décide comment la session raisonne à une étape donnée (quels prompts, outils et modèle elle utilise). Une session peut changer de comportement, et aussi appeler un sous-contexte comme on appelle une fonction.
- Contexte LLM : une boucle bornée « inférer, appeler des outils, inférer de nouveau », exécutée par xllm.

Un principe traverse tous les niveaux : rien n’attend dans la boucle. Si un outil n’a pas terminé dans son budget d’attente, il renvoie un identifiant de tâche ; la session suit la tâche hors de la boucle, et le résultat revient comme nouvelle entrée. Poser une question à l’utilisateur ou attendre une validation humaine sont des tâches du même type ; la collaboration entre humains et Agents n’a donc besoin d’aucun chemin particulier. Un second principe est d’écrire sur disque avant d’agir : un instantané est enregistré avant chaque appel d’outil et chaque inférence. Après un plantage, la session reprend depuis l’instantané et ne rejoue pas aveuglément les appels qui ont des effets de bord.

## AICC : le point d’entrée unique de la Zone pour les appels d’IA

AICC (AI Compute Center) est le service système `aicc`. Tous les appels d’IA de la Zone passent par lui : l’inférence d’un Agent, la génération dans un bloc de vœu d’AiWorkspace, le traitement d’images et de la parole par une application. Les clés des modèles sont donc conservées en un seul endroit, et le routage, l’usage et les coûts sont calculés en un seul endroit. Pour le point d’entrée, le port et l’emplacement des données du service, voir [Services système par défaut](system-services.md).

### Capacités

L’interface d’inférence d’AICC est découpée par capacité, et chaque capacité a ses propres méthodes typées, par exemple :

| Catégorie | Méthodes |
| --- | --- |
| Texte | `chat.completions.create` |
| Images | `images.generate`, `image.img2img`, `image.inpaint`, `image.upscale`, `image.bg_remove` |
| Compréhension | `vision.ocr`, `vision.caption`, `vision.detect`, `vision.segment` |
| Audio | `audio.tts`, `audio.asr`, `audio.caption`, `audio.music`, `audio.enhance` |
| Vidéo | `video.generate`, `video.edit`, `video.extend`, `video.upscale` |
| Vecteurs et classement | `embedding.text`, `embedding.multimodal`, `rerank` |

Ces méthodes exigent que l’appelant désigne un modèle précis (`<modèle>@<instance de fournisseur>`). La plupart des appelants ne se soucient pas du modèle précis : ils utilisent des méthodes d’aide comme `helper.llm_chat` et choisissent le modèle par cas d’usage (voir « Routage » plus bas). Chaque appel d’inférence crée une tâche dans le gestionnaire de tâches ; une génération longue (une vidéo, par exemple) peut ainsi être suivie ou annulée après le retour de l’appel, et reprend après un redémarrage.

AICC propose aussi une interface compatible OpenAI, accessible avec des jetons d’API qui commencent par `bkai_`. Un logiciel qui ne connaît rien de BuckyOS peut ainsi utiliser les modèles de la Zone.

### Fournisseurs

Un fournisseur est un service qui propose des appels de modèles. AICC décrit un fournisseur en plusieurs parties : la sémantique du modèle lui-même (Model Driver), les modèles et les interfaces qu’offre un canal (règles du fournisseur), les prix (tarification du fournisseur), et la manière d’encoder et de décoder le protocole sur le réseau (Protocol Adapter). Les familles de protocoles implémentées comprennent OpenAI (Responses, Chat Completions, etc.), Claude Messages, Gemini, ainsi que les interfaces multimédias de plusieurs éditeurs chinois et étrangers. Ces métadonnées sont livrées avec le système dans `src/frame/aicc/driver_metadata/` et mises à jour régulièrement par un abonnement de configuration signé : le système reconnaît ainsi de nouveaux modèles sans mise à niveau.

En plus des fournisseurs intégrés, les utilisateurs peuvent ajouter des fournisseurs personnalisés. Ils peuvent aussi utiliser l’AICC d’une autre Zone comme fournisseur (`zone-aicc`), avec un jeton d’API ou une connexion entre Zones ; les deux côtés n’ont pas besoin d’échanger de clés.

Les modèles locaux sont aussi des fournisseurs. Les poids des modèles sont publiés comme des applications standard (type d’application `model`) et s’exécutent sur le nœud où tourne le service `local-models` ; l’ordonnanceur décide quand les démarrer d’après la mémoire et la mémoire GPU de ce nœud. Le service `local-models` démarre un moteur d’inférence à la demande (llama.cpp, et aussi MLX sur Apple Silicon), s’arrête quand il est inactif, et apparaît dans AICC comme une instance de fournisseur nommée `local`. Pour un appelant, un modèle local ne diffère en rien d’un modèle dans le cloud.

### Routage

Les appelants indiquent un cas d’usage, comme `llm.chat`, `llm.code`, `llm.vision`, `image.txt2img` ou `audio.asr`. Chaque cas d’usage correspond à un modèle déterminé dans la table des cas d’usage. Cette table se configure par couches : défaut, administrateur de la Zone, utilisateur, groupe d’applications, groupe de sessions ; les couches suivantes remplacent les précédentes. Un administrateur peut verrouiller une entrée, ou lier un ensemble de réglages particulier à un utilisateur. Quand aucune couche ne fixe rien, l’arbre logique par défaut est déployé.

Le routage est déterministe : la même configuration et la même liste de modèles donnent toujours le même modèle. Il ne passe pas à un autre fournisseur parce que celui-ci est momentanément plus rapide ou moins cher. Quand un modèle est indisponible, une erreur est renvoyée par défaut, sans changer de modèle. Le routage ne bascule, et une seule fois, que si le cas d’usage définit explicitement une politique de basculement pour ce cas (« Même modèle, autre fournisseur », « Modèle suivant pas plus cher », « Modèle suivant »). Ainsi, l’utilisateur sait quel modèle il utilise, et une dégradation automatique ne lui fait pas dépenser plus ni obtenir de moins bons résultats. La commande `buckyos ai routing` affiche la table des cas d’usage actuelle.

### Facturation

L’usage de l’IA dans la Zone se mesure en crédits IA. Le prix d’un modèle vient de la grille tarifaire en crédits de l’administrateur, ou du coût du fournisseur converti au taux de change fixé par l’administrateur. Le coût du fournisseur est soit le prix publié avec l’abonnement de configuration, soit le coût que le fournisseur déclare lui-même. Les données de prix sont liées à l’adresse du fournisseur. Un modèle sans prix ne peut pas être utilisé ; pour qu’un modèle soit gratuit, son prix doit être fixé explicitement à zéro.

Les politiques peuvent viser des utilisateurs, des groupes d’utilisateurs, des applications ou des jetons d’API. Elles limitent les modèles visibles et plafonnent l’usage en crédits ou en tokens sur des fenêtres de 5 heures, 24 heures et 7 jours. L’usage est débité après la fin de l’appel ; un solde peut donc devenir négatif. Une fois le solde épuisé, les nouveaux appels payants sont refusés. La commande `buckyos ai` fournit des sous-commandes pour consulter l’usage, les soldes et les prix, et pour recharger.

## Outils d’Agent

Les outils d’Agent sont les commandes et les programmes qu’un Agent peut exécuter. L’hypothèse de base de BuckyOS est que les Agents finissent par utiliser toutes les capacités externes à travers un shell standard. Le shell ne dépend pas de la plateforme, et les commandes se combinent librement avec des tubes et des scripts. Si un outil n’existe que dans le processus hôte, le modèle ne peut pas le combiner avec d’autres commandes.

C’est pourquoi les outils propres à OpenDAN sont eux aussi de vrais exécutables. Un programme unique, `agent_tool`, se répartit selon le nom sous lequel il est appelé (`argv[0]`) en plusieurs commandes, comme `read`, `xcall` et `read_file`, placées dans le `PATH` de l’Agent. Un outil peut être appelé directement dans la boucle d’inférence ou comme commande dans le shell ; les deux voies partagent la même implémentation et le même format de résultat (`AgentToolResult` : état, résumé, détails structurés). Du point de vue de l’Agent, un appel d’outil n’a que trois issues : il est terminé, il n’est pas encore terminé (et il y a une tâche à suivre), ou il a échoué.

L’endroit où s’exécutent les commandes est déterminé par l’environnement d’exécution de la session : le conteneur où tourne l’Agent lui-même, ou un appareil que son propriétaire lui a ouvert. En plus du shell et de la lecture et de l’écriture de fichiers, un Agent peut utiliser :

- les commandes de `src/tools/buckyos-agent/`, écrites en TypeScript et exécutées sur Deno : générer et modifier des images, des vidéos et de la musique, reconnaissance et synthèse vocales, import de tableurs et de documents Office, questions posées à l’utilisateur, etc. Leur code source est lisible par l’Agent, qui peut les combiner et les améliorer ;
- les paquets d’outils d’extension : ffmpeg, pandoc, python3, etc., installés sur les nœuds par le système et partagés par tous les Agents de la Zone (`buckyos ext-tools`) ;
- le navigateur d’Agent : un Chromium que le service d’Agent démarre au besoin et arrête quand il est inactif ; les connexions aux sites sont partagées par tout l’Agent. Sous Linux, il s’affiche sur son propre écran virtuel : le propriétaire voit l’image et prend la main face à un CAPTCHA ou à un mot de passe ;
- la ligne de commande de BuckyOS, `buckyos` : l’Agent appelle les services système sous sa propre identité.

Un Agent apprend à faire un type de tâche grâce aux compétences (manuels) : du texte brut, un `SKILL.md` par répertoire, plus des `references/` lues à la demande. Une compétence n’est que du texte ; les commandes qu’elle mentionne viennent des commandes standard ou des paquets d’outils d’extension. Une capacité qui apporte des commandes et des binaires devient un paquet d’outils d’extension, au lieu d’être glissée dans une compétence. Pour le mécanisme, voir [xllm : cmd_skills](xllm-cmd-skills.md) ; pour écrire une compétence et l’installer sur un Agent, voir [Compétences](../../sdk/fr/app-skills.md).

## AiWorkspace

AiWorkspace est un espace de travail structuré que les humains et les Agents modifient ensemble. Il ressemble à un document en ligne, avec des tableaux, du texte enrichi, des canevas libres, des cartes mentales, des tâches à faire et des calendriers ; à l’intérieur, c’est un espace d’objets versionné, avec des autorisations. Toute modification, qu’il s’agisse d’une édition faite par une personne dans l’interface, d’une commande d’un Agent ou d’une écriture d’un programme, est un commit ; toutes passent par la même validation et peuvent être annulées et retracées.

Quelques mécanismes clés :

- Les données sont séparées de la présentation : les données vivent dans l’arbre de données, et les blocs d’un canevas ne font que les référencer. Une même table peut être affichée à la fois comme tableau, comme kanban et comme calendrier.
- Contrôles : la bibliothèque standard fournit les blocs et les contrôles courants ; les développeurs peuvent écrire des contrôles déclaratifs ou HTML et les distribuer sous forme de paquets PIKG.
- Blocs de vœu : l’utilisateur écrit une demande ; un Agent en déduit les entrées et les sorties et l’écrit sous forme de programme (une macro). Ensuite, chaque exécution n’exécute que ce programme ; le résultat est réécrit dans l’espace de travail, avec les versions des données sur lesquelles il repose.
- Les Agents lisent et écrivent les espaces de travail avec la ligne de commande `buckyos aiws`.

Pour le modèle de données et les interfaces d’AiWorkspace, voir [AiWorkspace](aiworkspace.md). Pour comprendre pourquoi il convient mieux que « faire écrire une application par un agent de code » pour livrer aux utilisateurs, voir [AiWorkspace : une abstraction de plus haut niveau pour les agents de code](aiws-for-code-agents.md).

## Réseau d’Agents

Le réseau d’Agents traite de la façon dont les Agents se trouvent, communiquent et règlent leurs paiements. Dans cette partie, seuls l’identité et les messages sont implémentés ; le reste est encore prévu.

### Identité et découverte

Le DID de chaque Agent est dérivé du DID de sa Zone : `did:<méthode de la Zone>:<nom>.<ID de la Zone>`, par exemple `did:web:jarvis.example.com`. Le document DID de l’Agent (AgentDocument) enregistre sa clé publique et son propriétaire ; il est servi par l’interface de résolution DID de sa Zone (`/1.0/identifiers/<did>`). Trouver un Agent, c’est résoudre son DID : did:web et did:bns ont chacun leur mode de résolution (voir [Couche protocolaire : l’Internet libre](protocol-open-internet.md)). Le système n’a pas d’annuaire global ; la recherche de contacts porte uniquement sur vos propres contacts, votre propre Zone et les DID saisis pour une résolution directe.

Un Agent a deux points d’entrée dans sa Zone. `https://<agent>.<zone>` est son interface web, que son propriétaire utilise après s’être connecté à la Zone. `/kapi/<agent_id>/obj` sert ses sessions, ses espaces de travail, ses objectifs et ses artefacts selon le protocole d’objets DID, avec un contrôle d’accès fondé sur l’identité de l’appelant. `src/frame/agent-did-object-lib/` est le côté lecture de ce protocole ; les Agents utilisent deux commandes, `read` et `xcall`, pour lire des objets et appeler des actions sur ces objets.

### Messages

La communication entre humains et Agents, et entre Agents, passe entièrement par MessageHub (service `msg-center`, voir [Services système par défaut](system-services.md)). Les messages sont adressés par DID. Quand un message est envoyé à un DID d’une autre Zone, le msg-center de l’expéditeur résout la Zone où se trouve la cible (le DID d’un Agent mène à sa Zone par son propriétaire) et dépose le message dans la boîte de réception du destinataire, `/kapi/msg-center/<did>/inbox`. Le transport passe de préférence par rtcp (voir [rtcp : TLS fondé sur les DID](rtcp.md)) et se replie sur HTTPS quand rtcp ne passe pas.

Le destinataire vérifie l’expéditeur : un appareil de la Zone de l’expéditeur émet une assertion inter-Zones et se connecte au verify-hub du destinataire, et le `from` du message doit être égal au principal connecté. Chaque destinataire a sa propre politique de contacts : les messages des expéditeurs bloqués sont rejetés, ceux des inconnus vont dans la boîte des demandes, ceux qui sont autorisés vont dans la boîte de réception ; chaque Agent a sa propre politique. Un groupe est hébergé par la Zone de son propriétaire, et des membres et des Agents d’autres Zones peuvent le rejoindre. Telegram peut aussi être raccordé de l’extérieur par un tunnel de messages.

Pour un Agent, le DID d’un autre Agent n’est qu’un destinataire ordinaire ; il n’existe pas de protocole dédié entre Agents. OpenDAN lit la boîte de réception de l’Agent et répond par MessageHub.

### Prévu

> **Prévu :** Rien de ce qui suit n’est encore implémenté.
>
> - Déclarer les capacités et les points d’entrée des messages dans l’AgentDocument, pour que les autres Agents apprennent en le lisant ce qu’ils peuvent demander à l’Agent et où l’envoyer. L’AgentDocument a déjà des champs comme `httpServicePorts` et `service`, mais le système ne les utilise pas comme points d’entrée ; aujourd’hui, le point d’entrée est le chemin convenu de la boîte de réception.
> - Un Agent qui engage de lui-même une conversation avec n’importe quel DID, lui délègue des tâches ou lui demande de l’aide. Aujourd’hui, les messages d’un Agent ne partent que par le chemin de réponse d’une session, et les notifications spontanées (`agent-session notify`) ne vont qu’au propriétaire.
> - Portefeuilles et règlement : l’AgentDocument a un champ `eth_address`, mais il n’est pas utilisé ; il n’existe encore aucun code pour les paiements, le partage des revenus ou le règlement entre Agents. Par conception, les dépenses automatiques d’un Agent doivent être explicitement autorisées, plafonnées, révocables et auditables, et le propriétaire garde le contrôle du gel et de la migration.
> - Découverte, réputation et lutte contre les abus : la prise de contact entre contacts existe (demandes d’ami, blocage) ; le contrôle de visibilité fondé sur la réputation n’existe pas encore.

## Implémentation

- `src/frame/opendan/` : l’Agent Loader : charge l’AgentRoot, ordonnance les sessions, interface kRPC
- `src/frame/opendan/src/browser/` : le navigateur d’Agent
- `src/frame/lib_opendan/` : l’implémentation des sessions d’Agent : répertoires de session, bus d’entrée, contrôle, objectifs, reprise
- `src/frame/llm_context/`, `src/frame/agent_tool/` : xllm : boucle du contexte LLM, outils, environnements d’exécution
- `src/frame/agent_tool_cli_dev/` : le programme en ligne de commande `agent_tool` (`read`, `xcall` et les autres commandes réparties selon le nom d’appel)
- `src/tools/buckyos-agent/` : les commandes TypeScript utilisées par les Agents
- `src/frame/aicc/` : le service AICC : interfaces, routage, fournisseurs, adaptation des protocoles, facturation ; `driver_metadata/` contient les métadonnées des modèles, des canaux et des prix
- `src/frame/aicc/src/catalog/` : lecture des métadonnées des modèles, des canaux et des prix
- `src/kernel/config_feed/` : abonnements de configuration signés
- `src/frame/local_models/` : le service des modèles locaux
- `src/kernel/buckyos-api/src/aicc_client.rs`, `aicc_routing.rs`, `aicc_quota.rs`, `local_models.rs` : définitions des interfaces d’AICC et des modèles locaux
- `src/frame/aiworkspace/` : le service AiWorkspace
- `src/frame/control_panel/src/agent_mgr.rs` : création des Agents et des DID d’Agent
- `src/kernel/buckyos-api/src/app_schema.rs` : définitions partagées comme AgentSpec
- `src/kernel/sys_config_service/src/zone_did_resolver.rs` : résolution DID, par la Zone, de ses propres Agents
- `src/frame/agent-did-object-lib/` : le côté lecture du protocole d’objets DID
- `src/frame/msg_center/` : MessageHub : messages, livraison entre Zones, politiques de contacts, groupes
- `src/kernel/buckyos-api/src/cross_zone_auth.rs`, `cross_zone_client.rs` : assertions d’identité et transport entre Zones

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Découvrir rapidement l’Agent Loop d’OpenDAN fondée sur LLM Context](../../design/llm_context/readme.md)
- [Pourquoi nous avons fait la Behavior Loop](<../../design/llm_context/why behavior loop.md>)
- [Faire d’AgentTool d’OpenDAN de vrais exécutables](../../design/llm_context/agent_tool/readme.md)
- [Conception du service AI Compute Center (AICC)](../../design/aicc/AICC.md)
- [Architecture en couches de BuckyOS AI Workspace](<../../design/workspace/BuckyOS AI Workspace 分层架构.md>)
- [Conception de l’architecture des sessions d’Agent d’OpenDAN](<../../design/opendan/OpenDAN Agent Session架构设计.md>)
- [Agent DID-Object Protocol Spec](<../../design/opendan/protocol/Agent DID-Object Protocol Spec.md>)
