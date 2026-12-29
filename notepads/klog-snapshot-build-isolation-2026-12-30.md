# klog 快照构建 mutation 隔离与本机验证

## 范围与实现

基于 `feature/klog` 的 `2f88ca3e3` 开发。本批源码、测试和文档尚未提交，没有推送或 PR，没有访问专用 VM 或重跑跨 VM/小时负载。上一轮失败诊断继续保留在 klog-soak-review-2026-12-30.md。

50 万造数失败曾出现内层快照构建持锁约 32 秒。现在 Checkpoint/BackupEngine 在 mutation 内捕获元数据和原生 checkpoint，释放锁后再进行 BackupEngine、归档复制/摘要和 fsync。BackupEngine 只读打开固定 checkpoint，不读取继续变化的活动数据库。Memory/Enumerate 保留原有小状态锁内生成路径。

独立构建额度覆盖两阶段，取消已派发操作不会提前释放额度；关机排空等待物化结束。准备态持有 checkpoint、源 generation、STATE_LOCK 和预算，原生备份完成后释放 checkpoint，再构建归档。安装的生命周期锁、installation 锁、候选库关闭/fsync、CURRENT_STATE 切换和 purge 持久化屏障保持原有顺序。

构建日志增加 checkpoint、capture、backup、archive、sync、materialize、publish、cleanup。capture 单独记录构建排队、mutation 等待、blocking 派发等待及 mutation_hold_ms；materialize 的 total_ms 只到内层 payload，不能当成持锁时间或完整外层发布耗时。

入口：

- `src/kernel/klog/src/state_store/store.rs`：两阶段 backend 契约、构建额度、持锁释放与取消/关机。
- `src/kernel/klog/src/state_store/rocksdb.rs`、`rocksdb/generation.rs`：固定视图、只读备份、预算与引用生命周期。
- `src/kernel/klog/src/state_machine/machine.rs`：外层发布/清理计时。
- `src/kernel/klog/src/test/state_machine_safety.rs`、`state_store/rocksdb/generation.rs`：5 项新增确定性回归。
- `src/kernel/klog_daemon/tests/snapshot_io.rs`、`tests/common/mod.rs`：真实三节点追赶的计时断言、按场景启用 INFO 与普通 Cargo 日志清理。

不改变 RPC、持久 schema、快照格式、配置、身份或第三方依赖。内部 backend trait 新增准备阶段；已核对全部实现。中文正式文档中 klog 仍是未集成/不随系统安装的组件，本次不改变这些描述；SDK/前后端、scheduler/rootfs 和内置 cmd_skills 无对应新接口，未修改。内部快照设计、验证目录、覆盖进展及现有场景断言已同步。

## 验证结果与首次失败

所有入口只运行本机。Cargo 使用 `CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6`、离线依赖；统一 runner 使用 `uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py`。

1. 首轮选择 unit-library、cluster-snapshot-io、unit-state-model、unit-history-checker、cluster-business-history：147 个 Rust 用例，146 通过、1 失败、0 未执行。失败仅为新增 INFO 计时断言；测试夹具原来固定 RUST_LOG=warn，真实追赶/恢复业务断言已经完成。原始失败、日志及数据库未删除。
2. 让该场景在每个节点重启时显式启用 INFO，其他场景仍沿用 WARN。再选择 unit-library 与 cluster-snapshot-io，`--case '*snapshot*'`：35/35 通过、0 未执行。包含全部 5 个新增回归以及真实三节点快照追赶和 HTTP 分块限制。按 scenario/name 去重合并两轮证据，147 个不同 Rust 用例都取得通过记录；这不是又执行了一轮完整 147 项。
3. 普通 Cargo、不设置现场保留开关，单独执行三节点追赶：1/1 通过，并检查独立 TMPDIR 中没有遗留 daemon.log。由此验证新增日志检查不依赖统一 runner 的保留模式。
4. resource-20000：1/1 通过，20000 条日志和 1000 个 meta 逐项恢复一致，next_log_id=20001，source/target 剩余预留均为 0，采样无错误。
5. 修改文件的 rustfmt --check、git diff --check 通过；`cargo clippy --offline -p klog -p klog_daemon --all-targets` 完成，保留仓库已有 warning，本批引入的两项测试 warning 已修正。

