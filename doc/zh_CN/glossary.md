# 术语表

本表列出 BuckyOS 文档里反复出现的词，以及它们在英文、法文文档里的写法。翻译以本表为准；读者遇到不熟悉的词也可以在这里查。

写法的约定：

- 专有名词（Zone、OOD、SN、DID、kRPC 等）在各语言里保持原样，不翻译，也不改大小写。
- 服务名、命令名、配置键、路径一律照代码原样写，放在代码格式里，不翻译。
- 中文稿里第一次出现的英文缩写，后面跟一次全称；译文同样处理。

## 系统与部署

| 中文 | English | Français | 说明 |
| --- | --- | --- | --- |
| Zone | Zone | Zone | 用户拥有的逻辑云：一组属于同一个所有者的设备，是 BuckyOS 管理和调度的基本范围。不译作“区域”“集群” |
| 节点 | node | nœud | Zone 里的一台设备 |
| OOD（Owner Online Device） | OOD (Owner Online Device) | OOD (Owner Online Device) | 承载 system-config、scheduler 等核心服务的节点。现在一个 Zone 有 1 个 OOD；由 2n+1 个 OOD 组成的高可用 Zone 是规划 |
| ZoneGateway | ZoneGateway | ZoneGateway | Zone 对外的访问入口：公网访问、TLS 终止、按子域名路由 |
| NodeGateway | NodeGateway | NodeGateway | 每个节点本地的网关，就是本机的 cyfs-gateway，统一入口是 `127.0.0.1:3180` |
| SN（Super Node） | SN (Super Node) | SN (Super Node) | 公网上的协助节点，为 Zone 提供 DDNS、证书挑战和中继 |
| 所有者 | owner | propriétaire | Zone 的拥有者，也是激活时创建的第一个用户 |
| 激活 | activation | activation | 新装的 BuckyOS 节点第一次绑定所有者、身份和域名的过程 |
| 激活页 | activation page | page d’activation | 激活时打开的网页（`node_active`） |
| 接入方式 | access mode | mode d’accès | 激活时选择外部怎样访问节点：经 SN 中转、端口映射、动态公网 IP、固定公网 IP |
| 邀请码 | invitation code | code d’invitation | 在 SN 上注册账号时填写的码 |
| 域名托管 | domain hosting | hébergement de domaine | 使用自有域名时 DNS 由谁管理：SN 托管、DNS API、手工管理 |
| 自备证书 | custom certificate | certificat personnel | 使用自有域名时，自己购买并上传的 TLS 证书 |
| 离线激活 | offline activation | activation hors ligne | 不经过 SN、在服务器上用 `buckyos provision activate` 完成的激活 |
| 助记词 | recovery phrase | phrase de récupération | 创建所有者身份时生成的一组单词，是恢复所有者私钥的唯一方式 |
| 启动引导 | boot | amorçage | 节点从启动到连上 Zone 的过程 |
| 标准版 | BuckyOS (Standard Edition) | BuckyOS (édition standard) | 由硬件厂商预装出厂、面向个人和家庭的版本。不带后缀的“BuckyOS”指的就是它 |
| 企业版 | BuckyOS Enterprise | BuckyOS Enterprise | 由系统集成商为组织部署、多用户的版本，内核和标准版相同 |
| BuckyOS Desktop | BuckyOS Desktop | BuckyOS Desktop | 装在 Mac、Windows 上的桌面应用，始终是单节点的 Zone |
| Desktop（WebUI） | Desktop (web UI) | Desktop (interface web) | 浏览器里打开的 BuckyOS 桌面，也是控制面板，源码在 `src/frame/desktop/`。和上一行的桌面应用不是一回事，上下文不清楚时写全 |
| 运行时目录 | runtime directory | répertoire d’exécution | 安装后的系统目录 `$BUCKYOS_ROOT`，默认 `/opt/buckyos/` |

## 内核

