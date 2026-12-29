# klog capacity 隔离与 10 万条多轮验收（2026-12-29）

## 范围与实现

先将上一轮快照复用和重复验证提交为 `838bafd9a`（`feature/klog`）；本轮改动留在同一工作树，未提交、未推送、未提 PR。

上一轮 10 万失败的路径是 `handle_capacity_status -> capacity_state -> run_locked` 等待完整快照安装所持有的 mutation 锁，导致五秒 HTTP 查询超时。本轮保持安装、generation 切换、后续 apply 和 purge 的原有原子边界，改为容量诊断主动区分状态库采样是否可用。

- `capacity_sample` 尝试取得同一 mutation 锁，忙时立即返回 `busy`，不排队。
- 成功取得锁后在 blocking 任务中读取一致的状态和有界过期索引，最多等待 250 ms；成功为 `ready`，超时为 `timed_out`，存储/任务错误为 `error` 与 `message`。
- `state.status=ready` 才包含水位及计数，其余分支不输出零状态或旧缓存。HTTP 200 是诊断响应成功，不是状态库采样或业务 readiness 成功。
- 无论状态采样是否可用，响应继续读取独立的 snapshots、disk、maintenance 和本地 Raft 观察。磁盘字段仍按自己的年龄规则解释，这些字段不构成同一时刻的原子快照。
- 已启动的慢采样在 HTTP 取消/超时后继续持有锁直到 IO 结束；后续诊断返回 busy，因此不会堆积后台采样任务。250 ms 是等待上限，不是底层 IO 中断或整个 HTTP 的硬实时承诺。

没有修改快照安装的锁或持久化顺序。主要入口为 `src/kernel/klog/src/{capacity.rs,network/server.rs,state_store/store.rs}`；回归复用 `test/state_machine_safety.rs` 的受控存储，跨 VM 统计位于 `src/kernel/klog_daemon/tests/cross_vm/large_state.rs`。

## 本地验证

统一 `--suite all` 的 213 项判定全部通过，0 failed / 0 not_run，其中 Python 测试入口执行 53 项。新增回归验证真实签名 HTTP 在安装/取消期间返回 busy 和预留、旧数据保留及后续 CAS 顺序；慢采样超时/取消后的锁归属和最多一个后台采样；读取失败显式报告且释放锁。原有安装失败、重启、generation 发布与 purge 屏障回归继续通过。

随后仅将测试辅助代码的嵌套 if 改为等价 let-chain，以消除本次新增 Clippy 提示；21 项状态机安全回归全部重跑通过。此前源码保存在 `capacity-local/state_machine_safety.rs`，源摘要能对应不同轮次；生产代码未改变。最终 Clippy、fmt 与 diff 检查通过，保留已有依赖和通用夹具告警。

补跑前又针对大状态夹具执行 5 项单测，覆盖预期 CAS 冲突的超时重试：强一致读的前态/后态变化、意外成功、明确读写错误、没有冲突响应时不能通过。生产二进制没有改变。

本地现场：`src/target/klog-validation/capacity-local/`、`capacity-final-safety/`、`capacity-conflict-local/`。

## 跨 VM 验收

**两轮完整通过，一轮失败现场保留。** 三台仍为 2 vCPU、2 GiB RAM、8 GiB ext4 数据卷，共用 PVE/底层存储；全程使用同一生产二进制，SHA-256：`5852fddf3af011c5eba894b9e5814040181be135073899bf6c973ab9a5377901`。

100k-1 完整通过。100k-2 已完成 10 万造数，在恢复链路后的选主窗口，ABA put（旧 revision 38，重建后 revision 1124）收到 HTTP 408 / Timeout；旧夹具只接受明确 VersionConflict，立即终止，未完成历史核对。这轮 capacity 的 33 个响应均为 ready，最长 23.033 ms，没有发生容量接口超时，也没有触发资源守卫；不是第二次通过。

仅修改夹具的预期拒绝流程：Timeout/Unavailable 后先强一致读取原值和全局 revision，只有完全不变才原样重试；最终必须收到不可重试的 VersionConflict，再回读确认状态仍未变。意外成功、状态变化、明确错误或 30 秒/128 次写请求上限耗尽均失败。新增单测覆盖这些分支，原始失败目录及旧夹具源码保留。100k-3 使用修正后的夹具完整通过；生产二进制、五秒 capacity HTTP 超时、700 秒造数、120 秒追赶、并发额度和资源预算不变。

