# klog 系统生命周期与升级恢复

> **规划：** 本文是 2026-12-31 的接入设计基线。当前 klog 仍独立运行，尚未接入系统调度和 Node Updater；下述系统状态、部署记录、自动编排和升级门禁均待实现。已有管理命令及恢复能力以 [恢复运维](recovery.md) 为准；运行时接口见 [接口契约](integration-contracts.md)。

## 1. 权威来源与责任

| 事实 | 唯一负责方 | klog 的边界 |
| --- | --- | --- |
| Zone 设备身份、凭据、信任与 RBAC | 系统身份供应方 | 验证供应的材料，不签发系统身份，不自行登录取得集群管理权 |
| cluster ID、唯一 bootstrap、目标实例、版本、资源限制 | system-config 中的部署记录，由授权控制器管理 | 本地持久 identity 必须与部署事实匹配 |
| 目标设备及故障域放置 | scheduler | 设备放置不自动改变 Raft membership |
| 包安装、目录权限、进程启停和实际运行信息 | node_daemon | 不在 Raft 内调用安装器或进程管理器 |
| 已提交成员、joint 配置和配置版本 | Raft | 配置服务中的目标 voters 不能覆盖真实 membership |
| 本机持久格式校验、转换和事务恢复 | Node Updater | daemon 只读当前格式，不在启动时升级 |

系统控制器是一项职责，首期不新增独立常驻服务：由已有管理流程承载，先保证同一集群只有一个部署操作执行者。controller 不承担底层 Raft 选主。etcd 作为 system-config 的目标后端，不成为 klog crate 的依赖。

## 2. 部署记录与目录所有权（规划）

部署记录必须在首次初始化前持久存在。下表约束逻辑字段和所有权，不是当前 TOML 字段，也不是已发布的 system-config schema。实施时需要在字段所属模块定义版本化格式、实际 key、权限、大小限制和 reader；不能用任意 JSON 缺省值补齐必需事实。

| 记录 | 必需内容与约束 |
| --- | --- |
| 集群描述 | schema 版本、不可复用的 cluster ID、bootstrap node ID、绑定的 Zone、目标实例集合；身份事实与显示名分开 |
| 节点分配 | 未使用的非零 node ID、稳定设备 DID、安装目标、数据目录归属、端点、包版本和资源限制；node ID 不回收 |
| 操作计划 | 唯一 operation ID、操作者、部署记录 revision、起始 membership 版本、完整目标 voters、retain/清理意图、执行步骤和已观察到的结果 |
| 观察信息 | 真实 membership 版本/各 voter groups、每节点运行版本、健康与应用位置、provider 状态；有观察时间，不替代权威事实 |

对部署记录使用 system-config 自身的原子条件更新能力；对成员使用 klog 的 `expected_membership`。二者没有跨服务事务：控制器每步检查部署意图仍有效，执行后回读 Raft，再条件记录结果。任何一边冲突或响应未知都暂停并重新核对，不盲目把版本号替换成最新值重放。

租约或“当前控制器”记录本身不能阻止已发出的旧请求。首期不实现无人值守抢占一个结果未明的操作；接管前隔离旧执行者、回读实际结果，再生成新计划。将来若需要自动多控制器接管，必须另补接收端验证的 fencing 契约，不能声称现有 membership CAS 已经解决所有部署并发问题。

系统适配默认目录计划为 `$BUCKYOS_ROOT/storage/klog/`，由该实例独占；现有独立 daemon 的 `data_dir` 行为不变。多实例由部署方分配符合跨平台文件名规则的独立目录键，不直接使用带冒号的 DID 作为目录名。路径、磁盘额度和属主由安装层指定；klog 不自行 chown，也不把本地绝对路径传播成业务数据引用。

私钥继续由系统 `security` 根及身份供应接口管理，不复制进 klog 数据目录。`identity.json` 仅保存逻辑绑定。目录锁、文件引用和引擎后台任务退出前不得把同一目录交给另一进程或迁移程序。

## 3. 启动状态与依赖

以下状态是控制器的设计状态，不新增当前 health API 的 wire enum。

