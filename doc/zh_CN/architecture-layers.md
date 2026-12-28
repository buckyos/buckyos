# 分层设计

这篇讲 BuckyOS 由哪几层组成、每层放什么、层与层之间怎样依赖，以及这种划分背后的设计原则。读者是想为 BuckyOS 贡献代码、或想弄清系统内部结构的开发者。读完后，你能把一个组件放到正确的层里，知道它的源码在哪里、运行时由谁拉起，并能按链接找到每个内核组件的详细文章。

## 四层与依赖方向

BuckyOS 从下到上分为协议层、内核、框架服务和应用层。依赖只能向下：上层可以调用下层（也可以跨层调用，例如应用直接读写 system-config 里自己的设置），下层不依赖上层。

```mermaid
flowchart TB
  A["应用层：web、dapp、Agent、model 等应用，以及 aiws、skill、扩展工具等扩展包"]
  F["框架服务：AICC、msg-center、nfs-server、repo-service、aiworkspace、control-panel 等"]
  K["内核：node-daemon、cyfs-gateway、system-config、调度器、verify-hub、存储、kRPC / kevent / kmsg"]
  P["协议层：DID、BNS、rtcp、CYFS"]
  A --> F
  F --> K
  K --> P
```

| 层 | 回答的问题 | 源码 | 运行形态 |
| --- | --- | --- | --- |
| 协议层 | 身份、名字、连接和内容在 Zone 之间怎样表达和验证 | 四个同级仓库：buckyos-base（DID、名字解析、kRPC）、BNS、cyfs-gateway（rtcp、网关）、cyfs-ndn（CYFS、NamedStore） | 以库的形式链接进内核和网关；SN、BNS 等服务运行在 Zone 之外 |
| 内核 | Zone 怎样启动、保存状态、调度和认证 | `src/kernel/`，网关在 cyfs-gateway 仓库 | 每个节点上的 node-daemon 和 cyfs-gateway；OOD 上的 system-config、调度器、verify-hub 等 |
| 框架服务 | 多个应用和用户共用的通用能力 | `src/frame/` | 由 node-daemon 拉起的宿主机进程，每个 Zone 一份 |
| 应用层 | 用户装了什么 | `src/apps/`（内置包）；第三方应用在各自的仓库 | 容器、宿主机进程、网关托管的静态文件，或装进某个服务的扩展包 |

`src/readme.md` 把源码的依赖方向写作“dapp → frame（services）→ kernel services → kernel modules”。在 Cargo 依赖里可以看到这个方向：`src/frame/` 下的服务依赖 `src/kernel/buckyos-api`，部分还依赖 `config_feed`、`kmsg` 等内核库；`system_config`、`scheduler`、`verify_hub` 这几个核心内核服务只依赖 `buckyos-api`。

`buckyos-api` 虽然在 `src/kernel/` 下，却是各层共用的库：它包含服务运行时（登录、服务发现、令牌续期）、跨服务的共享类型，以及每个系统服务的客户端，包括框架服务的客户端（例如 `aicc_client.rs`、`msg_center_client.rs`）。所以“下层不依赖上层”说的是服务和进程之间的关系：Zone 的启动、登录和调度不依赖任何框架服务（内核里个别附加功能会调用框架服务，例如 node-daemon 安装扩展工具时向 repo-service 取包）；接口定义集中放在一个共享库里，方便各层使用。

目前有两处例外，都是内核目录里的工具性模块依赖了 `src/frame/` 的库：

- node-daemon 内嵌的 Node Executor（`src/kernel/node_executor/`）要在节点上执行经过授权的 Agent 命令，复用了 `agent_tool`、`llm_context` 和 `libopendan`。
- node-updater（`src/kernel/node_updater/`）在升级、备份和恢复前要读出各服务保存的数据、检查格式，因此链接了 aicc、nfs-server、homestation 等服务的数据读取代码。

## 协议层

