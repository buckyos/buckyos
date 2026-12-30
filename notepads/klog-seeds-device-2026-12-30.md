# klog 多 seed 与实际设备位置验收（2026-12-30）

## 范围与提交

上一批持续验证门禁、场景清单和统一报告已提交到 `feature/klog`：`09968aea6 Gate klog validation with complete test inventory and unified reports`。本轮新增内容留在同一工作目录，未提交、推送或创建 PR。没有访问或占用三台测试 VM。

本轮只改测试入口、夹具、`cfg(test)` 存储暂停点与内部文档。没有新增第三方依赖、服务参数、业务协议、共享类型或生产落盘格式；生产构建不包含设备故障控制开关。`doc/zh_CN/{architecture-layers,kernel-storage,reuse-for-services}.md` 中 klog 未接入系统安装的说明仍成立，SDK 和 Jarvis cmd/plan skills 没有涉及这些测试命令，不需要联动改写。

## 多 seed 定时回归

新入口 `src/kernel/klog_daemon/tools/run_seed_regression.py` 复用统一 runner。每个 seed 执行独立模型、历史检查器负例及真实三进程业务历史；每批追加一次 retention/恢复、成员压力和缩容/替换交叉。默认三个 seed，支持显式列表或连续 seed，最多 16 个；单例与整批各有时间预算。所有轮次必须真正执行并出具匹配 seed 的回执，失败或未执行不会被后续成功覆盖。

模型同一序列对照四种后端。业务小历史用 seed 打乱操作顺序、节点及有限延迟；相同 seed 保证输入/计划可重放，不保证 OS 调度、选主和完成顺序。成功时保留模型序列和历史，失败时保留完整现场；CI 上传白名单摘要，不上传原始配置、私钥或数据库。

本机执行：

```bash
CARGO_INCREMENTAL=0 CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 \
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_seed_regression.py \
  --seeds 7 42 24301 --output src/target/klog-validation/seeds-local-20261230
```

三个 seed 各 14 项，加一次固定交叉 3 项，合计 **45 次执行全部通过**。模型 trace 的三个 SHA256 和并发请求计划的三个 SHA256 各不相同。实际子报告已再次用最终版本的严格判定器核对；本轮后加的报告元数据和 retention 夹具修复由独立回归核验，没有修改原报告。原始批次并非最后一版源码的整批重跑。

`.github/workflows/klog-regression.yml` 提供每日 02:23 UTC 和手动入口，以 UTC 日期为起始 seed 连跑四个。先跑 Python 判定回归，再跑 seed 批次，使用现有 action。文件仍在本地，没有触发 GitHub；schedule 需进入默认分支后生效。手册见 [多 seed 回归](../design/klog/seed-regression.md)。

## 实际设备故障与空间竞争

每个场景使用独占的 128 MiB 普通文件镜像，私有 mount/PID/network namespace，带唯一 UUID 的 loop/dm 映射和 ext4。控制器检查设备归属，修复后正常卸载、移除映射和释放 loop；不会填充宿主根文件系统或修改现有卷。

| 位置 | 真实 EIO 阶段 | 预留后外部进程填满阶段 | 结果 |
| --- | --- | --- | --- |
| archive | archive-sync | archive-write，已完成 64 字节 | 两项通过 |
| publish | publish-sync | publish-write，已完成 64 字节 | 两项通过 |
| receive | receive-sync | receive-write，已完成 64 字节 | 两项通过 |
| stage | stage-sync | stage-write，已完成 64 字节 | 两项通过 |
| extract | extract-sync | extract-write，已完成 64 字节 | 两项通过 |
| generation | generation-sync | 候选代已同步，pointer-create 前 | 两项通过 |

暂停点仅记录阶段和已完成字节，要求预留已成功且非零，不合成 errno。EIO 使用 dm-error，镜像内 O_DIRECT 探针和 klog 实际操作都必须遇到真实错误。竞争由另一个进程 `posix_fallocate`，直到 errno 28 且余量不超过 4096 字节；klog 自身也必须报 ENOSPC，不能只凭竞争者报错通过。

12 项均通过错误传播、purge 未越界、待应用日志保留、旧 CURRENT_STATE 不变、修复重开后的完整日志/meta revision/applied/membership 验证。随后重试恢复，检查幂等原 ID、陈旧 CAS 拒绝、purge 继续及 generation/临时工作目录清理。全部成功轮次正常卸载，dm/loop 清理完毕，未保留镜像。原有状态 SST EIO 和 ENOSPC 入口各回归一次，也通过。没有设备证明直接执行 ignored 场景得到 `not_run`、退出码 2，不能伪装成通过。

例子：

```bash
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_storage_faults.py --fault eio --location archive --run
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_storage_faults.py --fault enospc-race --location generation --run
```

**保留的失败轮次**：最初 generation 竞争点在临时指针写完、同步之前。空间确实被填满，但该文件已有分配，klog 可以合法成功；测试因未命中实际 ENOSPC 而失败。后改为候选代完整同步后、临时指针创建前，新轮次命中 ENOSPC 并通过恢复断言。原 `device-enospc-race-generation-20261230` 报告和 128 MiB 失败镜像保留，dm/loop 已解除；未把旧失败改写成通过。

设备表使用 Checkpoint 路径，不证明 BackupEngine 原生 restore 写入的每一处都受测。确定性故障矩阵继续覆盖两种模式；仍需独立补 BackupEngine 特有写入、指针/快照发布后的目录同步、间歇 EIO、VM 硬停和独立物理宿主。控制器 fsck/重挂是显式运维动作，不表示生产会自动修复介质。

## 门禁发现的四处夹具问题