```mermaid
stateDiagram-v2
    [*] --> WaitingDependencies
    WaitingDependencies --> CheckingLocalState: 取得有效身份与部署事实
    CheckingLocalState --> Recovering: 完整原目录
    CheckingLocalState --> BootstrapEligible: 全新目录且为唯一初始化节点
    CheckingLocalState --> AwaitingJoin: 全新非初始化节点
    CheckingLocalState --> Blocked: 身份或格式不匹配
    BootstrapEligible --> Recovering: 一次初始化结果已确认
    AwaitingJoin --> CatchingUp: 已提交 learner
    Recovering --> CatchingUp: 需要补日志或快照
    Recovering --> Serving: 恢复完成并通过就绪判定
    CatchingUp --> Serving: 满足对应业务就绪条件
    Serving --> Draining: 经批准的停止或升级
    Draining --> Stopped: 后台 IO 排空并释放目录
    Recovering --> Blocked: 存储损坏或未知格式
```

`Serving` 不等于 voter，也不表示所有读写都可执行；真实角色取自 membership，写入仍需 quorum 和资源准入。进程崩溃后的重启重新检查依赖与原目录；暂时断网不把目录变回全新状态。

启动顺序按本地基础能力和全局配置分开处理：系统本地身份与 Gateway 最小启动配置先可用，经 Gateway 获取 system-config 的部署事实，再装配 klog。现有 node_daemon 的 boot Gateway 已支持在 scheduler 正式路由前访问 system-config，不能反过来要求先有 klog 或 DCFS 才能生成这些基础配置。

唯一初始化遵守以下条件：

1. 部署方持久分配新 cluster ID 和唯一 bootstrap node ID；只有该节点有首次初始化意图。不能按“最先启动者”或等待超时重新选初始化者。
2. 数据目录身份与存储校验先于对外就绪。全新非 bootstrap 节点只能等待加入；缺失或损坏的原目录不能按空节点处理。
3. 初始化响应丢失时检查本地 Raft 状态和远端现状，不创建第二份集群。指定 bootstrap 永久丢失而初始化结果不明时，暂停，不能自动换人重建同 cluster ID。
4. 完整原目录重启只恢复已持久事实；被移除节点不自动 rejoin，未晋升 learner 不因启动配置而自行晋升。
5. 配置服务不可达时，已有节点仅按接口契约中的有效身份/信任规则恢复或继续运行。新部署与成员变更等待新鲜部署事实，不使用旧缓存创造新集群。

## 4. 健康、停止与资源释放

| 观察 | 系统动作 |
| --- | --- |
| 进程存活、Raft live，但无 quorum / 正在追赶 | 保留进程；停止不满足条件的业务路由，继续恢复，不形成重启风暴 |
| `write_ready=true` | 只代表本机当前写入准入条件，不单独证明 quorum；仍需 readiness/实际业务检查 |
| 低磁盘、信任临近过期或刷新失败 | 上报原因并限制相应操作；不删除未知数据，不重启来掩盖问题 |
| Raft Fatal / 引擎错误 | 保留现场，退出或隔离故障实例；supervisor 有界退避，持续失败进入阻塞状态 |
| 身份不匹配、未知格式、恢复事务未完成 | 禁止反复重新创建或自动清库，等待管理员或 Updater 处理 |

正常停止顺序：撤下新业务流量并进入 draining → 停止产生新管理/维护任务 → 在 quorum 允许时处理 Leader 迁移 → 结束 Raft 与监听任务 → 等待快照/文件后台任务及连接关闭 → 释放数据库和目录锁。Leader 迁移是可选优化，不以无限等待阻塞关机；首期是否支持该 API 由实际实现确认。

截止时间内不能完成排空时，报告未完成；若外部管理器强停，记录为崩溃恢复路径，不能宣称 graceful stop 成功。任何 `Future` 取消都不代表 blocking IO 已结束，目录转交和 Updater 执行必须以实际进程退出/独占验证为依据。

## 5. 成员变更与中断续接

