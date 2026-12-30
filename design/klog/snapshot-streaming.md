# klog 流式快照与恢复资源

## 格式和数据范围

klog 尚未随正式系统分发。本次保留 Raft 网络/日志 envelope 4、状态 schema 4 和 identity 1；外层快照改用独立 magic `KLOGSNP5`，Checkpoint/BackupEngine 归档使用 `KLOG_RDB_CP5` / `KLOG_RDB_BK5`。状态根目录新增布局 1 的 `CURRENT_STATE`，内容为 `KLOG_STATE_LAYOUT_1\n<gen-UUID>`。这是未发布格式的直接变更，旧实验目录和快照显式拒绝，不自动清空或迁移；正式接入仍需要 Node Updater reader，边界已同步到 readers.toml。

外层文件按顺序保存 8 字节 magic、4 字节大端 JSON 元数据长度、元数据、8 字节大端状态 payload 长度及 payload。元数据最多 1 MiB；整体文件必须恰好匹配声明长度。payload 使用文件范围引用，加载、发送和安装不再读取整个文件到 Vec。

原生归档依次保存 magic、4 字节大端文件数，每个文件是 4 字节路径长度、UTF-8 相对路径、8 字节文件长度、内容、32 字节 SHA-256 校验和。最多 4096 个文件，路径最多 1024 字节、16 层，拒绝绝对路径、空组件、父路径、反斜线、冒号、符号链接、重复文件、长度溢出、截断、尾部数据和校验和错误。文件列表排序；复制和摘要使用 64 KiB 缓冲。校验和用于发现损坏，节点身份和权限仍由既有认证负责。

Memory/Enumerate 是小状态测试后端；枚举先扫描原始大小，超过 16 MiB 拒绝，安装解码也有 16 MiB 限额。生产 daemon 继续使用 BackupEngine。原生恢复逐条校验日志/索引、meta 键、去重/过期索引、next_log_id 和内部 Raft 元数据，不再把整个状态放进一个 WriteBatch。单条恢复记录最多 16 MiB；底层 RocksDB 缓存、memtable 和原生恢复内存仍由引擎管理，不能将流缓冲大小解释为进程 RSS 上限。

Raft 日志库、状态 generation（含候选恢复库）及 BackupEngine 的 checkpoint 只读库统一设置 `max_open_files=128`，使 SST 文件缓存不再随 SST 总数无限保留打开句柄。该选项不是整个进程的 FD 硬配额：WAL、MANIFEST、网络连接及被迭代器固定的文件另占句柄；并存数据库和查询仍需观察进程 `RLIMIT_NOFILE` 与实际 FD 数。减少常驻文件可能增加重开文件的 IO，完整大状态性能需在 VM 重跑。本机回归在 1024 个描述符上限下保留 800 个 SST，覆盖两种策略各三轮构建/安装、完整记录重开及句柄释放，不放宽快照一致性或安装原子性。

## 网络分块边界

Raft InstallSnapshot 仍使用 envelope 4 的 bincode 二进制编码，默认原始分块保持 3 MiB。路由的 RequestBodyLimit、认证缓冲上限和 Axum Bytes 提取器显式使用同一 8 MiB HTTP body 限制。总快照由多个分块传输，与单份快照/共享临时预算分别约束。

此前路由只配置了前两层，Bytes 提取器仍使用隐含的 2 MiB 默认值，导致真实大快照在 3 MiB 分块处返回 HTTP 413。修复只统一提取上限，不改变协议、默认分块或持久格式，也不放宽既有 8 MiB 接收预算。真实 daemon HTTP 回归覆盖 3 MiB 分块、恰好 8 MiB 编码后的 body 进入 Raft，以及声明 Content-Length 为 8 MiB + 1 字节时在读取 body 前拒绝；使用旧 vote 验证传输层而不安装伪造状态。

## 构建的一致性边界与写入隔离

