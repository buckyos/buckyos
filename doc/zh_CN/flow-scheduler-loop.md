# 内核流程：调度器的驱动力

在调度和节点收敛上，BuckyOS 的组件之间不直接下命令。用户的意图写进 system-config，调度器把它推导成每个节点的配置，node-daemon 把节点拉到这个配置描述的状态，运行中的服务再把实际情况写回去，成为下一轮调度的输入。本文按时间顺序讲这个循环的一圈：什么触发一轮调度，一轮里怎么读、算、写，node-daemon 怎么完成安装、启动、停止和升级，状态怎么上报，失败了怎么重试。全文用“用户安装一个应用”这个例子串起来。

本文假设你已经了解 [system-config](kernel-system-config.md) 和[调度器](kernel-scheduler.md)的基本概念；后者讲调度器调度什么、怎么计算，本文讲它被什么驱动、结果怎么落地。

## 一个闭环

```mermaid
flowchart LR
  CP[Control Panel 等管理入口] -->|写期望状态 spec| SC[(system-config)]
  SC -->|每轮导出全部输入| S[调度器]
  S -->|一笔事务写回节点配置、服务信息、权限、网关配置| SC
  SC -->|每 5 秒读取本节点配置| N[node-daemon]
  N -->|部署、启动、停止| P[服务和应用进程]
  P -->|实例上报| SC
  N -->|设备信息、应用实例上报| SC
```

图里每个箭头都是对 system-config 的一次读或写。这样设计的结果是：任何一步失败，下一次重读时都能从数据里看出系统该是什么样、现在是什么样，然后接着做。系统不依赖某一次操作成功，而依赖持续收敛。收敛指让实际状态逐步达到期望状态。

## 什么触发一轮调度

system-config 目前没有变更订阅，调度不是由“某个键变了”这样的事件触发的。触发调度的有下面几种情况。

1. 常驻循环。调度器以常驻模式启动后，后台任务每 5 秒执行一轮：先等 5 秒，再读、算、写。不管有没有变化都会执行；有没有需要写的东西，由这一轮的输入和上一轮快照的比较决定。
2. 安装计划触发的一轮。安装执行器写完期望状态后，在同一个进程里立即额外执行一轮（开头同样先等 5 秒），这一轮成功后才把安装标记为完成。Control Panel 调用 `retry_install_plan` 重试一个安装时，也会再执行一轮。调度器重启时，会先把上次没有完成的安装计划接着执行完（每个计划同样执行一轮），然后才启动 kRPC 服务和常驻循环。
3. 首次启动的引导调度。Zone 第一次启动时，第一个 OOD 的 node-daemon 发现本地 system-config 里还没有 `boot/config`，就以 `scheduler --boot` 运行一次调度器：用 `create` 写入初始数据（已有的键会导致失败，防止覆盖），执行一轮调度，再让 system-config 刷新信任公钥，然后退出。之后 node-daemon 按节点配置把常驻的调度器拉起来。这一段见[内核流程：启动引导](flow-boot.md)。
4. 只重算权限。Control Panel 修改用户组、Agent 运行时设置等之后，调用调度器的 `refresh_rbac`。它只重新生成 `system/rbac/policy`，不做放置。

所以一个变更从写入到被看到，要经过几段等待：调度器最多 5 秒后读到新的 spec；node-daemon 最多 5 秒后读到新的节点配置；之后才开始部署。服务信息对同一个服务最多 30 秒刷新一次，客户端对 `services/` 下的键还有 10 秒缓存。

## 一轮里发生什么

每一轮都是读、算、写三步：用 `dump_configs_for_scheduler` 一次读出全部输入并校验；在内存里算出这一轮的全部动作，以及附带的权限策略、网关配置等；再把它们合成一笔 `exec_tx` 提交，要么全部生效，要么全部不生效。提交成功后单独写快照。输入没有变化时，这一轮的事务是空的。不过实例上报的时间和节点的内存用量总在变化，所以运行中的 Zone 里，服务信息、权限策略和网关配置大约每 30 秒会被重写一次，内容通常不变。每一步算什么，见 [内核：调度器](kernel-scheduler.md)。