| 操作 | 前置条件和步骤 | 完成证据 |
| --- | --- | --- |
| 扩容 | 新 ID/设备绑定和信任先准备 → 部署空 learner → 追平 → 携带最新计划版本晋升 | 稳定目标 membership 已提交且应用；新节点本地也已应用 |
| 缩容 | 计算移除后的 quorum 与放置约束 → 带版本变更 → 清理退出的 learner → 隔离/停止旧实例 | 旧 ID 不在实际 membership；旧进程不能因 scheduler 旧配置复活 |
| 替换 | 新 ID learner 追平 → joint consensus 替换 → 确认稳定配置 → 清理旧 learner → 撤销旧凭据 | 新旧组各自 quorum 满足；旧 ID 被移除且已停止/隔离 |
| joint 中断 | 恢复新旧组 quorum → 回读当前配置版本 → 确认最后一组 voters 与当前批准计划一致 → 显式 resume | 稳定配置实际应用；retain 意图明确，不猜测清理对象 |

保留现有 API 的串行成员锁和 Leader 屏障。learner 的目标应用位置由管理计划和服务端二次检查共同决定；计划生成时追平不保证执行时仍追平。旧 voter 所需的信任应保留到替换提交，不能提前撤销导致联合配置失去 quorum。紧急撤销另属安全处置，必须接受它可能中断可用性。

每一步写请求发送后断连，先回读。Leader 变化、控制器重启或计划过期后不能无条件续接；当前 `resume-membership` 固定目标为持久 joint 的最后一组，默认保留退出 voter 为 learner。清理目录另有授权，不与“移除 voter”绑定成自动删除动作。

首期沿用当前端点迁移的新 ID 替换流程，不增加原 ID 原地换地址。三 voter 稳定集群通常逐台维护，操作下一台前确认上一台恢复并追平；joint 时分别计算两组 quorum，不能只数总存活节点。共享物理宿主的三 VM 不能作为独立故障域证明。

## 6. 持久格式与兼容矩阵

当前版本见 [持久状态](durable-state.md)。发布契约分别管理 identity、持久 envelope、状态库、快照、目录布局和网络协议；BuckyOS 发布号只是选择哪组能力的构建标识。bincode 字段/enum 顺序、确定性命令语义和 RocksDB 原生快照可读性均属于评估范围，不能只比较一个 schema 数字。

| 变更 | 本机处理 | 集群处理 |
| --- | --- | --- |
| 格式、命令语义与 wire 全部不变 | reader 校验后保持数据不变 | 验证版本组合后才可逐台升级 |
| 仅本地结构改变，wire/命令及快照仍兼容 | 停服后 reader 转换，服务直接打开新格式 | 逐台升级仍需证明新旧节点能互相追赶和安装快照 |
| 新增 wire、命令语义或快照格式 | reader 转换不能代替网络兼容 | 未提供共同格式和启用门禁前，只支持明确的全体停机升级 |
| 旧二进制遇到新格式 | 明确拒绝，不改目录 | 不自动降级，也不把错误解释为缺数据后重建 |

首期不承诺异构版本滚动升级。要增加该能力，必须先提供每个参与节点的已验证读写能力集合、共同写入格式和复制的启用门禁；不能只根据 Leader 版本或当前在线多数派切换新格式。暂时离线成员的兼容性必须有处理策略，旧版本重新加入也须被阻止。持久能力字段和新命令属于后续格式变更，不由本次文档暗中引入。

## 7. Node Updater reader 契约（规划）

当前 Updater 面向本机停服迁移；它不负责保证其他 OOD 的 quorum，也不等于集群升级协调器。正式分发 klog 前必须完成以下接入。

| 环节 | 要求 |
| --- | --- |
| 登记 | `readers.toml` 增加可执行 reader、稳定 schema 串、owner、实际 areas、audit 源和必要依赖；避免与其他 reader 重复认领目录 |
| 源校验 | 服务已停、supervisor 不会重启、目录独占；读取格式与身份绑定，未知或更新版本明确拒绝；不能用会自动建库/清理的普通服务 open 路径代替只读校验 |
| prepare | 复用持久化逻辑在工作副本转换；不启动 Raft、系统 runtime 或在线登录；原目录保持不变，损坏不能以默认值补齐 |
| 完整性 | 校验 identity、vote/log/commit/purge、CURRENT_STATE/generation、状态机应用位置和 membership、业务索引、CAS/去重/retention、已发布快照之间的一致性 |
| apply | 交给现有停服事务提交所有数据和版本标记；跨库切换不是运行中可读事务，提交/恢复期间持续禁止启动 |
| 中断 | prepare 失败保持原数据；apply 中断由目标 Updater 恢复事务，直到可确认旧完整状态或新完整状态；不明状态保持停服 |
| 后续启动 | 提交完成后只启动目标格式支持的程序；若程序安装失败，继续同目标版本部署，不自动恢复旧数据后运行旧程序 |
| 版本夹具 | 首次发布建立正式格式样本；之后提供从上一正式版的转换测试、备份 `inspect` 的版本识别/转换分支及 `tests/released` 清单覆盖 |

