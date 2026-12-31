# 内核：调度器

调度器（scheduler）是 BuckyOS 内核里唯一做决策的组件：它从 system-config 读取 Zone 的现状，推导出每个节点该运行什么、服务从哪里可以访问、谁有什么权限，再写回 system-config。本文讲调度器调度哪些对象、输入是什么、按什么规则计算、输出写到哪里，面向想了解或修改调度逻辑的开发者。至于什么触发一轮调度、结果怎么在节点上落地、失败怎么重试，见[内核流程：调度器的驱动力](flow-scheduler-loop.md)。最后一节介绍规划中的 Thunk 调度，以及目前实现到了哪里。

阅读前最好先了解 [system-config](kernel-system-config.md)：调度器的输入和输出都是其中的键。

## 定位：确定性的状态推导器

BuckyOS 里只有调度器做决策。其他组件，包括每个节点上的 node-daemon 和各个服务，只按已经写好的目标状态执行、收敛、上报。

调度器把每次决策做成原子的：

1. 一次性读出全部输入；
2. 在内存里计算，计算过程中不再读取任何新状态；
3. 把这一轮的所有决策合成一笔事务写回。

除了当前时间（用来判断实例是否还活着）之外，一次决策只取决于本轮输入和上一轮的快照，可以看作一个纯函数。这样设计有几个直接的好处：

- 容易复现。出了问题，拿到当轮的输入和时间就能离线重放，测试也只需要构造内存里的数据结构，不需要模拟网络和存储。
- 崩溃安全。调度器在写入前崩溃，本轮决策没有生效，下一轮从头重算；在写入后崩溃，决策已经完整生效。真正运行中的服务由 node-daemon 管理，调度器崩溃只会让新的决策暂停，不影响正在运行的东西。
- 没有自己的存储。调度器的全部状态（包括快照）都在 system-config 里，不需要单独的恢复流程。
- 只有一个决策者，就不需要多个决策者之间的共识协议。执行侧的一致性靠“幂等收敛加下一轮重算”来保证。

调度器不负责的事情同样重要：任务的分发和排队、工作流的编排、业务语义都不在这里。调度器只回答“应该是什么状态”和“放在哪里”。

调度器的源码在 `src/kernel/scheduler/`。核心算法 `NodeScheduler` 在 `scheduler.rs`，不做任何 IO；读写 system-config、把动作翻译成键值操作的部分在 `system_config_agent.rs`、`app.rs`、`service.rs`。进程有两种运行方式：

- `scheduler --boot`：Zone 首次启动时运行一次，在同一笔事务中写入初始数据和第一轮调度结果；
- 常驻模式通常每轮间隔 5 秒，连续失败时逐步增加到 30 秒，同时在 3400 端口提供 kRPC 服务 `/kapi/scheduler`。方法有安装计划的提交、查询、取消和重试（`submit_install_plan`、`get_install_plan_status`、`cancel_install_plan`、`retry_install_plan`），重算权限（`refresh_rbac`），修改网关的短入口（`mutate_shortcut`），以及 `run_thunk`。

## 输入

每轮开始时，调度器调用 system-config 的 `dump_configs_for_scheduler`，一次取得 `boot/`、`devices/`、`users/`、`services/`、`system/`、`nodes/` 六个前缀下的全部键。然后做两件事。

先校验应用相关的数据：`system/app_registry` 必须存在且格式正确；每个应用的 spec 必须和注册表里分配的序号、主机名一致；节点配置里每个应用条目的键必须等于它的 AppInstanceId。任何一项不对，本轮直接放弃，宁可不动，也不按错误的数据做决策。

再从这些键构造调度用的数据：

