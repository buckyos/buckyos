<!-- source: doc/zh_CN/glossary.md blob: f7137bc762dc62d5a1b92adf55923283efb5e2d0 -->
# Glossaire

Ce tableau liste les termes qui reviennent souvent dans la documentation de BuckyOS et la façon dont ils s’écrivent dans les documents anglais et français. Les traductions suivent ce tableau ; un lecteur qui rencontre un terme inconnu peut aussi le chercher ici.

Conventions d’écriture :

- Les noms propres (Zone, OOD, SN, DID, kRPC, etc.) restent tels quels dans toutes les langues : ils ne sont ni traduits ni changés de casse.
- Les noms de services, les noms de commandes, les clés de configuration et les chemins s’écrivent toujours exactement comme dans le code, en format code, et ne sont pas traduits.
- La première fois qu’une abréviation anglaise apparaît dans un article, elle est suivie une fois de sa forme complète. Les originaux chinois comme les traductions le font.

## Système et déploiement

| Français | 中文 | English | Description |
| --- | --- | --- | --- |
| Zone | Zone | Zone | Le cloud logique que possède l’utilisateur : un ensemble d’appareils appartenant au même propriétaire, et le périmètre de base que BuckyOS gère et ordonnance. Ne se traduit pas par « région » ni « cluster » (区域, 集群) |
| nœud | 节点 | node | Un appareil d’une Zone |
| OOD (Owner Online Device) | OOD（Owner Online Device） | OOD (Owner Online Device) | Nœud qui héberge les services centraux comme system-config et scheduler. Aujourd’hui, une Zone a 1 OOD ; une Zone à haute disponibilité composée de 2n+1 OOD est prévue |
| ZoneGateway | ZoneGateway | ZoneGateway | Le point d’entrée de la Zone depuis l’extérieur : accès public, terminaison TLS, routage par sous-domaine |
| NodeGateway | NodeGateway | NodeGateway | La passerelle locale de chaque nœud, c’est-à-dire le cyfs-gateway de la machine ; son point d’entrée unique est `127.0.0.1:3180` |
| SN (Super Node) | SN（Super Node） | SN (Super Node) | Nœud d’assistance sur l’Internet public, qui fournit aux Zones le DDNS, les défis de certificat et le relais |
| propriétaire | 所有者 | owner | La personne à qui appartient la Zone, qui est aussi le premier utilisateur, créé lors de l’activation |
| activation | 激活 | activation | Le processus par lequel un nœud BuckyOS fraîchement installé est lié pour la première fois à son propriétaire, à son identité et à son nom de domaine |
| page d’activation | 激活页 | activation page | La page web ouverte pendant l’activation (`node_active`) |
| mode d’accès | 接入方式 | access mode | Le choix, fait à l’activation, de la manière dont on atteint le nœud depuis l’extérieur : relais SN, redirection de ports, IP publique dynamique, IP publique fixe |
| code d’invitation | 邀请码 | invitation code | Le code saisi lors de l’inscription d’un compte sur le SN |
| hébergement de domaine | 域名托管 | domain hosting | Qui gère le DNS quand on utilise son propre nom de domaine : géré par le SN, API DNS ou gestion manuelle |
| certificat personnel | 自备证书 | custom certificate | Certificat TLS que l’on achète et envoie soi-même quand on utilise son propre nom de domaine |
| activation hors ligne | 离线激活 | offline activation | Activation réalisée sur le serveur avec `buckyos provision activate`, sans passer par le SN |
| phrase de récupération | 助记词 | recovery phrase | Suite de mots générée à la création de l’identité du propriétaire ; c’est le seul moyen de récupérer la clé privée du propriétaire |
| amorçage | 启动引导 | boot | Le processus qui mène un nœud de son démarrage jusqu’à sa connexion à la Zone |
| BuckyOS (édition standard) | 标准版 | BuckyOS (Standard Edition) | L’édition préinstallée en usine par les fabricants de matériel, destinée aux particuliers et aux familles. « BuckyOS » sans suffixe désigne cette édition |
| BuckyOS Enterprise | 企业版 | BuckyOS Enterprise | L’édition multi-utilisateur que des intégrateurs de systèmes déploient pour des organisations ; son noyau est le même que celui de l’édition standard |
| BuckyOS Desktop | BuckyOS Desktop | BuckyOS Desktop | L’application de bureau installée sur Mac ou Windows ; c’est toujours une Zone à un seul nœud |
| Desktop (interface web) | Desktop（WebUI） | Desktop (web UI) | Le bureau BuckyOS ouvert dans un navigateur, qui sert aussi de panneau de configuration ; code source dans `src/frame/desktop/`. À ne pas confondre avec l’application de bureau de la ligne précédente ; écrire le nom complet quand le contexte n’est pas clair |
| répertoire d’exécution | 运行时目录 | runtime directory | Le répertoire système installé, `$BUCKYOS_ROOT`, par défaut `/opt/buckyos/` |