整个迁移校验集合不能拆成“只升级业务库，保留其余随缘恢复”。尤其必须保留去重时钟、主体作用域、meta_revision 和 retention 水位；转换后不能复活旧日志或重用旧 CAS 版本。

空间预检覆盖原数据、工作副本、转换产物、事务恢复副本及必须保留的归档；按各文件系统实际可用空间计量，不能假设硬链接或 reflink 一定可用。预检通过后仍可能遭遇空间竞争或 EIO，失败时按 prepare/apply 边界恢复。大状态转换要求有界扫描和流式写出，不能为迁移构造全量内存快照。

本轮不修改 `readers.toml` 的实际 schema、owner 或 audit 基线：数据格式和代码没有变，klog 仍未分发。执行 reader、包映射和服务安装必须在正式启用前共同就绪。

## 8. 备份、恢复与卸载

当前 `backup/scope.rs` 的全量备份范围包含 `storage`。放进该目录并不自动获得安全的 Raft 恢复语义，正式接入必须同时约束 export、inspect、import、reset 和服务重启。路径文档中 RDB 分区的生命周期说明不能代替备份代码的实际范围判定。

| 场景 | 允许方式 | 自动化边界 |
| --- | --- | --- |
| 完整原目录搬迁且停机后未再运行 | 保持同一逻辑节点，确认旧实例被隔离、目录一致且格式可读 | 部署计划明确批准；不能同时运行两份身份 |
| 升级事务失败，节点尚未恢复服务 | 由 Updater 事务恢复整批数据 | 可以自动恢复，必须验证事务状态 |
| 历史备份恢复到仍有 quorum 的集群 | 优先新 ID 空 learner 从现役副本追赶 | 不直接以旧 node ID 启动旧 vote/log；不能用文件哈希正确证明入群安全 |
| 永久丢失 quorum | 保全并隔离旧副本，确认数据损失边界，再执行专门灾备流程 | 需要管理员决策；当前没有业务状态导入新集群工具 |
| 普通停用/卸载 | 停进程，保留持久数据；是否移除 membership 按独立计划处理 | 不由卸载直接删 voter 数据或重置身份 |
| 显式 wipe/reset | 展示并批准集群影响，先阻止旧实例再启动；新部署不得复用旧集群身份猜测初始化 | 不能把系统清空目录直接当作同集群新装 |

export 只能在停服、禁止重启且确认独占后复制冻结集合；Raft 快照单独不足以成为完整备份。identity 和两库及已发布快照一致保存，凭据沿用系统独立保护策略；锁文件和确定未发布的暂存不是恢复依据。已发布快照可能是日志 purge 后的必要恢复基线，不能当普通缓存全部丢弃。

首期备份导入应对含 klog 状态的历史恢复明确阻止自动启动，输出恢复限制。若平台尚不能表达隔离导入和重启阻断，则拒绝该类导入，不先复制再靠人工记得停服。完整系统备份的导入方式、目录认领和跨宿主转换必须通过专项验收后才能开放，不能因 reader 能读当前格式就放行。

## 9. 自动处理与人工介入

| 事件 | 默认处理 |
| --- | --- |
| 进程崩溃、短暂分区、Follower 落后 | 已有合法身份与完整目录时，外部 supervisor 重启，Raft 自动追赶 |
| 凭据轮换、配置刷新 | 经系统批准的材料按接口契约更新；失败保留可诊断状态，不改成员 |
| 低磁盘 | 自动背压；扩容、retention 策略变化或删除数据需已有策略授权 |
| 已批准扩缩容/替换中途失败 | 有 quorum 且计划仍有效时可逐步回读续接；结果或意图冲突则暂停 |
| 身份冲突、未知格式、持续存储损坏、旧备份重接或丢失 quorum | 保留现场并阻止危险动作；管理员选择替换/迁移/灾备方案 |

