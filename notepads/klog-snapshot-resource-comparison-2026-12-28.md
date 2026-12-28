# klog 流式快照、恢复与空间预算：验证和资源对比

上一批查询预算与资源基线已提交为 `8979ab672`。本批继续在 feature/klog 开发，未提交、未推送、未提 PR，未部署或改动正在运行的系统。

实现入口和协议/布局边界见 [流式快照设计](../design/klog/snapshot-streaming.md)。没有新依赖；复用 RocksDB、fs2、sha2、Tokio 和现有存储锁。普通 apply 保留 WriteBatch，原生快照恢复改为完整候选 generation 校验和 CURRENT_STATE 原子切换。

## 同配置比较

AMD Ryzen 7 5800X、约 47 GiB RAM、工作目录数据盘 `/dev/sdb`；debug、同步写、BackupEngine、1 KiB 独立随机 ASCII 内容、1000 个 meta、seed=1、每类查询 5 次。两轮均为本机 warm-cache 单次测量，不是生产 SLO。上一轮基线源码 SHA 和提交前仅调整帮助文案/单测路径的说明已留档，比较的是测量逻辑相同的运行结果。

表中为上一轮 → 本轮。VmHWM 是操作系统记录的整个进程峰值；分配块按 inode 去重，目录与阶段指标为 100 ms 采样下界。

| 日志条数 | VmHWM MiB | 构建秒 | 恢复秒 | 分配块峰值 MiB |
| ---: | ---: | ---: | ---: | ---: |
| 20,000 | 150.5 → 77.0 | 1.16 → 0.47 | 1.39 → 0.92 | 91.3 → 91.3 |
| 100,000 | 544.1 → 109.6 | 5.01 → 1.90 | 6.47 → 4.80 | 438.2 → 438.1 |
| 500,000 | 2311.4 → 118.0 | 22.94 → 8.51 | 31.60 → 22.15 | 2172.3 → 2171.8 |

50 万条 VmHWM 降低约 94.9%；本轮构建/恢复阶段采样 RSS 分别为 114.7/117.8 MiB。去掉了原生模式全量 Vec payload 和整库 WriteBatch，内存峰值随规模的放大显著减少。磁盘分配峰值基本持平，不能宣称降低了恢复磁盘需求。

| 条数 | source 峰值预留 MiB | target 峰值预留 MiB | `.snapshot-work` 逻辑峰值 MiB | 候选 generation 逻辑峰值 MiB |
| ---: | ---: | ---: | ---: | ---: |
| 20,000 | 91.4 | 132.3 | 45.5 | 22.8 |
| 100,000 | 288.8 | 392.3 | 218.8 | 109.5 |
| 500,000 | 1135.5 | 1692.3 | 1085.5 | 542.9 |

各档均逐条比较全部日志、逐 key 比较 1000 个 meta，并验证 next_log_id。source/target 完成后预留为 0，无样本错误；预算峰值均低于默认 8 GiB。预留包含保守余量，不能当成实际磁盘写入量。源/目标为两个独立状态库预算池；真实 daemon 的共享池另有三节点回归。各列峰值未必同时发生，不应相加形成峰值结论。

旧 `.snapshot-work` 字段继续只计该路径；候选 generation 在独立目录，因此新增字段单独采样。基线仍不含外层 SnapshotManager、Raft 网络/日志或业务去重播种，不能直接换算成整个集群的内存/盘配额。

## 验证证据

- 完整入口：`src/target/klog-validation/snapshot-stream-final/result.json`，202 记录通过、0 失败、0 未执行；Rust 199 项（库 120、daemon 31、benchmark 5、集成 43），Python 集合 1 项（15 个回归），正常/故障压测 2 项。
- 新增声明顺序整理后补跑库测试：120/120，日志 `/tmp/klog-stream-lib-final.log`。`cargo fmt --check`、`git diff --check` 和 all-target Clippy 完成，Clippy 仍有既有类别的 large-error 等告警，未使用 `-D warnings`；日志 `/tmp/klog-stream-clippy-final.log`。
- 原子性：真实子进程在候选同步后、指针 rename 后、目录同步后直接退出；重启校验旧/新完整状态、清理未发布 generation，不观察半恢复状态。
- 生命周期：损坏/重复/越界归档、接收 seek/写边界、共享预算耗尽、延迟阻塞写取消、发送句柄延迟释放、相同快照重复发布、目录锁、缺失/未知布局以及内部索引/元数据校验。
- 真实三节点：16 MiB 单份、64 MiB 总预算，Follower 越过 purge 后快照追赶、未完成 generation 和暂存清理、幂等结果保留，以及 capacity 的预算配置/峰值断言。
- 三档基线：`src/target/klog-validation/snapshot-resource-final/result.json`，3/3 通过。机器可读摘要及原始报告路径：[新基线 JSON](klog-snapshot-resource-baseline-2026-12-28.json)；[上一轮 JSON](klog-resource-baseline-2026-12-28.json)。通过后的大数据库按 runner 规则清理，报告保留。

## 联动和剩余边界

快照格式为独立版本 5，状态目录布局为 1；Raft envelope/逻辑 state schema 仍为 4，identity 为 1。已更新 readers.toml 的未发布例外、模块 readme、内部持久/快照/查询/容量/恢复/验证文档和 TODO。旧实验格式拒绝读取，不自动清空或迁移。

检查 doc/zh_CN/architecture-layers.md、reuse-for-services.md、kernel-storage.md：它们仅描述 klog 独立、未安装且不承担 system-config 冷启动，仍准确，无需修改。buckyos-api、WebSDK、前端和 cmd_skills 没有本次快照/容量接口的消费入口；不新增服务或接入构建/scheduler/rootfs。

原生 backup/restore/flush 的内部增长只能预估并事后检查；这是节点逻辑预留总预算，不是文件系统硬配额或 RSS 上限。额度错误可能经 OpenRaft 触发 Fatal，持续不足需要管理员调整配置或容量。Memory/Enumerate 仅用于小状态测试，生产路径为 BackupEngine。

未执行完整 workspace cargo test、buckyos-build.py、已安装 Zone DV、跨 OOD、Windows/macOS、真实 ENOSPC、硬件断电或长期容量演练。当前仍持有一致性 mutation 锁，未做短锁优化；下一阶段应测量该锁下的写入等待并做隔离磁盘故障演练，再决定进一步优化。
