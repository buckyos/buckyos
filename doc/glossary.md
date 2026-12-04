<!-- source: doc/zh_CN/glossary.md blob: f7137bc762dc62d5a1b92adf55923283efb5e2d0 -->
# Glossary

This table lists the terms that recur in the BuckyOS documentation and how they are written in the English and French documents. Translations follow this table; readers who come across an unfamiliar term can also look it up here.

Writing conventions:

- Proper nouns (Zone, OOD, SN, DID, kRPC and so on) stay as they are in every language: they are not translated and their capitalization is not changed.
- Service names, command names, config keys and paths are always written exactly as in the code, in code format, and are not translated.
- The first time an English abbreviation appears in an article, it is followed once by its full form. The Chinese originals and the translations both do this.

## System and deployment

| English | 中文 | Français | Description |
| --- | --- | --- | --- |
| Zone | Zone | Zone | A logical cloud owned by the user: a set of devices that belong to the same owner, and the basic scope that BuckyOS manages and schedules. Not translated as “region” or “cluster” (区域, 集群) |
| node | 节点 | nœud | A device in a Zone |
| OOD (Owner Online Device) | OOD（Owner Online Device） | OOD (Owner Online Device) | A node that runs core services such as system-config and scheduler. Today a Zone has 1 OOD; a high-availability Zone made of 2n+1 OODs is planned |
| ZoneGateway | ZoneGateway | ZoneGateway | The Zone's entry point from outside: public access, TLS termination, routing by subdomain |
| NodeGateway | NodeGateway | NodeGateway | The local gateway on each node, which is the node's own cyfs-gateway; its single entry point is `127.0.0.1:3180` |
| SN (Super Node) | SN（Super Node） | SN (Super Node) | A helper node on the public Internet that provides DDNS, certificate challenges and relay for Zones |
| owner | 所有者 | propriétaire | The person who owns the Zone, and also the first user, created during activation |
| activation | 激活 | activation | The process in which a newly installed BuckyOS node is bound for the first time to its owner, identity and domain name |
| activation page | 激活页 | page d’activation | The web page opened for activation (`node_active`) |
| access mode | 接入方式 | mode d’accès | The choice, made during activation, of how the node is reached from outside: SN relay, port mapping, dynamic public IP, fixed public IP |
| invitation code | 邀请码 | code d’invitation | The code entered when registering an account on the SN |
| domain hosting | 域名托管 | hébergement de domaine | Who manages DNS when you use your own domain name: managed by the SN, DNS API, or manual management |
| custom certificate | 自备证书 | certificat personnel | A TLS certificate that you buy yourself and upload when you use your own domain name |
| offline activation | 离线激活 | activation hors ligne | Activation completed on the server with `buckyos provision activate`, without going through the SN |
| recovery phrase | 助记词 | phrase de récupération | A set of words generated when the owner identity is created; the only way to recover the owner's private key |
| boot | 启动引导 | amorçage | The process from a node's startup until it is connected to the Zone |
| BuckyOS (Standard Edition) | 标准版 | BuckyOS (édition standard) | The edition preinstalled by hardware vendors, for individuals and families. “BuckyOS” with no suffix means this edition |
| BuckyOS Enterprise | 企业版 | BuckyOS Enterprise | The multi-user edition that system integrators deploy for organizations; its kernel is the same as the Standard Edition's |
| BuckyOS Desktop | BuckyOS Desktop | BuckyOS Desktop | The desktop app installed on Mac or Windows; it is always a single-node Zone |
| Desktop (web UI) | Desktop（WebUI） | Desktop (interface web) | The BuckyOS desktop opened in a browser, which is also the control panel; source in `src/frame/desktop/`. Not the same thing as the desktop app in the previous row; write the full name when the context is unclear |
| runtime directory | 运行时目录 | répertoire d’exécution | The installed system directory `$BUCKYOS_ROOT`, `/opt/buckyos/` by default |

## Kernel

