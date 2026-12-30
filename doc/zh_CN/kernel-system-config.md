# 内核：system-config

system-config 是 BuckyOS 内核里保存 Zone 状态的 KV 服务，也是整个 Zone 的“真相源”：用户、设备、服务、权限、调度结果都写在这里。本文面向想读懂 BuckyOS 内核、或者要在系统服务里读写配置的开发者，讲清楚它为什么这样设计、键空间怎么组织、数据分成哪几类、读写的一致性和权限怎么保证，以及多 OOD 高可用目前做到了哪一步。

文中的 Zone 是同一个所有者的一组设备组成的逻辑云，是 BuckyOS 管理和调度的基本范围；OOD（Owner Online Device）是 Zone 里承载 system-config、调度器等核心服务的节点。

## 为什么要有一个真相源

Zone 里的设备会增减，服务会安装、升级、停止，用户和权限也会变化。如果这些状态分散在各个服务自己的存储里，服务之间就得互相通知、互相同步，出了问题也很难回答“系统现在应该是什么样”。

BuckyOS 把控制面的状态集中写进一个 KV 存储，所有内核组件都围绕它工作：

- 管理入口（例如 Control Panel）把用户的意图写成“规格”（spec），也就是期望状态；
- 调度器（scheduler）读取全部状态，推导出每个节点该运行什么、服务在哪里可以访问、谁有什么权限，再写回；
- 每个节点上的 node-daemon 读取写给本节点的配置，把节点拉到目标状态，再把实际情况上报回来；
- 各个服务从这里读取自己的设置和其他服务的访问地址。

组件之间不直接发命令，而是通过写数据、读数据协作。这样做的好处是：系统的目标和现状都能直接查看；调度器的一次决策只依赖它读到的一份数据，拿到同一份数据就能离线复现；任何组件重启后，重新读取就能接着工作。

代价有两个。第一，system-config 必须先于大多数服务可用，它在启动的关键路径上（见[内核流程：启动引导](flow-boot.md)）。第二，它不是 etcd、Consul 那样的通用分布式配置中心：目前没有变更订阅，也没有在多个节点之间复制数据。BuckyOS 面向个人、家庭和小型组织的 Zone，数据量和写入频率都不高，轮询加事务已经够用。

## 服务和存储

system-config 是一个独立进程，源码在 `src/kernel/sys_config_service/`。它运行在 OOD 上，由 node-daemon 启动并看护。

- 它以 kRPC（系统服务之间的 RPC 协议）提供服务，路径是 `/kapi/system_config`，端口 3200。同一端口的根路径上还挂着 Zone 的 DID 解析服务，回答 Zone 内设备、用户等 DID 文档的查询。别的 Zone 用户的公开资料（`type=user`），它替 Zone 内去对方的 Zone 取，在内存里缓存 10 分钟。
- 数据保存在嵌入式数据库 sled 里，目录是 `$BUCKYOS_ROOT/local/system_config/`（`$BUCKYOS_ROOT` 默认是 `/opt/buckyos`）。
- 值一律是字符串。系统通常写 JSON，也有 JWT（签名过的 DID 文档）和 PEM（私钥）。值的结构由写入它的组件约定；除了少数键（例如 `users/<user>/profile`，见后文“权限”），system-config 不检查值的内容。
- 前缀 `__meta/` 留给服务自己用：`__meta/schema_version` 记录存储格式版本（当前是 `1`，打开已有数据库时版本不符就拒绝启动），`__meta/revision/<key>` 记录每个键的修订号。客户端不能读写这个前缀，列目录时也看不到它。

为容纳同一事务中的调度动作和快照，`/kapi/system_config` 对通过回环地址建立的 TCP 连接允许最多 2 MiB 的请求体，其他连接的上限为 1 MiB。这一限制按直接连接的对端地址判断，也适用于本机代理转发的请求。所有请求都经过原有的身份和权限检查。

不同位置的调用方用不同的地址访问它：

| 调用方 | 地址 |
| --- | --- |
| OOD 上的系统服务（内核服务和框架服务） | `http://127.0.0.1:3200/kapi/system_config`，直连 |
| 其他节点上的系统服务；任何节点上的应用和 Agent | `http://127.0.0.1:3180/kapi/system_config`，由本机 NodeGateway（本机的 cyfs-gateway）转发到 OOD；容器里把 `127.0.0.1` 换成环境变量 `BUCKYOS_HOST_GATEWAY` 给出的地址 |
| 浏览器和客户端应用 | Zone 对外地址下的 `/kapi/system_config` |

