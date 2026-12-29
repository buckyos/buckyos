# klog 跨 VM 2 万条大状态基线

本轮先按授权提交存储故障和安装/purge 持久化屏障：`83a9ea791 Fix snapshot purge durability and add isolated VM storage drills`，分支仍为 `feature/klog`。此后的大状态测试、HTTP 修复和文档保留未提交；没有推送或 PR。

## 实现与实际发现

新增显式 `vm-large-state-20k` 场景与客体资源采样器，复用三台专用 VM、认证隧道、普通用户、run owner、统一结果入口及失败保留。执行日志全字段核对、meta revision 游标分页、CAS 竞争/删除/重建/ABA、原身份及幂等验证。完整配置、运行命令、准入和判定见 [大状态设计](../design/klog/vm-large-state.md)。

真实追赶暴露 HTTP 413：Raft InstallSnapshot 使用 bincode 二进制帧，默认 3 MiB 分块；路由和认证上限为 8 MiB，但 Axum Bytes 提取器仍默认 2 MiB。`network/server.rs` 为快照路由显式设置相同的 8 MiB DefaultBodyLimit，默认分块、协议、存储和外层预算保持不变。新增真实 daemon HTTP 回归：3 MiB 分块与恰好 8 MiB body 进入 Raft；声明 8 MiB + 1 的请求在读取 body 前返回 413。使用低 vote 避免测试数据变成状态。没有新增依赖。

测试夹具同时修正了两项判定：业务条数不能直接用作 Raft index，5000 条间隔允许 snapshot 停在 19999，因此按实际 applied 和快照间隔判定，并检查实际 generation 切换；恢复隧道会引起短暂重新选主，按原 request ID/CAS 条件进行有界重试，保留每次错误。meta 的 Timeout/Unavailable 等不明结果仍失败，不将冲突合成为成功。

## 本轮测量

修复后完整通过 **1 轮**。三台均为 2 vCPU、2 GiB RAM、8 GiB 数据卷，同 PVE/底层存储；使用 dev 构建 strip 后的二进制和认证 SSH 隧道。二进制 SHA-256 为 `efe0e003ac0993c615e6f9bb252be753f4a78675814ddc9cdc9fab5fcd1042c5`，运行前逐台核对。

- 基础负载 20000 条 1 KiB 日志及 1000 个 1 KiB meta 值；额外对照/并发负载后，三副本验证 **20758 条日志、976 个 meta 键**，meta revision **1312**。96 次 CAS 竞争、288 次预期冲突全部符合模型；其中 32 次竞争与追赶窗口相交。
- Follower node 2 实际安装新 generation。到恢复前固定 applied 水位耗时 **9.488 秒**，扣除隧道恢复命令耗时后为 **8.766 秒**。后续 CAS 完成并等所有副本到最终水位，共 **12.118 秒**。这些包含重新选主、传输、安装、控制命令及轮询成本，不是内部 install 的纯耗时。
- 追赶窗口内共有 656 次日志尝试：630 次成功，24 次 LeaderUnavailable、2 次 Timeout；失败请求保持原 ID/内容重试，最终所有请求获得确认，完整日志无遗漏或额外项。成功与失败分别统计，不能称为零错误运行。

| 节点 | 基线 RSS 峰值 MiB | 离线造数 RSS 峰值 MiB | 追赶阶段 RSS 峰值 MiB | 进程 VmHWM MiB | 临时逻辑占用峰值 MiB | 共享预留峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1，Leader | 46.86 | 144.52 | 149.32 | 149.58 | 58.21 | 112.12 |
| 2，恢复 Follower | 45.16 | 45.46 | 97.13 | 102.30 | 88.00 | 181.29 |
| 3，健康 Follower | 45.33 | 120.65 | 123.73 | 127.53 | 54.11 | 100.50 |

临时逻辑占用是在同一采样点合计 work、staging、非活动 generation，可能包含共享 inode 的逻辑重复；整体物理分配另按 inode 去重。预留峰值上限为 512 MiB，不能拿预留量代替实际文件用量。三节点结束时 work/staging/非活动 generation 均为 0；已发布快照仍持有正常预留。最小系统 MemAvailable 为 1362.31 MiB，无资源阈值触发。采样最大间隔 101.90 ms，短时峰值仍可能漏采，VmHWM 为整个进程生命周期值。

| 日志请求样本 | 数量 | 平均 ms | P95 ms | P99 ms | 最大 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| 恢复前对照成功 | 128 | 24.614 | 17.407 | 491.499 | 491.499 |
| 与追赶窗口相交的成功 | 630 | 16.232 | 26.623 | 77.823 | 542.672 |
| 与追赶窗口相交的失败 | 26 | 233.044 | 3003.659 | 3003.659 | 3003.659 |

均为闭环 4 客户端、调用后等待 20 ms，非固定到达率；日志延迟按单次 RPC 测量，不含客户端退避和现场同步。CAS 竞争延迟是两个调用完成的总区间，包含其重试退避；追赶组的竞争最大值 3644.617 ms。对照只有 128 个样本且存在快照重建长尾，不能因为并发 P99 数值较低就声称性能改善，亦不能据单轮结果设生产 SLO。

Leader 在本轮累计记录 **28 次** `Rebuilding current snapshot from applied state`。当前 `get_current_snapshot` 要求已有快照位置恰好等于 applied；隔离 Follower 的发送重试与新写并存时反复归档。建议下一步先评估快照复用条件与重建频率，保留现有安装/purge 恢复屏障，再做多轮 2 万档对比。尚未据本轮测量修改锁或快照复用策略。

## 验证与证据

机器可读基线：[klog-vm-large-state-baseline-2026-12-29.json](klog-vm-large-state-baseline-2026-12-29.json)。完整本地现场在 `src/target/klog-validation/`，包含测试凭据，不能原样公开。

- `vm-large-20k-http-fixed`：最终大状态场景通过，完整日志、资源样本、capacity 和历史均保留。
- `vm-large-http-regression`：158 项入口判定通过，无 failed/not_run；包含库、daemon、两个快照集成场景、3 项历史/重试判定，以及实际执行 52 项测试的 Python 入口。
- `vm-large-20k-first`、`vm-large-20k-retry`、`vm-large-20k-final`：分别保留早停的选主判定、错误水位等待及真实 413 失败现场，不因成功重跑删除。
- daemon 构建、相关 Clippy、fmt/diff 检查；Clippy 仍有已有依赖/通用夹具告警。

`vm-large-recovery-regression` 已通过原有崩溃、VM 重启、分区和完整确认历史回归。三份最终报告记录的 99 个源码摘要均与最终实现匹配。

最终逐台确认没有 active-run、采样进程、实验 loop/dm 或故障 unit；daemon/peer 客户端服务停止且禁用，专用 sshd 保持可用，lo 无残留 netem。六个 APT 定时器均按维护前状态恢复 active。收尾证明为 `src/target/klog-lab/lab-104-106/large-state-final-guests.json` 与 `large-state-update-timers.json`，旧数据和所有实验现场保留。

未运行完整 workspace、BuckyOS build/Zone DV、多 OOD、10 万/50 万档、长跑、独立物理故障域或跨 VM 安装中断。公共中文文档仍将 klog 标记为未随系统发布，本轮没有更改这一事实；SDK/共享业务协议、安装清单、Node Updater 格式和 `buckyos_admin` 系统命令手册均无新增行为。内部测试入口、故障设计和快照文档已联动更新。
