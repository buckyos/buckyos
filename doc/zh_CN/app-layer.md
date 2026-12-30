# 应用层：应用分类

这篇从架构的角度讲 BuckyOS 的应用层：应用和扩展包有哪些类型，各类由谁安装、运行在哪里，用什么身份运行，权限边界在哪里，数据放在哪里。读者是想了解系统怎样承载各类应用的贡献者和开发者。这篇不教开发；要决定开发哪一种应用，读 [App 类型：应该开发哪一种](../../sdk/zh_CN/app-types.md)，那篇按开发形式组织，这篇按包类型组织，两篇对同一事实的说法一致。

## 应用层的范围

用户能装进 Zone 的东西都以 PIKG 包交付，也就是一个 `.pikg` 文件。包的身份是 AppId，包里的 AppDoc（应用的元数据文档）的 `app_type` 字段决定它是哪种类型、落到哪里。负责接收某种包、把内容放到它起作用的地方的服务，叫这种类型的落地方。

类型分两大类：

- App 类：`web`、`dapp`、`model`。安装后产生应用实例（AppInstance）：`dapp`、`model` 由调度器放到节点上运行，`web` 由网关托管，没有进程。
- 非 App 类：`agent`（Agent 模板）、`agent_skills`、`aiws`、`ext_tools`。它们不产生应用实例，而是装进某个服务（Agent 管理、某个 Agent、aiworkspace）或节点的工具目录。

装包只有两个入口：命令行，和系统统一的安装对话框 `sysdlg/app_installer`。在 Desktop 里打开任何 `.pikg` 都进这个对话框，它先检查包，再按类型进入各自的确认页。

AppDoc 的 `app_type` 还有一个取值 `service`，表示系统内置服务的元数据。它不是包类型，没有 `.pikg`，系统服务随系统发布，见 [框架服务](frame-services.md)。

## 类型一览

下表的类型取值与 `src/kernel/buckyos-api/src/app_doc.rs` 的 `AppType` 一致。

| 类型（`app_type`） | 是什么 | 落地方 | 作用域 | 运行形态 |
| --- | --- | --- | --- | --- |
| `web` | 静态网页应用 | control-panel + 调度器 + node-daemon | 用户，每人一个应用实例 | 没有进程，网关直接提供文件 |
| `dapp` | 有后端的应用，后端是脚本或容器镜像 | control-panel + 调度器 + node-daemon | 用户，每人一个应用实例 | 容器；没有容器的版本里，脚本在宿主机上运行 |
| `model` | 本地权重模型（一个模型的一个量化档） | control-panel + 调度器 + node-daemon + local-models | Zone，一个实例，绑到一个节点 | 宿主机上的推理引擎进程 |
| `agent` | Agent 模板 | control-panel 的 Agent 管理 | 用户的模板库 | 模板本身不运行；用它创建的 Agent 由 OpenDAN 运行 |
| `agent_skills` | skill 包：Agent 完成一类事的纯文本手册 | 这个 Agent 的服务（OpenDAN） | 单个 Agent | 不运行，进 Agent 的 skill 目录 |
| `aiws` | AiWorkspace 的控件和模板 | aiworkspace | 用户的库（Agent 用主人的库） | 不单独运行，在工作区里使用 |
| `ext_tools` | 扩展工具：节点上的命令行工具包，例如 ffmpeg、pandoc | repo-service + 调度器 + node-daemon | Zone，每个节点 | 装到节点的 `$BUCKYOS_ROOT/tools/`，供 Agent 和系统服务调用 |

几点补充：

- `model` 没有 `.pikg`：它的 AppDoc 和权重包的元数据通过配置订阅发布，安装时按标识取元数据，再按对象 ID 分块下载、校验权重。
- 有些“种类”是建立在已有类型之上的标准，不是新类型。例如秘密花园是遵守 `garden` 标准的 `web` 应用，画报模板是 `paper` 分类的 `aiws` 模板。
- 自托管群扩展、AiWorkspace 扩展是应用和系统服务集成的方式，分别见 [自托管群扩展](../../sdk/zh_CN/app-self-host-group.md) 和 [AiWorkspace 扩展](../../sdk/zh_CN/app-aiws-extension.md)。