| 中文 | English | Français | 说明 |
| --- | --- | --- | --- |
| 内核 | kernel | noyau | Zone 启动前就要工作的服务与库：system-config、scheduler、node-daemon、verify-hub 等 |
| 框架服务 | frame service | service de cadre | 内核之上、提供可选通用能力的系统服务，源码在 `src/frame/` |
| 系统服务 | system service | service système | 随系统安装、由系统管理的服务的统称 |
| system-config | system-config | system-config | Zone 的 KV 真相源。用户、设备、服务、权限、调度结果都写在这里 |
| 调度器 | scheduler | ordonnanceur | 从 system-config 读取现状，推导出各节点配置、服务信息、权限和网关配置，再写回 system-config |
| 规格 | spec | spec | 服务或应用的期望状态，写在 system-config 的 `…/spec` 下，由调度器读取 |
| 节点配置 | node config | configuration de nœud | 调度器为每个节点写下的目标状态 `nodes/<node>/config`，node-daemon 照它收敛 |
| 服务信息 | service info | informations de service | 调度器根据存活的实例生成的服务发现信息 `services/<service>/info` |
| 引导模式 | bootstrap mode | mode d’amorçage | 首次启动、信任密钥就绪之前 system-config 所处的受限模式 |
| node-daemon | node-daemon | node-daemon | 每个节点上的收敛进程：读取本机的节点配置，把节点拉到目标状态 |
| verify-hub | verify-hub | verify-hub | 统一登录和签发会话令牌的服务 |
| 令牌 | token | jeton | 证明身份或授权的一段字符串，例如会话令牌、DNS 服务商的 API token |
| 会话令牌 | session token | jeton de session | verify-hub 签发、服务用来确认调用者身份的令牌 |
| 刷新令牌 | refresh token | jeton de rafraîchissement | 用来换取新的会话令牌；每次刷新都会换成新的一对，旧的作废 |
| sudo 会话 | sudo session | session sudo | 再次输入密码后得到的短时会话，用于敏感操作 |
| 受限会话 | restricted session | session restreinte | 只允许调用少数指定方法的会话，其余一律拒绝 |
| 权限 | permission | autorisation | 允许某个主体对某个资源做某种操作；法文界面写作 autorisation |
| RBAC | RBAC | RBAC | 基于角色的访问控制。BuckyOS 同时检查用户和应用两个主体，两者都允许才放行 |
| kRPC | kRPC | kRPC | 系统服务之间的 RPC 协议，服务通常挂在 `/kapi/<service_name>` 下 |
| kevent | kevent | kevent | 内核的事件通知机制 |
| kmsg | kmsg | kmsg | 内核的可靠消息队列 |
| cyfs-gateway | cyfs-gateway | cyfs-gateway | BuckyOS 的网关程序，单独的仓库 |
| rtcp | rtcp | rtcp | 基于设备 DID 认证的隧道协议，由 cyfs-gateway 实现 |
| 隧道 | tunnel | tunnel | 两台设备之间经 rtcp 双向认证的长连接，之后的每条连接都在它上面建立 |
| 中继 | relay | relais | 两台设备不能直连时，经 SN 或 ZoneGateway 转发 rtcp 连接；外层仍是端到端加密 |
| Thunk | Thunk | Thunk | 一次可以交给某个节点执行的计算：函数加参数，调度器决定在哪里执行 |
| 实例 | instance | instance | 服务或应用在某个节点上运行的一份 |
| 收敛 | converge | converger | 让实际状态逐步达到期望状态 |
| Info / Settings / Config / Doc | Info / Settings / Config / Doc | Info / Settings / Config / Doc | 四类数据：Info 是运行时上报的信息；Settings 是用户可调的配置；Config 是系统构造的运行配置，用户不手改；Doc 是带签发人、可验证的只读文档 |

## 身份、名字与内容

