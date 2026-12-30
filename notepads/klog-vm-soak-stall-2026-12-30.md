# klog 长跑造数阶段超时诊断

## 提交与范围

按授权将上一批成员变化与控制面压力交叉测试、联合配置续接修复提交为 `7385d599e Resume interrupted joint membership under control-plane pressure`，分支 `feature/klog`。提交前核对上一轮测试记录与源码摘要，并通过 fmt/clippy。没有推送或创建 PR。

本轮读取用户提供的 `src/target/klog-validation/vm-3ae5d57256fd/result.json` 及其保留现场，随后只在本机复现和修复。没有连接、部署、重启或修改三台 VM/PVE，没有新开 50 万或小时级任务。诊断修复留在工作区，尚未提交。结构化证据见 [摘要 JSON](klog-vm-soak-stall-2026-12-30.json)；原始报告和失败现场未改动。

## 结论与运行边界

本次真实失败是 `append retry deadline expired with an unconfirmed outcome`，不是二进制校验失败。三个 VM 均通过本轮 expected/actual 摘要比对。报告记录基线提交 `753024a7af68bcb1fa131c72114c7cd83f8c6c9e`，已包含上一批快照捕获/物化隔离。

用例运行 3197.879 秒，约 53.3 分钟；配置是 50 万条种子、3600 秒持续阶段、每秒最多 10 次。实际还在 `offline_write` 造数阶段，确认到序号 352630，352631–352634 已发出但结果未确认。没有进入 Follower 恢复、最终全历史校验或持续负载阶段；`acknowledged_entries_verified=0` 表示最终校验未执行，不能解释成没有确认写入，更不能宣称已确认数据丢失或全部恢复。

Leader 是 node 1；node 2 按计划只隔离了 Raft 通信，其进程仍运行；node 3 为健康多数派的另一个副本。node 2 连接拒绝是故障注入的预期现象。报告显示场景收尾释放了 run owner，三台 VM 的 APT timer 均恢复原状态；本轮没有现场重查当前运行状态。

## 故障时间线与原因

下表为 2026-12-29 UTC，来自 node 1 的最后一次构建（水位 365008）。daemon 日志本身只写时分秒，日期结合资源样本 Unix 时间和本次运行确定。

| 时间/阶段 | 观测 |
| --- | --- |
| 19:49:24 | 最后一次及时复用旧快照，水位 360008 |
| 19:49:28 capture | checkpoint 2450 ms，mutation 持有 2452 ms；slot/mutation/dispatch 等待均为 0 |
| 19:49:33 backup | 4529 ms |
| 19:50:07 archive | 34245 ms |
| 19:50:08 sync/materialize | sync 570 ms；锁外物化 39374 ms；manager 总计 41827 ms |
| 19:50:08 publish/cleanup | 发布 700 ms；清理 4 ms；此后才再次记录复用快照 |

同一窗口中 append 多次收到服务端 408，另有客户端等待超时，最终超出业务的 30 秒确认预算。node 3 同期构建 capture 1685 ms、物化 11330 ms、外层发布 14798 ms。此前 mutation 隔离确实将长物化移到了锁外，本轮发现另一条阻塞链：

1. `build_snapshot` 在整个制作、发布、清理期间持有 `snapshot_operation`。
2. `get_current_snapshot` 原先也先取得这把锁，才能复用旧归档。
3. 当前 OpenRaft 0.9.26 的状态机 worker 在同一个串行队列中 await GetSnapshot 和执行 Apply；构建则在独立任务中运行。
4. 离线 Follower 的取快照请求排到 worker 后，等待构建完成，连带挡住后续 apply。业务网络处理与心跳可以继续，写入却无法及时得到确认。

本机增加真实 OpenRaft＋RocksDB 日志/状态组合的可控暂停测试：已有快照后暂停下一轮物化，从 Raft API 取旧快照并继续提交 CAS。旧代码稳定失败于“GetSnapshot 阻塞串行 worker”，日志 `/tmp/klog-soak-worker-repro-2.log`。修复后同一测试在构建尚未放行时成功，旧快照内容仍是原边界，新快照仍是捕获边界；追加 CAS 只进入活动状态。原回归直接调用状态机 apply，未经过这个 worker 队列，所以没有暴露该问题。

磁盘/宿主为何在这一轮出现长 IO 尚未确定。资源采样最大间隔约 14 秒，提示存在运行或 IO 调度停顿，但没有足够证据归因于某个 PVE 存储设备、宿主负载或文件系统配置；本轮没有检查或调整这些环境。

## 资源核对

来自本轮保存的资源采样，不是当前 VM 状态；采样间隔存在空档，峰值不构成连续监测保证。

| 节点 | 进程 RSS 峰值 | 最低 MemAvailable | 数据卷最低可用 | 快照临时逻辑字节峰值 |
| --- | ---: | ---: | ---: | ---: |
| 1 | 390.4 MiB | 1119.5 MiB | 22.5 GiB | 857.4 MiB |
| 2 | 45.8 MiB | 1559.0 MiB | 26.8 GiB | 0 |
| 3 | 336.3 MiB | 1174.1 MiB | 23.4 GiB | 857.7 MiB |

