# klog 测试覆盖与交叉验证审查

## 审查基线

2026-12-30，以 `feature/klog` 的 `d7aa87b57aa3caf571435178a630db92236b2fb6` 为实现基线。检查源码、场景清单、CI 配置和已有本地验收记录，并从既有 Cargo 构建产物执行 libtest `--list`。本次没有重跑全部测试、占用专用 VM 或启动长任务。下面的数量是用例盘点，不是新一轮通过数，也不是代码/分支覆盖率。

清单有 52 个场景：unit 6、cluster 19、bench 2、resource 3、storage 1、vm 19、planned 2。24 个 Rust target 可枚举 237 个测试项：klog 库 126、daemon 31、bench 5、本机集成 44、cross_vm 30、独立 storage_faults 1。OpenRaft 的一项套件会执行多个内部断言，因此不能用测试数量衡量完整性。Python 工具最近一轮为 68 项通过，证据在上一批验收记录中。

完整枚举见 [盘点 JSON](../../notepads/klog-test-inventory-2026-12-30.json)。两个未被场景 glob 选中的 cross_vm 项是重复引入 `stats.rs` 的直方图测试，同源逻辑已由 unit-benchmark 覆盖；这项缺口已由后续持续验证门禁补齐：清单显式记录同源排除理由及原始用例映射，见下文。

## 后续进展

第一批的实际 RocksDB 存储组合、独立状态参考模型、业务响应丢失、CAS/强读小历史及手写 wire 交叉验证已补充，见 [实现范围与重放入口](model-history.md)。模型同时暴露并推动修复了候选 generation 的 compaction/fsync 竞态。下面盘点表保留原审查基线；初始数量不是本轮新增后的数量。独立并发分页历史、保留多数派的旧 Leader 定向隔离仍待后续完成；CI 门禁接入进展见下文。

本轮追加真实 RocksDB 准备态快照与并发 append/CAS/GC/retention/membership 的组合、取消与安装串行、空间预算失败及 generation 引用生命周期，见 [构建边界与计时](snapshot-streaming.md)。这补充状态机级交叉证明；retention＋Follower 网络追赶/重启的后续进展见下一段，其他组合仍需单独验收。

本轮补充 [retention/GC 与快照恢复](retention-recovery.md)：三轮 TTL 独立模型、真实本机三进程持续写/消费/清理与 Follower 快照追赶/重启、原始 RocksDB 重开核验、资源保护线和手动清理型 soak。短测不计为真实 TTL 长跑；跨 VM 清理、长时间资源趋势与真实消费者水位仍待执行。

失败现场 `vm-3ae5d57256fd` 暴露了直接调用状态机 apply 测试的盲区：OpenRaft 的 GetSnapshot/Apply 串行队列仍可能被构建生命周期锁堵住。本轮补实际 Raft worker 的可控暂停回归、缓存读取与取消安装交叉、独立读位置及文件 IO 额度隔离。故障发生在造数阶段，未完成 50 万/小时级验收；详见 `notepads/klog-vm-soak-stall-2026-12-30.md`。

失败现场 `vm-ff09d0a0fa62` 的 50 万条追赶已越过去重 TTL，原夹具在全量扫描前中止。现将快照锚点与恢复后新请求幂等拆开，过期项明确未验证；2 万快速场景保持窗口内旧锚点门槛，较大规模仍须通过全历史/资源及新请求跨节点重试。补本机三节点和报告负例门禁、阶段留证，不将此改动计为新的跨 VM 通过证据，见 [诊断与覆盖边界](../../notepads/klog-vm-dedup-window-2026-12-30.md)。

## 已有覆盖及其边界