| 中文 | English | Français | 说明 |
| --- | --- | --- | --- |
| DID | DID | DID | 去中心化身份标识。常见的有所有者 DID、设备 DID、Zone DID、Agent DID |
| DID 文档 | DID Document | document DID | 通过 DID 解析得到的文档，含公钥和启动信息。代码里的 `UserConfig`、`DeviceConfig` 多数就是 DID 文档 |
| BNS | BNS | BNS | BuckyOS 的去中心名字系统 |
| 解析器 | resolver | résolveur | 把 DID 解析成 DID 文档的组件，客户端和 Zone 里都有 |
| 命名对象 | named object | objet nommé | 用内容哈希标识的不可变对象 |
| 对象 ID | object ID (ObjId) | identifiant d’objet (ObjId) | 命名对象的标识，由内容计算得到，不需要联网就能验证 |
| NamedStore | NamedStore | NamedStore | 按对象 ID 保存命名对象的存储（代码里是 `named_store`）。是组件名，各语言都写 NamedStore，不拆成两个词 |
| pin | pin | pin | NamedStore 里让对象不被回收的保留标记 |
| 应用对象桶 | bucket | bucket | 应用保存对象的命名空间，也决定对象保留多久 |
| Content Network | Content Network | Content Network | 内容的发布、收录、消费和确权的网络 |
| 发表流 | feed | flux de publication | HomeStation 里一个主体公开发表的内容序列 |
| 收录者 | curator | curateur | 汇集、整理他人内容的一方，例如收录模式下的 HomeStation。HomeStation 界面里叫 Collector（法文界面 Collecteur） |
| Chunk | Chunk | Chunk | 按内容哈希寻址的数据块，大文件被切成多个 Chunk。作为对象类型首字母大写；“chunk by chunk”这类普通说法用小写 |
| CYFS | CYFS | CYFS | BuckyOS 的内容网络协议 |
| 自由互联网 | Free Internet | Internet libre | 取 GNU 自由软件里“自由”的意思：普通人不依赖平台也能拥有自己的身份、服务和数据 |

## 应用与打包

| 中文 | English | Français | 说明 |
| --- | --- | --- | --- |
| 应用 | app | application | 运行在 Zone 里的用户态程序。标识是 AppId |
| 应用实例 | app instance | instance d’application | 某个用户的一份应用，标识是 AppInstanceId |
| 实例键 | instance key | clé d’instance | 由 AppId 和所有者算出的哈希，用于应用实例的日志目录和 Docker 卷名 |
| 安装计划 | install plan | plan d’installation | 安装前生成、带指纹的不可变计划，列出要装什么、要哪些权限 |
| 风险等级 | risk level | niveau de risque | 由签名、来源和内容算出的等级，决定谁能装、要不要再输密码 |
| 安装参数 | install parameters | paramètres d’installation | 安装时确定的挂载、权限等选择，和 AppDoc 一起合成应用的运行配置 |
| 应用序号 | app index | index d’application | 安装时分配的序号，决定应用实例的端口 |
| 访问范围、应用可用性 | app availability (Desktop: “Who can use it”) | disponibilité de l’application (Desktop : « Qui peut l’utiliser ? ») | 谁能登录某个应用实例：所有者总是可以，其他用户按用户、组、访客规则判断，没有规则的默认拒绝 |
| PIKG | PIKG | PIKG | BuckyOS 的包格式，`.pikg` 文件 |
| AppDoc | AppDoc | AppDoc | 应用的元数据文档，带发布者签名 |
| 静态网页应用 | static web app | application web statique | 只有静态网页、没有后端进程的应用 |
| 脚本应用 | script host app | application de script | 由系统提供的脚本运行时执行的应用 |
| 容器模式、原生模式 | container mode, native mode | mode conteneur, mode natif | 脚本应用的两种运行方式：节点有容器运行时就在容器里运行，否则用节点自带的 Deno 运行 |
| Lite 版 | Lite edition | édition Lite | 没有容器运行时的 BuckyOS，只能装静态网页应用和原生模式的脚本应用 |
| 登录断言 | login assertion | assertion de connexion | 节点为应用签发的 JWT（`BUCKYOS_APP_TOKEN`），应用拿它向 verify-hub 换会话令牌 |
| 自托管群 | self-host group | groupe auto-hébergé | 由群主的 Zone 托管的群，可以带应用扩展 |
| 群会话 | group session | session de groupe | 自托管群里的一个话题会话，和 Agent Session 不是一回事 |
| 访客 | guest | invité | 没有本 Zone 账号、经邀请或匿名进入的访问者 |
| 扩展工具 | extension tools | outils d’extension | 节点上的 ffmpeg、pandoc、python3 等工具，由系统安装 |
| 扩展工具包 | extension tool package | paquet d’outils d’extension | 交付扩展工具的包，类型是 `ext_tools` |
| 开发环境 | development environment | environnement de développement | 本机构建、安装并运行 BuckyOS 的环境 |
| DV 环境 | DV environment | environnement DV | 用于设计验证（Design Verification）的真实 Zone |