生产 Checkpoint/BackupEngine 采用两阶段构建。manager 先取得单个构建额度，再取得 mutation 锁；在同一 blocking 任务内读取 Raft 元数据，并通过 RocksDB checkpoint 固定所有列族的状态。checkpoint 在状态库同一文件系统创建，SST 使用原生硬链接，刷盘和控制文件捕获仍在锁内。捕获成功后立即释放 mutation，后续原生备份、归档复制/SHA-256、归档 fsync 和外层发布不再占用业务写锁。

BackupEngine 从已固定的 checkpoint 以只读 DB 打开后构建备份，不重新读取活动库；Checkpoint 模式直接归档固定目录。外层 last_log_id 和 membership 使用捕获时的元数据，归档同时包含该时刻的 meta revision、去重/过期索引、retention 目标与进度、next_log_id。捕获后的 apply、CAS、GC、retention 或 membership 变更只进入活动库和 Raft 尾部，不混入旧快照。

backend 的 `prepare_snapshot` 返回拥有独立资源的单次物化操作：返回之后不得读取会被后续 mutation 改变的业务状态。Memory/Enumerate 继续在锁内生成受 16 MiB 上限约束的小状态 payload，再返回已完成内容；它们不是大状态非阻塞构建后端。底层直接调用仍由调用者保证捕获期间没有并发业务修改；daemon 使用 manager。

构建额度一直覆盖捕获和物化，等待额度或 mutation 时取消不会派发任务。已派发后取消只结束等待，后台任务继续持有额度、checkpoint、源 generation 引用及 STATE_LOCK；下一次构建和关机 IO 排空必须等待它结束，业务 apply 可以继续。失败或丢弃准备态时清理工作区并释放预留，清理失败仍按现有规则保守保留额度。generation 切换后被构建引用的旧代继续计入退役预算，最后引用离开后才删除。

状态机的 snapshot_operation 生命周期锁仍覆盖构建到发布/清理，并与安装串行。installation 锁、候选库关闭后 fsync、CURRENT_STATE 原子切换及安装/purge 持久化屏障不变；取消构建等待方不能让旧构建在新安装之后覆盖其归档。

这缩短了锁的范围，不提供持锁时间的硬上限。原生 checkpoint 的 memtable flush、控制文件复制和文件系统操作仍可能受慢盘影响；后台备份/归档仍与业务共享 CPU 和磁盘，后续规模验证需要区分锁阻塞与资源竞争。

### 构建分阶段日志

现有日志增加以下事件，不新增 RPC/持久字段或依赖：

| 事件 | 测量范围 |
| --- | --- |
| `Snapshot build checkpoint` | 预检/预留与原生 checkpoint 创建，包含 mode、临时路径、elapsed_ms 和 success |
| `Snapshot build capture` | slot_wait_ms、mutation_wait_ms、dispatch_ms、mutation_hold_ms；持锁时间包含 blocking 池派发等待和捕获，success=false 表示未得到完整准备态 |
| `Snapshot build backup` | 只读 checkpoint 打开及 BackupEngine 备份，包含 elapsed_ms 和 success；Checkpoint/Enumerate 模式没有这一步 |
| `Snapshot build archive` / `sync` | 内层归档复制/摘要、文件同步的独立耗时；sync 另记 bytes |
| `Snapshot build materialize` | 锁外物化总耗时及 manager 调用 total_ms，附 captured last_log_id 和 success |
| `Snapshot build publish` / `cleanup` | 外层保存/发布与旧归档清理分别计时；publish 记录 success，清理错误仍另记错误日志 |

`total_ms` 截止 manager 生成内层 payload，不包含外层 publish/cleanup；不能将它或完整构建时间当作 mutation 持锁时间。早期失败可能没有后续阶段事件；应结合 capture/materialize/publish 的 success、错误日志和测试退出码判定。

## 原子发布

活动数据库位于 `state_store.rocks/generations/gen-<UUID>/`。`STATE_LOCK` 对整个根目录加排他锁；每个归档文件/reader 也保持该锁，避免源 store 释放后重新打开清掉仍被使用的归档。初次建库先同步新库与 generations 目录再发布指针。缺失指针但存在 generation、缺失活动库、未知布局或旧的根目录 RocksDB 均拒绝打开，不猜测最新目录、不重新建空库。

