# klog_daemon Gateway Deployment Notes

当前模块尚未随系统安装。feature/klog 使用内部协议与状态 schema 4、快照格式 5、状态目录布局 1，拒绝旧实验数据；同一集群节点需使用同一版本。meta delete 增加可选 CAS 参数，meta query 增加 cursor 并返回集合版本与 next_cursor；append 按认证 DID 隔离幂等键并拒绝内容冲突，详见 [API 契约](../../../design/klog/api-contracts.md)。原子写入、去重与快照恢复约束见 [klog](../klog/readme.md) 和 [持久状态设计](../../../design/klog/durable-state.md)。

身份目录和配置要求见 [控制面设计](../../../design/klog/control-plane.md)。peer 客户端当前使用 HTTP，跨机器需安全隧道或本地代理保护整个链路；仅把远端 gateway 配成 HTTPS 并不能保护当前 peer 请求。

隔离磁盘故障入口、清理与结果判定、跨 VM / 物理机验收边界见 [故障演练](../../../design/klog/fault-drills.md)。

本文说明在 BuckyOS 场景下，通过 gateway 转发访问 `klog_daemon` 时，监听地址与端口应如何规划。

## 1. 核心结论

如果你的部署模型是:

- 每台机器上都有本机 gateway；
- 所有外部流量都先到 gateway，再由 gateway 转发到本机 `klog_daemon`；

那么 `klog_daemon` 的监听地址可以全部使用 `127.0.0.1`（或 `localhost`）。

但要注意：

- 集群节点之间是否可互通，取决于 `advertise_*` 配置和 gateway 路由；
- `listen_*` 只是本机绑定地址，`advertise_*` 才是告诉其他节点“怎么找到我”。

## 2. 四类端口职责

`klog_daemon` 当前有四类服务入口：

1. `network.listen_addr`（Raft 控制面）
- 用于 `vote / append-entries / install-snapshot` 等 Raft 协议 RPC。
- 必须支持跨节点访问（通过 gateway 转发）。

2. `network.inter_node_listen_addr`（节点间业务转发）
- 用于 data/meta 相关的节点间转发请求（例如非 leader 写入转发）。
- 必须支持跨节点访问（通过 gateway 转发）。

3. `network.admin_listen_addr`（集群管理面）
- 用于 `add-learner / promote-learner / remove-learner / change-membership / cluster-state / health / ready`。
- auto-join 流程依赖该端口访问其他节点。
- 通常应只在“集群内网/gateway 内部”可达，不应公网裸暴露。

4. `network.rpc_listen_addr`（本机客户端 RPC）
- 给本机业务服务（如 kmsg 等）调用。
- 默认建议仅本机使用，不需要跨节点开放。

## 3. 哪些端口需要 gateway 转发

在“多节点 Raft 集群”场景下，至少需要 gateway 做这三类跨节点转发：

1. `advertise_port` -> 本机 `network.listen_addr`
2. `advertise_inter_port` -> 本机 `network.inter_node_listen_addr`
3. `advertise_admin_port` -> 本机 `network.admin_listen_addr`

`rpc` 端口通常不需要跨节点转发，只给本机使用（`network.rpc_listen_addr`）。

## 4. 推荐配置模式（gateway 托管）

示例（单节点配置片段）：

```toml
[network]
listen_addr = "127.0.0.1:21001"
inter_node_listen_addr = "127.0.0.1:21002"
admin_listen_addr = "127.0.0.1:21003"
rpc_listen_addr = "127.0.0.1:21101"

advertise_addr = "node-a.example.internal"
advertise_port = 21001
advertise_inter_port = 21002
advertise_admin_port = 21003
rpc_advertise_port = 21101
```

解释：

- `listen_*`：本机 loopback 即可；
- `advertise_*`：写 gateway 对外可达的地址和端口；
- 其他节点会用 `advertise_addr + advertise_*` 访问你。

## 5. admin_local_only 与 gateway 的关系

`admin_local_only = true` 会在 server 侧检查来源地址是否 loopback。

在“本机 gateway -> 本机 daemon”模型下，daemon 看到的来源通常是 `127.0.0.1`，因此只通过来源地址检查；请求仍须通过 daemon 的签名认证。

这意味着：

- `admin_local_only=true` 的真实效果更接近“只允许本机进程（包括本机 gateway）访问”；
- 外部能否访问 admin 取决于 gateway 路由；执行管理操作还必须具备 daemon 信任配置中的角色；
- 建议在 gateway 层对 admin 路径加严格 ACL/鉴权。

## 6. 常见误配

1. 只改了 `listen_*`，没改 `advertise_*`
- 结果：本机能起，集群互联失败，选举/复制报连接错误。

