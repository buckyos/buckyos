# BuckyOS Beta2.2 (0.7.1)

[English](README.md) | [简体中文](README_zhCN.md) | **Français**

BuckyOS est un système d’exploitation IA personnel et open source. Installez-le sur un PC que vous possédez déjà, et ce PC devient votre serveur IA personnel : il conserve vos fichiers, vos photos et vos messages, et fait tourner un Agent personnel qui travaille pour vous. Vous l’ouvrez depuis n’importe quel navigateur, ou depuis votre téléphone. Vos appareils, vos applications, vos données et vos Agents IA sont réunis dans une **Zone** : un cloud personnel que vous contrôlez.

![Tour d’horizon de BuckyOS : le bureau, l’Agent personnel, AI Workspace, HomeStation, Agent Browser, Fichiers, Centre IA et l’affichage sur téléphone](doc/images/readme-tour.fr.gif)

**[Télécharger BuckyOS pour Windows et Mac](https://buckyos.ai/download/)** · [Guide d’utilisation](https://buckyos.ai/guide/) (en anglais) · [Compiler depuis les sources](#démarrage-rapide)

Le code source actuel vise **Beta2.2 / 0.7.1**. À partir de la 0.7.0, première version publique, la mise à jour se fait en installant la nouvelle version par-dessus l’ancienne. Les préversions antérieures à la 0.7.0 doivent d’abord être désinstallées.

## Les fonctionnalités en images

Les captures ci-dessous proviennent d’une Zone en fonctionnement, avec des données d’exemple. Elles montrent l’interface en anglais ; l’interface existe aussi en français.

### Agent personnel

![L’Agent personnel : une conversation qui lance une tâche, une carte de question, le plan livré, objectifs et skills, mémoire et sessions, et le navigateur de l’Agent](doc/images/readme-agent.fr.gif)

Vous créez votre propre Agent à partir du modèle intégré Jarvis, puis vous lui parlez dans MessageHub.

- **Demandez avec vos mots.** Quand l’Agent ne peut pas décider à votre place, il vous pose la question dans une carte, à laquelle vous répondez d’un clic. Il fait ensuite le travail et vous renvoie le résultat avec ses fichiers.
- **Les Goals continuent de tourner.** Un Goal est une chose dont l’Agent s’occupe dans la durée, par exemple garder vos sources de lecture à jour. Il vérifie chaque Goal selon un horaire.
- **Skills et mémoire.** Les skills sont des manuels en texte brut qui apprennent à l’Agent un type de tâche. L’Agent retient aussi ce qu’il apprend sur vous et sur votre travail, et vous pouvez consulter cette mémoire.
- **Son propre navigateur.** Dans Agent Browser, l’Agent lit les sites que vous suivez et effectue des tâches sur des pages web. Vous pouvez y ouvrir une page vous-même, puis la lui confier.

### AI Workspace

![AI Workspace : le choix d’un modèle, un canevas d’analyse d’activité, et un bloc de vœu avec les tableaux, le graphique et la synthèse qu’il a produits](doc/images/readme-workspace.fr.gif)

Un espace de travail est un canevas que vous modifiez avec votre Agent : tableaux, texte enrichi, graphiques, cartes mentales, listes de tâches. Écrivez ce que vous voulez dans un bloc de vœu : l’Agent transforme cette phrase en un programme qui remplit les résultats et peut être relancé quand les données changent. Des modèles servent de point de départ : analyse trimestrielle d’activité, voyage d’équipe, lecture longue, court-métrage, etc. Pour le fonctionnement, voir [AiWorkspace](doc/fr/aiworkspace.md).

### Fichiers, HomeStation et messages

![Fichiers avec un dossier de documents, l’aperçu d’un PDF et un dossier de photos, puis le fil HomeStation](doc/images/readme-zone.fr.gif)

- **Fichiers et Aperçu.** Documents, photos et médias restent sur votre propre machine. Parcourez-les depuis n’importe quel appareil, prévisualisez-les dans le bureau et partagez-les par un lien.
- **HomeStation.** Votre page personnelle et votre fil. Publiez depuis votre propre Zone, suivez des personnes d’autres Zones ainsi que des flux RSS et des sites web, et lisez les articles que votre Agent collecte.
- **MessageHub et Mon réseau.** Échangez des messages avec des personnes et des Agents, et gérez vos contacts, vos amis et vos groupes.

### Centre IA et Paramètres

![Le routage, les fournisseurs et la consommation dans le Centre IA, puis les pages Stockage et Apparence des Paramètres](doc/images/readme-control.fr.gif)

- **Centre IA (AI Center).** Connectez les fournisseurs de modèles de votre choix, ou exécutez des modèles locaux sur votre propre matériel. Décidez quel modèle traite chaque type de travail : discussion, planification, code, rédaction. Chaque appel de modèle est enregistré, avec son auteur et son coût.
- **Paramètres.** Voyez ce que chaque application conserve pour vous, réglez la confidentialité et les permissions de fichiers, et choisissez le thème, la langue et le fond d’écran.

## Documentation

| | |
| --- | --- |
| [Architecture](doc/fr/README.md) (`doc/`) | Comment BuckyOS est conçu : la couche protocole, le noyau, les services de cadre, les applications et l’AI OS. Commencez par la [présentation](doc/fr/overview.md). |
| [Documentation développeur](sdk/fr/README.md) (`sdk/`) | Pour les développeurs tiers : [BuckyOS en bref](sdk/fr/buckyos-in-brief.md), [mettre en place l’environnement de développement](sdk/fr/dev-environment.md), [choisir un type d’application](sdk/fr/app-types.md) et [déploiement et exploitation](sdk/fr/enterprise/README.md). |

Les deux sont rédigées d’abord en chinois, puis traduites en anglais et en français ; un article pas encore traduit est signalé *en chinois uniquement* dans sa page d’index. Les documents de conception interne de chaque module se trouvent dans [`design/`](design/README.md) (en chinois, parfois en retard sur le code) ; les règles de contribution sont dans [`harness/`](harness/README.md) et [`AGENTS.md`](AGENTS.md).

## Contenu de Beta2.2

- **Desktop web et panneau de configuration** : un bureau partagé avec fenêtres d’application, Réglages, Utilisateurs et Agents, AI Center, Task Center et gestion des applications.
- **FileBrowser et Preview** : navigation et aperçu de fichiers intégrés. FileBrowser s’appuie sur `nfs-server` pour les opérations sur les fichiers ; les copies en arrière-plan passent par Task Manager.
- **MessageHub et Message Center** : une messagerie intégrée adossée à `msg-center`, avec historique des conversations, pièces jointes, état de lecture, et archivage, restauration ou suppression des sessions. Le service fournit des boîtes aux lettres fondées sur les DID, des contacts, des groupes auto-hébergés, la messagerie native et un tunnel Telegram. Mon réseau gère les contacts, les amis et les groupes.
- **HomeStation** : la page personnelle et le fil de chaque utilisateur, adossés à `homestation`. Les utilisateurs publient du contenu et suivent des éditeurs d’autres Zones, des flux RSS et des sites web ; ce qui arrive est filtré en une liste de lecture.
- **OpenDAN et Jarvis** : OpenDAN est le runtime d’Agents écrit en Rust ; il prend en charge des classes de session et des boucles de comportement configurables, des outils de mémoire et d’espace de travail, le routage des messages et des événements, les tâches déléguées et les demandes d’intervention humaine. Les Agents poursuivent des Goals selon un horaire et apprennent des types de tâches grâce aux skills, des manuels en texte brut. Jarvis est le modèle d’Agent intégré, livré comme application `.pikg` versionnée ; ses prompts, comportements et traductions se trouvent dans [`src/apps/jarvis_agent/agent`](src/apps/jarvis_agent/agent).
- **Agent Browser** : un navigateur piloté par l’Agent, avec une application du bureau où le propriétaire ouvre des pages, confie des tâches et gère les sources de lecture qui alimentent HomeStation.
- **AI Workspace** : le service `aiworkspace` et son application du bureau, un espace de travail structuré que les personnes et les Agents modifient ensemble, avec blocs de vœu, modèles et paquets d’extension ; voir [AiWorkspace](doc/fr/aiworkspace.md).
- **AI Compute Center (AICC)** : gestion des fournisseurs et des modèles, routage des modèles logiques, journal d’utilisation, et adaptateurs pour les capacités texte et média. `local-models` exécute des modèles sur le matériel de la Zone. AI Center expose ces réglages dans le bureau.
- **Workflow et Task Manager** : définitions et exécutions de workflows, tâches planifiées, suivi et contrôle des tâches, et approbation ou intervention humaine. Workflow et OpenDAN s’intègrent à Task Manager et à `kevent` pour échanger l’état des tâches.
- **Distribution des applications, SDK et CLI** : paquets `.pikg`, plans d’installation validés, instances d’application par utilisateur et routage par la passerelle ; voir les [types d’application](sdk/fr/app-types.md). Le SDK TypeScript et la CLI `buckyos` sont construits ensemble et livrés avec le système ; les services Rust utilisent `buckyos-api`.
- **Infrastructure système** : `system-config`, l’ordonnanceur et `node-daemon` gèrent l’état cible et le déploiement ; `verify-hub` et le RBAC assurent la connexion et les autorisations. `kmsg` et `kevent` fournissent la messagerie et la notification d’événements, tandis que `repo-service` et le stockage d’objets nommés servent à la distribution de contenu.
- **Processus de développement** : chaînes de construction et d’empaquetage par plateforme, tests de vérification en développement (DV) et guide du contributeur dans [`harness/`](harness/README.md).

### Limites actuelles et travaux en cours

Beta2.2 est encore en cours de finition. La présence d’un service ou d’une interface ne signifie pas que toutes les capacités prévues sont terminées :

- Le service Workflow garde pour l’instant les définitions, les exécutions et son stockage d’objets en mémoire. Les définitions planifiées sont recopiées dans Task Manager, mais la reprise durable des workflows et le chemin `func::*` vers l’ordonnanceur restent à faire.
- L’ordonnanceur prend en charge FunctionObject/Thunk, mais son cœur contient encore OPTask. Le remplacement prévu par Function Instance n’est pas terminé.
- Telegram est le tunnel de messagerie externe implémenté dans ce dépôt. Lark et les autres canaux externes viendront plus tard.

**Les issues et les pull requests sont les bienvenues. Aidez-nous à construire la prochaine génération de systèmes d’exploitation IA personnels.**

## Démarrage rapide

Nous recommandons de développer la version Windows sous Windows. Si vous travaillez sous Linux x64, vous pouvez aussi compiler la version Lite pour Windows x64 et tester l’archive ZIP dans une machine virtuelle Windows. Depuis la racine du dépôt, lancez `uv run src/tools/windows_dev/build.py --help` pour voir les options.

Le chemin le plus court vers une Zone de développement locale sous macOS ou Linux. Les prérequis, Windows, les autres configurations et le détail de chaque étape se trouvent dans [Mettre en place l’environnement de développement](sdk/fr/dev-environment.md).

```bash
# Cloner les dépôts côte à côte (branche main)
git clone --branch main https://github.com/buckyos/buckyos.git
git clone --branch main https://github.com/buckyos/cyfs-gateway.git
cd buckyos
python3 devenv.py            # installe Rust, Node.js/pnpm, Deno, uv, Docker et les autres dépendances de construction
```

`devenv.py` installe uv et Deno dans votre répertoire personnel, et le terminal où il a tourné ne les trouve pas encore. Ouvrez un nouveau terminal, placez-vous dans le répertoire qui contient les deux dépôts, puis continuez :

```bash
# Construire et installer cyfs-gateway
cd cyfs-gateway/src
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-build
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-install --app=cyfs-gateway

# Construire BuckyOS
cd ../../buckyos/src
uv run buckyos-build.py

# Récupérer l’image de travail dans laquelle tournent les Agents et les applications script ; BuckyOS ne la télécharge jamais (sur ARM64 : latest-aarch64)
sudo docker pull paios/aios:latest-amd64

# Installer et démarrer une Zone de développement préconfigurée
uv run start.py --all
uv run check.py --wait 60
```

`start.py --all` est une installation neuve : il supprime puis régénère la configuration, les identités, les journaux et les caches. Les données utilisateur de `data/` et `storage/` sont conservées, sauf si vous ajoutez `--wipe-data`. Ensuite, utilisez simplement `uv run start.py` pour installer le nouveau résultat de construction et redémarrer. La Zone de développement est `test.buckyos.io`, avec le propriétaire `devtest` ; le [guide de l’environnement de développement](sdk/fr/dev-environment.md) explique comment l’ouvrir et s’y connecter.

Sur un Mac, démarrez Docker Desktop et lancez `docker pull` sans `sudo`. Sur un Mac sans environnement d’exécution de conteneurs, sautez ce téléchargement et ajoutez `--edition lite` à `start.py --all`. L’édition Lite n’exécute aucun conteneur : elle n’installe que des applications web statiques et des applications script Deno.

## La vision de BuckyOS

- `Internet is BuckyOS` : bâtir un nouvel écosystème de dApps sur une infrastructure décentralisée, et donc nécessairement open source. Les applications deviennent plus interconnectées, plus modulaires et mieux adaptées à l’IA. Cela doit permettre des applications d’un ordre de grandeur plus complexes qu’aujourd’hui, tout en réduisant aussi d’un ordre de grandeur les coûts de développement et d’exploitation. (Un gain de productivité de 100x.)
- L’infrastructure d’Internet ne doit pas être contrôlée par des entreprises. Une infrastructure décentralisée peut supprimer les taxes de plateforme et les règles de plateforme injustes. Grâce à une propriété fondée sur des tokens, la plateforme de base peut appartenir conjointement aux développeurs, aux évangélistes, aux utilisateurs et aux investisseurs, qui partagent les revenus et s’accordent ensemble sur des règles plus équitables.
- La logique de `kill app` est d’« utiliser les LLM pour remédier à la rareté du filtrage de l’information ». Générer de l’information avec l’IA est un besoin minoritaire ; la filtrer avec l’IA est un besoin universel. L’IA peut appliquer le bon sens pour aider les utilisateurs à filtrer ce qu’ils reçoivent et répondre au problème actuel des bulles de filtres. L’intérêt est évident pour les utilisateurs et l’effet sur la société est positif. Pour l’industrie de l’IA, le réseau sémantique formé en reliant la KnowledgeBase de chaque utilisateur par CYFS peut aussi aider les LLM à produire de meilleurs résultats à partir d’informations exactes et à jour.

## La prochaine génération de la GPL : un nouveau modèle de collaboration open source

« Les organisations open source ont une longue histoire et des réalisations remarquables. La pratique a montré qu’on peut écrire un meilleur code uniquement par la collaboration dans le monde virtuel. Nous pensons que le développement logiciel se prête particulièrement bien au modèle de la DAO. Nous appelons SourceDAO ce type de DAO, où des organisations décentralisées développent ensemble des logiciels. » — extrait du livre blanc CodeDAO ([https://www.codedao.ai](https://www.codedao.ai))

La communauté open source de BuckyOS fonctionne comme une DAO. Notre objectif est de résoudre le problème des contributeurs open source qui donnent sans retour, ou qui sont tout simplement exploités :

- Le minage par le code : améliorer la qualité des versions grâce à des incitations alignées
- Un mécanisme viral à la manière de la GPL : créer une communauté d’intérêts entre les acteurs en amont et en aval
- Le partage automatique des revenus par contrats intelligents : les contributeurs des bibliothèques fondamentales qui font tourner le monde doivent recevoir un revenu stable et durable, parce qu’ils l’ont mérité

Du point de vue de la gouvernance, une propriété unifiée par tokens et des intérêts alignés aident utilisateurs et développeurs à prendre des décisions rationnelles sur la base d’un consensus partagé. Même les désaccords restent des désaccords au sein d’une même communauté.

`Ouvert, transparent, libre d’entrer et de sortir, orienté résultats`

SourceDAO est le contrat intelligent de DAO open source construit sur ces idées. Pour en savoir plus, consultez [https://dao.buckyos.org/](https://dao.buckyos.org/).

## Plan de versions préliminaire

#### 2024

- **0.1 Demo :** 2,5 % (terminée en juin 2024)
- **0.2 PoC :** 2,5 % (terminée en septembre 2024)
- **0.3 Alpha1 :** 2,5 % (terminée en décembre 2024)

#### 2025

- **0.4 Alpha2 :** 2,5 % (terminée en mars 2025)
- **0.4.1 Alpha3 :** 2,5 % (terminée en septembre 2025)
- **0.5.1 Beta1 :** 4 % (terminée en décembre 2025)

#### 2026

- **0.6.0 Beta2 :** 4 % (terminée en avril 2026)
- **0.7.0 Beta2.2 :** 7,5 % (terminée en décembre 2026)

#### 2027

- **0.8.0 Beta3 :** 2,5 % (version du noyau distribué complet, prévue pour la fin du premier trimestre 2027)

L’objectif de **0.8.0 / Beta3** est de livrer le noyau distribué complet. Le développement a repris fin 2026, avec un calendrier de trois mois. Les travaux pour cette version portent sur l’intégration du stockage distribué, la sauvegarde et la restauration, la fiabilité des données et l’auto-réparation du système.

## Licence

Le code propre de BuckyOS est distribué sous la GNU Affero General Public License, version 3 uniquement (`AGPL-3.0-only`) ; voir [LICENSE](LICENSE). Les dépôts publics associés, dont buckyos-base, cyfs-ndn, cyfs-gateway, WebSDK et les outils de développement et d’installation, distribuent leur propre code sous Apache-2.0. Les composants tiers conservent leurs propres licences et avis ; voir [NOTICE](NOTICE).

Lorsque vous distribuez des binaires, fournissez les sources correspondantes et les éléments de construction exigés par les licences applicables. Les versions modifiées de BuckyOS accessibles par le réseau doivent proposer leurs sources correspondantes, comme l’exige la section 13 de l’AGPLv3. Voir [licences et éléments de distribution](doc/fr/licensing.md) pour l’organisation des paquets de distribution et les archives de sources des outils d’extension.

SourceDAO décrit la gouvernance de la communauté ; les dons de tokens ne sont pas une condition de la licence AGPL.