Rust 代码通过 `SystemConfigClient`（`src/kernel/buckyos-api/src/system_config.rs`）访问，通常用 runtime 的 `get_system_config_client()` 取得，请求会自动带上当前身份的会话令牌。服务读写自己的设置时用 runtime 的 `get_my_settings()`、`update_my_settings()`，不必自己拼键名（见 [BuckyOS Runtime](../../sdk/zh_CN/runtime.md)）。

### 接口

| 方法 | 作用 |
| --- | --- |
| `sys_config_get` | 读一个键，返回值和它的修订号 |
| `sys_config_set` | 写一个键，存在就覆盖 |
| `sys_config_create` | 只在键不存在时写，已存在则失败 |
| `sys_config_delete` | 删除一个键，键不存在则失败 |
| `sys_config_append` | 在原值后面追加一段字符串 |
| `sys_config_set_by_json_path` | 把值当作 JSON，只改其中几个路径 |
| `sys_config_list` | 列出某个前缀下的直接子节点 |
| `sys_config_exec_tx` | 原子地执行一组写操作，可带修订号条件 |
| `dump_configs_for_scheduler` | 一次导出六个前缀下的全部键，只允许调度器和 node-daemon 调用 |
| `sys_refresh_trust_keys` | 重新加载信任公钥和权限策略 |
| `sys_config_resolve_oauth_did` | 用其他 Zone 的身份登录时，解析来源 Zone 的 DID |

## 键空间

键是用 `/` 分隔的路径。顶层分支是 `boot`、`devices`、`users`、`security`、`services`、`nodes`、`system`，Zone 的 DID 解析服务登记过文档后还会出现 `resolver`。下表列出系统组件实际读写的主要键：

| 键 | 内容 | 主要写入方 | 主要读取方 |
| --- | --- | --- | --- |
| `boot/config` | Zone 的启动配置：Zone DID 文档、OOD 列表、verify-hub 公钥等 | 首次启动时的引导调度 | system-config 自己（信任根）、调度器、DID 解析 |
| `devices/<node>/doc` | 设备的 DID 文档（JWT） | node-daemon 启动时登记 | DID 解析、身份校验 |
| `devices/<node>/info` | 设备运行信息：CPU、内存、GPU、IP、网络观测等 | node-daemon，每 30 秒 | 调度器据此构造节点 |
| `users/<user>/settings` | 账号主数据：类型、状态、所属组、密码哈希 | 初始化、Control Panel | 调度器、登录流程 |
| `users/<user>/doc`、`users/<user>/profile` | 用户 DID 文档（账号与 DID 的唯一绑定）；用户资料，其中公开的部分由 DID 解析以 `type=user` 发布 | Control Panel；用户自己可改 profile | 登录、身份校验、DID 解析 |
| `users/<user>/apps/<app>/spec` | 应用的期望状态 | 安装流程、Control Panel、调度器 | 调度器 |
| `users/<user>/apps/<app>/install_record` | 安装记录 | 安装流程 | Control Panel |
| `users/<user>/apps/<app>/settings` | 应用自己的设置 | 应用自己、管理界面 | 应用自己 |
| `users/<user>/agents/<agent>/...` | Agent 的 `spec`、`settings`、`profile`、`info`、`install_record`，以及 Agent 自己的私钥 `key` | Agent 安装与管理流程 | 调度器、Agent 运行时 |
| `security/<user>/key`、`security/verify-hub/key` | 私钥 | 初始化、账号管理 | 只有 `kernel` 角色（目前包括所有启用的系统服务）、OOD 设备和 root、`su_admin` 能读 |
| `services/<service>/spec` | 系统服务的期望状态 | 初始化、管理流程 | 调度器 |
| `services/<service>/instances/<node>` | 某个节点上实例的上报 | 服务自己或 node-daemon | 调度器 |
| `services/<service>/info` | 服务发现信息：可用节点和端口 | 调度器 | 调用方、网关配置 |
| `services/<service>/settings` | 服务自己的设置 | 服务自己、管理界面 | 服务自己 |
| `nodes/<node>/config` | 节点配置：本节点该运行哪些内核服务和应用实例，各自的目标状态 | 调度器 | node-daemon |
| `nodes/<node>/gateway_info`、`nodes/<node>/gateway_config` | 本节点网关的路由信息和配置 | 调度器 | node-daemon，写给本机 cyfs-gateway |
| `nodes/<node>/settings` | 节点的可调设置 | Control Panel | 调度器 |
| `system/rbac/policy` | 权限策略中动态生成的部分 | 调度器 | system-config 和所有做鉴权的服务 |
| `system/app_registry` | 应用注册表：给每个应用分配序号和主机名 | 安装流程 | 调度器、安装流程 |
| `system/scheduler/snapshot` | 上一轮调度的快照 | 调度器 | 调度器 |
| `system/scheduler/install_plan_executions/<id>` | 安装计划的执行记录 | 调度器 | Control Panel |
| `system/content_registry` | 内容处理器登记：哪个应用能打开哪类内容，能接收哪类分享 | 调度器 | 应用、桌面、客户端 |
| `system/buckyos_info` | 系统版本、构建号、安装和更新时间 | 首次启动时的引导调度；系统升级后由 system-config 刷新 | Control Panel、`buckyos system status` |
| `resolver/cache/<DID>/...` | Zone 的 DID 解析服务对外提供的文档，例如群的 DID 文档、本 Zone 应用的 AppDoc | msg-center 发布群 DID 时；control-panel 上架 App 时 | 同端口上的 DID 解析 |