## Noyau

| Français | 中文 | English | Description |
| --- | --- | --- | --- |
| noyau | 内核 | kernel | Les services et bibliothèques qui doivent fonctionner avant le démarrage de la Zone : system-config, scheduler, node-daemon, verify-hub, etc. |
| service de cadre | 框架服务 | frame service | Service système situé au-dessus du noyau, qui fournit des capacités générales optionnelles ; code source dans `src/frame/` |
| service système | 系统服务 | system service | Terme général pour les services installés avec le système et gérés par lui |
| system-config | system-config | system-config | La source de vérité KV de la Zone. Utilisateurs, appareils, services, autorisations et résultats de l’ordonnancement y sont tous écrits |
| ordonnanceur | 调度器 | scheduler | Lit l’état courant dans system-config, en déduit la configuration de chaque nœud, les informations de service, les autorisations et la configuration des passerelles, puis les réécrit dans system-config |
| spec | 规格 | spec | L’état souhaité d’un service ou d’une application, écrit sous `…/spec` dans system-config et lu par l’ordonnanceur |
| configuration de nœud | 节点配置 | node config | L’état cible que l’ordonnanceur écrit pour chaque nœud, `nodes/<node>/config` ; node-daemon converge vers lui |
| informations de service | 服务信息 | service info | Les informations de découverte de service que l’ordonnanceur génère à partir des instances en vie, `services/<service>/info` |
| mode d’amorçage | 引导模式 | bootstrap mode | Le mode restreint dans lequel se trouve system-config au premier démarrage, avant que les clés de confiance soient prêtes |
| node-daemon | node-daemon | node-daemon | Le processus de convergence de chaque nœud : il lit la configuration de nœud locale et amène le nœud à l’état cible |
| verify-hub | verify-hub | verify-hub | Le service de connexion unifiée et d’émission des jetons de session |
| jeton | 令牌 | token | Chaîne qui prouve une identité ou une autorisation, par exemple un jeton de session ou le jeton d’API d’un fournisseur DNS |
| jeton de session | 会话令牌 | session token | Jeton émis par verify-hub, que les services utilisent pour vérifier l’identité de l’appelant |
| jeton de rafraîchissement | 刷新令牌 | refresh token | Sert à obtenir un nouveau jeton de session ; chaque rafraîchissement donne une nouvelle paire et l’ancienne devient invalide |
| session sudo | sudo 会话 | sudo session | Session de courte durée obtenue en saisissant à nouveau le mot de passe, utilisée pour les opérations sensibles |
| session restreinte | 受限会话 | restricted session | Session qui ne peut appeler que quelques méthodes désignées ; tout le reste est refusé |
| autorisation | 权限 | permission | Permet à un principal d’effectuer une opération sur une ressource ; l’interface française l’écrit autorisation |
| RBAC | RBAC | RBAC | Contrôle d’accès basé sur les rôles. BuckyOS vérifie deux principaux, l’utilisateur et l’application, et ne laisse passer une requête que si les deux sont autorisés |
| kRPC | kRPC | kRPC | Le protocole RPC entre services système ; un service est en général monté sous `/kapi/<service_name>` |
| kevent | kevent | kevent | Le mécanisme de notification d’événements du noyau |
| kmsg | kmsg | kmsg | La file de messages fiable du noyau |
| cyfs-gateway | cyfs-gateway | cyfs-gateway | Le programme de passerelle de BuckyOS, dans un dépôt séparé |
| rtcp | rtcp | rtcp | Protocole de tunnel authentifié par les DID des appareils, implémenté par cyfs-gateway |
| tunnel | 隧道 | tunnel | Connexion de longue durée entre deux appareils, authentifiée dans les deux sens par rtcp ; chaque connexion suivante s’établit par-dessus |
| relais | 中继 | relay | Quand deux appareils ne peuvent pas se connecter directement, la connexion rtcp est relayée par le SN ou la ZoneGateway ; la couche externe reste chiffrée de bout en bout |
| Thunk | Thunk | Thunk | Un calcul qui peut être confié à un nœud pour exécution : une fonction et ses arguments ; l’ordonnanceur décide où il s’exécute |
| instance | 实例 | instance | Un exemplaire d’un service ou d’une application qui tourne sur un nœud |
| converger | 收敛 | converge | Amener pas à pas l’état réel à l’état souhaité |
| Info / Settings / Config / Doc | Info / Settings / Config / Doc | Info / Settings / Config / Doc | Quatre catégories de données : Info, les informations remontées à l’exécution ; Settings, la configuration que l’utilisateur peut régler ; Config, la configuration d’exécution construite par le système, que l’utilisateur ne modifie pas à la main ; Doc, un document en lecture seule, vérifiable, qui a un émetteur |