| 能力 | 当前证据入口 | 尚需补充的交叉证明 |
| --- | --- | --- |
| 日志存储与状态原子性 | `test/log_storage.rs`、`test/openraft_suite.rs`、`test/state_machine_safety.rs`，三类日志后端、提交/失败/取消/重启 | OpenRaft 的 RocksDB builder 仍配 MemoryStateStore；需要实际 RocksDbStateStore 组合。固定序列对照还需可重放的混合操作模型 |
| CAS、去重与分页 | 库及 daemon 的 `api_contracts`、`meta_revision`、`forwarding`、`query_budget` | 增加有调用区间的并发历史判定；覆盖业务已提交但响应丢失、切主重试、强读可见性。已有 REST/JSON-RPC 断言可以复用 |
| 快照原子恢复与资源 | 流式归档边界、取消 IO、aggregate budget、安装/purge 屏障、prepared/published/synced 子进程退出、真实 HTTP 快照追赶 | 增加预留成功后实际写入/解包/fsync 阶段错误，及恢复同时发生 retention、成员变更和切主；进程退出不等价于设备掉电 |
| 成员、身份与恢复运维 | 唯一 bootstrap、陈旧 membership 版本拒绝、learner 晋升/移除、新 ID 替换、管理响应丢失、全体重启 | 在 joint membership、快照携带成员状态、Leader 退出和陈旧管理计划之间设置确定的中断点 |
| GC、retention 与低盘 | 复制时钟、批次/维护预算、背压滞回、跨快照恢复、切主继续清理及查询 LOG_TRIMMED | 大状态验证当前要求 retained_through=0；现有 soak 不推进 retention，需独立的持续清理和资源稳定性场景 |
| 认证及控制面 | 正常签名验证/请求绑定、角色和 listener 边界、重放缓存分区、并发重复凭据、Fatal/readiness | 在查询压力、快照安装和节点变化同时发生时验证控制面；凭据更新/撤销及安全传输接入依赖后续实现 |
| 真实客体故障 | 三 VM 崩溃/正常重启/双向分区/netem；11 个隔离存储场景；2 万/10 万和连续恢复记录 | EIO 目前针对 Raft WAL；只读是停机后 remount 的启动拒绝。中途空间竞争、更多位置 EIO、突然硬停和独立物理域仍有缺口 |
| 大状态与性能 | 本地状态库 50 万基线；跨 VM 2 万/10 万多轮；50 万及参数化 soak 入口 | 完整跨 VM 50 万和小时级长跑待操作者执行；当前延迟是闭环/有速率上限的观测，不含未发出请求的排队时间 |

已有跨 VM 记录验证所有已确认日志及固定 meta/CAS 操作后的最终状态，对恢复数据正确性有价值。`large_state.rs::verify_large_nodes` 在写入排空后分页读本地副本，没有逐个核对负载运行期间的所有读取结果；因此还需单独验证操作的实时先后关系。

## 第一批：建立独立判定与小规模历史验证（主要用例已实现）

这批可在本机小集群完成，不占用操作者运行 50 万/长跑的三台 VM。

### 1. 补实际存储组合与参考模型

- `src/kernel/klog/src/test/common.rs::TestRocksDbContext` 的日志使用 RocksDB，状态仍用 MemoryStateStore。保留现有套件，再增加实际 RocksDB 日志＋RocksDbStateStore 的 OpenRaft 测试组合，覆盖恢复后的 vote/committed/purge/applied/membership 边界。
- 现有内存/磁盘状态对照共同经过 KLogStateStoreManager。补一个只按外部契约更新的简小参考模型，用同一操作序列比较独立模型、内存实现、RocksDB，以及受支持快照路径的恢复结果。不要让参考模型调用被测的 apply、游标或去重判定实现。
- 序列混合 append、同 ID 重试/内容冲突、CAS put/delete/ABA、Maintain、AdvanceRetention、分页查询、快照与重开。固定手写边界先覆盖，之后用已有 rand 生成有界种子序列并保存实际序列；失败时缩小为回归样例。
- ID 可以有空洞；去重期限端点、retention 后仍有效的去重返回、全局 meta revision、索引删除和已清理水位以现有契约为准。不能因为模型假设“连续 ID”或“物理磁盘立即回收”制造误报。

验收：每一步的结果及最终可观测状态一致；失败序列可在新的临时目录重放。已有库、脚本和 rand 足够启动第一版，不在本轮引入新的框架或依赖。

### 2. 保存独立请求事实并检查并发历史

`large_state.rs::request` 同时生成写入和 `Ledger::check_log` 的期望内容；这种复用减少重复代码，但可能共同漏掉字段。现有 Ledger 负例已经覆盖漏项、重复和错误版本，可继续扩展：