| 调度数据 | 来源 |
| --- | --- |
| 节点 | `devices/<node>/info`：节点类型、网络区域、是否支持容器、CPU、内存、GPU。缺少资源数据时按 2000 MHz、2 GiB 内存估计 |
| 用户 | `users/<user>/settings` 里状态为 Active 的账号 |
| 服务规格 | `services/<service>/spec`（系统服务）和 `users/<user>/apps/<app>/spec`（应用）。静态网页应用没有进程，不参与放置 |
| 应用实例 | 以 `nodes/<node>/config` 里的 `apps` 条目为准；实例上报只用来更新它的存活时间，不能凭空创建一个放置 |
| 系统服务实例 | 以 `nodes/<node>/config` 里的 `kernel` 条目为准，不论节点状态；实例上报 `services/<service>/instances/<node>` 只给同一节点上的条目带来存活时间、状态和端口，没有条目的上报（服务已从那个节点移除）不算 |
| 上一轮快照 | `system/scheduler/snapshot` |

## 调度对象

### 节点（NodeItem）

节点是资源的载体。节点类型有 OOD、Server、Desktop、Mobile、Sensor、IoTController；只有 OOD 和 Server 会被放置服务实例。每个节点自带一个标签 `node:<node_id>`，规格可以用它把实例钉在某个节点上。

节点状态有 New、Prepare、Ready、Abnormal、Unavailable、Removing、Deleted。只有 Ready 的节点能放置新实例。节点状态读自 `devices/<node>/info` 的 `state` 字段，缺省按 Ready 处理；node-daemon 目前上报的设备信息不带这个字段，所以节点状态实际上还不参与调度，所有节点都按 Ready 处理。

节点的资源来自设备信息：可用内存是总内存减去上报的用量，可用 CPU 目前按总量计，不扣除实际用量。

### 服务规格（ServiceSpec）

规格是被调度的对象，描述一个服务的目标状态和资源需求。规格的 ID 是系统服务名，或者应用实例的 AppInstanceId（`<app_id>@<user_id>`）。主要字段：

- `spec_type`：Kernel（系统服务）、Service、App（应用）。目前所有 `services/<service>/spec` 都按 Kernel 处理，Service 类型没有使用。
- `best_instance_count`：期望的实例数。
- `need_container`：是否必须运行在容器里。应用默认需要容器；带脚本包的应用、在所有者本机运行时上运行的 Agent、模型应用不需要。
- 资源需求：CPU、内存、GPU 显存和算力。目前每个规格都按 50 MHz CPU、32 MiB 内存计算，GPU 需求为 0。
- `node_affinity`：要求节点带有的标签，目前只有在所有者本机运行时上运行的 Agent 用它钉在指定节点上；`network_affinity`：倾向的网络区域，目前没有规格设置它。
- `service_ports_config`：服务名到端口的映射。