2. `join.targets` 配成 `127.0.0.1:*`
- 多机环境下会指向“自己机器”，join 失败。
- 应配置为目标节点的 `advertise_addr:advertise_admin_port`（或等价 gateway 地址）。

3. 只开放 Raft 端口，未开放 inter/admin
- 结果：协议层可能通，但转发写入/成员变更失败。

## 7. 最小运维检查清单

1. 每个节点 `advertise_addr` 是否为其他节点可达地址。
2. `advertise_port/inter/admin` 是否都配置了 gateway 转发。
3. `join.targets` 是否使用了远端节点 admin 可达地址，而不是 localhost。
4. `network.rpc_listen_addr` 是否只本机暴露（默认建议）。
5. gateway 是否对 admin 接口实施了访问控制，并保留已签名的 method、path/query 和 body。
6. 所有节点的 cluster.id、bootstrap_node_id、可信 DID/角色配置是否一致；私钥是否仅节点运行账号可读。

## 8. 测试入口与压测工具（klog_bench）

统一入口与场景清单见 [分层验证设计](../../../design/klog/validation.md)。仓库根目录运行 `uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --suite all`，或用 `--list` 查看场景。结果区分 `passed` / `failed` / `not_run`，仅全部所选用例实际通过时退出 0。失败时保留数据、测试凭据、配置和进程日志；通过后清理数据库与测试私钥。


为了验证吞吐和延迟，`klog_daemon` 新增了本地压测二进制：

- 路径：`kernel/klog_daemon/src/bin/klog_bench.rs`
- 能力：生成临时独立设备凭据，自动拉起本地集群（默认 3 节点），并发发起 append，输出 TPS 和延迟分位数（P50/P95/P99）。

### 8.1 快速开始

先构建 daemon 可执行文件：

```bash
cd src
cargo build -p klog_daemon --bin klog_daemon
```

执行 3 节点 30 秒压测：

```bash
cd src
cargo run -p klog_daemon --bin klog_bench -- \
  --nodes 3 \
  --concurrency 64 \
  --duration-sec 30 \
  --warmup-sec 5 \
  --payload-bytes 256 \
  --write-target round-robin \
  --report-json /tmp/klog_bench_report.json
```

### 8.2 常用参数

1. `--nodes`：本地拉起节点数（默认 `3`）。
2. `--concurrency`：并发 worker 数（默认 `32`）。
3. `--duration-sec`：正式压测时长秒数（默认 `30`）。
4. `--warmup-sec`：预热时长秒数（默认 `3`）。
5. `--payload-bytes`：日志消息体大小（默认 `256`）。
6. `--write-target`：写入目标策略（`leader` / `round-robin` / `random`）。
7. `--config`：从 TOML 文件加载压测配置（支持 CLI 覆盖）。
8. `--append-weight/--query-weight/--meta-put-weight/--meta-query-weight`：混合负载权重。
9. `--query-limit/--query-strong-read/--meta-query-strong-read`：读请求参数。
10. `--meta-key-space`：meta 压测随机 key 空间。
11. `--fault-kill-leader-at-sec`：在测量阶段第 N 秒 kill 当前 leader（故障注入）。
12. `--fault-wait-new-leader-timeout-sec`：故障后等待新 leader 超时（秒）。
13. `--sync-write`：state-store 是否启用同步写（默认 `true`）。
14. `--report-json`：输出 JSON 报告路径（可选）。
15. `--keep-data`：保留临时数据目录（用于问题排查）。

### 8.3 配置文件模式

仓库提供示例：

- `src/kernel/klog_daemon/bench.example.toml`

使用方式：

```bash
cd src
cargo run -p klog_daemon --bin klog_bench -- \
  --config kernel/klog_daemon/bench.example.toml \
  --report-json /tmp/klog_bench_report.json
```

### 8.4 指标含义

- `throughput`：成功请求的平均吞吐（req/s）。
- `success_rate`：成功请求占比。
- `latency(avg/p50/p95/p99/max)`：全部已完成请求（含失败）的耗时，排除发送前排队；固定 976 桶，分位数取桶上界，桶宽不超过 6.25%。`failed_latency` 单独汇总失败延迟。
- `error_code_counts`：失败请求按业务错误码聚合统计。
- `operation_stats`：按 `append/query/meta-put/meta-query` 维度拆分统计。
- `append_sample_*`：每 worker 前 1024 个成功 append ID，合并最多 65536 个，报告总观察数与是否截断；`append_max_observed_id` 独立累计全部成功 append 最大 ID。各节点最大 ID 通过本地读检查，缺失节点列出，不视为完整集群一致。抽样和最大 ID 相等均不证明完整历史正确。
- `fault`：故障是否实际注入、切主耗时、故障后新发起写入的首次成功恢复耗时。warmup 与正式测量分离 request ID。

