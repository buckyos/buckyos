# retention、GC 与快照恢复交叉验证

本组场景只启动本机临时三进程集群，不访问专用 VM、PVE 或已安装的 Zone。增长型 `vm-soak` 保持原有契约；这里新增明确推进消费水位的清理场景。生产去重 TTL 仍为 300000 毫秒，没有测试专用的服务时钟或 TTL 开关。

## 三层证据

| 入口 | 实际验证 | 边界 |
| --- | --- | --- |
| `unit-state-model` 中 `cleanup_model_restores_pending_gc_and_retention_across_ttl_epochs` | 独立模型对照 Memory、RocksDB Enumerate / Checkpoint / BackupEngine；三轮 TTL；GC 和 retention 同时积压的快照、尾部重放、磁盘重开 | 状态机请求携带受控逻辑时间；不是网络长跑或真实时钟测试 |
| `cluster-retention-recovery` | 真实三 daemon 持续写入、消费和 retention；三轮 Follower 离线越过 purge、快照追赶、SIGKILL 重启；全部节点读回、TTL 内重试、停机重开、资源检查 | 快速回归不会等待五分钟；不得把 `gc_removed=0` 解释为真实 GC 已覆盖 |
| `local-cleanup-soak`（手动） | 与快速回归相同，并持续指定时间、至少跨两个真实 TTL，必须观察到真实 GC | 当前只支持 Linux 本机；未替代跨 VM 或物理故障域验收 |

模型先对每轮 320 条旧日志授权清理，经过一个批次后，在 TTL 精确边界重试已清理请求，必须返回旧 ID 且不重新插入。超过 TTL 后再执行一个维护批次，此时两类积压都非空，保存快照；源端继续追加 32 条新日志、清理、过期重试和 meta CAS。Follower 安装捕获的状态、重开、按原日志位置重放尾部、再次重开，逐步对照全部日志、索引查询、meta/revision、applied、复制时钟及清理计数。每轮最后必须只有 65 条存活日志、33 个有效去重项、没有过期和 retention 积压。固定用例重复执行可复现操作序列，不能保证相同 OS 调度；`cleanup-model-trace.json` 保存完成阶段的动作，可用既有 `KLOG_MODEL_REPLAY` 入口复核状态契约。

## 消费、恢复和判定

写线程使用唯一 request ID，保存实际请求与 ACK；传输超时等已有瞬态错误只允许在 20 秒内重试同一请求，不能丢掉未知结果继续发下一条。内存账本最多 4096 条未清理记录，单例最多约 20 万次新写。速率是上限，慢请求不会补发错过的 tick。

独立消费线程对准备清理的完整前缀做强读逐字段验证；每页仅对标记 retryable 的 Unavailable/Timeout/LeaderUnavailable 在 20 秒总预算内重试，记录 `query_retry` / `query_recovered` 及请求边界。超时、不可重试错误或返回数据不匹配均失败，本地副本检查不套用重试。只有完整强读验证成功，随后才用 `expected_target` 提交 retention；每次最多授权 256 条，保留 `keep` 条未消费尾部。维护每轮最多执行一个 128 条批次。先记录已消费 ID 和授权水位，再等 `retained_through` 追上目标，超出目标或 20 秒内不收敛即失败。仅在全副本检查窗口短暂停止新的 retention 授权，写入继续运行。

每轮离线期间至少新增 256 条 ACK；Leader 的 purge 必须严格越过离线 Follower 的 applied，再重启 Follower。它必须达到目标 applied，且 snapshot 高于离线 applied，因此不能用仍可回放日志的恢复冒充快照追赶。随后再次 SIGKILL/重启该 Follower，持续写和清理线程继续运行。每轮记录实际完成的写和清理数；整例必须在恢复、再次重启两类区间里都观察到 ACK 和清理进展，低速率下允许单个短区间没有完成事件，但不能整类缺失。区间在恢复完成时结束，不把之后的写入算入重叠证据。

每轮所有副本通过本地读核对固定上界内的全部存活日志，逐字段检查 ID、时间、node、request ID、level、source、attrs、message；同时核对 source/level 索引、Trimmed 边界、保护 meta 的值及 revision。预期来自客户端实际记录，允许合法 ID 空洞。检查已清理请求在 TTL 内重试仍返回原 ID。清理计数必须匹配已验证消费数且跨重启不能倒退。