两点说明：

- 应用实例的服务 ID 是 `<app_id>@<user_id>`（AppInstanceId），所以应用的实例上报和服务信息也放在 `services/` 下，例如 `services/<app_id>@<user_id>/info`。
- 想改变系统行为时，应该改期望状态（各种 `spec`），而不是直接改调度器的输出（`nodes/<node>/config`、`services/<service>/info`）。调度器的输出由它按输入推导，手工修改可能在下一轮被覆盖，也可能和调度器的快照对不上。

## 四类数据

键名的最后一段大体说明了数据的性质。BuckyOS 反复使用下面四类：

| 类别 | 含义 | 例子 |
| --- | --- | --- |
| Info | 运行时上报的信息，由上报方写，其他角色只读 | `devices/<node>/info`、`services/<service>/instances/<node>` |
| Settings | 用户或管理员可调的配置，系统不会自动修改 | `users/<user>/settings`、`services/<service>/settings`、`users/<user>/apps/<app>/settings`、`nodes/<node>/settings` |
| Config | 系统自动构造的运行配置，用户不应手改 | `boot/config`、`nodes/<node>/config`、`nodes/<node>/gateway_config`、`system/rbac/policy` |
| Doc | 带签发人、可验证、通常只读的文档 | `devices/<node>/doc`、`users/<user>/doc`；应用的 AppDoc 也嵌在应用的 spec 里 |

此外还有两种常见的键：`spec` 是期望状态，由安装流程或管理入口写、调度器消费；`profile` 是用户或 Agent 的资料，本人可以改。`services/<service>/info` 名字里带 info，但它是调度器从实例上报汇总出来的结果，按性质更接近 Config。

区分这几类，是为了说清楚谁负责一份数据：Info 过期，说明上报方出了问题；Config 被手工改了，下一轮可能被覆盖；Settings 系统不会动，改错了要由人来改回。权限也大体按这个划分：服务可以写自己的 Info 和 Settings，只能读自己的 spec。

## 一致性：修订号、事务和缓存

system-config 只有一个服务进程和一个数据库，服务端对存储加一把全局锁，请求依次执行。所以在服务端，读总能看到之前所有成功的写。

每个键有一个修订号，每次写入加一，读取时随值一起返回。单键写入之外，有三种常用的写法：

- `create` 只在键不存在时成功，适合初始化，防止覆盖已有数据。
- `set_by_json_path` 只改 JSON 里的几个路径，例如调度器只改 `nodes/<node>/config` 里的 `/apps/<app_instance_id>`，不碰同一文档里的其他条目。
- `exec_tx` 把一组操作（创建、更新、追加、按路径修改、删除）放在一个数据库事务里，要么全部生效，要么全部不生效。它可以带一个条件 `main_key = {key, revision}`：提交时该键的修订号必须等于给定值，否则整笔事务被拒绝；事务成功后，这个键的修订号加一，即使事务本身没有写它。这让 `main_key` 可以当作一把乐观锁。例如安装流程以 `system/app_registry` 的修订号为条件，同时写注册表、应用 spec 和安装记录，几个安装并发时只会有一个成功，其余的重读后重试。

