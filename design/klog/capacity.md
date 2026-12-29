# klog 容量治理与持久格式

## 1. 概述

在既有 CAS、幂等与分页契约上增加确定性去重 GC、显式安全水位 retention 和本地低磁盘背压。继续使用 Raft 原子应用，不将业务日志保留期等同于 Raft log purge。默认不自动删除业务日志，不以客户端 timestamp 或各副本的墙钟决定删除。

## 2. 数据分类

持久状态包括业务日志与 level/source 索引、去重记录与过期索引、复制逻辑时钟、安全清理目标、已清理水位、最后成功写入的日志 ID 及累计清理计数。它们随快照迁移。磁盘采样值、采样时刻、背压状态和后台任务均为可重建的本地运行状态，不写入 Raft。

## 3. 存储策略

保留现有 RocksDB、内存测试后端及文件快照。作为上层 RDB 之下的复制基础设施，直接存储引擎访问的例外理由沿用 durable-state.md；不新增 RDB、NamedStore 或对象桶依赖。RocksDB 删除产生 tombstone，实际磁盘回收依赖后台 compaction；逻辑删除不承诺立即释放等量空间。

## 4. Schema 与协议

KLogStateMachineMeta 增加 maintenance：last_log_id、retention_target、retained_through、dedup_removed、logs_removed，初值均为 0。成功 append 在状态机应用时取 max(预分配 ID, last_log_id + 1)，原子更新 last_log_id；并发预分配后晚提交的请求不能重新落到已清理水位之前，ID 耗尽则停止应用。清理不改变 ID 分配游标和 meta_revision。

meta 列族增加 m:exp:<seen_at_ms 的 8 字节大端编码><scoped_request_key>，与 m:req: 索引在同一 WriteBatch 中插入、替换和删除。按 (首次时间, scoped key) 有序扫描；内存后端维护等价的派生有序索引。枚举快照安装从去重记录重建过期索引；数据库快照保留完整索引并校验记录和索引逐项对应，在候选 generation 中完成后整体切换。

新增已复制命令 Maintain { accepted_at_ms }，应用时只使用 max(已复制 dedup_clock_ms, accepted_at_ms)。每批最多回收 128 个严格超过五分钟窗口的去重项和 128 条不超过 retention_target 的日志，日志及 level/source 索引同步删除；清理进度和 applied position 同事务提交。窗口端点不回收，回拨不倒退，未过期去重结果保留，即使对应日志已被 retention 删除也继续返回原日志 ID。

新增 AdvanceRetention { through, expected_target }，要求 through 单调、不超过 last_log_id，expected_target 与当前目标一致。经 Raft 串行判定；成功只授权清理目标，实际删除由后续 Maintain 批次执行。已清理水位沿 ID 顺序推进，删除全部日志也不回退 last_log_id 或 next_log_id。

admin 的 GET /klog/admin/retention 返回维护状态，POST 同路径接收 through、expected_target；GET 使用线性一致性屏障，POST 使用 Raft 写入。需 admin，遵循 loopback 限制；请求发给 Leader，其他节点返回带 leader_hint 的错误，不转为 Node 身份代行管理授权。管理员确认的 through 表示所有需要恢复/重放的消费者都已经安全越过该 ID，这是明确授权的数据删除。暂无首个业务消费者，因而不自动注册消费者、推算确认进度或套用 TTL；接入方先汇总安全水位再提交。

日志查询响应增加 retained_through。每页数据与水位在 mutation 锁内读取；显式 start_id/end_id 已落入清理范围时返回 410 LOG_TRIMMED、retryable=false。无显式下界的查询返回现存日志与水位。此边界适用于 REST、内部转发与 JSON-RPC（后者通过 error.data 表达错误）。

## 5. Schema 版本

本批将未发布的内部网络、持久 envelope、state store 和三种快照格式升为 4，identity.json 仍为 1。结构与确定性批量上限属于格式约定，后续改变需重新评估版本。

## 6. 升级策略