1. 记录实际发送的规范请求、principal、request ID、调用开始/结束、原始响应/明确错误/未知结果；客户端 intent 先落盘，断言从已保存请求事实读取。增加少量手写 wire fixture，分别经 REST、JSON-RPC 和现有 Rust 客户端读回，不完全依赖同一序列化/默认值路径。
2. 构造可确定到达提交点的业务响应丢失：append 提交后丢响应，分别在同 Leader、切主、Follower 转发和 TTL 边界重试。`LostResponseProxy` 当前只在管理 remove-learner 场景使用；业务写的未知结果需要对应证据。
3. 对 meta CAS、append 的可见性、strong_read 和 retention 查询建立有界小历史检查。已确认写必须出现，失败/未知/被明确拒绝的操作分别建模；超时操作可能已提交，不能全部当作未提交或成功。
4. 检查实时先后约束：写返回后发起的强读必须满足相应可见性；旧 Leader 隔离后不能成功返回与已完成操作矛盾的强读。最终一致读按其较弱契约检查，不要求它具备强读语义。
5. 保留全局 revision、retention 和跨键关系，不能只按 key 分片检查就宣称整个系统线性一致。先用小规模、有限搜索预算；检查器超时/证据不足为“不确定”，不能转为通过。

验收：正常历史通过；人工构造的“ACK 后数据丢失、错误强读、重复新 ID、两个同 revision CAS 同时成功、旧值复活”历史必须被拒绝；未知结果的合法历史也要有正例。固定 seed 只复现请求和故障计划，另存实际调度/水位，不能声称复现了所有 OS 调度。

## 第二批：补有依据的交叉场景（部分实现）

先一项主要故障加一项后台活动，不做无边界的全排列。每例都要求确实命中目标阶段；未观察到安装、joint membership、错误 errno 或清理行为时，不能算覆盖成功。

| 顺序 | 组合 | 关键判定 | 优先层级 |
| --- | --- | --- | --- |
| 1 | retention＋去重 GC＋Follower 快照追赶/重启 | 未授权数据不删；已删日志不复活；TTL 内重复返回原 ID；水位/索引/applied 同步；待清理积压最终收敛 | 本机模型/三进程，再跨 VM |
| 2 | 安装快照＋Leader 更换＋业务写/强读 | ACK 不丢，旧/新 generation 原子切换；重复发送可复用，purge 不越过持久状态；查询结果符合历史 | 本机定点中断，再 VM |
| 3 | learner 晋升/替换＋joint membership 中断＋陈旧管理计划 | 新旧 quorum 条件正确；迟到操作被拒；旧节点不自动回归；重启后唯一成员状态 | 本机 4–5 进程即可验证逻辑，不宣称独立故障域 |
| 4 | 稀疏/大响应查询压力＋快照安装＋认证缓存压力 | 控制面有界响应；Raft/管理缓存隔离；拒绝/取消后 reader slot、锁、预留释放；恢复后仍可写 | 本机可控阻塞，再有界负载 |
| 5 | 已获临时预留＋写入/解包中途空间竞争或 EIO | 真实目标阶段错误，旧快照/状态可恢复；未半提交、不提前 purge；不泄漏候选代或预算 | 本机确定性 failpoint；专用镜像验证 errno |
| 6 | 相同状态/流量，不同快照策略及日志保留窗口 | 区分必要的重新追赶与重复重建；固定目标水位、完成写入数和快照次数；完整历史不变 | 小规模多轮，再 10 万/50 万 |

介质故障继续限定在已有私有镜像内。WAL 之外的 state、archive、receive、generation 需要分别指定位置，不能把一次 WAL EIO 计成所有位置覆盖。实时只读故障与停机 remount 拒绝也必须分别命名。

## 第三批：规模、清理稳定性与真实故障域（规划）

操作者先按 [长跑手册](scale-soak.md) 完成当前 50 万档及持续写入验收。分析资源峰值、实际采样间隔、预留/物理占用、追赶水位、成功/失败延迟、所有未知结果和清理证据后，再决定扩大规模或优化；只读准入不计为负载通过。

长跑分成两种入口：

- 增长场景沿用当前 soak，观察日志不断增长时的代价，不能要求磁盘曲线完全持平。
- 本机清理入口已提供，见 [清理与恢复手册](retention-recovery.md)，真实 TTL 长跑由操作者执行；跨 VM 清理入口待补。清理场景以模拟消费者的明确确认水位推进 retention；维护积压收敛、重复 TTL 周期后去重规模有界，扣除正常活跃数据/WAL/快照后评估长期增长趋势。逻辑删除不等于立即释放磁盘，不能凭一次空间未下降就判泄漏。首个真实业务消费者接入后再验证端到端安全水位。