采样没有触发 RSS 1536 MiB、MemAvailable 256 MiB 或卷余量 1 GiB 的运行停止阈值。保留的日志未发现 Fatal、OOM、ENOSPC 或存储 IO 错误；故障后的 SIGTERM 来自测试收尾。因此没有证据把这次失败归因于 2 GiB 内存耗尽，也没有依据仅靠加内存或放宽超时处理。

## 本轮修复

- 状态机保留一份已验证、已持久发布快照的元数据和文件引用缓存，不复制正文。普通读取无需等待构建生命周期锁或 SnapshotManager 的长文件 IO 额度。
- 每次独立打开文件，避免复制文件描述符造成读位置共享。blocking 打开任务自己持有 guard；调用方取消不提前释放路径/空间额度。替换缓存后旧发送者仍持有文件，最后引用释放才删除。
- 读取仍受 installation 读锁、applied 上界和启动恢复下界约束。安装独占锁直到数据库与文件发布完成；取消安装等待方不能让读取返回旧缓存。缓存缺失/恢复下界不满足时保留串行重建路径；读取失败保留持久屏障错误通知。
- `Reusing current snapshot` 事件名保持兼容既有测试统计，缓存命中追加 `source=published` 与 `elapsed_ms`。原 checkpoint/capture/materialize/publish 计时继续保留。
- 测试入口从 `KLOG_VM_RESULT.error` 提取具体失败原因。真实旧日志回读现在直接得到 append 确认超时；损坏报告仍判失败，不接受嵌入的成功状态覆盖 harness 失败。
- 大状态 append 超时写入 `deadline_expired` 事实，并记录 phase/sequence/attempt/最近错误及未知结果。30 秒业务预算和失败判定保持不变。

不改依赖、协议、共享类型、持久格式、安装入口或生产配置。已检查中文公开文档与 cmd_skills：当前对 klog 的说明仅为未接入的独立组件，本轮不改变该边界，无需更新其接口手册；内部快照、验证、长跑和覆盖文档同步更新。

## 验证与后续

初轮完整库测试 134 项通过，Python 工具 73 项通过，本机集成及 VM 历史判定单测 14 项通过。初轮 fixture 将 BackupEngine 快照送给 Memory 后端，产生格式拒绝；修正为支持该归档的 RocksDB 接收端后通过，失败日志保留。它与旧代码已复现的队列超时是两个独立结果。

扩展回归曾暴露两个成员压力夹具问题，失败记录保留：

- `src/target/klog-validation/soak-snapshot-read-isolation-final/result.json` 为 13 passed / 1 failed。失败例中 Leader 已持有未提交 joint 59，存活 Follower 仍在旧配置 10；150–300 ms 选举窗口下先发生了非预期切主，指定的 Follower 重启断点未到达。夹具现等待所有副本复制基线，并先核对存活 Follower 的 joint 版本，再执行拒绝探测和重启；测试选举改为 1–2 秒、心跳 100 ms，不修改产品默认值。
- `src/target/klog-validation/soak-snapshot-membership-timing-1/result.json` 拒绝了未观察到真实接收重叠的执行。此前保存的 applied=41 已过时；节点停机前实际应用到 57，重启自行重建水位 57 的快照，被误当成从新 Leader 接收，从而提前取消限速。现以停机后才提出的 joint 日志位置为接收门槛；本地旧状态重建不可能达到这个位置，仍要求确实观察到接收文件、空间预留以及三路压力增长。

最终分项验证：

- klog 库：134 passed / 0 failed / 0 ignored，包含真实 worker、取消安装、文件 IO 额度及退役预算回归。
- Python 工具：73 项通过；同时用更新后的判定器读取本次真实 VM 失败日志，具体原因正确呈现。
- 重启、快照 HTTP/追赶、retention 恢复、大状态历史与 soak 参数判定：上述 `soak-snapshot-read-isolation-final` 中对应的 13 项通过。该轮整体仍记录为 failed，不覆盖或重新标记。
- 成员压力及 quorum 单测：`src/target/klog-validation/soak-snapshot-membership-boundary-1/result.json` 和 `soak-snapshot-membership-boundary-2/result.json` 各 2 项通过；组合场景分别 56.061 / 53.887 秒，两轮都核对 97 条确认记录、接收重叠和五节点资源释放。两个报告的源码摘要与最终代码一致；前一轮 13 项通过记录的源码差异仅是这次随后修复的两份成员夹具文件。
- `cargo fmt --check`、两个 package 的 `cargo clippy --all-targets --offline`、`git diff --check` 通过。clippy 仍有既有告警，新私有 helper 沿用 StorageResult 也产生同类 `result_large_err` 提示；未为本次工作改动统一错误类型。

库、脚本、clippy 及修复前确定性复现日志另存于 `src/target/klog-validation/soak-snapshot-membership-boundary-2/checks/`，不依赖 `/tmp` 长期保留。上述本机分项结果不替代原 VM 失败报告。

完整跨 VM 50 万追赶、1 小时长跑、Windows 和整仓构建尚未执行。慢盘下 checkpoint 捕获、实际打开文件、安装与共享磁盘竞争仍可能产生延迟，不能把本机锁隔离回归当作大规模延迟验收。操作者下轮应按 `design/klog/scale-soak.md` 重新构建并 prepare 同步二进制，再执行新目录中的 50 万验收/长跑；不能直接复用本次旧二进制，也不能用补跑成功改写原失败报告。