管理员在[应用服务](system-services.md#启用和禁用)里禁用可选框架服务时，control-panel 把 `enable` 改为 `false`，保留原来的 `state`。除已删除的服务外，调度器把禁用的服务按 Disable 处理，重新启用后再按原来的 `state` 调度。调度器只对 `KernelServiceSpec::OPTIONAL_SERVICES` 列出的六个框架服务应用这个开关，读取受保护服务的规格时一律按 `enable=true` 处理。

| 规格状态 | 配置里的 `state` 和系统服务开关 | 调度器怎么处理 |
| --- | --- | --- |
| New | `new` | 放置实例，然后改为 Deployed |
| Deployed | `running` | 实例不足时补足 |
| Disable | `stopped`、`stopping` 或可选框架服务的 `enable` 为 `false` | 暂停实例，保留节点配置条目 |
| Deleted | `deleted` | 回收所有实例 |
| Abnormal | `restarting`、`updating` | 不放置、不回收 |

代码里还有 DeployFailed 状态，目前没有任何地方会设置它。

### 实例（ReplicaInstance）

实例是一个规格在某个节点上的一份，用（服务身份，节点）唯一标识。状态有 Prepare、Running、Suspended、Deleted。实例带一个 `last_update_time`，表示最近一次可接受的存活证明，可能来自真实的上报，也可能来自调度器在放置时注入的临时值（见下文）。

### 服务信息（ServiceInfo）

服务信息是根据存活的实例算出来的访问信息：只有一个存活实例时是单实例，否则是带权重的实例集合（目前权重都是 100）。写到 `services/<id>/info` 时，内容是各节点的 DID、网络 ID 和端口，选择方式为 `random`。调用方和网关都以它为准找到服务。

### OPTask

OPTask 是运维任务的数据结构，挂在节点上，目前只定义了一种任务体 `NodeInitBaseService`。检查 OPTask 的逻辑是空的，不会产生任何动作。它将来由 Function Instance 取代，见最后一节。

## 一轮计算：`schedule()`

`NodeScheduler::schedule()` 分四步。

### 第一步：节点审查

New 状态的节点改为 Prepare，Removing 的改为 Deleted。节点数不超过 7 的小系统做了一个简化：如果这一步产生了动作，本轮跳过后面的步骤，避免节点变化和实例变化在同一轮里叠加。按上一节所说，节点目前都是 Ready，这一步通常不产生动作。

### 第二步：规格的实例化与反实例化

这一步只在规格发生变化时执行：与上一轮快照相比，规格的数量变了，某个规格的状态、实例数、CPU 和内存需求、亲和性、是否需要容器变了；另外，有应用处于暂停状态且运行中的实例不足时也会执行。模型应用的启停和资源需求每次加载都会变，由下面的“模型应用”每轮单独处理，在这里只有它被删除才算变化。规格和节点配置里的系统服务条目都不带版本，系统服务的升级不经过这一步。

对每个规格：

- New 或 Deployed：对应用，先把暂停的实例恢复运行（按节点 ID 排序，恢复到期望数量为止），这样重新启动的应用回到原来的节点、沿用原来的数据卷。然后如果现有实例数少于期望数，就放置缺少的那几个。New 的规格放置后改为 Deployed，写回配置是 `running`。
- Disable：应用实例标为 Suspended，节点配置里的目标状态改为停止。系统服务不再放置新实例，已放置的实例在下文的节点配置刷新时处理。
- Deleted：回收这个规格的全部实例。应用的节点配置条目保留，目标状态改为停止，卸载时还附上清理请求；系统服务的条目从节点配置中删除。

调度只扩不缩：现有实例数不少于期望数时什么都不做。已经写进节点配置、还没有上报的系统服务也算现有实例，所以在它第一次上报之前规格有变化，也不会再放一份到别的节点；所在节点不再是 Ready 时也不迁走（服务的数据在那个节点上），要换节点由管理员删掉那个条目，之后哪一轮有规格变化，就在那一轮重新放置。节点失联时实例怎样处理，见 [内核流程：调度器的驱动力](flow-scheduler-loop.md) 的“失败与重试”。

### 放置算法

放置分过滤和打分两步。

过滤，节点必须同时满足：

1. 状态是 Ready；
2. 类型是 OOD 或 Server；
3. 规格需要容器时，节点支持容器；
4. 可用 CPU、内存、GPU 显存和算力不低于需求；
5. 规格有 `node_affinity` 时，节点带有这个标签。

打分，分数越高越优先：

- 资源余量：放置后剩余 CPU 比例与剩余内存比例的平均值，乘以 100；
- 负载均衡：可用 CPU 比例乘以 50，倾向把实例分散开。因为可用 CPU 按总量计，这一项目前只反映同一轮里已经分到这个节点的实例；
- 网络亲和：节点的网络区域等于规格的 `network_affinity` 时加 30。

分数相同的节点之间没有固定的先后。

按分数从高到低选出需要的节点数。同一轮里放置多个规格时，调度器维护一份“影子账本”，每放置一个实例就扣减那个节点的可用资源，防止同一轮把多个规格都压到同一个节点上而超卖。

如果某个规格找不到任何符合条件的节点，`schedule()` 返回错误，整轮放弃。

端口按下面的规则分配：

- 应用的 `www` 服务：`10000 + app_index × 16`，其中 `app_index` 是注册表给应用分配的序号；算出来是 10080 时改用 10081；
- 其他服务：使用规格里给出的端口。

应用实例的端口以节点配置里分配的为准；系统服务的端口以实例上报的为准，也就是服务启动后实际监听的端口。

新放置的实例会立即被赋予当前时间作为存活时间，于是本轮就能生成服务信息。这是为了打破启动阶段内核服务之间的依赖环：服务 A 启动时需要找到服务 B，而 B 的服务信息又要等 B 上报之后才有。这个临时值只在放置的那一轮有效，下一轮起实例要靠真实的上报才算存活。

### 模型应用

模型应用（在本地运行的大模型）不走上面的通用放置，而是每轮单独处理：按各节点上报的模型运行时（`nodes/<node>/model_runtime/` 下的状态和设置）里的内存池容量，按规格 ID 的顺序把模型绑定到节点。候选节点只有系统服务 `local-models` 所在的那一个（它转发请求只连本机，权重也只在那个节点上），并且那个节点上管理员没有关掉本地模型、设备是 Ready；放不下就不绑定。一个 Zone 只允许一个 `local-models`。如果它同时被放在多个节点上，调度器记录错误并跳过本轮模型调度。在别的节点上的模型实例，运行中的停掉，暂停的重新绑定到候选节点；分配不再成立的暂停实例重新分配。同一个节点上，等待启动的模型按请求时间先后启动，内存池放不下就等着，不抢占已在运行的模型；运行中的模型按分配时的预留和它现在的资源需求中大的那个记账。模型应用在一轮里写不进去，只跳过它自己，不影响这一轮的其他动作。

禁用 `local-models` 后，调度器视为没有可用的模型节点，暂停正在运行的模型实例，停止分配新实例。模型应用的需求保留，重新启用后按可用资源调度。

### 第三步：资源优化

尚未实现。

### 第四步：计算服务信息

对每个规格，收集状态为 Running、并且最近 90 秒内有存活证明的实例，生成新的服务信息。它和上一轮不同就写回。同一个规格通常至少间隔 30 秒才再次写回，避免实例上报抖动时服务信息频繁变化。比较时包括各实例最近一次上报的时间，所以运行中的服务大约每 30 秒重写一次服务信息，内容通常不变。

服务从没有可用实例变为有可用实例时，也就是首次可用或故障、重启后恢复时，不等这 30 秒，当轮写回，网关随即恢复转发。

禁用系统服务时也无需等待这 30 秒。调度器在同一轮清空 `services/<服务名>/info` 的 `node_list`、撤下网关中的服务路由，并从动态权限策略中移除该服务的 `kernel` 组成员关系。

90 秒的存活窗口不是请求级别的可用性保证。调度器只关心实例“第一次被判定为掉线”的时刻，允许实际失联和被宣告下线之间有误差。所以调用方的规则是：服务信息说可用而访问失败时，可以重试；服务信息说不可用时，应直接返回失败。

## 输出

### 动作和它们对应的键

`schedule()` 返回一组动作，再由 `system_config_agent.rs` 翻译成键值操作：

| 动作 | 写入 |
| --- | --- |
| `ChangeNodeStatus` | `nodes/<node>/config` 的 `state` |
| `ChangeServiceStatus` | `services/<service>/spec` 或 `users/<user>/apps/<app>/spec` 的 `state` |
| `InstanceReplica` | `nodes/<node>/config` 里的 `kernel/<service>` 或 `apps/<app_instance_id>` 条目 |
| `UpdateInstance` | 将应用条目的 `target_state` 改为停止 |
| `RemoveInstance` | 应用：保留条目，目标状态改为停止，附上清理请求；系统服务：删除 `kernel/<service>` 条目 |
| `DropInstance` | 删除应用条目（模型应用换节点时使用） |
| `UpdateServiceInfo` | `services/<id>/info` |

### 同一笔事务里的其他输出

除了上面的动作，同一轮还会生成这些内容，和动作一起放进同一笔事务：

- 系统服务条目的原地刷新。每轮检查节点配置里的 `kernel/<服务名>`。禁用时把运行目标从 `Started` 改为 `Stopped`，并将条目内的 `service_sepc.enable` 置为 `false`。重新启用后，调度器只恢复由此开关停止的实例，保留原节点和数据。原本就停止的实例仍然停止。
- 应用条目的原地刷新：应用 spec 的部署描述（AppDoc 的对象 ID 和 `spec_generation`）变了，就改写节点配置里对应条目的执行规格和部署描述，应用升级走的就是这条路径（节点上怎样替换，见 [内核流程：调度器的驱动力](flow-scheduler-loop.md)）。Agent 的运行方式（容器或本机）也在这里跟随所有者的设置变化。
- 权限策略：首轮、或者用户、节点、规格（模型应用的启停和资源需求不算）相对快照有变化时，重新生成 `system/rbac/policy`（见 [权限与隐私](permission-and-privacy.md)）。节点的比较包括上报的内存用量，所以设备信息每次上报（约 30 秒）后都会重新生成一次。
- 调度器每轮生成一份全 Zone 共用的服务和应用路由表，与每个节点的 `nodes/<node>/gateway_info` 比较。服务下线、恢复、端口或权重改变时，调度器在发布服务信息的同一笔事务中修正受影响的路由。已有的缺失或过期条目也会被修复。仅实例上报时间变化不会触发网关写入。
- 节点信息变化时，调度器会为所有节点重新生成 `gateway_info` 和 `gateway_config`。放置或回收了实例、原地刷新过应用条目、迁出了模型应用、域名托管配置过期的节点也会重新生成这两份配置。内核服务按 `/kapi/<service>` 路径路由，应用按子域名路由（见[内核：cyfs-gateway](kernel-gateway.md)）。
- 内容处理器登记 `system/content_registry`：根据已启用应用声明的内容处理器重新生成。
- 节点执行器的授权：根据 `nodes/<node>/settings` 和 Agent 规格，生成写进节点配置的授权快照。
- 扩展工具：把 `system/ext_tools/desired/<id>` 按各节点的平台展开，写进节点配置的 `ext_tools`。
- AICC（Zone 统一的 AI 调用入口）的托管 Provider：Zone 使用 SN 时，保持 `services/aicc/settings` 里由 SN 提供的 AI Provider（实例 `sn-aicc-provider`，地址和登录地址取自 Zone 文档的 `sn`）与 Zone 配置一致。用户删掉的不重建，用户停用的、改成别的协议或登录方式的不动，没有 SN 的 Zone 不变。在这之前激活的 Zone 里的旧实例 `sn-ai-provider-default` 也不动。AICC 在 30 秒内发现配置变了并重新加载。

引导模式（`--boot`）下不生成内容登记、执行器授权和扩展工具，也不检查域名托管配置是否过期；权限策略则总是生成。

### 快照

调度器比较本轮与上一轮的用户、节点、规格、实例、服务信息及其刷新时间。只要其中一项发生变化，调度器就把 `system/scheduler/snapshot` 加入本轮的事务。快照与调度动作一起生效。实例的上报时间也参与比较，所以活跃的 Zone 几乎每轮都会更新快照。下一轮从 system-config 读取实际配置，用快照判断变化。

## Thunk 调度（规划，部分实现）

> **规划（部分实现）：** 用 Function Instance 取代 OPTask，作为调度器的新原语。
>
> 目标：调度原语从命令式的“在某个节点上执行某个脚本”，降级为纯函数调用 `exec(fun_id, params)`。一次这样的调用叫 Thunk，即函数加参数，调度器只决定在哪个节点求值，不理解业务语义。有副作用的可变状态通过带版本的节点状态 `node_state(id, version)` 变成不可变输入；计算结果以命名对象（用内容哈希标识的不可变对象）保存，相同的 Thunk 可以跨任务复用结果。工作流的编排留在 workflow 服务里（用户态），持久的任务交接和排队由 task-manager 负责，调度器保持“只做确定性分配”的定位不变。
>
> 已经实现的部分：
>
> - 数据结构：`FunctionObject`（函数类型、内容引用、是否纯函数、参数和结果的类型与 schema）和 `ThunkObject`（`fun_id` 加参数），都是命名对象，定义在 `src/kernel/buckyos-api/src/thunk_object.rs`。函数类型有 ExecPkg、Script、OPTask、Operator、Native。
> - 调度器的 kRPC 方法 `run_thunk` 实现了选点这一半：检查参数是否就绪（对象 ID 类参数的存在性检查目前是占位逻辑，只要非空就算存在），从同一份 system-config 数据构造 Ready 节点作为候选，按资源、亲和性、是否需要 GPU 过滤和打分，选出一个节点。投递这一半是存根，只返回一张回执，说明应由外部分发者把任务绑定到节点。仓库里目前没有调用 `run_thunk` 的地方。
> - workflow 服务在自己的进程里执行 Native 类型的 Thunk（`LocalThunkRunner`），通过 `ThunkDispatcher` 接口接入，不经过调度器。
>
> 尚未实现：跨节点投递和节点侧的 Thunk 执行、OPTask 的执行闭环、带版本的节点状态、以命名对象为基础的结果复用、负责持久交接的任务分发模块。节点上已有的 Node Executor 目前用于 Agent 的命令执行，不执行 Thunk。

## 对应实现

- `src/kernel/scheduler/src/scheduler.rs`：`NodeScheduler`，调度对象、四步计算、放置算法、服务信息计算、OPTask 结构
- `src/kernel/scheduler/src/system_config_agent.rs`：读取输入与校验、构造调度数据、动作到键值的翻译、应用条目原地刷新、权限和网关配置生成、内容登记、调度循环
- `src/kernel/scheduler/src/app.rs`：应用实例在节点配置中的写法、运行方式、模型应用条目
- `src/kernel/scheduler/src/service.rs`：系统服务实例和服务信息的写法
- `src/frame/control_panel/src/system_services.rs`：可选系统服务的启用设置
- `src/kernel/scheduler/src/main.rs`：`--boot` 与常驻两种模式、初始数据生成
- `src/kernel/scheduler/src/system_config_builder.rs`：首次启动写入的初始键和系统服务规格
- `src/kernel/scheduler/src/zone_route_builder.rs`：网关路由生成
- `src/kernel/scheduler/src/executor_auth.rs`：节点执行器授权快照
- `src/kernel/scheduler/src/ext_tools_projection.rs`：扩展工具展开到节点配置
- `src/kernel/scheduler/src/install_plan_executor.rs`：安装计划的执行
- `src/kernel/scheduler/src/scheduler_server.rs`：`/kapi/scheduler` 的方法分发
- `src/kernel/scheduler/src/thunk_runner.rs`：`run_thunk` 的选点逻辑和投递存根
- `src/kernel/scheduler/src/scheduler_test.rs`、`src/kernel/scheduler/src/model_pass_test.rs`：调度算法的测试
- `src/kernel/buckyos-api/src/lib.rs`：应用端口的起点 `BASE_APP_PORT`
- `src/kernel/buckyos-api/src/app_schema.rs`：应用注册表与其校验、`native_agent_node`
- buckyos-base 仓库 `src/name-lib/src/device.rs`：设备信息 `DeviceInfo`，节点资源的来源
- `src/kernel/buckyos-api/src/app_mgr.rs`：服务规格、实例上报、服务信息的结构和状态枚举
- `src/kernel/buckyos-api/src/control_panel.rs`：节点配置 `NodeConfig`
- `src/kernel/buckyos-api/src/local_models.rs`：模型运行时和模型分配
- `src/kernel/buckyos-api/src/thunk_object.rs`：`FunctionObject`、`ThunkObject`
- `src/kernel/buckyos-api/src/scheduler_client.rs`：调度器的 kRPC 客户端
- `src/kernel/workflow/src/dispatcher.rs`、`src/kernel/workflow/src/local_thunk_runner.rs`：workflow 的 Thunk 投递接口和本地执行
- `src/kernel/node_daemon/src/node_executor_host.rs`：节点上的 Node Executor

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [scheduler 实现说明](../../design/arch/scheduler/scheduler.md)
- [BuckyOS 调度器设计思考](../../design/arch/scheduler/scheduler_final.md)
- [使用 Function Instance 实现分布式调度器](../../design/arch/scheduler/使用function_instance实现分布式调度器.md)
- [基于 Function Instance 的分布式调度系统](../../design/arch/scheduler/function_instance调度器论文.md)
- [Node Executor 设计](../../design/arch/node_exector.md)
- [Workflow Service 技术需求](<../../design/workflow/workflow service.md>)