## AI OS

| 中文 | English | Français | 说明 |
| --- | --- | --- | --- |
| AI OS | AI OS | AI OS | BuckyOS 里让 Agent 成为一等公民的那部分：Agent 运行时、AICC、Agent 工具、AiWorkspace、Agent 网络 |
| OpenDAN | OpenDAN | OpenDAN | BuckyOS 的 Agent 运行时基础设施 |
| Agent | Agent | Agent | 有自己 DID 的智能体，由 OpenDAN 加载运行。不译作“代理” |
| 主 Agent | main Agent | Agent principal | 用户默认对话的那个 Agent |
| Agent 模板 | Agent template | modèle d’Agent | 创建 Agent 时使用的根文件系统模板，例如 Jarvis |
| Jarvis | Jarvis | Jarvis | 系统内置的 Agent 模板 |
| Agent Session（会话） | Agent Session (session) | session d’Agent (session) | Agent 处理一件事的执行单元，相当于 AI OS 里的进程 |
| UI 会话 | UI session | session d’interface | 和用户对话的会话 |
| 工作会话 | work session | session de travail | 为完成一项具体工作而创建的会话 |
| Turn | turn | tour | 会话的工作单位：从一批输入开始，经过若干次推理和工具调用，到交付结果或得出明确结局 |
| 子会话 | sub session | sous-session | 由另一个会话创建的会话，结果作为输入交回父会话 |
| 推进、推进权租约 | drive, drive lease | pilotage, bail de pilotage | 推进是让会话往前走一步的唯一入口；同一时刻只有持有推进权租约的一方能推进某个会话 |
| 工作日志 | worklog | journal de travail | 会话逐轮记下的执行记录（`worklog.jsonl`） |
| 执行环境 | execution environment | environnement d’exécution | 会话的命令在哪里执行：Agent 自己的私有执行环境，或主人开放给 Agent 的节点。代码和命令里叫 runtime（如 `xagent runtime`） |
| Agent 根目录 | AgentRoot | racine d’Agent (AgentRoot) | Agent 的持久目录 `data/home/<所有者>/agents/<agent_id>/` |
| Behavior | behavior | comportement | 决定会话在某个阶段怎么推理的配置 |
| Goal | Goal | objectif | 长期目标，由检查脚本和作业持续推进 |
| skill（手册） | skill | compétence | Agent 完成一类事的纯文本手册：`SKILL.md` 加 `references/` |
| cmd skill | cmd skill | compétence de commande | 一类事的命令手册，位于 `cmd_skills/` |
| 环境基线 | baseline | niveau de référence (baseline) | 执行环境保证提供的一组标准命令；手册的 `baseline` 字段声明它要求的基线 |
| xllm | xllm | xllm | BuckyOS 的 LLM 调用与上下文构造层 |
| LLM Context | LLM context | contexte LLM | 一次有界的模型执行：推理、调用工具、再推理，可以挂起并从快照恢复；输入由宿主用模板和数据构造 |
| 提示词模板 | prompt template | template de prompt | 宿主用来构造模型输入的模板；法文不用 modèle，避免和模型、Agent 模板混淆 |
| AICC（AI Compute Center） | AICC (AI Compute Center) | AICC (AI Compute Center) | Zone 统一的 AI 调用入口：模型路由、Provider、计费 |
| Provider | provider | fournisseur | 提供模型调用的服务方，可以是云服务，也可以是本地模型 |
| 用途 | usecase | cas d’usage | AICC 里按用途（例如对话、图片生成）配置的逻辑模型，调用方按用途调用。AI Center 界面叫 Usecases / Cas d’usage |
| AI 积分 | AI credits | crédits IA | Zone 内 AI 用量的计量单位 |
| Agent 工具 | Agent tools | outils d’Agent | Agent 可以执行的命令与程序 |
| Agent 网络 | Agent Network | réseau d’Agents | Agent 之间互相发现、通信和结算的网络 |
| AiWorkspace（AI 工作区） | AiWorkspace (AI workspace) | AiWorkspace (espace de travail IA) | 人和 Agent 一起编辑的结构化工作区。代码里简称 aiws |
| 画布 | canvas | canevas | 工作区里的一页（代码里叫 Surface），分自由画布和流式页 |
| Block | Block | bloc | 画布上的一个可见单元（代码里叫 Cell），保存渲染器、绑定、配置和位置，不复制数据 |
| 提交 | commit | commit | 一组原子生效的修改。人、Agent、程序对工作区的修改都以提交写入 |
| 控件 | control | contrôle | 工作区里可以安装、组合的界面元素 |
| 控件库 | control library | bibliothèque de contrôles | 每个用户自己的已装控件包和已存控件，工作区从中引入控件 |
| 逻辑组 | logical group | groupe logique | 工作区里定义的授权主体，成员可以是用户、用户组、带标签的联系人等 |
| 数据源 | data source | source de données | 从外部取数、只能由刷新写入的只读数据 |
| 许愿格 | wish block | bloc de vœu | 工作区里写下一个要求、由执行者完成并把结果写回的格子 |
| 宏 | macro | macro | 许愿格编码阶段生成的 JavaScript 程序，之后每次运行只执行它 |
| 发起者 | initiator | initiateur | 触发许愿格运行的人，AI 费用记在他的账户上 |
| 执行者 | executor | exécutant | 完成许愿格某个阶段的一方：发起者的浏览器（本地），或他的 Agent（托管） |
| 新鲜度 | freshness | fraîcheur | 许愿格的结果相对它所依据的输入是否已经过期 |
| 模板 | template | modèle | 可以复用的工作区或画布 |
| HomeStation | HomeStation | HomeStation | 用户和 Agent 的个人主页与信息流 |
| 系统通知 | system notification | notification système | 应用或 Agent 通过 msg-center 交给用户的一件事，有状态，不进入对话 |
| MessageHub | MessageHub | MessageHub | 消息中心：私聊、群聊和通知 |

## 文档用语

| 中文 | English | Français | 说明 |
| --- | --- | --- | --- |
| 规划 | Planned | Prévu | 标出尚未实现的内容 |
| 部分实现 | partly implemented | partiellement implémenté | 标出只实现了一部分的内容 |
| 对应实现 | Implementation | Implémentation | 文末一节：文章描述的源码路径 |
| 深入阅读 | Further reading | Pour aller plus loin | 文末一节：相关的内部设计文档 |
| 仅中文 | Chinese only | Chinese only | 目录页里还没有译文的文章 |

## 对应实现

- `AGENTS.md` 的“常用术语与领域知识”一节
- `src/kernel/buckyos-api/src/app_schema.rs`：App、AppInstance、Agent 的共享定义