协议层是 Zone 之间、Zone 与外部世界之间也要成立的约定。它不属于某一个 Zone，SN、BNS 等服务和其他 Zone 都按这些协议工作。实现放在四个同级仓库里，BuckyOS 以库的形式使用它们。

### 自由互联网的协议

“自由互联网”指普通人不依赖平台也能拥有自己的身份、服务和数据。这需要三样东西：

- DID：去中心化身份标识。所有者、设备、Zone、Agent 和应用都有 DID，常见的形式是 `did:web:…` 和 `did:bns:…`。DID 解析得到 DID 文档，里面有公钥和启动所需的信息。代码里的 `UserConfig`、`DeviceConfig` 多数就是 DID 文档。实现在 buckyos-base 仓库的 `src/name-lib/` 和 `src/name-client/`。
- BNS：BuckyOS 的去中心名字系统，名字和公钥记录在链上合约里，`did:bns:` 形式的 DID 通过它解析。实现在 BNS 仓库的 `bns-*` 组件。
- rtcp：基于设备 DID 认证的隧道协议。两端用各自的 DID 和私钥建立加密连接，可以经由中继穿过 NAT。服务之间因此可以只说普通 HTTP，身份校验和加密交给隧道。实现在 cyfs-gateway 仓库的 `src/components/cyfs-gateway-lib/src/rtcp/`。

详见 [协议层：自由互联网](protocol-open-internet.md) 和 [rtcp：基于 DID 的 TLS](rtcp.md)。

### Content Network：CYFS

CYFS 是 BuckyOS 的内容网络协议。内容以命名对象表示，对象 ID 由内容计算得到，拿到对象的人不需要联网就能验证它没有被改过。按对象 ID 保存对象的存储叫 NamedStore。BuckyOS 的包分发建立在它上面：一个应用的 AppDoc 和各个子包都用对象 ID 标识，安装时按对象 ID 取内容、逐块校验。实现在 cyfs-ndn 仓库（`src/ndn-lib/`、`src/named_store/`、`src/cyfs/`）。

详见 [协议层：(Agent) Content Network](protocol-content-network.md) 和 [CYFS 协议：新的 Content Network](cyfs-protocol.md)。

## 内核

内核是 Zone 能运转之前必须工作的部分，其余一切都建立在它上面。`src/readme.md` 的划分标准是：所有在 Zone 启动前就要工作的服务都放在 `src/kernel/`。内核服务是 node-daemon 在宿主机上直接拉起的进程，在权限策略里属于 `kernel` 组，除少数逐条禁止的项外拥有全部权限。

内核的核心是一个控制环：

```mermaid
flowchart LR
  SC[("system-config")]
  S["调度器"]
  ND["node-daemon（每个节点）"]
  GW["cyfs-gateway（每个节点）"]
  RUN["服务与应用实例"]
  SC -- "读取现状" --> S
  S -- "写回推导结果" --> SC
  SC -- "本节点的 node_config" --> ND
  ND -- "部署、启停" --> RUN
  ND -- "应用网关配置" --> GW
  RUN -- "上报实例信息" --> SC
```

调度器和 node-daemon 之间没有直接的命令通道，它们只通过 system-config 里的状态协作。下面按组件说明各自的定位和彼此的关系。

### node-daemon

每个节点上的第一个进程，作为宿主机的系统服务启动。节点还没激活时，它提供激活服务（端口 `3182`，页面是 `node_active`）；激活后，它先启动本机的 cyfs-gateway，在 OOD 上再启动 system-config，然后进入主循环：读取 `nodes/<节点>/config`，在本机部署、启动、停止系统服务和应用，直到实际状态和这份配置一致，同时上报本机的设备信息。

node-daemon 还在本机提供 kevent 服务，并内嵌 Node Executor，用来在这个节点上执行经过授权的 Agent 命令。启动过程见 [内核流程：启动引导](flow-boot.md)。

### cyfs-gateway