调度器每一轮的全部决策也是合成一笔 `exec_tx` 写回的，所以节点不会读到“只写了一半”的调度结果。

任何写操作（含 `append` 和 `exec_tx`）涉及 `boot/config` 或 `system/rbac/` 下的键时，system-config 在提交后立即重新加载信任公钥和权限策略。服务先校验待写入的启动公钥和策略规则的字段数量，拒绝删除 `boot/config`。重载时先构建完整公钥表，权限策略应用成功后再一次替换。其他 kRPC 请求等待安全配置写入和重载完成后再验签、鉴权。

显式调用 `sys_refresh_trust_keys` 失败时，原有公钥表保留。若安全配置已提交而重载失败，写请求会报告这一状态。后续请求先重试重载，成功后再处理请求，避免已撤销的权限继续生效。

客户端有一层缓存：`SystemConfigClient` 只缓存 `services/` 和 `system/rbac/` 下的键，有效期 10 秒；通过同一个客户端写入会让对应缓存失效。所以别的进程改了服务信息或权限策略，最多要过 10 秒才能被看到。权限策略有一个例外：其他服务通过 runtime 做鉴权时，判定为拒绝会绕过缓存重读一次策略再判断（每个进程每秒最多一次），让刚授予的权限尽快生效。system-config 自己则在策略写入后立即重新加载。

目前没有变更订阅。调度器和 node-daemon 都是每 5 秒主动读一次；服务如果关心某个设置的变化，需要自己决定何时重读。少数场景另有事件通知，例如 node-daemon 上报设备信息时，会同时通过 kevent（内核的事件通知机制）发布 `/devices/<node>/info` 事件（见[内核流程：kevent 与 kmsg](flow-kevent-kmsg.md)）。

> **规划：** 在客户端加入变更订阅（watch），值变化时自动刷新缓存，减少轮询。

## 权限

### 身份与 RBAC

每个请求都带一个由 verify-hub（统一登录和签发会话令牌的服务）签发的会话令牌，system-config 先验证令牌，再按 RBAC 策略同时检查用户和应用两侧的身份。会话令牌、角色和策略的来源都在 [权限与隐私](permission-and-privacy.md) 里讲，这里只写 system-config 特有的部分。

信任公钥来自 `boot/config` 里的 verify-hub 公钥和所有者公钥，以及本设备的公钥。`verify-hub` 只能使用启动配置里的公钥。遇到其他未缓存的签发人时，如果它是管理员级的账号（root 或管理员类型），或是已登记的 OOD、普通节点，system-config 从自己的库里读出它的 DID 文档取得公钥，并缓存下来。

键 `k` 对应的资源路径是 `obj://config/<k>`；读和列目录检查 `read`，各种写操作检查 `write`，`exec_tx` 里的每个键都单独检查。规则可以用和角色同名的占位符指代请求者自己，例如 `users` 角色的 `obj://config/users/{users}/*` 只允许用户读自己名下的键，`app` 角色的 `obj://config/users/{user}/apps/{app}/settings` 只允许应用读写自己的设置。按默认策略，普通用户和应用只能读写自己名下的键，读启动配置和各服务的 `info`；`services/` 下启用的系统服务目前都在 `kernel` 角色里，可以读写全部键。

除了 RBAC，system-config 还有几条硬性检查：

- `__meta/` 下的键任何人都不能访问；
- 写 `system/buckyos_dev_config` 必须带 sudo；
- 受限会话只能读自己的 settings 和 profile、写自己的 profile；
- 不是身份管理者（系统服务、设备、root 和管理员类型的账号）的调用方写 `users/<user>/profile` 时，资料里的 DID 必须和 `users/<user>/doc` 绑定的一致，而且不能删除它；
- `dump_configs_for_scheduler` 只允许调度器和 node-daemon 调用。

### 引导模式

全新的 Zone 里还没有 `boot/config`，verify-hub 也还没运行，没有人能拿到会话令牌。这时 system-config 处在引导模式：它只接受由本设备私钥签名、受众（`aud`）为 `system-config-bootstrap` 的断言，node-daemon 用这种断言登记设备、以 `--boot` 方式运行调度器写入初始数据。引导调度结束时刷新信任公钥，或者收到第一个有效的 verify-hub 会话令牌后，引导模式关闭，不再打开。此后设备断言只保留两项能力：读取和列目录，以及 node-daemon 写本设备的 `devices/<node>/doc` 和 `devices/<node>/info`。首次启动的完整过程见 [内核流程：启动引导](flow-boot.md)。