> **规划：** 工作流将成为一种新的包类型。`aiws` 下还会增加数据源包和素材包。

## 安装：谁来装，经过哪些环节

### 谁能装

所有类型适用同一条规则：

- Zone 管理员可以装。在 Desktop 里，以及用密码登录的命令行里，改动都要再输一次密码。用私钥登录的命令行不再问密码：私钥已经证明是本人，这种会话只有 180 秒，也不能刷新。
- 管理员的读写模式 Agent 可以替主人装，不需要密码，前提是包的风险等级不是 `high`。`high` 的包要主人用密码确认。
- 其余一律拒绝：非管理员、非管理员的 Agent、只读 Agent、应用的会话、设备身份。普通用户需要某个应用时，由管理员替他装进他的名下。

风险等级由包的来源、类型和签名算出。安全等级看签名人：随系统带来的、可信发布者签的、本 Zone 用户自签的、联系人签的、不认识的人签的、没有签名的。两个等级都会显示在确认页上，并写进安装记录。

### 检查与提交

每个落地方都遵守同样的约定：

1. 检查不改状态。检查返回包的身份、版本、类型、落到哪里、会替换什么、风险项、阻塞原因，以及一个覆盖内容、目标和参数的指纹。前门是 control-panel 的 `apps.inspect`。
2. 提交绑定检查。提交时带上指纹（`apps.submit`），服务端重算，不一致就拒绝。
3. 版本规则一致。没装过就安装；同版本同内容什么也不做；同版本不同内容拒绝，要求换版本号（`--policy local-developer` 可以覆盖这条，但只接受管理员用私钥登录的命令行会话，其他会话加上这个参数会被拒绝；开发时一般直接升版本号）；更高版本是升级；更低版本拒绝，唯一的例外是显式回到上一个版本。
4. 每种类型都能卸载，并写明删什么、留什么。

### App 类的落地

`web`、`dapp`、`model` 走同一条链路：

1. control-panel 的安装器解析来源、验证包、生成不可变的安装计划，管理员确认。
2. 调度器在一个事务里提交应用规格 `users/<用户>/apps/<AppId>/spec`、应用注册表 `system/app_registry` 和安装记录，再推导出节点配置、服务信息、权限策略和网关配置。
3. `dapp` 和 `model` 的实例写进节点配置，节点上的 node-daemon 按配置下载包、部署、启动，并上报运行状态（过程见 [内核流程：调度器的驱动力](flow-scheduler-loop.md)）。`web` 没有进程，调度器不为它放置实例，只为它生成各节点的网关条目和权限，它的规格状态停在 `new`。

普通安装在调度器发布配置后完成。`config_published` 只表示配置已发布。带受管 SQLite 升级计划的脚本应用还要等节点提交生效记录。用 `buckyos app status` 对照目标版本、服务版本、迁移进度和保留空间。渐进迁移可以在新版开放服务后继续。