## node-daemon 怎么收敛

每个节点上的 node-daemon 也有一个每 5 秒一轮的循环。每一轮里：

1. 每隔 30 秒采集一次本机信息，写到 `devices/<node>/info`，同时通过 kevent 发布 `/devices/<node>/info` 事件；Zone 配置了 SN（为 Zone 提供 DDNS、证书挑战和中继的公网节点）时还会向 SN 上报。
2. 如果本机是 OOD，确认本机的 system-config 在运行。
3. 读取 `nodes/<node>/config`。
4. 对节点配置里的每个内核服务和每个应用实例，调用 `ensure_run_item_state()`，把它拉到目标状态。内核服务和应用各自最多 4 个并发；模型应用先停后启，因为它们共用内存池。
5. 对带有清理请求、目标状态又不是运行的应用实例，执行一次清理。
6. 读取 `nodes/<node>/gateway_info` 和 `nodes/<node>/gateway_config`，内容变了就写到 `$BUCKYOS_ROOT/etc/node_gateway_info.json` 和 `$BUCKYOS_ROOT/etc/node_gateway.json`，让本机 cyfs-gateway 重新加载，必要时重启它。

`ensure_run_item_state()` 是一个小状态机。节点配置里的目标状态 `Started` 对应“运行”，`Exited` 对应“只部署”，其他值对应“停止”。它先观察实例当前的状态，再决定做什么：

| 目标 | 当前状态 | 动作 |
| --- | --- | --- |
| 运行 | 已启动 | 什么也不做 |
| 运行 | 不存在 | 部署，然后启动 |
| 运行 | 已停止、已退出 | 启动 |
| 运行 | 部署中 | 等待下一轮 |
| 停止 | 已启动 | 停止 |
| 停止 | 其他 | 什么也不做 |
| 只部署 | 不存在 | 部署 |

部署和启动的具体做法取决于实例的类型：

- 内核服务：部署是从系统的包环境安装节点配置里指定的包；节点配置里的系统服务条目目前只写包名，不写版本，用的就是随系统安装在 `bin/<服务>/` 下的那一份。启动是运行包里的启动脚本，并通过环境变量交给服务一个由本设备签名的登录断言。
- 应用：先按应用包和节点能力确定运行方式，再分别处理。容器应用准备镜像后启动容器；脚本应用可以在容器里运行，也可以由节点自带的 Deno 直接运行；Agent 在容器里或者由节点自带的运行时直接运行；模型应用在后台准备引擎和权重，准备好之后的某一轮再启动。

升级不需要单独的命令。应用的 spec 带有部署描述：AppDoc 的对象 ID 和一个每次安装、升级都加一的 `spec_generation`。新版本写进 spec 后，调度器在下一轮把节点配置里对应条目的部署描述原地改写。node-daemon 观察实例时，会比较正在运行的东西和配置里的部署描述：容器的标签、本机进程记录的部署标识对不上，实例就被看作“已停止”或“不存在”，于是按上表重新部署、启动，新版本替换旧版本。

系统服务不走这条路径：它们的规格和节点配置条目都不带版本，程序随整个系统一起升级，调度器不参与。

## 状态怎么上报

调度器从三类上报里了解现实：

- 设备信息：node-daemon 每 30 秒写一次 `devices/<node>/info`，调度器用它构造节点和资源。
- 系统服务的实例：每个服务进程里的 runtime（`buckyos-api`）定期上报 `services/<service>/instances/<node>`，同一个服务至多每 30 秒一次，内容包括状态、实际监听的端口、进程号和过期时间（上报时间加 90 秒）。
- 应用的实例：node-daemon 每次观察一个应用实例，都会写 `services/<app_instance_id>/instances/<node>`，内容包括状态、健康情况、部署描述；部署或启动失败时，报告“已退出”“不健康”，并附上错误码和错误信息。