安装先流式解包到 `.snapshot-work/stage-<UUID>`。Checkpoint 解包目录在尚未打开时移动到候选 generation；BackupEngine 恢复到独立 generation。校验完整候选库，刷新 WAL/各列族后关闭候选句柄，等待 RocksDB 后台任务结束；再计量并同步稳定的文件和父目录，避免 compaction 删除正在 fsync 的 SST。重开候选库成功后才进入指针发布；此前失败只删除候选，活动库不变。

发布时取得 generation 写锁，等待现有读者离开；同步临时指针文件后原子替换 `CURRENT_STATE`，切换内存 DB 句柄，再同步根目录。原生 DB 打开后不改名，后台 compaction 的路径保持稳定。旧库在指针目录同步成功且句柄关闭后删除。若 rename 已成功但目录同步失败，当前进程使用完整新库，并保留旧库及其预算到重启，返回存储错误；不能将这类错误解释为旧状态未提交。

业务 apply 仍使用一个 WriteBatch；mutation、installation 和快照生命周期锁延续原有规则。快照等待方取消不会提前释放后台任务的锁。状态提交后才发布外层文件；外层发布失败，重启/get_current_snapshot 从已应用状态重建。相同 ID、相同内容的外层快照允许重复发布，已有发送句柄继续有效；不同内容的同 ID 不覆盖。

生产 RocksDB 日志存储与状态机绑定持久化屏障。当前 OpenRaft 0.9.26 将安装提交给后台状态机后会立即请求 purge；日志存储必须等待目标位置已有可恢复的持久状态，再原子删除日志和推进 `last_purged`。常规 apply 完成后推进屏障；安装必须在 generation 提交、外层快照发布和清理完成后才推进。安装/应用失败会唤醒等待者并拒绝 purge，Fatal 后不能在同一实例清除失败状态；调用方取消不会提前放行仍在执行的安装。

屏障仅在内存协调，不新增落盘字段或改变网络格式。重启以已验证状态库的 applied 位置初始化，允许 OpenRaft 修复“状态已提交而日志尚未 purge”的中断窗口，再按需重建外层快照。相反，旧实验数据若已经出现 purge 超过可恢复状态的情况，不降低水位、不默认清空或重新 bootstrap；保留现场并按恢复计划处理。低层单独构造的 `RocksDbLogStorage` 用于日志引擎测试；接入 Raft 时必须像 daemon 一样通过 `with_state_machine` 绑定屏障。

启动时持有根锁并成功打开/验证活动库后，删除合法 UUID 的非活动 generation 和识别到的快照暂存项；未知文件保留，链接不递归跟随。进程中断回归覆盖候选已关闭、候选已同步并重开、指针已 rename、根目录已同步四个边界。它验证真实子进程退出后的文件状态，不等价于硬件断电、损坏文件系统或控制器写缓存演练。

## 已发布快照复用与重启恢复

`get_current_snapshot` 返回不超过当前 applied 的最新归档，不要求归档水位等于每次查询时的最新 applied。离线 Follower 的发送重试因此复用已发布文件；增量尾部由 Raft 日志补齐，新归档继续由既有 snapshot policy 或显式 build 产生。构建与安装仍经生命周期锁串行化；已发布快照通过共享的元数据/文件引用缓存读取，不再等待新构建的物化、发布或 SnapshotManager 文件 IO 额度。每次读取独立打开文件，拥有自己的读位置；缓存和发送句柄都保持文件及预算，旧文件直到最后一个引用释放才删除。缓存只保留一份已发布归档的引用，不加载归档正文。

状态机创建时记录已验证持久状态的 applied，作为本次进程的恢复下界。归档必须覆盖这个下界才可复用；没有归档或归档落后于下界时按需构建。该下界不随运行中的 apply 增长，首次补齐后不会因新写入反复重建。重启时若状态安装已提交但外层文件未发布，启动下界会要求补齐归档；既有安装/purge 屏障、失败与取消语义保持不变。这里只增加内存字段，不修改持久格式、协议或配置。