No-compat，仅限未发布 klog：格式 3 及更旧实验库明确拒绝，不自动删除、迁移或视为空库。Node Updater readers.toml 同步说明边界；正式启用前需提供可执行 reader 与升级测试。

## 7. 扩展与运行规则

Leader 在每轮连续检查并提交 Maintain，仅在有过期去重记录或未完成 retention 时写入。每轮受 storage.maintenance_max_batches（默认 8，范围 1..=64）和 storage.maintenance_budget_ms（默认 250 ms，范围 10..=1000 ms）双重限制，每批上限仍为 128；每轮结束后至少等待 maintenance_interval_ms（默认 1000 ms，范围 10..=60000 ms），不补发错过的轮次。下一批提交前复核 Leader 与 term，预算耗尽、角色变化或写入失败则结束本轮。每批后让出任务调度机会。

时间预算限制继续发起批次，不中断已提交的 Raft 写入，也不承诺一个批次的最大耗时。提交超过两秒记录慢请求后仍等待同一个 future，结果未明时不叠加维护请求。此时磁盘采样继续独立轮询。每个 daemon 最多有一个维护提案等待完成；切主时旧 Leader 的未决提案仍由 Raft 解决，不承诺集群里只有一个未决提案。维护任务接受正常关闭，意外退出由 daemon 监督；失去多数派不把清理视为成功，待恢复后继续。

默认每轮最多处理 1024 个去重项和 1024 条日志，这只是上限；实际吞吐取决于复制、同步持久化、预算以及轮间休息。副本不自主删除，也不改变复制命令和应用时的确定性批量上限。

[storage.disk] 配置 min_free_bytes（默认 128 MiB）和 resume_free_bytes（默认 256 MiB），后者必须大于前者且前者非零。以 fs2 查询数据目录所在文件系统，启动时采样，随后每秒在阻塞任务中刷新，与维护提案等待分开轮询。低于最小值拒绝增长型业务写入，达到恢复值才解除；检测错误、无样本或样本超过五秒按不可写处理。未接入磁盘目录的库测试使用无检测模式，真实 daemon 必须配置有效默认策略。

append/meta put 在公共接口和内部转发入口均检查，返回 507 INSUFFICIENT_STORAGE、retryable=true；JSON-RPC 使用错误信封。查询、meta delete、Raft 复制和 admin retention 不受此限制。health 报告 disk 与 write_ready，readiness 在背压时为 false；引擎 liveness 不因此失败。进程保留等待恢复，不能把低磁盘等同于 Raft Fatal。

这是节点本地的准入保护，不预留物理磁盘，也不停止已有复制。并发写入、共享盘的其他进程、compaction 和快照仍会消耗空间；持续磁盘耗尽仍可能触发存储错误/Fatal。管理员应依据写速率和快照大小配置余量；本批不提供集群磁盘配额或自动丢弃尚未确认的日志。

## 8. 查询与验证

GC 使用过期时间索引，按批量上限读取，不扫描全部去重键；retention 从日志主键最小值顺序读取有界批次，删除时同步维护二级索引。查询现存日志使用原有主键/level/source 索引。维护状态与 disk 诊断可分别从 admin retention 和 health/ready 查询。

GET /klog/admin/capacity 需 admin 签名并遵循 loopback 限制，返回本节点已应用状态，不做多数派屏障或转发，Follower、Learner 或失去多数派时仍可诊断。state.status=ready 时，last_applied、dedup_clock_ms、retention 和过期采样在同一 mutation 锁下读取；node_id/current_leader 是本地 Raft 观察。响应不是集群一致性快照，也不是 readiness 结论。

过期采样只从索引读取最多 129 项，expired_requests_sampled 最多为 128；expired_requests_has_more=true 表示至少还有一项，不是全量计数。sample_limit 明示此上限。evaluated_at_ms 使用 max(本机现在, 已复制逻辑时钟)，仅用于诊断，不推进逻辑时钟或删除记录。retention_pending 直接比较安全目标与已清理水位，不把日志 ID 差值当成条目数量。累计 dedup_removed/logs_removed 属于复制状态；逻辑删除量不能当作已释放物理字节数。