5 项新增用例覆盖真实 Checkpoint/BackupEngine，包含未同步 memtable 的捕获：

- 暂停锁外物化，仍可完成 append/CAS、两批去重 GC、retention 清理和 membership 变更。恢复后逐项验证旧水位、pending retention、meta revision、next_log_id、索引和去重；补放相同尾部后与源状态一致。
- 取消构建等待方后，下一次构建与 IO 排空继续等待，业务写仍可完成；资源在后台结束/结果丢弃后释放。
- 捕获后耗尽剩余预算，备份/归档失败不回滚并发已提交写、不破坏已发布快照，不遗留工作区或预算。
- 已取消等待方的构建与后续安装仍按生命周期串行，最终归档及状态属于新安装，旧构建不能晚到覆盖。
- 准备态跨低层 generation 切换仍固定旧状态，退役代和根锁保持到执行/丢弃，最后释放后可以重开完整新状态。

小型三节点场景记录 19 次捕获，mutation_hold_ms 为 3～21 ms。这里最多 65 条业务日志，不能外推为 50 万规模持锁上限；其意义是验证计时口径和实际路径已生效。

## 2 万条资源参照

与历史同配置 resource-20000 参照：debug、同步写、BackupEngine、1 KiB 独立 ASCII payload、1000 meta、seed=1、每类查询 5 次、同台本机。历史结果来自 klog-snapshot-resource-baseline-2026-12-28.json；中间还有其他实现改动，宿主负载与缓存也未控制，不是隔离单一变量的性能 A/B。

| 指标 | 历史参照 | 本次 |
| --- | ---: | ---: |
| 完整内层构建 | 470 ms | 629 ms |
| 恢复 | 916 ms | 1346 ms |
| 报告的进程 VmHWM | 77.0 MiB | 74.8 MiB |
| source 峰值预留 | 91.4 MiB | 64.5 MiB |
| target 峰值预留 | 132.3 MiB | 132.3 MiB |
| 全阶段按 inode 去重分配块采样峰值 | 91.3 MiB | 91.3 MiB |

本次没有宣称构建总耗时更快；目标是把耗时阶段与业务 mutation 分离。source 预留受捕获后缩减到实际字节影响，不能解释为同等物理磁盘节省。资源基线不包含外层 SnapshotManager、Raft 网络/日志或并发业务；100 ms 采样为下界，不能拿它认证 VM 配额。

## 留证与后续

产物均位于 `src/target/klog-validation/`：

- `snapshot-lock-regression-20261230/result.json`：保留的首轮 146 通过/1 失败。
- `snapshot-lock-final-20261230/result.json`：计时修正后的 35 项快照复测，附真实 daemon 阶段日志。
- `snapshot-lock-direct-20261230/result.json`：普通 Cargo 与临时日志清理检查。
- `snapshot-lock-resource-20261230/result.json`：2 万条资源报告与全量验证。
- `snapshot-lock-review-20261230/summary.json`、`clippy.log`：去重证据、资源参照与静态检查输出；不改写任何原始报告。

完整 workspace 测试、系统打包/部署、Windows/macOS、跨 VM 50 万追赶和小时长跑本轮未执行。klog 不在正式构建清单中；已验证两个 package 的全部目标可以编译和 clippy。

checkpoint 的 memtable flush、控制文件和文件系统操作仍在锁内，没有硬延迟保证。后续操作者先完成 50 万造数/追赶，再执行实际 1 小时持续阶段，关注 capture 的 mutation_hold_ms、锁等待、backup/archive/sync/publish 成本，以及业务含重试的总延迟和 guest 可用内存。锁外归档仍会竞争 CPU/磁盘，需与锁阻塞分别分析；未放宽 RPC 超时或验收条件。