独立压测退出 0 仅表示测量完成；验收通过还需统一入口校验故障、错误码、样本和全部预期存活副本。报告格式声明 `schema_version=1`。


## 9. 必填身份与安全配置

以下需与 network/storage 配置组合，DID 占位值须换成真实设备 DID。节点 2 使用自己的 local_did/私钥、node_id=2、auto_bootstrap=false，以及节点 1 的 admin join target；所有节点保持 bootstrap_node_id=1。auto-join 默认 learner，只有显式设置 target_role="voter" 才申请晋升。

```toml
node_id = 1

[cluster]
name = "example"
id = "replace-with-new-unique-cluster-id"
bootstrap_node_id = 1
auto_bootstrap = true

[security]
local_did = "<node-1-device-did>"
private_key_file = "security/node-1.pem"

[[security.principals]]
did = "<node-1-device-did>"
node_id = 1
roles = ["node"]

[[security.principals]]
did = "<node-2-device-did>"
node_id = 2
roles = ["node"]

[[security.principals]]
did = "<operator-device-did>"
roles = ["admin"]

[[security.principals]]
did = "<application-device-did>"
roles = ["read", "write"]
```

数据目录内 identity.json（schema 1）固定逻辑集群、node_id、bootstrap_node_id 和设备 DID。不得复制目录给另一节点，也不得删除身份文件重建集群；缺失、损坏和身份不匹配会拒绝启动。正常重启恢复已有 membership，已移除的节点不会自动重新加入。节点换址可在有 quorum 时通过新 ID 的 learner 替换；全盘灾备和密钥轮换仍需后续系统运维流程。

完整替换 voter 集合时，先读 cluster-state.membership_version，再提供 expected_membership；缺失返回 428、过期返回 409。新增 voter 优先用 promote-learner，leader 要求 learner 已追上。remove-learner 不能删除 voter。

## 运行健康与认证容量

admin 提供签名保护的 `/klog/admin/health` 和 `/klog/admin/ready`，仅 node/admin 可访问。readiness 包含限时多数派确认；失去多数派时保留进程等待恢复，Raft Fatal 则触发 daemon 非零退出。Raft、转发、管理和业务认证缓存额度独立，容量耗尽返回 429 `OVERLOADED`。配置、状态字段和验证边界见 [运行健康设计](../../../design/klog/runtime-health.md)。

## 去重 GC、retention 与磁盘准入