health/ready 与 capacity 的 maintenance 字段报告本进程策略、轮数、已确认批数、失败/慢请求次数、上一轮批数/耗时/停止原因、当前请求等待时间、最近成功距今时间及最近写入错误。last_round_stop 为 idle、batch_limit、time_budget、leader_changed 或 write_error；batch_limit/time_budget 表示预算停止，本身不证明仍有积压，应结合 state 判断。进行中的轮次由 in_flight_ms 观察，last_round_* 仍代表上一轮。计数在进程重启后归零，不等同于持久化的删除计数；副本只应用 Leader 提案，本地 batches_committed 可为 0。容量接口先尝试取得 mutation 锁；被 apply、快照构建或安装占用时立即返回 state.status=busy。取得锁后在 blocking 任务内采样，最多等待 250 ms，超时返回 timed_out，读取或任务失败返回 error 和 message。只有 ready 带状态字段，其余状态不返回空值、零计数或旧缓存。四种采样状态均以 HTTP 200 返回诊断，调用方必须检查 state.status；鉴权、配置等入口失败仍使用错误信封。

无论状态库采样是否可用，capacity 都继续返回 snapshots、disk、maintenance 和本地 Raft 观察，因此安装期间仍可查询预留预算。它们各自保留原有新鲜度和生命周期，不与 state 构成同一时刻的原子快照。超时或 HTTP 请求取消不会撤销已经开始的底层 IO：后台采样持锁直至完成，随后请求返回 busy，不排队叠加采样任务。快照安装仍持有完整 mutation 锁及原有发布/持久化屏障；容量查询不提前释放安装锁，也不改变业务查询与写入的一致性。250 ms 是状态采样等待上限，不是整个 HTTP 请求或磁盘 IO 的硬实时保证。

验证覆盖窗口端点、替换记录、时钟回拨、批次大小、低磁盘状态与恢复、采样错误/过期、索引清理、全部日志清除后 ID 单调、原子写失败、快照/重启和切主恢复、角色限制、REST/JSON-RPC/转发错误语义。所有破坏性测试使用临时目录，不填满真实文件系统。

连续清理回归额外覆盖批数预算、慢应用超过时间预算后不再发起下一批、空闲不追加日志、未决请求不重提、等待六秒时磁盘样本仍新鲜，以及 4113 项积压分批清理中的内存快照安装/RocksDB 重启。真实 daemon 的 1537 条短跑检查两轮共 13 批、轮间休息、持久进度与运行统计的不同生命周期，以及诊断权限。它是回归烟测，不代表生产吞吐或容量长跑验收。

当前未接入首个消费者、系统监控采集器和外部磁盘告警。同步 RocksDB 操作、快照锁、compaction、临时盘峰值和物理释放仍需下一阶段测量治理；独立磁盘轮询不提供线程池或操作系统级隔离。

后续已将生产存储 IO 移入有界 blocking 任务，并把快照暂存区迁入状态库所在文件系统，补齐取消与重启清理；见 [快照与 IO 设计](snapshot-io.md)。这不改变上述磁盘准入、GC 和 retention 契约。

快照空间现使用节点共享预算；capacity 的 snapshots 字段返回 limits、reserved_bytes 和 peak_reserved_bytes，详见 [流式快照设计](snapshot-streaming.md)。它不改变业务磁盘背压和复制 GC 规则，预留峰值不等于实际磁盘占用峰值。

容量隔离回归覆盖真实签名 HTTP 在受控安装/取消期间返回 busy 与当前预留、旧状态可见及后续 CAS 顺序，慢采样超时/取消后的锁归属与有界任务数、显式读取错误及完成后 ready 恢复。跨 VM 大状态入口额外记录各节点 ready/busy/timed_out/error 次数与容量请求延迟。