首轮完整门禁为 **254 passed、1 failed、0 not_run**。失败在 retention/恢复第二轮离线窗口：另一个 Follower 的读确认超过夹具 50ms 超时，Leader 强读返回 retryable `Unavailable`（quorum 只确认自身）。清理线程直接退出，写线程原有有限重试。原始报告 `seed-device-ci-final-20261230` 和现场保留。

夹具现在只对强读中 retryable 的 Unavailable/Timeout/LeaderUnavailable 在每页 20 秒总预算内重试，记录错误与恢复次数；不重试数据不匹配、LogTrimmed、不可重试错误或本地副本检查。未完成完整前缀强读验证时，仍不得提交 retention。超时包含挂起请求和重试等待，不无限延长。

新增回归验证一次短暂不可用后恢复、错误类型/标志/强读范围限制，以及持续失败和请求挂起的预算耗尽。针对性回归 **6 项通过**；真实三轮场景完成 1273 条 ACK、133 次清理授权/收敛、三次快照追赶、三次重启及四次全副本窗口检查。此轮没有出现实际 query_retry，重试分支由受控负例/恢复序列验证，不声称复现了相同网络调度。

第二轮完整门禁为 **255 passed、1 failed、0 not_run**。在网络隔离场景的初始写入遇到 `membership_not_applied`，当时尚未开始故障注入。夹具只确认了成员列表和 Leader 可见，成员日志未必已应用。新增独立的 30 秒 readiness/write_ready 前置检查，用于初始收敛和解除隔离后；不重试或跳过隔离期间必须失败的强读，也不丢弃未知业务结果。原 `seed-device-ci-verified-20261230` 报告及现场保留，独立业务历史轮次 **6 项通过**；最终全量轮次另行留证。

第三轮完整门禁 **255 passed、1 failed、0 not_run**，前两处修复均通过。成员压力的换主阶段仍为 Candidate，内部一致 Leader 探测 5 秒超时直接 `?` 退出，使原有外层 20 秒预算未生效。现传入外层剩余预算，保持到期失败和双侧 quorum 判定；不修改 Raft 超时或生产行为。原 `seed-device-ci-complete-20261230` 保留，独立成员压力场景 **1 项通过**，最终整轮另行留证。

第四轮完整门禁 **255 passed、1 failed、0 not_run**，在 learner 恢复用例的 `learner.learners.contains(&2)` 失败。Leader 已看到 learner，节点 2 本地仍 `not_joined`，夹具却立即改目标角色为 voter 并重启；daemon 日志显示走了尚未加入节点的首次 auto-join/promote 流程。现先等待节点 2 本地 learner 配置稳定且 `local_ready`，再改变配置并重启，保留后续角色不自动改变、权限、陈旧计划和人工晋升的断言。该修复限定测试前置条件，不改变生产首次加入行为。原 `seed-device-ci-accepted-20261230` 报告保留；独立恢复运维场景 **4 项通过**。

## 检查与证据

- Python 判定回归 **111 项通过**；包含多 seed 的错误范围、空执行、回执缺失/不匹配、失败保留、设备阶段证明与真实竞争判定负例。
- GitHub workflow 规则检查 **4 项通过**，两个 YAML 均解析成功。
- Cargo fmt、Clippy 两个 klog package 的全部 targets 通过；现有警告未升级为错误。
- 最终完整本机 CI 门禁 **256 个报告项通过、0 failed、0 not_run**（255 个 Rust 用例和 1 个 Python 汇总项；Python 实际执行 111 项）。29 个 Rust target 枚举 292 个测试项，290 个有场景映射、2 个有明确同源排除理由。报告记录的 125 个源码/manifest/脚本/工作流文件摘要与最终工作目录逐项一致。
- 本轮 Rust 使用 `CARGO_INCREMENTAL=0 CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6`。本地增量编译曾发生编译器 ICE，禁用增量后编译成功，没有清理共享构建缓存。

所有运行目录均位于 `src/target/klog-validation/`。逐项报告路径、SHA256、errno、阶段、预留和完成字节及设备清理状态见 [结构化验收索引](klog-seeds-device-2026-12-30.json)。主要入口：

- `seeds-local-20261230/result.json`：45 次多 seed/固定交叉执行。
- `seed-device-parser-final-20261230/result.json`：111 项 Python。
- `cleanup-query-budget-20261230/result.json`：5 项检查器/预算回归和 1 项三轮恢复。
- `seed-device-ci-final-20261230/result.json`：初次全量失败现场。
- `seed-device-ci-verified-20261230/result.json`：第二次全量失败，网络隔离前 readiness 竞态现场。
- `history-readiness-20261230/result.json`：业务历史 readiness 修复针对性回归。
- `seed-device-ci-complete-20261230/result.json`：第三次全量失败，成员换主内部等待提前耗尽现场。
- `membership-election-budget-20261230/result.json`：成员换主预算修复针对性回归。
- `seed-device-ci-accepted-20261230/result.json`：第四次全量失败，learner 尚未本地加入时就重启的现场。
- `recovery-learner-ready-20261230/result.json`：learner 本地身份前置条件修复后的恢复运维回归。
- `seed-device-ci-local-20261230/result.json`：四处夹具修复后独立全量结果。
- `device-original-eio-regression-20261230/result.json`、`device-original-enospc-regression-20261230/result.json`：旧入口回归。
- `device-missing-proof-20261230/result.json`：缺少设备证明的 not_run 负例。

未执行 GitHub 云端 runner、完整 workspace 构建/测试、系统安装、VM 大状态/长跑或物理断电。这里只记录本机测试层证据，不能推导上述层级已通过。