| English | 中文 | Français | Description |
| --- | --- | --- | --- |
| kernel | 内核 | noyau | The services and libraries that must work before the Zone starts: system-config, scheduler, node-daemon, verify-hub and others |
| frame service | 框架服务 | service de cadre | A system service above the kernel that provides optional general-purpose capabilities; source in `src/frame/` |
| system service | 系统服务 | service système | General term for the services installed with the system and managed by it |
| system-config | system-config | system-config | The Zone's KV source of truth. Users, devices, services, permissions and scheduling results are all written here |
| scheduler | 调度器 | ordonnanceur | Reads the current state from system-config, derives node configs, service info, permissions and gateway configuration from it, and writes them back to system-config |
| spec | 规格 | spec | The desired state of a service or app, written under `…/spec` in system-config and read by the scheduler |
| node config | 节点配置 | configuration de nœud | The target state that the scheduler writes for each node, `nodes/<node>/config`; node-daemon converges to it |
| service info | 服务信息 | informations de service | Service discovery information that the scheduler generates from the live instances, `services/<service>/info` |
| bootstrap mode | 引导模式 | mode d’amorçage | The restricted mode that system-config is in on first start, before the trust keys are ready |
| node-daemon | node-daemon | node-daemon | The converging process on each node: it reads the local node config and brings the node to the target state |
| verify-hub | verify-hub | verify-hub | The service for unified login and for issuing session tokens |
| token | 令牌 | jeton | A string that proves identity or authorization, for example a session token or a DNS provider's API token |
| session token | 会话令牌 | jeton de session | A token issued by verify-hub that services use to confirm the caller's identity |
| refresh token | 刷新令牌 | jeton de rafraîchissement | Used to obtain a new session token; every refresh switches to a new pair and the old pair becomes invalid |
| sudo session | sudo 会话 | session sudo | A short-lived session obtained by entering the password again, used for sensitive operations |
| restricted session | 受限会话 | session restreinte | A session that may call only a few specified methods; everything else is rejected |
| permission | 权限 | autorisation | Allows a principal to perform an operation on a resource; the French UI writes it as autorisation |
| RBAC | RBAC | RBAC | Role-based access control. BuckyOS checks two principals, the user and the app, and lets a request through only if both are allowed |
| kRPC | kRPC | kRPC | The RPC protocol between system services; a service is usually mounted under `/kapi/<service_name>` |
| kevent | kevent | kevent | The kernel's event notification mechanism |
| kmsg | kmsg | kmsg | The kernel's reliable message queue |
| cyfs-gateway | cyfs-gateway | cyfs-gateway | The BuckyOS gateway program, in a separate repository |
| rtcp | rtcp | rtcp | A tunnel protocol authenticated with device DIDs, implemented by cyfs-gateway |
| tunnel | 隧道 | tunnel | A long-lived connection between two devices, mutually authenticated through rtcp; every later connection is set up on top of it |
| relay | 中继 | relais | When two devices cannot connect directly, the rtcp connection is forwarded through the SN or the ZoneGateway; the outer layer is still end-to-end encrypted |
| Thunk | Thunk | Thunk | A computation that can be handed to a node to run: a function plus its arguments; the scheduler decides where it runs |
| instance | 实例 | instance | One copy of a service or app running on a node |
| converge | 收敛 | converger | To bring the actual state step by step to the desired state |
| Info / Settings / Config / Doc | Info / Settings / Config / Doc | Info / Settings / Config / Doc | Four kinds of data: Info is information reported at runtime; Settings is configuration the user can adjust; Config is run configuration built by the system, which users do not edit by hand; Doc is a read-only, verifiable document with an issuer |

## Identity, names and content

| English | 中文 | Français | Description |
| --- | --- | --- | --- |
| DID | DID | DID | Decentralized identifier. Common ones are the owner DID, the device DID, the Zone DID and the Agent DID |
| DID Document | DID 文档 | document DID | The document obtained by resolving a DID, with public keys and boot information. Most `UserConfig` and `DeviceConfig` values in the code are DID Documents |
| BNS | BNS | BNS | The BuckyOS decentralized name system |
| resolver | 解析器 | résolveur | The component that resolves a DID into a DID Document; there is one in clients and one in the Zone |
| named object | 命名对象 | objet nommé | An immutable object identified by its content hash |
| object ID (ObjId) | 对象 ID | identifiant d’objet (ObjId) | The identifier of a named object, computed from its content; it can be verified without network access |
| NamedStore | NamedStore | NamedStore | Storage that keeps named objects by object ID (`named_store` in the code). It is a component name: write NamedStore in every language, not "named store" |
| pin | pin | pin | A retention mark in NamedStore that keeps an object from being reclaimed |
| bucket | 应用对象桶 | bucket | The namespace in which an app keeps its objects; it also decides how long the objects are kept |
| Content Network | Content Network | Content Network | The network in which content is published, curated, consumed and attributed |
| feed | 发表流 | flux de publication | The sequence of content that one principal publishes publicly in HomeStation |
| curator | 收录者 | curateur | A party that gathers and organizes other people's content, for example HomeStation in curator mode. The HomeStation UI calls it Collector (Collecteur in the French UI) |
| Chunk | Chunk | Chunk | A block of data addressed by its content hash; large files are split into several Chunks. Capitalized as an object type; ordinary phrases such as “chunk by chunk” use lowercase |
| CYFS | CYFS | CYFS | The BuckyOS content network protocol |
| Free Internet | 自由互联网 | Internet libre | “Free” in the sense of GNU free software: ordinary people can own their identity, services and data without depending on platforms |

## Apps and packaging