缓存只在外层文件持久发布成功后更新；安装期间读取先取得 installation 读锁，等待数据库与文件发布完成。已取消的安装仍由后台任务持有独占锁，不允许读取旧缓存绕过安装。缓存未命中或不满足恢复下界时仍走串行检查/重建，首次或恢复补齐不保证立即返回。打开文件的 blocking 任务自己持有文件引用，等待方取消不会提前释放路径及空间预算。

OpenRaft 0.9.26 的 GetSnapshot 与 Apply 共用同一个状态机 worker。若 GetSnapshot 等待完整构建，虽然 mutation 锁已经释放，后续业务 apply 仍会被堵住。已发布缓存读取绕过构建生命周期锁，消除这一间接阻塞；实际文件打开、短捕获以及安装仍可能等待底层 IO，不承诺硬实时上限。

日志分别记录 `Reusing current snapshot`、`Rebuilding current snapshot from applied state` 与正常构建完成事件。缓存读取保留原有复用事件名，并追加 `source=published` 和 `elapsed_ms`，计入 installation、applied 检查和独立打开的总等待时间。没有重启的跨 VM 大状态场景逐节点检查按需重建不超过一次，并要求原 Leader 确实发生复用；策略驱动的正常构建另计，不能把它们统称为重复重建。回归覆盖连续写入后的复用、并发获取、旧快照安装后补放尾部、显式构建刷新及重启时补齐下界。

## 活动目录大小预估与后台文件清理

捕获 checkpoint 前扫描活动 RocksDB 目录做空间预估时，后台 flush/compaction 可能在枚举后删除旧文件；预估仅对该文件元数据读取的 `NotFound` 跳过，权限、IO、路径类型及目录遍历错误继续失败。先记录文件条目再删除其中一个的确定性回归覆盖该窗口，另对元数据读取注入非 `NotFound` 错误。该处理不用于冻结 checkpoint、归档或恢复文件；捕获后的实际大小仍须落在既有预留内，最终归档和共享预算也继续检查，不将缺失的快照正文视为可恢复。

此竞态曾在本机连续缩容中断的节点重启时触发，导致启动补建快照失败；修复与 [成员组合回归](membership-pressure.md) 一同验证。不改变落盘或网络格式。

## 节点级空间预算

```toml
[storage.snapshots]
max_snapshot_bytes = 2147483648
max_temporary_bytes = 8589934592
```

默认单份快照上限 2 GiB、共享预算 8 GiB。单份配置范围为 16 MiB–1 TiB，共享预算必须至少覆盖单份上限且不超过 8 TiB；文件配置只写其中一个字段时其余取默认值。纯环境配置入口是 `KLOG_SNAPSHOT_MAX_BYTES`、`KLOG_SNAPSHOT_TEMPORARY_BYTES`，沿用文件/环境配置选择规则。修改需重启，应按集群最大状态和并行复制余量配置各副本。

同一 daemon 的状态库与 SnapshotManager 共享一个额度池，统计以下内容：

- 接收中的文件：开始接收前预留单份上限，每次写入按当前位置检查边界；seek 后也不能绕过上限。
- 构建工作区、流式归档、安装暂存文件和候选库。捕获 checkpoint 按当前文件/memtable 估算加 16 MiB 预留，捕获后缩减至实际逻辑字节。BackupEngine 另按固定 checkpoint 字节加 16 MiB 预留备份目录，两者短暂并存且分别计入；备份完成后释放 checkpoint，再预留归档。归档按文件总长度加最大路径/摘要开销预留，均受单份上限约束；恢复候选预留 `min(2 × payload 字节 + 64 MiB, 单份上限)`，解包另计一份 payload。
- 已发布快照文件也计入，启动时重新统计；清理旧文件时，发送句柄仍在使用的文件保持路径和额度，最后一个句柄关闭后删除。
- 切换后暂未删除的旧 generation：使用现有目录字节数预留，删除完成才释放。活动状态库本身、Raft 日志、普通 WAL/compaction 不属于此快照临时预算。