| 轮次 | 完整验证日志数 | 固定水位追平秒 | 全副本最终水位秒 | 追赶成功 RPC P99 ms | capacity 最长 ms | 原 Leader 按需重建 / 复用 / 总构建 | Follower 安装数 |
| --- | ---: | ---: | ---: | ---: | ---: | --- | ---: |
| 100k-1 | 104387 | 49.547 | 54.428 | 47.103 | 161.679 | 0 / 165 / 21 | 2 |
| 100k-3 | 101707 | 49.745 | 54.507 | 163.839 | 162.325 | 0 / 166 / 21 | 1 |

两轮各验证 976 个 meta 键、revision 1312、96 次 CAS 竞争和 288 次预期冲突；包括旧游标、幂等原 ID、身份保持、generation 切换以及三副本全部日志字段和 meta 历史。并行写入/CAS 与追赶存在时间重叠。按需重建均为 0；第一轮安装两次，第三轮安装一次并在恢复后构建一次策略快照，不能把实际安装次数当作归档重复重建次数。

| 轮次 | 最大 VmHWM MiB | 最大临时逻辑占用 MiB | 最大共享预留 MiB | 恢复节点 busy 响应次数 |
| --- | ---: | ---: | ---: | ---: |
| 100k-1 | 278.68 | 403.11 | 655.71 | 46 |
| 100k-3 | 295.35 | 402.86 | 517.91 | 80 |

两轮每个节点分别采集 159 / 129 个 capacity 响应，只有 ready/busy，没有 timed_out/error，HTTP 查询全部成功。安装占锁期间仍返回当前空间预留，没有延长原来五秒的客户端限制。空间预留均不超过 1 GiB；最终 work、staging、非活动 generation 均为零，已发布归档保留正常额度。

第一轮可能提交 meta 的读回确认计数为 0；第三轮捕获一次 Applied 确认（catchup 的 vm-meta/00032，revision 1108），最终完整历史验证通过。第三轮新增 conflicts_retried_after_unknown 为 0。因此超时冲突重试的安全分支由针对性单测覆盖，本次成功 VM 轮次没有重现第二轮的该类超时，不能声称真实 VM 已覆盖所有未知结果路径。

额外的跨 VM 崩溃/重启/分区恢复与快照安装 ENOSPC 均通过（42.006 / 34.583 秒），沿用同一生产二进制。两个维护窗口都逐台核验无 active-run、采样进程、实验 loop/dm、故障 unit 或 lo netem；daemon/peer 服务已停止且禁用，专用 sshd 保持可用，六个 APT 定时器恢复原来的 active 状态。所有历史数据和失败现场保留。

收尾数据卷可用空间：node 1=3.72 GiB、node 2=4.77 GiB、node 3=4.57 GiB。下一轮实验仍须重新准入；低于 10 万档 4 GiB 门槛的节点需先安排实验数据归档或扩容，不能降低门槛继续跑。


## 证据与边界

机器可读结果见 [klog-capacity-isolation-baseline-2026-12-29.json](klog-capacity-isolation-baseline-2026-12-29.json)。原始现场位于 `src/target/klog-validation/capacity-vm-100k/`、`capacity-vm-confirmed/` 和 `capacity-post-regressions/`；包含临时凭据，不可原样公开。此前失败记录保持不变，不因本轮通过而重写为成功。

capacity 增加状态判别字段，仅影响未发布管理 HTTP 契约及本仓库测试调用方；不改持久格式、快照格式、Raft 命令、业务 CAS/幂等/分页、依赖或 Node Updater。已核对正式中文文档与 Agent 手册：klog 仍未接入系统安装，没有公共 SDK、UI 或系统运维手册的 capacity 消费方；内部设计、readme 和 TODO 同步更新。

未执行完整 workspace、BuckyOS build/Zone DV、50 万条跨 VM、长期容量测试、跨 VM 安装中断或独立物理故障域验收。三台 VM 共用 PVE/底层存储；dev 构建、认证 SSH 隧道、闭环并发和有限轮次不能用于生产 SLO。100 ms 采样可能遗漏瞬时峰值，VmHWM、临时逻辑字节与预留峰值分别报告。

下一步优先验证连续离线恢复与安装中断，并结合写入速率、快照耗时和 Raft 尾部保留窗口评估再次安装；随后按资源准入安排 50 万及长跑。capacity 忙时可观测并不表示业务查询/写入已经与安装彻底并行。
