# 系统默认服务

一个新激活的 Zone 里，默认运行着十几个系统服务，包括管理用户和应用的 control-panel、文件服务 nfs-server、消息中心 msg-center、AI 调用入口 AICC 等。浏览器里打开的 BuckyOS 桌面，以及上面的“文件”“MessageHub”“AI 中心”这些界面，背后都是这些服务。

本文逐个介绍这些服务：做什么，从哪里访问（服务名、网关路径、端口、桌面界面），数据放在哪里，用哪些命令查看或操作。读者是第一次接触 BuckyOS 的工程师、开发者和运维人员。读完后，你能把桌面上的一个界面、日志里的一个服务名、磁盘上的一个目录对应到具体的服务。

内核服务（system-config、调度器、node-daemon、verify-hub 等）只在一张简表里列出，细节见各自的内核文章。框架服务这一层的边界和共同约定（服务怎样登录、怎样声明数据、能访问什么）见[框架服务](frame-services.md)，本文不重复。

## 总览

### 什么算“默认服务”

Zone（用户拥有的一组设备构成的逻辑云）第一次启动时，调度器根据启动参数生成 system-config（Zone 的 KV 真相源）的初始内容，其中包括 13 个服务的规格，每个写在 `services/<服务名>/spec`：

`verify-hub`、`scheduler`、`task-manager`、`kmsg`、`repo-service`、`aicc`、`msg-center`、`nfs-server`、`aiworkspace`、`homestation`、`local-models`、`workflow`、`control-panel`。

本文说的“默认服务”就是这 13 个，再加上不需要规格、始终运行的几个内核进程（system-config、node-daemon、cyfs-gateway）。另有两类东西也随系统提供，但形态不同：

- Agent 运行时 OpenDAN 不是全局服务：每个 Agent 是由模板构造的应用，各自运行一个 OpenDAN 进程。
- 预装应用（文本编辑器、系统测试）和 Agent 模板 Jarvis 登记在 `system/install_settings` 里，由 control-panel 按普通应用的流程安装。

### 服务是怎样运行起来的

这 13 个服务走同一条部署路径：

1. 规格写在 `services/<服务名>/spec`，类型都是 `KernelServiceSpec`，每个服务期望 1 个实例。规格里声明了端口、对外路径（默认 `/kapi/<服务名>`），以及服务要用的 RDB 实例和应用对象桶。
2. 调度器为服务挑选节点（只考虑状态就绪的 OOD 和服务器类型的节点；OOD 是承载核心服务的节点），写进该节点的节点配置 `nodes/<节点>/config` 的 `kernel` 表。
3. 节点上的 node-daemon 读到节点配置，从 `$BUCKYOS_ROOT/bin/<服务名>/` 以宿主机进程启动对应程序。服务启动后定期把自己的实例状态（所在节点、端口）写到 `services/<服务名>/instances/<节点>`。
4. 调度器汇总各节点的实例，写出服务发现结果 `services/<服务名>/info`，并更新各节点网关的路由表。

所以 `src/frame/` 下的框架服务现在和内核服务一样，登记在节点配置的 `kernel` 表里，以宿主机进程运行。调度器把启用的系统服务加入 `system/rbac/policy` 的 `kernel` 组。调度器怎样推导这些配置，见[内核：调度器](kernel-scheduler.md)；启动的先后顺序见[内核流程：启动引导](flow-boot.md)；权限组见[权限与隐私](permission-and-privacy.md)。

### 启用和禁用