预留在复制或原生操作前取得，完成后可缩减到实际大小；共享额度不足则拒绝继续，不自动提高上限或删除业务数据。文件守卫随读取/发送/后台任务存活。取消 Tokio 文件 IO 后，守卫等底层阻塞操作完成并关闭文件才释放；清理失败会记录路径并保守保留额度直到进程重启。管理员可从 `/klog/admin/capacity` 的 `snapshots` 查看 limits、reserved_bytes、peak_reserved_bytes；安装占用 mutation 锁时状态库采样返回 `state.status=busy`，空间预留仍可读取，不等待安装结束；峰值是本进程预留量，不是物理盘实际峰值，重启归零。

这个预算限制 klog 管理的预留总量，不是文件系统硬配额。原生 BackupEngine/restore/flush 的内部文件增长无法逐字节拦截：调用前检查余量并预留，调用后核对目录大小；原生阶段仍可能暂时超出估算并失败。目录逻辑大小可能重复计算硬链接，其他进程、RocksDB 后台写入和共享磁盘不受该计数器约束。需要严格物理上限时还需独立卷/文件系统配额和真实 ENOSPC 演练。

存储或额度错误经既有 OpenRaft 路径可能触发 Fatal；不承诺它等同于业务写入的可重试低磁盘背压。持续不足需管理员扩容或调整预算；不自动 bootstrap、清空或绕过验证。

## 验证与资源比较

统一验证入口见 [验证目录](validation.md)。本机回归还覆盖暂停锁外物化期间 append/CAS/GC/retention/membership 持续推进、快照旧边界恢复与尾部重放、取消后构建额度和关机排空、安装发布串行、物化预算失败不损坏已发布归档，以及准备态 pin 住退役 generation/根锁直到执行或丢弃。三进程追赶回归检查分阶段日志实际产生。另有真实单 voter OpenRaft＋RocksDB 回归：暂停锁外物化后，经 Raft 的 GetSnapshot 队列读取旧归档并提交后续 CAS，核对旧/新快照边界、独立读位置和退役文件释放；取消安装期间已有缓存不能提前返回，文件 IO 额度被占用时已 pin 的归档仍可独立打开。

本批覆盖归档损坏和超长声明、旧格式、共享额度耗尽、接收边界、取消后的阻塞写、发送句柄、重复发布、缺失指针/活动库、索引/元数据错误、根目录锁生命周期及进程中断。真实三节点回归在 16 MiB 单份/64 MiB 总预算下，让停机 Follower 越过 Leader purge 后经快照追赶，同时检查未发布 generation 清理、幂等结果和容量报告。

大状态沿用前一轮的 2 万/10 万/50 万条、1 KiB 内容、1000 meta、seed=1、debug、同步写和 BackupEngine。报告增加 source/target 峰值预留及完成后的剩余额度，剩余非零不能通过；同时采样未发布 generation 的逻辑字节。原有 `.snapshot-work` 字段含义不变，新字段另计候选库，避免把目录位置变化误当成空间改善。结果与比较记录见 notepads/klog-snapshot-resource-comparison-2026-12-28.md。

基线仍是单进程状态库，不含外层 SnapshotManager、Raft 网络/日志及业务去重播种；真实 daemon 路径另由回归覆盖。100 ms 采样峰值是下界，VmHWM 为进程生命周期峰值；单次本机耗时不是生产 SLO。Windows/macOS、真实磁盘耗尽、硬断电、多 OOD 与长时间压力演练仍未覆盖。

对应实现：src/kernel/klog/src/snapshot_io.rs、state_store/rocksdb.rs、state_store/rocksdb/generation.rs、state_machine/snapshot.rs、state_machine/machine.rs；src/kernel/klog_daemon/src/config.rs、main.rs、bin/klog_bench/resource.rs、tests/snapshot_io.rs。