## Identité, noms et contenu

| Français | 中文 | English | Description |
| --- | --- | --- | --- |
| DID | DID | DID | Identifiant décentralisé. Les plus courants sont le DID du propriétaire, le DID d’appareil, le DID de Zone et le DID d’Agent |
| document DID | DID 文档 | DID Document | Le document obtenu en résolvant un DID, qui contient les clés publiques et les informations de démarrage. Dans le code, `UserConfig` et `DeviceConfig` sont le plus souvent des documents DID |
| BNS | BNS | BNS | Le système de noms décentralisé de BuckyOS |
| résolveur | 解析器 | resolver | Le composant qui résout un DID en document DID ; il y en a un côté client et un dans la Zone |
| objet nommé | 命名对象 | named object | Objet immuable identifié par le hachage de son contenu |
| identifiant d’objet (ObjId) | 对象 ID | object ID (ObjId) | L’identifiant d’un objet nommé, calculé à partir de son contenu ; il se vérifie sans accès au réseau |
| NamedStore | NamedStore | NamedStore | Le stockage qui conserve les objets nommés par identifiant d’objet (`named_store` dans le code). C’est un nom de composant : on écrit NamedStore dans toutes les langues, pas « named store » |
| pin | pin | pin | Marque de conservation dans NamedStore qui empêche qu’un objet soit récupéré par le nettoyage |
| bucket | 应用对象桶 | bucket | L’espace de noms où une application range ses objets ; il détermine aussi combien de temps ils sont conservés |
| Content Network | Content Network | Content Network | Le réseau où le contenu est publié, référencé, consommé et attribué |
| flux de publication | 发表流 | feed | La suite des contenus qu’un principal publie publiquement dans HomeStation |
| curateur | 收录者 | curator | Celui qui rassemble et organise le contenu des autres, par exemple HomeStation en mode curateur. L’interface de HomeStation l’appelle Collecteur (Collector dans l’interface anglaise) |
| Chunk | Chunk | Chunk | Bloc de données adressé par le hachage de son contenu ; les gros fichiers sont découpés en plusieurs Chunks. Prend une majuscule comme type d’objet ; les tournures courantes comme « chunk par chunk » s’écrivent en minuscules |
| CYFS | CYFS | CYFS | Le protocole de réseau de contenu de BuckyOS |
| Internet libre | 自由互联网 | Free Internet | « Libre » au sens du logiciel libre de GNU : une personne ordinaire peut posséder son identité, ses services et ses données sans dépendre des plateformes |

## Applications et empaquetage