每个节点的网络内核，单独一个仓库。它在每个节点上充当 NodeGateway，提供统一入口 `http://127.0.0.1:3180`：调用方访问 `/kapi/<服务名>`，网关按服务信息把请求直接送到本机实例，或经 rtcp 隧道转发到别的节点。它在 OOD（或单独的网关节点）上同时充当 ZoneGateway，负责公网访问、TLS 终止和按子域名路由。

网关的配置不是手写的：调度器推导出 `nodes/<节点>/gateway_config`、`nodes/<节点>/gateway_info` 等配置写进 system-config，node-daemon 取回后交给本机网关。详见 [内核：cyfs-gateway](kernel-gateway.md)。

### system-config

Zone 的 KV 真相源，运行在 OOD 上，端口 `3200`。用户、设备、服务规格、应用规格、权限策略、调度结果都以键值的形式保存在这里，它是系统的核心数据库，不只是配置中心。数据分为四类：运行时上报的 Info、用户可调的 Settings、系统构造的 Config，以及带签发人、可验证的 Doc。

当前实现是单个进程加本地存储（sled）。详见 [内核：system-config](kernel-system-config.md)。

> **规划：** 多个 OOD 时，system-config 在 2n+1 个 OOD 之间复制，提供跨节点的一致性和故障切换。现在还没有实现。

### 调度器

确定性的状态推导器（`scheduler`）。它从 system-config 读取系统现状，推导出每个节点要运行的实例（`nodes/<节点>/config`）、每个服务的可达信息（`services/<服务>/info`）、权限策略（`system/rbac/policy`）和网关配置，再在一个事务里写回 system-config。每轮推导前，它和上一轮保存的快照（`system/scheduler/snapshot`）比较，没有变化就不写。

Zone 第一次启动时，调度器以引导模式运行一次，写入 `boot/config`、各系统服务的 `services/<服务>/spec` 和初始权限策略。详见 [内核：调度器](kernel-scheduler.md) 和 [内核流程：调度器的驱动力](flow-scheduler-loop.md)。

### verify-hub

统一登录和签发会话令牌的服务。用户用密码或签名登录；系统服务和应用启动时，node-daemon 用本机设备私钥签一份登录凭据交给进程，进程拿它向 verify-hub 换取会话令牌，并在过期前续期。

权限检查不在 verify-hub 里做。调度器生成的权限策略保存在 `system/rbac/policy`，每个服务用 `buckyos-api` 加载策略，对每个请求自己检查。详见 [权限与隐私](permission-and-privacy.md)。

### 存储

内核提供三种存储：

- RDB 实例：服务和应用在规格里声明需要的关系数据库实例（SQLite 或 PostgreSQL），运行时按声明的分区算出库文件的位置，服务自己不决定数据库放在哪里。
- NamedStore：按对象 ID 保存命名对象，位于 `$BUCKYOS_ROOT/storage/`，包、对象桶里的内容都存在这里。
- DFS：给需要文件夹语义的数据（用户文件、Agent 工作目录、传统应用）用的文件树，由框架服务 nfs-server 提供。

> **规划：** 跨节点的分布式文件系统和分布式 RDB 尚未实现。现在 DFS 就是 nfs-server 所在节点上的 `data/` 目录，RDB 实例都是本机的 SQLite 文件。

详见 [内核：RDB、DFS 与 NamedStore](kernel-storage.md)。

### kRPC、kevent 与 kmsg

- kRPC：系统服务之间的 RPC 协议。请求是 HTTP POST 的 JSON，带方法名、参数、序号和会话令牌，服务通常挂在 `/kapi/<服务名>` 下。实现在 buckyos-base 仓库的 `src/kRPC/`。
- kevent：事件通知。每个节点上的 node-daemon 提供 kevent 服务，服务和应用在上面发布、订阅事件。
- kmsg：可靠的消息队列，是一个独立的服务。

详见 [内核流程：kRPC 端到端](flow-krpc.md) 和 [内核流程：kevent 与 kmsg](flow-kevent-kmsg.md)。

