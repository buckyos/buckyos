# 框架服务

框架服务（frame service）是内核之上、多个应用和用户共用的系统服务，例如统一的 AI 调用入口 AICC、消息中心 msg-center、文件与对象桶服务 nfs-server。这篇讲这一层的边界和约定：什么能力该放在这里，框架服务怎样被安装、调度和运行，它们的身份和权限，以及它们之间、它们和应用之间怎样调用。读者是要修改或新增系统服务的贡献者，以及想知道应用背后那些服务怎样工作的开发者。具体有哪些服务、各自做什么，见 [系统默认服务](system-services.md)。

## 这一层放什么

一项能力放进框架服务，要同时满足下面几条：

- 不是 Zone 启动的前提。没有它，Zone 也能启动、登录和调度。Zone 启动必需的部分（node-daemon、cyfs-gateway、system-config、调度器、verify-hub）属于内核。
- 是共用的能力。它为多个应用、多个用户服务，在一个 Zone 里部署一份，而不是像应用那样每个用户装一个实例。
- 可以被别人依赖。应用、Agent 和别的服务都可以调用它。普通应用之间不互相依赖，这正是框架服务和应用的区别。
- 需要比应用更大、但比内核更小的权限。例如 msg-center 要管理所有用户的信箱，nfs-server 要管理所有应用的对象桶。

反过来，只服务某一类业务、或者能用 SDK 和现有服务组合出来的功能，应该做成应用。设计原则里的说法是：能不在系统服务里实现的功能，就不在系统服务里实现。新增一个框架服务意味着系统多了一个常驻进程、一组权限规则和一份要长期兼容的接口，门槛应当高。

## 源码位置与运行形态

框架服务的源码在 `src/frame/`。“框架服务”是一个架构上的层次，运行时它们和内核服务走同一条调度链路，区别在定位上（Zone 的启动不依赖框架服务）：