| English | 中文 | Français | Description |
| --- | --- | --- | --- |
| app | 应用 | application | A user-mode program that runs in a Zone. Its identifier is the AppId |
| app instance | 应用实例 | instance d’application | One user's copy of an app. Its identifier is the AppInstanceId |
| instance key | 实例键 | clé d’instance | A hash computed from the AppId and the owner, used for the app instance's log directory and Docker volume names |
| install plan | 安装计划 | plan d’installation | An immutable, fingerprinted plan generated before installation that lists what will be installed and which permissions it needs |
| risk level | 风险等级 | niveau de risque | A level computed from the signature, source and content; it decides who can install and whether the password must be entered again |
| install parameters | 安装参数 | paramètres d’installation | Choices fixed at install time, such as mounts and permissions; together with the AppDoc they make up the app's run configuration |
| app index | 应用序号 | index d’application | A number assigned at install time; it determines the app instance's ports |
| app availability (Desktop: “Who can use it”) | 访问范围、应用可用性 | disponibilité de l’application (Desktop : « Qui peut l’utiliser ? ») | Who can sign in to an app instance: the owner always can; other users are checked against user, group and guest rules; with no rule, the default is to deny |
| PIKG | PIKG | PIKG | The BuckyOS package format, `.pikg` files |
| AppDoc | AppDoc | AppDoc | An app's metadata document, signed by the publisher |
| static web app | 静态网页应用 | application web statique | An app made only of static web pages, with no backend process |
| script host app | 脚本应用 | application de script | An app executed by a script runtime that the system provides |
| container mode, native mode | 容器模式、原生模式 | mode conteneur, mode natif | The two ways a script host app runs: in a container if the node has a container runtime, otherwise with the node's own Deno |
| Lite edition | Lite 版 | édition Lite | BuckyOS without a container runtime; it can install only static web apps and script host apps in native mode |
| login assertion | 登录断言 | assertion de connexion | A JWT (`BUCKYOS_APP_TOKEN`) that the node issues for an app; the app exchanges it with verify-hub for a session token |
| self-host group | 自托管群 | groupe auto-hébergé | A group hosted by the group owner's Zone; it can carry app extensions |
| group session | 群会话 | session de groupe | A topic session in a self-host group; not the same thing as an Agent Session |
| guest | 访客 | invité | A visitor with no account in this Zone, who comes in by invitation or anonymously |
| extension tools | 扩展工具 | outils d’extension | Tools on a node such as ffmpeg, pandoc and python3, installed by the system |
| extension tool package | 扩展工具包 | paquet d’outils d’extension | A package that delivers extension tools; its type is `ext_tools` |
| development environment | 开发环境 | environnement de développement | An environment that builds, installs and runs BuckyOS on the local machine |
| DV environment | DV 环境 | environnement DV | A real Zone used for Design Verification |

## AI OS