| Français | 中文 | English | Description |
| --- | --- | --- | --- |
| application | 应用 | app | Programme en mode utilisateur qui s’exécute dans une Zone. Son identifiant est l’AppId |
| instance d’application | 应用实例 | app instance | L’exemplaire d’une application propre à un utilisateur. Son identifiant est l’AppInstanceId |
| clé d’instance | 实例键 | instance key | Hachage calculé à partir de l’AppId et du propriétaire, utilisé pour le répertoire de journaux de l’instance d’application et les noms de volumes Docker |
| plan d’installation | 安装计划 | install plan | Plan immuable, avec une empreinte, généré avant l’installation ; il liste ce qui sera installé et les autorisations demandées |
| niveau de risque | 风险等级 | risk level | Niveau calculé à partir de la signature, de la provenance et du contenu ; il décide qui peut installer et s’il faut saisir à nouveau le mot de passe |
| paramètres d’installation | 安装参数 | install parameters | Les choix fixés à l’installation, comme les montages et les autorisations ; avec l’AppDoc, ils forment la configuration d’exécution de l’application |
| index d’application | 应用序号 | app index | Numéro attribué à l’installation, qui détermine les ports de l’instance d’application |
| disponibilité de l’application (Desktop : « Qui peut l’utiliser ? ») | 访问范围、应用可用性 | app availability (Desktop: “Who can use it”) | Qui peut se connecter à une instance d’application : le propriétaire, toujours ; les autres utilisateurs, selon des règles par utilisateur, par groupe et pour les invités ; sans règle, l’accès est refusé par défaut |
| PIKG | PIKG | PIKG | Le format de paquet de BuckyOS, les fichiers `.pikg` |
| AppDoc | AppDoc | AppDoc | Le document de métadonnées d’une application, signé par l’éditeur |
| application web statique | 静态网页应用 | static web app | Application faite uniquement de pages web statiques, sans processus backend |
| application de script | 脚本应用 | script host app | Application exécutée par un runtime de script fourni par le système |
| mode conteneur, mode natif | 容器模式、原生模式 | container mode, native mode | Les deux façons dont s’exécute une application de script : dans un conteneur si le nœud a un runtime de conteneurs, sinon avec le Deno fourni par le nœud |
| édition Lite | Lite 版 | Lite edition | BuckyOS sans runtime de conteneurs ; on ne peut y installer que des applications web statiques et des applications de script en mode natif |
| assertion de connexion | 登录断言 | login assertion | Un JWT (`BUCKYOS_APP_TOKEN`) que le nœud émet pour une application ; l’application l’échange auprès de verify-hub contre un jeton de session |
| groupe auto-hébergé | 自托管群 | self-host group | Groupe hébergé par la Zone de son propriétaire ; il peut porter des extensions d’application |
| session de groupe | 群会话 | group session | Une session de discussion sur un sujet dans un groupe auto-hébergé ; à ne pas confondre avec une session d’Agent |
| invité | 访客 | guest | Visiteur sans compte dans cette Zone, venu sur invitation ou de façon anonyme |
| outils d’extension | 扩展工具 | extension tools | Les outils d’un nœud comme ffmpeg, pandoc et python3, installés par le système |
| paquet d’outils d’extension | 扩展工具包 | extension tool package | Paquet qui fournit des outils d’extension ; son type est `ext_tools` |
| environnement de développement | 开发环境 | development environment | Environnement qui compile, installe et exécute BuckyOS sur la machine locale |
| environnement DV | DV 环境 | DV environment | Une Zone réelle utilisée pour la vérification de conception (Design Verification) |

## AI OS