### `src/kernel/` 里的其他模块

| 模块 | 是什么 |
| --- | --- |
| `buckyos-api` | 各层共用的运行时、共享类型和服务客户端 |
| `task_manager`、`workflow` | 持久任务管理和工作流服务。它们是别的服务依赖的基础服务，运行方式和框架服务相同 |
| `node_updater` | 检查、迁移、备份和恢复本机数据的工具 |
| `node_active` | 激活页面 |
| `node_executor`、`buckyos_agent_daemon` | 在节点上、或在独立设备上执行 Agent 命令 |
| `computer_driver` | 桌面操作驱动（macOS、Windows），供上一行的两个执行端共用 |
| `config_feed` | 签名的配置订阅库 |
| `sqlite_schema` | SQLite 数据库的初始化与格式版本标记 |

另有 `klog`、`klog_daemon`（基于 Raft 的日志复制）和 `slog`、`slog_daemon`（日志收集）两组模块在源码里，但不在构建清单 `src/bucky_project.yaml` 里，不随系统发布。

## 框架服务

框架服务是内核之上、多个应用和用户共用的通用能力：统一的 AI 调用入口 AICC、消息中心 msg-center、文件与对象桶服务 nfs-server、应用仓库 repo-service、AiWorkspace 的后端 aiworkspace、控制面板后端 control-panel 等。Zone 没有它们也能启动，但应用要靠它们才好用。源码在 `src/frame/`。

运行时，框架服务和内核服务由同一条链路调度：调度器在 Zone 首次启动时登记它们的 `services/<服务>/spec`，把实例放进节点配置的 `kernel` 一节，node-daemon 在宿主机上拉起进程；调度器生成的权限策略也把它们和内核服务一样归入 `kernel` 组。两者的区别在定位上：Zone 的启动、登录和调度不依赖框架服务。框架服务的边界、拉起方式、身份和调用约定见 [框架服务](frame-services.md)，具体有哪些服务见 [系统默认服务](system-services.md)。

## 应用层

应用层是用户安装的内容，以 PIKG 包（`.pikg` 文件）交付（本地模型 `model` 例外，它的元数据通过配置订阅发布），按包的类型落到不同的地方：

- 产生应用实例的：静态网页应用 `web`、带后端的应用 `dapp`、本地模型 `model`。它们由 control-panel 的安装器、调度器和 node-daemon 一起落地；`web` 和 `dapp` 每个用户一个实例，`model` 每个 Zone 一个实例。
- 装进某个服务或节点的：Agent 模板 `agent`、skill 包 `agent_skills`、AiWorkspace 的控件和模板 `aiws`、扩展工具 `ext_tools`。

Agent 是一类特殊的应用：创建 Agent 时，系统用模板为它构造一个独立的应用，由 OpenDAN 运行。各类应用由谁安装、运行在哪里、身份和数据怎样隔离，见 [应用层：应用分类](app-layer.md)；开发者该选哪一种，见 [App 类型：应该开发哪一种](../../sdk/zh_CN/app-types.md)。

AI OS 不是单独的一层：AICC、aiworkspace、local-models 是框架服务，OpenDAN 的代码在 `src/frame/opendan/`、运行时以应用身份为每个 Agent 起一个进程，Agent、Agent 模板和 skill 属于应用层。详见 [AI OS 概述](aios-overview.md)。

## 设计原则

BuckyOS 面向没有运维能力的普通人，下面这些原则都服务于这个前提。每条都列出它在代码结构里的体现。

### 零运维

系统要在没有专业运维人员的情况下保持可靠、安全和可升级。体现：激活在网页上完成（`src/kernel/node_active/`）；节点配置、服务地址、权限策略、网关配置全部由调度器推导，不需要人写配置文件；应用的安装、升级和卸载走同一条“计划、确认、调度、收敛”的链路，不需要登录到机器上操作。

### 能在上层做的不放进内核

