# klog

klog 是 BuckyOS 尚未接入系统的 Raft 日志与 meta 复制库，服务入口见 `../klog_daemon/`。当前不在系统安装清单中，system-config 不依赖它。

## 应用与恢复约束

- 每条已提交的 Raft entry 通过 `KLogStateStoreManager::apply_entry` 应用。业务数据、去重结果、ID 游标、last_applied 和 membership 在同一个存储事务内提交。
- 存储错误返回 OpenRaft `StorageError`，停止当前批次。CAS 冲突是可提交的业务结果。
- append 的五分钟去重窗口基于 Raft entry 中的 `accepted_at_ms`，由 leader 生成；状态机使用其单调最大值。副本应用、快速重放和重启不读取本地墙钟来判断去重，用户的 `timestamp` 不参与判断。request_id 命中不续期，过期后同键可以产生新日志。
- 快照在应用锁内取得业务数据、去重、游标和元信息。安装先暂存文件，校验后原子替换状态，成功才发布文件；状态已提交而文件尚未发布时，当前快照从持久状态重建。
- RocksDB 默认同步写。`state_store_sync_write=false` 保留为性能实验选项，不提供掉电后的持久性保证。内存后端用于测试，不跨进程保留数据。

## 格式边界

内部 Raft 网络、持久 envelope 和 state store 使用格式 4；流式快照使用独立版本 5，状态根目录 CURRENT_STATE 使用布局 1。klog 未随正式系统发布，本分支不转换旧实验格式。无版本的非空库、旧版或未知版本会报错，服务不会清空旧目录；测试请使用新目录，所有节点使用同一格式版本。

格式与原子性设计见 [持久状态设计](../../../design/klog/durable-state.md)。本分支已增加持久身份、唯一 bootstrap 配置、成员变更前置条件与四类入口的签名认证，见 [控制面设计](../../../design/klog/control-plane.md)。首次正式接入前还需完成 Node Updater reader、系统凭据和信任配置供应、传输保护，以及具体消费者的安全水位汇总和容量验收。

## 验证

统一入口、分层清单、结果判定和失败现场保留见 [验证设计](../../../design/klog/validation.md)。在仓库根目录运行：

```bash
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --suite all
```

下列 Cargo 命令适合定向开发；不会生成统一验收报告。网络前提不满足的测试现在显式失败，统一入口将其识别为 `not_run`，不再静默通过。

在仓库 `src/` 下运行：

```bash
cargo test -p klog -p klog_daemon -- --test-threads=1
cargo test -p klog state_machine_safety -- --test-threads=1
cargo clippy -p klog -p klog_daemon --all-targets
```

现有 GCC 15 环境编译 RocksDB 8.10 时需要补充 `CXXFLAGS='-include cstdint'`；这是构建环境参数，不改变依赖版本。

快照取状态期间 apply 会等待，恢复时可能重新生成完整快照；尚未进行大数据量的停顿和吞吐验收。生产状态操作与 Raft RocksDB IO 已移入有界 blocking 任务，取消后保留串行锁与任务额度直到完成；安装生命周期结束前后续 apply 等待。快照工作区在 state_store.rocks/.snapshot-work，启动时取得数据库独占锁后回收合法遗留 stage 目录；接收/暂存文件由持有节点身份锁的 daemon 在启动前清理。详见 [快照与 IO 设计](../../../design/klog/snapshot-io.md)。


## 客户端认证

真实 daemon 必须配置 `[security]`，没有匿名运行模式。业务调用者用已授权的设备 DID 和对应 PEM 创建 `auth::KLogSigner`，并调用 `rpc::KLogClient::with_signer(signer, recipient_node_id)`；同一业务请求的重试每次重新签名。读和写分别需要 read、write 角色，管理使用 admin，Raft 与内部转发使用 node。配置格式与接入边界见控制面设计。

JWT 绑定请求、集群与接收者，30 秒有效、5 秒时钟容差；防重放缓存仅在当前进程有效。HTTP 响应未签名，peer URL 当前为 HTTP，跨机器部署需要系统安全隧道或本地受控代理提供传输保护，不能只靠请求签名。

## 运行健康与认证容量

admin 提供签名保护的 `/klog/admin/health` 和 `/klog/admin/ready`，仅 node/admin 可访问。readiness 包含限时多数派确认；失去多数派时保留进程等待恢复，Raft Fatal 则触发 daemon 非零退出。Raft、转发、管理和业务认证缓存额度独立，容量耗尽返回 429 `OVERLOADED`。配置、状态字段和验证边界见 [运行健康设计](../../../design/klog/runtime-health.md)。

## CAS、幂等与分页

meta put/delete 的 `expected_revision` 缺省为无条件，0 要求 key 不存在，正数要求当前版本相等。成功 put 和实际 delete 原子推进全局版本，删除重建不复用旧版本；CAS 冲突返回 `VERSION_CONFLICT`。