| Français | 中文 | English | Description |
| --- | --- | --- | --- |
| AI OS | AI OS | AI OS | La partie de BuckyOS qui fait des Agents des citoyens de première classe : le runtime d’Agents, AICC, les outils d’Agent, AiWorkspace et le réseau d’Agents |
| OpenDAN | OpenDAN | OpenDAN | L’infrastructure de runtime d’Agents de BuckyOS |
| Agent | Agent | Agent | Agent intelligent doté de son propre DID, chargé et exécuté par OpenDAN. Ne se traduit pas par « mandataire » (代理) |
| Agent principal | 主 Agent | main Agent | L’Agent avec lequel l’utilisateur discute par défaut |
| modèle d’Agent | Agent 模板 | Agent template | Le modèle de système de fichiers racine utilisé pour créer un Agent, par exemple Jarvis |
| Jarvis | Jarvis | Jarvis | Le modèle d’Agent intégré au système |
| session d’Agent (session) | Agent Session（会话） | Agent Session (session) | L’unité d’exécution dans laquelle un Agent traite une affaire ; l’équivalent d’un processus dans l’AI OS |
| session d’interface | UI 会话 | UI session | Session qui dialogue avec l’utilisateur |
| session de travail | 工作会话 | work session | Session créée pour accomplir un travail précis |
| tour | Turn | turn | L’unité de travail d’une session : elle part d’un lot d’entrées, passe par un certain nombre de raisonnements et d’appels d’outils, et se termine en livrant un résultat ou en aboutissant à une issue claire |
| sous-session | 子会话 | sub session | Session créée par une autre session ; son résultat revient comme entrée à la session parente |
| pilotage, bail de pilotage | 推进、推进权租约 | drive, drive lease | Le pilotage est le seul point d’entrée pour faire avancer une session d’un pas ; à un instant donné, seule la partie qui détient le bail de pilotage peut piloter une session donnée |
| journal de travail | 工作日志 | worklog | Le registre d’exécution qu’une session tient tour par tour (`worklog.jsonl`) |
| environnement d’exécution | 执行环境 | execution environment | L’endroit où s’exécutent les commandes d’une session : l’environnement d’exécution privé de l’Agent, ou un nœud que son propriétaire a ouvert à l’Agent. Dans le code et les commandes, il s’appelle runtime (par exemple `xagent runtime`) |
| racine d’Agent (AgentRoot) | Agent 根目录 | AgentRoot | Le répertoire persistant de l’Agent, `data/home/<propriétaire>/agents/<agent_id>/` |
| comportement | Behavior | behavior | Configuration qui décide comment une session raisonne à une étape donnée |
| objectif | Goal | Goal | Objectif à long terme, que des scripts de vérification et des tâches font avancer en continu |
| compétence | skill（手册） | skill | Manuel en texte brut qui permet à un Agent de mener un type de tâche : `SKILL.md` et `references/` |
| compétence de commande | cmd skill | cmd skill | Manuel de commandes pour un type de tâche, situé dans `cmd_skills/` |
| niveau de référence (baseline) | 环境基线 | baseline | Ensemble de commandes standard qu’un environnement d’exécution garantit de fournir ; le champ `baseline` d’un manuel déclare le niveau de référence qu’il exige |
| xllm | xllm | xllm | La couche de BuckyOS pour les appels aux LLM et la construction du contexte |
| contexte LLM | LLM Context | LLM context | Une exécution bornée d’un modèle : raisonner, appeler des outils, raisonner encore ; elle peut être suspendue et reprise à partir d’un instantané. L’hôte construit son entrée à partir de templates et de données |
| template de prompt | 提示词模板 | prompt template | Template que l’hôte utilise pour construire l’entrée du modèle ; en français, on n’emploie pas « modèle », pour éviter la confusion avec les modèles d’IA et les modèles d’Agent |
| AICC (AI Compute Center) | AICC（AI Compute Center） | AICC (AI Compute Center) | Le point d’entrée unique de la Zone pour les appels à l’IA : routage des modèles, fournisseurs, facturation |
| fournisseur | Provider | provider | Celui qui fournit les appels de modèles ; ce peut être un service cloud ou un modèle local |
| cas d’usage | 用途 | usecase | Modèle logique configuré dans AICC pour un usage comme la conversation ou la génération d’images ; les appelants appellent par cas d’usage. L’interface du Centre IA les appelle Cas d’usage (Usecases dans l’interface anglaise) |
| crédits IA | AI 积分 | AI credits | L’unité de mesure de la consommation d’IA dans une Zone |
| outils d’Agent | Agent 工具 | Agent tools | Les commandes et programmes qu’un Agent peut exécuter |
| réseau d’Agents | Agent 网络 | Agent Network | Le réseau où les Agents se découvrent, communiquent entre eux et règlent leurs échanges |
| AiWorkspace (espace de travail IA) | AiWorkspace（AI 工作区） | AiWorkspace (AI workspace) | Espace de travail structuré que des personnes et des Agents modifient ensemble. Abrégé aiws dans le code |
| canevas | 画布 | canvas | Une page d’un espace de travail (appelée Surface dans le code) ; soit un canevas libre, soit une page en flux |
| bloc | Block | Block | Une unité visible d’un canevas (appelée Cell dans le code) ; elle conserve le moteur de rendu, les liaisons, la configuration et la position, sans copier les données |
| commit | 提交 | commit | Un ensemble de modifications qui prennent effet de façon atomique. Les modifications d’un espace de travail par des personnes, des Agents ou des programmes sont toutes écrites sous forme de commits |
| contrôle | 控件 | control | Élément d’interface qu’on peut installer et combiner dans un espace de travail |
| bibliothèque de contrôles | 控件库 | control library | Les paquets de contrôles installés et les contrôles enregistrés propres à chaque utilisateur ; les espaces de travail y puisent leurs contrôles |
| groupe logique | 逻辑组 | logical group | Principal d’autorisation défini dans un espace de travail ; ses membres peuvent être des utilisateurs, des groupes d’utilisateurs, des contacts portant une étiquette, etc. |
| source de données | 数据源 | data source | Données en lecture seule récupérées à l’extérieur, que seul un rafraîchissement peut écrire |
| bloc de vœu | 许愿格 | wish block | Case d’un espace de travail où l’on écrit une demande ; un exécutant la réalise et y réécrit le résultat |
| macro | 宏 | macro | Programme JavaScript généré à l’étape de codage d’un bloc de vœu ; chaque exécution suivante n’exécute que lui |
| initiateur | 发起者 | initiator | La personne qui déclenche l’exécution d’un bloc de vœu ; les frais d’IA sont imputés à son compte |
| exécutant | 执行者 | executor | Celui qui accomplit une étape d’un bloc de vœu : le navigateur de l’initiateur (local) ou son Agent (hébergé) |
| fraîcheur | 新鲜度 | freshness | Indique si le résultat d’un bloc de vœu est périmé par rapport aux entrées sur lesquelles il repose |
| modèle | 模板 | template | Espace de travail ou canevas réutilisable |
| HomeStation | HomeStation | HomeStation | La page personnelle et le fil d’actualité des utilisateurs et des Agents |
| notification système | 系统通知 | system notification | Une affaire qu’une application ou un Agent confie à l’utilisateur par msg-center ; elle a un état et n’entre pas dans les conversations |
| MessageHub | MessageHub | MessageHub | Le centre de messages : discussions privées, discussions de groupe et notifications |