## 高可用

当前每个 OOD 上的 system-config 是独立的单机存储：每个 OOD 上的 node-daemon 都启动一份本地的 system-config，并且只连接本机这一份，OOD 之间不复制数据。非 OOD 节点不运行 system-config，通过本机 NodeGateway 访问 OOD 上的那一份。

所以目前实际可用的是单 OOD 的 Zone。这台 OOD 停机时，整个 Zone 的控制面也停止，调度、安装、登录都无法进行；其他节点上已经运行的实例不会因此被停掉，等 OOD 恢复后再继续收敛。多 OOD 的 Zone 首次启动时，第一个 OOD 要等所有 OOD 的 `devices/<node>/info` 都出现在自己的库里才执行引导调度，而其他 OOD 只写各自本机的库，所以这一步目前不会完成。

> **规划（部分实现）：** 一个 Zone 可以有 2n+1 个 OOD，system-config 在它们之间组成多数派一致性存储，任意少数 OOD 故障时 Zone 仍可读写。已经实现的部分：OOD 在局域网内互相发现、OOD 之间保持 rtcp 隧道，网关把 system-config 的请求指向所有 OOD（见 [内核流程：启动引导](flow-boot.md) 的“OOD 之间如何互相找到”）。尚未实现：数据复制、多数派写入、故障切换。

## 对应实现

- `src/kernel/sys_config_service/src/main.rs`：服务入口、kRPC 方法分发、鉴权、引导模式、信任公钥加载、`dump_configs_for_scheduler`
- `src/kernel/sys_config_service/src/sled_provider.rs`：sled 存储、修订号、事务和条件提交
- `src/kernel/sys_config_service/src/kv_provider.rs`：存储接口
- `src/kernel/sys_config_service/src/install_info.rs`：`system/buckyos_info` 的维护
- `src/kernel/sys_config_service/src/zone_did_resolver.rs`：同端口上的 Zone DID 解析
- `src/kernel/sys_config_service/src/foreign_profile.rs`：去别的 Zone 取用户公开资料及其缓存
- `src/kernel/buckyos-api/src/system_config.rs`：`SystemConfigClient`、客户端缓存、事务编码
- `src/kernel/buckyos-api/src/rbac_config.rs`：默认 RBAC 模型和策略、策略加载与同步
- `src/kernel/buckyos-api/src/runtime.rs`：system-config 地址选择、`get_my_settings` / `update_my_settings`、服务侧鉴权
- `src/kernel/buckyos-api/src/control_panel.rs`：`NodeConfig` 等节点配置结构、实例上报写入
- `src/kernel/buckyos-api/src/app_mgr.rs`：服务规格、实例上报、服务信息等结构
- `src/kernel/buckyos-api/src/app_schema.rs`：`system/app_registry` 的结构
- `src/kernel/buckyos-api/src/app_install.rs`、`src/kernel/buckyos-api/src/app_availability.rs`、`src/kernel/buckyos-api/src/scheduler_client.rs`：安装相关键的命名
- `src/kernel/scheduler/src/system_config_agent.rs`：`system/rbac/policy` 的生成
- `src/kernel/scheduler/src/system_config_builder.rs`：首次启动写入的初始键
- `src/kernel/node_daemon/src/node_daemon.rs`：启动本地 system-config、首个 OOD 判断、设备登记与设备信息上报
- `src/kernel/node_daemon/src/boot.rs`：OOD 在局域网内的互相发现
- `src/kernel/node_daemon/src/kernel_mgr.rs`：为系统服务签发登录断言
- `src/kernel/scheduler/src/main.rs`：`--boot` 引导调度
- `src/kernel/scheduler/src/install_plan_executor.rs`：以 `system/app_registry` 的修订号为条件的安装事务
- `src/frame/msg_center/src/group_publication.rs`：写入 `resolver/` 下的群 DID 文档
- buckyos-base 仓库 `src/rbac/`：RBAC 判断（`enforce`）
- buckyos-base 仓库 `src/kRPC/src/session_token.rs`：会话令牌与 sudo 身份

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [system-config Key Reference](../../design/arch/system_config_reference.md)
- [BuckyOS Security Arch](<../../design/arch/BuckyOS Security Arch.md>)