| English | 中文 | Français | Description |
| --- | --- | --- | --- |
| AI OS | AI OS | AI OS | The part of BuckyOS that makes Agents first-class citizens: the Agent runtime, AICC, Agent tools, AiWorkspace and the Agent Network |
| OpenDAN | OpenDAN | OpenDAN | The BuckyOS Agent runtime infrastructure |
| Agent | Agent | Agent | An AI agent with its own DID, loaded and run by OpenDAN. Not translated as “proxy” (代理) |
| main Agent | 主 Agent | Agent principal | The Agent the user talks to by default |
| Agent template | Agent 模板 | modèle d’Agent | The root file system template used to create an Agent, for example Jarvis |
| Jarvis | Jarvis | Jarvis | The Agent template built into the system |
| Agent Session (session) | Agent Session（会话） | session d’Agent (session) | The unit of execution in which an Agent handles one matter; the equivalent of a process in the AI OS |
| UI session | UI 会话 | session d’interface | A session that talks with the user |
| work session | 工作会话 | session de travail | A session created to complete one specific piece of work |
| turn | Turn | tour | The unit of work of a session: it starts from a batch of inputs, goes through a number of reasoning steps and tool calls, and ends by delivering a result or reaching a clear outcome |
| sub session | 子会话 | sous-session | A session created by another session; its result goes back to the parent session as input |
| drive, drive lease | 推进、推进权租约 | pilotage, bail de pilotage | Driving is the only entry point for moving a session forward one step; at any moment, only the party holding the drive lease can drive a given session |
| worklog | 工作日志 | journal de travail | The execution record that a session writes turn by turn (`worklog.jsonl`) |
| execution environment | 执行环境 | environnement d’exécution | Where a session's commands run: the Agent's own private execution environment, or a node that its owner has opened to the Agent. Called runtime in code and commands (for example `xagent runtime`) |
| AgentRoot | Agent 根目录 | racine d’Agent (AgentRoot) | The Agent's persistent directory, `data/home/<owner>/agents/<agent_id>/` |
| behavior | Behavior | comportement | Configuration that decides how a session reasons at a given stage |
| Goal | Goal | objectif | A long-term goal, pushed forward continuously by check scripts and jobs |
| skill | skill（手册） | compétence | A plain-text manual for an Agent to do one kind of task: `SKILL.md` plus `references/` |
| cmd skill | cmd skill | compétence de commande | A command manual for one kind of task, located in `cmd_skills/` |
| baseline | 环境基线 | niveau de référence (baseline) | A set of standard commands that an execution environment guarantees to provide; a manual's `baseline` field declares the baseline it requires |
| xllm | xllm | xllm | The BuckyOS layer for LLM calls and context construction |
| LLM context | LLM Context | contexte LLM | One bounded model execution: reason, call tools, reason again; it can be suspended and resumed from a snapshot. The host builds its input from templates and data |
| prompt template | 提示词模板 | template de prompt | A template that the host uses to build model input. French does not use modèle for it, to avoid confusion with models and Agent templates |
| AICC (AI Compute Center) | AICC（AI Compute Center） | AICC (AI Compute Center) | The Zone's single entry point for AI calls: model routing, providers, billing |
| provider | Provider | fournisseur | A party that provides model calls; it can be a cloud service or a local model |
| usecase | 用途 | cas d’usage | A logical model configured in AICC for a use such as chat or image generation; callers make calls by usecase. The AI Center UI calls them Usecases (Cas d’usage in the French UI) |
| AI credits | AI 积分 | crédits IA | The unit for metering AI usage in a Zone |
| Agent tools | Agent 工具 | outils d’Agent | The commands and programs an Agent can run |
| Agent Network | Agent 网络 | réseau d’Agents | The network in which Agents discover each other, communicate and settle payments |
| AiWorkspace (AI workspace) | AiWorkspace（AI 工作区） | AiWorkspace (espace de travail IA) | A structured workspace that people and Agents edit together. Abbreviated aiws in the code |
| canvas | 画布 | canevas | One page of a workspace (called Surface in the code); either a free canvas or a flow page |
| Block | Block | bloc | A visible unit on a canvas (called Cell in the code); it holds the renderer, bindings, configuration and position, and does not copy data |
| commit | 提交 | commit | A set of changes that take effect atomically. Changes made to a workspace by people, Agents and programs are all written as commits |
| control | 控件 | contrôle | A UI element that can be installed and combined in a workspace |
| control library | 控件库 | bibliothèque de contrôles | Each user's own installed control packages and saved controls; workspaces bring in controls from it |
| logical group | 逻辑组 | groupe logique | An authorization principal defined in a workspace; its members can be users, user groups, tagged contacts and so on |
| data source | 数据源 | source de données | Read-only data fetched from outside, which only a refresh can write |
| wish block | 许愿格 | bloc de vœu | A cell in a workspace where you write a request; an executor carries it out and writes the result back |
| macro | 宏 | macro | A JavaScript program generated in the coding stage of a wish block; every later run executes only that program |
| initiator | 发起者 | initiateur | The person who triggers a wish block run; AI costs are charged to their account |
| executor | 执行者 | exécutant | The party that completes a stage of a wish block: the initiator's browser (local), or their Agent (hosted) |
| freshness | 新鲜度 | fraîcheur | Whether a wish block's result is out of date relative to the inputs it was based on |
| template | 模板 | modèle | A reusable workspace or canvas |
| HomeStation | HomeStation | HomeStation | The personal home page and feed of users and Agents |
| system notification | 系统通知 | notification système | A matter that an app or Agent hands to the user through msg-center; it has a state and does not go into conversations |
| MessageHub | MessageHub | MessageHub | The message center: direct chats, group chats and notifications |

## Documentation terms

| English | 中文 | Français | Description |
| --- | --- | --- | --- |
| Planned | 规划 | Prévu | Marks content that is not implemented yet. Written as a quote block that starts with `> **Planned:**`, or as “(planned)” at the end of a heading |
| partly implemented | 部分实现 | partiellement implémenté | Marks content that is only partly implemented. Written as a quote block that starts with `> **Planned (partly implemented):**` |
| Implementation | 对应实现 | Implémentation | Closing section of an article, headed `## Implementation`: the source paths of what the article describes |
| Further reading | 深入阅读 | Pour aller plus loin | Closing section of an article, headed `## Further reading`: related internal design documents, which are in Chinese |
| Chinese only | 仅中文 | Chinese only | Written at the end of a row in a directory page for an article that has no translation in that language yet; the row links to the Chinese original |

## Implementation

- The “常用术语与领域知识” (common terms and domain knowledge) section of `AGENTS.md`
- `src/kernel/buckyos-api/src/app_schema.rs`: shared definitions of App, AppInstance and Agent