`src/readme.md` 的原话是“保持 Kernel 的简洁，能在上层完成的功能就不要在底层完成”，设计原则里还有下一句：能不在系统服务里实现的，就不在系统服务里实现。体现：

- 内核只有 Zone 启动必需的部分。AI 调用、消息、文件、工作区这些能力都在 `src/frame/`，没有放进内核。
- 默认权限策略按这个思路给系统服务分了三档：`kernel`（node-daemon、调度器、system-config、verify-hub、cyfs-gateway 和命令行工具）、`system` 和权限最小的 `frame`。不过调度器生成的策略目前把 `services/` 下登记的系统服务都归入 `kernel` 组，`system`、`frame` 两档的规则对运行中的服务还没有起到限制作用（见 [权限与隐私](permission-and-privacy.md)）。
- 应用能用 SDK 和现有服务组合出来的功能，不再新增系统服务。

### 状态集中，推导确定

组件之间不靠互相发命令协作，而是读写 system-config 里的状态。调度器只根据状态推导结果；node-daemon 只认 `nodes/<节点>/config` 这一份目标状态，不问“该做什么”。体现：`src/kernel/scheduler/src/system_config_agent.rs` 的主循环是“读全部输入、推导、在一个事务里写回”；`src/kernel/node_daemon/src/node_daemon.rs` 的 `node_main` 每轮读取本节点配置，逐项把实例收敛到目标状态。

这样做的原因是：分布式系统的全局状态很难完整、实时地得到，基于它下发的指令也很难完整、实时地执行，系统越忙越是如此。所以调度器不做“控制、反馈”式的实时调度，而是让每个节点用可收敛的单节点逻辑自己追上目标状态。代价是跨组件的即时联动必须经过状态和调度循环，设计时要刻意避免把实时性写死。

### 让它崩溃

遇到预期之外的情况，记下日志然后退出，默认不重试，也不尝试拉起自己的依赖。负责拉起进程的只有 node-daemon：它每一轮检查本节点该运行的服务和应用，发现进程不在就重新启动。体现：`src/kernel/kmsg/src/main.rs` 启动时登录失败就直接返回错误退出，等 node-daemon 下一轮重新拉起；除了引导阶段先启动 cyfs-gateway 和 system-config，node-daemon 并发地拉起本节点的各个服务，不安排启动顺序。

### 零信任与零依赖

零信任：在 Zone 内部也不默认信任任何调用。系统服务要求请求带会话令牌，自己验证，并同时检查“哪个用户”和“哪个应用”两侧的权限，两侧都允许才放行。NodeGateway 把请求转到别的节点时走 rtcp，局域网里也不发明文。目前的例外是 kevent 的 HTTP 入口不要求令牌、kmsg 不检查调用方，见 [内核流程：kevent 与 kmsg](flow-kevent-kmsg.md)。体现：`src/kernel/buckyos-api/src/runtime.rs` 的 `get_kernel_service_url` 只在本机有实例时直连，其余一律经 NodeGateway 转发；buckyos-base 仓库 `src/rbac/` 的 `enforce` 先检查应用身份、再检查用户身份。

零依赖：Zone 的核心链路不依赖 Zone 外的服务。体现：system-config、verify-hub 都在 Zone 内；系统自带的应用包随系统发布到 `$BUCKYOS_ROOT/data/cache/`，由 Zone 自己的安装器安装；SN 是可选的。

### 日志优先

每个服务把日志写到 `$BUCKYOS_ROOT/logs/` 下自己的目录，按大小轮转。日志库未配置时默认为 `INFO`，可通过 `logs/log_settings.cfg` 或环境变量 `BUCKY_LOG` 调整。

- **`INFO` 用于开发和故障诊断，可能含有隐私信息。** 开发时通常在请求完成或状态更新时记录一行日志，便于还原执行过程。例如，AICC 的 `INFO` 日志会记录完整的模型请求，可能包含提示词和内联图片。分享诊断日志前应先脱敏。
- **生产环境应常驻 `WARN` 级别。** 该级别会记录 `WARN` 和 `ERROR`，两者都不得包含隐私信息。记录故障时应使用错误码等非隐私字段，避免直接写入可能包含用户内容的错误原文。