补不同 payload/过滤稀疏度/热点 meta/读写比和受控突发。若建立吞吐与延迟 SLO，需要有界发起队列、offered/admitted/completed/rejected/timed-out 计数及端到端排队时间；当前跳过错过 tick 的速率上限不等价于固定到达率。资源和延迟阈值按实际基线建立，不从少量 P99 推导生产承诺。

故障域按手册推进单专用 VM 硬停、两 VM 不可用，再到三个独立物理宿主。正常 VM reboot、进程 SIGKILL、同宿主 QEMU 硬停和存储设备断电应保留不同标签。当前三个 VM 共享 PVE/存储，不能证明物理单点容错。

## 持续验证与覆盖清单

当前 `.github/workflows/dev-tests.yml` 已接入 klog `--suite ci`：执行非手动 unit/cluster、Python 判定回归、全量场景清单审核及 doctest，使用统一报告并始终归档白名单摘要。workspace Cargo 门禁排除这两个包，避免重复执行。手动 VM、磁盘故障、规模基线与长跑仍不在 PR 门禁中；详见 [验证入口](validation.md)。

| 频率 | 选择范围 | 结果要求 |
| --- | --- | --- |
| 每次相关 PR | 既有 Cargo 门禁＋klog Python 回归＋清单核对＋小规模模型/历史反例 | 零失败；要求执行的项不得 ignored/not_run；记录源码、工具链/锁文件及关键配置 |
| 定时回归（本机入口及工作流已实现，云端待验证） | 多 seed 模型/有界历史，每批一次清理与成员交叉；2 万/10 万仍单独安排 | 每轮独立结果，所有失败和重跑保留；不能用重跑成功覆盖原失败 |
| 人工晋级（独立执行） | 50 万、小时/天级、真实磁盘与 VM 故障 | 资源准入、独占 lab、注入命中证明、恢复全历史和退出清理 |
| 系统启用前（规划） | 安全传输/身份供应/撤销、supervisor、消费者、灾备、物理域 | 对应功能实现后再验收；planned 不转成 mock 通过 |

清单从真实构建产物枚举每个 Rust 用例及 ignored 集合，要求每例有映射或精确排除理由；两个同源直方图副本关联原始用例。新增未覆盖用例、过期 glob/排除、未显式启用的 ignored 用例都会失败。Python 记录发现清单并交叉核对执行数量；回归验证空筛选、未执行、构建失败后仍运行 Python、报告失败优先级和敏感现场不进入 CI 归档。

统一报告已补工具链、Cargo.lock、工作流与运行选择/超时配置；二进制身份的全链路关联仍可继续完善。历史比较只使用条件可比的轮次。关键分支覆盖、错误注入命中率和检查器负例比总用例数更有帮助；需要引入额外覆盖率/模糊测试工具时另行确认，不把尚未安装的工具计为已有能力。持续归档只发布脱敏测量与摘要，原始配置和测试私钥保留在私有现场。

## 建议执行顺序

先补实际 RocksDB 组合与独立参考模型，同时补清单/Python 门禁；再做业务响应丢失、强读及 CAS 的小规模历史判定。之后优先 retention/GC 与快照恢复组合，再扩成员变更、控制面压力和中途存储错误。操作者的 50 万/长跑可独立进行，返回结果后再安排跨 VM 组合规模和资源门槛。系统集成、安全传输与灾备属于需先交付功能的后续层级。

原审查提交仅含文档和盘点；本轮新增测试的支持边界见上方后续进展。后续补充了本机 retention/GC 交叉及 [成员变更/控制面压力](membership-pressure.md) 场景；未列明的交叉演练及系统级验收不计为已通过；本地门禁通过也不能替代尚未执行的 GitHub runner 验证。

## 成员变化与控制面压力进展

新增五进程、三 voter 扩展至五 voter 的联合配置中断场景。以 membership 版本和应用位置确认故障阶段；用独立集合判定分别拒绝旧组或新组单侧多数。重启、切主、实际快照追赶与查询/认证压力在同一场景交叉，核对当前版本续接、陈旧计划拒绝及资源回收，范围和执行入口见 [成员交叉验证](membership-pressure.md)。