调度器据此判断哪些实例还活着，生成 `services/<id>/info`（存活窗口和刷新间隔见 [内核：调度器](kernel-scheduler.md) 的“第四步：计算服务信息”），调用方和网关配置都以它为准（服务怎样被调用，见[内核流程：kRPC 端到端](flow-krpc.md)）。

## 例子：安装一个应用

下面跟踪一次完整的安装，假设 Zone 只有一个 OOD，安装的是一个带后端的应用（`dapp`）。静态网页应用（`web`）没有进程，调度器不为它放置实例，只在同一轮里为它生成网关条目和权限，它的规格状态一直是 `new`，后面的节点收敛步骤也就没有了。

```mermaid
sequenceDiagram
  participant CP as Control Panel
  participant EX as 调度器（安装执行器）
  participant SC as system-config
  participant ND as node-daemon
  participant APP as 应用实例
  CP->>EX: submit_install_plan
  EX->>SC: 事务：注册表、spec（new）、安装记录
  EX->>SC: 额外一轮调度：读取全部输入
  EX->>SC: 事务：节点配置条目、spec（running）、服务信息、网关、权限
  EX->>SC: 安装记录改为 Installed
  EX-->>CP: 执行完成
  ND->>SC: 读取节点配置
  ND->>APP: 部署、启动
  ND->>SC: 实例上报（已启动）
  ND->>SC: 读取网关配置，重载本机网关
  Note over EX,SC: 之后每一轮：存活实例刷新服务信息
```

1. 准备安装计划。用户在 Control Panel 里安装应用。Control Panel 的安装任务依次解析应用、检查、获取安装包、校验，得到一份安装计划；在准备阶段，它先把 `.pikg` 里的内容写进本机的 NamedStore，再调用调度器的 `submit_install_plan`。之后的部署、激活阶段等待执行结果：每 2 秒查询一次，最多等 180 秒。
2. 写入期望状态。调度器为这份计划建立执行记录 `system/scheduler/install_plan_executions/<id>`，相同的计划重复提交只会得到同一条记录。然后读取 `system/app_registry`，为应用分配序号和主机名，并用一笔以注册表修订号为条件的事务同时写入：新的注册表、`users/<user>/apps/<app>/spec`（自动启动时状态是 `new`，否则是 `stopped`，`spec_generation` 加一）、安装记录 `users/<user>/apps/<app>/install_record`（部署中）、公开暴露时的默认访问策略，以及执行记录。注册表被并发修改时，重读后重试，最多 8 次。
3. 立即调度一轮。调度器在同一个进程里执行一轮调度。新的 spec 状态是 New，于是被放置：过滤、打分选出节点，在 `nodes/<node>/config` 里写入 `apps/<app_instance_id>` 条目（目标状态 `Started`、`www` 端口 `10000 + app_index × 16`、部署描述、运行方式），spec 状态改为 `running`。同一笔事务里还有：该节点的网关信息和网关配置、权限策略里新增的 `g, app:<app_id>, app`、内容处理器登记（应用声明了内容处理器时），以及这个应用的服务信息。新实例在放置时被赋予了临时的存活时间，所以服务信息这时就已经生成。
4. 标记安装完成。这一轮提交成功后，调度器以 spec 的修订号为条件，把安装记录改为 Installed、执行记录改为完成，然后返回给 Control Panel。spec 在这之间被改过（例如 local-models 给刚装好的模型应用填了 `model` 段），但仍是这次部署时，重读后重试；已经换成别的部署时，这次执行以不可重试的失败结束。注意：Installed 的意思是目标状态已经发布到节点配置，不代表应用已经运行起来。
5. 节点收敛。最多 5 秒后，目标节点的 node-daemon 读到新条目，观察到实例不存在，于是部署（例如准备容器镜像），然后启动。部署过程中，每一轮都会上报实例状态。
6. 网关生效。同一轮里，node-daemon 发现网关配置变了，写入本地文件并重载 cyfs-gateway，应用的子域名开始可以访问。
7. 上报和服务发现。实例启动后，node-daemon 上报“已启动”。之后每一轮调度，这个实例都算存活。放置时给的临时存活时间只在那一轮有效，如果应用迟迟没有报告运行，服务信息会在下一次允许刷新时（同一服务至多每 30 秒一次）撤下这个节点，等应用报告运行后再加回来。