- 调度器把内核服务和框架服务都按 `services/<服务>/spec` 登记，实例写进节点配置的 `kernel` 一节，node-daemon 用同样的方式在宿主机上拉起进程。
- 权限上，默认权限策略（`src/kernel/buckyos-api/src/rbac_config.rs`）为系统服务设计了三组：`kernel`（全部权限）、`system`（除安全相关数据之外的全部权限）和 `frame`（权限最小），多数框架服务被列在 `frame` 组，control-panel（系统的控制面，代用户修改系统配置）和 local-models 列在 `system` 组。但调度器生成权限策略时，把 `services/` 下启用的系统服务归入 `kernel` 组，所以现在运行中的框架服务实际拥有和内核服务相同的权限，见下文“身份与权限”。
- `src/kernel/` 下的 task-manager、kmsg、workflow 和框架服务采用相同的运行方式。“应用服务”里的[系统服务开关](system-services.md#启用和禁用)只管理六个可选框架服务。所有内核服务和框架服务中的 control-panel、nfs-server 都受保护。
- OpenDAN 的源码在 `src/frame/opendan/`，但它不是一个 Zone 级服务：它是 Agent 的加载器，以应用身份运行，每个 Agent 一个进程。它的运行方式见 [应用层：应用分类](app-layer.md)。

> **规划：** 节点配置里另有一节 `frame_services`，运行时类型里也有 `FrameService`，留给可以单独安装、运行在容器里的框架服务。现在还没有启用：`FrameServiceInstanceConfig::new` 直接返回未实现，node-daemon 不处理这一节。在这之前，框架服务只能随系统发布。

## 安装、调度与运行

一个框架服务从构建到被调用，经过下面几步：

1. 随系统发布。框架服务是 `src/bucky_project.yaml` 里的构建模块，安装到 `$BUCKYOS_ROOT/bin/<服务>/`，随系统一起升级。
2. 首次启动时登记。Zone 第一次启动时，调度器以引导模式写入每个系统服务的 `services/<服务>/spec`：服务的元数据（AppDoc，类型是 `service`）、期望的实例数（当前都是 1）、主端口、对外暴露的路径 `/kapi/<服务>`，以及需要的 RDB 实例、对象桶和存储配额。有可调设置的服务还会写入默认的 `services/<服务>/settings`。
3. 放置。调度器在状态就绪的 OOD 或 Server 类节点里选一个，把实例写进 `nodes/<节点>/config` 的 `kernel.<服务>`。
4. 拉起。该节点的 node-daemon 每一轮检查本节点该运行的服务。服务不在运行时，它用本机设备私钥签一份登录凭据，放进环境变量 `<服务名>_SESSION_TOKEN`（服务名转成大写、`-` 换成 `_`，例如 `AICC_SESSION_TOKEN`、`MSG_CENTER_SESSION_TOKEN`），再启动 `$BUCKYOS_ROOT/bin/<服务>/` 下的程序。目标状态为运行时，进程退出后下一轮会重新拉起。[禁用服务](system-services.md#启用和禁用)会让调度器把目标状态改为停止，node-daemon 停止进程。
5. 上报。服务进程登录成功后开始监听自己的端口，并定期把实例信息（节点、端口、进程号、健康状态）写到 `services/<服务>/instances/<节点>`。调度器把各节点的实例信息汇总成 `services/<服务>/info`，调用方据此找到服务。

框架服务以 node-daemon 的系统用户身份运行在宿主机上（Linux 上是 root），没有容器隔离。权限策略限制的是它通过系统接口能访问什么，而不是这个进程在宿主机上能做什么。这也是框架服务目前只能来自系统发布、不能由第三方安装的原因。

## 端口与 `/kapi/<服务>` 入口

每个系统服务监听一个固定的主端口，框架服务用 4000–4999 这一段（例如 aicc 是 `4040`、msg-center 是 `4050`），端口号定义在 `src/kernel/buckyos-api/` 的各个客户端文件里。各服务的端口和入口见 [系统默认服务](system-services.md) 的一览表，完整的端口表见 [路径与端口](../../sdk/zh_CN/enterprise/paths-and-ports.md)。

调用方不应该写死端口和节点地址，而是让运行时（`buckyos-api` 的 `BuckyOSRuntime`）按 `services/<服务>/info` 选择地址：

- 服务在本节点有运行中的实例：直连 `http://127.0.0.1:<端口>/kapi/<服务>`，不经过网关。
- 否则：访问本机 NodeGateway `http://127.0.0.1:3180/kapi/<服务>`，由网关经 rtcp 隧道转发到有实例的节点。即使目标在同一个局域网里，也走加密隧道。
- 在容器里运行的应用和 Agent，把 `127.0.0.1` 换成环境变量 `BUCKYOS_HOST_GATEWAY` 给出的宿主机地址。
- 浏览器里的页面和 Zone 外的客户端：访问 `https://<Zone 域名>/kapi/<服务>`，由 ZoneGateway 路由。

`/kapi/` 后面的服务名就是路由的依据，所以服务名在 Zone 内必须唯一，并且同一个服务名下的所有方法都由这个服务处理。

## 身份与权限

框架服务的身份是 `system:<服务名>`，例如 `system:aicc`。启动时它用 node-daemon 给的登录凭据向 verify-hub 换取会话令牌，此后由运行时在后台续期。它调用别的服务时带上这个令牌。

默认权限策略为 `frame` 组设计的权限是：读 `boot/*`、`system/*` 下的全局配置和用户信息；读写自己 `services/<服务>/` 下的数据，只读其他服务的 `info`；管理自己的对象桶，向 NamedStore 上传、读取对象；此外的权限逐条写明，例如 aiworkspace 可以以发起者的身份调用 AICC（`obj://aicc/on_behalf_of`）。`system` 组则拥有除安全相关数据（`security/*`）和少数逐条禁止的项之外的全部权限。

这些分组目前没有约束到运行中的服务。权限策略由默认策略和调度器生成的 `system/rbac/policy` 拼成，调度器为每个启用的系统服务写一行 `g, system:<服务>, kernel`；`kernel` 组的“允许全部”规则排在 `frame`、`system` 的规则之前，按“先匹配的规则决定结果”生效。所以现在运行中的框架服务实际拥有 `kernel` 组的权限，包括读写 `security/*`。策略的拼法和匹配规则见 [权限与隐私](permission-and-privacy.md)。

框架服务在处理请求时要检查调用者：先验证会话令牌，再用权限策略检查。每个请求都有两侧身份，“哪个用户”和“通过哪个应用（或服务）”，两侧都允许才放行。一个用户通过某个应用调用 msg-center，既要这个用户有权限，也要这个应用有权限。

## 调用约定

框架服务之间、框架服务与应用之间，按下面的方式通信：

- 请求与应答用 kRPC：HTTP POST 的 JSON 请求，发到 `/kapi/<服务>`。Rust 代码用 `buckyos-api` 里的客户端（例如 `aicc_client.rs`、`msg_center_client.rs`），TypeScript 代码用 buckyos-websdk 提供的 SDK。
- 状态变化的通知用 kevent，需要可靠投递的消息用 kmsg，耗时的工作交给 task-manager 记录为任务，调用方查询或等待任务结果。注意 kevent 的 HTTP 入口不要求会话令牌，kmsg 也不检查调用方的权限，不要靠它们传递只应让特定调用方看到的内容。
- 服务一般不主动调用应用。少数需要回调应用的场景，例如自托管群的 Hook，由应用声明自己的 HTTP 接口，服务用双方约定的密钥对请求签名（HMAC-SHA256），应用验证签名，不需要 BuckyOS 运行时。
- 服务不负责拉起它依赖的服务。依赖不可用时调用失败，调用方按错误处理；进程的存活由 node-daemon 保证。

这些机制的细节见 [内核流程：kRPC 端到端](flow-krpc.md) 和 [内核流程：kevent 与 kmsg](flow-kevent-kmsg.md)。

## 数据放在哪里

- 设置：用户可调的设置放在 system-config 的 `services/<服务>/settings`；服务自己上报的实例信息在 `services/<服务>/instances/<节点>`。
- 结构化数据：在 `services/<服务>/spec` 里声明 RDB 实例，服务进程里的运行时（`rdb_mgr`）按声明的分区算出库文件的位置，服务不自己决定数据库放在哪里。默认的 `user_data` 分区在 `$BUCKYOS_ROOT/data/<服务>/`，多数服务的主要数据就在这里。
- 对象与文件内容：在 spec 里声明对象桶和存储配额，内容存在 NamedStore 里，由 nfs-server 管理。
- 本地目录：`buckyos-kit` 约定了三个目录，`$BUCKYOS_ROOT/data/srv/<服务>/`（服务的持久数据）、`data/var/<服务>/`（运行数据，例如登录会话）和 `data/cache/<服务>/`（可以重建的缓存）；日志在 `$BUCKYOS_ROOT/logs/` 下。

存储的细节见 [内核：RDB、DFS 与 NamedStore](kernel-storage.md)；哪些数据需要备份见 [关键数据与备份恢复](../../sdk/zh_CN/enterprise/backup-and-key-data.md)。

## 对应实现

- `src/frame/`：框架服务的源码
- `src/bucky_project.yaml`：构建模块与安装位置 `bin/<服务>/`
- `src/kernel/scheduler/src/system_config_builder.rs`：引导时登记各系统服务的 `services/<服务>/spec`（`build_kernel_service_spec`）
- `src/kernel/scheduler/src/service.rs`：把服务实例写进节点配置、生成 `services/<服务>/info`
- `src/kernel/scheduler/src/scheduler.rs`：节点筛选（`filter_node_for_instance`）
- `src/kernel/node_daemon/src/kernel_mgr.rs`：拉起系统服务、生成登录凭据
- `src/kernel/node_daemon/src/service_pkg.rs`：系统服务进程的启动、停止与状态检查
- `src/kernel/node_daemon/src/node_daemon.rs`：`node_main` 的收敛循环，以及尚未启用的 `frame_services`
- `src/kernel/buckyos-api/src/app_mgr.rs`：`KernelServiceSpec`、`FrameServiceInstanceConfig`、`ServiceInstanceReportInfo`、`ServiceInfo`
- `src/kernel/buckyos-api/src/control_panel.rs`：`NodeConfig`
- `src/kernel/buckyos-api/src/runtime.rs`：运行时类型 `BuckyOSRuntimeType`、实例上报、`get_kernel_service_url`
- `src/kernel/buckyos-api/src/lib.rs`：`get_service_session_token_env_key`
- `src/kernel/buckyos-api/src/rbac_config.rs`：默认权限策略与 `kernel`、`system`、`frame` 组
- `src/kernel/buckyos-api/src/*_client.rs`：各系统服务的 Rust 客户端，以及其中的端口常量
- `src/kernel/buckyos-api/src/group_hook.rs`：自托管群 Hook 的请求签名
- `src/kernel/buckyos-api/src/rdb_mgr.rs`：RDB 实例的声明与库文件位置
- `src/kernel/scheduler/src/system_config_agent.rs`：生成权限策略时把系统服务归入 `kernel` 组
- buckyos-base 仓库 `src/buckyos-kit/src/path.rs`：服务数据目录的约定

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [总览与设计差异点](../../design/arch/01_overview.md)
- [服务安装与升级](../../design/arch/05_delivery_pkg_system.md)
- [API Runtime](../../design/arch/08_api_runtime.md)
- [身份与权限](../../design/arch/07_identity_and_rbac.md)