容量策略与带签名的管理接口见 [klog](../klog/readme.md#容量治理) 和 [容量治理设计](../../../design/klog/capacity.md)。支持配置：

```toml
[storage]
maintenance_interval_ms = 1000
maintenance_max_batches = 8
maintenance_budget_ms = 250

[storage.disk]
min_free_bytes = 134217728
resume_free_bytes = 268435456
```

每轮最多 maintenance_max_batches 批（1..=64），发起新批次的时间预算为 maintenance_budget_ms（10..=1000）；每批最多清理 128 个过期去重项和 128 条获准删除的日志。每轮结束后等待 maintenance_interval_ms（10..=60000），按实际写入/清理速率调节；默认每轮最多 8 批并不保证每秒完成 1024 项。已提交的批次可以超过时间预算，超过两秒时记录慢请求并等待原提案，不叠加请求。磁盘每秒单独采样，样本超过五秒或采样失败则暂停增长型写入；恢复需达到 resume_free_bytes，要求 `0 < min_free_bytes < resume_free_bytes`。

使用环境变量配置时对应 `KLOG_MAINTENANCE_INTERVAL_MS`、`KLOG_MAINTENANCE_MAX_BATCHES`、`KLOG_MAINTENANCE_BUDGET_MS`、`KLOG_DISK_MIN_FREE_BYTES`、`KLOG_DISK_RESUME_FREE_BYTES`。文件模式从 storage 读取，不叠加环境覆盖；更改配置需重启。默认启用磁盘检测和去重 GC，但 retention_target 保持 0，直到管理员显式确认安全消费水位。

维护任务纳入 daemon 退出监督，正常排空时取消；任务意外结束会停止进程并报告原因。失去多数派时维护延后，恢复后继续，水位和累计删除计数随快照与重启保留。磁盘不足本身不触发退出。

admin 可查询 `GET /klog/admin/capacity` 获取本节点的安全目标、清理水位、有界过期积压采样、磁盘余量和维护任务进度；Follower 和失去多数派时也可读取，不提供线性一致性保证。`expired_requests_has_more=true` 表示采样达到上限后仍有过期项，不能把 sampled 当作精确总量。health/ready 也提供 maintenance 运行统计，其批数、错误和慢请求计数在重启后归零。接入监控时对持久删除计数求差观察实际清理速率，并结合持续积压、预算停止原因、未决时长和磁盘余量判断，勿把逻辑删除计数换算成物理释放空间。

## 快照暂存与存储 IO

checkpoint/backup 的构建和恢复工作区使用 `data_dir/state_store.rocks/.snapshot-work/stage-<UUID>/payload`，不再占用独立的系统临时盘。成功/错误时清理本次 stage；重启在数据库独占锁之后清理合法遗留 stage，保留未知名字。daemon 在节点身份锁下、监听服务前清理 `snapshots/snapshot.temp` 和未发布的 save/install 文件。已发布快照保留并继续按应用位置校验；旧版 `/tmp` 残留不自动扫描删除。

状态存储和 Raft RocksDB 操作通过有界 blocking 任务执行。请求超时/取消不表示已开始的 IO 被撤销，锁和额度一直持有到完成；快照安装结束前后续 apply 等待。关闭 listener/Raft 后再限时五秒排空存储，未完成时非零退出并在下次启动恢复。快照使用节点级逻辑预留预算，并在复制前检查磁盘余量；它不是文件系统硬配额，仍需给 WAL、compaction 和快照峰值留空间。详细边界及回归见 [快照与 IO 设计](../../../design/klog/snapshot-io.md)。

## 恢复运维

普通用户无需介入选主、日志重传与快照追赶；进程重启由外部 supervisor 负责，klog 尚未接入系统托管。成员替换、晋升意图确认、中断后的联合配置续接和灾备的数据取舍由管理员或明确授权的控制面负责，不自动清库或 bootstrap。

新增 admin 专用 `/klog/admin/recovery` 返回成员版本、joint quorum、复制进度及分级恢复建议；诊断返回 200 不表示业务可用。`klog_daemon admin --config operator.toml status` 查询状态，`promote`、`replace`、`remove-learner` 默认只输出计划，执行需要 `--apply --expected-membership V`。使用单独的管理员配置和私钥；请求超时先回读实际状态，不自动重发成员写入。配置例子、完整流程和备份约束见 [恢复运维与故障验证](../../../design/klog/recovery.md)。

## 查询预算与大状态基线

`[storage.query]` 默认限制 10000 个候选行、32 MiB 原始扫描、4 MiB JSON 响应和 1000 ms 存储查询时间，配置修改需重启。超限返回 `QUERY_BUDGET_EXCEEDED`（REST 422，非重试错误），不返回部分成功；缩小范围/页大小后再查询。Raft apply、GC 和快照操作不使用业务查询预算。

`klog_bench resource` 可生成固定种子的大状态数据，记录查询、BackupEngine 快照/恢复的耗时及 RSS/目录空间；统一入口 `--suite resource --timeout 600` 显式运行 2 万/10 万/50 万条基线，常规 `--suite all` 不运行这组。结果是本机状态库测量，不是集群性能承诺。配置、错误契约和测量边界见 [查询资源设计](../../../design/klog/query-resources.md)。

## 流式快照与恢复预算

`[storage.snapshots]` 的 `max_snapshot_bytes` 默认 2 GiB，`max_temporary_bytes` 默认 8 GiB；环境入口为 `KLOG_SNAPSHOT_MAX_BYTES`、`KLOG_SNAPSHOT_TEMPORARY_BYTES`。接收、归档、恢复候选库、退役旧库和已发布快照共享额度，文件仍有发送句柄时保留额度。`/klog/admin/capacity` 的 `snapshots` 提供当前/峰值预留。超限返回存储错误，可能触发 Raft Fatal；不自动增配或清数据。配置需重启，旧实验目录不迁移。

恢复先校验完整候选库，再原子切换 CURRENT_STATE；普通用户无需参与正常追赶和中断清理。原生引擎临时文件并非硬配额，Windows、硬断电和真实 ENOSPC 尚未实测。格式、回归与同配置资源对比见 [流式快照设计](../../../design/klog/snapshot-streaming.md)。

容量诊断的 `state.status` 为 `ready` 时才带一致的状态库采样；`busy` / `timed_out` / `error` 分别表示锁被占用、250 ms 采样等待超时及读取失败，均不伪造空状态。`snapshots`、`disk` 和 `maintenance` 独立返回，快照安装期间仍可观察空间预算。HTTP 200 表示诊断响应成功，不保证状态库采样可用。

成员变更中途退出后，先运行 `admin --config operator.toml status`；若联合配置已应用且有新旧 quorum，审查 `resume-membership` 计划，再加 `--apply --expected-membership <计划版本>`。续接保留既有目标，退出 voter 集合的节点保留为 learner，另行清理。操作边界见 [恢复运维](../../../design/klog/recovery.md)，本机交叉场景见 [成员交叉验证](../../../design/klog/membership-pressure.md)。