append 的去重作用域为认证 DID，同一 request_id 在五分钟窗口内必须保持规范化内容相同，否则返回 `IDEMPOTENCY_CONFLICT`。缺省 timestamp/node_id 在转发和重试时仍保持缺省，服务端补值不改变幂等身份。首次发送前保存准备好的请求，例如已配置 signer 的 `client` 和业务参数 `request`：

```rust
let prepared = client.prepare_append(request);
let first_attempt = client.append_log(prepared.clone()).await;
```

发生断连、超时或可重试错误后，调用方在退避、确认目标节点与五分钟窗口后，仍使用 `client.append_log(prepared.clone())`。如果要跨进程重试，调用方须持久保存该请求或直接提供稳定业务 request_id。不要再次准备一个缺 ID 的新请求；超时只表示结果未知。CAS/幂等冲突需要业务处理，不直接重发。

meta 列表通过 `next_cursor` 续页，每页返回集合 `revision`。保持 prefix 和 strong_read 不变，将游标原样传回 `cursor`；任何 meta 修改使后续页面返回 `CURSOR_STALE`，此时丢弃已收集页面、重新遍历。日志 append 不使游标失效。没有跨请求 MVCC，也没有永久 exactly-once 承诺。

REST 错误分别为 412（CAS）、409（幂等/游标），且 `retryable=false`。JSON-RPC 保持 HTTP 200 的错误响应，通过 `error.data.error_code` 和 `retryable` 区分。完整边界见 [API 契约](../../../design/klog/api-contracts.md)。

## 容量治理

Leader 按轮间休息、批数和时间预算连续提交有界 Maintain 命令，回收超过五分钟窗口的去重项；所有副本按复制逻辑时钟执行，每批最多 128 项，不按各自本机时间删除。安全日志清理默认关闭，不启用 TTL。

管理员先向 Leader 的 `GET /klog/admin/retention` 查询状态，再向同一路径 POST `{"through": 100, "expected_target": 0}`，其中 through 必须是所有需要重放/恢复的消费者已安全越过的日志 ID。接口要求 admin 并遵循 loopback 限制，需按已有 KLogSigner 签名。通过前置条件后持久化目标，后台每批最多删除 128 条日志和对应 level/source 索引；GET 中 retained_through 追上 retention_target 才表示逻辑清理完成。通过调用方汇总消费水位，不自动猜测尚未接入的消费者进度。

日志查询返回 retained_through；显式范围已被删除时返回 410 LOG_TRIMMED，而非空结果。日志被删后，未过期幂等记录继续保留原 ID。日志 ID 在状态机提交顺序上保持单调，清空后不回退。

真实 daemon 采样 data_dir 所在文件系统，可用空间不足或采样失效时，append/meta put 返回 507 INSUFFICIENT_STORAGE（retryable=true）。读取、meta delete、Raft 和 retention 管理保持可用；health 增加 disk/write_ready，磁盘背压使 ready 返回 503，进程保持运行。配置、恢复水位与边界见 [容量治理设计](../../../design/klog/capacity.md)。

admin 的 `GET /klog/admin/capacity` 返回本节点清理进度、有界过期积压采样、磁盘和维护运行统计。此诊断无需多数派；运行统计重启归零，复制水位和删除计数保留。

逻辑删除不保证立刻释放磁盘：RocksDB compaction、快照和 Raft log 也占空间。低磁盘准入不是磁盘预留，不停止副本复制，仍需为复制、compaction 和快照留足余量。

恢复诊断、管理员成员操作、自动恢复与灾备边界见 [恢复运维与故障验证](../../../design/klog/recovery.md)。

## 查询预算与大状态基线

`[storage.query]` 默认限制 10000 个候选行、32 MiB 原始扫描、4 MiB JSON 响应和 1000 ms 存储查询时间，配置修改需重启。超限返回 `QUERY_BUDGET_EXCEEDED`（REST 422，非重试错误），不返回部分成功；缩小范围/页大小后再查询。Raft apply、GC 和快照操作不使用业务查询预算。

`klog_bench resource` 可生成固定种子的大状态数据，记录查询、BackupEngine 快照/恢复的耗时及 RSS/目录空间；统一入口 `--suite resource --timeout 600` 显式运行 2 万/10 万/50 万条基线，常规 `--suite all` 不运行这组。结果是本机状态库测量，不是集群性能承诺。配置、错误契约和测量边界见 [查询资源设计](../../../design/klog/query-resources.md)。

生产快照已改为逐文件流式归档，安装在独立 generation 完成校验后原子切换，移除全量 payload 和整库恢复 WriteBatch。共享快照空间预算、目录布局、格式与验证边界见 [流式快照设计](../../../design/klog/snapshot-streaming.md)。

容量诊断的 `state.status` 为 `ready` 时才带一致的状态库采样；`busy` / `timed_out` / `error` 分别表示锁被占用、250 ms 采样等待超时及读取失败，均不伪造空状态。`snapshots`、`disk` 和 `maintenance` 独立返回，快照安装期间仍可观察空间预算。HTTP 200 表示诊断响应成功，不保证状态库采样可用。