本机新增五到三缩容、三到三替换，分别保留/移除发起时 Leader 的四种中断组合，以及同一数据目录循环这些组合的参数化成员长跑入口；逐轮校验双侧 quorum、快照恢复、陈旧计划拒绝、移出 voter 重启仍为 learner，退出后重开五份 RocksDB 核对全部确认历史。见 [成员组合与长跑](membership-pressure.md)。短回归和手动长跑分别判定，小时级时长不能由短测替代。

本轮四组合短回归和 300 秒成员长跑已在本机通过；后者完成 5 轮、208 条确认记录，五副本重开核验成员状态和历史。新增回归还暴露并修复活动 RocksDB 文件清理导致快照预估误报 ENOENT 的启动竞态。证据及未执行范围见 [本机验收记录](../../notepads/klog-local-membership-interruptions-2026-12-30.md)。

仍需补管理操作排队与取消压力、更多规模/身份替换组合，以及更多真实设备位置的存储错误交叉。本机测试不等价于跨机独立故障域、生产负载基线或长期内存稳定性验收。

## 第五项进展：存储中途故障（本机已验证，VM 后排）

新增 48 组预留成功后的确定性 ENOSPC/EIO：归档写入和同步、接收、暂存、解包、候选 generation 文件同步、CURRENT_STATE 指针同步及发布后的目录同步。Checkpoint/BackupEngine 的发布前失败保留旧状态与快照；发布后同步失败返回错误并阻止 purge，子进程退出后重开得到完整状态。另在私有 128 MiB ext4/dm 镜像中，对状态库 SST 直接读取观察到真实 EIO，快照构建实际在 checkpoint MANIFEST fdatasync 失败，健康 Raft 日志保留并完成修复重开、幂等/CAS 验证。入口与边界见 [存储演练](fault-drills.md)。

本机真实 EIO 不计为跨 VM quorum、daemon Fatal 或设备掉电验证。后续已补 archive、publish、receive、stage、extract、generation 六个位置各一组真实 EIO 与外部进程争抢预留空间，12 组均在隔离 128 MiB 镜像通过。当前实际路径为 Checkpoint；BackupEngine 原生恢复写入、发布后目录同步、间歇错误、专用 VM 硬停及三个物理宿主仍待安排。见 [多 seed 与设备位置验收](../../notepads/klog-seeds-device-2026-12-30.md)。三台 VM 继续留给操作者长跑，不能从本机进程中断推导跨物理域结论。

## 大状态准入补充：文件描述符

50 万档报告 `vm-324d8f13f6ec` 在造数阶段暴露 FD 资源盲区：BackupEngine 再打开 checkpoint 时，两台健康节点均因 `Too many open files` Fatal 退出。已有内存/磁盘准入不能证明 FD 足够。现以 800 SST、1024 FD 限制做本机确定性复现，限制 Raft/状态/只读库的 SST 文件缓存，验证两种策略各三轮恢复和全部句柄释放，并补采样和根因摘要。完整 VM 追赶/小时长跑仍待新版二进制和探针部署后执行；见 [诊断记录](../../notepads/klog-vm-fd-exhaustion-2026-12-30.md)。

## 对应实现

- `src/kernel/klog_daemon/validation.toml`、`tools/run_validation.py`、`tools/run_vm_drills.py`
- `src/kernel/klog/src/test/{common,openraft_suite,log_storage,api_contracts,capacity,state_machine_safety}.rs`
- `src/kernel/klog/src/state_store/rocksdb/generation.rs`
- `src/kernel/klog_daemon/tests/{api_contracts,control_plane,recovery,runtime_health,capacity,query_budget}.rs`
- `src/kernel/klog_daemon/tests/cross_vm/{large_state,snapshot_cycles,soak,storage,network}.rs`
- `.github/workflows/dev-tests.yml`

## 多 seed 与真实设备位置补充

新增本机批量 seed 入口与定时工作流，要求模型和并发历史回执证明实际使用 seed，固定交叉场景每批运行一次；见 [多 seed 回归](seed-regression.md)。扩展真实设备 EIO 与预留后空间竞争到 archive、publish、receive、stage、extract、generation 六个位置，要求观察真实错误并核对修复后历史，见 [存储演练](fault-drills.md)。这些设备场景只在私有有界镜像上手动执行；不能从清单映射推导已完成物理域或跨 VM 验收。
