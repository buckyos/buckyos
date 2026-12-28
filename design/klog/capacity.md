# klog 容量治理与持久格式

## 1. 概述

在既有 CAS、幂等与分页契约上增加确定性去重 GC、显式安全水位 retention 和本地低磁盘背压。继续使用 Raft 原子应用，不将业务日志保留期等同于 Raft log purge。默认不自动删除业务日志，不以客户端 timestamp 或各副本的墙钟决定删除。

## 2. 数据分类

持久状态包括业务日志与 level/source 索引、去重记录与过期索引、复制逻辑时钟、安全清理目标、已清理水位、最后成功写入的日志 ID 及累计清理计数。它们随快照迁移。磁盘采样值、采样时刻、背压状态和后台任务均为可重建的本地运行状态，不写入 Raft。

## 3. 存储策略

保留现有 RocksDB、内存测试后端及文件快照。作为上层 RDB 之下的复制基础设施，直接存储引擎访问的例外理由沿用 durable-state.md；不新增 RDB、NamedStore 或对象桶依赖。RocksDB 删除产生 tombstone，实际磁盘回收依赖后台 compaction；逻辑删除不承诺立即释放等量空间。

## 4. Schema 与协议

KLogStateMachineMeta 增加 maintenance：last_log_id、retention_target、retained_through、dedup_removed、logs_removed，初值均为 0。成功 append 在状态机应用时取 max(预分配 ID, last_log_id + 1)，原子更新 last_log_id；并发预分配后晚提交的请求不能重新落到已清理水位之前，ID 耗尽则停止应用。清理不改变 ID 分配游标和 meta_revision。

meta 列族增加 m:exp:<seen_at_ms 的 8 字节大端编码><scoped_request_key>，与 m:req: 索引在同一 WriteBatch 中插入、替换和删除。按 (首次时间, scoped key) 有序扫描；内存后端维护等价的派生有序索引。枚举快照和数据库快照安装从去重记录重建过期索引，并清除旧索引。

新增已复制命令 Maintain { accepted_at_ms }，应用时只使用 max(已复制 dedup_clock_ms, accepted_at_ms)。每批最多回收 128 个严格超过五分钟窗口的去重项和 128 条不超过 retention_target 的日志，日志及 level/source 索引同步删除；清理进度和 applied position 同事务提交。窗口端点不回收，回拨不倒退，未过期去重结果保留，即使对应日志已被 retention 删除也继续返回原日志 ID。

新增 AdvanceRetention { through, expected_target }，要求 through 单调、不超过 last_log_id，expected_target 与当前目标一致。经 Raft 串行判定；成功只授权清理目标，实际删除由后续 Maintain 批次执行。已清理水位沿 ID 顺序推进，删除全部日志也不回退 last_log_id 或 next_log_id。

admin 的 GET /klog/admin/retention 返回维护状态，POST 同路径接收 through、expected_target；GET 使用线性一致性屏障，POST 使用 Raft 写入。需 admin，遵循 loopback 限制；请求发给 Leader，其他节点返回带 leader_hint 的错误，不转为 Node 身份代行管理授权。管理员确认的 through 表示所有需要恢复/重放的消费者都已经安全越过该 ID，这是明确授权的数据删除。暂无首个业务消费者，因而不自动注册消费者、推算确认进度或套用 TTL；接入方先汇总安全水位再提交。

日志查询响应增加 retained_through。每页数据与水位在 mutation 锁内读取；显式 start_id/end_id 已落入清理范围时返回 410 LOG_TRIMMED、retryable=false。无显式下界的查询返回现存日志与水位。此边界适用于 REST、内部转发与 JSON-RPC（后者通过 error.data 表达错误）。

## 5. Schema 版本

本批将未发布的内部网络、持久 envelope、state store 和三种快照格式升为 4，identity.json 仍为 1。结构与确定性批量上限属于格式约定，后续改变需重新评估版本。

## 6. 升级策略

No-compat，仅限未发布 klog：格式 3 及更旧实验库明确拒绝，不自动删除、迁移或视为空库。Node Updater readers.toml 同步说明边界；正式启用前需提供可执行 reader 与升级测试。

## 7. 扩展与运行规则

Leader 按 storage.maintenance_interval_ms 检查是否有过期去重记录或未完成 retention，仅有工作时提交一批 Maintain；默认 1000 ms，范围 10..=60000 ms，可按实测产生速率调节，每批上限仍为 128。副本不自主删除。维护任务接受正常关闭，意外退出由 daemon 监督；失去多数派不把清理视为成功，待恢复后继续。

[storage.disk] 配置 min_free_bytes（默认 128 MiB）和 resume_free_bytes（默认 256 MiB），后者必须大于前者且前者非零。以 fs2 查询数据目录所在文件系统，启动时采样，随后每秒在阻塞任务中刷新。低于最小值拒绝增长型业务写入，达到恢复值才解除；检测错误、无样本或样本超过五秒按不可写处理。未接入磁盘目录的库测试使用无检测模式，真实 daemon 必须配置有效默认策略。

append/meta put 在公共接口和内部转发入口均检查，返回 507 INSUFFICIENT_STORAGE、retryable=true；JSON-RPC 使用错误信封。查询、meta delete、Raft 复制和 admin retention 不受此限制。health 报告 disk 与 write_ready，readiness 在背压时为 false；引擎 liveness 不因此失败。进程保留等待恢复，不能把低磁盘等同于 Raft Fatal。

这是节点本地的准入保护，不预留物理磁盘，也不停止已有复制。并发写入、共享盘的其他进程、compaction 和快照仍会消耗空间；持续磁盘耗尽仍可能触发存储错误/Fatal。管理员应依据写速率和快照大小配置余量；本批不提供集群磁盘配额或自动丢弃尚未确认的日志。

## 8. 查询与验证

GC 使用过期时间索引，按批量上限读取，不扫描全部去重键；retention 从日志主键最小值顺序读取有界批次，删除时同步维护二级索引。查询现存日志使用原有主键/level/source 索引。维护状态与 disk 诊断可分别从 admin retention 和 health/ready 查询。

验证覆盖窗口端点、替换记录、时钟回拨、批次大小、低磁盘状态与恢复、采样错误/过期、索引清理、全部日志清除后 ID 单调、原子写失败、快照/重启和切主恢复、角色限制、REST/JSON-RPC/转发错误语义。所有破坏性测试使用临时目录，不填满真实文件系统。