停负载后要求只剩 `keep` 条日志，retention 与过期请求积压都收敛。三个节点正常退出后，检查 `.snapshot-work` 为空、generation 只剩一个，再打开各自 RocksDB **原始查询**核对全部存活记录，避免只靠查询层裁剪掩盖已删数据复活；同时枚举去重索引的有界前缀，数量不能超过 `min(总新写数, rate × 301 + 4096)`。正常最终退出与此前 SIGKILL 恢复分别留证。

## 资源判定

每轮和结束时记录三个节点的 RSS、数据目录逻辑大小与按 inode 去重的物理分配、capacity、快照当前/峰值预留。初始测试保护线为单 daemon RSS 768 MiB、数据目录物理分配 512 MiB、单快照 16 MiB、临时总预留 64 MiB；预留不得越过配置。

资源报告给出每节点首末差值和采样最大值。首个样本至少经过一个 TTL 后的样本作为预热基线，此后 RSS 增长不得超过 256 MiB、物理分配增长不得超过 128 MiB。快速回归没有预热基线，应查看 `post_warmup_observed_ms`，不能宣称长期稳定。清理计数不能倒退、结束后的存活数量/去重数量及临时文件必须有界。这些是小负载夹具保护线，后续应按真实规模基线调整，不是生产 SLO。

RSS/磁盘是阶段样本，可能漏掉瞬时峰值；快照预留峰值由服务记录。RocksDB 的 WAL、SST/compaction 与缓存会滞后释放，不要求每次逻辑删除后磁盘立即变小。达到时长、窗口检查通过，也不等价于证明任意时长下内存平台化；需要结合报告时间跨度和资源趋势分析。

## 执行

仓库根目录，输出目录必须尚不存在。先做短回归：

```bash
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 \
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py \
  --scenario unit-cleanup-oracle --scenario unit-state-model \
  --scenario cluster-retention-recovery --timeout 240
```

手动运行 15 分钟或一小时清理型 soak：

```bash
KLOG_CLEANUP_SECONDS=900 KLOG_CLEANUP_RATE=10 KLOG_CLEANUP_KEEP=256 \
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 \
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py \
  --scenario local-cleanup-soak --timeout 1500

KLOG_CLEANUP_SECONDS=3600 KLOG_CLEANUP_RATE=10 KLOG_CLEANUP_KEEP=256 \
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 \
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py \
  --scenario local-cleanup-soak --timeout 4200
```

参数范围：seconds 660～86400，rate 1～50，keep 64～1024，且 seconds × rate 不超过 200000。24 小时可选 rate=2。时长从初始造数结束后开始，至少做三轮恢复，在完整恢复轮次结束时判断是否达到时长；较低 rate 一轮离线至少需要 `256 / rate` 秒，外层 timeout 建议额外留 600 秒（包含启动、校验、收尾）。有效时长不足、未观察到 GC、无并发写/清理证据、缺少副本或资源/历史报告都不能通过。

`local-cleanup-soak` 属于单独的 `soak` 层，标记 manual/ignored；普通 Cargo、`--suite all` 和 `--suite cluster` 不会启动它。需显式 `--scenario local-cleanup-soak` 或 `--suite soak`。建议在本机磁盘目录使用默认输出路径，避免放入容量有限的 `/tmp`；给测试及留证预留至少 4 GiB 空间和 3 GiB 内存，此为保护线上限估算，不是自动资源准入。

统一入口成功时保留 `cleanup-report.json`、`cleanup-history.jsonl`、`cleanup-model-trace.json` 和 daemon 诊断日志到每例 `diagnostics/`，清理测试数据库和凭据。报告会再次校验恢复轮数、消费总量、TTL 覆盖范围、重叠清理、三个副本重开和资源证据。失败仍保留完整 `state/`，不被重跑覆盖；测试私钥不可随原始失败现场公开上传。`cleanup-history.jsonl` 包含请求、ACK/未知结果、消费授权、收敛、恢复区间和最终状态，没有认证头或私钥。

后续跨 VM 清理型 soak、真实业务消费者的安全水位、清理叠加切主或成员变化仍需单独安排；本组不改变系统发布、业务 SDK、存储格式或服务配置契约。

## 对应实现

- `src/kernel/klog_daemon/tests/retention_recovery.rs`
- `src/kernel/klog_daemon/tests/common/cleanup.rs`
- `src/kernel/klog_daemon/tests/state_model.rs`、`tests/common/reference.rs`
- `src/kernel/klog_daemon/validation.toml`
- `src/kernel/klog_daemon/tools/run_validation.py`、`tools/tests/test_validation.py`