停止、重新启动和卸载走的是同一个循环，只是写入的期望状态不同：

- 停止：Control Panel 把 spec 的状态改为 `stopped`，调度器把实例标为暂停，节点配置里的目标状态改为停止，node-daemon 停掉它。
- 重新启动：状态改回 `running`，调度器优先恢复原来那个暂停的实例，所以应用回到原来的节点、使用原来的数据卷。
- 卸载：Control Panel 先写入清理请求 `users/<user>/apps/<app>/removal`（其中记录数据是保留还是删除），再把 spec 的状态改为 `deleted`。调度器保留节点配置里的条目，把目标状态改为停止并附上清理请求。node-daemon 停掉实例后按请求清理，然后把结果（删了哪些路径、卷、包和镜像，保留了什么）写到 `services/<app_instance_id>/removal/<node>`。

## 失败与重试

循环的每一段都按“下次再来”处理失败，没有专门的补偿流程。

调度器一侧：

- 读取失败（system-config 不可达、输入校验不通过）：放弃本轮，5 秒后重来。
- 计算失败（例如某个规格找不到可用节点、某个键解析失败）：放弃本轮，什么都不写，5 秒后重来。一个无法放置的规格会让同一轮里其他的变更一起等待，直到问题消失（见 [内核：调度器](kernel-scheduler.md) 的“放置算法”）。
- 提交失败：事务是原子的，本轮的决策全部不生效，5 秒后按新的输入重新计算。
- 快照写入失败：后台循环退出并记录错误，调度器进程本身还在运行，安装等 kRPC 方法仍然可用，但不再有周期调度，直到调度器重启。
- 安装触发的那一轮和引导调度只要求“成功一轮”：读、算、写任何一步失败，都会每 5 秒重试一次，直到成功。在这期间 `submit_install_plan` 不返回；Control Panel 一侧的调用超时后改为查询执行记录，看到期望状态已经写入就调用 `retry_install_plan` 再推一轮，等满 180 秒仍未完成时，这次安装以可重试的部署失败结束。此时期望状态已经写入，后台循环仍会把应用放置、启动起来，但执行记录和安装记录要等下一次重试或调度器重启时的恢复成功一轮后，才会标记为完成。
- 调度器重启时，会接着执行上次没有完成的安装计划：还没写入期望状态的重新执行，已经写入但还没完成调度的重新调度一轮。
- 上面这些轮次（常驻循环、安装触发的、重试的、`refresh_rbac`）在同一个进程里共用一把锁，一次只跑一轮：每一轮读、算、写都不带修订号条件，如果并发，先读、后提交的一轮会用旧的输入覆盖较新的结果（例如把一个模型应用的目标状态写回启动）。

node-daemon 一侧：

- 读不到节点配置：本轮不做任何调整，已经运行的实例保持原样，下一轮再读。system-config 所在的 OOD 停机时，其他节点上的实例就是这样继续运行的。
- 部署或启动失败：记录日志，下一轮再试。应用的失败还会写进它的实例上报，留下错误码和原因；调度器目前不根据这些错误做任何决策。本机直接运行的应用异常退出后，再次启动前会按 5 秒起、最长 300 秒的退避等待，期间错误一直保留在上报里。
- 实例自己退出：下一轮观察到“已退出”，目标仍是运行，就重新启动。这是节点本地的自愈。