## Termes de la documentation

| Français | 中文 | English | Description |
| --- | --- | --- | --- |
| Prévu | 规划 | Planned | Signale un contenu qui n’est pas encore implémenté. S’écrit sous forme de bloc de citation commençant par `> **Prévu :**`, ou « (prévu) » à la fin d’un titre |
| partiellement implémenté | 部分实现 | partly implemented | Signale un contenu qui n’est implémenté qu’en partie. S’écrit sous forme de bloc de citation commençant par `> **Prévu (partiellement implémenté) :**` |
| Implémentation | 对应实现 | Implementation | Section de fin d’article, intitulée `## Implémentation` : les chemins du code source de ce que l’article décrit |
| Pour aller plus loin | 深入阅读 | Further reading | Section de fin d’article, intitulée `## Pour aller plus loin` : les documents de conception internes associés, qui sont en chinois |
| Chinese only | 仅中文 | Chinese only | Mention placée en fin de ligne, dans une page de sommaire, pour un article qui n’a pas encore de traduction dans cette langue ; la ligne renvoie à l’original chinois |

## Implémentation

- La section « 常用术语与领域知识 » (termes courants et connaissances du domaine) de `AGENTS.md`
- `src/kernel/buckyos-api/src/app_schema.rs` : définitions partagées de App, AppInstance et Agent
