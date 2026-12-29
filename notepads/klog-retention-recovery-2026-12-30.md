# klog retention / GC 与快照恢复交叉验证记录

## 提交和范围

已按用户指示把上一轮快照构建隔离、分阶段计时、回归及相关记录提交到 `feature/klog`：`8f41ae31e44a45df59359e11ff413bb93b3155ba`（Isolate snapshot materialization from state mutations）。没有推送或创建 PR。

本轮新增改动保留在工作区：独立模型的三轮 TTL 清理/恢复、真实本机三 daemon 的持续写/消费/retention＋Follower 快照追赶/SIGKILL 重启、停机后原始 RocksDB 核验、有界资源判定和手动清理型 soak。没有访问专用测试 VM 或运行真实 TTL 长任务。

实现入口是 `src/kernel/klog_daemon/tests/{retention_recovery,state_model}.rs`、`tests/common/cleanup.rs`，以及 `validation.toml`、`tools/run_validation.py`、`tools/tests/test_validation.py`。执行及边界见 [手册](../design/klog/retention-recovery.md)。

## 本机验证

- `/tmp/klog-cleanup-third/result.json`：8 个所选执行单元通过。其中两个状态模型 Rust 用例通过，新增用例在 Memory 和 RocksDB 三种快照模式下分别跨三轮 TTL，恢复 GC 与 retention 双重积压的快照，重开后回放尾部。另含检查器、三进程场景和 Python 工具回归。
- `/tmp/klog-cleanup-final/result.json`：最终 11 个执行单元通过，失败/未执行均为 0。包含 10 个 Rust 用例（3 个容量/低盘/切主续跑、2 个快照 IO、4 个清理判定负例/参数检查、1 个三进程恢复）及一组 70 项 Python 回归。与上面的两个状态模型合计 12 个不同的相关 Rust 用例，不能把重复执行累加成覆盖量。
- 最终三进程场景：初始造数后约 34.13 秒，三轮离线越过 purge 后快照追赶及再次重启。总确认新写 1276 条，验证后清理 1212 条，三个节点分别重开后只剩同样的 64 条完整记录。retained_through=1218，ID 存在合法空洞，不能用水位数值当作已删条数。
- 恢复区间实际确认写 60 次、完成清理 56 条；再次重启区间实际确认写 21 次、完成清理 26 条。恢复结束后完成的操作不计入这些区间。
- 三个副本最终去重索引各 1276 项。短测未超过 TTL，`gc_removed=0` 符合预期，不能视为真实 GC 长跑通过。三份库 `.snapshot-work` 均为空、generation 均为 1。
- 四个阶段样本中，node 1/2/3 的 RSS 采样最大值分别约 75.34 / 42.83 / 53.03 MiB；数据目录物理分配采样最大值约 3.55 / 1.79 / 4.33 MiB。此次没有预热后的长时间样本，不证明长期平台化，也不能与 50 万条 VM 负载直接比较。
- `cargo fmt --manifest-path src/Cargo.toml -p klog -p klog_daemon -- --check` 和 `git diff --check` 通过。`CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 cargo clippy --offline --manifest-path src/Cargo.toml -p klog -p klog_daemon --all-targets` 退出 0；仍有仓库原有的 manifest、生产代码和公共夹具 warning，本轮新增源码未引入独立 warning。日志为 `/tmp/klog-cleanup-final-clippy.log`、`/tmp/klog-cleanup-fmt.log`。

开发中的 `/tmp/klog-cleanup-second` 因测试引用的 `KLogQuery` 模块路径错误构建失败，Rust 项标为未执行，现场保留。修正到 `state_store::KLogQuery` 后的第三轮及最终轮通过，未抹掉失败记录。第一轮短回归在 `/tmp/klog-cleanup-first`，不替代最终停机重开及资源判定的证据。

## 判定和交付边界

成功报告/历史通过白名单保存到逐例 `diagnostics/`，数据库和凭据仍按既有成功清理规则删除；失败保留 `state/`。统一入口拒绝缺少报告/历史、恢复轮数不足、没有并发写或清理、scope 不符、真实 TTL 未观察到 GC、资源/重开副本缺失。检查器负例包含数据缺失/变异/复活、水位错误、清理计数回退、资源增长、缺少副本、NaN 时长等。

手动清理型 soak 支持参数化时长，最短 660 秒；默认 900 秒、10 次/秒、保留 256 条。`soak` 独立层默认不执行，普通 Cargo 和 all/cluster 套件不会启动。实际小时级/跨 VM 清理验收、资源趋势与真实业务消费者安全水位仍未执行；本轮不包含全 workspace Cargo、全系统构建、macOS/Windows 运行或系统部署。

没有修改服务代码、协议、共享类型、持久格式、SDK、第三方依赖或系统安装/调度配置。已检查 `doc/zh_CN/architecture-layers.md`、`kernel-storage.md`、`reuse-for-services.md`：klog 仍未接入系统，原说明有效。此次测试专用入口不属于系统/Agent CLI，`buckyos_admin` 等分发手册无需改动。内部验证、覆盖审查和长跑文档在同一工作区更新。