节点失联时，节点上的实例不再上报，90 秒后不再算作存活，服务信息在下一次刷新时撤下这个节点。实例不会被迁移到别的节点：在调度器看来它仍然放置在原节点上，实例数没有不足，不需要补。规格状态里虽然定义了 DeployFailed（部署失败）和 Abnormal（异常），调度器目前不会根据运行情况主动设置它们。

> **规划：** 已放置实例的自愈和迁移：节点长时间失联、部署反复失败时，由调度器把规格标为部署失败或异常，回收实例或在其他节点重建。

## 对应实现

- `src/kernel/scheduler/src/main.rs`：常驻与 `--boot` 两种模式，常驻模式下启动后台调度循环和恢复未完成的安装
- `src/kernel/scheduler/src/system_config_agent.rs`：`schedule_loop`、`build_schedule_plan`、输入读取与校验、`refresh_rbac`、应用条目原地刷新、网关和权限输出
- `src/kernel/scheduler/src/scheduler.rs`：`schedule()` 及放置、服务信息计算
- `src/kernel/scheduler/src/app.rs`：应用实例条目的写入、停止、卸载
- `src/kernel/scheduler/src/install_plan_executor.rs`：安装计划的执行、触发调度、完成标记与恢复
- `src/kernel/scheduler/src/scheduler_server.rs`：`/kapi/scheduler` 方法分发
- `src/kernel/node_daemon/src/node_daemon.rs`：node-daemon 主循环、设备信息上报、节点配置与网关配置的处理、引导调度的触发
- `src/kernel/node_daemon/src/run_item.rs`：`ensure_run_item_state()` 状态机
- `src/kernel/node_daemon/src/kernel_mgr.rs`：内核服务的部署、启动、停止
- `src/kernel/node_daemon/src/app_mgr.rs`：应用实例的控制、实例上报、卸载清理
- `src/kernel/node_daemon/src/app_loader.rs`：应用运行方式判定、部署、启动、观察与部署描述比较
- `src/kernel/node_daemon/src/native_app.rs`：本机直接运行的应用进程与失败退避
- `src/kernel/node_daemon/src/service_pkg.rs`：服务包的加载和脚本执行
- `src/kernel/buckyos-api/src/runtime.rs`：服务进程里的实例上报（`update_service_instance_info`）
- `src/kernel/buckyos-api/src/control_panel.rs`：`NodeConfig`、实例上报写入
- `src/kernel/buckyos-api/src/app_mgr.rs`：实例上报、实例状态等结构
- `src/kernel/buckyos-api/src/app_install.rs`、`src/kernel/buckyos-api/src/scheduler_client.rs`、`src/kernel/buckyos-api/src/app_lifecycle.rs`：安装记录、安装计划执行记录、卸载清理请求与报告
- `src/frame/control_panel/src/app_install_deployer.rs`：Control Panel 提交安装计划并等待结果
- `src/frame/control_panel/src/app_install_driver.rs`：安装任务的各阶段，准备阶段写入 NamedStore
- `src/frame/control_panel/src/app_installer.rs`：停止、启动、卸载时写入 spec 和清理请求
- `src/frame/control_panel/src/user_mgr.rs`、`user_group_mgr.rs`、`agent_mgr.rs`、`agent_runtimes.rs`：调用 `refresh_rbac`
- `src/kernel/node_daemon/src/model_runtime/`：模型应用先停后启
- `src/kernel/buckyos-api/src/system_config.rs`：客户端对 `services/` 的 10 秒缓存

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [scheduler 实现说明](../../design/arch/scheduler/scheduler.md)
- [BuckyOS 调度器设计思考](../../design/arch/scheduler/scheduler_final.md)
- [第四章：Service 的生与死](<../../design/sdk/introduce/Chapter4 Service lifecycle.md>)