control-panel 提供的 `buckyos log` 命令可以列出有日志的服务（`services`）、查询（`query`）、持续跟踪（`tail`）和导出（`export`）脱敏后的系统日志。

## 对应实现

- `src/readme.md`：源码目录的划分与依赖方向
- `src/bucky_project.yaml`：构建模块与安装位置
- `src/kernel/`：内核服务与库
- `src/kernel/buckyos-api/`：各层共用的运行时、类型和服务客户端
- `src/kernel/buckyos-api/src/rbac_config.rs`：默认权限策略与 `kernel`、`system`、`frame` 等组
- `src/kernel/buckyos-api/src/runtime.rs`：服务发现、`get_kernel_service_url`
- `src/kernel/buckyos-api/src/rdb_mgr.rs`：RDB 实例
- `src/kernel/node_daemon/`：node-daemon，`src/node_daemon.rs` 的 `node_main` 是收敛循环
- `src/kernel/node_daemon/src/active_server.rs`：激活服务
- `src/kernel/node_daemon/src/kevent_server.rs`：节点上的 kevent 服务
- `src/kernel/node_active/`：激活页面
- `src/kernel/sys_config_service/`：system-config
- `src/kernel/scheduler/`：调度器，`src/system_config_agent.rs` 是调度循环，`src/system_config_builder.rs` 是引导时写入的初始配置
- `src/kernel/verify_hub/`：verify-hub
- `src/kernel/kevent/`、`src/kernel/kmsg/`：事件通知与消息队列
- `src/kernel/task_manager/`、`src/kernel/workflow/`：任务管理与工作流服务
- `src/kernel/node_executor/`、`src/kernel/buckyos_agent_daemon/`：Agent 命令的执行端
- `src/kernel/node_updater/`：数据检查、迁移、备份与恢复
- `src/kernel/config_feed/`：配置订阅
- `src/kernel/computer_driver/`、`src/kernel/sqlite_schema/`：桌面操作驱动、SQLite 格式标记
- `src/kernel/klog/`、`src/kernel/klog_daemon/`、`src/kernel/slog/`、`src/kernel/slog_daemon/`：不随系统发布的日志复制与收集模块
- `src/kernel/kmsg/src/main.rs`：启动时登录失败即退出（“让它崩溃”的例子）
- `src/frame/control_panel/src/sys_log_mgr.rs`：`buckyos log` 背后的日志查询与导出
- `src/frame/control_panel/src/pre_install_reconciler.rs`：预装应用
- `src/frame/`：框架服务
- `src/apps/`：内置应用包
- cyfs-gateway 仓库：`src/apps/cyfs_gateway/`（网关程序）、`src/components/cyfs-gateway-lib/src/rtcp/`（rtcp）、`src/components/cyfs-sn/`（SN）
- BNS 仓库：`src/apps/bns/`, `src/components/bns-*/`
- buckyos-base 仓库：`src/name-lib/`、`src/name-client/`（DID 与名字解析）、`src/kRPC/`（kRPC）、`src/rbac/`（权限检查）、`src/buckyos-kit/src/log_util.rs`（日志目录、轮转与默认级别）
- cyfs-ndn 仓库：`src/ndn-lib/`、`src/named_store/`、`src/cyfs/`（CYFS 与 NamedStore）

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [总览与设计差异点](../../design/arch/01_overview.md)
- [BuckyOS 架构设计原则](<../../design/arch/BuckyOS 架构设计原则.md>)
- [系统架构图（drawio）](<../../design/arch/BuckyOS Architecture.drawio>)
- [网络与访问](../../design/arch/06_network_and_gateways.md)
- [数据落盘架构方向](<../../design/arch/buckyos 数据落盘架构方向.md>)