从浏览器的 Desktop 打开有独立站点的应用时，电脑默认使用桌面窗口，手机默认打开独立网页。Desktop 根据 [AppDoc 的窗口声明](../../sdk/zh_CN/app-types.md#在浏览器中打开-web-应用)选择打开方式。只支持独立网页的应用直接走 `/app-launch`，无需放宽站点的嵌入限制。

两种方式都通过 `auth.prepare_app_launch` 请求委托登录。Control Panel 核对目标地址、用户权限和 Web 入口的就绪状态后，用桌面会话为目标应用实例换发独立会话。浏览器通过应用域名上的一次性回调进入指定页面。桌面会话令牌不会传给应用，也不会写入 URL。入口就绪只表示服务可以接收请求，浏览器仍会检查页面的嵌入策略。

网关直接提供文件的静态应用没有后端，以网关是否已经切到目标部署为准。各节点的 node-daemon 重载网关后上报正在提供的部署，Control Panel 所在节点已切换、其他在线节点也不再提供别的部署时才算就绪，因此安装或升级刚完成时打开不会进入旧版。其他应用等待后端启动。实例在 Control Panel 所在节点上时，Control Panel 向网关转发的同一个本机端口发一个 HTTP 请求，收到任何应答就算就绪（端口转发在容器里的服务监听之前就接受连接，只看端口是否打开不够）。实例在其他节点上时，以节点上报的运行状态为准。应用还在启动时，桌面显示“正在启动”，退避重试，最多等 30 秒，等待期间不签发会话。部署失败、启动失败、应用已停止或等待超时时，桌面说明原因并提供“重试”和“查看诊断”（打开应用服务里这个应用的详情）。

如果升级时静态网页应用的旧脚本已经失效，窗口可能一片空白。点击电脑窗口标题栏的“重新打开应用”，或在手机浏览器的 Desktop 窗口中从“更多”菜单选择同一项。Desktop 会为这个窗口重新申请一次登录回调，打开原来的启动地址，保留浏览器中已保存的草稿。已接入关闭确认的应用可以拒绝重开以保护未保存的编辑。

桌面会话失效时，Desktop 尝试刷新会话。刷新失败时需要重新登录。刷新后仍无法确认身份、没有访问权限或目标无效时，Desktop 提示原因并停止跳转。

受管 SQLite 的候选在切换前失败，调度器按部署版本条件恢复原规格和安装记录。切换后即使提交回执丢失，也按可能已有新写入处理。`buckyos app rollback` 使用保留的上个包，先检查它能否读写当前格式或完成反向转换。系统不会自动丢弃新数据。

非 App 类由各自的落地方接收：`aiws` 包经 control-panel 核对指纹后转给 aiworkspace，装进用户的库；`agent_skills` 由那个 Agent 的服务先出计划再安装，只能装进主人是管理员的 Agent，由主人或主人的读写 Agent 安装；`ext_tools` 先原样存进 Zone 的仓库 repo-service，管理员启用后，各节点自己安装。

### 预装

系统自带的应用登记在 `system/install_settings` 的 `pre_install_apps` 里。系统服务就绪后，control-panel 把它们当作普通的安装任务，走标准安装器装好。用户删掉的预装应用不会因为系统升级被装回来。内置的 Agent 模板 Jarvis 登记在同一项的 `agent_templates` 里，只作为模板，不作为应用实例运行。

## 运行在哪里

调度器决定实例放在哪个节点、以什么方式运行（`src/kernel/scheduler/src/app.rs` 的 `app_run_mode`），节点上的 node-daemon 再按包里有什么、本机支持什么选择具体的运行时（`src/kernel/node_daemon/src/app_loader.rs` 的 `resolve_runtime`）。

| 运行形态 | 适用 | 谁来运行 |
| --- | --- | --- |
| 网关托管 | `web` | 包里的网页是一个目录包，各节点的 cyfs-gateway 直接提供文件，没有进程 |
| Docker 容器 | 带 `<架构>_docker_image` 子包的 `dapp` | node-daemon 用 Docker 启动，每个实例一个容器 |
| Worker 容器里的脚本 | 带 `script` 子包的 `dapp` | 系统的 Worker 镜像（`paios/aios`）：TypeScript、JavaScript 用 Deno 运行，也支持 Python；每个实例一个容器 |
| 宿主机上的脚本 | 没有容器的版本里的 `dapp` 脚本 | 节点自带的 Deno 直接运行，只支持 TypeScript、JavaScript |
| Worker 容器里的 Agent | Agent | 容器里的 OpenDAN，每个 Agent 一个容器 |
| 宿主机上的 Agent | 没有容器的版本里，Zone 所有者的 Agent | 节点上的 `bin/opendan/opendan`，前提是 Agent 的默认执行环境是这个节点，且节点对所有者的 Agent 开放 |
| 推理引擎进程 | `model` | node-daemon 的模型运行时；引擎来自扩展包 `ext-model-loader` |

放置规则：应用实例只放在状态就绪的 OOD 或 Server 类节点上；要用容器的，只放在支持容器的节点上；`model` 由调度器按各节点的内存池容量绑定到一个节点。

一个 Zone 是否有容器由产品配置决定（安装目录下的 `etc/product.json`）。完整版（`full`）支持全部形态。没有容器的版本（`lite`）在 App 类里只接受静态网页应用、产品预装的脚本应用和用户自己的脚本应用（AppDoc 的所有者就是为其安装的用户），脚本在宿主机上运行；`model`、`aiws`、`ext_tools` 两个版本都接受。没有容器的版本整个系统最多同时运行一个 Agent（产品配置的 `max_running_agents` 为 1），完整版不限。

每个应用实例在注册表里分到一个序号 `app_index`（从 1 开始），它的 `www` 服务在节点上监听 `10000 + app_index × 16`（算出来是 10080 时改用 10081），其他服务用 AppDoc 里声明的端口。用户不直接访问这些端口，而是通过子域名：Zone 所有者的实例是 `https://<应用名>.<Zone 域名>/`，其他用户的实例是 `<应用名>-<用户名>`，由网关路由到实例。网关设置 `services/gateway/settings` 的 `shortcuts` 还可以把一个主机名直接指到某个应用实例或系统服务，默认只有一条：`_`（Zone 域名本身）指向 control-panel。

> **规划：** node-daemon 里预留了虚拟机运行时（`RuntimeType::Vm`），用于既没有容器镜像也没有脚本的应用，现在尚未实现。

## 身份

| 身份 | 形式 | 说明 |
| --- | --- | --- |
| AppId | 应用 DID 的可逆形式，例如 `did:bns:buckyos-systest.buckyos` 对应 `buckyos-systest.buckyos.bns.did`，`did:web:filebrowser.buckyos.ai` 对应 `filebrowser.buckyos.ai` | 标识一个应用。安装记录、“是不是同一个包”的判断都用 AppId；展示名和命令行里的简写只用于显示 |
| AppInstanceId | `<AppId>@<用户>` | 标识某个用户的一份应用。不同用户装同一个应用，得到不同的实例、不同的子域名、不同的数据目录 |
| Agent | 自己的 DID，AgentId 是它的可逆形式 | 创建 Agent 时，系统用所选模板构造一个应用，这个应用的 DID 就是 Agent 的 DID，所以它的 AppId 等于 AgentId，实例是 `<AgentId>@<主人>` |
| 系统服务 | `system:<服务名>` | 随系统发布的服务，不是应用 |

Agent 的身份不等于它的运行时应用，也不等于模板。模板的 AppId（例如 Jarvis 的 `jarvis.buckyos.bns.did`）只标识模板；Agent 自己的 AgentSpec 保存在 `users/<主人>/agents/<AgentId>/spec`，通过其中的 binding 绑定到运行它的应用实例和服务名。权限策略里也分开：运行时应用是 `app:<AgentId>`，Agent 自己的 DID 是另一个主体。

Agent 执行命令的地方（执行环境）和 Agent 本身运行的地方是两回事：除了 Agent 自己所在的私有执行环境，主人还可以把自己的节点经 Node Executor 开放给 Agent。这部分见 [xllm：Agent Runtime](xllm-agent-runtime.md#执行环境)。

## 权限边界

应用的每个请求都带两侧身份：哪个用户在用，以及哪个应用（`app:<AppId>`）。服务用权限策略检查时，两侧都允许才放行。所以应用最多只能做“这个用户能做、并且这个应用也被允许做”的事。

默认策略给 `app` 组的权限限定在应用自己的范围内：读写 `users/<用户>/apps/<AppId>/` 下自己的设置和运行信息、只读自己的规格、读全局的启动配置和各服务的 `info`、管理自己的对象桶 `obj://bucket/user/<AppId>/…`。Agent 按自己的设置分两种：读写模式的运行时应用 `app:<AgentId>` 属于 `app`、`agent`、`agent_runtime`、`agent_read_write` 四组，Agent 自己的 DID 属于 `agent`；只读模式的运行时应用只属于 `agent_read_only`，不能写、也不能装包。各组的规则见 [权限与隐私](permission-and-privacy.md)。

AppDoc 里声明应用需要的额外权限（`permissions`）。目前由系统实际检查的有两项：给用户发系统通知要声明 `msg-center/notify`（msg-center 检查已声明、已批准且用户没有关闭），Agent 读写主人的 home 目录要声明 `user/home`（只对 Agent 生效，决定主人的 home 以只读还是读写挂进去）。安装时，必需的权限和通知权限默认选中，其余由管理员决定；批准的权限写进应用规格。升级时沿用已批准的权限，新版本多声明的权限要显式同意（`buckyos app install`、`app upgrade` 的 `--grant-new-permissions`）。

容器是应用和宿主机之间的隔离边界：容器里只看得到挂进去的目录，具体有哪些见 [路径与端口](../../sdk/zh_CN/enterprise/paths-and-ports.md) 的“应用容器能看到什么”。注意 Worker 容器里的脚本应用会挂入整个 `$BUCKYOS_ROOT/storage/`（读写）和 `etc/`（只读）。在没有容器的版本里，用户自己的脚本应用由 Deno 的权限参数限制：可以联网、读环境变量，只能读自己的包目录，只能读写自己的数据、缓存和日志目录，不能启动子进程；产品预装的脚本应用按产品配置给的更宽权限运行；宿主机上的 Agent 没有这层隔离，只靠服务端的检查。

## 数据放在哪里

| 类型 | 数据位置 |
| --- | --- |
| `dapp` | 数据目录 `$BUCKYOS_ROOT/data/home/<用户>/.local/share/<AppId>/`，在容器里挂在同一路径；缓存目录 `data/cache/<用户>/<AppId>/`；Docker 应用另有临时目录 `/tmp/buckyos/<用户>/<AppId>/`，在容器里是 `/tmp`；设置在 system-config 的 `users/<用户>/apps/<AppId>/settings`；需要数据库的在规格里声明 RDB 实例；对象存进应用对象桶 |
| `web` | 服务端没有目录。页面通过 SDK 以应用身份读写自己的设置和对象桶 |
| Agent | AgentRootFS 在 `$BUCKYOS_ROOT/data/home/<主人>/agents/<AgentId>/`；设置、资料和运行信息在 `users/<主人>/agents/<AgentId>/` 下 |
| `model` | 权重在所绑定节点的 `$BUCKYOS_ROOT/data/cache/local-models/weights/` 下，登记进 NamedStore |
| `aiws` | aiworkspace 里各用户的库 |
| `agent_skills` | 那个 Agent 的 AgentRootFS 里的 skill 目录 |
| `ext_tools` | 各节点的 `$BUCKYOS_ROOT/tools/`；容器里看到的是另一份只读的 Docker 卷，挂在 `/opt/buckyos/tools` |

卸载 App 类时必须明确选择保留还是删除数据（`buckyos app uninstall <应用> --data retain` 或 `--data delete`）。保留时，规格标为已删除，注册表里的序号和主机名、以及数据都留着，重装时复用；删除时，在应用所在的节点上删掉它的数据目录和缓存目录、实例卷和应用对象桶；system-config 里的设置、规格和安装记录，以及节点包库里下载过的包，两种情况都会留下。

其他类型的卸载：`aiws` 包从用户的库里删掉，已经引入工作区的控件定义和按模板建出来的工作区不受影响；`agent_skills` 删掉这个包带来的 skill；`ext_tools` 停用后各节点删掉它的文件，仓库里的包保留；Agent 模板还有 Agent 在用时不能删，已经创建的 Agent 不受删除模板的影响。

## 对应实现

- `src/kernel/scheduler/src/install_plan_upgrade.rs`、`src/kernel/buckyos-api/src/app_upgrade/` 负责候选交接和生效记录。

- `src/kernel/buckyos-api/src/app_doc.rs`：`AppDoc` 与 `AppType`
- `src/kernel/buckyos-api/src/app_identity.rs`：`AppId`、`AppInstanceId`、`AgentId`
- `src/kernel/buckyos-api/src/app_schema.rs`：应用注册表 `AppRegistry`、`AgentSpec`、Agent 运行时设置、`native_agent_node`、`NodeExecutionSpec`
- `src/kernel/buckyos-api/src/app_mgr.rs`：`AppServiceInstanceConfig`、`AppRunMode`
- `src/kernel/buckyos-api/src/app_availability.rs`：应用规格的键 `users/<用户>/apps/<AppId>/spec`
- `src/kernel/buckyos-api/src/permission.rs`：应用权限范围
- `src/kernel/buckyos-api/src/product.rs`：产品版本与准入规则 `admit_app_with`
- `src/kernel/buckyos-api/src/pikg_trust.rs`：安全等级、风险等级、版本规则
- `src/kernel/buckyos-api/src/rbac_config.rs`：`app`、`agent` 等组的默认权限
- `src/product/full.json`、`src/product/lite.json`：两个产品版本的能力
- `src/frame/control_panel/src/app_install_frontdoor.rs`：安装前门与“谁能装”（`require_package_actor`）
- `src/frame/control_panel/src/app_install_planner.rs`：安装计划与默认权限
- `src/frame/control_panel/src/pre_install_reconciler.rs`：预装
- `src/frame/control_panel/src/sys_auth_backend.rs`：打开应用前的就绪检查 `app_launch_wait`
- `src/frame/desktop/src/app/standalone/host.ts`、`src/frame/desktop/src/app/standalone/SiteLaunchPage.tsx`：独立网页启动
- `src/frame/desktop/src/app/web-frame/launch.ts`：桌面打开应用时的等待与超时
- `src/frame/desktop/src/app/web-frame/WebAppFramePanel.tsx`：静态网页应用的重新打开与关闭确认
- `src/frame/control_panel/src/agent_mgr.rs`：Agent 模板与 Agent 的构造
- `src/kernel/scheduler/src/app.rs`：运行方式的决定 `app_run_mode`
- `src/kernel/scheduler/src/system_config_agent.rs`：静态网页应用的网关条目、应用与 Agent 的权限策略
- `src/kernel/scheduler/src/scheduler.rs`：节点筛选与端口分配
- `src/kernel/node_daemon/src/app_loader.rs`：节点上的运行时选择 `resolve_runtime`、容器挂载、应用登录凭据
- `src/kernel/node_daemon/src/model_runtime/`：模型推理引擎的运行
- `src/kernel/node_daemon/src/ext_tools.rs`：扩展工具在节点上的安装
- `src/rootfs/etc/scheduler/boot.template.toml`：预装应用与内置 Agent 模板的登记
- `src/frame/opendan/`：Agent 加载器 OpenDAN
- `src/frame/aiworkspace/`：`aiws` 包的落地方
- `src/kernel/buckyos-api/src/app_lifecycle.rs`：卸载清理请求与报告、`app_owned_data_paths`
- `src/frame/control_panel/src/app_installer.rs`：`apps.*` 方法、停止与卸载
- `src/frame/control_panel/src/app_install_engine.rs`：安装计划的指纹
- `src/frame/control_panel/src/aiws_pkg.rs`：`aiws` 包转交 aiworkspace
- `src/frame/desktop/src/sysdlg/app_installer/`：统一的安装对话框
- `src/frame/opendan/src/skill_packages.rs`：skill 包的安装规则
- `src/frame/msg_center/src/notify_apps.rs`：`msg-center/notify` 权限的检查
- `src/kernel/scheduler/src/install_plan_executor.rs`：注册表的序号和主机名分配
- `publish/aios/entrypoint.sh`：Worker 镜像里按入口选择 Deno 或 Python

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [PIKG 类型登记表](../../design/pikg/types.md)
- [PIKG 文档总览](../../design/pikg/README.md)
- [BuckyOS App 生命周期与基础设施职责边界](<../../design/app_service/BuckyOS App基础设施职责边界.md>)
- [paios 容器需求](../../design/app_service/paios容器需求.md)
- [buckyos 中的 App（旧稿）](<../../design/sdk/buckyos app.md>)