这不是要求普通业务用户参与 Raft 恢复。人工介入针对无法由现有事实唯一确定的身份、数据损失和运维意图；常规故障继续自动恢复。

## 10. 实施顺序和验收（待实现）

| 阶段 | 交付与通过条件 | 环境 |
| --- | --- | --- |
| A：接口抽取 | 已抽取静态身份/HTTP 的实例级 provider，新增实例隔离、信任更新和 deadline/取消回归；KC-01 已覆盖，KC-03/06 的本机范围及系统侧未覆盖项见接口文档第 7 节 | 本机，不占用 VM |
| B：身份和传输 | 接通系统身份与真实安全通道，完成接口文档 KC-02/04/05/07/08；覆盖所有客户端和探测路径 | 本机系统组件集成 |
| C：部署编排 | 包映射、目录权限、唯一初始化、learner 加入、停止和中断续接 | 本机小集群，之后跨 VM |
| D：发布与恢复 | 可执行 reader、空间预检、转换和故障恢复、备份导入限制、版本能力矩阵 | 本机离线夹具，之后跨 VM |

阶段 C/D 的具体验收如下，当前均未实现或未完成系统接入验收；已有 standalone 测试只覆盖部分基础行为。

| ID | 必须核对的结果 |
| --- | --- |
| KL-01 | 多节点同时首次启动、bootstrap 响应丢失、配置服务中断：只形成一个集群；不重新分配身份自举 |
| KL-02 | 扩容/缩容/替换中切主和控制器重启：两组 quorum 独立成立，旧部署版本及旧成员版本拒绝，原 retain 意图不丢失 |
| KL-03 | readiness 失败、低磁盘、Fatal、慢快照和强停：无重启风暴，停服后目录锁/FD/后台 IO 释放，未完成不报告成功 |
| KL-04 | 正式格式样本、未知/损坏格式、prepare/apply 各阶段中断、预检后 ENOSPC/EIO：原数据或目标数据完整，恢复未完成不得启动 |
| KL-05 | 转换前后完整业务历史、meta/CAS、去重作用域/时钟、retention 和快照追赶一致；大状态迁移内存/磁盘有界 |
| KL-06 | 当前及旧版备份 inspect/import、跨宿主、重复节点身份、恢复后启动：危险恢复拒绝或隔离，不能静默加入现役集群 |
| KL-07 | 声称支持的版本组合逐项执行双向复制/快照、节点离线重返和升级中断；没有证据的组合明确不支持 |

每项落地后登记可执行测试与场景映射，复用统一报告、失败现场保留和未执行判定；不能将设计 ID 算作测试通过。跨 VM 只在用户长跑结束后安排；物理故障域验收另行排期，不由单宿主 VM 演练替代。

实施阶段 C 同步检查 `src/Cargo.toml`、`src/bucky_project.yaml`、`src/rootfs/`、scheduler 与 node_daemon。阶段 D 同步检查 reader registry、备份 scope/inspect/import、安装/重置入口和正式版本夹具。新增依赖另行确认，不提前加入占位 dependency。

## 11. 源码与文档核对入口

- `src/kernel/klog_daemon/src/identity.rs`、`main.rs`、`admin.rs`：本地身份和管理操作。
- `src/kernel/klog/src/recovery.rs`、`health.rs`、`network/server.rs`：成员计划、健康和服务端条件检查。
- `src/kernel/node_daemon/src/boot.rs`、`kernel_mgr.rs`、`service_pkg.rs`：启动网关、包和进程生命周期。
- `src/kernel/scheduler/src/system_config_builder.rs`：服务配置生成。
- `src/kernel/node_updater/src/readers/mod.rs`、`transaction.rs`、`backup/scope.rs`、`backup/inspect.rs`、`src/kernel/node_updater/readers.toml`：本机迁移与备份恢复边界。
- [Node Updater 设计](../../product/buckyos_desktop_installer/Node%20Updater%20设计.md)、[路径约定](../path_usage.md)、[服务开发流程](../../harness/Service%20Dev%20Loop.md)。

生命周期设计尚未改变系统配置或发布内容；阶段 A 的独立库接口不等于系统接入，公开文档和操作 skill 仍保持“klog 未接入”的现状。后续实现改变用户可见入口时，再同步中文公开文档、`buckyos_admin` 及相关发布操作手册。