Zone 管理员在桌面的“应用服务”里打开“系统服务”，可以逐项启用或禁用 `aicc`、`aiworkspace`、`homestation`、`local-models`、`msg-center` 和 `repo-service` 这六个框架服务。所有内核服务（含 `kmsg` 和 `workflow`）以及框架服务中的 `control-panel`、`nfs-server` 都受保护。各项影响和验证步骤见[企业部署指南](../../sdk/zh_CN/enterprise/deploy.md#按需禁用系统服务)。

control-panel 的 `system.services.list` 只返回可管理的服务，每项包含 `service_id` 和 `enabled`。例如，要禁用 HomeStation，管理员用控制面板的 sudo 会话调用 `system.services.set_enabled`，传入 `{"service_id":"homestation","enabled":false}`。control-panel 只更新 `services/homestation/spec` 的 `enable` 字段。调度器随后清空该服务的节点列表，撤下对应的网关路由，node-daemon 停止进程。服务规格、设置和数据保留，重新启用时沿用。设置写入成功和进程完成启停之间有时间差。

### 怎样访问一个服务

浏览器和应用不直接连服务的端口，而是经过网关：浏览器访问 ZoneGateway（Zone 对外的入口，`80` / `443`），节点上的进程和容器里的应用访问本机的 NodeGateway（`127.0.0.1:3180`）。系统服务之间，目标在本节点就直连端口，否则也走 NodeGateway。网关按两种方式找到目标服务：

- 路径 `/kapi/<服务名>`：kRPC（系统服务之间的 RPC 协议）都走这条路径，在 Zone 的任何子域名下都可用。网关按服务名查服务发现表，转发到本机端口，或经 rtcp 隧道转发到另一个节点。
- 少数服务还占用 Zone 级的路径或子域名，例如文件协议 `/nfs/v1/*`、发表协议 `/home/*`、分享域名 `share.<zone>`。下文各节逐一列出。

服务的端口是节点内部的端口，不需要对外开放。`nfs-server`、`aiworkspace`、`local-models` 只监听 `127.0.0.1`，其余服务当前监听所有地址。完整的端口与防火墙建议见[路径与端口](../../sdk/zh_CN/enterprise/paths-and-ports.md)，网关路由的细节见[内核：cyfs-gateway](kernel-gateway.md)。

多数服务对每个请求先校验 verify-hub 签发的会话令牌，再按权限策略授权。有两处例外：kevent 的 HTTP 入口 `/kapi/kevent/*` 不要求令牌；kmsg 不校验调用方的令牌和权限。见 [kevent 与 kmsg](flow-kevent-kmsg.md)。

### 一览表

| 服务名 | 源码 | 端口 | 网关入口 | 桌面界面 | 日志目录 |
| --- | --- | --- | --- | --- | --- |
| `control-panel` | `src/frame/control_panel/` | 4020 | `/kapi/control-panel`、SSO 路径、`<zone>` 根，`www.` `sys.` `homestation.` `messagehub.` 子域名 | 桌面本身；设置、用户与 Agent、应用服务、诊断 | `control-panel` |
| `repo-service` | `src/frame/repo_service/` | 4000 | `/kapi/repo-service` | 应用服务里的上架 | `repo_service` |
| `task-manager` | `src/kernel/task_manager/` | 3380 | `/kapi/task-manager`、`/kapi/task-dispatcher` | 任务中心 | `task_manager` |
| `workflow` | `src/kernel/workflow/` | 4070 | `/kapi/workflow` | 工作流 | `workflow` |
| `nfs-server` | `src/frame/nfs_server/` | 4110 | `/kapi/nfs-server`、`/nfs/v1/*`、`/ndm/*`、`/bucket/*`、`/s3/*`、`/ndn/*`、`share.` `s3.` 子域名 | 文件、预览、我的内容 | `nfs_server` |
| `msg-center` | `src/frame/msg_center/` | 4050 | `/kapi/msg-center` | MessageHub、我的网络 | `msg_center` |
| `homestation` | `src/frame/homestation/` | 4130 | `/kapi/homestation`、`/home/*` | HomeStation | `homestation` |
| `aicc` | `src/frame/aicc/` | 4040 | `/kapi/aicc`、`/kapi/aicc/openai/v1`、`/kapi/aicc/anthropic` | AI 中心 | `aicc` |
| `local-models` | `src/frame/local_models/` | 4140 | `/kapi/local-models`、`/kapi/local-models/v1` | AI 中心的本地模型 | `local_models`、`model_runtime` |
| `aiworkspace` | `src/frame/aiworkspace/` | 4120 | `/kapi/aiworkspace`、`aiws-<工作区>.` 子域名 | AI 工作区 | `aiworkspace` |
| `kmsg` | `src/kernel/kmsg/` | 4030 | `/kapi/kmsg` | 无 | `kmsg` |
| `scheduler` | `src/kernel/scheduler/` | 3400 | `/kapi/scheduler` | 无 | `scheduler` |
| `verify-hub` | `src/kernel/verify_hub/` | 3300 | `/kapi/verify-hub` | 登录页 | `verify_hub` |

“日志目录”是 `$BUCKYOS_ROOT/logs/` 下的目录名，也是 `buckyos log` 的 `--service` 参数。它沿用程序名，和服务名不完全一样，例如 `msg-center` 的日志在 `msg_center/`。

## 内核服务（简表）

内核是 Zone 启动前就要工作的服务与库，这里只列入口和数据位置。

| 服务 | 做什么 | 入口与端口 | 数据 | 详见 |
| --- | --- | --- | --- | --- |
| system-config | Zone 的 KV 真相源：用户、设备、服务、权限、调度结果都写在这里 | 3200，`/kapi/system_config`；DID 文档解析路径 `/1.0/identifiers/*`、`/.well-known/*` | `local/system_config/` | [内核：system-config](kernel-system-config.md) |
| scheduler（调度器） | 从 system-config 读取现状，推导各节点配置、服务信息、权限和网关配置，再写回 | 3400，`/kapi/scheduler` | 自身不保存数据，结果都在 system-config 里 | [内核：调度器](kernel-scheduler.md)、[调度器的驱动力](flow-scheduler-loop.md) |
| node-daemon | 每个节点上的收敛进程：读本节点的节点配置，拉起或停止服务、应用和容器；同时承载本机的 kevent（内核事件通知，3181、3183，网关路径 `/kapi/kevent/*`）和 Node Executor（节点上的命令执行端，3184，只监听本机，节点设置里启用时才打开）；未激活时提供激活页（3182） | 无 kRPC 服务 | `local/node_daemon/` | [启动引导](flow-boot.md)、[kevent 与 kmsg](flow-kevent-kmsg.md) |
| verify-hub | 统一登录，签发和校验会话令牌 | 3300，`/kapi/verify-hub` | `data/var/verify-hub/sessions.db` | [权限与隐私](permission-and-privacy.md) |
| cyfs-gateway | Zone 和节点的网关：ZoneGateway（80 / 443）、NodeGateway（3180）、rtcp 隧道（2980） | 见左 | 配置在 `etc/`（`boot_gateway.yaml` 等）；证书等在 `data/var/cyfs_gateway/` | [内核：cyfs-gateway](kernel-gateway.md)、[rtcp](rtcp.md) |
| kmsg | 内核的可靠消息队列 | 4030，`/kapi/kmsg` | `local/kmsg/` | [kevent 与 kmsg](flow-kevent-kmsg.md) |

system-config、node-daemon 和 cyfs-gateway 不在那 13 个服务规格里：node-daemon 由宿主操作系统启动，system-config 和 cyfs-gateway 由 node-daemon 在启动引导阶段直接拉起，它们是其余服务能被调度的前提。

## 框架服务与其他系统服务

下面介绍八个框架服务（`src/frame/`），以及应用常用的两个内核服务 task-manager 和 workflow（`src/kernel/`）。

各节的“数据”按[内核：RDB、DFS 与 NamedStore](kernel-storage.md)的分类写：

- RDB 实例：服务的关系数据库。服务的 `user_data` 分区在 `$BUCKYOS_ROOT/data/<服务名>/`，`local` 分区在 `$BUCKYOS_ROOT/local/<服务名>/`。
- 应用对象桶（bucket）：服务保存对象的命名空间，也决定对象保留多久。用户级的桶 ID 是 `user/<服务名>/<用户>/<桶名>`，Zone 级的是 `zone/<服务名>/_/<桶名>`；内容本体在节点的 NamedStore（按对象 ID 保存命名对象的存储）里。
- 设置：`services/<服务名>/settings`，在 system-config 里。

下文的相对路径都在 `$BUCKYOS_ROOT` 下。

### control-panel：用户、设备、应用和 Agent 的管理入口

control-panel 是 Zone 的资源管理服务，用户、设备、应用、Agent 的写操作都经过它：一次逻辑上的写往往要在一个事务里改 system-config 的多个键（例如创建用户要同时写 `users/<uid>/settings`、`doc`、`key`、`profile`），收在一个服务里，客户端就不必各自拼事务。它访问受保护路径时用调用者自己的令牌，权限仍按调用者判断。

它还负责：应用的安装、升级、卸载和启停（每次安装是 task-manager 里一个可恢复的任务），从模板创建 Agent；登录页背后的 `auth.*` 方法和单点登录（SSO）回调；托管桌面（WebUI）并保存每个用户的桌面状态；管理员启用哪些扩展工具包（ffmpeg、pandoc、Python 等）；只读诊断（系统状态、网关、容器、日志、诊断包）；系统启动后安装预装应用。

入口：

- kRPC：`/kapi/control-panel`，端口 4020。方法按领域分组，如 `user.*`、`user_group.*`、`agent.*`、`apps.*`、`auth.*`、`sso.*`、`system.*`、`ext_tools.*`、`zone.*`。
- SSO 路径：`/sso_callback`、`/sso_refresh`、`/sso_logout`、`/sso/oauth/*`、`/sso/did_start`、`/sso/did_callback`。网关把这些路径固定转给 control-panel。
- 静态网页：`/` 下是桌面，文件在 `bin/control-panel/web/`。网关把 Zone 根域名 `<zone>` 以及 `www.<zone>`、`sys.<zone>`、`homestation.<zone>`、`messagehub.<zone>` 都交给 control-panel，由它返回桌面页面。根域名的这条映射写在 `services/gateway/settings` 的快捷方式 `_` 里。

数据：

- 主要数据在 system-config 里：`users/<uid>/*`（用户、桌面状态、应用规格、Agent），以及 control-panel 自己的记录 `services/control_panel/*`（用户邀请、外部登录来源、应用变更等）。它没有 RDB 实例。
- 本地文件：外部账号登录（OAuth）的状态 `data/var/control-panel/oauth.sqlite`，配置订阅的缓存 `data/var/control-panel/config_feed/`；用户的桌面文件夹 `data/home/<用户>/Desktop/`，里面的快捷方式（`.lnk`）和小组件（`.widget`）由 control-panel 写入。
- 桶：`user/control-panel/<用户>/wallpapers`（桌面壁纸）；Zone 级的 `packages`、`package_objects`（已安装应用的包和元数据对象）、`agent_templates`（用命令行安装的 Agent 模板）、`pikg_staging`（安装前暂存的包，保留 1 天）。

创建 Agent 或安装系统预装应用时，control-panel 会把安装包登记到 `pikg_staging`。如果建立连接失败且未超时，control-panel 会自动重试登记，最多 3 次。创建 Agent 时若仍出现 `runtime_stage_failed`，且错误指向 `/kapi/nfs-server`，请检查文件服务。服务恢复后，在原创建页面点“重试”即可保留名字并从失败步骤继续。

命令行：`buckyos app`（应用）、`buckyos agent`（Agent）、`buckyos runtime`（Agent 的运行环境）、`buckyos ext-tools`（扩展工具）、`buckyos executor`（轻量设备与执行端）、`buckyos log`（系统日志）、`buckyos diagnostic`（诊断包）、`buckyos system`（系统状态和版本）都由 control-panel 应答。

### repo-service：本 Zone 的包仓库

repo-service 是 Zone 在 Content Network（内容的发布、收录与传播网络）里的本地节点。它记录本 Zone 知道哪些命名对象（收录）、实际持有哪些（钉住），以及每个内容的来源、收录、下载和安装证明。它只管本地记录，不负责网络传输。

管理员可以把自己的 `.pikg` 包放进本 Zone 的 Repo，供安装应用和启用扩展工具时使用。应用的 DID 属于本 Zone 时，上架也会发布 App DID。control-panel 用 Zone 的 OOD 密钥签 AppDoc，登记到本 Zone 的 DID 解析服务，别的 Zone 就能核对这个应用的包是谁发布的。

上架不会自动创建下载链接。在“应用服务 → 我上架的包”中，发布者可以为某个版本选择“分享此版本”。control-panel 核对上架人和包的内容 ID 后，nfs-server 直接分享 Repo 中的原包。发布新版不会改变旧链接的内容。下架会先撤销该版本的所有货架链接，再取消钉住，已安装的副本和 App DID 都保持不变。

- 入口：`/kapi/repo-service`，端口 4000。方法有 `store`、`collect`、`pin`、`unpin`、`add_proof`、`resolve`、`list`、`serve` 等。
- 数据：RDB 实例 `repo-service-main`（`data/repo-service/repo-service-main.db`）；钉住的内容本体由 Zone 桶 `zone/repo-service/_/packages` 保留。
- 界面：桌面的“应用服务”里上架和下架包，经 control-panel 写入 repo-service。
- 命令行：`buckyos app publish`、`app published`、`app unpublish`（货架）；`buckyos ext-tools import`（把构建好的扩展工具包放进 Repo）。

### task-manager：统一的任务

安装应用、Agent 处理一轮对话、一次工作流运行、一条等用户确认的通知，都是异步的工作。task-manager 为它们提供同一种抽象 Task：从接受到完成，一件事始终是同一个对象，换了执行者、等待授权或暂停都不换 ID。界面和命令行因此用同一套方式列出、等待、取消和重试各种工作。

同一个进程里还有任务分发中心（Task Dispatch Center）：执行方预先登记自己能处理的任务类型，分发中心按登记主动把任务交给它们（先 offer，再 activate），执行方不轮询、不抢任务。

- 入口：`/kapi/task-manager`（任务）和 `/kapi/task-dispatcher`（分发），端口都是 3380。任务变化会发 kevent（`/obj/taskmgr/<task_id>/changed` 等），但事件只是加速，真相以数据库为准。
- 数据：RDB 实例 `task-mgr-main` 有两个分区，按任务的存储域分开：用户任务在 `data/task-manager/task-mgr-main.db`，系统任务在 `local/task-manager/task-mgr-main.db`，一棵任务树只在一个分区里。分发中心的 RDB 实例 `task-dispatcher-main` 在 `local/task-manager/task-dispatcher-main.db`。
- 界面：桌面的“任务中心”（`/taskcenter`）。
- 命令行：`buckyos task list`、`task get`、`task wait`、`task cancel`、`task retry`。

`get_task` 读取最新进度。短任务已结束或客户端断线重连后，用 `list_task_events` 回看每次上报。可以查看进度的调用者能在 `ProgressReported` 事件的 `payload.progress` 中读到该次上报的有效计数，以 `task_revision` 区分各次修订。旧记录或没有有效计数的事件不补填最新值。详见[回看任务进度](../../sdk/zh_CN/runtime.md#回看任务进度)。

### workflow：工作流编排

workflow 是编排器：给它一个工作流定义（DSL 写成的模板）和输入，它创建一次 Run，按依赖逐步推进。具体能力通过适配器调用其他服务（如 `service::aicc.*`）；每个 Run 和它的步骤同步成 task-manager 里的一棵任务树，状态和错误以任务为准。

服务内置只读的系统定义 `media.understand` 和 `media.page`。Agent 理解媒体文件时用的是 `media.understand`：它按要交给的模型判断这个文件，返回一个模型能收的文件（原文件、缩小的图片、转换格式的录音、转写文本、Office 文档转出的 PDF），或者一个文件夹（PDF 的分页文字和页图、分段转写的长录音、视频的语音文字和分段截图）。`media.page` 把网页转换成 PDF 或图片。结果按步骤缓存，同样的转换只做一次。

workflow 还管理计划任务（`cron`、`once`、`run_every`）：每次触发，在计划的根任务下创建一个子任务，交给拥有该任务类型的服务执行；计划和触发记录都保存在 task-manager 里。

- 入口：`/kapi/workflow`，端口 4070。
- 数据：`data/srv/workflow/workflow.db`（步骤缓存索引、服务启动代数、正在执行的记录）；桶 `zone/workflow/_/artifacts`（转换产物，保留 30 天）和 `zone/workflow/_/scratch`（运行时冻结的输入，保留 7 天）；函数对象和结果对象在 NamedStore 里。
- 界面：桌面的“工作流”。
- 命令行：没有专门的子命令。Run 的状态可以用 `buckyos task` 查看。

> **规划（部分实现）：** 设计要求工作流定义、Run 的节点输出和事件流都持久化，服务重启后从持久数据恢复未结束的 Run。当前只有步骤缓存索引和执行记录写在 `workflow.db` 里，计划任务保存在 task-manager 里；用户提交的定义和 Run 的事件流只保存在进程内存中，服务重启后不保留。系统定义每次启动时重新加载。

### nfs-server：文件与对象

nfs-server 是 Zone 的文件服务。它通过 NFSP（NamedFileSystem Protocol，BuckyOS 的文件协议）把 `$BUCKYOS_ROOT/data/` 作为 `cyfs:///` 提供出来：`data/` 下每个可见的一级目录（`home/`、`srv/` 等）是一个导出根。每个请求先校验调用者的会话令牌，再按路径的访问控制授权：Zone 所有者有全部权限，用户管理自己的 `home/<user_id>`，其他路径靠授权记录，匿名访问只到公开内容。

文件之外，nfs-server 也是对象数据面的宿主：

- 上传：经 `/ndm/*` 上传文件和目录，结果是命名对象。
- 应用对象桶：所有服务和应用的桶都由它管理，包括 `bucket.*` 方法、数据面 `/bucket/v1/<bucket_id>/<key>` 和 S3 兼容接口（`https://<zone>/s3` 或 `https://s3.<zone>`）。
- 跨 Zone 读取：`/ndn/<obj_id>` 按对象 ID 只读，用于公开内容和带令牌的分享。
- 分享链接：`share.*` 方法，链接在 `share.<zone>/s/<token>`。
- 预览档和缩略图，以及定期回收没有被任何桶或租约保留的对象。
- 评分：每个用户给文件打 0–5 分（NFSP `rating.set` / `rating.get`），按文件内容记，同一张照片在“文件”和各个 AI 工作区里是同一份分数；系统服务可以代用户写。

入口：`/kapi/nfs-server`（kRPC），以及 Zone 级路径 `/nfs/v1/*`、`/ndm/*`、`/bucket/*`、`/s3/*`、`/ndn/*`、`/kapi/dfs/*`，子域名 `share.<zone>`、`s3.<zone>`。服务只监听 `127.0.0.1:4110`。NFSP 和 `/ndn/` 是跨 Zone 的通用协议，所以不放在 `/kapi/<服务名>` 之下。

数据：

- `data/.fsdb/`：文件元数据库、复制任务、上传会话和暂存目录。以 `.` 开头，因此不出现在导出目录里。
- RDB 实例 `bucket-index`（`data/nfs-server/bucket-index.db`）：全 Zone 应用对象桶的索引。
- Zone 桶：`shares`（分享的快照）、`preview-cache`（预览档）、`public-objects`（公开的对象）、`public-cache`（缓存的他处公开内容，可随时淘汰）。
- 设置：`services/nfs-server/settings`。

界面：桌面的“文件”“预览”和“我的内容”（自己的分享）；“设置”的存储页可以立即触发一次回收。

命令行：`buckyos bucket`（桶的读写、S3 密钥）、`buckyos share`（分享链接）。

### msg-center：消息中心

msg-center 是以 DID（去中心化身份标识）为地址、存储转发的个人消息系统，更像为个人服务器和 Agent 升级的电子邮件，而不是即时通信服务器。可靠性优先于吞吐：消息先作为不可变对象持久化，再按确定的规则投递，失败可以重试，重启、断网后能从持久状态恢复；在线连接和事件推送只是加速信号。

它的职责包括：

- 收件箱、发件箱和投递队列，包括向其他 Zone 的投递；界面看到的“会话”是从这些记录派生的视图，可以随时重建。
- 联系人与好友请求。
- 群：由群主的 Zone 托管的自托管群。
- 系统通知：其他服务用 `notify.*` 给用户发通知；需要用户回答的通知同时是 task-manager 里的一个任务。
- 外部消息通道：例如 Telegram 隧道，由 `services/msg-center/settings` 的 `telegram_tunnel` 配置。

入口：`/kapi/msg-center`，端口 4050。方法分组有 `msg.*`、`contact.*`、`group.*`、`notify.*` 等。子域名 `messagehub.<zone>` 由 control-panel 返回桌面页面，作为 MessageHub 单独的源使用，例如访客经分享链接进入的 `/messagehub/guest`。

数据：

- RDB 实例 `msg-center-main`（`data/msg-center/msg-center-main.db`）：信箱记录、投递记录、联系人、群和各种索引。
- 桶：`zone/msg-center/_/messages`（消息对象）、`zone/msg-center/_/attachments`（附件）、`user/msg-center/<用户>/collected`（用户收藏的附件）。

界面：桌面的“MessageHub”（`/messagehub`）和“我的网络”（联系人、好友、群）。

命令行：`buckyos` 没有专门的子命令。

如何为自托管群开发扩展，见[自托管群扩展](../../sdk/zh_CN/app-self-host-group.md)。

### homestation：个人主页与信息流

homestation 是 HomeStation 的后端：每个用户的发表流、投递收件箱和阅读管线。一个服务为 Zone 里所有用户服务，每个用户有自己的主页 `https://<zone>/home/<user>`，在这里发表内容、关注其他发布者（另一个 Zone 的用户，或 RSS、网页来源），收到的内容经筛选进入阅读列表；Zone 另有汇总列表 `/home/~zone`。它用 OOD 的设备密钥替所有用户签名，从 msg-center 读取用户的联系人。

- 入口：Zone 级协议路径 `/home/*`（主页、发表流、条目、对象、评论、投递入口），由服务自己鉴权；用户本人的 kRPC 走 `/kapi/homestation`（`portal.*` 方法对任何人开放）。端口 4130。
- 数据：RDB 实例 `homestation-main`（`data/homestation/homestation-main.db`），所有用户共用一个库；每个用户一组桶 `user/homestation/<用户>/<桶名>`，保存发表的内容、关注内容的副本、派生文件、未发表的上传（`scratch`，保留 7 天）和 Agent 维护的阅读来源库（`spider`）；设置 `services/homestation/settings`。
- 界面：桌面的“HomeStation”（`/homestation`）；`homestation.<zone>` 由桌面打开 Zone 的默认信息流。
- 命令行：`buckyos` 没有专门的子命令。

### aicc：AI 调用入口

AICC（AI Compute Center）是 Zone 统一的 AI 调用入口。应用和 Agent 按“用途”（如 `llm.summarize`、`embedding.text`）调用 AICC，由它选择 Provider（提供模型调用的服务方，云服务或本地模型）和模型、执行请求、归一结果，并记录用量、按 AI 积分计费。几个要先知道的行为：

- 用途到模型的对应由用途表决定，可以在 Zone、路由组和用户三层设置。调用失败时默认不换模型或 Provider，只有用途上设置了“不可用时”的策略才换一次。
- 除了 kRPC，AICC 还提供 OpenAI 兼容的接口 `/kapi/aicc/openai/v1`（`/chat/completions`、`/models`、`/embeddings`、`/images/generations`、`/images/edits`、`/audio/speech`、`/audio/transcriptions`、`/videos`）和 Anthropic 兼容的接口 `/kapi/aicc/anthropic`（`/v1/messages`、`/v1/models`），用 `bkai_` 开头的 API Token 鉴权，给不认识 BuckyOS 的软件或另一个 Zone 的 AICC 使用。只接受精确模型名，不支持流式；参数规则见 `src/frame/aicc/protocol_clients.md`。
- 模型、Provider 等元数据来自签名的配置订阅：系统预装一份，叠加订阅源和本地设置，结果缓存在 `data/aicc/config_feed/`。
- 用户跨区迁移后，`usage.query` 默认保留迁入的历史用量。跨区汇总时，对统计期内产生用量的每个 Zone 使用相同的时间范围，每页都传 `filters.local_only: true`，只统计该 Zone 产生的用量。

入口：`/kapi/aicc`，端口 4040。

数据：

- RDB 实例 `aicc-usage-log`（`data/aicc/aicc-usage-log.db`）：用量事件、执行记录、积分账户与流水、策略、路由组、价格、API Token、个人音色。
- 每个用户的桶 `user/aicc/<用户>/outputs`（生成的文件，保留 7 天）和 `inputs`（请求带的资源，保留 1 天）。
- 设置 `services/aicc/settings`：Provider 实例、路由等。

界面：桌面的“AI 中心”（“提供商”“模型”“路由管理”“用途”“用量”“配额策略”“AI 点数”“价目表”等页面）。

命令行：`buckyos ai`，包括 `ai providers`、`ai routing`、`ai usecase`、`ai usage`、`ai credit`、`ai token` 等。

AICC 在 AI OS 里的位置，见 [AI OS 概述](aios-overview.md)。

### local-models：本地模型

local-models 让 Zone 用自己的硬件跑模型。一个本地模型由两部分组成：

- 权重模型（某个模型的一个量化档）是类型为 `model` 的标准 App，和其他应用一样安装、卸载。
- 推理引擎（llama.cpp 的 `llama-server`，Apple Silicon 上还有 mlx）由扩展工具包 `ext-model-loader` 提供，节点用到时才下载。

模型 App 的实例是某个节点上的“引擎进程加权重”，占用该节点内存池的预留量，由调度器分配、node-daemon 启动。local-models 服务本身管已安装模型的目录和运行设置、按需加载与空闲退出，以及推理入口：模型没在运行时，入口先申请资源、等实例启动再转发；模型空闲超时、且同一内存池上有别的模型在等，才让出资源。AICC 把它当成一个名为 `local` 的普通 Provider，精确模型名形如 `qwen3.5-4b@local`。

入口：

- 推理：`/kapi/local-models/v1`，Bearer 鉴权（key 在服务设置里，由 AICC 使用）。`GET /models` 列出已安装的模型；其余路径（如 `/chat/completions`、`/embeddings`）按请求体里的 `model` 找到模型，把请求原样转发给它的引擎实例，不做协议转换。引擎进程只监听 `127.0.0.1`，端口由调度器分配。
- 管理：`/kapi/local-models` 上的 kRPC，如 `hardware.get`、`catalog.list`、`deploy.options`、`model.list`、`model.set`、`model.load`、`model.unload`，除 `model.list` 外只对管理员开放。服务只监听 `127.0.0.1:4140`。

数据：

- 没有数据库。装了哪些模型看 system-config 里类型为 `model` 的 App；设置在 `services/local-models/settings`。
- 权重在 `data/cache/local-models/weights/<内容 ID>/`：放在 cache 分区，因为随时可以重新下载；同时登记在节点的 NamedStore 里，不占第二份磁盘。引擎在扩展工具的 `tools/online/<在线项>/` 下，卸载模型时不删除。
- 节点侧的运行状态在 `local/model_runtime/`，引擎日志在 `logs/model_runtime/<模型 AppId>.log`。

界面：桌面“AI 中心”里的本地模型页。

命令行：模型 App 的安装、卸载和查看与其他应用一样用 `buckyos app`（`app list` 会列出类型为 `model` 的 App）。

### aiworkspace：AI 工作区

aiworkspace 是 AiWorkspace（人和 Agent 一起编辑的结构化工作区）的后端。一个工作区里有画布、表格、富文本和各种控件；服务负责保存文档和全部历史、校验和应用每一次提交、管理共享和权限、管理模板库和扩展控件，并编排许愿格（写下一个要求、由 Agent 执行并把结果写回的格子）的运行。

服务自己不调用模型、也不运行程序：许愿格的每一步在执行端（浏览器或某个 Agent）上完成，服务交出预算和上下文、收回结果，权限和计费跟着真正执行的一方走。

- 入口：`/kapi/aiworkspace`，服务只监听 `127.0.0.1:4120`，每个请求由服务自己校验会话令牌。每个工作区还有自己的源 `aiws-<工作区 ID>.<zone>`，同样由 aiworkspace 应答。
- 数据：在 `data/aiworkspace/` 下。每个工作区一个目录 `workspaces/<工作区 ID>/`，其中 `doc.sqlite` 是可导出的文档本身，`local.sqlite` 是不随导出的授权、锁和运行记录；删除或替换掉的工作区在 `trash/` 里保留 30 天。资源、快照和版本对象在 NamedStore 里，由每个用户的桶 `user/aiworkspace/<用户>/assets`、`objects` 保留；控件库的包在 `library` 桶，导出文件在 `exports` 桶（保留 7 天）。设置在 `services/aiworkspace/settings`。
- 界面：桌面的“AI 工作区”（`/workspace`）。
- 命令行：`buckyos aiws`，可以按路径查找和读取工作区、用 SQL 查询表格、写入内容、管理模板和扩展控件，Agent 也用它领取和执行许愿格。

工作区的概念和模型见 [AiWorkspace](aiworkspace.md)。

### OpenDAN：Agent 运行时

OpenDAN 是 Agent 的运行时，不是一个全局服务。每个 Agent 都是由 Agent 模板（如 Jarvis）构造出来的独立应用：AppId 就是 AgentId，实例是 `<agent_id>@<owner>`。创建 Agent 时，control-panel 用模板构造应用并为创建者安装；node-daemon 随后启动它，通常在容器里运行 `opendan` 程序。一个 `opendan` 进程只托管一个 Agent 和它的 Agent Session（Agent 处理一件事的执行单元）。Agent 内核在 `libopendan` 等库里，见 [xllm：Agent Runtime](xllm-agent-runtime.md) 和 [Agent Session](agent-session.md)。

- 入口：每个 Agent 的 kRPC 在 `/kapi/<agent_id>`，网关按服务发现表转发到这个 Agent 的进程。Agent 自带的网页界面和普通应用一样，在构造应用安装时分到的子域名下（分配规则见[应用层：应用分类](app-layer.md)）。程序和网页文件安装在 `bin/opendan/`。
- 数据：AgentRoot（模板、Session、记忆、工作区和已安装的 skill）在 `data/home/<owner>/agents/<agent_id>/`；Agent 的记录在 system-config 的 `users/<owner>/agents/<agent_id>/spec`、`settings`、`profile`、`info`；Agent 产出的文件绑在桶 `user/<agent_id>/<owner>/artifacts` 里。
- 界面：桌面的“My Agent”（创建和进入自己的 Agent）、“用户与 Agent”、“Agent 浏览器”；和 Agent 对话在 MessageHub 里。
- 命令行：`buckyos agent`（列出、查看、设置 Agent，经 control-panel）、`buckyos skill`（Agent 的 skill，直接调用该 Agent 的 `/kapi/<agent_id>`）、`buckyos runtime`（Agent 可以使用的运行环境）。

## 系统应用

### 桌面（WebUI）

浏览器里打开的 BuckyOS 桌面同时是 Zone 的控制面板，源码在 `src/frame/desktop/`，构建后安装到 `bin/control-panel/web/`，由 control-panel 提供。它不是一个单独安装的 App，而是一组内置界面，各自调用对应的服务：

| 桌面界面 | 主要后端 |
| --- | --- |
| My Agent、Agent 浏览器 | control-panel、OpenDAN |
| MessageHub、我的网络 | msg-center |
| AI 工作区 | aiworkspace |
| AI 中心 | aicc、local-models |
| 我的SN | control-panel、aicc、SN |
| HomeStation | homestation |
| 文件、预览、我的内容 | nfs-server |
| 应用服务 | control-panel、repo-service |
| 设置、用户与 Agent、诊断 | control-panel（设置也写各服务的设置） |
| 任务中心 | task-manager |
| 工作流 | workflow |

“我的SN”只对 Zone 文档中指定了 SN 的主人开放。用激活码、钱包激活或助记词恢复的 Zone 都适用。新桌面会显示快捷方式。升级保留原布局，主人可以在“全部应用”里打开它，或在设置中补回缺少的默认桌面项目。

账号页显示 SN 账号、AI 余额、AICC 服务器和中继服务器。中继信息来自节点缓存，AI 服务状态来自本机 AICC。SN 暂时不可用时，仍可查看已知信息。自搭 SN 没有提供的余额和管理功能会隐藏。

误删 `sn-aicc-provider` 后，主人可以在“我的SN”的“SN Router”一栏点击“恢复并启用”。如果只是停用了这个 Provider，点击“启用”即可，原配置和访问策略不变。同名实例与当前 SN 的配置不符时，请在 AI 中心检查。

点击“充值”或“管理账号”会打开 SN 网站。AI 中心里 SN Router 的相应按钮使用同一个入口。同源页面通过设备登录获取一次性链接，不需要输入 SN 密码。目标站点不同或获取链接失败时，浏览器直接打开目标页面，可能需要手动登录。返回账号页后会刷新余额。

每个内置界面也可以作为独立页面打开：`/messagehub`、`/homestation`、`/workspace`、`/taskcenter` 有专门的地址，其他是 `/app/<界面 ID>`（如 `/app/settings`）。桌面还提供登录页 `/login`，以及供其他应用调用的系统对话框 `/sysdlg/*`（选择文件、安装应用、分享、添加好友等）。

从外部链接打开 `/sysdlg/saveas` 后，核对下载主机、文件名和保存位置，再点“保存文件”。默认目录为个人主目录下的 Downloads，可以选择主目录内其他可写文件夹。只支持直链，来源页面由对方提供，尚未验证。安装应用和保存文件都能在确认前换一个 Zone。忘记密码时，Zone 所有者可从登录帮助打开 BuckyOS App，也可用手机扫码进入重设对话框。

### 预装应用

`system/install_settings` 的 `pre_install_apps` 列出随系统安装的应用。它们的包在 `data/cache/` 下，control-panel 在系统服务就绪后按普通应用的流程安装：

- 文本编辑器（Text Editor，`text-editor.buckyos.bns.did`）：静态网页应用，由网关直接提供，地址 `text-editor.<zone>`。用户的桌面文件夹第一次创建时，会放进它的快捷方式。源码在 `src/apps/text_editor/`。
- 系统测试（BuckyOS System Test，`buckyos-systest.buckyos.bns.did`）：脚本应用，在 node-daemon 启动的应用环境里运行，用来检查应用身份、网关、kevent、任务等系统能力是否工作。源码在 `src/apps/sys_test/`。

应用类型的区别见[应用层：应用分类](app-layer.md)。

### Agent 模板 Jarvis

`system/install_settings` 的 `agent_templates` 列出内置的 Agent 模板，目前是 Jarvis（`jarvis.buckyos.bns.did`，包在 `data/cache/` 下）。模板只用来创建 Agent，本身不会作为运行中的实例安装。用户用命令行另装的模板保存在 control-panel 的 `agent_templates` 桶里。模板的源码在 `src/apps/jarvis_agent/`。

### 激活页

节点还没有激活（第一次绑定所有者、身份和域名）时，node-daemon 在 3182 端口提供激活页，页面文件在 `bin/node-active/`，源码在 `src/kernel/node_active/`。激活完成后就不再需要它。

## 随系统安装、默认不运行的程序

`$BUCKYOS_ROOT/bin/` 下还有几个程序随系统安装，但不在调度器的默认服务里：

- `node-updater`：检查、迁移、备份和恢复本机的 BuckyOS 数据，安装和升级时调用，用法见[关键数据与备份恢复](../../sdk/zh_CN/enterprise/backup-and-key-data.md)。
- `buckyos-agent-daemon`：在不属于 Zone 节点的 Linux、macOS、Windows 电脑上运行的执行端，让 Agent 能在这台电脑上执行命令和操作文件，接入地址由 Zone 签发（桌面“设置”，或 `buckyos executor`）。
- `buckyos`：命令行工具，本文提到的各种 `buckyos <模块>` 命令都是它。

## 查看服务状态

下面的命令都是只读的，在已安装 BuckyOS 的节点上运行（程序是 `$BUCKYOS_ROOT/bin/buckyos`）。没有其他身份时，它使用本机的设备身份；在脚本里（非交互）运行时，要加全局参数 `--yes` 确认这一点，否则报 `CONFIRMATION_REQUIRED`。在开发机上以用户身份连 Zone 的做法见[搭建开发环境](../../sdk/zh_CN/dev-environment.md#让-cli-连上-zone)。

```bash
# Zone 的总体状态、system-config 里登记的服务键、系统版本
buckyos --yes system status
buckyos --yes system info

# system-config 里登记的服务，以及某个服务的规格、服务发现结果和实例
buckyos --yes system-config list services
buckyos --yes system-config get services/aicc/spec
buckyos --yes system-config get services/aicc/info
buckyos --yes system-config list services/aicc/instances

# 有日志的服务，以及按服务查询日志
buckyos --yes log services
buckyos --yes log query --service msg_center --level error --limit 100
buckyos --yes log tail --service aicc
```

几点说明：

- `system status` 的 `services` 只是 system-config 里 `services/` 下的键名，`status` 目前总是 `unknown`，不反映是否在运行。CPU、内存、磁盘或交换区用量超过 85% 时，`warnings` 里会列出，`state` 变成 `warning`（超过 95% 是 `critical`）。
- 服务实际运行在哪些节点、端口是多少，看 `services/<服务名>/info` 的 `node_list`。
- `system-config list services` 除了这里介绍的服务，还会列出应用实例（`<AppId>@<用户>`，本地模型也在其中）、网关设置 `gateway`，以及 control-panel 自己的记录 `control_panel`。
- `log tail` 持续输出新的日志条目，按 Ctrl-C 结束。

在开发环境里，仓库根目录的 `uv run src/check.py` 会检查激活状态、关键进程和端口（网关 80 与 3180、system-config 3200、verify-hub 3300、control-panel 4020、workflow 4070），见[搭建开发环境](../../sdk/zh_CN/dev-environment.md)。

## 对应实现

- `src/kernel/scheduler/src/main.rs`：启动时生成初始 system-config，依次加入各默认服务
- `src/kernel/scheduler/src/system_config_builder.rs`：各默认服务的规格、端口、RDB 实例、桶声明和默认设置
- `src/kernel/scheduler/src/system_config_agent.rs`：网关的服务发现表和子域名映射（`sys`、`www`、`homestation`、`messagehub`、`share`、`s3`、`aiws`、应用与 Agent），以及权限策略里服务的 `kernel` 组
- `src/kernel/scheduler/src/scheduler.rs`：服务实例的节点筛选
- `src/rootfs/etc/boot_gateway.yaml`：网关的路由规则，`/kapi/<服务名>` 与 Zone 级路径到服务的映射
- `src/rootfs/etc/scheduler/boot.template.toml`：`system/install_settings`（预装应用、Agent 模板）与网关快捷方式
- `src/bucky_project.yaml`：构建模块和安装到 `bin/` 下的目录
- `src/kernel/buckyos-api/src/`：各服务的服务名、端口、RDB 实例与桶声明常量（`control_panel.rs`、`repo_client.rs`、`task_mgr.rs`、`task_dispatcher.rs`、`workflow_service.rs`、`nfs_share.rs`、`bucket_client.rs`、`msg_center_client.rs`、`homestation_client.rs`、`aicc_client.rs`、`aicc_usage_log.rs`、`local_models.rs`、`aiworkspace_client.rs`、`msg_queue.rs`、`kevent_client.rs`、`node_executor.rs`、`lib.rs`）
- `src/kernel/buckyos-api/src/runtime.rs`：服务数据目录的约定，服务实例状态的上报（`services/<服务名>/instances/<节点>`）
- `src/kernel/buckyos-api/src/app_mgr.rs` 中的 `KernelServiceSpec::OPTIONAL_SERVICES` 列出允许禁用的服务
- `src/kernel/node_daemon/src/kernel_mgr.rs`、`service_pkg.rs`：从 `bin/<服务名>/` 启动服务，按可执行文件路径识别和停止进程
- `src/kernel/node_daemon/src/active_server.rs`：激活页（3182）
- `src/kernel/node_daemon/src/node_executor_host.rs`：Node Executor（3184）
- `src/kernel/node_daemon/src/model_runtime/`：本地模型引擎进程
- `src/kernel/sys_config_service/`：system-config
- `src/kernel/verify_hub/`：verify-hub
- `src/kernel/kmsg/`：kmsg
- `src/kernel/kevent/`：kevent
- `src/kernel/task_manager/`：task-manager 与任务分发中心
- `src/kernel/workflow/`：workflow；`src/kernel/workflow/src/system_defs.rs` 是内置的 `media.*` 定义，`state.rs` 是定义与 Run 的进程内状态，`persistence.rs` 是 `workflow.db`，`scheduled_task_manager.rs` 是计划任务
- `src/frame/control_panel/`：control-panel；`pre_install_reconciler.rs` 安装预装应用，`agent_mgr.rs` 创建 Agent，`app_shelf.rs` 是货架，`ext_tools_mgr.rs` 是扩展工具，`desktop_folder.rs` 是桌面文件夹，`sn_account.rs` 提供 SN 账号状态和网页入口，`dashboard.rs` 是 `system.status`
- `src/frame/repo_service/`：repo-service
- `src/frame/control_panel/src/system_services.rs`、`src/frame/desktop/src/app/app-service/`：系统服务开关和桌面入口
- `src/frame/nfs_server/`：nfs-server
- `src/frame/msg_center/`：msg-center
- `src/frame/homestation/`：homestation
- `src/frame/aicc/`：AICC；`src/frame/aicc/src/protocol_server/` 是 OpenAI 兼容接口
- `src/frame/local_models/`：local-models
- `src/frame/aiworkspace/`：aiworkspace
- `src/frame/opendan/`：OpenDAN（Agent Loader）；`src/frame/lib_opendan/`：Agent 内核库
- `src/kernel/node_updater/`：node-updater
- `src/kernel/buckyos_agent_daemon/`：buckyos-agent-daemon
- `src/frame/desktop/`：桌面（WebUI）；`src/app/registry.tsx` 是内置界面，`src/models/desktopFolder.ts` 是默认桌面，`src/app/standalone/address.ts` 是独立页面地址
- `src/kernel/node_active/`：激活页
- `src/apps/text_editor/`、`src/apps/sys_test/`、`src/apps/jarvis_agent/`：预装应用与 Jarvis 模板
- `../buckyos-websdk/cli/modules/`：`buckyos` 命令行各模块

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [Control Panel Service](../../design/control_panel/Control_Panel_Service.md)、[Control Panel Durable Data Schema](<../../design/control_panel/Control Panel Durable Data Schema.md>)
- [RepoService 技术需求](<../../design/repo_service/Repo v2.md>)、[Repo Service Durable Data Schema](<../../design/repo_service/Repo Service Durable Data Schema.md>)
- [TaskMgr 2.0](<../../design/task_mgr/task-mgr 2.0.md>)、[Task Dispatch Center](../../design/task_mgr/task_dispatch_center.md)
- [Workflow Service](<../../design/workflow/workflow service.md>)、[工作流的定时触发器和计划任务管理](../../design/workflow/workflow的定时触发器和计划任务管理.md)
- [Share Durable Data Schema](<../../design/nfs_server/Share Durable Data Schema.md>)、[应用对象桶 Bucket 设计](<../../design/arch/应用对象桶 Bucket 设计.md>)
- [MessageCenter 设计](<../../design/message_hub/Message Center.md>)、[Message Center Durable Data Schema](<../../design/message_hub/Message Center Durable Data Schema.md>)、[System Notify](<../../design/message_hub/System Notify.md>)
- [HomeStation 架构设计](<../../design/homestation/BuckyOS HomeStation 架构设计.md>)、[HomeStation 协议与实现](<../../design/homestation/HomeStation 协议与实现.md>)、[HomeStation Durable Data Schema](<../../design/homestation/HomeStation Durable Data Schema.md>)
- [AICC 服务设计](../../design/aicc/AICC.md)、[AICC API 设计](../../design/aicc/aicc_api设计.md)、[本地模型](../../design/aicc/local_models.md)
- [AiWorkspace Durable Data Schema](<../../design/workspace/BuckyOS AiWorkspace Durable Data Schema.md>)
- [App 基础设施职责边界](<../../design/app_service/BuckyOS App基础设施职责边界.md>)、[App 安装流程](<../../design/app_service/BuckyOS App安装流程.md>)
- [verify-hub](../../design/arch/verify-hub/verify-hub.md)
